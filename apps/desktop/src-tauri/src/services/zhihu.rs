use std::sync::Arc;

use chrono::Utc;
use thiserror::Error;

use crate::{
    domain::{ContentPlatform, SourceSnapshot, SourceType},
    storage::{StorageError, SyncRepository},
    web_session::{WebSession, WebSessionError, WebSessionStore},
    zhihu::{ZhihuGateway, ZhihuGatewayError},
};

use super::bilibili::{AuthStatusView, SyncSummaryView};

#[derive(Debug, Error)]
pub enum ZhihuServiceError {
    #[error(transparent)]
    Gateway(#[from] ZhihuGatewayError),
    #[error(transparent)]
    Session(#[from] WebSessionError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("尚未连接知乎账号")]
    NotAuthenticated,
}

pub struct ZhihuService {
    gateway: Arc<dyn ZhihuGateway>,
    sessions: Arc<dyn WebSessionStore>,
    repository: Arc<dyn SyncRepository>,
}

impl ZhihuService {
    pub fn new(
        gateway: Arc<dyn ZhihuGateway>,
        sessions: Arc<dyn WebSessionStore>,
        repository: Arc<dyn SyncRepository>,
    ) -> Self {
        Self {
            gateway,
            sessions,
            repository,
        }
    }

    pub async fn auth_status(&self) -> Result<AuthStatusView, ZhihuServiceError> {
        let Some(session) = self.sessions.load()? else {
            return Ok(disconnected());
        };
        Ok(AuthStatusView {
            connected: true,
            user_id: session.user_id,
            display_name: session.display_name,
        })
    }

    pub async fn complete_login(
        &self,
        cookie_header: String,
    ) -> Result<AuthStatusView, ZhihuServiceError> {
        if !has_zhihu_login_cookie(&cookie_header) {
            return Err(ZhihuGatewayError::Unauthorized.into());
        }
        let session = WebSession::new(cookie_header);
        self.sessions.save(&session)?;
        Ok(AuthStatusView {
            connected: true,
            user_id: None,
            display_name: None,
        })
    }

    pub async fn sync_library(&self) -> Result<SyncSummaryView, ZhihuServiceError> {
        let Some(session) = self.sessions.load()? else {
            return Err(ZhihuServiceError::NotAuthenticated);
        };
        let folders = match self.gateway.collections(&session).await {
            Ok(folders) => folders,
            Err(error) => return Err(error.into()),
        };

        let observed_at = Utc::now();
        let mut imported_count = 0;
        let mut source_count = 0;
        let mut warning_count = 0;
        let mut warning_code = None;
        for folder in folders {
            match self.gateway.collection_items(&session, &folder.id).await {
                Ok(result) => {
                    imported_count += result.items.len();
                    warning_count += result.skipped_count;
                    if result.skipped_count > 0 {
                        warning_code.get_or_insert("incomplete_snapshot");
                    }
                    source_count += 1;
                    self.repository
                        .reconcile_source_snapshot(SourceSnapshot {
                            is_complete: result.skipped_count == 0,
                            platform: ContentPlatform::Zhihu,
                            source_type: SourceType::Favourite,
                            remote_source_id: folder.id,
                            source_name: folder.title,
                            items: result.items,
                            observed_at,
                        })
                        .await?;
                }
                Err(error) => {
                    let code = zhihu_sync_issue(&error);
                    if matches!(code, "not_authenticated" | "rate_limited") {
                        if source_count == 0 {
                            return Err(error.into());
                        }
                        warning_count += 1;
                        warning_code = Some(code);
                        break;
                    }
                    warning_code.get_or_insert(code);
                    warning_count += 1;
                }
            }
        }

        if imported_count > 0 {
            self.repository.remove_demo_data().await?;
        }
        Ok(SyncSummaryView {
            imported_count,
            source_count,
            warning_count,
            warning_code,
            synced_at: observed_at,
        })
    }

    pub fn disconnect(&self) -> Result<(), ZhihuServiceError> {
        self.sessions.delete()?;
        Ok(())
    }
}

fn disconnected() -> AuthStatusView {
    AuthStatusView {
        connected: false,
        user_id: None,
        display_name: None,
    }
}

fn has_zhihu_login_cookie(cookie_header: &str) -> bool {
    cookie_header.split(';').any(|pair| {
        let name = pair.trim().split('=').next().unwrap_or_default();
        matches!(name, "z_c0" | "SESSIONID")
    })
}

fn zhihu_sync_issue(error: &ZhihuGatewayError) -> &'static str {
    match error {
        ZhihuGatewayError::Unauthorized => "not_authenticated",
        ZhihuGatewayError::RateLimited => "rate_limited",
        ZhihuGatewayError::InvalidResponse => "incomplete_snapshot",
        ZhihuGatewayError::Transport(_) => "network_error",
        _ => "zhihu_error",
    }
}
