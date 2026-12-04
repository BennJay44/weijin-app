use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{FromRow, SqlitePool};

use crate::domain::{
    AiProviderSettings, AnalysisCandidate, AnalysisQuality, CURRENT_ANALYSIS_VERSION,
    ContentPlatform,
};

use super::StorageError;

pub struct AnalysisStart<'a> {
    pub video_id: &'a str,
    pub source_kind: &'a str,
    pub source_hash: &'a str,
    pub provider: &'a str,
    pub model: &'a str,
    pub quality: AnalysisQuality,
    pub now: DateTime<Utc>,
}

pub struct AnalysisCompletion<'a> {
    pub analysis_id: &'a str,
    pub video_id: &'a str,
    pub short_summary: &'a str,
    pub overview: &'a str,
    pub key_points: &'a [String],
    pub worth_watching: &'a str,
    pub tags: &'a [String],
    pub now: DateTime<Utc>,
}

#[async_trait]
pub trait AnalysisRepository: Send + Sync {
    async fn get_ai_settings(&self) -> Result<Option<AiProviderSettings>, StorageError>;
    async fn save_ai_settings(
        &self,
        settings: &AiProviderSettings,
        now: DateTime<Utc>,
    ) -> Result<(), StorageError>;
    async fn list_analysis_candidates(
        &self,
        limit: u32,
    ) -> Result<Vec<AnalysisCandidate>, StorageError>;
    async fn get_analysis_candidate(
        &self,
        item_id: &str,
    ) -> Result<AnalysisCandidate, StorageError>;
    async fn start_analysis(&self, input: AnalysisStart<'_>) -> Result<String, StorageError>;
    async fn complete_analysis(&self, input: AnalysisCompletion<'_>) -> Result<(), StorageError>;
    async fn fail_analysis(
        &self,
        analysis_id: &str,
        error_code: &str,
        now: DateTime<Utc>,
    ) -> Result<(), StorageError>;
}

#[derive(Clone)]
pub struct SqliteAnalysisRepository {
    pool: SqlitePool,
}

impl SqliteAnalysisRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[derive(FromRow)]
struct SettingsRow {
    provider: String,
    base_url: String,
    model: String,
    secret_ref: String,
    enabled: bool,
    consent_granted: bool,
}

#[derive(FromRow)]
struct CandidateRow {
    item_id: String,
    video_id: String,
    platform: String,
    external_id: String,
    title: String,
    creator: String,
    description: String,
    platform_tags_json: String,
    current_source_hash: Option<String>,
    current_provider: Option<String>,
    current_model: Option<String>,
    current_quality: Option<String>,
}

#[async_trait]
impl AnalysisRepository for SqliteAnalysisRepository {
    async fn get_ai_settings(&self) -> Result<Option<AiProviderSettings>, StorageError> {
        let row = sqlx::query_as::<_, SettingsRow>(
            "SELECT provider, base_url, model, keychain_account AS secret_ref, enabled, consent_granted FROM ai_settings WHERE id = 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|row| AiProviderSettings {
            provider: row.provider,
            base_url: row.base_url,
            model: row.model,
            secret_ref: row.secret_ref,
            enabled: row.enabled,
            consent_granted: row.consent_granted,
        }))
    }

    async fn save_ai_settings(
        &self,
        settings: &AiProviderSettings,
        now: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        sqlx::query(
            r#"
            INSERT INTO ai_settings (
                id, provider, base_url, model, keychain_account, enabled, consent_granted, updated_at
            ) VALUES (1, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET
                provider = excluded.provider,
                base_url = excluded.base_url,
                model = excluded.model,
                keychain_account = excluded.keychain_account,
                enabled = excluded.enabled,
                consent_granted = excluded.consent_granted,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(&settings.provider)
        .bind(&settings.base_url)
        .bind(&settings.model)
        .bind(&settings.secret_ref)
        .bind(settings.enabled)
        .bind(settings.consent_granted)
        .bind(now.to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_analysis_candidates(
        &self,
        limit: u32,
    ) -> Result<Vec<AnalysisCandidate>, StorageError> {
        let rows = sqlx::query_as::<_, CandidateRow>(
            r#"
            SELECT
                le.id AS item_id,
                v.id AS video_id,
                v.platform,
                v.external_id,
                v.title,
                v.creator,
                v.description,
                v.platform_tags_json,
                a.source_hash AS current_source_hash,
                a.provider AS current_provider,
                a.model AS current_model,
                a.quality_level AS current_quality
            FROM videos v
            JOIN library_entries le ON le.video_id = v.id
            LEFT JOIN analyses a ON a.video_id = v.id
                AND a.is_current = 1
                AND a.status = 'complete'
                AND (a.analysis_version = ? OR a.provider = 'fixture')
            WHERE v.availability = 'available' AND v.is_demo = 0
            ORDER BY
                CASE WHEN a.id IS NULL THEN 0 ELSE 1 END,
                le.last_saved_at DESC,
                v.id ASC
            LIMIT ?
            "#,
        )
        .bind(CURRENT_ANALYSIS_VERSION)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(row_to_analysis_candidate).collect()
    }

    async fn get_analysis_candidate(
        &self,
        item_id: &str,
    ) -> Result<AnalysisCandidate, StorageError> {
        let row = sqlx::query_as::<_, CandidateRow>(
            r#"
            SELECT
                le.id AS item_id,
                v.id AS video_id,
                v.platform,
                v.external_id,
                v.title,
                v.creator,
                v.description,
                v.platform_tags_json,
                a.source_hash AS current_source_hash,
                a.provider AS current_provider,
                a.model AS current_model,
                a.quality_level AS current_quality
            FROM library_entries le
            JOIN videos v ON v.id = le.video_id
            LEFT JOIN analyses a ON a.video_id = v.id
                AND a.is_current = 1
                AND a.status = 'complete'
                AND (a.analysis_version = ? OR a.provider = 'fixture')
            WHERE le.id = ? AND v.availability = 'available' AND v.is_demo = 0
            "#,
        )
        .bind(CURRENT_ANALYSIS_VERSION)
        .bind(item_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::NotFound)?;
        row_to_analysis_candidate(row)
    }

    async fn start_analysis(&self, input: AnalysisStart<'_>) -> Result<String, StorageError> {
        let proposed_id = uuid::Uuid::new_v4().to_string();
        let now = input.now.to_rfc3339();
        sqlx::query(
            r#"
            INSERT INTO analyses (
                id, video_id, source_kind, source_hash, provider, model,
                tags_json, quality_level, status, analysis_version,
                is_current, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, '[]', ?, 'pending', ?, 0, ?, ?)
            ON CONFLICT(video_id, source_hash, provider, model) DO UPDATE SET
                status = 'pending',
                updated_at = excluded.updated_at
            WHERE NOT (analyses.is_current = 1 AND analyses.status = 'complete')
            "#,
        )
        .bind(&proposed_id)
        .bind(input.video_id)
        .bind(input.source_kind)
        .bind(input.source_hash)
        .bind(input.provider)
        .bind(input.model)
        .bind(input.quality.as_db_value())
        .bind(CURRENT_ANALYSIS_VERSION)
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        let analysis_id = sqlx::query_scalar(
            "SELECT id FROM analyses WHERE video_id = ? AND source_hash = ? AND provider = ? AND model = ?",
        )
        .bind(input.video_id)
        .bind(input.source_hash)
        .bind(input.provider)
        .bind(input.model)
        .fetch_one(&self.pool)
        .await?;
        Ok(analysis_id)
    }

    async fn complete_analysis(&self, input: AnalysisCompletion<'_>) -> Result<(), StorageError> {
        let mut transaction = self.pool.begin().await?;
        sqlx::query("UPDATE analyses SET is_current = 0 WHERE video_id = ? AND is_current = 1")
            .bind(input.video_id)
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            r#"
            UPDATE analyses
            SET summary = ?, overview = ?, key_points_json = ?, worth_watching = ?,
                tags_json = ?, status = 'complete',
                is_current = 1, updated_at = ?
            WHERE id = ? AND video_id = ?
            "#,
        )
        .bind(input.short_summary)
        .bind(input.overview)
        .bind(serde_json::to_string(input.key_points)?)
        .bind(input.worth_watching)
        .bind(serde_json::to_string(input.tags)?)
        .bind(input.now.to_rfc3339())
        .bind(input.analysis_id)
        .bind(input.video_id)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    async fn fail_analysis(
        &self,
        analysis_id: &str,
        error_code: &str,
        now: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        sqlx::query("UPDATE analyses SET status = 'failed', updated_at = ? WHERE id = ? AND NOT (is_current = 1 AND status = 'complete')")
            .bind(now.to_rfc3339())
            .bind(analysis_id)
            .execute(&self.pool)
            .await?;

        // 只记录安全的错误分类，不把上游正文或密钥写入数据库。
        tracing::warn!(analysis_id, error_code, "内容分析失败");
        Ok(())
    }
}

fn row_to_analysis_candidate(row: CandidateRow) -> Result<AnalysisCandidate, StorageError> {
    let platform_tags = serde_json::from_str(&row.platform_tags_json)
        .map_err(|error| StorageError::InvalidData(format!("平台标签解析失败: {error}")))?;
    Ok(AnalysisCandidate {
        item_id: row.item_id,
        video_id: row.video_id,
        platform: ContentPlatform::from_db_value(&row.platform)
            .ok_or_else(|| StorageError::InvalidData(format!("未知内容平台: {}", row.platform)))?,
        external_id: row.external_id,
        title: row.title,
        creator: row.creator,
        description: row.description,
        platform_tags,
        current_source_hash: row.current_source_hash,
        current_provider: row.current_provider,
        current_model: row.current_model,
        current_quality: row
            .current_quality
            .as_deref()
            .map(AnalysisQuality::from_db_value),
    })
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::storage::{Database, LibraryRepository};

    #[tokio::test]
    async fn settings_schema_keeps_api_key_out_of_sqlite() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        let repository = database.analysis_repository();
        repository
            .save_ai_settings(
                &AiProviderSettings {
                    provider: "deepseek".to_owned(),
                    base_url: "https://api.deepseek.com".to_owned(),
                    model: "deepseek-v4-flash".to_owned(),
                    secret_ref: "local-file:deepseek-api-key".to_owned(),
                    enabled: true,
                    consent_granted: true,
                },
                Utc::now(),
            )
            .await
            .expect("应保存脱敏设置");

        let api_key_columns: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('ai_settings') WHERE name = 'api_key'",
        )
        .fetch_one(&database.pool)
        .await
        .expect("应检查表结构");
        assert_eq!(api_key_columns, 0);
    }

    #[tokio::test]
    async fn failed_reanalysis_keeps_previous_current_summary() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        database.seed_demo_data().await.expect("应导入固定内容");
        sqlx::query("UPDATE videos SET is_demo = 0")
            .execute(&database.pool)
            .await
            .unwrap();
        let analysis_repository = database.analysis_repository();
        let library_repository = database.repository();
        let candidates = analysis_repository
            .list_analysis_candidates(1)
            .await
            .expect("应读取候选");
        let candidate = candidates.first().expect("应有候选");
        let before = library_repository
            .list_eligible(Utc::now(), Some(Utc::now() - chrono::Duration::days(5)))
            .await
            .expect("应读取原动态");
        let previous_summary = before
            .iter()
            .find(|item| item.summary.is_some())
            .and_then(|item| item.summary.clone())
            .expect("演示数据应有旧摘要");

        let analysis_id = analysis_repository
            .start_analysis(AnalysisStart {
                video_id: &candidate.video_id,
                source_kind: "metadata",
                source_hash: "metadata:sha256:new-source",
                provider: "deepseek",
                model: "deepseek-v4-flash",
                quality: AnalysisQuality::Limited,
                now: Utc::now(),
            })
            .await
            .expect("应创建待分析记录");
        analysis_repository
            .fail_analysis(&analysis_id, "network_error", Utc::now())
            .await
            .expect("应记录失败");

        let after = library_repository
            .list_eligible(Utc::now(), Some(Utc::now() - chrono::Duration::days(5)))
            .await
            .expect("应读取失败后动态");
        assert!(
            after
                .iter()
                .any(|item| item.summary.as_deref() == Some(&previous_summary))
        );
    }

    #[tokio::test]
    async fn structured_analysis_round_trips_to_recall_detail() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        database.seed_demo_data().await.expect("应导入固定内容");
        sqlx::query("UPDATE videos SET is_demo = 0")
            .execute(&database.pool)
            .await
            .unwrap();
        let analysis_repository = database.analysis_repository();
        let library_repository = database.repository();
        let candidate = analysis_repository
            .list_analysis_candidates(1)
            .await
            .expect("应读取候选")
            .remove(0);
        let entry_id: String =
            sqlx::query_scalar("SELECT id FROM library_entries WHERE video_id = ?")
                .bind(&candidate.video_id)
                .fetch_one(&database.pool)
                .await
                .expect("应读取内容 ID");
        let analysis_id = analysis_repository
            .start_analysis(AnalysisStart {
                video_id: &candidate.video_id,
                source_kind: "bilibili_ai_subtitle",
                source_hash: "bilibili_ai_subtitle:sha256:test-v2",
                provider: "deepseek",
                model: "deepseek-v4-flash",
                quality: AnalysisQuality::Full,
                now: Utc::now(),
            })
            .await
            .expect("应创建结构化分析");
        analysis_repository
            .complete_analysis(AnalysisCompletion {
                analysis_id: &analysis_id,
                video_id: &candidate.video_id,
                short_summary: "短摘要",
                overview: "系统概览",
                key_points: &[
                    "要点一".to_owned(),
                    "要点二".to_owned(),
                    "要点三".to_owned(),
                ],
                worth_watching: "适合建立完整框架",
                tags: &["AI".to_owned()],
                now: Utc::now(),
            })
            .await
            .expect("应完成结构化分析");

        let detail = library_repository
            .get_recall_detail(&entry_id)
            .await
            .expect("应读取推荐详情");
        assert_eq!(detail.overview.as_deref(), Some("系统概览"));
        assert_eq!(detail.key_points.len(), 3);
        assert_eq!(
            detail.source_kind,
            crate::domain::AnalysisSourceKind::BilibiliAiSubtitle
        );
    }

    #[tokio::test]
    async fn selected_item_resolves_exact_analysis_candidate() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        database.seed_demo_data().await.expect("应导入固定内容");
        sqlx::query("UPDATE videos SET is_demo = 0")
            .execute(&database.pool)
            .await
            .unwrap();
        let repository = database.analysis_repository();

        let candidate = repository
            .get_analysis_candidate("entry-recent")
            .await
            .expect("应读取选中内容的分析候选");
        assert_eq!(candidate.video_id, "video-recent");
        assert!(matches!(
            repository.get_analysis_candidate("missing-entry").await,
            Err(StorageError::NotFound)
        ));
    }
}
