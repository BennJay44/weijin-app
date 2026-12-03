use std::sync::Arc;

use chrono::Utc;
use thiserror::Error;

use crate::{
    domain::{ContentPlatform, SourceSnapshot, SourceType},
    douyin::{DouyinGateway, DouyinGatewayError},
    storage::{StorageError, SyncRepository},
    web_session::{WebSession, WebSessionError, WebSessionStore},
};

use super::bilibili::{AuthStatusView, SyncSummaryView};

#[derive(Debug, Error)]
pub enum DouyinServiceError {
    #[error(transparent)]
    Gateway(#[from] DouyinGatewayError),
    #[error(transparent)]
    Session(#[from] WebSessionError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("尚未连接抖音账号")]
    NotAuthenticated,
}

pub struct DouyinService {
    gateway: Arc<dyn DouyinGateway>,
    sessions: Arc<dyn WebSessionStore>,
    repository: Arc<dyn SyncRepository>,
}

impl DouyinService {
    pub fn new(
        gateway: Arc<dyn DouyinGateway>,
        sessions: Arc<dyn WebSessionStore>,
        repository: Arc<dyn SyncRepository>,
    ) -> Self {
        Self {
            gateway,
            sessions,
            repository,
        }
    }

    pub fn auth_status(&self) -> Result<AuthStatusView, DouyinServiceError> {
        let session = self.sessions.load()?;
        Ok(AuthStatusView {
            connected: session.is_some(),
            user_id: None,
            display_name: None,
        })
    }

    pub fn complete_login(
        &self,
        cookie_header: String,
    ) -> Result<AuthStatusView, DouyinServiceError> {
        if !has_douyin_login_cookie(&cookie_header) {
            return Err(DouyinGatewayError::Unauthorized.into());
        }
        self.sessions.save(&WebSession::new(cookie_header))?;
        Ok(AuthStatusView {
            connected: true,
            user_id: None,
            display_name: None,
        })
    }

    pub async fn sync_library(&self) -> Result<SyncSummaryView, DouyinServiceError> {
        let session = self
            .sessions
            .load()?
            .ok_or(DouyinServiceError::NotAuthenticated)?;
        let result = self.gateway.collection_items(&session).await?;
        let observed_at = Utc::now();
        let imported_count = result.items.len();
        self.repository
            .reconcile_source_snapshot(SourceSnapshot {
                is_complete: result.skipped_count == 0,
                platform: ContentPlatform::Douyin,
                source_type: SourceType::Favourite,
                remote_source_id: "collection".to_owned(),
                source_name: "抖音收藏".to_owned(),
                items: result.items,
                observed_at,
            })
            .await?;
        if imported_count > 0 {
            self.repository.remove_demo_data().await?;
        }
        Ok(SyncSummaryView {
            imported_count,
            source_count: 1,
            warning_count: result.skipped_count,
            warning_code: (result.skipped_count > 0).then_some("incomplete_snapshot"),
            synced_at: observed_at,
        })
    }

    pub fn disconnect(&self) -> Result<(), DouyinServiceError> {
        self.sessions.delete()?;
        Ok(())
    }
}

fn has_douyin_login_cookie(cookie_header: &str) -> bool {
    cookie_header.split(';').any(|pair| {
        let name = pair.trim().split('=').next().unwrap_or_default();
        matches!(name, "sessionid" | "sessionid_ss" | "sid_guard")
    })
}
