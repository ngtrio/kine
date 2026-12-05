//! CRUD repository for `scoring_profiles`.

use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

use crate::error::{AppError, AppResult};
use crate::selector::{HardFilters, ScoringWeights};

use super::Database;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoringProfile {
    pub id: i64,
    pub name: String,
    pub is_default: bool,
    pub hard_filters: HardFilters,
    pub weights: ScoringWeights,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateScoringProfileRequest {
    pub name: String,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub hard_filters: HardFilters,
    #[serde(default)]
    pub weights: ScoringWeights,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateScoringProfileRequest {
    pub name: Option<String>,
    pub is_default: Option<bool>,
    pub hard_filters: Option<HardFilters>,
    pub weights: Option<ScoringWeights>,
}

impl Database {
    pub async fn list_scoring_profiles(&self) -> AppResult<Vec<ScoringProfile>> {
        let rows = sqlx::query(
            "SELECT id, name, is_default, hard_filters_json, weights_json, updated_at
             FROM scoring_profiles
             ORDER BY is_default DESC, id ASC",
        )
        .fetch_all(self.pool())
        .await?;

        rows.into_iter().map(row_to_scoring_profile).collect()
    }

    pub async fn get_scoring_profile(&self, id: i64) -> AppResult<Option<ScoringProfile>> {
        let row = sqlx::query(
            "SELECT id, name, is_default, hard_filters_json, weights_json, updated_at
             FROM scoring_profiles
             WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool())
        .await?;

        row.map(row_to_scoring_profile).transpose()
    }

    pub async fn get_default_scoring_profile(&self) -> AppResult<ScoringProfile> {
        let row = sqlx::query(
            "SELECT id, name, is_default, hard_filters_json, weights_json, updated_at
             FROM scoring_profiles
             ORDER BY is_default DESC, id ASC
             LIMIT 1",
        )
        .fetch_optional(self.pool())
        .await?;

        match row {
            Some(r) => row_to_scoring_profile(r),
            None => Ok(ScoringProfile {
                id: 0,
                name: "默认档位".to_string(),
                is_default: true,
                hard_filters: HardFilters::default(),
                weights: ScoringWeights::default(),
                updated_at: String::new(),
            }),
        }
    }

    pub async fn create_scoring_profile(
        &self,
        req: &CreateScoringProfileRequest,
    ) -> AppResult<ScoringProfile> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err(AppError::BadRequest("选种档位名称不能为空".to_string()));
        }

        let hard_filters_json = serde_json::to_string(&req.hard_filters)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("serialize hard_filters: {e}")))?;
        let weights_json = serde_json::to_string(&req.weights)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("serialize weights: {e}")))?;

        let mut tx = self.pool().begin().await?;

        if req.is_default {
            sqlx::query("UPDATE scoring_profiles SET is_default = 0 WHERE is_default = 1")
                .execute(&mut *tx)
                .await?;
        }

        let insert_res = sqlx::query_scalar::<_, i64>(
            "INSERT INTO scoring_profiles (name, is_default, hard_filters_json, weights_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
             RETURNING id",
        )
        .bind(name)
        .bind(if req.is_default { 1_i64 } else { 0_i64 })
        .bind(hard_filters_json)
        .bind(weights_json)
        .fetch_one(&mut *tx)
        .await;

        let id = match insert_res {
            Ok(id) => id,
            Err(err) if is_unique_violation(&err) => {
                return Err(AppError::Conflict(format!("选种档位「{name}」已存在")));
            }
            Err(err) => return Err(AppError::Database(err)),
        };

        tx.commit().await?;

        self.get_scoring_profile(id)
            .await?
            .ok_or_else(|| AppError::Internal(anyhow::anyhow!("created scoring profile missing")))
    }

    pub async fn update_scoring_profile(
        &self,
        id: i64,
        req: &UpdateScoringProfileRequest,
    ) -> AppResult<ScoringProfile> {
        let existing = self
            .get_scoring_profile(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("scoring profile {id} not found")))?;

        let next_name = match req.name.as_deref() {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(AppError::BadRequest("选种档位名称不能为空".to_string()));
                }
                trimmed.to_string()
            }
            None => existing.name,
        };
        let next_is_default = req.is_default.unwrap_or(existing.is_default);
        let next_filters = req.hard_filters.clone().unwrap_or(existing.hard_filters);
        let next_weights = req.weights.clone().unwrap_or(existing.weights);

        let hard_filters_json = serde_json::to_string(&next_filters)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("serialize hard_filters: {e}")))?;
        let weights_json = serde_json::to_string(&next_weights)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("serialize weights: {e}")))?;

        let mut tx = self.pool().begin().await?;

        if req.is_default == Some(true) {
            sqlx::query("UPDATE scoring_profiles SET is_default = 0 WHERE id != ?1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }

        let update_res = sqlx::query(
            "UPDATE scoring_profiles
             SET name = ?1,
                 is_default = ?2,
                 hard_filters_json = ?3,
                 weights_json = ?4,
                 updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE id = ?5",
        )
        .bind(&next_name)
        .bind(if next_is_default { 1_i64 } else { 0_i64 })
        .bind(hard_filters_json)
        .bind(weights_json)
        .bind(id)
        .execute(&mut *tx)
        .await;

        if let Err(err) = update_res {
            if is_unique_violation(&err) {
                return Err(AppError::Conflict(format!(
                    "选种档位「{next_name}」已存在"
                )));
            }
            return Err(AppError::Database(err));
        }

        tx.commit().await?;

        self.get_scoring_profile(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("scoring profile {id} not found")))
    }

    pub async fn delete_scoring_profile(&self, id: i64) -> AppResult<bool> {
        let mut tx = self.pool().begin().await?;

        let was_default: Option<i64> =
            sqlx::query_scalar("SELECT is_default FROM scoring_profiles WHERE id = ?1")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?;

        let Some(was_default) = was_default else {
            return Ok(false);
        };

        let total: i64 = sqlx::query_scalar("SELECT COUNT(1) FROM scoring_profiles")
            .fetch_one(&mut *tx)
            .await?;
        if total <= 1 {
            return Err(AppError::BadRequest("至少需要保留一个选种打分档位".to_string()));
        }

        sqlx::query("DELETE FROM scoring_profiles WHERE id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;

        // Promote oldest remaining profile if the default one was deleted
        if was_default != 0 {
            sqlx::query(
                "UPDATE scoring_profiles
                 SET is_default = 1
                 WHERE id = (SELECT id FROM scoring_profiles ORDER BY id ASC LIMIT 1)",
            )
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(true)
    }
}

fn row_to_scoring_profile(r: SqliteRow) -> AppResult<ScoringProfile> {
    let hard_filters_json: String = r.get("hard_filters_json");
    let weights_json: String = r.get("weights_json");

    let hard_filters: HardFilters = serde_json::from_str(&hard_filters_json).map_err(|e| {
        AppError::Internal(anyhow::anyhow!("invalid hard_filters_json in DB: {e}"))
    })?;
    let weights: ScoringWeights = serde_json::from_str(&weights_json)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("invalid weights_json in DB: {e}")))?;

    Ok(ScoringProfile {
        id: r.get("id"),
        name: r.get("name"),
        is_default: r.get::<i64, _>("is_default") != 0,
        hard_filters,
        weights,
        updated_at: r.get("updated_at"),
    })
}

fn is_unique_violation(err: &sqlx::Error) -> bool {
    match err {
        sqlx::Error::Database(db_err) => {
            db_err.is_unique_violation() || db_err.message().contains("UNIQUE constraint failed")
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn scoring_profile_crud_and_default_switching() {
        let dir = tempdir().unwrap();
        let db = Database::connect(&dir.path().join("scoring.db")).await.unwrap();

        // Seeded migration creates 2 profiles
        let initial = db.list_scoring_profiles().await.unwrap();
        assert_eq!(initial.len(), 2);
        assert!(initial[0].is_default);

        let default_p = db.get_default_scoring_profile().await.unwrap();
        assert_eq!(default_p.id, initial[0].id);

        // Create a new default profile
        let created = db
            .create_scoring_profile(&CreateScoringProfileRequest {
                name: "官组追剧".into(),
                is_default: true,
                hard_filters: HardFilters {
                    require_chinese_sub: true,
                    ..HardFilters::default()
                },
                weights: ScoringWeights::default(),
            })
            .await
            .unwrap();
        assert!(created.is_default);
        assert!(created.hard_filters.require_chinese_sub);

        // Previous default should now be cleared
        let prev = db.get_scoring_profile(initial[0].id).await.unwrap().unwrap();
        assert!(!prev.is_default);

        // Duplicate name rejected with Conflict
        let dup = db
            .create_scoring_profile(&CreateScoringProfileRequest {
                name: "官组追剧".into(),
                is_default: false,
                hard_filters: HardFilters::default(),
                weights: ScoringWeights::default(),
            })
            .await;
        assert!(matches!(dup, Err(AppError::Conflict(_))));

        // Update name and filters
        let updated = db
            .update_scoring_profile(
                created.id,
                &UpdateScoringProfileRequest {
                    name: Some("官组追剧 V2".into()),
                    hard_filters: Some(HardFilters {
                        free_only: true,
                        ..HardFilters::default()
                    }),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.name, "官组追剧 V2");
        assert!(updated.hard_filters.free_only);

        // Delete default profile promotes another profile to default
        assert!(db.delete_scoring_profile(updated.id).await.unwrap());
        let after_del = db.list_scoring_profiles().await.unwrap();
        assert_eq!(after_del.len(), 2);
        assert!(after_del.iter().any(|p| p.is_default));
    }
}
