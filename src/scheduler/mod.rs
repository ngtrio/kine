pub mod jobs;

use crate::AppState;

/// Spawn all Kine V1 Tokio background loops (Transmission poller, RSS sync, subscription matcher,
/// daily site stats & health alerts, external CookieCloud sync, and session/cache housekeeping).
pub fn spawn_background_tasks(state: AppState) {
    jobs::spawn_all_loops(state);
}
