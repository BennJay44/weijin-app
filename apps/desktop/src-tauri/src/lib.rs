mod ai;
mod bilibili;
mod commands;
pub mod domain;
mod douyin;
mod local_secret;
mod services;
pub mod storage;
mod web_session;
mod xiaohongshu;
mod zhihu;

use std::{fs, sync::Arc};

use bilibili::{BilibiliGateway, CredentialStore, HttpBilibiliGateway, LocalCredentialStore};
use commands::{
    AppState, analyze_library_batch, analyze_recall_item, complete_douyin_login,
    complete_xiaohongshu_login, complete_zhihu_login, disconnect_bilibili, disconnect_douyin,
    disconnect_xiaohongshu, disconnect_zhihu, get_ai_settings, get_analysis_card_updates,
    get_analysis_queue_status, get_bilibili_auth_status, get_douyin_auth_status, get_feed,
    get_library_setup, get_recall_detail, get_sync_statuses, get_xiaohongshu_auth_status,
    get_zhihu_auth_status, list_library_folders, poll_bilibili_qr_login, prioritize_analysis_items,
    record_feed_visibility, record_item_open, record_library_item_open, retry_failed_ai_jobs,
    rotate_feed, save_cloud_ai_settings, search_library, set_cloud_ai_mode, set_demo_mode,
    start_bilibili_qr_login, start_douyin_login, start_xiaohongshu_login, start_zhihu_login,
    submit_feedback, sync_bilibili_library, sync_douyin_library, sync_xiaohongshu_library,
    sync_zhihu_library, undo_feedback,
};
use services::{
    AnalysisService, BilibiliService, DouyinService, FeedService, XiaohongshuService, ZhihuService,
};
use storage::Database;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_target(false)
        .without_time()
        .try_init();

    if let Err(error) = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            fs::create_dir_all(&app_data_dir)?;
            let database_path = app_data_dir.join("bili-recall.db");
            let database = tauri::async_runtime::block_on(Database::connect(&database_path))?;

            let repository = Arc::new(database.repository());
            let feed_service = Arc::new(FeedService::new(repository.clone()));
            let bilibili_gateway: Arc<dyn BilibiliGateway> = Arc::new(HttpBilibiliGateway::new()?);
            let bilibili_credentials: Arc<dyn CredentialStore> = Arc::new(
                LocalCredentialStore::new(app_data_dir.join("secrets/bilibili-session.json")),
            );
            let bilibili_service = Arc::new(BilibiliService::new(
                bilibili_gateway.clone(),
                bilibili_credentials.clone(),
                repository,
            ));
            let zhihu_service = Arc::new(ZhihuService::new(
                Arc::new(zhihu::HttpZhihuGateway::new()?),
                Arc::new(web_session::LocalWebSessionStore::new(
                    app_data_dir.join("secrets/zhihu-session.json"),
                )),
                Arc::new(database.repository()),
            ));
            let douyin_service = Arc::new(DouyinService::new(
                Arc::new(douyin::HttpDouyinGateway::new()?),
                Arc::new(web_session::LocalWebSessionStore::new(
                    app_data_dir.join("secrets/douyin-session.json"),
                )),
                Arc::new(database.repository()),
            ));
            let xiaohongshu_service = Arc::new(XiaohongshuService::new(
                Arc::new(web_session::LocalWebSessionStore::new(
                    app_data_dir.join("secrets/xiaohongshu-session.json"),
                )),
                Arc::new(database.repository()),
            ));
            let analysis_service = Arc::new(AnalysisService::new(
                Arc::new(database.analysis_repository()),
                Arc::new(database.analysis_job_repository()),
                Arc::new(ai::LocalApiKeyStore::new(
                    app_data_dir.join("secrets/deepseek-api-key"),
                )),
                bilibili_gateway,
                bilibili_credentials,
            ));
            let background_analysis = analysis_service.clone();
            app.manage(AppState::new(
                feed_service,
                bilibili_service,
                zhihu_service,
                douyin_service,
                xiaohongshu_service,
                analysis_service,
                database,
            ));
            tauri::async_runtime::spawn(background_analysis.run_background());

            tracing::info!("本地数据库已就绪");
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::backup::export_bookmark_file,
            commands::backup::export_local_backup,
            commands::backup::preview_local_backup,
            commands::backup::restore_local_backup,
            get_feed,
            rotate_feed,
            record_feed_visibility,
            search_library,
            list_library_folders,
            record_library_item_open,
            get_sync_statuses,
            get_recall_detail,
            submit_feedback,
            undo_feedback,
            record_item_open,
            get_bilibili_auth_status,
            start_bilibili_qr_login,
            poll_bilibili_qr_login,
            sync_bilibili_library,
            disconnect_bilibili,
            get_zhihu_auth_status,
            start_zhihu_login,
            complete_zhihu_login,
            sync_zhihu_library,
            disconnect_zhihu,
            get_douyin_auth_status,
            start_douyin_login,
            complete_douyin_login,
            sync_douyin_library,
            disconnect_douyin,
            get_xiaohongshu_auth_status,
            start_xiaohongshu_login,
            complete_xiaohongshu_login,
            sync_xiaohongshu_library,
            disconnect_xiaohongshu,
            get_ai_settings,
            get_library_setup,
            set_demo_mode,
            set_cloud_ai_mode,
            retry_failed_ai_jobs,
            save_cloud_ai_settings,
            analyze_library_batch,
            analyze_recall_item,
            prioritize_analysis_items,
            get_analysis_queue_status,
            get_analysis_card_updates
        ])
        .run(tauri::generate_context!())
    {
        tracing::error!(error = %error, "未尽桌面应用退出");
    }
}
