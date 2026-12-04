use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, value::RawValue};
use sha2::{Digest, Sha256};
use sqlx::{QueryBuilder, Sqlite};
use thiserror::Error;

use crate::domain::{CURRENT_ANALYSIS_VERSION, ContentPlatform};

use super::Database;

const FORMAT: &str = "weijin-library";
const VERSION: u32 = 1;
pub(crate) const MAX_BACKUP_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Error)]
pub(crate) enum BackupError {
    #[error("无法读写选中的文件")]
    Io(#[from] std::io::Error),
    #[error("无法读取或写入本地收藏库")]
    Storage(#[from] super::StorageError),
    #[error("无法读取或写入本地收藏库")]
    Sql(#[from] sqlx::Error),
    #[error("备份格式不正确或内容已损坏")]
    Invalid,
    #[error("当前版本无法打开这份备份")]
    Unsupported,
    #[error("备份超过 64 MB")]
    TooLarge,
    #[error("现用库已有收藏，请恢复为独立数据库")]
    LibraryNotEmpty,
    #[error("请重新选择备份进行预览")]
    PreviewExpired,
    #[error("目标文件已存在，请选择新的文件名")]
    FileExists,
    #[error("无法打开文件选择窗口")]
    Dialog,
}

struct Table {
    name: &'static str,
    columns: &'static str,
    predicate: &'static str,
    order: &'static str,
}

impl Table {
    fn columns(&self) -> impl Iterator<Item = &str> {
        self.columns.split(", ")
    }
}

// Order follows the foreign-key dependencies. No settings, credentials or derived indexes.
const TABLES: &[Table] = &[
    Table {
        name: "videos",
        columns: "id, bvid, title, creator, duration_seconds, description, platform_tags_json, published_at, availability, upstream_updated_at, created_at, updated_at, platform, external_id, canonical_url",
        predicate: "id IN real_videos",
        order: "id",
    },
    Table {
        name: "library_entries",
        columns: "id, video_id, state, progress_seconds, progress_ratio, first_saved_at, last_saved_at, deferred_until, last_opened_at, last_upstream_seen_at, created_at, updated_at",
        predicate: "id IN real_entries",
        order: "id",
    },
    Table {
        name: "source_memberships",
        columns: "id, entry_id, source_type, remote_source_id, source_name, saved_at, observed, created_at, updated_at, platform",
        predicate: "entry_id IN real_entries",
        order: "id",
    },
    Table {
        name: "analyses",
        columns: "id, video_id, source_kind, source_hash, provider, model, summary, tags_json, quality_level, status, analysis_version, is_current, created_at, updated_at, overview, key_points_json, worth_watching",
        predicate: "video_id IN real_videos AND is_current = 1 AND status = 'complete' AND provider <> 'fixture' ",
        order: "id",
    },
    Table {
        name: "recommendation_generations",
        columns: "id, algorithm_version, generated_at, limited_by_cooldown",
        predicate: "id IN real_generations",
        order: "rowid",
    },
    Table {
        name: "recommendation_batch_items",
        columns: "generation_id, entry_id, candidate_pool, reason, position, first_opened_at, last_opened_at",
        predicate: "entry_id IN real_entries",
        order: "generation_id, position",
    },
    Table {
        name: "recommendation_exposures",
        columns: "id, generation_id, entry_id, candidate_pool, reason_code, position, shown_at, opened_at, visibility_confirmed",
        predicate: "entry_id IN real_entries",
        order: "rowid",
    },
    Table {
        name: "daily_recall_batches",
        columns: "local_day, generation_id",
        predicate: "generation_id IN (SELECT generation_id FROM recommendation_batch_items WHERE entry_id IN real_entries)",
        order: "local_day",
    },
    Table {
        name: "feedback_events",
        columns: "id, entry_id, action, deferred_until, created_at, reason_kind, previous_state, previous_deferred_until, reverted_at, generation_id",
        predicate: "entry_id IN real_entries",
        order: "rowid",
    },
    Table {
        name: "feedback_interest_signals",
        columns: "id, feedback_event_id, entry_id, dimension, value, weight, created_at",
        predicate: "entry_id IN real_entries AND feedback_event_id IN (SELECT id FROM feedback_events WHERE entry_id IN real_entries)",
        order: "id",
    },
];

const SCOPE: &str = r#"
WITH real_videos AS (
  SELECT v.id FROM videos v JOIN library_entries le ON le.video_id = v.id WHERE v.is_demo = 0
),
real_entries AS (SELECT id FROM library_entries WHERE video_id IN real_videos),
real_generations AS (
  SELECT generation_id FROM recommendation_batch_items WHERE entry_id IN real_entries
  UNION SELECT generation_id FROM recommendation_exposures WHERE entry_id IN real_entries
  UNION SELECT generation_id FROM feedback_events WHERE entry_id IN real_entries AND generation_id IS NOT NULL
)
"#;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    format: String,
    version: u32,
    sha256: String,
    payload: Box<RawValue>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    created_at: DateTime<Utc>,
    counts: BTreeMap<String, usize>,
    tables: BTreeMap<String, Vec<Vec<Value>>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackupSummary {
    pub version: u32,
    pub created_at: DateTime<Utc>,
    pub items: usize,
    pub memberships: usize,
    pub feedback: usize,
    pub analyses: usize,
}

impl Snapshot {
    pub fn summary(&self) -> BackupSummary {
        BackupSummary {
            version: VERSION,
            created_at: self.created_at,
            items: self.counts["library_entries"],
            memberships: self.counts["source_memberships"],
            feedback: self.counts["feedback_events"],
            analyses: self.counts["analyses"],
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>, BackupError> {
        self.validate_shape()?;
        let json = serde_json::to_string(self).map_err(|_| BackupError::Invalid)?;
        let envelope = Envelope {
            format: FORMAT.to_owned(),
            version: VERSION,
            sha256: digest(&json),
            payload: RawValue::from_string(json).map_err(|_| BackupError::Invalid)?,
        };
        let result = serde_json::to_vec(&envelope).map_err(|_| BackupError::Invalid)?;
        if result.len() as u64 > MAX_BACKUP_BYTES {
            return Err(BackupError::TooLarge);
        }
        Ok(result)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, BackupError> {
        if bytes.len() as u64 > MAX_BACKUP_BYTES {
            return Err(BackupError::TooLarge);
        }
        let envelope: Envelope = serde_json::from_slice(bytes).map_err(|_| BackupError::Invalid)?;
        if envelope.format != FORMAT || envelope.version != VERSION {
            return Err(BackupError::Unsupported);
        }
        if envelope.sha256 != digest(envelope.payload.get()) {
            return Err(BackupError::Invalid);
        }
        let snapshot: Self =
            serde_json::from_str(envelope.payload.get()).map_err(|_| BackupError::Invalid)?;
        snapshot.validate_shape()?;
        Ok(snapshot)
    }

    fn validate_shape(&self) -> Result<(), BackupError> {
        if self.tables.len() != TABLES.len() || self.counts.len() != TABLES.len() {
            return Err(BackupError::Invalid);
        }
        for table in TABLES {
            let rows = self.tables.get(table.name).ok_or(BackupError::Invalid)?;
            if self.counts.get(table.name).copied() != Some(rows.len()) {
                return Err(BackupError::Invalid);
            }
            let columns: Vec<_> = table.columns().collect();
            for row in rows {
                if row.len() != columns.len()
                    || !columns
                        .iter()
                        .zip(row)
                        .all(|(column, value)| valid_value(table.name, column, value))
                {
                    return Err(BackupError::Invalid);
                }
            }
        }
        Ok(())
    }
}

fn digest(data: &str) -> String {
    format!("{:x}", Sha256::digest(data.as_bytes()))
}

fn valid_value(table_name: &str, column: &str, value: &Value) -> bool {
    if value.is_null() {
        return true; // NOT NULL and foreign-key constraints are checked in SQLite.
    }
    match column {
        "position" | "duration_seconds" | "progress_seconds" => {
            value.as_i64().is_some_and(|number| number >= 0)
        }
        "observed" | "is_current" | "visibility_confirmed" | "limited_by_cooldown" => {
            matches!(value.as_i64(), Some(0 | 1))
        }
        "progress_ratio" => value
            .as_f64()
            .is_some_and(|number| (0.0..=1.0).contains(&number)),
        "weight" => value
            .as_f64()
            .is_some_and(|number| number.is_finite() && number > 0.0),
        "local_day" => value.as_str().is_some_and(|date| {
            NaiveDate::parse_from_str(date, "%Y-%m-%d")
                .is_ok_and(|parsed| parsed.to_string() == date)
        }),
        "platform" => value
            .as_str()
            .and_then(ContentPlatform::from_db_value)
            .is_some(),
        // Exposures store the label from the algorithm that generated them.
        // Only current daily batch members are decoded as CandidatePool.
        "candidate_pool" if table_name == "recommendation_exposures" => value
            .as_str()
            .is_some_and(|label| !label.trim().is_empty() && !label.contains('\0')),
        "candidate_pool" => value
            .as_str()
            .and_then(crate::domain::CandidatePool::from_db_value)
            .is_some(),
        "platform_tags_json" | "tags_json" | "key_points_json" => value
            .as_str()
            .is_some_and(|json| serde_json::from_str::<Vec<String>>(json).is_ok()),
        key if key.ends_with("_at") || key.ends_with("_until") => value
            .as_str()
            .is_some_and(|date| DateTime::parse_from_rfc3339(date).is_ok()),
        "id" | "entry_id" | "video_id" | "generation_id" | "feedback_event_id" | "external_id" => {
            value
                .as_str()
                .is_some_and(|text| !text.is_empty() && !text.contains('\0'))
        }
        _ => value.is_string(),
    }
}

fn official_url(platform: &str, url: &str) -> bool {
    let Ok(url) = Url::parse(url) else {
        return false;
    };
    let expected_prefix = match (platform, url.host_str()) {
        ("bilibili", Some("www.bilibili.com")) | ("douyin", Some("www.douyin.com")) => "/video/",
        ("zhihu", Some("www.zhihu.com")) => "/question/",
        ("zhihu", Some("zhuanlan.zhihu.com")) => "/p/",
        ("xiaohongshu", Some("www.xiaohongshu.com")) => "/explore/",
        _ => return false,
    };
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url
            .path()
            .strip_prefix(expected_prefix)
            .is_some_and(|suffix| !suffix.is_empty())
}

impl Database {
    pub(crate) async fn backup_snapshot(&self) -> Result<Snapshot, BackupError> {
        let mut transaction = self.pool.begin().await?;
        let mut tables = BTreeMap::new();
        let mut counts = BTreeMap::new();
        for table in TABLES {
            let mut query = QueryBuilder::<Sqlite>::new(SCOPE);
            query
                .push(" SELECT json_array(")
                .push(table.columns)
                .push(") FROM ")
                .push(table.name)
                .push(" WHERE ")
                .push(table.predicate);
            if table.name == "analyses" {
                query
                    .push(" AND analysis_version = ")
                    .push_bind(CURRENT_ANALYSIS_VERSION);
            }
            query.push(" ORDER BY ").push(table.order);
            let rows = query
                .build_query_scalar::<String>()
                .fetch_all(&mut *transaction)
                .await?;
            let rows: Vec<Vec<Value>> = rows
                .iter()
                .map(|json| serde_json::from_str(json))
                .collect::<Result<_, _>>()
                .map_err(|_| BackupError::Invalid)?;
            counts.insert(table.name.to_owned(), rows.len());
            tables.insert(table.name.to_owned(), rows);
        }
        transaction.commit().await?;
        Ok(Snapshot {
            created_at: Utc::now(),
            counts,
            tables,
        })
    }

    pub(crate) async fn restore_snapshot(&self, snapshot: &Snapshot) -> Result<(), BackupError> {
        snapshot.validate_shape()?;
        let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let has_content: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM videos)")
            .fetch_one(&mut *transaction)
            .await?;
        if has_content {
            return Err(BackupError::LibraryNotEmpty);
        }
        // Empty libraries can still contain pointers left by the old demo.
        sqlx::query("DELETE FROM recommendation_generations")
            .execute(&mut *transaction)
            .await?;
        for table in TABLES {
            for row in &snapshot.tables[table.name] {
                let mut query = QueryBuilder::<Sqlite>::new(format!(
                    "INSERT INTO {} ({}) VALUES (",
                    table.name, table.columns
                ));
                let mut fields = query.separated(", ");
                for field in row {
                    match field {
                        Value::Null => {
                            fields.push_bind(Option::<String>::None);
                        }
                        Value::String(value) => {
                            fields.push_bind(value);
                        }
                        Value::Number(value) if value.is_i64() => {
                            fields.push_bind(value.as_i64());
                        }
                        Value::Number(value) => {
                            fields.push_bind(value.as_f64());
                        }
                        _ => return Err(BackupError::Invalid),
                    }
                }
                fields.push_unseparated(")");
                query
                    .build()
                    .execute(&mut *transaction)
                    .await
                    .map_err(|error| {
                        if matches!(error, sqlx::Error::Database(_)) {
                            BackupError::Invalid
                        } else {
                            error.into()
                        }
                    })?;
            }
        }

        let urls =
            sqlx::query_as::<_, (String, String)>("SELECT platform, canonical_url FROM videos")
                .fetch_all(&mut *transaction)
                .await
                .map_err(|_| BackupError::Invalid)?;
        let invalid_relation: bool = sqlx::query_scalar(r#"
            SELECT EXISTS (SELECT 1 FROM videos v LEFT JOIN library_entries le ON le.video_id = v.id WHERE le.id IS NULL OR v.external_id IS NULL
                    OR v.bvid <> CASE WHEN v.platform = 'bilibili' THEN v.external_id
                        ELSE v.platform || ':' || v.external_id END)
                OR EXISTS (SELECT 1 FROM source_memberships s JOIN library_entries le ON le.id = s.entry_id
                    JOIN videos v ON v.id = le.video_id WHERE s.platform <> v.platform)
                OR EXISTS (SELECT 1 FROM feedback_interest_signals s JOIN feedback_events f ON f.id = s.feedback_event_id
                    WHERE s.entry_id <> f.entry_id OR f.action <> 'not_interested'
                    OR s.dimension NOT IN ('topic', 'format', 'creator'))
                OR EXISTS (SELECT 1 FROM analyses WHERE status <> 'complete' OR is_current <> 1
                    OR provider = 'fixture' OR source_kind NOT IN ('metadata','subtitle','bilibili_ai_subtitle','bilibili_ai_summary'))
                OR EXISTS (SELECT 1 FROM feedback_events WHERE previous_state IS NOT NULL
                    AND previous_state NOT IN ('pending', 'mastered', 'not_interested', 'outdated'))
                OR EXISTS (SELECT 1 FROM feedback_events f WHERE f.generation_id IS NOT NULL
                    AND NOT EXISTS (SELECT 1 FROM recommendation_batch_items b
                        WHERE b.generation_id = f.generation_id AND b.entry_id = f.entry_id))
        "#).fetch_one(&mut *transaction).await?;
        if invalid_relation
            || urls
                .iter()
                .any(|(platform, url)| !official_url(platform, url))
        {
            return Err(BackupError::Invalid);
        }
        // Restoring data does not authorize background uploads for the new contents.
        sqlx::query("UPDATE ai_settings SET enabled = 0 WHERE id = 1")
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    pub(crate) async fn export_bookmarks(&self) -> Result<(String, usize), BackupError> {
        let rows: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT v.platform, v.title, v.canonical_url FROM library_entries le
             JOIN videos v ON v.id = le.video_id WHERE v.is_demo = 0 AND v.canonical_url IS NOT NULL
             ORDER BY v.platform ASC, le.last_saved_at DESC, le.id",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(bookmark_html(&rows))
    }
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn bookmark_html(rows: &[(String, String, String)]) -> (String, usize) {
    let mut html = "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>未尽收藏</TITLE>\n<H1>未尽收藏</H1>\n<DL><p>\n".to_owned();
    let mut count = 0;
    let mut current_platform = "";
    for (platform, title, url) in rows {
        if !official_url(platform, url) {
            continue;
        }
        if current_platform != platform {
            if !current_platform.is_empty() {
                html.push_str("    </DL><p>\n");
            }
            let name = match platform.as_str() {
                "bilibili" => "B 站",
                "zhihu" => "知乎",
                "douyin" => "抖音",
                _ => "小红书",
            };
            html.push_str(&format!("    <DT><H3>{name}</H3>\n    <DL><p>\n"));
            current_platform = platform;
        }
        html.push_str(&format!(
            "        <DT><A HREF=\"{}\">{}</A>\n",
            escape_html(url),
            escape_html(title)
        ));
        count += 1;
    }
    if !current_platform.is_empty() {
        html.push_str("    </DL><p>\n");
    }
    html.push_str("</DL><p>\n");
    (html, count)
}

#[cfg(test)]
mod tests {
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use uuid::Uuid;

    use super::*;
    use crate::storage::MIGRATOR;

    const EARLIER_CONTENT: &str = r#"
        INSERT INTO videos (id, bvid, title, creator, duration_seconds, description, platform_tags_json,
            created_at, updated_at, platform, external_id, canonical_url)
        VALUES ('video-real', 'zhihu:article:42', '中文收藏 <&"测试">', '作者', 60, '原内容简介',
            '["本地模型","中文"]', '2026-12-01T10:00:00Z', '2026-12-01T10:00:00Z',
            'zhihu', 'article:42', 'https://zhuanlan.zhihu.com/p/42');
        INSERT INTO library_entries (id, video_id, state, progress_seconds, progress_ratio,
            first_saved_at, last_saved_at, deferred_until, last_opened_at, last_upstream_seen_at,
            created_at, updated_at)
        VALUES ('entry-real', 'video-real', 'pending', 7, 0.11666666666666667,
            '2026-12-01T10:00:00Z', '2026-12-01T10:00:00Z', '2026-12-10T10:00:00Z',
            '2026-12-02T10:00:00Z', '2026-12-01T10:00:00Z', '2026-12-01T10:00:00Z', '2026-12-02T10:00:00Z');
        INSERT INTO source_memberships (id, entry_id, source_type, remote_source_id, source_name,
            saved_at, observed, created_at, updated_at, platform)
        VALUES
            ('source-1', 'entry-real', 'favourite', 's1', '技术',
             '2026-12-01T10:00:00Z', 1, '2026-12-01T10:00:00Z', '2026-12-01T10:00:00Z', 'zhihu'),
            ('source-2', 'entry-real', 'favourite', 's2', '旧文件夹',
             '2026-12-01T10:00:00Z', 0, '2026-12-01T10:00:00Z', '2026-12-01T10:00:00Z', 'zhihu');
    "#;

    const DAILY_AND_FEEDBACK: &str = r#"
        INSERT INTO recommendation_generations (id, algorithm_version, generated_at)
            VALUES ('batch1', 'test', '2026-12-01T10:00:00Z');
        INSERT INTO recommendation_batch_items (generation_id, entry_id, candidate_pool, reason, position)
            VALUES ('batch1', 'entry-real', 'old_rediscovery', '旧藏回看', 0);
        INSERT INTO daily_recall_batches (local_day, generation_id) VALUES ('2026-12-01','batch1');
        INSERT INTO recommendation_exposures
            (id, generation_id, entry_id, candidate_pool, reason_code, position, shown_at, visibility_confirmed)
            VALUES ('x1','batch1','entry-real','old_rediscovery','old_rediscovery',0,'2026-12-01T10:00:00Z',1);
        INSERT INTO feedback_events (id, entry_id, action, created_at, reason_kind, previous_state,
            reverted_at, generation_id)
            VALUES ('review1','entry-real','not_interested','2026-12-02T10:00:00Z','topic','pending',
                '2026-12-02T12:00:00Z','batch1');
        INSERT INTO feedback_interest_signals (id, feedback_event_id, entry_id, dimension, value, created_at)
            VALUES ('sig1','review1','entry-real','topic','本地模型','2026-12-02T10:00:00Z');
    "#;

    #[tokio::test]
    async fn real_round_trip_keeps_related_rows_and_excludes_demo_secret_and_provider_config() {
        let db = Database::in_memory().await.unwrap();
        db.seed_demo_data().await.unwrap();
        sqlx::raw_sql(EARLIER_CONTENT)
            .execute(&db.pool)
            .await
            .unwrap();
        sqlx::raw_sql(DAILY_AND_FEEDBACK)
            .execute(&db.pool)
            .await
            .unwrap();
        sqlx::raw_sql(r#"
            INSERT INTO ai_settings (id,provider,base_url,model,keychain_account,enabled,updated_at,consent_granted)
                VALUES (1,'deepseek','https://secret-provider.invalid','model','KEY-CANARY',1,'now',1);
            INSERT INTO sync_runs (id,status,cursor_json,started_at)
                VALUES ('sensitive','complete','{"cookie":"COOKIE-CANARY"}','now');
            UPDATE videos SET cover_url='https://example.invalid/cover?token=COVER-CANARY' WHERE id='video-real';
        "#).execute(&db.pool).await.unwrap();
        sqlx::query(r#"
            INSERT INTO analyses (id,video_id,source_kind,source_hash,provider,model,summary,quality_level,
                status,analysis_version,is_current,created_at,updated_at,overview,embedding_json)
            VALUES ('trusted','video-real','metadata','hash','deepseek','model','可信线索','limited',
                'complete',?,1,'2026-12-01T10:00:00Z','2026-12-01T10:00:00Z','内容线索','EMBED-CANARY'),
                ('stale','video-real','metadata','hash-old','deepseek','model','旧结果','limited',
                'complete','old',0,'2026-12-01T10:00:00Z','2026-12-01T10:00:00Z','旧结果',NULL)
        "#).bind(CURRENT_ANALYSIS_VERSION).execute(&db.pool).await.unwrap();

        let backup = db.backup_snapshot().await.unwrap();
        let summary = backup.summary();
        assert_eq!(
            (
                summary.items,
                summary.memberships,
                summary.feedback,
                summary.analyses
            ),
            (1, 2, 1, 1)
        );
        let data = backup.encode().unwrap();
        let text = String::from_utf8(data.clone()).unwrap();
        for excluded in [
            "KEY-CANARY",
            "COOKIE-CANARY",
            "COVER-CANARY",
            "EMBED-CANARY",
            "secret-provider.invalid",
            "ai_settings",
            "cursor_json",
            "video-watch-later",
            "旧结果",
        ] {
            assert!(!text.contains(excluded), "{excluded}");
        }

        let restored = Database::in_memory().await.unwrap();
        sqlx::query(
            "INSERT INTO ai_settings (id,provider,base_url,model,keychain_account,enabled,updated_at,consent_granted)              VALUES (1,'deepseek','https://local-provider.invalid','local-model','local-key',1,'now',1)",
        )
        .execute(&restored.pool)
        .await
        .unwrap();
        restored
            .restore_snapshot(&Snapshot::decode(&data).unwrap())
            .await
            .unwrap();
        assert_eq!(
            restored.backup_snapshot().await.unwrap().tables,
            backup.tables
        );
        let settings: (String, i64) =
            sqlx::query_as("SELECT keychain_account, enabled FROM ai_settings WHERE id = 1")
                .fetch_one(&restored.pool)
                .await
                .unwrap();
        assert_eq!(settings, ("local-key".to_string(), 0));
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM library_search_keys")
                .fetch_one(&restored.pool)
                .await
                .unwrap(),
            1
        );
        assert!(matches!(
            restored.restore_snapshot(&backup).await,
            Err(BackupError::LibraryNotEmpty)
        ));
        let (html, count) = restored.export_bookmarks().await.unwrap();
        assert_eq!(count, 1);
        assert!(html.contains("中文收藏 &lt;&amp;&quot;测试&quot;&gt;"));
        assert!(!html.contains("示例"));
    }

    #[tokio::test]
    async fn migrated_old_database_can_export_and_restore_delayed_item() {
        let path =
            std::env::temp_dir().join(format!("weijin-backup-old-{}.sqlite3", Uuid::new_v4()));
        let legacy = SqlitePoolOptions::new()
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&path)
                    .create_if_missing(true)
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        MIGRATOR.run_to(4, &legacy).await.unwrap();
        sqlx::raw_sql(EARLIER_CONTENT)
            .execute(&legacy)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO feedback_events (id,entry_id,action,created_at) VALUES
            ('legacy','entry-real','later','2026-12-02T10:00:00Z')",
        )
        .execute(&legacy)
        .await
        .unwrap();
        sqlx::raw_sql(
            "INSERT INTO recommendation_generations (id,algorithm_version,generated_at)
             VALUES ('old-generation','recall-v1','2026-12-01T10:00:00Z');
             INSERT INTO recommendation_exposures
                 (id,generation_id,entry_id,candidate_pool,reason_code,position,shown_at)
             VALUES ('old-exposure','old-generation','entry-real','watch_later_unfinished',
                 'watch_later_unfinished',0,'2026-12-01T10:00:00Z');",
        )
        .execute(&legacy)
        .await
        .unwrap();
        legacy.close().await;

        let upgraded = Database::connect(&path).await.unwrap();
        let roundtrip =
            Snapshot::decode(&upgraded.backup_snapshot().await.unwrap().encode().unwrap()).unwrap();
        let new = Database::in_memory().await.unwrap();
        new.restore_snapshot(&roundtrip).await.unwrap();
        let (state, deferred): (String, String) = sqlx::query_as(
            "SELECT state, deferred_until FROM library_entries WHERE id = 'entry-real'",
        )
        .fetch_one(&new.pool)
        .await
        .unwrap();
        assert_eq!(
            (state.as_str(), deferred.as_str()),
            ("pending", "2026-12-10T10:00:00Z")
        );
        assert_eq!(new.backup_snapshot().await.unwrap().summary().feedback, 1);
        let exposure_label: String =
            sqlx::query_scalar("SELECT candidate_pool FROM recommendation_exposures")
                .fetch_one(&new.pool)
                .await
                .unwrap();
        assert_eq!(exposure_label, "watch_later_unfinished");
        upgraded.close_for_backup().await;
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn corrupt_files_mismatched_counts_and_invalid_relations_are_rejected_atomically() {
        let db = Database::in_memory().await.unwrap();
        sqlx::raw_sql(EARLIER_CONTENT)
            .execute(&db.pool)
            .await
            .unwrap();
        let backup = db.backup_snapshot().await.unwrap().encode().unwrap();
        let changed = String::from_utf8(backup.clone())
            .unwrap()
            .replace("原内容简介", "篡改");
        assert!(matches!(
            Snapshot::decode(changed.as_bytes()),
            Err(BackupError::Invalid)
        ));
        let unsupported = String::from_utf8(backup.clone())
            .unwrap()
            .replace("\"version\":1", "\"version\":2");
        assert!(matches!(
            Snapshot::decode(unsupported.as_bytes()),
            Err(BackupError::Unsupported)
        ));

        let mut snapshot = Snapshot::decode(&backup).unwrap();
        snapshot.counts.insert("videos".to_owned(), 8);
        assert!(matches!(snapshot.encode(), Err(BackupError::Invalid)));

        let mut snapshot = Snapshot::decode(&backup).unwrap();
        let rows = snapshot.tables.get_mut("source_memberships").unwrap();
        rows[0][9] = Value::String("douyin".to_owned());
        let empty = Database::in_memory().await.unwrap();
        assert!(matches!(
            empty.restore_snapshot(&snapshot).await,
            Err(BackupError::Invalid)
        ));
        assert_eq!(empty.backup_snapshot().await.unwrap().summary().items, 0);

        let mut snapshot = Snapshot::decode(&backup).unwrap();
        let rows = snapshot.tables.get_mut("source_memberships").unwrap();
        rows[0][1] = Value::String("missing-entry".to_owned());
        assert!(matches!(
            empty.restore_snapshot(&snapshot).await,
            Err(BackupError::Invalid)
        ));
        assert_eq!(empty.backup_snapshot().await.unwrap().summary().items, 0);
    }

    #[test]
    fn bookmarks_quote_attributes_and_reject_noncanonical_targets() {
        let rows = [
            (
                "bilibili".to_owned(),
                "<脚本>".to_owned(),
                "https://www.bilibili.com/video/BV1?a=1&b=2".to_owned(),
            ),
            (
                "bilibili".to_owned(),
                "unsafe".to_owned(),
                "https://evil@www.bilibili.com/video/BV1".to_owned(),
            ),
            (
                "bilibili".to_owned(),
                "unsafe".to_owned(),
                "https://www.bilibili.com/other/redirect".to_owned(),
            ),
            (
                "douyin".to_owned(),
                "unsafe".to_owned(),
                "javascript:evil".to_owned(),
            ),
        ];
        let (output, count) = bookmark_html(&rows);
        assert_eq!(count, 1);
        assert!(output.contains("a=1&amp;b=2"));
        assert!(output.contains("&lt;脚本&gt;"));
        assert!(!output.contains("unsafe"));
    }
}
