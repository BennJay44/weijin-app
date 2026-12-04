use chrono::{DateTime, Duration, Utc};
use sqlx::{FromRow, QueryBuilder, Sqlite, SqlitePool};

use crate::domain::{
    AnalysisQuality, CURRENT_ANALYSIS_VERSION, ConsumptionState, ContentPlatform, LibraryCursor,
    LibraryFolderKey, LibraryFolderView, LibraryItemView, LibraryPageView, LibraryQuery,
    LibraryStatusFilter, SourceType,
};

use super::StorageError;

const PAGE_SIZE: usize = 50;
const UNAVAILABLE: &str = "(v.availability <> 'available' OR NOT EXISTS (
    SELECT 1 FROM source_memberships active WHERE active.entry_id = le.id AND active.observed = 1
))";

#[derive(FromRow)]
struct CollectionRow {
    id: String,
    platform: String,
    title: String,
    creator: String,
    content_url: String,
    cover_url: Option<String>,
    duration_seconds: i64,
    progress_ratio: f64,
    summary: Option<String>,
    analysis_tags: Option<String>,
    platform_tags: String,
    analysis_quality: String,
    saved_at: String,
    state: String,
    deferred_until: Option<String>,
    unavailable: bool,
}

fn parse_platform(value: &str) -> Result<ContentPlatform, StorageError> {
    ContentPlatform::from_db_value(value)
        .ok_or_else(|| StorageError::InvalidData("未知内容平台".to_owned()))
}

impl CollectionRow {
    fn into_view(self) -> Result<LibraryItemView, StorageError> {
        let mut tags = self
            .analysis_tags
            .as_deref()
            .and_then(|json| serde_json::from_str::<Vec<String>>(json).ok())
            .unwrap_or_default();
        for tag in serde_json::from_str::<Vec<String>>(&self.platform_tags).unwrap_or_default() {
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }

        Ok(LibraryItemView {
            id: self.id,
            platform: parse_platform(&self.platform)?,
            title: self.title,
            creator: self.creator,
            content_url: self.content_url,
            cover_url: self.cover_url,
            duration_seconds: self.duration_seconds,
            progress_ratio: self.progress_ratio,
            summary: self.summary,
            tags,
            analysis_quality: AnalysisQuality::from_db_value(&self.analysis_quality),
            saved_at: self.saved_at,
            state: ConsumptionState::from_db_value(&self.state)?,
            deferred_until: self.deferred_until,
            unavailable: self.unavailable,
        })
    }
}

pub(super) async fn search(
    pool: &SqlitePool,
    input: &LibraryQuery,
    now: DateTime<Utc>,
) -> Result<LibraryPageView, StorageError> {
    let terms: Vec<&str> = input.query.split_whitespace().collect();
    let full_text_terms: Vec<String> = terms
        .iter()
        .filter(|term| term.chars().count() >= 3)
        .map(|term| format!("\"{}\"", term.replace('"', "\"\"")))
        .collect();

    let mut sql = QueryBuilder::<Sqlite>::new(
        r#"
        SELECT le.id, v.platform, v.title, v.creator, v.canonical_url AS content_url, v.cover_url,
               v.duration_seconds, le.progress_ratio, COALESCE(a.summary, a.overview) AS summary,
               a.tags_json AS analysis_tags, v.platform_tags_json AS platform_tags,
               COALESCE(a.quality_level, 'pending') AS analysis_quality,
               le.last_saved_at AS saved_at, le.state, le.deferred_until,
        "#,
    );
    sql.push(UNAVAILABLE);
    sql.push(
        r#"
        AS unavailable
        FROM library_entries le
        JOIN videos v ON v.id = le.video_id
        LEFT JOIN analyses a ON a.video_id = v.id AND a.is_current = 1 AND a.status = 'complete'
          AND (a.analysis_version =
        "#,
    );
    sql.push_bind(CURRENT_ANALYSIS_VERSION);
    sql.push(" OR a.provider = 'fixture')");
    if !terms.is_empty() {
        sql.push(
            " JOIN library_search_keys k ON k.video_id = v.id
                   JOIN library_search ON library_search.rowid = k.id",
        );
    }
    sql.push(" WHERE 1 = 1");
    if !full_text_terms.is_empty() {
        sql.push(" AND library_search MATCH ")
            .push_bind(full_text_terms.join(" AND "));
    }
    // Verify literal membership for short queries and exclude text from stale analysis.
    for term in terms {
        sql.push(" AND (instr(lower(library_search.metadata), lower(")
            .push_bind(term)
            .push(
                ")) > 0 OR (a.id IS NOT NULL AND instr(lower(library_search.analysis_text), lower(",
            )
            .push_bind(term)
            .push(")) > 0))");
    }

    if let Some(platform) = input.platform {
        sql.push(" AND v.platform = ")
            .push_bind(platform.as_db_value());
    }
    if let Some(folder) = &input.folder {
        sql.push(
            " AND EXISTS (SELECT 1 FROM source_memberships sm
                   WHERE sm.entry_id = le.id AND sm.observed = 1 AND sm.platform = ",
        )
        .push_bind(folder.platform.as_db_value())
        .push(" AND sm.source_type = ")
        .push_bind(folder.source_type.as_db_value())
        .push(" AND sm.remote_source_id = ")
        .push_bind(&folder.remote_source_id)
        .push(")");
    }
    if let Some(status) = &input.status {
        match status {
            LibraryStatusFilter::Pending => {
                sql.push(" AND le.state = 'pending' AND NOT ")
                    .push(UNAVAILABLE)
                    .push(" AND (le.deferred_until IS NULL OR le.deferred_until <= ")
                    .push_bind(now.to_rfc3339())
                    .push(")");
            }
            LibraryStatusFilter::Deferred => {
                sql.push(" AND le.state = 'pending' AND le.deferred_until > ")
                    .push_bind(now.to_rfc3339());
            }
            LibraryStatusFilter::Mastered => {
                sql.push(" AND le.state = 'mastered'");
            }
            LibraryStatusFilter::Outdated => {
                sql.push(" AND le.state = 'outdated'");
            }
            LibraryStatusFilter::NotInterested => {
                sql.push(" AND le.state = 'not_interested'");
            }
            LibraryStatusFilter::Unavailable => {
                sql.push(" AND ").push(UNAVAILABLE);
            }
        }
    }
    if let Some(days) = input.saved_within_days {
        sql.push(" AND le.last_saved_at >= ")
            .push_bind((now - Duration::days(i64::from(days))).to_rfc3339());
    }
    if let Some(cursor) = &input.cursor {
        sql.push(" AND (le.last_saved_at, le.id) < (")
            .push_bind(&cursor.saved_at)
            .push(", ")
            .push_bind(&cursor.item_id)
            .push(")");
    }
    sql.push(" ORDER BY le.last_saved_at DESC, le.id DESC LIMIT ")
        .push_bind((PAGE_SIZE + 1) as i64);

    let mut rows = sql
        .build_query_as::<CollectionRow>()
        .fetch_all(pool)
        .await?;
    let has_more = rows.len() > PAGE_SIZE;
    if has_more {
        rows.pop();
    }
    let next_cursor = rows.last().filter(|_| has_more).map(|row| LibraryCursor {
        saved_at: row.saved_at.clone(),
        item_id: row.id.clone(),
    });
    let items = rows
        .into_iter()
        .map(CollectionRow::into_view)
        .collect::<Result<_, _>>()?;
    Ok(LibraryPageView { items, next_cursor })
}

pub(super) async fn folders(pool: &SqlitePool) -> Result<Vec<LibraryFolderView>, StorageError> {
    let rows = sqlx::query_as::<_, (String, String, String, String)>(
        r#"
        SELECT platform, source_type, remote_source_id, MAX(source_name)
        FROM source_memberships WHERE observed = 1
        GROUP BY platform, source_type, remote_source_id
        ORDER BY platform, MAX(source_name), source_type, remote_source_id
        "#,
    )
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|(platform, source_type, remote_source_id, name)| {
            let source_type = match source_type.as_str() {
                "watch_later" => SourceType::WatchLater,
                "favourite" => SourceType::Favourite,
                _ => return Err(StorageError::InvalidData("未知收藏夹类型".to_owned())),
            };
            Ok(LibraryFolderView {
                key: LibraryFolderKey {
                    platform: parse_platform(&platform)?,
                    source_type,
                    remote_source_id,
                },
                name,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use uuid::Uuid;

    use crate::{
        domain::{ImportedContent, ItemOpenOrigin, SourceSnapshot},
        services::FeedService,
        storage::{Database, MIGRATOR, SyncRepository},
    };

    use super::*;

    const FIXTURE: &str = r#"
        INSERT INTO videos (id, bvid, platform, external_id, canonical_url, title, creator,
            platform_tags_json, duration_seconds, created_at, updated_at) VALUES
        ('v1','BVTest1','bilibili','BVTest1','https://www.bilibili.com/video/BVTest1',
         '本地大模型推理：SQLite RAG 与量化 100%','阿森实验室','["端侧部署","参数压缩","C++"]',
         700,'2026-12-01T00:00:00+00:00','2026-12-01T00:00:00+00:00'),
        ('v2','zhihu:q2','zhihu','q2','https://www.zhihu.com/question/2',
         '摄影夜景 "手动" 曝光与三脚架','光圈笔记','["快门速度","夜拍"]',
         0,'2026-12-02T00:00:00+00:00','2026-12-02T00:00:00+00:00'),
        ('v3','douyin:d3','douyin','d3','https://www.douyin.com/video/3',
         '读书清单与深度阅读','读书房','["阅读","非虚构"]',
         0,'2026-11-01T00:00:00+00:00','2026-11-01T00:00:00+00:00');
        INSERT INTO library_entries (id, video_id, state, deferred_until, first_saved_at,
            last_saved_at,last_upstream_seen_at,created_at,updated_at)
        SELECT 'e' || substr(id, 2), id, CASE WHEN id='v2' THEN 'mastered' ELSE 'pending' END,
               CASE WHEN id='v1' THEN '2026-12-08T00:00:00+00:00' ELSE NULL END,
               created_at, created_at, created_at, created_at, created_at FROM videos;
        INSERT INTO source_memberships (id, entry_id, platform, source_type, remote_source_id,
            source_name, observed, saved_at, created_at, updated_at) VALUES
        ('s1','e1','bilibili','favourite','1','技术',1,'now','now','now'),
        ('s2','e1','bilibili','favourite','2','稍后研究',1,'now','now','now'),
        ('s3','e2','zhihu','favourite','1','摄影',1,'now','now','now'),
        ('s4','e3','douyin','favourite','1','阅读',0,'now','now','now');
    "#;

    fn now() -> DateTime<Utc> {
        "2026-12-03T00:00:00Z".parse().unwrap()
    }

    fn input(query: &str) -> LibraryQuery {
        LibraryQuery {
            query: query.to_owned(),
            platform: None,
            folder: None,
            status: None,
            saved_within_days: None,
            cursor: None,
        }
    }

    async fn ids(pool: &SqlitePool, input: &LibraryQuery) -> Vec<String> {
        search(pool, input, now())
            .await
            .unwrap()
            .items
            .into_iter()
            .map(|row| row.id)
            .collect()
    }

    #[tokio::test]
    async fn chinese_mixed_search_and_filters_use_local_records_without_duplicates() {
        let database = Database::in_memory().await.unwrap();
        sqlx::raw_sql(FIXTURE)
            .execute(&database.pool)
            .await
            .unwrap();

        let matrix = [
            ("本地大模型", "e1"),
            ("量化", "e1"),
            ("端侧部署", "e1"),
            ("部署", "e1"),
            ("阿森", "e1"),
            ("阿森实验室", "e1"),
            ("SQLite", "e1"),
            ("sqlite", "e1"),
            ("RAG 量化", "e1"),
            ("量化 阿森", "e1"),
            ("参数压缩", "e1"),
            ("C++", "e1"),
            ("100%", "e1"),
            ("100% _", ""),
            ("sqlite 摄影", ""),
            ("阿森 光圈", ""),
            ("量化 不存在", ""),
            ("  rag   量化 ", "e1"),
            ("端侧 C++", "e1"),
            ("夜景", "e2"),
            ("摄影夜景", "e2"),
            ("光圈 笔记", "e2"),
            ("三脚架", "e2"),
            ("快门速度", "e2"),
            ("\"手动\"", "e2"),
            ("\"手动\" 三脚架", "e2"),
            ("夜拍 SQLite", ""),
            ("曝光", "e2"),
            ("读书 清单", "e3"),
            ("深度阅读", "e3"),
            ("非虚构", "e3"),
            ("读书房", "e3"),
            ("阅读 三脚架", ""),
            ("_", ""),
        ];
        for (query, expected) in matrix {
            let expected: Vec<&str> = if expected.is_empty() {
                vec![]
            } else {
                vec![expected]
            };
            assert_eq!(
                ids(&database.pool, &input(query)).await,
                expected,
                "query {query}"
            );
        }

        let mut filters = input("");
        assert_eq!(ids(&database.pool, &filters).await, ["e2", "e1", "e3"]);
        filters.status = Some(LibraryStatusFilter::Deferred);
        assert_eq!(ids(&database.pool, &filters).await, ["e1"]);
        filters.status = Some(LibraryStatusFilter::Unavailable);
        assert_eq!(ids(&database.pool, &filters).await, ["e3"]);
        filters.status = Some(LibraryStatusFilter::Mastered);
        assert_eq!(ids(&database.pool, &filters).await, ["e2"]);
        filters.status = None;
        filters.saved_within_days = Some(7);
        assert_eq!(ids(&database.pool, &filters).await, ["e2", "e1"]);
        filters.folder = Some(LibraryFolderKey {
            platform: ContentPlatform::Bilibili,
            source_type: SourceType::Favourite,
            remote_source_id: "1".to_owned(),
        });
        assert_eq!(ids(&database.pool, &filters).await, ["e1"]);
        assert_eq!(folders(&database.pool).await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn existing_database_backfills_search_and_tracks_replaced_analysis_and_metadata() {
        let path = std::env::temp_dir().join(format!("weijin-library-{}.db", Uuid::new_v4()));
        let previous = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&path)
                    .create_if_missing(true)
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        MIGRATOR.run_to(6, &previous).await.unwrap();
        sqlx::raw_sql(FIXTURE).execute(&previous).await.unwrap();
        sqlx::query(
            r#"
            INSERT INTO analyses (id, video_id, source_kind, source_hash, provider, model, summary,
                tags_json, quality_level, status, analysis_version, is_current, created_at, updated_at)
            VALUES ('a1','v1','metadata','hash','test','test','摘要独有内容','["向量化"]','limited',
                    'complete',?,1,'now','now')
            "#,
        ).bind(CURRENT_ANALYSIS_VERSION).execute(&previous).await.unwrap();
        previous.close().await;

        let database = Database::connect(&path).await.unwrap();
        assert_eq!(ids(&database.pool, &input("摘要独有")).await, ["e1"]);
        assert_eq!(ids(&database.pool, &input("向量化 端侧")).await, ["e1"]);
        assert_eq!(ids(&database.pool, &input("SQLite")).await, ["e1"]);
        let mut filter = input("");
        filter.status = Some(LibraryStatusFilter::Mastered);
        assert_eq!(ids(&database.pool, &filter).await, ["e2"]);

        sqlx::query(
            "UPDATE analyses SET summary = '新摘要检索词', tags_json = '[]' WHERE id = 'a1'",
        )
        .execute(&database.pool)
        .await
        .unwrap();
        assert!(ids(&database.pool, &input("摘要独有")).await.is_empty());
        assert_eq!(ids(&database.pool, &input("新摘要")).await, ["e1"]);
        sqlx::query("UPDATE analyses SET analysis_version = 'stale' WHERE id = 'a1'")
            .execute(&database.pool)
            .await
            .unwrap();
        assert!(
            ids(&database.pool, &input("SQLite 新摘要"))
                .await
                .is_empty()
        );
        assert_eq!(ids(&database.pool, &input("SQLite")).await, ["e1"]);
        database
            .repository()
            .reconcile_source_snapshot(SourceSnapshot {
                is_complete: true,
                platform: ContentPlatform::Bilibili,
                source_type: SourceType::Favourite,
                remote_source_id: "1".to_owned(),
                source_name: "技术".to_owned(),
                observed_at: now(),
                items: vec![ImportedContent {
                    platform: ContentPlatform::Bilibili,
                    external_id: "BVTest1".to_owned(),
                    canonical_url: "https://www.bilibili.com/video/BVTest1".to_owned(),
                    title: "新版标题替换".to_owned(),
                    creator: "阿森实验室".to_owned(),
                    cover_url: None,
                    duration_seconds: 700,
                    description: String::new(),
                    platform_tags: Vec::new(),
                    saved_at: now(),
                    progress_seconds: 0,
                    progress_ratio: 0.0,
                }],
            })
            .await
            .unwrap();
        assert!(ids(&database.pool, &input("SQLite")).await.is_empty());
        assert_eq!(ids(&database.pool, &input("标题替换")).await, ["e1"]);

        let mut transaction = database.pool.begin().await.unwrap();
        sqlx::raw_sql(
            "DELETE FROM library_search;
            INSERT INTO library_search(rowid, metadata, analysis_text)
            SELECT id, metadata, analysis_text FROM library_search_documents;",
        )
        .execute(&mut *transaction)
        .await
        .unwrap();
        transaction.commit().await.unwrap();
        assert_eq!(ids(&database.pool, &input("标题替换")).await, ["e1"]);
        assert!(ids(&database.pool, &input("新摘要")).await.is_empty());

        database.pool.close().await;
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn library_open_does_not_write_recommendation_exposure() {
        let database = Database::in_memory().await.unwrap();
        database.seed_demo_data().await.unwrap();
        let service = FeedService::new(std::sync::Arc::new(database.repository()));
        let feed = service.get_feed().await.unwrap();
        let id = &feed.items[0].id;
        let generation_count = || {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM recommendation_generations")
                .fetch_one(&database.pool)
        };
        assert_eq!(generation_count().await.unwrap(), 1);
        ids(&database.pool, &input("量化")).await;
        service
            .record_open(id, ItemOpenOrigin::Library)
            .await
            .unwrap();
        assert_eq!(generation_count().await.unwrap(), 1);
        let recorded: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM recommendation_exposures WHERE opened_at IS NOT NULL",
        )
        .fetch_one(&database.pool)
        .await
        .unwrap();
        assert_eq!(recorded, 0);
        let last_opened: Option<String> =
            sqlx::query_scalar("SELECT last_opened_at FROM library_entries WHERE id = ?")
                .bind(id)
                .fetch_one(&database.pool)
                .await
                .unwrap();
        assert!(last_opened.is_some());
    }

    #[tokio::test]
    async fn ten_thousand_local_records_paginate_with_stable_ties() {
        let path = std::env::temp_dir().join(format!("weijin-library-bench-{}.db", Uuid::new_v4()));
        let database = Database::connect(&path).await.unwrap();
        sqlx::raw_sql(r#"
            WITH RECURSIVE seq(n) AS (VALUES (1) UNION ALL SELECT n + 1 FROM seq WHERE n < 10000)
            INSERT INTO videos(id,bvid,external_id,canonical_url,title,creator,duration_seconds,created_at,updated_at)
            SELECT printf('v%05d', n), printf('BV%05d', n), printf('BV%05d', n),
                   'https://www.bilibili.com/video/BV' || n,
                   CASE WHEN n % 8 = 0 THEN '本地大模型推理与量化 ' ELSE '摄影构图与夜景 ' END || n,
                   '测试作者' || n % 200, 0, '2026-12-01T00:00:00+00:00', '2026-12-01T00:00:00+00:00'
            FROM seq;
            INSERT INTO library_entries (id,video_id,first_saved_at,last_saved_at,last_upstream_seen_at,created_at,updated_at)
            SELECT id,id,created_at,created_at,created_at,created_at,created_at FROM videos;
        "#).execute(&database.pool).await.unwrap();

        let mut query = input("本地大模型");
        let first = search(&database.pool, &query, now()).await.unwrap();
        assert_eq!(first.items.len(), PAGE_SIZE);
        assert_eq!(first.items[0].id, "v10000");
        query.cursor = first.next_cursor;
        let second = search(&database.pool, &query, now()).await.unwrap();
        assert_eq!(second.items.len(), PAGE_SIZE);
        assert!(first.items.last().unwrap().id > second.items[0].id);

        for term in ["本地大模型", "量化", "一个不存在的词"] {
            let mut times = Vec::with_capacity(31);
            for _ in 0..31 {
                let start = Instant::now();
                let page = search(&database.pool, &input(term), now()).await.unwrap();
                assert_eq!(
                    page.items.len(),
                    if term == "一个不存在的词" {
                        0
                    } else {
                        PAGE_SIZE
                    }
                );
                times.push(start.elapsed());
            }
            times.sort();
            eprintln!("collection 10k query \"{term}\": p95 {:?}", times[29]);
        }
        database.pool.close().await;
        std::fs::remove_file(path).unwrap();
    }
}
