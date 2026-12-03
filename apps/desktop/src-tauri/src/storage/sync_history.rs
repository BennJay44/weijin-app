use chrono::Utc;
use serde::Serialize;
use sqlx::{FromRow, SqlitePool};
use uuid::Uuid;

use crate::domain::ContentPlatform;

use super::StorageError;

#[derive(Debug, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SyncStatusView {
    pub platform: String,
    pub status: String,
    pub imported_count: i64,
    pub source_count: i64,
    pub warning_count: i64,
    pub error_code: Option<String>,
    pub finished_at: Option<String>,
    pub last_success_at: Option<String>,
}

#[derive(Clone)]
pub(crate) struct SyncHistory {
    pool: SqlitePool,
}

impl SyncHistory {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn start(&self, platform: ContentPlatform) -> Result<String, StorageError> {
        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO sync_runs (id, platform, status, started_at) VALUES (?, ?, 'running', ?)",
        )
        .bind(&id)
        .bind(platform.as_db_value())
        .bind(Utc::now().to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    pub async fn finish(
        &self,
        id: &str,
        outcome: Result<SyncCounts, &str>,
    ) -> Result<(), StorageError> {
        let (status, counts, error_code) = match outcome {
            Ok(counts) if counts.warnings == 0 => ("succeeded", counts, None),
            Ok(counts) => ("partial", counts, counts.warning_code),
            Err(code) => ("failed", SyncCounts::default(), Some(code)),
        };
        sqlx::query(
            r#"
            UPDATE sync_runs
            SET status = ?, imported_count = ?, source_count = ?, warning_count = ?,
                error_code = ?, finished_at = ?
            WHERE id = ?
            "#,
        )
        .bind(status)
        .bind(counts.imported as i64)
        .bind(counts.sources as i64)
        .bind(counts.warnings as i64)
        .bind(error_code)
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn latest(&self) -> Result<Vec<SyncStatusView>, StorageError> {
        Ok(sqlx::query_as::<_, SyncStatusView>(
            r#"
            SELECT run.platform, run.status, run.imported_count, run.source_count,
                   run.warning_count, run.error_code, run.finished_at,
                   (SELECT MAX(finished_at) FROM sync_runs successful
                    WHERE successful.platform = run.platform
                      AND successful.status = 'succeeded') AS last_success_at
            FROM sync_runs run
            WHERE run.platform IS NOT NULL
              AND run.rowid = (SELECT latest.rowid FROM sync_runs latest
                                WHERE latest.platform = run.platform
                                ORDER BY latest.started_at DESC, latest.rowid DESC LIMIT 1)
            ORDER BY run.platform
            "#,
        )
        .fetch_all(&self.pool)
        .await?)
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct SyncCounts {
    pub imported: usize,
    pub sources: usize,
    pub warnings: usize,
    pub warning_code: Option<&'static str>,
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::storage::Database;

    use super::*;

    #[tokio::test]
    async fn latest_result_and_last_success_are_recoverable_after_reopen() {
        let path: PathBuf = std::env::temp_dir().join(format!("weijin-sync-{}.db", Uuid::new_v4()));
        let database = Database::connect(&path).await.unwrap();
        let history = database.sync_history();

        let first = history.start(ContentPlatform::Bilibili).await.unwrap();
        history
            .finish(
                &first,
                Ok(SyncCounts {
                    imported: 5,
                    sources: 1,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
        let success = history.latest().await.unwrap()[0].last_success_at.clone();
        assert!(success.is_some());

        let next = history.start(ContentPlatform::Bilibili).await.unwrap();
        history
            .finish(
                &next,
                Ok(SyncCounts {
                    imported: 2,
                    sources: 1,
                    warnings: 1,
                    warning_code: Some("incomplete_snapshot"),
                }),
            )
            .await
            .unwrap();
        let other = history.start(ContentPlatform::Douyin).await.unwrap();
        history.finish(&other, Err("rate_limited")).await.unwrap();
        let interrupted = history.start(ContentPlatform::Zhihu).await.unwrap();

        database.pool.close().await;
        let reopened = Database::connect(&path).await.unwrap();
        let rows = reopened.sync_history().latest().await.unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(
            (&*rows[0].platform, &*rows[0].status),
            ("bilibili", "partial")
        );
        assert_eq!(rows[0].error_code.as_deref(), Some("incomplete_snapshot"));
        assert_eq!(rows[0].imported_count, 2);
        assert_eq!(rows[0].last_success_at, success);
        assert_eq!((&*rows[1].platform, &*rows[1].status), ("douyin", "failed"));
        assert_eq!(rows[1].error_code.as_deref(), Some("rate_limited"));
        assert_eq!((&*rows[2].platform, &*rows[2].status), ("zhihu", "running"));
        assert!(rows[2].finished_at.is_none());
        reopened
            .sync_history()
            .finish(&interrupted, Err("interrupted"))
            .await
            .unwrap();
        reopened.pool.close().await;
        std::fs::remove_file(path).unwrap();
    }
}
