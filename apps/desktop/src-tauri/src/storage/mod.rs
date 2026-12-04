mod analysis;
pub(crate) mod backup;
mod collection;
mod daily_recall;
mod jobs;
mod repository;
mod sync_history;

use std::path::Path;

use chrono::{Duration, Utc};
use serde::Serialize;
use sqlx::{SqlitePool, migrate::Migrator, sqlite::SqlitePoolOptions};

pub use analysis::{
    AnalysisCompletion, AnalysisRepository, AnalysisStart, SqliteAnalysisRepository,
};
pub use jobs::{
    AnalysisCardUpdate, AnalysisJob, AnalysisJobRepository, AnalysisQueueStatus,
    SqliteAnalysisJobRepository,
};
pub use repository::{LibraryRepository, SqliteLibraryRepository, StorageError, SyncRepository};

pub(crate) use sync_history::{SyncCounts, SyncHistory, SyncStatusView};

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

#[derive(Clone)]
pub struct Database {
    pool: SqlitePool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LibrarySetup {
    Empty,
    Demo,
    Ready,
}

impl Database {
    pub async fn connect(path: &Path) -> Result<Self, StorageError> {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await?;
        MIGRATOR.run(&pool).await?;

        Ok(Self { pool })
    }

    pub(crate) async fn in_memory() -> Result<Self, StorageError> {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await?;
        MIGRATOR.run(&pool).await?;
        Ok(Self { pool })
    }

    pub(crate) async fn close_for_backup(self) {
        self.pool.close().await;
    }

    pub(crate) fn sync_history(&self) -> SyncHistory {
        SyncHistory::new(self.pool.clone())
    }

    pub fn repository(&self) -> SqliteLibraryRepository {
        SqliteLibraryRepository::new(self.pool.clone())
    }

    pub fn analysis_repository(&self) -> SqliteAnalysisRepository {
        SqliteAnalysisRepository::new(self.pool.clone())
    }

    pub fn analysis_job_repository(&self) -> SqliteAnalysisJobRepository {
        SqliteAnalysisJobRepository::new(self.pool.clone())
    }

    pub(crate) async fn library_setup(&self) -> Result<LibrarySetup, StorageError> {
        let (real, demo) = sqlx::query_as::<_, (bool, bool)>(
            "SELECT EXISTS (SELECT 1 FROM videos WHERE is_demo = 0),
                    EXISTS (SELECT 1 FROM videos WHERE is_demo = 1)",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(match (real, demo) {
            (true, _) => LibrarySetup::Ready,
            (false, true) => LibrarySetup::Demo,
            _ => LibrarySetup::Empty,
        })
    }

    pub async fn seed_demo_data(&self) -> Result<(), StorageError> {
        let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let has_content: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM videos)")
            .fetch_one(&mut *transaction)
            .await?;
        if has_content {
            transaction.commit().await?;
            return Ok(());
        }

        let now = Utc::now();
        let fixtures = [
            DemoFixture {
                id: "entry-watch-later",
                video_id: "video-watch-later",
                analysis_id: "analysis-watch-later",
                membership_id: "membership-watch-later",
                bvid: "BV1RecallWL01",
                title: "从零理解本地大模型：推理、量化与部署取舍",
                creator: "示例科技频道",
                duration_seconds: 1860,
                progress_ratio: 0.38,
                source_type: "watch_later",
                source_id: "watch-later",
                source_name: "稍后再看",
                days_ago: 18,
                summary: "梳理本地大模型部署时最关键的硬件、量化和隐私取舍，适合已经开始尝试 Ollama 的用户继续观看。",
                tags: &["本地 AI", "Ollama", "模型部署"],
                quality: "full",
            },
            DemoFixture {
                id: "entry-favourite",
                video_id: "video-favourite",
                analysis_id: "analysis-favourite",
                membership_id: "membership-favourite",
                bvid: "BV1RecallFV02",
                title: "收藏很多却从不回看？重新设计你的信息输入系统",
                creator: "示例效率频道",
                duration_seconds: 920,
                progress_ratio: 0.0,
                source_type: "favourite",
                source_id: "folder-productivity",
                source_name: "效率与方法",
                days_ago: 62,
                summary: "视频讨论收藏行为为何容易制造信息债务，并给出从收集、筛选到定期回顾的最小闭环。",
                tags: &["信息管理", "收藏", "效率"],
                quality: "full",
            },
            DemoFixture {
                id: "entry-old-interest",
                video_id: "video-old-interest",
                analysis_id: "analysis-old-interest",
                membership_id: "membership-old-interest",
                bvid: "BV1RecallOLD3",
                title: "向量检索到底解决什么问题？Embedding 直觉入门",
                creator: "示例 AI 学习频道",
                duration_seconds: 1430,
                progress_ratio: 0.12,
                source_type: "favourite",
                source_id: "folder-ai",
                source_name: "AI 学习",
                days_ago: 420,
                summary: "用直观例子解释 Embedding 和相似度检索，可帮助理解为什么近期的 AI 知识库内容会关联到这条旧收藏。",
                tags: &["AI", "Embedding", "向量检索"],
                quality: "full",
            },
            DemoFixture {
                id: "entry-recent",
                video_id: "video-recent",
                analysis_id: "analysis-recent",
                membership_id: "membership-recent",
                bvid: "BV1RecallNEW4",
                title: "个人知识库产品的 MVP 应该砍掉哪些功能",
                creator: "示例产品频道",
                duration_seconds: 680,
                progress_ratio: 0.0,
                source_type: "favourite",
                source_id: "folder-product",
                source_name: "产品思考",
                days_ago: 2,
                summary: "当前只有标题与简介可用，系统先提供有限来源摘要，不阻塞内容进入回看动态。",
                tags: &["产品设计", "MVP", "知识库"],
                quality: "limited",
            },
        ];

        for fixture in fixtures {
            let saved_at = now - Duration::days(fixture.days_ago);
            let timestamp = now.to_rfc3339();
            let saved_at_text = saved_at.to_rfc3339();
            let tags_json = serde_json::to_string(fixture.tags)?;

            sqlx::query(
                r#"
                INSERT OR IGNORE INTO videos (
                    id, bvid, platform, external_id, canonical_url,
                    title, creator, duration_seconds, description,
                    platform_tags_json, availability, created_at, updated_at, is_demo
                ) VALUES (?, ?, 'bilibili', ?, ?, ?, ?, ?, '', ?, 'available', ?, ?, 1)
                "#,
            )
            .bind(fixture.video_id)
            .bind(fixture.bvid)
            .bind(fixture.bvid)
            .bind(format!("https://www.bilibili.com/video/{}", fixture.bvid))
            .bind(fixture.title)
            .bind(fixture.creator)
            .bind(fixture.duration_seconds)
            .bind(&tags_json)
            .bind(&timestamp)
            .bind(&timestamp)
            .execute(&mut *transaction)
            .await?;

            sqlx::query(
                r#"
                INSERT OR IGNORE INTO library_entries (
                    id, video_id, state, progress_seconds, progress_ratio,
                    first_saved_at, last_saved_at, last_upstream_seen_at,
                    created_at, updated_at
                ) VALUES (?, ?, 'pending', ?, ?, ?, ?, ?, ?, ?)
                "#,
            )
            .bind(fixture.id)
            .bind(fixture.video_id)
            .bind((fixture.duration_seconds as f64 * fixture.progress_ratio) as i64)
            .bind(fixture.progress_ratio)
            .bind(&saved_at_text)
            .bind(&saved_at_text)
            .bind(&timestamp)
            .bind(&timestamp)
            .bind(&timestamp)
            .execute(&mut *transaction)
            .await?;

            sqlx::query(
                r#"
                INSERT OR IGNORE INTO source_memberships (
                    id, entry_id, platform, source_type, remote_source_id, source_name,
                    saved_at, observed, created_at, updated_at
                ) VALUES (?, ?, 'bilibili', ?, ?, ?, ?, 1, ?, ?)
                "#,
            )
            .bind(fixture.membership_id)
            .bind(fixture.id)
            .bind(fixture.source_type)
            .bind(fixture.source_id)
            .bind(fixture.source_name)
            .bind(&saved_at_text)
            .bind(&timestamp)
            .bind(&timestamp)
            .execute(&mut *transaction)
            .await?;

            sqlx::query(
                r#"
                INSERT OR IGNORE INTO analyses (
                    id, video_id, source_kind, source_hash, provider, model,
                    summary, tags_json, quality_level, status,
                    analysis_version, is_current, created_at, updated_at
                ) VALUES (?, ?, 'fixture', ?, 'fixture', 'deterministic-v1',
                          ?, ?, ?, 'complete', 'demo-v1', 1, ?, ?)
                "#,
            )
            .bind(fixture.analysis_id)
            .bind(fixture.video_id)
            .bind(format!("fixture:{}", fixture.video_id))
            .bind(fixture.summary)
            .bind(&tags_json)
            .bind(fixture.quality)
            .bind(&timestamp)
            .bind(&timestamp)
            .execute(&mut *transaction)
            .await?;
        }
        transaction.commit().await?;

        Ok(())
    }
}

struct DemoFixture<'a> {
    id: &'a str,
    video_id: &'a str,
    analysis_id: &'a str,
    membership_id: &'a str,
    bvid: &'a str,
    title: &'a str,
    creator: &'a str,
    duration_seconds: i64,
    progress_ratio: f64,
    source_type: &'a str,
    source_id: &'a str,
    source_name: &'a str,
    days_ago: i64,
    summary: &'a str,
    tags: &'a [&'a str],
    quality: &'a str,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fresh_library_explicitly_enters_demo_and_sync_keeps_real_content() {
        use crate::domain::{ContentPlatform, ImportedContent, SourceSnapshot, SourceType};

        let database = Database::in_memory().await.unwrap();
        assert_eq!(database.library_setup().await.unwrap(), LibrarySetup::Empty);
        database.seed_demo_data().await.unwrap();
        assert_eq!(database.library_setup().await.unwrap(), LibrarySetup::Demo);
        let analysis = database.analysis_repository();
        assert!(
            analysis
                .list_analysis_candidates(10)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            analysis.get_analysis_candidate("entry-watch-later").await,
            Err(StorageError::NotFound)
        ));
        assert_eq!(
            database
                .analysis_job_repository()
                .enqueue_incomplete(Utc::now())
                .await
                .unwrap(),
            0
        );

        let repository = database.repository();
        repository.remove_demo_data().await.unwrap();
        assert_eq!(database.library_setup().await.unwrap(), LibrarySetup::Empty);

        database.seed_demo_data().await.unwrap();
        let now = Utc::now();
        repository
            .reconcile_source_snapshot(SourceSnapshot {
                is_complete: true,
                platform: ContentPlatform::Zhihu,
                source_type: SourceType::Favourite,
                remote_source_id: "real".to_owned(),
                source_name: "真实".to_owned(),
                observed_at: now,
                items: vec![ImportedContent {
                    platform: ContentPlatform::Zhihu,
                    external_id: "article:42".to_owned(),
                    canonical_url: "https://zhuanlan.zhihu.com/p/42".to_owned(),
                    title: "真实收藏".to_owned(),
                    creator: "本地测试".to_owned(),
                    cover_url: None,
                    duration_seconds: 0,
                    description: String::new(),
                    platform_tags: vec![],
                    saved_at: now,
                    progress_seconds: 0,
                    progress_ratio: 0.0,
                }],
            })
            .await
            .unwrap();
        repository.remove_demo_data().await.unwrap();
        database.seed_demo_data().await.unwrap();
        let ids = sqlx::query_scalar::<_, String>("SELECT title FROM videos")
            .fetch_all(&database.pool)
            .await
            .unwrap();
        assert_eq!(ids, ["真实收藏"]);
        assert_eq!(database.library_setup().await.unwrap(), LibrarySetup::Ready);
    }

    #[tokio::test]
    async fn upgrade_preserves_explicit_legacy_consent_and_marks_sample_rows() {
        let path =
            std::env::temp_dir().join(format!("weijin-pilot-upgrade-{}.db", uuid::Uuid::new_v4()));
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true)
            .foreign_keys(true);
        let old = SqlitePoolOptions::new()
            .connect_with(options)
            .await
            .unwrap();
        MIGRATOR.run_to(8, &old).await.unwrap();
        sqlx::raw_sql(
            r#"
            INSERT INTO ai_settings (id,provider,base_url,model,keychain_account,enabled,updated_at)
            VALUES (1,'deepseek','https://example.invalid','test','local',1,'now');
            INSERT INTO videos (id,bvid,title,creator,duration_seconds,created_at,updated_at)
            VALUES ('video-watch-later','fixture','示例','测试',0,'now','now'),
                   ('real-video','real','真实','测试',0,'now','now');
        "#,
        )
        .execute(&old)
        .await
        .unwrap();
        old.close().await;

        let opened = Database::connect(&path).await.unwrap();
        let settings = opened
            .analysis_repository()
            .get_ai_settings()
            .await
            .unwrap()
            .unwrap();
        assert!(settings.consent_granted && settings.enabled);
        assert_eq!(opened.library_setup().await.unwrap(), LibrarySetup::Ready);
        opened.repository().remove_demo_data().await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT id FROM videos")
                .fetch_all(&opened.pool)
                .await
                .unwrap(),
            ["real-video"]
        );
        opened.pool.close().await;
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn demo_seed_is_idempotent_and_keeps_memberships_unique() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        database.seed_demo_data().await.expect("首次导入应成功");
        database.seed_demo_data().await.expect("重复导入应成功");

        let video_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM videos")
            .fetch_one(&database.pool)
            .await
            .expect("应能统计视频");
        let membership_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM source_memberships")
            .fetch_one(&database.pool)
            .await
            .expect("应能统计来源关系");

        assert_eq!(video_count, 4);
        assert_eq!(membership_count, 4);
    }
}
