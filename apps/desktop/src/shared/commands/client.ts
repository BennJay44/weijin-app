import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  AiSettingsView,
  AnalysisBatchView,
  AnalysisCardUpdateView,
  AnalysisQueueStatusView,
  BilibiliAuthStatus,
  BackupPreview,
  ExportedFile,
  RestoredBackup,
  RestoreTarget,
  CommandErrorShape,
  CloudAiAction,
  LibrarySetup,
  DouyinAuthStatus,
  FeedView,
  FeedbackInput,
  FeedbackView,
  LibraryFolderView,
  LibraryPageView,
  LibraryQuery,
  QrLoginView,
  QrPollView,
  RecallDetailView,
  SaveCloudAiSettingsInput,
  SyncStatusView,
  SyncSummaryView,
  UndoFeedbackInput,
  XiaohongshuAuthStatus,
  ZhihuAuthStatus,
} from "./contracts";

export class AppCommandError extends Error {
  readonly code: string;
  readonly details: string | null;
  readonly operationId: string;

  constructor(shape: CommandErrorShape) {
    super(shape.message);
    this.name = "AppCommandError";
    this.code = shape.code;
    this.details = shape.details ?? null;
    this.operationId = shape.operationId;
  }
}

export function normalizeCommandError(error: unknown): AppCommandError {
  if (isCommandErrorShape(error)) {
    return new AppCommandError(error);
  }

  return new AppCommandError({
    code: "unexpected_error",
    message: "应用遇到了未知错误，请稍后重试",
    operationId: "unknown",
  });
}

function isCommandErrorShape(value: unknown): value is CommandErrorShape {
  if (!value || typeof value !== "object") {
    return false;
  }

  const candidate = value as Record<string, unknown>;
  return (
    typeof candidate.code === "string" &&
    typeof candidate.message === "string" &&
    typeof candidate.operationId === "string"
  );
}

export async function getFeed(): Promise<FeedView> {
  try {
    return await invoke<FeedView>("get_feed");
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export function rotateFeed(): Promise<FeedView> {
  return invokeSafely("rotate_feed");
}

export async function recordFeedVisibility(generationId: string, itemIds: string[]): Promise<void> {
  try {
    await invoke("record_feed_visibility", { generationId, itemIds });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export async function searchLibrary(input: LibraryQuery): Promise<LibraryPageView> {
  try {
    return await invoke<LibraryPageView>("search_library", { input });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export function listLibraryFolders(): Promise<LibraryFolderView[]> {
  return invokeSafely("list_library_folders");
}

export async function getRecallDetail(itemId: string): Promise<RecallDetailView> {
  try {
    return await invoke<RecallDetailView>("get_recall_detail", { itemId });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

async function invokeSafely<T>(command: string): Promise<T> {
  try {
    return await invoke<T>(command);
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export function getSyncStatuses(): Promise<SyncStatusView[]> {
  return invokeSafely("get_sync_statuses");
}

export function getBilibiliAuthStatus(): Promise<BilibiliAuthStatus> {
  return invokeSafely("get_bilibili_auth_status");
}

export function startBilibiliQrLogin(): Promise<QrLoginView> {
  return invokeSafely("start_bilibili_qr_login");
}

export function pollBilibiliQrLogin(): Promise<QrPollView> {
  return invokeSafely("poll_bilibili_qr_login");
}

export function syncBilibiliLibrary(): Promise<SyncSummaryView> {
  return invokeSafely("sync_bilibili_library");
}

export function disconnectBilibili(): Promise<void> {
  return invokeSafely("disconnect_bilibili");
}

export function getZhihuAuthStatus(): Promise<ZhihuAuthStatus> {
  return invokeSafely("get_zhihu_auth_status");
}

export function startZhihuLogin(): Promise<void> {
  return invokeSafely("start_zhihu_login");
}

export function completeZhihuLogin(): Promise<ZhihuAuthStatus> {
  return invokeSafely("complete_zhihu_login");
}

export function syncZhihuLibrary(): Promise<SyncSummaryView> {
  return invokeSafely("sync_zhihu_library");
}

export function disconnectZhihu(): Promise<void> {
  return invokeSafely("disconnect_zhihu");
}

export function getDouyinAuthStatus(): Promise<DouyinAuthStatus> {
  return invokeSafely("get_douyin_auth_status");
}

export function startDouyinLogin(): Promise<void> {
  return invokeSafely("start_douyin_login");
}

export function completeDouyinLogin(): Promise<DouyinAuthStatus> {
  return invokeSafely("complete_douyin_login");
}

export function syncDouyinLibrary(): Promise<SyncSummaryView> {
  return invokeSafely("sync_douyin_library");
}

export function disconnectDouyin(): Promise<void> {
  return invokeSafely("disconnect_douyin");
}

export function getXiaohongshuAuthStatus(): Promise<XiaohongshuAuthStatus> {
  return invokeSafely("get_xiaohongshu_auth_status");
}

export function startXiaohongshuLogin(): Promise<void> {
  return invokeSafely("start_xiaohongshu_login");
}

export function completeXiaohongshuLogin(): Promise<XiaohongshuAuthStatus> {
  return invokeSafely("complete_xiaohongshu_login");
}

export async function syncXiaohongshuLibrary(
  background = false,
): Promise<SyncSummaryView> {
  try {
    return await invoke<SyncSummaryView>("sync_xiaohongshu_library", { background });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export function disconnectXiaohongshu(): Promise<void> {
  return invokeSafely("disconnect_xiaohongshu");
}

export function getAiSettings(): Promise<AiSettingsView> {
  return invokeSafely("get_ai_settings");
}

export function getLibrarySetup(): Promise<LibrarySetup> {
  return invokeSafely("get_library_setup");
}

export async function setDemoMode(enabled: boolean): Promise<LibrarySetup> {
  try {
    return await invoke<LibrarySetup>("set_demo_mode", { enabled });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export async function setCloudAiMode(action: CloudAiAction): Promise<AiSettingsView> {
  try {
    return await invoke<AiSettingsView>("set_cloud_ai_mode", { action });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export function retryFailedAiJobs(): Promise<AnalysisQueueStatusView> {
  return invokeSafely("retry_failed_ai_jobs");
}

export async function saveCloudAiSettings(
  input: SaveCloudAiSettingsInput,
): Promise<AiSettingsView> {
  try {
    return await invoke<AiSettingsView>("save_cloud_ai_settings", { input });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export async function analyzeLibraryBatch(limit = 5): Promise<AnalysisBatchView> {
  try {
    return await invoke<AnalysisBatchView>("analyze_library_batch", { limit });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export async function analyzeRecallItem(itemId: string): Promise<AnalysisBatchView> {
  try {
    return await invoke<AnalysisBatchView>("analyze_recall_item", { itemId });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export async function prioritizeAnalysisItems(
  itemIds: string[],
): Promise<AnalysisQueueStatusView> {
  try {
    return await invoke<AnalysisQueueStatusView>("prioritize_analysis_items", { itemIds });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export function getAnalysisQueueStatus(): Promise<AnalysisQueueStatusView> {
  return invokeSafely("get_analysis_queue_status");
}

export async function getAnalysisCardUpdates(
  itemIds: string[],
): Promise<AnalysisCardUpdateView[]> {
  try {
    return await invoke<AnalysisCardUpdateView[]>("get_analysis_card_updates", { itemIds });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export async function submitFeedback(input: FeedbackInput): Promise<FeedbackView> {
  try {
    return await invoke<FeedbackView>("submit_feedback", { input });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export async function undoFeedback(input: UndoFeedbackInput): Promise<FeedbackView> {
  try {
    return await invoke<FeedbackView>("undo_feedback", { input });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

export async function recordItemOpen(itemId: string, generationId?: string): Promise<void> {
  try {
    await invoke("record_item_open", generationId ? { itemId, generationId } : { itemId });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}

const ALLOWED_CONTENT_HOSTS = new Set([
  "www.bilibili.com",
  "www.zhihu.com",
  "zhuanlan.zhihu.com",
  "www.douyin.com",
  "www.xiaohongshu.com",
]);

export async function openContentUrl(url: string): Promise<void> {
  let parsedUrl: URL;
  try {
    parsedUrl = new URL(url);
  } catch {
    throw new AppCommandError({
      code: "invalid_external_url",
      message: "内容链接无效，无法打开",
      operationId: "local-validation",
    });
  }

  if (parsedUrl.protocol !== "https:" || !ALLOWED_CONTENT_HOSTS.has(parsedUrl.hostname)) {
    throw new AppCommandError({
      code: "invalid_external_url",
      message: "应用只允许打开已接入平台的官方内容链接",
      operationId: "local-validation",
    });
  }

  try {
    await openUrl(parsedUrl.toString());
  } catch {
    throw new AppCommandError({
      code: "external_open_failed",
      message: "无法使用系统浏览器打开内容",
      operationId: "opener-plugin",
    });
  }
}

async function openAndRecord(
  url: string,
  record: () => Promise<void>,
): Promise<{ recorded: boolean }> {
  await openContentUrl(url);

  try {
    await record();
    return { recorded: true };
  } catch {
    return { recorded: false };
  }
}


export function openRecallItem(itemId: string, url: string, generationId?: string): Promise<{ recorded: boolean }> {
  return openAndRecord(url, () => recordItemOpen(itemId, generationId));
}

export function openLibraryItem(itemId: string, url: string): Promise<{ recorded: boolean }> {
  return openAndRecord(url, () => invoke("record_library_item_open", { itemId }));
}

export function exportBookmarkFile(): Promise<ExportedFile | null> {
  return invokeSafely("export_bookmark_file");
}

export function exportLocalBackup(): Promise<ExportedFile | null> {
  return invokeSafely("export_local_backup");
}

export function previewLocalBackup(): Promise<BackupPreview | null> {
  return invokeSafely("preview_local_backup");
}

export async function restoreLocalBackup(token: string, target: RestoreTarget): Promise<RestoredBackup | null> {
  try {
    return await invoke<RestoredBackup | null>("restore_local_backup", { token, target });
  } catch (error) {
    throw normalizeCommandError(error);
  }
}
