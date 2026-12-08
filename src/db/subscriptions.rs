use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::db::Database;
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionEpisode {
    pub id: i64,
    pub subscription_id: i64,
    pub season: i64,
    pub episode: i64,
    pub air_date: Option<String>,
    pub status: String,
    pub download_task_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionWithEpisodes {
    pub id: i64,
    pub tmdb_id: i64,
    pub imdb_id: Option<String>,
    pub media_type: String,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i64>,
    pub poster_path: Option<String>,
    pub season_number: Option<i64>,
    pub scoring_profile_id: Option<i64>,
    pub site_ids: Vec<i64>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    pub episodes: Vec<SubscriptionEpisode>,
}

#[derive(Debug, Clone)]
pub struct CreateSubscriptionInput {
    pub tmdb_id: i64,
    pub imdb_id: Option<String>,
    pub media_type: String,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i64>,
    pub poster_path: Option<String>,
    pub season_number: Option<i64>,
    pub scoring_profile_id: Option<i64>,
    pub site_ids: Vec<i64>,
    pub status: String,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateSubscriptionPatch {
    pub status: Option<String>,
    pub scoring_profile_id: Option<Option<i64>>,
    pub site_ids: Option<Vec<i64>>,
    pub season_number: Option<Option<i64>>,
    pub imdb_id: Option<String>,
    pub title: Option<String>,
    pub original_title: Option<String>,
    pub year: Option<i64>,
    pub poster_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpsertEpisodeInput {
    pub season: i64,
    pub episode: i64,
    pub air_date: Option<String>,
    pub status: String,
}

fn map_episode_row(r: &sqlx::sqlite::SqliteRow) -> SubscriptionEpisode {
    SubscriptionEpisode {
        id: r.get("id"),
        subscription_id: r.get("subscription_id"),
        season: r.get("season"),
        episode: r.get("episode"),
        air_date: r.get("air_date"),
        status: r.get("status"),
        download_task_id: r.get("download_task_id"),
    }
}

fn map_subscription_row(
    r: &sqlx::sqlite::SqliteRow,
    episodes: Vec<SubscriptionEpisode>,
) -> SubscriptionWithEpisodes {
    let site_ids_json: String = r.get("site_ids_json");
    let site_ids: Vec<i64> = serde_json::from_str(&site_ids_json).unwrap_or_default();

    SubscriptionWithEpisodes {
        id: r.get("id"),
        tmdb_id: r.get("tmdb_id"),
        imdb_id: r.get("imdb_id"),
        media_type: r.get("media_type"),
        title: r.get("title"),
        original_title: r.get("original_title"),
        year: r.get("year"),
        poster_path: r.get("poster_path"),
        season_number: r.get("season_number"),
        scoring_profile_id: r.get("scoring_profile_id"),
        site_ids,
        status: r.get("status"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
        episodes,
    }
}

impl Database {
    pub async fn list_subscriptions(&self) -> AppResult<Vec<SubscriptionWithEpisodes>> {
        let rows = sqlx::query(
            "SELECT id, tmdb_id, imdb_id, media_type, title, original_title, year, poster_path,
                    season_number, scoring_profile_id, site_ids_json, status, created_at, updated_at
             FROM subscriptions
             ORDER BY id DESC",
        )
        .fetch_all(self.pool())
        .await?;

        let mut results = Vec::with_capacity(rows.len());
        for row in rows {
            let sub_id: i64 = row.get("id");
            let episodes = self.list_subscription_episodes(sub_id).await?;
            results.push(map_subscription_row(&row, episodes));
        }
        Ok(results)
    }

    pub async fn list_active_subscriptions(&self) -> AppResult<Vec<SubscriptionWithEpisodes>> {
        let rows = sqlx::query(
            "SELECT id, tmdb_id, imdb_id, media_type, title, original_title, year, poster_path,
                    season_number, scoring_profile_id, site_ids_json, status, created_at, updated_at
             FROM subscriptions
             WHERE status = 'active'
             ORDER BY id ASC",
        )
        .fetch_all(self.pool())
        .await?;

        let mut results = Vec::with_capacity(rows.len());
        for row in rows {
            let sub_id: i64 = row.get("id");
            let episodes = self.list_subscription_episodes(sub_id).await?;
            results.push(map_subscription_row(&row, episodes));
        }
        Ok(results)
    }

    pub async fn get_subscription(&self, id: i64) -> AppResult<Option<SubscriptionWithEpisodes>> {
        let row = sqlx::query(
            "SELECT id, tmdb_id, imdb_id, media_type, title, original_title, year, poster_path,
                    season_number, scoring_profile_id, site_ids_json, status, created_at, updated_at
             FROM subscriptions
             WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool())
        .await?;

        match row {
            None => Ok(None),
            Some(r) => {
                let episodes = self.list_subscription_episodes(id).await?;
                Ok(Some(map_subscription_row(&r, episodes)))
            }
        }
    }

    pub async fn find_subscriptions_by_tmdb(
        &self,
        tmdb_id: i64,
        media_type: &str,
    ) -> AppResult<Vec<SubscriptionWithEpisodes>> {
        let rows = sqlx::query(
            "SELECT id, tmdb_id, imdb_id, media_type, title, original_title, year, poster_path,
                    season_number, scoring_profile_id, site_ids_json, status, created_at, updated_at
             FROM subscriptions
             WHERE tmdb_id = ?1 AND media_type = ?2
             ORDER BY season_number ASC, id ASC",
        )
        .bind(tmdb_id)
        .bind(media_type)
        .fetch_all(self.pool())
        .await?;

        let mut results = Vec::with_capacity(rows.len());
        for row in rows {
            let sub_id: i64 = row.get("id");
            let episodes = self.list_subscription_episodes(sub_id).await?;
            results.push(map_subscription_row(&row, episodes));
        }
        Ok(results)
    }

    pub async fn create_subscription(
        &self,
        input: &CreateSubscriptionInput,
    ) -> AppResult<SubscriptionWithEpisodes> {
        let site_ids_json = serde_json::to_string(&input.site_ids)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("failed to serialize site_ids: {e}")))?;

        let res = sqlx::query(
            "INSERT INTO subscriptions (
                tmdb_id, imdb_id, media_type, title, original_title, year, poster_path,
                season_number, scoring_profile_id, site_ids_json, status
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )
        .bind(input.tmdb_id)
        .bind(input.imdb_id.as_deref())
        .bind(input.media_type.as_str())
        .bind(input.title.trim())
        .bind(input.original_title.as_deref())
        .bind(input.year)
        .bind(input.poster_path.as_deref())
        .bind(input.season_number)
        .bind(input.scoring_profile_id)
        .bind(site_ids_json)
        .bind(input.status.as_str())
        .execute(self.pool())
        .await?;

        let id = res.last_insert_rowid();
        self.get_subscription(id)
            .await?
            .ok_or_else(|| AppError::Internal(anyhow::anyhow!("inserted subscription missing")))
    }

    pub async fn update_subscription(
        &self,
        id: i64,
        patch: &UpdateSubscriptionPatch,
    ) -> AppResult<Option<SubscriptionWithEpisodes>> {
        let Some(existing) = self.get_subscription(id).await? else {
            return Ok(None);
        };

        let status = patch.status.as_deref().unwrap_or(&existing.status);
        if !matches!(status, "active" | "completed" | "paused") {
            return Err(AppError::BadRequest(format!(
                "invalid subscription status: {status}"
            )));
        }

        let scoring_profile_id = match patch.scoring_profile_id {
            Some(v) => v,
            None => existing.scoring_profile_id,
        };
        let site_ids = patch.site_ids.as_ref().unwrap_or(&existing.site_ids);
        let site_ids_json = serde_json::to_string(site_ids)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("failed to serialize site_ids: {e}")))?;
        let season_number = match patch.season_number {
            Some(v) => v,
            None => existing.season_number,
        };
        let imdb_id = patch.imdb_id.as_deref().or(existing.imdb_id.as_deref());
        let title = patch.title.as_deref().unwrap_or(&existing.title);
        let original_title = patch
            .original_title
            .as_deref()
            .or(existing.original_title.as_deref());
        let year = patch.year.or(existing.year);
        let poster_path = patch
            .poster_path
            .as_deref()
            .or(existing.poster_path.as_deref());

        sqlx::query(
            "UPDATE subscriptions
             SET status = ?1,
                 scoring_profile_id = ?2,
                 site_ids_json = ?3,
                 season_number = ?4,
                 imdb_id = ?5,
                 title = ?6,
                 original_title = ?7,
                 year = ?8,
                 poster_path = ?9,
                 updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE id = ?10",
        )
        .bind(status)
        .bind(scoring_profile_id)
        .bind(site_ids_json)
        .bind(season_number)
        .bind(imdb_id)
        .bind(title)
        .bind(original_title)
        .bind(year)
        .bind(poster_path)
        .bind(id)
        .execute(self.pool())
        .await?;

        self.get_subscription(id).await
    }

    pub async fn delete_subscription(&self, id: i64) -> AppResult<bool> {
        let res = sqlx::query("DELETE FROM subscriptions WHERE id = ?1")
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn list_subscription_episodes(
        &self,
        subscription_id: i64,
    ) -> AppResult<Vec<SubscriptionEpisode>> {
        let rows = sqlx::query(
            "SELECT id, subscription_id, season, episode, air_date, status, download_task_id
             FROM subscription_episodes
             WHERE subscription_id = ?1
             ORDER BY season ASC, episode ASC",
        )
        .bind(subscription_id)
        .fetch_all(self.pool())
        .await?;

        Ok(rows.iter().map(map_episode_row).collect())
    }

    /// Insert new episodes or update their air_date without regressing already-progressed status.
    pub async fn upsert_subscription_episodes(
        &self,
        subscription_id: i64,
        episodes: &[UpsertEpisodeInput],
    ) -> AppResult<()> {
        let mut tx = self.pool().begin().await?;
        for ep in episodes {
            sqlx::query(
                "INSERT INTO subscription_episodes (subscription_id, season, episode, air_date, status)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(subscription_id, season, episode) DO UPDATE SET
                    air_date = COALESCE(excluded.air_date, subscription_episodes.air_date)",
            )
            .bind(subscription_id)
            .bind(ep.season)
            .bind(ep.episode)
            .bind(ep.air_date.as_deref())
            .bind(ep.status.as_str())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn set_episode_status(
        &self,
        subscription_id: i64,
        season: i64,
        episode: i64,
        status: &str,
        download_task_id: Option<i64>,
    ) -> AppResult<bool> {
        let res = sqlx::query(
            "UPDATE subscription_episodes
             SET status = ?1,
                 download_task_id = COALESCE(?2, download_task_id)
             WHERE subscription_id = ?3 AND season = ?4 AND episode = ?5",
        )
        .bind(status)
        .bind(download_task_id)
        .bind(subscription_id)
        .bind(season)
        .bind(episode)
        .execute(self.pool())
        .await?;

        Ok(res.rows_affected() > 0)
    }

    pub async fn delete_episodes_outside_season(
        &self,
        subscription_id: i64,
        season: i64,
    ) -> AppResult<usize> {
        let res = sqlx::query(
            "DELETE FROM subscription_episodes
             WHERE subscription_id = ?1 AND season != ?2",
        )
        .bind(subscription_id)
        .bind(season)
        .execute(self.pool())
        .await?;
        Ok(res.rows_affected() as usize)
    }

    /// Auto-complete a single-season TV subscription once every tracked episode in that season
    /// is `in_emby` or `organized`. Whole-series (`season_number IS NULL`) subscriptions stay
    /// `active` so newly announced future seasons continue to be tracked automatically.
    pub async fn maybe_complete_season_subscription(&self, subscription_id: i64) -> AppResult<bool> {
        let Some(sub) = self.get_subscription(subscription_id).await? else {
            return Ok(false);
        };
        if sub.media_type != "tv"
            || sub.status != "active"
            || sub.season_number.is_none()
            || sub.episodes.is_empty()
        {
            return Ok(false);
        }
        if !sub
            .episodes
            .iter()
            .all(|ep| ep.status == "in_emby" || ep.status == "organized")
        {
            return Ok(false);
        }
        self.update_subscription(
            subscription_id,
            &UpdateSubscriptionPatch {
                status: Some("completed".to_string()),
                ..Default::default()
            },
        )
        .await?;
        Ok(true)
    }

    pub async fn mark_episodes_in_emby(
        &self,
        subscription_id: i64,
        existing: &HashSet<(u32, u32)>,
    ) -> AppResult<usize> {
        if existing.is_empty() {
            return Ok(0);
        }
        let mut updated = 0usize;
        let mut tx = self.pool().begin().await?;
        for &(season, episode) in existing {
            let res = sqlx::query(
                "UPDATE subscription_episodes
                 SET status = 'in_emby'
                 WHERE subscription_id = ?1 AND season = ?2 AND episode = ?3 AND status != 'in_emby'",
            )
            .bind(subscription_id)
            .bind(i64::from(season))
            .bind(i64::from(episode))
            .execute(&mut *tx)
            .await?;
            updated += res.rows_affected() as usize;
        }
        tx.commit().await?;
        Ok(updated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn subscriptions_and_episodes_crud() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::connect(&tmp.path().join("sub_test.db"))
            .await
            .unwrap();

        let sub = db
            .create_subscription(&CreateSubscriptionInput {
                tmdb_id: 1396,
                imdb_id: Some("tt0903747".to_string()),
                media_type: "tv".to_string(),
                title: "Breaking Bad".to_string(),
                original_title: Some("Breaking Bad".to_string()),
                year: Some(2008),
                poster_path: Some("/bb.jpg".to_string()),
                season_number: Some(1),
                scoring_profile_id: None,
                site_ids: vec![1, 2],
                status: "active".to_string(),
            })
            .await
            .unwrap();

        assert_eq!(sub.site_ids, vec![1, 2]);
        assert!(sub.episodes.is_empty());

        db.upsert_subscription_episodes(
            sub.id,
            &[
                UpsertEpisodeInput {
                    season: 1,
                    episode: 1,
                    air_date: Some("2008-01-20".to_string()),
                    status: "missing".to_string(),
                },
                UpsertEpisodeInput {
                    season: 1,
                    episode: 2,
                    air_date: Some("2008-01-27".to_string()),
                    status: "missing".to_string(),
                },
            ],
        )
        .await
        .unwrap();

        let mut emby_set = HashSet::new();
        emby_set.insert((1, 1));
        assert_eq!(db.mark_episodes_in_emby(sub.id, &emby_set).await.unwrap(), 1);

        // Re-upserting episodes does not overwrite `in_emby` back to `missing`
        db.upsert_subscription_episodes(
            sub.id,
            &[UpsertEpisodeInput {
                season: 1,
                episode: 1,
                air_date: Some("2008-01-20".to_string()),
                status: "missing".to_string(),
            }],
        )
        .await
        .unwrap();

        let loaded = db.get_subscription(sub.id).await.unwrap().unwrap();
        assert_eq!(loaded.episodes.len(), 2);
        assert_eq!(loaded.episodes[0].status, "in_emby");
        assert_eq!(loaded.episodes[1].status, "missing");

        // Single-season subscription auto-completes once all episodes are done
        assert!(!db.maybe_complete_season_subscription(sub.id).await.unwrap());
        db.set_episode_status(sub.id, 1, 2, "organized", None)
            .await
            .unwrap();
        assert!(db.maybe_complete_season_subscription(sub.id).await.unwrap());
        let completed_sub = db.get_subscription(sub.id).await.unwrap().unwrap();
        assert_eq!(completed_sub.status, "completed");

        // delete_episodes_outside_season removes non-target seasons cleanly
        db.upsert_subscription_episodes(
            sub.id,
            &[UpsertEpisodeInput {
                season: 2,
                episode: 1,
                air_date: None,
                status: "missing".to_string(),
            }],
        )
        .await
        .unwrap();
        assert_eq!(db.delete_episodes_outside_season(sub.id, 2).await.unwrap(), 2);
        let pruned = db.get_subscription(sub.id).await.unwrap().unwrap();
        assert_eq!(pruned.episodes.len(), 1);
        assert_eq!(pruned.episodes[0].season, 2);

        let paused = db
            .update_subscription(
                sub.id,
                &UpdateSubscriptionPatch {
                    status: Some("paused".to_string()),
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(paused.status, "paused");
        assert!(db.list_active_subscriptions().await.unwrap().is_empty());

        assert!(db.delete_subscription(sub.id).await.unwrap());
        assert!(db.get_subscription(sub.id).await.unwrap().is_none());
    }
}
