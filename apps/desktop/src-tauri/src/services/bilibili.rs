use std::{sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use serde::Serialize;
use thiserror::Error;
use tokio::sync::Mutex;

use crate::{
    bilibili::{BilibiliGateway, CredentialError, CredentialStore, GatewayError, QrPollStatus},
    domain::{ContentPlatform, SourceSnapshot, SourceType},
    storage::{StorageError, SyncRepository},
};

const QR_LIFETIME: Duration = Duration::from_secs(180);

#[derive(Debug, Error)]
pub enum BilibiliServiceError {
    #[error(transparent)]
    Gateway(#[from] GatewayError),
    #[error(transparent)]
    Credential(#[from] CredentialError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("请先生成登录二维码")]
    NoPendingQr,
    #[error("尚未连接 B 站账号")]
    NotAuthenticated,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatusView {
    pub connected: bool,
    pub user_id: Option<String>,
    pub display_name: Option<String>,
}

impl AuthStatusView {
    fn disconnected() -> Self {
        Self {
            connected: false,
            user_id: None,
            display_name: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QrLoginView {
    pub qr_url: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QrPollState {
    WaitingForScan,
    WaitingForConfirmation,
    Expired,
    Authorized,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QrPollView {
    pub state: QrPollState,
    pub auth: Option<AuthStatusView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSummaryView {
    pub imported_count: usize,
    pub source_count: usize,
    pub warning_count: usize,
    pub warning_code: Option<&'static str>,
    pub synced_at: DateTime<Utc>,
}

struct PendingQr {
    key: String,
    expires_at: DateTime<Utc>,
}

pub struct BilibiliService {
    gateway: Arc<dyn BilibiliGateway>,
    credentials: Arc<dyn CredentialStore>,
    repository: Arc<dyn SyncRepository>,
    pending_qr: Mutex<Option<PendingQr>>,
}

impl BilibiliService {
    pub fn new(
        gateway: Arc<dyn BilibiliGateway>,
        credentials: Arc<dyn CredentialStore>,
        repository: Arc<dyn SyncRepository>,
    ) -> Self {
        Self {
            gateway,
            credentials,
            repository,
            pending_qr: Mutex::new(None),
        }
    }

    pub async fn auth_status(&self) -> Result<AuthStatusView, BilibiliServiceError> {
        let Some(credential) = self.credentials.load()? else {
            return Ok(AuthStatusView::disconnected());
        };
        match self.gateway.authenticated_user(&credential).await {
            Ok(user) => Ok(AuthStatusView {
                connected: true,
                user_id: Some(user.user_id),
                display_name: Some(user.display_name),
            }),
            Err(GatewayError::Unauthorized | GatewayError::Http(401)) => {
                self.credentials.delete()?;
                Ok(AuthStatusView::disconnected())
            }
            // The saved session can still be retried after a transient verification failure.
            Err(_) => Ok(AuthStatusView {
                connected: true,
                user_id: None,
                display_name: None,
            }),
        }
    }

    pub async fn start_qr_login(&self) -> Result<QrLoginView, BilibiliServiceError> {
        let session = self.gateway.generate_qr_login().await?;
        let expires_at = Utc::now()
            + chrono::Duration::from_std(QR_LIFETIME).expect("二维码有效期应能转换为 chrono 时长");
        *self.pending_qr.lock().await = Some(PendingQr {
            key: session.key,
            expires_at,
        });
        Ok(QrLoginView {
            qr_url: session.url,
            expires_at,
        })
    }

    pub async fn poll_qr_login(&self) -> Result<QrPollView, BilibiliServiceError> {
        let key = {
            let mut pending = self.pending_qr.lock().await;
            let value = pending.as_ref().ok_or(BilibiliServiceError::NoPendingQr)?;
            if Utc::now() >= value.expires_at {
                *pending = None;
                return Ok(QrPollView {
                    state: QrPollState::Expired,
                    auth: None,
                });
            }
            value.key.clone()
        };

        match self.gateway.poll_qr_login(&key).await? {
            QrPollStatus::WaitingForScan => Ok(QrPollView {
                state: QrPollState::WaitingForScan,
                auth: None,
            }),
            QrPollStatus::WaitingForConfirmation => Ok(QrPollView {
                state: QrPollState::WaitingForConfirmation,
                auth: None,
            }),
            QrPollStatus::Expired => {
                *self.pending_qr.lock().await = None;
                Ok(QrPollView {
                    state: QrPollState::Expired,
                    auth: None,
                })
            }
            QrPollStatus::Authorized(credential) => {
                let user = self.gateway.authenticated_user(&credential).await?;
                self.credentials.save(&credential)?;
                *self.pending_qr.lock().await = None;
                Ok(QrPollView {
                    state: QrPollState::Authorized,
                    auth: Some(AuthStatusView {
                        connected: true,
                        user_id: Some(user.user_id),
                        display_name: Some(user.display_name),
                    }),
                })
            }
        }
    }

    pub async fn sync_library(&self) -> Result<SyncSummaryView, BilibiliServiceError> {
        let credential = self
            .credentials
            .load()?
            .ok_or(BilibiliServiceError::NotAuthenticated)?;
        let user = self.gateway.authenticated_user(&credential).await?;
        let observed_at = Utc::now();
        let watch_later = self.gateway.watch_later(&credential).await?;
        let mut imported_count = watch_later.len();
        let mut source_count = 1;
        let mut warning_count = 0;
        let mut warning_code = None;

        self.repository
            .reconcile_source_snapshot(SourceSnapshot {
                is_complete: true,
                platform: ContentPlatform::Bilibili,
                source_type: SourceType::WatchLater,
                remote_source_id: "watch-later".to_owned(),
                source_name: "稍后再看".to_owned(),
                items: watch_later,
                observed_at,
            })
            .await?;

        let folders = match self
            .gateway
            .favourite_folders(&credential, &user.user_id)
            .await
        {
            Ok(folders) => folders,
            Err(error) => {
                warning_count += 1;
                warning_code = Some(bilibili_sync_issue(&error));
                Vec::new()
            }
        };
        for folder in folders {
            match self.gateway.favourite_items(&credential, &folder.id).await {
                Ok(items) => {
                    imported_count += items.len();
                    source_count += 1;
                    self.repository
                        .reconcile_source_snapshot(SourceSnapshot {
                            is_complete: true,
                            platform: ContentPlatform::Bilibili,
                            source_type: SourceType::Favourite,
                            remote_source_id: folder.id,
                            source_name: folder.title,
                            items,
                            observed_at,
                        })
                        .await?;
                }
                Err(error) => {
                    let code = bilibili_sync_issue(&error);
                    warning_count += 1;
                    if matches!(code, "not_authenticated" | "rate_limited") {
                        warning_code = Some(code);
                        break;
                    }
                    warning_code.get_or_insert(code);
                }
            }
        }

        if !matches!(warning_code, Some("not_authenticated" | "rate_limited")) {
            match self.gateway.viewing_history(&credential).await {
                Ok(progress) => {
                    self.repository
                        .update_viewing_progress(progress, observed_at)
                        .await?;
                }
                Err(error) => {
                    warning_code.get_or_insert(bilibili_sync_issue(&error));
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

    pub fn disconnect(&self) -> Result<(), BilibiliServiceError> {
        self.credentials.delete()?;
        Ok(())
    }
}

pub(super) fn bilibili_sync_issue(error: &GatewayError) -> &'static str {
    match error {
        GatewayError::Unauthorized | GatewayError::Http(401) => "not_authenticated",
        GatewayError::Http(429) => "rate_limited",
        GatewayError::IncompleteSnapshot | GatewayError::InvalidResponse => "incomplete_snapshot",
        GatewayError::Transport(error) if error.is_decode() => "incomplete_snapshot",
        GatewayError::Transport(_) => "network_error",
        _ => "bilibili_error",
    }
}
