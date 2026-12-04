use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use sqlx::{FromRow, SqlitePool};

use crate::domain::{AnalysisQuality, CURRENT_ANALYSIS_VERSION};

use super::StorageError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalysisJob {
    pub id: String,
    pub item_id: String,
    pub attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalysisQueueStatus {
    pub total_count: u32,
    pub completed_count: u32,
    pub queued_count: u32,
    pub running_count: u32,
    pub failed_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalysisCardUpdate {
    pub item_id: String,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub analysis_quality: AnalysisQuality,
}

impl AnalysisQueueStatus {
    pub fn remaining_count(&self) -> u32 {
        self.total_count.saturating_sub(self.completed_count)
    }
}

#[async_trait]
pub trait AnalysisJobRepository: Send + Sync {
    async fn enqueue_incomplete(&self, now: DateTime<Utc>) -> Result<u64, StorageError>;
    async fn prioritize_items(
        &self,
        item_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<u64, StorageError>;
    async fn claim_next(
        &self,
        now: DateTime<Utc>,
        lease_until: DateTime<Utc>,
    ) -> Result<Option<AnalysisJob>, StorageError>;
    async fn complete_job(&self, job_id: &str, now: DateTime<Utc>) -> Result<(), StorageError>;
    async fn complete_item(&self, item_id: &str, now: DateTime<Utc>) -> Result<(), StorageError>;
    async fn retry_job(
        &self,
        job_id: &str,
        error_code: &str,
        available_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), StorageError>;
    async fn fail_job(
        &self,
        job_id: &str,
        error_code: &str,
        now: DateTime<Utc>,
    ) -> Result<(), StorageError>;
    async fn release_claim(&self, job_id: &str, now: DateTime<Utc>) -> Result<(), StorageError>;
    async fn reset_failed(&self, now: DateTime<Utc>) -> Result<u64, StorageError>;
    async fn status(&self) -> Result<AnalysisQueueStatus, StorageError>;
    async fn card_updates(
        &self,
        item_ids: &[String],
    ) -> Result<Vec<AnalysisCardUpdate>, StorageError>;
}

#[derive(Clone)]
pub struct SqliteAnalysisJobRepository {
    pool: SqlitePool,
}

impl SqliteAnalysisJobRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[derive(FromRow)]
struct AnalysisJobRow {
    id: String,
    item_id: String,
    attempts: i64,
}

#[derive(FromRow)]
struct QueueCountsRow {
    queued_count: i64,
    running_count: i64,
    failed_count: i64,
}

#[derive(FromRow)]
struct CardUpdateRow {
    item_id: String,
    summary: Option<String>,
    tags_json: String,
    analysis_quality: String,
}

#[async_trait]
impl AnalysisJobRepository for SqliteAnalysisJobRepository {
    async fn enqueue_incomplete(&self, now: DateTime<Utc>) -> Result<u64, StorageError> {
        let kind = analysis_job_kind();
        let prefix = format!("{kind}:");
        let now = now.to_rfc3339();
        let mut transaction = self.pool.begin().await?;
        let inserted = sqlx::query(
            r#"
            INSERT OR IGNORE INTO jobs (
                id, kind, payload_json, status, attempts, available_at,
                lease_expires_at, last_error_code, created_at, updated_at
            )
            SELECT
                ? || le.id,
                ?,
                json_object('itemId', le.id),
                'queued',
                0,
                ?,
                NULL,
                NULL,
                ?,
                ?
            FROM library_entries le
            JOIN videos v ON v.id = le.video_id
            WHERE v.availability = 'available' AND v.is_demo = 0
              AND NOT EXISTS (
                  SELECT 1
                  FROM analyses a
                  WHERE a.video_id = v.id
                    AND a.is_current = 1
                    AND a.status = 'complete'
                    AND (a.analysis_version = ? OR a.provider = 'fixture')
              )
            "#,
        )
        .bind(&prefix)
        .bind(&kind)
        .bind(&now)
        .bind(&now)
        .bind(&now)
        .bind(CURRENT_ANALYSIS_VERSION)
        .execute(&mut *transaction)
        .await?;

        // 任务状态只是调度投影，可信分析才是完成的真实来源。
        // 如果旧版客户端曾误将任务结清，启动时只修复缺少当前可信结果的记录。
        sqlx::query(
            r#"
            UPDATE jobs
            SET status = 'queued',
                attempts = 0,
                available_at = ?,
                lease_expires_at = NULL,
                last_error_code = NULL,
                updated_at = ?
            WHERE kind = ?
              AND status = 'completed'
              AND EXISTS (
                  SELECT 1
                  FROM library_entries le
                  JOIN videos v ON v.id = le.video_id
                  WHERE jobs.id = ? || le.id
                    AND v.availability = 'available' AND v.is_demo = 0
                    AND NOT EXISTS (
                        SELECT 1
                        FROM analyses a
                        WHERE a.video_id = v.id
                          AND a.is_current = 1
                          AND a.status = 'complete'
                          AND (a.analysis_version = ? OR a.provider = 'fixture')
                    )
              )
            "#,
        )
        .bind(&now)
        .bind(&now)
        .bind(&kind)
        .bind(&prefix)
        .bind(CURRENT_ANALYSIS_VERSION)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(inserted.rows_affected())
    }

    async fn prioritize_items(
        &self,
        item_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<u64, StorageError> {
        self.enqueue_incomplete(now).await?;
        let prefix = format!("{}:", analysis_job_kind());
        let mut updated = 0;
        let priority_base = now - Duration::days(1);
        for (position, item_id) in item_ids.iter().enumerate() {
            let job_id = format!("{prefix}{item_id}");
            let available_at = (priority_base + Duration::seconds(position as i64)).to_rfc3339();
            let result = sqlx::query(
                r#"
                UPDATE jobs
                SET available_at = ?, updated_at = ?
                WHERE id = ? AND status = 'queued'
                "#,
            )
            .bind(available_at)
            .bind(now.to_rfc3339())
            .bind(job_id)
            .execute(&self.pool)
            .await?;
            updated += result.rows_affected();
        }
        Ok(updated)
    }

    async fn claim_next(
        &self,
        now: DateTime<Utc>,
        lease_until: DateTime<Utc>,
    ) -> Result<Option<AnalysisJob>, StorageError> {
        let kind = analysis_job_kind();
        let now_text = now.to_rfc3339();
        sqlx::query(
            r#"
            UPDATE jobs
            SET status = 'queued', lease_expires_at = NULL, updated_at = ?
            WHERE kind = ? AND status = 'running' AND lease_expires_at <= ?
            "#,
        )
        .bind(&now_text)
        .bind(&kind)
        .bind(&now_text)
        .execute(&self.pool)
        .await?;

        let row = sqlx::query_as::<_, AnalysisJobRow>(
            r#"
            UPDATE jobs
            SET status = 'running',
                attempts = attempts + 1,
                lease_expires_at = ?,
                updated_at = ?
            WHERE id = (
                SELECT id
                FROM jobs
                WHERE kind = ? AND status = 'queued' AND available_at <= ?
                  AND EXISTS (
                      SELECT 1 FROM library_entries le JOIN videos v ON v.id = le.video_id
                      WHERE le.id = json_extract(jobs.payload_json, '$.itemId')
                        AND v.is_demo = 0 AND v.availability = 'available'
                  )
                ORDER BY available_at ASC, created_at ASC, id ASC
                LIMIT 1
            )
            RETURNING id, json_extract(payload_json, '$.itemId') AS item_id, attempts
            "#,
        )
        .bind(lease_until.to_rfc3339())
        .bind(&now_text)
        .bind(kind)
        .bind(&now_text)
        .fetch_optional(&self.pool)
        .await?;

        row.map(|row| {
            let attempts = u32::try_from(row.attempts)
                .map_err(|_| StorageError::InvalidData("任务重试次数无效".to_owned()))?;
            Ok(AnalysisJob {
                id: row.id,
                item_id: row.item_id,
                attempts,
            })
        })
        .transpose()
    }

    async fn complete_job(&self, job_id: &str, now: DateTime<Utc>) -> Result<(), StorageError> {
        update_job_status(&self.pool, job_id, "completed", None, None, now).await
    }

    async fn complete_item(&self, item_id: &str, now: DateTime<Utc>) -> Result<(), StorageError> {
        let job_id = format!("{}:{item_id}", analysis_job_kind());
        sqlx::query(
            r#"
            UPDATE jobs
            SET status = 'completed',
                lease_expires_at = NULL,
                last_error_code = NULL,
                updated_at = ?
            WHERE id = ?
            "#,
        )
        .bind(now.to_rfc3339())
        .bind(job_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn retry_job(
        &self,
        job_id: &str,
        error_code: &str,
        available_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        update_job_status(
            &self.pool,
            job_id,
            "queued",
            Some(error_code),
            Some(available_at),
            now,
        )
        .await
    }

    async fn fail_job(
        &self,
        job_id: &str,
        error_code: &str,
        now: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        update_job_status(&self.pool, job_id, "failed", Some(error_code), None, now).await
    }

    async fn release_claim(&self, job_id: &str, now: DateTime<Utc>) -> Result<(), StorageError> {
        sqlx::query(
            "UPDATE jobs SET status = 'queued', attempts = MAX(attempts - 1, 0),
                lease_expires_at = NULL, updated_at = ? WHERE id = ? AND status = 'running'",
        )
        .bind(now.to_rfc3339())
        .bind(job_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn reset_failed(&self, now: DateTime<Utc>) -> Result<u64, StorageError> {
        let timestamp = now.to_rfc3339();
        let rows = sqlx::query(
            r#"
            UPDATE jobs SET status = 'queued', attempts = 0, available_at = ?, updated_at = ?,
                lease_expires_at = NULL, last_error_code = NULL
            WHERE kind = ? AND status = 'failed' AND EXISTS (
                SELECT 1 FROM library_entries le JOIN videos v ON v.id = le.video_id
                WHERE le.id = json_extract(jobs.payload_json, '$.itemId')
                  AND v.is_demo = 0 AND v.availability = 'available'
            )
            "#,
        )
        .bind(&timestamp)
        .bind(&timestamp)
        .bind(analysis_job_kind())
        .execute(&self.pool)
        .await?;
        Ok(rows.rows_affected())
    }

    async fn status(&self) -> Result<AnalysisQueueStatus, StorageError> {
        let total_count: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(*)
            FROM library_entries le
            JOIN videos v ON v.id = le.video_id
            WHERE v.availability = 'available' AND v.is_demo = 0
            "#,
        )
        .fetch_one(&self.pool)
        .await?;
        let completed_count: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(DISTINCT le.id)
            FROM library_entries le
            JOIN videos v ON v.id = le.video_id
            JOIN analyses a ON a.video_id = v.id
            WHERE v.availability = 'available' AND v.is_demo = 0
              AND a.is_current = 1
              AND a.status = 'complete'
              AND (a.analysis_version = ? OR a.provider = 'fixture')
            "#,
        )
        .bind(CURRENT_ANALYSIS_VERSION)
        .fetch_one(&self.pool)
        .await?;
        let counts = sqlx::query_as::<_, QueueCountsRow>(
            r#"
            SELECT
                COALESCE(SUM(CASE WHEN status = 'queued' THEN 1 ELSE 0 END), 0) AS queued_count,
                COALESCE(SUM(CASE WHEN status = 'running' THEN 1 ELSE 0 END), 0) AS running_count,
                COALESCE(SUM(CASE WHEN status = 'failed' THEN 1 ELSE 0 END), 0) AS failed_count
            FROM jobs
            WHERE kind = ? AND EXISTS (
                SELECT 1 FROM library_entries le JOIN videos v ON v.id = le.video_id
                WHERE le.id = json_extract(jobs.payload_json, '$.itemId')
                  AND v.is_demo = 0 AND v.availability = 'available'
            )
            "#,
        )
        .bind(analysis_job_kind())
        .fetch_one(&self.pool)
        .await?;
        Ok(AnalysisQueueStatus {
            total_count: checked_count(total_count)?,
            completed_count: checked_count(completed_count)?,
            queued_count: checked_count(counts.queued_count)?,
            running_count: checked_count(counts.running_count)?,
            failed_count: checked_count(counts.failed_count)?,
        })
    }

    async fn card_updates(
        &self,
        item_ids: &[String],
    ) -> Result<Vec<AnalysisCardUpdate>, StorageError> {
        let mut updates = Vec::with_capacity(item_ids.len());
        for item_id in item_ids {
            let row = sqlx::query_as::<_, CardUpdateRow>(
                r#"
                SELECT
                    le.id AS item_id,
                    a.summary,
                    COALESCE(a.tags_json, v.platform_tags_json, '[]') AS tags_json,
                    COALESCE(a.quality_level, 'pending') AS analysis_quality
                FROM library_entries le
                JOIN videos v ON v.id = le.video_id
                LEFT JOIN analyses a ON a.video_id = v.id
                    AND a.is_current = 1
                    AND a.status = 'complete'
                    AND (a.analysis_version = ? OR a.provider = 'fixture')
                WHERE le.id = ?
                "#,
            )
            .bind(CURRENT_ANALYSIS_VERSION)
            .bind(item_id)
            .fetch_optional(&self.pool)
            .await?;
            if let Some(row) = row {
                updates.push(AnalysisCardUpdate {
                    item_id: row.item_id,
                    summary: row.summary,
                    tags: serde_json::from_str(&row.tags_json)?,
                    analysis_quality: AnalysisQuality::from_db_value(&row.analysis_quality),
                });
            }
        }
        Ok(updates)
    }
}

fn analysis_job_kind() -> String {
    format!("analysis:{CURRENT_ANALYSIS_VERSION}")
}

fn checked_count(value: i64) -> Result<u32, StorageError> {
    u32::try_from(value).map_err(|_| StorageError::InvalidData("任务计数无效".to_owned()))
}

async fn update_job_status(
    pool: &SqlitePool,
    job_id: &str,
    status: &str,
    error_code: Option<&str>,
    available_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Result<(), StorageError> {
    let result = sqlx::query(
        r#"
        UPDATE jobs
        SET status = ?,
            available_at = COALESCE(?, available_at),
            lease_expires_at = NULL,
            last_error_code = ?,
            updated_at = ?
        WHERE id = ?
        "#,
    )
    .bind(status)
    .bind(available_at.map(|value| value.to_rfc3339()))
    .bind(error_code)
    .bind(now.to_rfc3339())
    .bind(job_id)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(StorageError::NotFound);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Database;

    #[tokio::test]
    async fn policy_release_preserves_attempts_and_manual_retry_resets_failed_jobs() {
        let database = Database::in_memory().await.unwrap();
        database.seed_demo_data().await.unwrap();
        sqlx::query("UPDATE videos SET is_demo = 0 WHERE id = 'video-watch-later'")
            .execute(&database.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM analyses WHERE video_id = 'video-watch-later'")
            .execute(&database.pool)
            .await
            .unwrap();
        let jobs = database.analysis_job_repository();
        let now = Utc::now();
        assert_eq!(jobs.enqueue_incomplete(now).await.unwrap(), 1);
        let job = jobs
            .claim_next(now, now + Duration::minutes(1))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(job.attempts, 1);
        jobs.release_claim(&job.id, now).await.unwrap();
        let next = jobs
            .claim_next(now, now + Duration::minutes(1))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(next.attempts, 1);
        jobs.fail_job(&job.id, "provider_unavailable", now)
            .await
            .unwrap();
        assert_eq!(jobs.status().await.unwrap().failed_count, 1);
        assert_eq!(jobs.reset_failed(now).await.unwrap(), 1);
        assert_eq!(jobs.reset_failed(now).await.unwrap(), 0);
        assert_eq!(jobs.status().await.unwrap().failed_count, 0);
        assert_eq!(
            jobs.claim_next(now, now + Duration::minutes(1))
                .await
                .unwrap()
                .unwrap()
                .attempts,
            1
        );
    }

    #[tokio::test]
    async fn enqueue_is_idempotent_and_skips_trusted_cached_analysis() {
        let database = Database::in_memory().await.expect("数据库应创建");
        database.seed_demo_data().await.expect("应导入固定内容");
        sqlx::query("UPDATE videos SET is_demo = 0")
            .execute(&database.pool)
            .await
            .unwrap();
        let repository = database.analysis_job_repository();
        let now = Utc::now();

        repository
            .enqueue_incomplete(now)
            .await
            .expect("应检查队列");
        assert_eq!(
            repository.status().await.expect("应读取状态").queued_count,
            0
        );

        sqlx::query(
            "UPDATE analyses SET provider = 'deepseek', analysis_version = 'structured-summary-v2' WHERE video_id = 'video-recent'",
        )
        .execute(&repository.pool)
        .await
        .expect("应模拟旧版分析");

        assert_eq!(repository.enqueue_incomplete(now).await.expect("应入队"), 1);
        assert_eq!(repository.enqueue_incomplete(now).await.expect("应幂等"), 0);
        let status = repository.status().await.expect("应读取状态");
        assert_eq!(status.total_count, 4);
        assert_eq!(status.completed_count, 3);
        assert_eq!(status.queued_count, 1);
        assert_eq!(status.remaining_count(), 1);

        let updates = repository
            .card_updates(&["entry-recent".to_owned(), "entry-watch-later".to_owned()])
            .await
            .expect("应读取卡片更新");
        assert_eq!(updates[0].analysis_quality, AnalysisQuality::Pending);
        assert_eq!(updates[1].analysis_quality, AnalysisQuality::Full);

        sqlx::query("UPDATE analyses SET analysis_version = ? WHERE video_id = 'video-recent'")
            .bind(CURRENT_ANALYSIS_VERSION)
            .execute(&repository.pool)
            .await
            .expect("应模拟当前版本可信结果");
        repository
            .complete_item("entry-recent", now)
            .await
            .expect("应结清可信结果任务");
        repository
            .enqueue_incomplete(now + Duration::minutes(1))
            .await
            .expect("重启时应核对可信缓存");
        let preserved_status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id = ?")
            .bind(format!("{}:entry-recent", analysis_job_kind()))
            .fetch_one(&repository.pool)
            .await
            .expect("应读取可信结果任务");
        assert_eq!(preserved_status, "completed");
    }

    #[tokio::test]
    async fn priority_claim_retry_and_lease_recovery_are_persistent() {
        let database = Database::in_memory().await.expect("数据库应创建");
        database.seed_demo_data().await.expect("应导入固定内容");
        sqlx::query("UPDATE videos SET is_demo = 0")
            .execute(&database.pool)
            .await
            .unwrap();
        let repository = database.analysis_job_repository();
        let now = Utc::now();
        sqlx::query(
            "UPDATE analyses SET provider = 'deepseek', analysis_version = 'structured-summary-v2' WHERE video_id IN ('video-recent', 'video-old-interest')",
        )
        .execute(&repository.pool)
        .await
        .expect("应模拟旧版分析");

        repository.enqueue_incomplete(now).await.expect("应入队");
        repository
            .prioritize_items(&["entry-old-interest".to_owned()], now)
            .await
            .expect("应提高优先级");
        let first = repository
            .claim_next(now, now + Duration::minutes(2))
            .await
            .expect("应领取")
            .expect("应有任务");
        assert_eq!(first.item_id, "entry-old-interest");
        assert_eq!(first.attempts, 1);

        let recovered = repository
            .claim_next(now + Duration::minutes(3), now + Duration::minutes(5))
            .await
            .expect("应恢复租约")
            .expect("应有恢复任务");
        assert_eq!(recovered.id, first.id);
        assert_eq!(recovered.attempts, 2);

        repository
            .retry_job(
                &recovered.id,
                "network_error",
                now + Duration::minutes(10),
                now + Duration::minutes(3),
            )
            .await
            .expect("应保存重试");
        let next = repository
            .claim_next(now + Duration::minutes(4), now + Duration::minutes(6))
            .await
            .expect("应检查未来任务")
            .expect("另一个任务仍应可领取");
        assert_ne!(next.id, recovered.id);

        repository
            .complete_item(&next.item_id, now + Duration::minutes(4))
            .await
            .expect("应持久化手动或选中分析的完成状态");
        let persisted_status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id = ?")
            .bind(&next.id)
            .fetch_one(&repository.pool)
            .await
            .expect("应读取持久化任务");
        assert_eq!(persisted_status, "completed");

        repository
            .enqueue_incomplete(now + Duration::minutes(5))
            .await
            .expect("重启时应核对可信结果");
        let repaired_status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id = ?")
            .bind(&next.id)
            .fetch_one(&repository.pool)
            .await
            .expect("应读取修复后任务");
        assert_eq!(repaired_status, "queued");
    }
}
