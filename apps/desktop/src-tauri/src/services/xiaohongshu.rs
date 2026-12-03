use std::sync::Arc;

use chrono::Utc;
use thiserror::Error;

use crate::{
    domain::{ContentPlatform, SourceSnapshot, SourceType},
    storage::{StorageError, SyncRepository},
    web_session::{WebSession, WebSessionError, WebSessionStore},
    xiaohongshu::XhsItems,
};

use super::bilibili::{AuthStatusView, SyncSummaryView};

#[derive(Debug, Error)]
pub enum XiaohongshuServiceError {
    #[error(transparent)]
    Session(#[from] WebSessionError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("尚未连接小红书账号")]
    NotAuthenticated,
    #[error("小红书登录信息不完整")]
    Unauthorized,
}

pub struct XiaohongshuService {
    sessions: Arc<dyn WebSessionStore>,
    repository: Arc<dyn SyncRepository>,
}

impl XiaohongshuService {
    pub fn new(sessions: Arc<dyn WebSessionStore>, repository: Arc<dyn SyncRepository>) -> Self {
        Self {
            sessions,
            repository,
        }
    }

    pub fn auth_status(&self) -> Result<AuthStatusView, XiaohongshuServiceError> {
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
    ) -> Result<AuthStatusView, XiaohongshuServiceError> {
        if !has_xiaohongshu_login_cookie(&cookie_header) {
            return Err(XiaohongshuServiceError::Unauthorized);
        }
        self.sessions.save(&WebSession::new(cookie_header))?;
        Ok(AuthStatusView {
            connected: true,
            user_id: None,
            display_name: None,
        })
    }

    pub fn session(&self) -> Result<WebSession, XiaohongshuServiceError> {
        self.sessions
            .load()?
            .ok_or(XiaohongshuServiceError::NotAuthenticated)
    }

    pub async fn sync_items(
        &self,
        result: XhsItems,
        is_complete: bool,
    ) -> Result<SyncSummaryView, XiaohongshuServiceError> {
        self.session()?;
        let observed_at = Utc::now();
        let imported_count = result.items.len();
        let is_complete = is_complete && result.skipped_count == 0;
        self.repository
            .reconcile_source_snapshot(SourceSnapshot {
                is_complete,
                platform: ContentPlatform::Xiaohongshu,
                source_type: SourceType::Favourite,
                remote_source_id: "collection".to_owned(),
                source_name: "小红书收藏".to_owned(),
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
            warning_count: result.skipped_count.max(usize::from(!is_complete)),
            warning_code: (!is_complete).then_some("incomplete_snapshot"),
            synced_at: observed_at,
        })
    }

    pub fn disconnect(&self) -> Result<(), XiaohongshuServiceError> {
        self.sessions.delete()?;
        Ok(())
    }
}

fn has_xiaohongshu_login_cookie(cookie_header: &str) -> bool {
    let mut has_a1 = false;
    let mut has_web_session = false;
    for pair in cookie_header.split(';') {
        match pair.trim().split('=').next().unwrap_or_default() {
            "a1" => has_a1 = true,
            "web_session" => has_web_session = true,
            _ => {}
        }
    }
    has_a1 && has_web_session
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_both_persistent_login_cookies() {
        assert!(has_xiaohongshu_login_cookie(
            "a1=one; web_session=two; webId=three"
        ));
        assert!(!has_xiaohongshu_login_cookie("a1=one; webId=three"));
        assert!(!has_xiaohongshu_login_cookie("web_session=two"));
    }
}
