use std::future::Future;

use tokio::sync::Mutex;

use crate::{
    domain::ContentPlatform,
    services::SyncSummaryView,
    storage::{SyncCounts, SyncHistory, SyncStatusView},
};

use super::CommandError;

pub(super) struct SyncCoordinator {
    history: SyncHistory,
    locks: [Mutex<()>; 4],
}

impl SyncCoordinator {
    pub fn new(history: SyncHistory) -> Self {
        Self {
            history,
            locks: Default::default(),
        }
    }

    fn lock_for(&self, platform: ContentPlatform) -> &Mutex<()> {
        &self.locks[match platform {
            ContentPlatform::Bilibili => 0,
            ContentPlatform::Zhihu => 1,
            ContentPlatform::Douyin => 2,
            ContentPlatform::Xiaohongshu => 3,
        }]
    }

    pub async fn run(
        &self,
        platform: ContentPlatform,
        operation: impl Future<Output = Result<SyncSummaryView, CommandError>>,
    ) -> Result<SyncSummaryView, CommandError> {
        let _guard = self
            .lock_for(platform)
            .try_lock()
            .map_err(|_| CommandError::sync_error("sync_in_progress", "该平台正在同步"))?;
        let history_error =
            |_| CommandError::sync_error("sync_history_error", "无法保存本次同步记录");
        let id = self.history.start(platform).await.map_err(history_error)?;
        let result = operation.await;
        let outcome = result
            .as_ref()
            .map(|summary| SyncCounts {
                imported: summary.imported_count,
                sources: summary.source_count,
                warnings: summary.warning_count,
                warning_code: summary.warning_code,
            })
            .map_err(|error| error.code.as_str());
        self.history
            .finish(&id, outcome)
            .await
            .map_err(history_error)?;
        result
    }

    pub async fn latest(&self) -> Result<Vec<SyncStatusView>, CommandError> {
        let mut statuses =
            self.history.latest().await.map_err(|_| {
                CommandError::sync_error("sync_history_error", "无法读取本地同步记录")
            })?;
        for status in &mut statuses {
            if status.status == "running"
                && let Some(platform) = ContentPlatform::from_db_value(&status.platform)
                && self.lock_for(platform).try_lock().is_ok()
            {
                status.status = "interrupted".to_owned();
                status.error_code = Some("interrupted".to_owned());
            }
        }
        Ok(statuses)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Database;

    #[tokio::test]
    async fn same_platform_cannot_start_twice_and_failures_remain_visible() {
        let database = Database::in_memory().await.unwrap();
        let sync = SyncCoordinator::new(database.sync_history());
        let first = sync.run(ContentPlatform::Bilibili, async {
            let nested = sync.run(ContentPlatform::Bilibili, async {
                panic!("重复同步不应发出请求");
            });
            assert_eq!(nested.await.unwrap_err().code, "sync_in_progress");
            assert_eq!(sync.latest().await.unwrap()[0].status, "running");
            Err(CommandError::sync_error("network_error", "测试网络故障"))
        });
        assert_eq!(first.await.unwrap_err().code, "network_error");
        let statuses = sync.latest().await.unwrap();
        assert_eq!(statuses[0].status, "failed");
        assert_eq!(statuses[0].error_code.as_deref(), Some("network_error"));

        database
            .sync_history()
            .start(ContentPlatform::Zhihu)
            .await
            .unwrap();
        let latest = sync.latest().await.unwrap();
        assert_eq!(latest[1].status, "interrupted");
    }
}
