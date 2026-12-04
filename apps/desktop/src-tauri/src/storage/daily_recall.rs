use chrono::{DateTime, Duration, NaiveDate, Utc};
use sqlx::{FromRow, QueryBuilder, Sqlite, SqliteConnection, SqlitePool};

use crate::domain::{CURRENT_ANALYSIS_VERSION, CandidatePool, FeedView, RecallItemView};

use super::{
    StorageError,
    repository::{LibraryRow, row_to_library_item},
};

#[derive(FromRow)]
struct BatchItemRow {
    #[sqlx(flatten)]
    item: LibraryRow,
    candidate_pool: String,
    reason: String,
    opened_in_batch: bool,
}

pub(super) async fn load(
    pool: &SqlitePool,
    day: NaiveDate,
    now: DateTime<Utc>,
) -> Result<Option<FeedView>, StorageError> {
    let mut transaction = pool.begin().await?;
    let Some((generation_id, algorithm_version, limited_by_cooldown)) =
        sqlx::query_as::<_, (String, String, bool)>(
            r#"
            SELECT g.id, g.algorithm_version, g.limited_by_cooldown
            FROM daily_recall_batches d
            JOIN recommendation_generations g ON g.id = d.generation_id
            WHERE d.local_day = ? AND EXISTS (
                SELECT 1 FROM recommendation_batch_items bi WHERE bi.generation_id = g.id
            )
            "#,
        )
        .bind(day.to_string())
        .fetch_optional(&mut *transaction)
        .await?
    else {
        return Ok(None);
    };

    let rows = sqlx::query_as::<_, BatchItemRow>(
        r#"
        SELECT le.id, v.platform, v.external_id, v.canonical_url, v.title, v.creator, v.cover_url,
               v.duration_seconds, le.progress_ratio, a.summary,
               COALESCE(a.tags_json, v.platform_tags_json, '[]') AS tags_json,
               GROUP_CONCAT(sm.source_type || '::' || sm.source_name, '||') AS source_values,
               le.last_saved_at, le.last_opened_at, 0 AS exposure_count,
               COALESCE(a.quality_level, 'pending') AS analysis_quality,
               bi.candidate_pool, bi.reason, (bi.last_opened_at IS NOT NULL) AS opened_in_batch
        FROM recommendation_batch_items bi
        JOIN library_entries le ON le.id = bi.entry_id
        JOIN videos v ON v.id = le.video_id
        LEFT JOIN analyses a ON a.video_id = v.id AND a.is_current = 1 AND a.status = 'complete'
            AND (a.analysis_version = ? OR a.provider = 'fixture')
        LEFT JOIN source_memberships sm ON sm.entry_id = le.id AND sm.observed = 1
        WHERE bi.generation_id = ?
          AND le.state = 'pending' AND v.availability = 'available' AND le.progress_ratio < 0.9
          AND (le.deferred_until IS NULL OR le.deferred_until <= ?)
          AND (le.last_opened_at IS NULL OR le.last_opened_at <= ?
               OR le.last_opened_at = bi.last_opened_at)
        GROUP BY bi.generation_id, bi.entry_id
        ORDER BY bi.position
        "#,
    )
    .bind(CURRENT_ANALYSIS_VERSION)
    .bind(&generation_id)
    .bind(now.to_rfc3339())
    .bind((now - Duration::days(20)).to_rfc3339())
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;

    let items = rows
        .into_iter()
        .map(|row| {
            let pool = CandidatePool::from_db_value(&row.candidate_pool)
                .ok_or_else(|| StorageError::InvalidData("推荐分组无效".to_owned()))?;
            Ok(RecallItemView::from_library_item(
                row_to_library_item(row.item)?,
                pool,
                row.reason,
                row.opened_in_batch,
            ))
        })
        .collect::<Result<_, StorageError>>()?;
    Ok(Some(FeedView {
        generation_id,
        algorithm_version,
        limited_by_cooldown,
        local_day: day,
        saved_batch: true,
        items,
    }))
}

pub(super) async fn save(
    pool: &SqlitePool,
    feed: &FeedView,
    now: DateTime<Utc>,
    replace: bool,
) -> Result<bool, StorageError> {
    let mut transaction = pool.begin().await?;
    sqlx::query(
        r#"
        INSERT INTO recommendation_generations (id, algorithm_version, generated_at, limited_by_cooldown)
        VALUES (?, ?, ?, ?)
        "#,
    )
    .bind(&feed.generation_id)
    .bind(&feed.algorithm_version)
    .bind(now.to_rfc3339())
    .bind(feed.limited_by_cooldown)
    .execute(&mut *transaction)
    .await?;

    // Replace orphaned pointers after demo entries or other local data were deleted.
    // An existing batch whose items are only filtered out still belongs to this day.
    let pointer = sqlx::query(
        r#"
        INSERT INTO daily_recall_batches (local_day, generation_id) VALUES (?, ?)
        ON CONFLICT(local_day) DO UPDATE SET generation_id = excluded.generation_id
        WHERE ? OR NOT EXISTS (
            SELECT 1 FROM recommendation_batch_items bi
            WHERE bi.generation_id = daily_recall_batches.generation_id
        )
        "#,
    )
    .bind(feed.local_day.to_string())
    .bind(&feed.generation_id)
    .bind(replace)
    .execute(&mut *transaction)
    .await?;
    if pointer.rows_affected() == 0 {
        transaction.rollback().await?;
        return Ok(false);
    }

    for (position, item) in feed.items.iter().enumerate() {
        sqlx::query(
            r#"
            INSERT INTO recommendation_batch_items (generation_id, entry_id, candidate_pool, reason, position)
            VALUES (?, ?, ?, ?, ?)
            "#,
        )
        .bind(&feed.generation_id)
        .bind(&item.id)
        .bind(item.pool.as_db_value())
        .bind(&item.reason)
        .bind(position as i64)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(true)
}

pub(super) async fn record_visibility(
    pool: &SqlitePool,
    generation_id: &str,
    item_ids: &[String],
    now: DateTime<Utc>,
) -> Result<(), StorageError> {
    if item_ids.is_empty() {
        return Ok(());
    }
    let mut sql = QueryBuilder::<Sqlite>::new(
        "INSERT INTO recommendation_exposures
           (id, generation_id, entry_id, candidate_pool, reason_code, position, shown_at, opened_at, visibility_confirmed)
         SELECT lower(hex(randomblob(16))), generation_id, entry_id, candidate_pool, candidate_pool, position, ",
    );
    sql.push_bind(now.to_rfc3339())
        .push(", first_opened_at, 1 FROM recommendation_batch_items WHERE generation_id = ")
        .push_bind(generation_id)
        .push(" AND entry_id IN (");
    let mut items = sql.separated(", ");
    for item_id in item_ids {
        items.push_bind(item_id);
    }
    items.push_unseparated(") ON CONFLICT(generation_id, entry_id) DO NOTHING");
    sql.build().execute(pool).await?;
    Ok(())
}

pub(super) async fn record_open(
    connection: &mut SqliteConnection,
    generation_id: &str,
    item_id: &str,
    timestamp: &str,
) -> Result<(), StorageError> {
    let result = sqlx::query(
        r#"
        UPDATE recommendation_batch_items
        SET first_opened_at = COALESCE(first_opened_at, ?), last_opened_at = ?
        WHERE generation_id = ? AND entry_id = ?
        "#,
    )
    .bind(timestamp)
    .bind(timestamp)
    .bind(generation_id)
    .bind(item_id)
    .execute(&mut *connection)
    .await?;

    if result.rows_affected() == 0 {
        return Err(StorageError::NotFound);
    }
    sqlx::query(
        r#"
        UPDATE recommendation_exposures SET opened_at = ?
        WHERE generation_id = ? AND entry_id = ? AND opened_at IS NULL
        "#,
    )
    .bind(timestamp)
    .bind(generation_id)
    .bind(item_id)
    .execute(connection)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::Local;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use uuid::Uuid;

    use super::*;
    use crate::{
        domain::{FeedbackAction, ItemOpenOrigin},
        services::FeedService,
        storage::{Database, LibraryRepository, MIGRATOR},
    };

    #[tokio::test]
    async fn exposure_and_action_use_the_exact_batch_even_if_open_precedes_visibility() {
        let database = Database::in_memory().await.unwrap();
        database.seed_demo_data().await.unwrap();
        let repo = database.repository();
        let service = FeedService::new(std::sync::Arc::new(repo.clone()));
        let earlier = service.get_feed().await.unwrap();
        let current = service.rotate_feed().await.unwrap();
        let item = earlier
            .items
            .iter()
            .find(|old| current.items.iter().any(|new| old.id == new.id))
            .unwrap();
        let ids = vec![item.id.clone(), item.id.clone(), "unknown".to_owned()];

        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM recommendation_exposures")
                .fetch_one(&database.pool)
                .await
                .unwrap(),
            0
        );
        service
            .record_visibility(&current.generation_id, &ids)
            .await
            .unwrap();

        let now = Utc::now();
        repo.record_open(&item.id, now, ItemOpenOrigin::Feed(&earlier.generation_id))
            .await
            .unwrap();
        service
            .record_visibility(&earlier.generation_id, &ids)
            .await
            .unwrap();
        service
            .record_visibility(&earlier.generation_id, &ids)
            .await
            .unwrap();

        let opened: Vec<(String, Option<String>, bool)> = sqlx::query_as(
            "SELECT generation_id, opened_at, visibility_confirmed FROM recommendation_exposures ORDER BY rowid",
        ).fetch_all(&database.pool).await.unwrap();
        assert_eq!(
            opened,
            [
                (current.generation_id.clone(), None, true),
                (earlier.generation_id.clone(), Some(now.to_rfc3339()), true),
            ]
        );

        let resumed = service.get_feed().await.unwrap();
        assert_eq!(resumed.generation_id, current.generation_id);
        assert!(!resumed.items.iter().any(|entry| entry.id == item.id));
        let target = resumed.items.first().unwrap();
        repo.record_open(
            &target.id,
            now,
            ItemOpenOrigin::Feed(&current.generation_id),
        )
        .await
        .unwrap();
        assert!(
            service
                .get_feed()
                .await
                .unwrap()
                .items
                .iter()
                .any(|entry| entry.id == target.id && entry.opened_in_batch)
        );

        let feedback = service
            .submit_feedback(
                &target.id,
                FeedbackAction::Later,
                Some(7),
                None,
                Some(&current.generation_id),
            )
            .await
            .unwrap();
        let deferred: DateTime<Utc> = feedback.deferred_until.unwrap().parse().unwrap();
        assert!((deferred - now).num_minutes() >= 7 * 24 * 60);
        let generation: Option<String> =
            sqlx::query_scalar("SELECT generation_id FROM feedback_events WHERE id = ?")
                .bind(&feedback.event_id)
                .fetch_one(&database.pool)
                .await
                .unwrap();
        assert_eq!(generation.as_deref(), Some(current.generation_id.as_str()));
        assert!(
            !service
                .get_feed()
                .await
                .unwrap()
                .items
                .iter()
                .any(|entry| entry.id == target.id)
        );
        service.undo_feedback(&feedback.event_id).await.unwrap();
        assert!(
            service
                .get_feed()
                .await
                .unwrap()
                .items
                .iter()
                .any(|entry| entry.id == target.id)
        );
        assert!(
            repo.record_open(&target.id, now, ItemOpenOrigin::Feed("other"))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn upgrade_preserves_legacy_exposure_and_feedback_without_inventing_attribution() {
        let path =
            std::env::temp_dir().join(format!("weijin-daily-migration-{}.db", Uuid::new_v4()));
        let old = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&path)
                    .create_if_missing(true)
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        MIGRATOR.run_to(7, &old).await.unwrap();
        let database = Database { pool: old };
        sqlx::raw_sql(r#"
            INSERT INTO videos (id,bvid,title,creator,duration_seconds,external_id,canonical_url,created_at,updated_at)
            VALUES
                ('video-watch-later','sample1','示例一','演示',1,'sample1','https://www.bilibili.com/video/sample1','now','now'),
                ('video-favourite','sample2','示例二','演示',1,'sample2','https://www.bilibili.com/video/sample2','now','now');
            INSERT INTO library_entries (id,video_id,first_saved_at,last_saved_at,last_upstream_seen_at,created_at,updated_at)
            VALUES ('entry-watch-later','video-watch-later','now','now','now','now','now'),
                   ('entry-favourite','video-favourite','now','now','now','now','now');
            INSERT INTO recommendation_generations (id, algorithm_version, generated_at)
            VALUES ('old-g', 'old', '2026-12-01T00:00:00+00:00');
            INSERT INTO recommendation_exposures
            (id, generation_id, entry_id, candidate_pool, reason_code, position, shown_at, opened_at)
            VALUES ('old-e', 'old-g', 'entry-watch-later', 'old_rediscovery', 'old',
                    0, '2026-12-01T00:00:00+00:00', '2026-12-01T00:00:00+00:00');
            INSERT INTO feedback_events (id, entry_id, action, created_at)
            VALUES ('old-f', 'entry-favourite', 'mastered', '2026-12-01T00:00:00+00:00');
        "#).execute(&database.pool).await.unwrap();
        database.pool.close().await;

        let database = Database::connect(&path).await.unwrap();
        let exposure: (bool, Option<String>) = sqlx::query_as(
            "SELECT visibility_confirmed, opened_at FROM recommendation_exposures WHERE id = 'old-e'",
        ).fetch_one(&database.pool).await.unwrap();
        assert_eq!(
            exposure,
            (false, Some("2026-12-01T00:00:00+00:00".to_owned()))
        );
        let generation: Option<String> =
            sqlx::query_scalar("SELECT generation_id FROM feedback_events WHERE id = 'old-f'")
                .fetch_one(&database.pool)
                .await
                .unwrap();
        assert!(generation.is_none());
        let now = Utc::now();
        assert!(
            load(&database.pool, now.with_timezone(&Local).date_naive(), now)
                .await
                .unwrap()
                .is_none()
        );
        database.pool.close().await;
        std::fs::remove_file(path).unwrap();
    }
}
