use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use governor::clock::DefaultClock;
use governor::state::{InMemoryState, NotKeyed};
use governor::{Quota, RateLimiter};
use tokio::sync::{Mutex, Semaphore};

type DirectLimiter = RateLimiter<NotKeyed, InMemoryState, DefaultClock>;

struct SiteGate {
    semaphore: Arc<Semaphore>,
    limiter: Arc<DirectLimiter>,
    interval_ms: u64,
}

/// Per-site strict serialization lock + token-bucket rate limiter to prevent PT site bans.
#[derive(Default)]
pub struct SiteRateLimiter {
    gates: Mutex<HashMap<String, SiteGate>>,
}

impl SiteRateLimiter {
    pub fn new() -> Self {
        Self {
            gates: Mutex::new(HashMap::new()),
        }
    }

    /// Acquire the per-site exclusive permit and wait for the site's rate limit slot.
    pub async fn acquire(
        &self,
        site_code: &str,
        interval_ms: u64,
    ) -> tokio::sync::OwnedSemaphorePermit {
        let safe_ms = interval_ms.max(500);
        let (sem, limiter) = {
            let mut guard = self.gates.lock().await;
            let entry = guard.entry(site_code.to_string()).or_insert_with(|| {
                let quota = Quota::with_period(Duration::from_millis(safe_ms))
                    .expect("non-zero rate limit interval")
                    .allow_burst(NonZeroU32::new(1).expect("burst 1"));
                SiteGate {
                    semaphore: Arc::new(Semaphore::new(1)),
                    limiter: Arc::new(RateLimiter::direct(quota)),
                    interval_ms: safe_ms,
                }
            });
            if entry.interval_ms != safe_ms {
                let quota = Quota::with_period(Duration::from_millis(safe_ms))
                    .expect("non-zero rate limit interval")
                    .allow_burst(NonZeroU32::new(1).expect("burst 1"));
                entry.limiter = Arc::new(RateLimiter::direct(quota));
                entry.interval_ms = safe_ms;
            }
            (entry.semaphore.clone(), entry.limiter.clone())
        };

        let permit = sem
            .acquire_owned()
            .await
            .expect("site semaphore never closed");
        limiter.until_ready().await;
        permit
    }
}
