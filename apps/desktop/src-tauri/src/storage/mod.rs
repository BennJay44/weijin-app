mod analysis;
mod collection;
mod daily_recall;
mod jobs;
mod repository;
mod sync_history;

use std::path::Path;

use chrono::{Duration, Utc};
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

    #[cfg(test)]
    pub async fn in_memory() -> Result<Self, StorageError> {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await?;
        MIGRATOR.run(&pool).await?;
        Ok(Self { pool })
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

    pub async fn seed_demo_data(&self) -> Result<(), StorageError> {
        let video_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM videos")
            .fetch_one(&self.pool)
            .await?;
        if video_count > 0 {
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

        let mut transaction = self.pool.begin().await?;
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
                    platform_tags_json, availability, created_at, updated_at
                ) VALUES (?, ?, 'bilibili', ?, ?, ?, ?, ?, '', ?, 'available', ?, ?)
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
