pub(crate) mod backup;
mod sync;

use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use uuid::Uuid;

use crate::{
    domain::{
        ContentPlatform, FeedView, FeedbackAction, FeedbackView, ItemOpenOrigin, LibraryFolderView,
        LibraryPageView, LibraryQuery, NegativeFeedbackReason, RecallDetailView,
    },
    services::{
        AiSettingsView, AnalysisBatchView, AnalysisCardUpdateView, AnalysisQueueStatusView,
        AnalysisService, AnalysisServiceError, AuthStatusView, BilibiliService,
        BilibiliServiceError, CloudAiAction, DouyinService, DouyinServiceError, FeedService,
        QrLoginView, QrPollView, SaveCloudAiSettings, ServiceError, SyncSummaryView,
        XiaohongshuService, XiaohongshuServiceError, ZhihuService, ZhihuServiceError,
    },
    storage::{Database, LibrarySetup, SyncRepository, SyncStatusView},
    xiaohongshu::{
        XhsDomNote, begin_collection_scan_script, collection_result_script,
        navigate_to_profile_script, normalize_dom_notes, scan_and_scroll_script,
        select_collection_tab_script,
    },
};

pub struct AppState {
    feed: Arc<FeedService>,
    bilibili: Arc<BilibiliService>,
    zhihu: Arc<ZhihuService>,
    douyin: Arc<DouyinService>,
    xiaohongshu: Arc<XiaohongshuService>,
    analysis: Arc<AnalysisService>,
    sync: sync::SyncCoordinator,
    database: Database,
    backup: tokio::sync::Mutex<Option<backup::ReviewedBackup>>,
}

impl AppState {
    pub fn new(
        feed: Arc<FeedService>,
        bilibili: Arc<BilibiliService>,
        zhihu: Arc<ZhihuService>,
        douyin: Arc<DouyinService>,
        xiaohongshu: Arc<XiaohongshuService>,
        analysis: Arc<AnalysisService>,
        database: Database,
    ) -> Self {
        Self {
            feed,
            bilibili,
            zhihu,
            douyin,
            xiaohongshu,
            analysis,
            sync: sync::SyncCoordinator::new(database.sync_history()),
            database,
            backup: Default::default(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackInput {
    pub item_id: String,
    pub action: FeedbackAction,
    pub defer_days: Option<u32>,
    pub reason: Option<NegativeFeedbackReason>,
    pub generation_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoFeedbackInput {
    pub event_id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    code: String,
    message: String,
    details: Option<String>,
    operation_id: String,
}

impl CommandError {
    fn sync_error(code: &str, message: &str) -> Self {
        Self {
            code: code.to_owned(),
            message: message.to_owned(),
            details: None,
            operation_id: Uuid::new_v4().to_string(),
        }
    }

    fn from_service(error: ServiceError) -> Self {
        let code = match &error {
            ServiceError::InvalidLibraryQuery => "invalid_library_query",
            ServiceError::InvalidVisibility => "invalid_visibility",
            ServiceError::Storage(crate::storage::StorageError::NotFound) => "not_found",
            ServiceError::Storage(crate::storage::StorageError::Transition(_)) => {
                "invalid_transition"
            }
            ServiceError::Storage(_) => "storage_error",
        };

        Self {
            code: code.to_owned(),
            message: error.to_string(),
            details: None,
            operation_id: Uuid::new_v4().to_string(),
        }
    }

    fn from_bilibili(error: BilibiliServiceError) -> Self {
        use crate::bilibili::{CredentialError, GatewayError};

        let (code, message) = match error {
            BilibiliServiceError::Gateway(GatewayError::Unauthorized | GatewayError::Http(401))
            | BilibiliServiceError::NotAuthenticated => {
                ("not_authenticated", "B 站登录已失效，请重新连接".to_owned())
            }
            BilibiliServiceError::Gateway(GatewayError::Http(429)) => {
                ("rate_limited", "B 站请求过于频繁，请稍后重试".to_owned())
            }
            BilibiliServiceError::Gateway(
                GatewayError::IncompleteSnapshot | GatewayError::InvalidResponse,
            ) => (
                "incomplete_snapshot",
                "B 站数据未完整读取，已保留上次收藏".to_owned(),
            ),
            BilibiliServiceError::Gateway(GatewayError::Transport(error)) if error.is_decode() => (
                "incomplete_snapshot",
                "B 站响应结构异常，已保留上次收藏".to_owned(),
            ),
            BilibiliServiceError::Gateway(GatewayError::Transport(_)) => (
                "network_error",
                "无法连接 B 站，请检查网络后重试".to_owned(),
            ),
            BilibiliServiceError::Gateway(_) => (
                "bilibili_error",
                "B 站暂时无法完成请求，请稍后重试".to_owned(),
            ),
            BilibiliServiceError::Credential(CredentialError::Local(_)) => (
                "credential_storage_error",
                "无法读写本地登录文件".to_owned(),
            ),
            BilibiliServiceError::Credential(_) => (
                "credential_error",
                "本机登录信息不可用，请重新连接".to_owned(),
            ),
            BilibiliServiceError::Storage(_) => ("storage_error", "本地内容保存失败".to_owned()),
            BilibiliServiceError::NoPendingQr => {
                ("no_pending_qr", "请重新生成登录二维码".to_owned())
            }
        };

        Self {
            code: code.to_owned(),
            message,
            details: None,
            operation_id: Uuid::new_v4().to_string(),
        }
    }

    fn from_analysis(error: AnalysisServiceError) -> Self {
        let (code, message) = match error {
            AnalysisServiceError::Storage(crate::storage::StorageError::NotFound) => {
                ("not_found", "内容不存在或已经不可用".to_owned())
            }
            AnalysisServiceError::NotConfigured => (
                "ai_not_configured",
                "请先在设置中保存 AI API Key".to_owned(),
            ),
            AnalysisServiceError::Paused => ("ai_paused", "AI 整理已暂停".to_owned()),
            AnalysisServiceError::SettingsChanged => (
                "ai_settings_changed",
                "AI 整理设置已变更，可以重新开始".to_owned(),
            ),
            AnalysisServiceError::PrivacyConsentRequired => (
                "privacy_consent_required",
                "请确认云端分析的数据发送范围".to_owned(),
            ),
            AnalysisServiceError::InvalidSettings => (
                "invalid_ai_settings",
                "AI 配置无效，Base URL 必须为 HTTPS".to_owned(),
            ),
            AnalysisServiceError::InvalidItemIds => {
                ("invalid_analysis_items", "后台整理内容列表无效".to_owned())
            }
            AnalysisServiceError::ApiKeyStorage(_) => (
                "credential_storage_error",
                "无法读写本地 API Key 文件".to_owned(),
            ),
            AnalysisServiceError::BilibiliCredential(_) => {
                ("credential_error", "无法读取本机 B 站登录信息".to_owned())
            }
            AnalysisServiceError::Provider(crate::ai::ProviderError::Unauthorized) => (
                "ai_unauthorized",
                "API Key 无效或当前账号无权调用该模型".to_owned(),
            ),
            AnalysisServiceError::Provider(crate::ai::ProviderError::RateLimited) => {
                ("ai_rate_limited", "AI 请求过于频繁，请稍后重试".to_owned())
            }
            AnalysisServiceError::Provider(crate::ai::ProviderError::InvalidResponse) => (
                "ai_invalid_response",
                "AI 返回结果不完整，本条已保留待重试".to_owned(),
            ),
            AnalysisServiceError::Provider(crate::ai::ProviderError::Rejected(status)) => (
                "ai_request_rejected",
                format!("AI 服务拒绝了本次请求（HTTP {status}）"),
            ),
            AnalysisServiceError::Provider(crate::ai::ProviderError::Transport(_))
            | AnalysisServiceError::Provider(crate::ai::ProviderError::Unavailable) => (
                "ai_network_error",
                "无法连接 AI 服务，请检查网络后重试".to_owned(),
            ),
            AnalysisServiceError::Storage(_) => {
                ("storage_error", "本地分析结果保存失败".to_owned())
            }
        };
        Self {
            code: code.to_owned(),
            message,
            details: None,
            operation_id: Uuid::new_v4().to_string(),
        }
    }

    fn from_zhihu(error: ZhihuServiceError) -> Self {
        use crate::{web_session::WebSessionError, zhihu::ZhihuGatewayError};

        let (code, message) = match error {
            ZhihuServiceError::NotAuthenticated
            | ZhihuServiceError::Gateway(ZhihuGatewayError::Unauthorized) => {
                ("not_authenticated", "知乎登录已失效，请重新连接".to_owned())
            }
            ZhihuServiceError::Gateway(ZhihuGatewayError::Transport(_)) => {
                ("network_error", "无法连接知乎，请检查网络后重试".to_owned())
            }
            ZhihuServiceError::Gateway(ZhihuGatewayError::RateLimited) => {
                ("rate_limited", "知乎请求过于频繁，请稍后重试".to_owned())
            }
            ZhihuServiceError::Gateway(ZhihuGatewayError::InvalidResponse) => (
                "incomplete_snapshot",
                "知乎数据未完整读取，已保留上次收藏".to_owned(),
            ),
            ZhihuServiceError::Gateway(_) => {
                ("zhihu_error", "知乎暂时无法完成请求，请稍后重试".to_owned())
            }
            ZhihuServiceError::Session(WebSessionError::Local(_)) => (
                "credential_storage_error",
                "无法读写本地知乎登录文件".to_owned(),
            ),
            ZhihuServiceError::Session(_) => (
                "credential_error",
                "本机知乎登录信息不可用，请重新连接".to_owned(),
            ),
            ZhihuServiceError::Storage(_) => ("storage_error", "本地内容保存失败".to_owned()),
        };
        Self {
            code: code.to_owned(),
            message,
            details: None,
            operation_id: Uuid::new_v4().to_string(),
        }
    }

    fn zhihu_login_window(message: &str) -> Self {
        Self {
            code: "zhihu_login_window_error".to_owned(),
            message: message.to_owned(),
            details: None,
            operation_id: Uuid::new_v4().to_string(),
        }
    }

    fn from_douyin(error: DouyinServiceError) -> Self {
        use crate::{douyin::DouyinGatewayError, web_session::WebSessionError};

        let (code, message) = match error {
            DouyinServiceError::NotAuthenticated
            | DouyinServiceError::Gateway(DouyinGatewayError::Unauthorized) => {
                ("not_authenticated", "抖音登录已失效，请重新连接".to_owned())
            }
            DouyinServiceError::Gateway(DouyinGatewayError::Transport(_)) => {
                ("network_error", "无法连接抖音，请检查网络后重试".to_owned())
            }
            DouyinServiceError::Gateway(DouyinGatewayError::RateLimited) => {
                ("rate_limited", "抖音请求过于频繁，请稍后重试".to_owned())
            }
            DouyinServiceError::Gateway(DouyinGatewayError::InvalidResponse) => (
                "incomplete_snapshot",
                "抖音数据未完整读取，已保留上次收藏".to_owned(),
            ),
            DouyinServiceError::Gateway(_) => (
                "douyin_error",
                "抖音暂时无法完成请求，请稍后重试".to_owned(),
            ),
            DouyinServiceError::Session(WebSessionError::Local(_)) => (
                "credential_storage_error",
                "无法读写本地抖音登录文件".to_owned(),
            ),
            DouyinServiceError::Session(_) => (
                "credential_error",
                "本机抖音登录信息不可用，请重新连接".to_owned(),
            ),
            DouyinServiceError::Storage(_) => ("storage_error", "本地内容保存失败".to_owned()),
        };
        Self {
            code: code.to_owned(),
            message,
            details: None,
            operation_id: Uuid::new_v4().to_string(),
        }
    }

    fn douyin_login_window(message: &str) -> Self {
        Self {
            code: "douyin_login_window_error".to_owned(),
            message: message.to_owned(),
            details: None,
            operation_id: Uuid::new_v4().to_string(),
        }
    }

    fn from_xiaohongshu(error: XiaohongshuServiceError) -> Self {
        use crate::web_session::WebSessionError;

        let (code, message) = match error {
            XiaohongshuServiceError::NotAuthenticated | XiaohongshuServiceError::Unauthorized => (
                "not_authenticated",
                "小红书登录已失效，请重新连接".to_owned(),
            ),
            XiaohongshuServiceError::Session(WebSessionError::Local(_)) => (
                "credential_storage_error",
                "无法读写本地小红书登录文件".to_owned(),
            ),
            XiaohongshuServiceError::Session(_) => (
                "credential_error",
                "本机小红书登录信息不可用，请重新连接".to_owned(),
            ),
            XiaohongshuServiceError::Storage(_) => ("storage_error", "本地内容保存失败".to_owned()),
        };
        Self {
            code: code.to_owned(),
            message,
            details: None,
            operation_id: Uuid::new_v4().to_string(),
        }
    }

    fn xiaohongshu_window(message: &str) -> Self {
        Self {
            code: "xiaohongshu_window_error".to_owned(),
            message: message.to_owned(),
            details: None,
            operation_id: Uuid::new_v4().to_string(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveCloudAiSettingsInput {
    base_url: String,
    model: String,
    api_key: Option<String>,
    privacy_consent: bool,
}

#[tauri::command]
pub async fn get_sync_statuses(
    state: State<'_, AppState>,
) -> Result<Vec<SyncStatusView>, CommandError> {
    state.sync.latest().await
}

#[tauri::command]
pub async fn get_feed(state: State<'_, AppState>) -> Result<FeedView, CommandError> {
    state
        .feed
        .get_feed()
        .await
        .map_err(CommandError::from_service)
}

#[tauri::command]
pub async fn rotate_feed(state: State<'_, AppState>) -> Result<FeedView, CommandError> {
    state
        .feed
        .rotate_feed()
        .await
        .map_err(CommandError::from_service)
}

#[tauri::command]
pub async fn record_feed_visibility(
    state: State<'_, AppState>,
    generation_id: String,
    item_ids: Vec<String>,
) -> Result<(), CommandError> {
    state
        .feed
        .record_visibility(&generation_id, &item_ids)
        .await
        .map_err(CommandError::from_service)
}

#[tauri::command]
pub async fn search_library(
    state: State<'_, AppState>,
    input: LibraryQuery,
) -> Result<LibraryPageView, CommandError> {
    state
        .feed
        .search_library(&input)
        .await
        .map_err(CommandError::from_service)
}

#[tauri::command]
pub async fn list_library_folders(
    state: State<'_, AppState>,
) -> Result<Vec<LibraryFolderView>, CommandError> {
    state
        .feed
        .list_library_folders()
        .await
        .map_err(CommandError::from_service)
}

#[tauri::command]
pub async fn record_library_item_open(
    state: State<'_, AppState>,
    item_id: String,
) -> Result<(), CommandError> {
    state
        .feed
        .record_open(&item_id, ItemOpenOrigin::Library)
        .await
        .map_err(CommandError::from_service)
}

#[tauri::command]
pub async fn get_recall_detail(
    state: State<'_, AppState>,
    item_id: String,
) -> Result<RecallDetailView, CommandError> {
    state
        .feed
        .get_detail(&item_id)
        .await
        .map_err(CommandError::from_service)
}

#[tauri::command]
pub async fn submit_feedback(
    state: State<'_, AppState>,
    input: FeedbackInput,
) -> Result<FeedbackView, CommandError> {
    state
        .feed
        .submit_feedback(
            &input.item_id,
            input.action,
            input.defer_days,
            input.reason,
            input.generation_id.as_deref(),
        )
        .await
        .map_err(CommandError::from_service)
}

#[tauri::command]
pub async fn undo_feedback(
    state: State<'_, AppState>,
    input: UndoFeedbackInput,
) -> Result<FeedbackView, CommandError> {
    state
        .feed
        .undo_feedback(&input.event_id)
        .await
        .map_err(CommandError::from_service)
}

#[tauri::command]
pub async fn record_item_open(
    state: State<'_, AppState>,
    item_id: String,
    generation_id: Option<String>,
) -> Result<(), CommandError> {
    let origin = generation_id
        .as_deref()
        .map_or(ItemOpenOrigin::Library, ItemOpenOrigin::Feed);
    state
        .feed
        .record_open(&item_id, origin)
        .await
        .map_err(CommandError::from_service)
}

#[tauri::command]
pub async fn get_bilibili_auth_status(
    state: State<'_, AppState>,
) -> Result<AuthStatusView, CommandError> {
    state
        .bilibili
        .auth_status()
        .await
        .map_err(CommandError::from_bilibili)
}

#[tauri::command]
pub async fn start_bilibili_qr_login(
    state: State<'_, AppState>,
) -> Result<QrLoginView, CommandError> {
    state
        .bilibili
        .start_qr_login()
        .await
        .map_err(CommandError::from_bilibili)
}

#[tauri::command]
pub async fn poll_bilibili_qr_login(
    state: State<'_, AppState>,
) -> Result<QrPollView, CommandError> {
    state
        .bilibili
        .poll_qr_login()
        .await
        .map_err(CommandError::from_bilibili)
}

#[tauri::command]
pub async fn sync_bilibili_library(
    state: State<'_, AppState>,
) -> Result<SyncSummaryView, CommandError> {
    state
        .sync
        .run(ContentPlatform::Bilibili, async {
            state
                .bilibili
                .sync_library()
                .await
                .map_err(CommandError::from_bilibili)
        })
        .await
}

#[tauri::command]
pub fn disconnect_bilibili(state: State<'_, AppState>) -> Result<(), CommandError> {
    state
        .bilibili
        .disconnect()
        .map_err(CommandError::from_bilibili)
}

#[tauri::command]
pub async fn get_zhihu_auth_status(
    state: State<'_, AppState>,
) -> Result<AuthStatusView, CommandError> {
    state
        .zhihu
        .auth_status()
        .await
        .map_err(CommandError::from_zhihu)
}

#[tauri::command]
pub fn start_zhihu_login(app: AppHandle) -> Result<(), CommandError> {
    if let Some(window) = app.get_webview_window("zhihu-login") {
        window
            .show()
            .and_then(|_| window.set_focus())
            .map_err(|_| CommandError::zhihu_login_window("无法显示知乎登录窗口"))?;
        return Ok(());
    }

    let login_url = "https://www.zhihu.com/signin?next=%2F"
        .parse()
        .map_err(|_| CommandError::zhihu_login_window("知乎登录地址无效"))?;
    WebviewWindowBuilder::new(&app, "zhihu-login", WebviewUrl::External(login_url))
        .title("连接知乎")
        .inner_size(980.0, 760.0)
        .min_inner_size(720.0, 560.0)
        .center()
        .on_navigation(|url| {
            url.scheme() == "https"
                && url
                    .host_str()
                    .is_some_and(|host| host == "zhihu.com" || host.ends_with(".zhihu.com"))
        })
        .build()
        .map_err(|_| CommandError::zhihu_login_window("无法创建知乎登录窗口"))?;
    Ok(())
}

#[tauri::command]
pub async fn complete_zhihu_login(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AuthStatusView, CommandError> {
    let window = app
        .get_webview_window("zhihu-login")
        .ok_or_else(|| CommandError::zhihu_login_window("请先打开知乎登录窗口"))?;
    let mut cookie_values = BTreeMap::new();
    for origin in ["https://www.zhihu.com/", "https://zhihu.com/"] {
        let url = origin
            .parse()
            .map_err(|_| CommandError::zhihu_login_window("知乎地址无效"))?;
        let cookies = window
            .cookies_for_url(url)
            .map_err(|_| CommandError::zhihu_login_window("无法读取知乎登录状态"))?;
        for cookie in cookies {
            cookie_values.insert(cookie.name().to_owned(), cookie.value().to_owned());
        }
    }
    let cookie_header = cookie_values
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("; ");
    if cookie_header.trim().is_empty() {
        return Err(CommandError::zhihu_login_window(
            "尚未检测到登录信息，请先在窗口中完成登录",
        ));
    }

    let auth = state
        .zhihu
        .complete_login(cookie_header)
        .await
        .map_err(CommandError::from_zhihu)?;
    let _ = window.close();
    Ok(auth)
}

#[tauri::command]
pub async fn sync_zhihu_library(
    state: State<'_, AppState>,
) -> Result<SyncSummaryView, CommandError> {
    state
        .sync
        .run(ContentPlatform::Zhihu, async {
            state
                .zhihu
                .sync_library()
                .await
                .map_err(CommandError::from_zhihu)
        })
        .await
}

#[tauri::command]
pub fn disconnect_zhihu(state: State<'_, AppState>) -> Result<(), CommandError> {
    state.zhihu.disconnect().map_err(CommandError::from_zhihu)
}

#[tauri::command]
pub fn get_douyin_auth_status(state: State<'_, AppState>) -> Result<AuthStatusView, CommandError> {
    state
        .douyin
        .auth_status()
        .map_err(CommandError::from_douyin)
}

#[tauri::command]
pub fn start_douyin_login(app: AppHandle) -> Result<(), CommandError> {
    if let Some(window) = app.get_webview_window("douyin-login") {
        window
            .show()
            .and_then(|_| window.set_focus())
            .map_err(|_| CommandError::douyin_login_window("无法显示抖音登录窗口"))?;
        return Ok(());
    }

    let login_url = "https://sso.douyin.com/"
        .parse()
        .map_err(|_| CommandError::douyin_login_window("抖音登录地址无效"))?;
    WebviewWindowBuilder::new(&app, "douyin-login", WebviewUrl::External(login_url))
        .title("连接抖音")
        .inner_size(980.0, 760.0)
        .min_inner_size(720.0, 560.0)
        .center()
        .on_navigation(|url| {
            url.scheme() == "https"
                && url
                    .host_str()
                    .is_some_and(|host| host == "douyin.com" || host.ends_with(".douyin.com"))
        })
        .build()
        .map_err(|_| CommandError::douyin_login_window("无法创建抖音登录窗口"))?;
    Ok(())
}

#[tauri::command]
pub fn complete_douyin_login(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AuthStatusView, CommandError> {
    let window = app
        .get_webview_window("douyin-login")
        .ok_or_else(|| CommandError::douyin_login_window("请先打开抖音登录窗口"))?;
    let mut cookie_values = BTreeMap::new();
    for origin in [
        "https://www.douyin.com/",
        "https://douyin.com/",
        "https://sso.douyin.com/",
    ] {
        let url = origin
            .parse()
            .map_err(|_| CommandError::douyin_login_window("抖音地址无效"))?;
        let cookies = window
            .cookies_for_url(url)
            .map_err(|_| CommandError::douyin_login_window("无法读取抖音登录状态"))?;
        for cookie in cookies {
            cookie_values.insert(cookie.name().to_owned(), cookie.value().to_owned());
        }
    }
    let cookie_header = cookie_values
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("; ");
    if cookie_header.trim().is_empty() {
        return Err(CommandError::douyin_login_window(
            "尚未检测到登录信息，请先在窗口中完成登录",
        ));
    }

    let auth = state
        .douyin
        .complete_login(cookie_header)
        .map_err(CommandError::from_douyin)?;
    let _ = window.close();
    Ok(auth)
}

#[tauri::command]
pub async fn sync_douyin_library(
    state: State<'_, AppState>,
) -> Result<SyncSummaryView, CommandError> {
    state
        .sync
        .run(ContentPlatform::Douyin, async {
            state
                .douyin
                .sync_library()
                .await
                .map_err(CommandError::from_douyin)
        })
        .await
}

#[tauri::command]
pub fn disconnect_douyin(state: State<'_, AppState>) -> Result<(), CommandError> {
    state.douyin.disconnect().map_err(CommandError::from_douyin)
}

#[derive(Deserialize)]
struct XiaohongshuScanState {
    size: usize,
    stable: usize,
    expected: usize,
}

fn build_xiaohongshu_window(
    app: &AppHandle,
    background: bool,
) -> Result<WebviewWindow, CommandError> {
    let home_url = "https://www.xiaohongshu.com/"
        .parse()
        .map_err(|_| CommandError::xiaohongshu_window("小红书地址无效"))?;
    let builder =
        WebviewWindowBuilder::new(app, "xiaohongshu-login", WebviewUrl::External(home_url))
            .title("连接小红书")
            .inner_size(1080.0, 800.0)
            .min_inner_size(760.0, 580.0)
            .visible(true)
            .focused(!background)
            .skip_taskbar(background)
            .on_navigation(|url| {
                url.scheme() == "https"
                    && url.host_str().is_some_and(|host| {
                        host == "xiaohongshu.com" || host.ends_with(".xiaohongshu.com")
                    })
            });
    let builder = if background {
        // WKWebView 会暂停隐藏窗口的懒加载。放在屏幕外并保持非聚焦，
        // 既让官方页面正常渲染，也不会打断用户当前窗口。
        builder.position(-10_000.0, -10_000.0)
    } else {
        builder.center()
    };
    builder
        .build()
        .map_err(|_| CommandError::xiaohongshu_window("无法创建小红书窗口"))
}

async fn eval_xiaohongshu<T: DeserializeOwned>(
    window: &WebviewWindow,
    script: &str,
) -> Result<T, CommandError> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let sender = Arc::new(std::sync::Mutex::new(Some(sender)));
    window
        .eval_with_callback(script, move |value| {
            if let Ok(mut sender) = sender.lock()
                && let Some(sender) = sender.take()
            {
                let _ = sender.send(value);
            }
        })
        .map_err(|_| CommandError::xiaohongshu_window("无法读取小红书页面"))?;
    let value = tokio::time::timeout(std::time::Duration::from_secs(8), receiver)
        .await
        .map_err(|_| CommandError::xiaohongshu_window("读取小红书页面超时"))?
        .map_err(|_| CommandError::xiaohongshu_window("小红书页面读取已中断"))?;
    serde_json::from_str(&value)
        .map_err(|_| CommandError::xiaohongshu_window("小红书页面结构暂时无法识别"))
}

#[tauri::command]
pub fn get_xiaohongshu_auth_status(
    state: State<'_, AppState>,
) -> Result<AuthStatusView, CommandError> {
    state
        .xiaohongshu
        .auth_status()
        .map_err(CommandError::from_xiaohongshu)
}

#[tauri::command]
pub fn start_xiaohongshu_login(app: AppHandle) -> Result<(), CommandError> {
    if let Some(window) = app.get_webview_window("xiaohongshu-login") {
        window
            .show()
            .and_then(|_| window.set_focus())
            .map_err(|_| CommandError::xiaohongshu_window("无法显示小红书窗口"))?;
        return Ok(());
    }
    build_xiaohongshu_window(&app, false)?;
    Ok(())
}

#[tauri::command]
pub fn complete_xiaohongshu_login(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AuthStatusView, CommandError> {
    let window = app
        .get_webview_window("xiaohongshu-login")
        .ok_or_else(|| CommandError::xiaohongshu_window("请先打开小红书登录窗口"))?;
    let mut cookie_values = BTreeMap::new();
    for origin in [
        "https://www.xiaohongshu.com/",
        "https://xiaohongshu.com/",
        "https://edith.xiaohongshu.com/",
    ] {
        let url = origin
            .parse()
            .map_err(|_| CommandError::xiaohongshu_window("小红书地址无效"))?;
        let cookies = window
            .cookies_for_url(url)
            .map_err(|_| CommandError::xiaohongshu_window("无法读取小红书登录状态"))?;
        for cookie in cookies {
            cookie_values.insert(cookie.name().to_owned(), cookie.value().to_owned());
        }
    }
    let cookie_header = cookie_values
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("; ");
    if cookie_header.trim().is_empty() {
        return Err(CommandError::xiaohongshu_window(
            "尚未检测到登录信息，请先在窗口中完成登录",
        ));
    }
    state
        .xiaohongshu
        .complete_login(cookie_header)
        .map_err(CommandError::from_xiaohongshu)
}

#[tauri::command]
pub async fn sync_xiaohongshu_library(
    app: AppHandle,
    state: State<'_, AppState>,
    background: bool,
) -> Result<SyncSummaryView, CommandError> {
    state
        .sync
        .run(
            ContentPlatform::Xiaohongshu,
            sync_xiaohongshu(&app, &state, background),
        )
        .await
}

async fn sync_xiaohongshu(
    app: &AppHandle,
    state: &AppState,
    background: bool,
) -> Result<SyncSummaryView, CommandError> {
    state
        .xiaohongshu
        .session()
        .map_err(CommandError::from_xiaohongshu)?;
    let (window, created) = if let Some(window) = app.get_webview_window("xiaohongshu-login") {
        (window, false)
    } else {
        (build_xiaohongshu_window(app, background)?, true)
    };
    if !background {
        window
            .show()
            .and_then(|_| window.set_focus())
            .map_err(|_| CommandError::xiaohongshu_window("无法显示小红书窗口"))?;
    }
    if created {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }

    let result = async {
        let navigation: String = eval_xiaohongshu(&window, navigate_to_profile_script()).await?;
        match navigation.as_str() {
            "navigating" => tokio::time::sleep(std::time::Duration::from_secs(3)).await,
            "profile" => {}
            _ => {
                return Err(CommandError::xiaohongshu_window(
                    "未找到“我的”入口，请确认小红书已登录后重试",
                ));
            }
        }
        let selection: String = eval_xiaohongshu(&window, select_collection_tab_script()).await?;
        if selection != "selected" {
            return Err(CommandError::xiaohongshu_window(
                "未找到收藏页，请在小红书窗口打开“我的－收藏”后重试",
            ));
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let expected: usize = eval_xiaohongshu(&window, begin_collection_scan_script()).await?;
        let mut last_progress = XiaohongshuScanState {
            size: 0,
            stable: 0,
            expected,
        };
        for _ in 0..70 {
            let progress: XiaohongshuScanState =
                eval_xiaohongshu(&window, scan_and_scroll_script()).await?;
            let complete = progress.expected > 0 && progress.size >= progress.expected;
            let unknown_count_finished =
                progress.expected == 0 && progress.size > 0 && progress.stable >= 15;
            last_progress = progress;
            if complete || unknown_count_finished {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        }
        let notes: Vec<XhsDomNote> = eval_xiaohongshu(&window, collection_result_script()).await?;
        if notes.is_empty() {
            return Err(CommandError::xiaohongshu_window(
                "没有从当前收藏页读取到笔记，请确认收藏页已显示内容后重试",
            ));
        }
        if last_progress.expected > 0 && notes.len() < last_progress.expected {
            return Err(CommandError::sync_error(
                "incomplete_snapshot",
                &format!(
                    "收藏页显示 {} 条，但本次只完整读取到 {} 条；已保留上次数据，请稍后重试",
                    last_progress.expected,
                    notes.len()
                ),
            ));
        }
        let snapshot = normalize_dom_notes(notes, chrono::Utc::now());
        if snapshot.items.is_empty() {
            return Err(CommandError::sync_error(
                "incomplete_snapshot",
                "未读取到有效笔记，已保留上次收藏",
            ));
        }
        let is_complete =
            last_progress.expected > 0 && snapshot.items.len() == last_progress.expected;
        state
            .xiaohongshu
            .sync_items(snapshot, is_complete)
            .await
            .map_err(CommandError::from_xiaohongshu)
    }
    .await;
    if result.is_ok() || (background && created) {
        let _ = window.close();
    }
    result
}

#[tauri::command]
pub fn disconnect_xiaohongshu(state: State<'_, AppState>) -> Result<(), CommandError> {
    state
        .xiaohongshu
        .disconnect()
        .map_err(CommandError::from_xiaohongshu)
}

#[tauri::command]
pub async fn get_library_setup(state: State<'_, AppState>) -> Result<LibrarySetup, CommandError> {
    state
        .database
        .library_setup()
        .await
        .map_err(|error| CommandError::from_service(error.into()))
}

#[tauri::command]
pub async fn set_demo_mode(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<LibrarySetup, CommandError> {
    let result = if enabled {
        state.database.seed_demo_data().await
    } else {
        state.database.repository().remove_demo_data().await
    };
    result.map_err(|error| CommandError::from_service(error.into()))?;
    get_library_setup(state).await
}

#[tauri::command]
pub async fn set_cloud_ai_mode(
    state: State<'_, AppState>,
    action: CloudAiAction,
) -> Result<AiSettingsView, CommandError> {
    state
        .analysis
        .set_cloud_mode(action)
        .await
        .map_err(CommandError::from_analysis)
}

#[tauri::command]
pub async fn retry_failed_ai_jobs(
    state: State<'_, AppState>,
) -> Result<AnalysisQueueStatusView, CommandError> {
    state
        .analysis
        .retry_failed_jobs()
        .await
        .map_err(CommandError::from_analysis)
}

#[tauri::command]
pub async fn get_ai_settings(state: State<'_, AppState>) -> Result<AiSettingsView, CommandError> {
    state
        .analysis
        .settings()
        .await
        .map_err(CommandError::from_analysis)
}

#[tauri::command]
pub async fn save_cloud_ai_settings(
    state: State<'_, AppState>,
    input: SaveCloudAiSettingsInput,
) -> Result<AiSettingsView, CommandError> {
    state
        .analysis
        .save_cloud_settings(SaveCloudAiSettings {
            base_url: input.base_url,
            model: input.model,
            api_key: input.api_key,
            privacy_consent: input.privacy_consent,
        })
        .await
        .map_err(CommandError::from_analysis)
}

#[tauri::command]
pub async fn analyze_library_batch(
    state: State<'_, AppState>,
    limit: u32,
) -> Result<AnalysisBatchView, CommandError> {
    state
        .analysis
        .analyze_batch(limit)
        .await
        .map_err(CommandError::from_analysis)
}

#[tauri::command]
pub async fn analyze_recall_item(
    state: State<'_, AppState>,
    item_id: String,
) -> Result<AnalysisBatchView, CommandError> {
    state
        .analysis
        .analyze_item(&item_id)
        .await
        .map_err(CommandError::from_analysis)
}

#[tauri::command]
pub async fn prioritize_analysis_items(
    state: State<'_, AppState>,
    item_ids: Vec<String>,
) -> Result<AnalysisQueueStatusView, CommandError> {
    state
        .analysis
        .prioritize_items(item_ids)
        .await
        .map_err(CommandError::from_analysis)
}

#[tauri::command]
pub async fn get_analysis_queue_status(
    state: State<'_, AppState>,
) -> Result<AnalysisQueueStatusView, CommandError> {
    state
        .analysis
        .queue_status()
        .await
        .map_err(CommandError::from_analysis)
}

#[tauri::command]
pub async fn get_analysis_card_updates(
    state: State<'_, AppState>,
    item_ids: Vec<String>,
) -> Result<Vec<AnalysisCardUpdateView>, CommandError> {
    state
        .analysis
        .card_updates(item_ids)
        .await
        .map_err(CommandError::from_analysis)
}
