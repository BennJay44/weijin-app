use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::{FromRow, SqlitePool};
use thiserror::Error;
use uuid::Uuid;

use crate::domain::{
    AnalysisQuality, AnalysisSourceKind, CURRENT_ANALYSIS_VERSION, ConsumptionState,
    ContentPlatform, FeedView, FeedbackAction, FeedbackMutation, InterestDimension,
    InterestProfileSeed, InterestSignal, ItemOpenOrigin, LibraryFolderView, LibraryItem,
    LibraryPageView, LibraryQuery, NegativeFeedbackReason, RecallDetailView, SourceSnapshot,
    TransitionError, ViewingProgress, apply_feedback, feedback_signals, validate_feedback_reason,
};

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("数据库操作失败")]
    Database(#[from] sqlx::Error),
    #[error("数据库迁移失败")]
    Migration(#[from] sqlx::migrate::MigrateError),
    #[error("内容数据无效: {0}")]
    InvalidData(String),
    #[error("内容不存在")]
    NotFound,
    #[error(transparent)]
    Transition(#[from] TransitionError),
    #[error("演示数据序列化失败")]
    Serialization(#[from] serde_json::Error),
}

#[async_trait]
pub trait LibraryRepository: Send + Sync {
    async fn search_library(
        &self,
        input: &LibraryQuery,
        now: DateTime<Utc>,
    ) -> Result<LibraryPageView, StorageError>;
    async fn list_library_folders(&self) -> Result<Vec<LibraryFolderView>, StorageError>;
    async fn list_eligible(
        &self,
        now: DateTime<Utc>,
        exposed_since: Option<DateTime<Utc>>,
    ) -> Result<Vec<LibraryItem>, StorageError>;
    async fn list_profile_seeds(
        &self,
        since: DateTime<Utc>,
    ) -> Result<Vec<InterestProfileSeed>, StorageError>;
    async fn list_interest_signals(&self) -> Result<Vec<InterestSignal>, StorageError>;
    async fn get_recall_detail(&self, item_id: &str) -> Result<RecallDetailView, StorageError>;
    async fn load_daily_feed(
        &self,
        day: NaiveDate,
        now: DateTime<Utc>,
    ) -> Result<Option<FeedView>, StorageError>;
    async fn record_generation(
        &self,
        feed: &FeedView,
        now: DateTime<Utc>,
        replace: bool,
    ) -> Result<bool, StorageError>;
    async fn record_visibility(
        &self,
        generation_id: &str,
        item_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<(), StorageError>;
    async fn apply_feedback(
        &self,
        item_id: &str,
        action: FeedbackAction,
        defer_days: Option<u32>,
        reason: Option<NegativeFeedbackReason>,
        now: DateTime<Utc>,
        generation_id: Option<&str>,
    ) -> Result<FeedbackMutation, StorageError>;
    async fn undo_feedback(
        &self,
        event_id: &str,
        now: DateTime<Utc>,
    ) -> Result<FeedbackMutation, StorageError>;
    async fn record_open(
        &self,
        item_id: &str,
        now: DateTime<Utc>,
        origin: ItemOpenOrigin<'_>,
    ) -> Result<(), StorageError>;
}

#[async_trait]
pub trait SyncRepository: Send + Sync {
    async fn reconcile_source_snapshot(&self, snapshot: SourceSnapshot)
    -> Result<(), StorageError>;
    async fn update_viewing_progress(
        &self,
        progress: Vec<ViewingProgress>,
        observed_at: DateTime<Utc>,
    ) -> Result<(), StorageError>;
    async fn remove_demo_data(&self) -> Result<(), StorageError>;
}

#[derive(Clone)]
pub struct SqliteLibraryRepository {
    pool: SqlitePool,
}

impl SqliteLibraryRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[derive(FromRow)]
pub(super) struct LibraryRow {
    id: String,
    platform: String,
    external_id: String,
    canonical_url: String,
    title: String,
    creator: String,
    cover_url: Option<String>,
    duration_seconds: i64,
    progress_ratio: f64,
    summary: Option<String>,
    tags_json: String,
    source_values: Option<String>,
    last_saved_at: String,
    last_opened_at: Option<String>,
    exposure_count: i64,
    analysis_quality: String,
}

#[derive(FromRow)]
struct ProfileSeedRow {
    title: String,
    tags_json: String,
    last_saved_at: String,
    last_opened_at: Option<String>,
    recent_open_count: i64,
}

#[derive(FromRow)]
struct InterestSignalRow {
    dimension: String,
    value: String,
    occurrences: i64,
}

#[derive(FromRow)]
struct FeedbackTargetRow {
    state: String,
    deferred_until: Option<String>,
    title: String,
    creator: String,
    tags_json: String,
}

#[derive(FromRow)]
struct UndoFeedbackRow {
    entry_id: String,
    previous_state: Option<String>,
    previous_deferred_until: Option<String>,
    reverted_at: Option<String>,
}

#[derive(FromRow)]
struct RecallDetailRow {
    item_id: String,
    summary: Option<String>,
    overview: Option<String>,
    key_points_json: String,
    worth_watching: Option<String>,
    analysis_quality: String,
    source_kind: String,
}

#[async_trait]
impl LibraryRepository for SqliteLibraryRepository {
    async fn search_library(
        &self,
        input: &LibraryQuery,
        now: DateTime<Utc>,
    ) -> Result<LibraryPageView, StorageError> {
        super::collection::search(&self.pool, input, now).await
    }

    async fn list_library_folders(&self) -> Result<Vec<LibraryFolderView>, StorageError> {
        super::collection::folders(&self.pool).await
    }

    async fn list_eligible(
        &self,
        now: DateTime<Utc>,
        exposed_since: Option<DateTime<Utc>>,
    ) -> Result<Vec<LibraryItem>, StorageError> {
        let exposed_since = exposed_since.map(|value| value.to_rfc3339());
        let rows = sqlx::query_as::<_, LibraryRow>(
            r#"
            SELECT
                le.id,
                v.platform,
                v.external_id,
                v.canonical_url,
                v.title,
                v.creator,
                v.cover_url,
                v.duration_seconds,
                le.progress_ratio,
                a.summary,
                COALESCE(a.tags_json, v.platform_tags_json, '[]') AS tags_json,
                GROUP_CONCAT(sm.source_type || '::' || sm.source_name, '||') AS source_values,
                le.last_saved_at,
                le.last_opened_at,
                (
                    SELECT COUNT(*)
                    FROM recommendation_exposures exposure_count
                    WHERE exposure_count.entry_id = le.id
                ) AS exposure_count,
                COALESCE(a.quality_level, 'pending') AS analysis_quality
            FROM library_entries le
            JOIN videos v ON v.id = le.video_id
            LEFT JOIN analyses a ON a.video_id = v.id AND a.is_current = 1
                AND (a.analysis_version = ? OR a.provider = 'fixture')
            LEFT JOIN source_memberships sm ON sm.entry_id = le.id AND sm.observed = 1
            WHERE le.state = 'pending'
              AND v.availability = 'available'
              AND (le.deferred_until IS NULL OR le.deferred_until <= ?)
              AND (le.last_opened_at IS NULL OR le.last_opened_at <= ?)
              AND (
                  ? IS NULL
                  OR NOT EXISTS (
                      SELECT 1
                      FROM recommendation_exposures recent_exposure
                      WHERE recent_exposure.entry_id = le.id
                        AND recent_exposure.shown_at > ?
                  )
              )
            GROUP BY le.id, v.id, a.id
            ORDER BY le.last_saved_at DESC, le.id ASC
            "#,
        )
        .bind(CURRENT_ANALYSIS_VERSION)
        .bind(now.to_rfc3339())
        .bind((now - chrono::Duration::days(20)).to_rfc3339())
        .bind(&exposed_since)
        .bind(&exposed_since)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(row_to_library_item).collect()
    }

    async fn list_profile_seeds(
        &self,
        since: DateTime<Utc>,
    ) -> Result<Vec<InterestProfileSeed>, StorageError> {
        let since = since.to_rfc3339();
        let rows = sqlx::query_as::<_, ProfileSeedRow>(
            r#"
            SELECT
                v.title,
                COALESCE(a.tags_json, v.platform_tags_json, '[]') AS tags_json,
                le.last_saved_at,
                le.last_opened_at,
                (
                    SELECT COUNT(*)
                    FROM recommendation_exposures opened
                    WHERE opened.entry_id = le.id
                      AND opened.opened_at IS NOT NULL
                      AND opened.opened_at >= ?
                ) AS recent_open_count
            FROM library_entries le
            JOIN videos v ON v.id = le.video_id
            LEFT JOIN analyses a ON a.video_id = v.id AND a.is_current = 1
                AND (a.analysis_version = ? OR a.provider = 'fixture')
            WHERE le.state NOT IN ('not_interested', 'outdated')
              AND (le.last_saved_at >= ? OR le.last_opened_at >= ?)
            ORDER BY le.last_saved_at DESC, le.id ASC
            "#,
        )
        .bind(&since)
        .bind(CURRENT_ANALYSIS_VERSION)
        .bind(&since)
        .bind(&since)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(row_to_profile_seed).collect()
    }

    async fn list_interest_signals(&self) -> Result<Vec<InterestSignal>, StorageError> {
        let rows = sqlx::query_as::<_, InterestSignalRow>(
            r#"
            SELECT
                signal.dimension,
                signal.value,
                COUNT(*) AS occurrences
            FROM feedback_interest_signals signal
            JOIN feedback_events event ON event.id = signal.feedback_event_id
            WHERE event.reverted_at IS NULL
            GROUP BY signal.dimension, signal.value
            ORDER BY signal.dimension ASC, signal.value ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|row| {
                let dimension =
                    InterestDimension::from_db_value(&row.dimension).ok_or_else(|| {
                        StorageError::InvalidData(format!("未知兴趣信号维度: {}", row.dimension))
                    })?;
                let occurrences = u32::try_from(row.occurrences).map_err(|_| {
                    StorageError::InvalidData("兴趣信号次数超出合法范围".to_owned())
                })?;
                Ok(InterestSignal {
                    dimension,
                    value: row.value,
                    occurrences,
                })
            })
            .collect()
    }

    async fn get_recall_detail(&self, item_id: &str) -> Result<RecallDetailView, StorageError> {
        let row = sqlx::query_as::<_, RecallDetailRow>(
            r#"
            SELECT
                le.id AS item_id,
                a.summary,
                a.overview,
                COALESCE(a.key_points_json, '[]') AS key_points_json,
                a.worth_watching,
                COALESCE(a.quality_level, 'pending') AS analysis_quality,
                COALESCE(a.source_kind, 'pending') AS source_kind
            FROM library_entries le
            JOIN videos v ON v.id = le.video_id
            LEFT JOIN analyses a ON a.video_id = v.id AND a.is_current = 1 AND a.status = 'complete'
                AND (a.analysis_version = ? OR a.provider = 'fixture')
            WHERE le.id = ?
            "#,
        )
        .bind(CURRENT_ANALYSIS_VERSION)
        .bind(item_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::NotFound)?;
        let key_points = serde_json::from_str(&row.key_points_json)
            .map_err(|error| StorageError::InvalidData(format!("关键要点解析失败: {error}")))?;

        Ok(RecallDetailView {
            item_id: row.item_id,
            overview: row.overview.or(row.summary),
            key_points,
            worth_watching: row.worth_watching,
            analysis_quality: AnalysisQuality::from_db_value(&row.analysis_quality),
            source_kind: AnalysisSourceKind::from_db_value(&row.source_kind),
        })
    }

    async fn load_daily_feed(
        &self,
        day: NaiveDate,
        now: DateTime<Utc>,
    ) -> Result<Option<FeedView>, StorageError> {
        super::daily_recall::load(&self.pool, day, now).await
    }

    async fn record_generation(
        &self,
        feed: &FeedView,
        now: DateTime<Utc>,
        replace: bool,
    ) -> Result<bool, StorageError> {
        super::daily_recall::save(&self.pool, feed, now, replace).await
    }

    async fn record_visibility(
        &self,
        generation_id: &str,
        item_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        super::daily_recall::record_visibility(&self.pool, generation_id, item_ids, now).await
    }

    async fn apply_feedback(
        &self,
        item_id: &str,
        action: FeedbackAction,
        defer_days: Option<u32>,
        reason: Option<NegativeFeedbackReason>,
        now: DateTime<Utc>,
        generation_id: Option<&str>,
    ) -> Result<FeedbackMutation, StorageError> {
        let mut transaction = self.pool.begin().await?;
        if let Some(generation_id) = generation_id {
            let member: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM recommendation_batch_items WHERE generation_id = ? AND entry_id = ?)",
            )
            .bind(generation_id)
            .bind(item_id)
            .fetch_one(&mut *transaction)
            .await?;
            if !member {
                return Err(StorageError::NotFound);
            }
        }
        let target = sqlx::query_as::<_, FeedbackTargetRow>(
            r#"
            SELECT
                le.state,
                le.deferred_until,
                v.title,
                v.creator,
                COALESCE(a.tags_json, v.platform_tags_json, '[]') AS tags_json
            FROM library_entries le
            JOIN videos v ON v.id = le.video_id
            LEFT JOIN analyses a ON a.video_id = v.id AND a.is_current = 1
                AND (a.analysis_version = ? OR a.provider = 'fixture')
            WHERE le.id = ?
            "#,
        )
        .bind(CURRENT_ANALYSIS_VERSION)
        .bind(item_id)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(StorageError::NotFound)?;
        let current = ConsumptionState::from_db_value(&target.state)?;
        let normalized_reason = validate_feedback_reason(action, reason)?;
        let outcome = apply_feedback(current, action, now, defer_days)?;
        let deferred_until = outcome.deferred_until.map(|value| value.to_rfc3339());
        let event_id = Uuid::new_v4().to_string();

        sqlx::query(
            r#"
            UPDATE library_entries
            SET state = ?, deferred_until = ?, updated_at = ?
            WHERE id = ?
            "#,
        )
        .bind(outcome.state.as_db_value())
        .bind(&deferred_until)
        .bind(now.to_rfc3339())
        .bind(item_id)
        .execute(&mut *transaction)
        .await?;

        sqlx::query(
            r#"
            INSERT INTO feedback_events (
                id, entry_id, action, deferred_until, reason_kind,
                previous_state, previous_deferred_until, created_at, generation_id
            )
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&event_id)
        .bind(item_id)
        .bind(action.as_db_value())
        .bind(&deferred_until)
        .bind((action == FeedbackAction::NotInterested).then(|| normalized_reason.as_db_value()))
        .bind(&target.state)
        .bind(&target.deferred_until)
        .bind(now.to_rfc3339())
        .bind(generation_id)
        .execute(&mut *transaction)
        .await?;

        if action == FeedbackAction::NotInterested {
            let tags: Vec<String> = serde_json::from_str(&target.tags_json)
                .map_err(|error| StorageError::InvalidData(format!("反馈标签解析失败: {error}")))?;
            for signal in feedback_signals(normalized_reason, &target.title, &target.creator, &tags)
            {
                sqlx::query(
                    r#"
                    INSERT INTO feedback_interest_signals (
                        id, feedback_event_id, entry_id, dimension, value, weight, created_at
                    ) VALUES (?, ?, ?, ?, ?, ?, ?)
                    "#,
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&event_id)
                .bind(item_id)
                .bind(signal.dimension.as_db_value())
                .bind(signal.value)
                .bind(signal.weight)
                .bind(now.to_rfc3339())
                .execute(&mut *transaction)
                .await?;
            }
        }

        transaction.commit().await?;
        Ok(FeedbackMutation {
            event_id,
            item_id: item_id.to_owned(),
            state: outcome.state,
            deferred_until: outcome.deferred_until,
        })
    }

    async fn undo_feedback(
        &self,
        event_id: &str,
        now: DateTime<Utc>,
    ) -> Result<FeedbackMutation, StorageError> {
        let mut transaction = self.pool.begin().await?;
        let event = sqlx::query_as::<_, UndoFeedbackRow>(
            r#"
            SELECT entry_id, previous_state, previous_deferred_until, reverted_at
            FROM feedback_events
            WHERE id = ?
            "#,
        )
        .bind(event_id)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(StorageError::NotFound)?;

        if event.reverted_at.is_some() {
            return Err(StorageError::Transition(
                TransitionError::FeedbackAlreadyReverted,
            ));
        }

        let newer_count: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(*)
            FROM feedback_events newer
            JOIN feedback_events current ON current.id = ?
            WHERE newer.entry_id = current.entry_id
              AND newer.created_at > current.created_at
              AND newer.reverted_at IS NULL
            "#,
        )
        .bind(event_id)
        .fetch_one(&mut *transaction)
        .await?;
        if newer_count > 0 {
            return Err(StorageError::Transition(TransitionError::FeedbackNotLatest));
        }

        let previous_state = event
            .previous_state
            .ok_or_else(|| StorageError::InvalidData("旧反馈缺少可撤销状态".to_owned()))?;
        let state = ConsumptionState::from_db_value(&previous_state)?;
        let deferred_until = event
            .previous_deferred_until
            .as_deref()
            .map(DateTime::parse_from_rfc3339)
            .transpose()
            .map_err(|error| StorageError::InvalidData(format!("撤销延期时间解析失败: {error}")))?
            .map(|value| value.with_timezone(&Utc));

        sqlx::query(
            "UPDATE library_entries SET state = ?, deferred_until = ?, updated_at = ? WHERE id = ?",
        )
        .bind(state.as_db_value())
        .bind(event.previous_deferred_until)
        .bind(now.to_rfc3339())
        .bind(&event.entry_id)
        .execute(&mut *transaction)
        .await?;
        sqlx::query("UPDATE feedback_events SET reverted_at = ? WHERE id = ?")
            .bind(now.to_rfc3339())
            .bind(event_id)
            .execute(&mut *transaction)
            .await?;

        transaction.commit().await?;
        Ok(FeedbackMutation {
            event_id: event_id.to_owned(),
            item_id: event.entry_id,
            state,
            deferred_until,
        })
    }

    async fn record_open(
        &self,
        item_id: &str,
        now: DateTime<Utc>,
        origin: ItemOpenOrigin<'_>,
    ) -> Result<(), StorageError> {
        let mut transaction = self.pool.begin().await?;
        let result = sqlx::query(
            "UPDATE library_entries SET last_opened_at = ?, updated_at = ? WHERE id = ?",
        )
        .bind(now.to_rfc3339())
        .bind(now.to_rfc3339())
        .bind(item_id)
        .execute(&mut *transaction)
        .await?;

        if result.rows_affected() == 0 {
            return Err(StorageError::NotFound);
        }
        if let ItemOpenOrigin::Feed(generation_id) = origin {
            super::daily_recall::record_open(
                &mut transaction,
                generation_id,
                item_id,
                &now.to_rfc3339(),
            )
            .await?;
        }
        transaction.commit().await?;
        Ok(())
    }
}

#[async_trait]
impl SyncRepository for SqliteLibraryRepository {
    async fn reconcile_source_snapshot(
        &self,
        snapshot: SourceSnapshot,
    ) -> Result<(), StorageError> {
        let mut transaction = self.pool.begin().await?;
        let platform = snapshot.platform.as_db_value();
        let source_type = snapshot.source_type.as_db_value();
        let observed_at = snapshot.observed_at.to_rfc3339();

        if snapshot.is_complete {
            sqlx::query(
                r#"
            UPDATE source_memberships
            SET observed = 0, updated_at = ?
            WHERE platform = ? AND source_type = ? AND remote_source_id = ?
            "#,
            )
            .bind(&observed_at)
            .bind(platform)
            .bind(source_type)
            .bind(&snapshot.remote_source_id)
            .execute(&mut *transaction)
            .await?;
        }

        for item in snapshot.items {
            if item.platform != snapshot.platform {
                return Err(StorageError::InvalidData(
                    "内容平台与来源快照不一致".to_owned(),
                ));
            }
            if item.duration_seconds < 0
                || item.progress_seconds < 0
                || !(0.0..=1.0).contains(&item.progress_ratio)
            {
                return Err(StorageError::InvalidData(
                    "视频时长或观看进度超出合法范围".to_owned(),
                ));
            }

            let tags_json = serde_json::to_string(&item.platform_tags)?;
            let proposed_video_id = Uuid::new_v4().to_string();
            let compatibility_key = item.compatibility_key();
            sqlx::query(
                r#"
                INSERT INTO videos (
                    id, bvid, platform, external_id, canonical_url,
                    title, creator, cover_url, duration_seconds,
                    description, platform_tags_json, availability,
                    created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'available', ?, ?)
                ON CONFLICT(platform, external_id) DO UPDATE SET
                    canonical_url = excluded.canonical_url,
                    title = excluded.title,
                    creator = excluded.creator,
                    cover_url = excluded.cover_url,
                    duration_seconds = excluded.duration_seconds,
                    description = excluded.description,
                    platform_tags_json = excluded.platform_tags_json,
                    availability = 'available',
                    updated_at = excluded.updated_at
                "#,
            )
            .bind(&proposed_video_id)
            .bind(&compatibility_key)
            .bind(platform)
            .bind(&item.external_id)
            .bind(&item.canonical_url)
            .bind(&item.title)
            .bind(&item.creator)
            .bind(&item.cover_url)
            .bind(item.duration_seconds)
            .bind(&item.description)
            .bind(&tags_json)
            .bind(&observed_at)
            .bind(&observed_at)
            .execute(&mut *transaction)
            .await?;

            let video_id: String =
                sqlx::query_scalar("SELECT id FROM videos WHERE platform = ? AND external_id = ?")
                    .bind(platform)
                    .bind(&item.external_id)
                    .fetch_one(&mut *transaction)
                    .await?;
            let proposed_entry_id = Uuid::new_v4().to_string();
            let saved_at = item.saved_at.to_rfc3339();
            sqlx::query(
                r#"
                INSERT INTO library_entries (
                    id, video_id, state, progress_seconds, progress_ratio,
                    first_saved_at, last_saved_at, last_upstream_seen_at,
                    created_at, updated_at
                ) VALUES (?, ?, 'pending', ?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(video_id) DO UPDATE SET
                    progress_seconds = MAX(library_entries.progress_seconds, excluded.progress_seconds),
                    progress_ratio = MAX(library_entries.progress_ratio, excluded.progress_ratio),
                    first_saved_at = MIN(library_entries.first_saved_at, excluded.first_saved_at),
                    last_saved_at = CASE
                        WHEN ? = 1 THEN library_entries.last_saved_at
                        ELSE MAX(library_entries.last_saved_at, excluded.last_saved_at)
                    END,
                    last_upstream_seen_at = excluded.last_upstream_seen_at,
                    updated_at = excluded.updated_at
                "#,
            )
            .bind(&proposed_entry_id)
            .bind(&video_id)
            .bind(item.progress_seconds)
            .bind(item.progress_ratio)
            .bind(&saved_at)
            .bind(&saved_at)
            .bind(&observed_at)
            .bind(&observed_at)
            .bind(&observed_at)
            // 小红书 DOM 不提供可靠收藏时间，首次导入时间只能作为近似值；
            // 重复同步不得让所有旧笔记永远看起来像“刚收藏”。
            .bind(snapshot.platform == ContentPlatform::Xiaohongshu)
            .execute(&mut *transaction)
            .await?;

            let entry_id: String =
                sqlx::query_scalar("SELECT id FROM library_entries WHERE video_id = ?")
                    .bind(&video_id)
                    .fetch_one(&mut *transaction)
                    .await?;
            sqlx::query(
                r#"
                INSERT INTO source_memberships (
                    id, entry_id, platform, source_type, remote_source_id, source_name,
                    saved_at, observed, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, ?)
                ON CONFLICT(platform, source_type, remote_source_id, entry_id) DO UPDATE SET
                    source_name = excluded.source_name,
                    saved_at = CASE
                        WHEN source_memberships.platform = 'xiaohongshu'
                            THEN source_memberships.saved_at
                        ELSE excluded.saved_at
                    END,
                    observed = 1,
                    updated_at = excluded.updated_at
                "#,
            )
            .bind(Uuid::new_v4().to_string())
            .bind(&entry_id)
            .bind(platform)
            .bind(source_type)
            .bind(&snapshot.remote_source_id)
            .bind(&snapshot.source_name)
            .bind(&saved_at)
            .bind(&observed_at)
            .bind(&observed_at)
            .execute(&mut *transaction)
            .await?;
        }

        transaction.commit().await?;
        Ok(())
    }

    async fn update_viewing_progress(
        &self,
        progress: Vec<ViewingProgress>,
        observed_at: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        let mut transaction = self.pool.begin().await?;
        for item in progress {
            if item.progress_seconds < 0 || !(0.0..=1.0).contains(&item.progress_ratio) {
                return Err(StorageError::InvalidData(
                    "观看历史进度超出合法范围".to_owned(),
                ));
            }
            sqlx::query(
                r#"
                UPDATE library_entries
                SET progress_seconds = MAX(progress_seconds, ?),
                    progress_ratio = MAX(progress_ratio, ?),
                    updated_at = ?
                WHERE video_id = (
                    SELECT id FROM videos
                    WHERE platform = 'bilibili' AND external_id = ?
                )
                "#,
            )
            .bind(item.progress_seconds)
            .bind(item.progress_ratio)
            .bind(observed_at.to_rfc3339())
            .bind(item.bvid)
            .execute(&mut *transaction)
            .await?;
        }
        transaction.commit().await?;
        Ok(())
    }

    async fn remove_demo_data(&self) -> Result<(), StorageError> {
        let mut transaction = self.pool.begin().await?;
        sqlx::query(
            r#"
            DELETE FROM library_entries
            WHERE id IN (
                'entry-watch-later',
                'entry-favourite',
                'entry-old-interest',
                'entry-recent'
            )
            "#,
        )
        .execute(&mut *transaction)
        .await?;
        sqlx::query(
            r#"
            DELETE FROM videos
            WHERE id IN (
                'video-watch-later',
                'video-favourite',
                'video-old-interest',
                'video-recent'
            )
            "#,
        )
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }
}

pub(super) fn row_to_library_item(row: LibraryRow) -> Result<LibraryItem, StorageError> {
    let tags = serde_json::from_str(&row.tags_json)
        .map_err(|error| StorageError::InvalidData(format!("标签解析失败: {error}")))?;
    let sources = row
        .source_values
        .unwrap_or_default()
        .split("||")
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    let last_saved_at = DateTime::parse_from_rfc3339(&row.last_saved_at)
        .map_err(|error| StorageError::InvalidData(format!("收藏时间解析失败: {error}")))?
        .with_timezone(&Utc);
    let last_opened_at = row
        .last_opened_at
        .as_deref()
        .map(DateTime::parse_from_rfc3339)
        .transpose()
        .map_err(|error| StorageError::InvalidData(format!("打开时间解析失败: {error}")))?
        .map(|value| value.with_timezone(&Utc));
    let exposure_count = u32::try_from(row.exposure_count)
        .map_err(|_| StorageError::InvalidData("曝光次数超出合法范围".to_owned()))?;

    Ok(LibraryItem {
        id: row.id,
        platform: ContentPlatform::from_db_value(&row.platform)
            .ok_or_else(|| StorageError::InvalidData(format!("未知内容平台: {}", row.platform)))?,
        external_id: row.external_id,
        content_url: row.canonical_url,
        title: row.title,
        creator: row.creator,
        cover_url: row.cover_url,
        duration_seconds: row.duration_seconds,
        progress_ratio: row.progress_ratio,
        summary: row.summary,
        tags,
        sources,
        last_saved_at,
        last_opened_at,
        exposure_count,
        analysis_quality: AnalysisQuality::from_db_value(&row.analysis_quality),
    })
}

fn row_to_profile_seed(row: ProfileSeedRow) -> Result<InterestProfileSeed, StorageError> {
    let tags = serde_json::from_str(&row.tags_json)
        .map_err(|error| StorageError::InvalidData(format!("画像标签解析失败: {error}")))?;
    let saved_at = DateTime::parse_from_rfc3339(&row.last_saved_at)
        .map_err(|error| StorageError::InvalidData(format!("画像收藏时间解析失败: {error}")))?
        .with_timezone(&Utc);
    let last_opened_at = row
        .last_opened_at
        .as_deref()
        .map(DateTime::parse_from_rfc3339)
        .transpose()
        .map_err(|error| StorageError::InvalidData(format!("画像打开时间解析失败: {error}")))?
        .map(|value| value.with_timezone(&Utc));
    let recent_open_count = u32::try_from(row.recent_open_count)
        .map_err(|_| StorageError::InvalidData("画像打开次数超出合法范围".to_owned()))?;
    Ok(InterestProfileSeed {
        title: row.title,
        tags,
        saved_at,
        last_opened_at,
        recent_open_count,
    })
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::{ContentPlatform, ImportedContent, SourceSnapshot, SourceType};
    use crate::storage::Database;

    fn imported_content(platform: ContentPlatform, external_id: &str) -> ImportedContent {
        ImportedContent {
            platform,
            external_id: external_id.to_owned(),
            canonical_url: format!(
                "https://example.invalid/{}/{}",
                platform.as_db_value(),
                external_id
            ),
            title: "同一个视频".to_owned(),
            creator: "测试 UP 主".to_owned(),
            cover_url: None,
            duration_seconds: 600,
            description: "用于验证跨收藏夹去重".to_owned(),
            platform_tags: vec!["测试".to_owned()],
            saved_at: Utc::now(),
            progress_seconds: 120,
            progress_ratio: 0.2,
        }
    }

    fn favourite_snapshot(
        platform: ContentPlatform,
        folder_id: &str,
        items: Vec<ImportedContent>,
    ) -> SourceSnapshot {
        SourceSnapshot {
            is_complete: true,
            platform,
            source_type: SourceType::Favourite,
            remote_source_id: folder_id.to_owned(),
            source_name: format!("收藏夹 {folder_id}"),
            items,
            observed_at: Utc::now(),
        }
    }

    #[tokio::test]
    async fn terminal_feedback_removes_item_from_eligible_list() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        database.seed_demo_data().await.expect("应导入演示数据");
        let repository = database.repository();

        repository
            .apply_feedback(
                "entry-favourite",
                FeedbackAction::Mastered,
                None,
                None,
                Utc::now(),
                None,
            )
            .await
            .expect("终止反馈应保存");

        let eligible = repository
            .list_eligible(Utc::now(), Some(Utc::now() - chrono::Duration::days(5)))
            .await
            .expect("应读取候选内容");
        assert!(!eligible.iter().any(|item| item.id == "entry-favourite"));
    }

    #[tokio::test]
    async fn stale_unverified_analysis_is_hidden_until_revalidated() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        database.seed_demo_data().await.expect("应导入演示数据");
        sqlx::query(
            "UPDATE analyses SET provider = 'deepseek', analysis_version = 'structured-summary-v2' WHERE video_id = 'video-recent'",
        )
        .execute(&database.pool)
        .await
        .expect("应模拟旧版未验证分析");

        let repository = database.repository();
        let detail = repository
            .get_recall_detail("entry-recent")
            .await
            .expect("应读取详情");
        assert_eq!(detail.analysis_quality, AnalysisQuality::Pending);
        assert!(detail.overview.is_none());

        let feed = repository
            .list_eligible(Utc::now(), Some(Utc::now() - chrono::Duration::days(5)))
            .await
            .expect("应读取推荐流");
        let item = feed
            .iter()
            .find(|item| item.id == "entry-recent")
            .expect("应保留内容本身");
        assert!(item.summary.is_none());
    }

    #[tokio::test]
    async fn later_hides_item_until_deferral_expires() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        database.seed_demo_data().await.expect("应导入演示数据");
        let repository = database.repository();
        let now = Utc::now();

        repository
            .apply_feedback(
                "entry-watch-later",
                FeedbackAction::Later,
                Some(3),
                None,
                now,
                None,
            )
            .await
            .expect("延期反馈应保存");

        let before = repository
            .list_eligible(now, Some(now - chrono::Duration::days(5)))
            .await
            .expect("应读取延期前候选");
        let after = repository
            .list_eligible(
                now + chrono::Duration::days(4),
                Some(now - chrono::Duration::days(1)),
            )
            .await
            .expect("应读取延期后候选");

        assert!(!before.iter().any(|item| item.id == "entry-watch-later"));
        assert!(after.iter().any(|item| item.id == "entry-watch-later"));
    }

    #[tokio::test]
    async fn same_video_in_multiple_folders_keeps_one_entry_and_all_memberships() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        let repository = database.repository();

        repository
            .reconcile_source_snapshot(favourite_snapshot(
                ContentPlatform::Bilibili,
                "folder-a",
                vec![imported_content(ContentPlatform::Bilibili, "BV1Shared")],
            ))
            .await
            .expect("第一个收藏夹应同步成功");
        repository
            .reconcile_source_snapshot(favourite_snapshot(
                ContentPlatform::Bilibili,
                "folder-b",
                vec![imported_content(ContentPlatform::Bilibili, "BV1Shared")],
            ))
            .await
            .expect("第二个收藏夹应同步成功");

        let video_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM videos")
            .fetch_one(&database.pool)
            .await
            .expect("应统计视频");
        let entry_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM library_entries")
            .fetch_one(&database.pool)
            .await
            .expect("应统计内容记录");
        let membership_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM source_memberships WHERE observed = 1")
                .fetch_one(&database.pool)
                .await
                .expect("应统计来源关系");

        assert_eq!(video_count, 1);
        assert_eq!(entry_count, 1);
        assert_eq!(membership_count, 2);
    }

    #[tokio::test]
    async fn missing_membership_is_marked_unobserved_without_deleting_local_item() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        let repository = database.repository();

        repository
            .reconcile_source_snapshot(favourite_snapshot(
                ContentPlatform::Bilibili,
                "folder-a",
                vec![imported_content(ContentPlatform::Bilibili, "BV1KeepLocal")],
            ))
            .await
            .expect("初始快照应同步成功");
        repository
            .reconcile_source_snapshot(favourite_snapshot(
                ContentPlatform::Bilibili,
                "folder-a",
                Vec::new(),
            ))
            .await
            .expect("空快照应完成核对");

        let observed: i64 = sqlx::query_scalar("SELECT observed FROM source_memberships LIMIT 1")
            .fetch_one(&database.pool)
            .await
            .expect("应读取来源状态");
        let entry_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM library_entries")
            .fetch_one(&database.pool)
            .await
            .expect("应统计保留的内容记录");

        assert_eq!(observed, 0);
        assert_eq!(entry_count, 1);
    }

    #[tokio::test]
    async fn partial_snapshot_merges_new_items_without_removing_previous_memberships() {
        let database = Database::in_memory().await.unwrap();
        let repository = database.repository();
        let platform = ContentPlatform::Xiaohongshu;
        repository
            .reconcile_source_snapshot(favourite_snapshot(
                platform,
                "collection",
                vec![imported_content(platform, "old")],
            ))
            .await
            .unwrap();
        let mut partial = favourite_snapshot(
            platform,
            "collection",
            vec![imported_content(platform, "new")],
        );
        partial.is_complete = false;
        repository
            .reconcile_source_snapshot(partial.clone())
            .await
            .unwrap();
        repository.reconcile_source_snapshot(partial).await.unwrap();

        let memberships: Vec<(String, i64)> = sqlx::query_as(
            "SELECT v.external_id, sm.observed FROM source_memberships sm
             JOIN library_entries le ON le.id = sm.entry_id JOIN videos v ON v.id = le.video_id
             ORDER BY v.external_id",
        )
        .fetch_all(&database.pool)
        .await
        .unwrap();
        assert_eq!(
            memberships,
            vec![("new".to_owned(), 1), ("old".to_owned(), 1)]
        );
    }

    #[tokio::test]
    async fn same_external_id_on_different_platforms_stays_distinct() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        let repository = database.repository();

        for platform in [ContentPlatform::Bilibili, ContentPlatform::Zhihu] {
            repository
                .reconcile_source_snapshot(favourite_snapshot(
                    platform,
                    "folder-a",
                    vec![imported_content(platform, "same-id")],
                ))
                .await
                .expect("跨平台同 ID 内容应同步成功");
        }

        let video_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM videos")
            .fetch_one(&database.pool)
            .await
            .expect("应统计内容");
        assert_eq!(video_count, 2);
    }

    #[tokio::test]
    async fn xiaohongshu_repeat_sync_preserves_first_seen_save_time() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        let repository = database.repository();
        let first_seen = Utc::now() - chrono::Duration::days(45);
        let second_seen = Utc::now();
        let mut item = imported_content(ContentPlatform::Xiaohongshu, "xhs-note-1");
        item.saved_at = first_seen;
        repository
            .reconcile_source_snapshot(SourceSnapshot {
                is_complete: true,
                platform: ContentPlatform::Xiaohongshu,
                source_type: SourceType::Favourite,
                remote_source_id: "xhs-collection".to_owned(),
                source_name: "小红书收藏".to_owned(),
                items: vec![item.clone()],
                observed_at: first_seen,
            })
            .await
            .expect("首次同步应成功");
        item.saved_at = second_seen;
        repository
            .reconcile_source_snapshot(SourceSnapshot {
                is_complete: true,
                platform: ContentPlatform::Xiaohongshu,
                source_type: SourceType::Favourite,
                remote_source_id: "xhs-collection".to_owned(),
                source_name: "小红书收藏".to_owned(),
                items: vec![item],
                observed_at: second_seen,
            })
            .await
            .expect("重复同步应成功");

        let (entry_saved_at, membership_saved_at): (String, String) = sqlx::query_as(
            r#"
            SELECT le.last_saved_at, sm.saved_at
            FROM library_entries le
            JOIN source_memberships sm ON sm.entry_id = le.id
            LIMIT 1
            "#,
        )
        .fetch_one(&database.pool)
        .await
        .expect("应读取保存时间");
        assert_eq!(entry_saved_at, first_seen.to_rfc3339());
        assert_eq!(membership_saved_at, first_seen.to_rfc3339());
    }

    #[tokio::test]
    async fn reasoned_feedback_persists_dimension_and_undo_restores_item() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        let repository = database.repository();
        let mut item = imported_content(ContentPlatform::Bilibili, "BV1Feedback");
        item.title = "王者荣耀角色手书".to_owned();
        item.creator = "测试画师".to_owned();
        item.platform_tags = vec!["王者荣耀".to_owned(), "手书".to_owned()];
        repository
            .reconcile_source_snapshot(favourite_snapshot(
                ContentPlatform::Bilibili,
                "folder-feedback",
                vec![item],
            ))
            .await
            .expect("内容应导入");
        let item_id: String = sqlx::query_scalar("SELECT id FROM library_entries LIMIT 1")
            .fetch_one(&database.pool)
            .await
            .expect("应读取内容 ID");

        let mutation = repository
            .apply_feedback(
                &item_id,
                FeedbackAction::NotInterested,
                None,
                Some(NegativeFeedbackReason::Format),
                Utc::now(),
                None,
            )
            .await
            .expect("形式反馈应保存");
        let signals = repository
            .list_interest_signals()
            .await
            .expect("应读取兴趣信号");
        assert_eq!(signals.len(), 1);
        assert_eq!(signals[0].dimension, InterestDimension::Format);
        assert_eq!(signals[0].value, "手书");

        repository
            .undo_feedback(&mutation.event_id, Utc::now())
            .await
            .expect("最新反馈应可撤销");
        let state: String = sqlx::query_scalar("SELECT state FROM library_entries WHERE id = ?")
            .bind(&item_id)
            .fetch_one(&database.pool)
            .await
            .expect("应读取恢复状态");
        assert_eq!(state, "pending");
        assert!(
            repository
                .list_interest_signals()
                .await
                .expect("撤销后应读取信号")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn item_only_and_outdated_do_not_create_interest_signals() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        let repository = database.repository();
        for (index, action) in [FeedbackAction::NotInterested, FeedbackAction::Outdated]
            .into_iter()
            .enumerate()
        {
            let external_id = format!("BV1Neutral{index}");
            repository
                .reconcile_source_snapshot(favourite_snapshot(
                    ContentPlatform::Bilibili,
                    &format!("folder-{index}"),
                    vec![imported_content(ContentPlatform::Bilibili, &external_id)],
                ))
                .await
                .expect("内容应导入");
            let item_id: String = sqlx::query_scalar(
                r#"
                SELECT le.id
                FROM library_entries le
                JOIN videos v ON v.id = le.video_id
                WHERE v.external_id = ?
                "#,
            )
            .bind(&external_id)
            .fetch_one(&database.pool)
            .await
            .expect("应读取内容 ID");
            repository
                .apply_feedback(
                    &item_id,
                    action,
                    None,
                    (action == FeedbackAction::NotInterested)
                        .then_some(NegativeFeedbackReason::ItemOnly),
                    Utc::now(),
                    None,
                )
                .await
                .expect("中性终止反馈应保存");
        }

        assert!(
            repository
                .list_interest_signals()
                .await
                .expect("应读取兴趣信号")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn record_open_marks_exact_exposure_and_enforces_twenty_day_cooldown() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        database.seed_demo_data().await.expect("应导入演示数据");
        let repository = database.repository();
        let now = Utc::now();
        let eligible = repository
            .list_eligible(now, Some(now - chrono::Duration::days(5)))
            .await
            .expect("应读取候选");
        let item = eligible.first().expect("应有候选");
        let feed = FeedView {
            generation_id: Uuid::new_v4().to_string(),
            algorithm_version: "test-v3".to_owned(),
            limited_by_cooldown: false,
            local_day: now.date_naive(),
            saved_batch: true,
            items: vec![crate::domain::RecallItemView {
                id: item.id.clone(),
                platform: item.platform,
                external_id: item.external_id.clone(),
                title: item.title.clone(),
                creator: item.creator.clone(),
                cover_url: item.cover_url.clone(),
                duration_seconds: item.duration_seconds,
                progress_ratio: item.progress_ratio,
                summary: item.summary.clone(),
                tags: item.tags.clone(),
                sources: item.sources.clone(),
                pool: crate::domain::CandidatePool::OldRediscovery,
                reason: "测试".to_owned(),
                opened_in_batch: false,
                analysis_quality: item.analysis_quality,
                content_url: item.content_url.clone(),
            }],
        };
        repository
            .record_generation(&feed, now, false)
            .await
            .expect("应保存批次");
        repository
            .record_visibility(&feed.generation_id, std::slice::from_ref(&item.id), now)
            .await
            .expect("应记录曝光");
        repository
            .record_open(
                &item.id,
                now + chrono::Duration::minutes(1),
                ItemOpenOrigin::Feed(&feed.generation_id),
            )
            .await
            .expect("应记录打开");

        let opened_at: Option<String> =
            sqlx::query_scalar("SELECT opened_at FROM recommendation_exposures WHERE entry_id = ?")
                .bind(&item.id)
                .fetch_one(&database.pool)
                .await
                .expect("应读取曝光打开时间");
        assert!(opened_at.is_some());
        let after_five_days = repository
            .list_eligible(
                now + chrono::Duration::days(6),
                Some(now + chrono::Duration::days(1)),
            )
            .await
            .expect("应读取五天后候选");
        assert!(
            !after_five_days
                .iter()
                .any(|candidate| candidate.id == item.id)
        );
        let after_twenty_days = repository
            .list_eligible(
                now + chrono::Duration::days(21),
                Some(now + chrono::Duration::days(16)),
            )
            .await
            .expect("应读取二十天后候选");
        assert!(
            after_twenty_days
                .iter()
                .any(|candidate| candidate.id == item.id)
        );
    }
}
