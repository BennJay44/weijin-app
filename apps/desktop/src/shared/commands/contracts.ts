export type CandidatePool =
  | "old_rediscovery"
  | "recent_save"
  | "exploration";

export type AnalysisQuality = "full" | "limited" | "pending";
export type ContentPlatform = "bilibili" | "zhihu" | "douyin" | "xiaohongshu";

export type AnalysisSourceKind =
  | "subtitle"
  | "bilibili_ai_subtitle"
  | "bilibili_ai_summary"
  | "metadata"
  | "fixture"
  | "pending";

export type FeedbackAction =
  | "mastered"
  | "later"
  | "outdated"
  | "not_interested";

export type NegativeFeedbackReason =
  | "item_only"
  | "topic"
  | "format"
  | "creator";

export type ContentCardView = {
  id: string;
  platform: ContentPlatform;
  title: string;
  creator: string;
  coverUrl: string | null;
  durationSeconds: number;
  progressRatio: number;
  summary: string | null;
  tags: string[];
  reason: string;
  analysisQuality: AnalysisQuality;
  contentUrl: string;
};

export type RecallItemView = ContentCardView & {
  externalId: string;
  sources: string[];
  pool: CandidatePool;
  openedInBatch: boolean;
};

export type ConsumptionState = "pending" | "mastered" | "outdated" | "not_interested";

export type LibraryStatusFilter = ConsumptionState | "deferred" | "unavailable";

export type LibraryFolderKey = {
  platform: ContentPlatform;
  sourceType: "watch_later" | "favourite";
  remoteSourceId: string;
};

export type LibraryFolderView = { key: LibraryFolderKey; name: string };

export type LibraryCursor = { savedAt: string; itemId: string };

export type LibraryQuery = {
  query: string;
  platform?: ContentPlatform;
  folder?: LibraryFolderKey;
  status?: LibraryStatusFilter;
  savedWithinDays?: number;
  cursor?: LibraryCursor;
};

export type LibraryItemView = Omit<ContentCardView, "reason"> & {
  state: ConsumptionState;
  savedAt: string;
  deferredUntil: string | null;
  unavailable: boolean;
};

export type LibraryPageView = { items: LibraryItemView[]; nextCursor: LibraryCursor | null };

export type FeedView = {
  generationId: string;
  algorithmVersion: string;
  limitedByCooldown: boolean;
  localDay: string;
  savedBatch: boolean;
  items: RecallItemView[];
};

export type RecallDetailView = {
  itemId: string;
  overview: string | null;
  keyPoints: string[];
  worthWatching: string | null;
  analysisQuality: AnalysisQuality;
  sourceKind: AnalysisSourceKind;
};

export type FeedbackInput = {
  itemId: string;
  action: FeedbackAction;
  deferDays?: number;
  generationId?: string;
  reason?: NegativeFeedbackReason;
};

export type FeedbackView = {
  eventId: string;
  itemId: string;
  state: ConsumptionState;
  deferredUntil: string | null;
};

export type UndoFeedbackInput = {
  eventId: string;
};

export type CommandErrorShape = {
  code: string;
  message: string;
  details?: string | null;
  operationId: string;
};

export type BilibiliAuthStatus = {
  connected: boolean;
  userId: string | null;
  displayName: string | null;
};

export type ZhihuAuthStatus = BilibiliAuthStatus;
export type DouyinAuthStatus = BilibiliAuthStatus;
export type XiaohongshuAuthStatus = BilibiliAuthStatus;

export type QrLoginView = {
  qrUrl: string;
  expiresAt: string;
};

export type QrPollState =
  | "waiting_for_scan"
  | "waiting_for_confirmation"
  | "expired"
  | "authorized";

export type QrPollView = {
  state: QrPollState;
  auth: BilibiliAuthStatus | null;
};

export type SyncSummaryView = {
  importedCount: number;
  sourceCount: number;
  warningCount: number;
  warningCode: string | null;
  syncedAt: string;
};

export type SyncStatusView = {
  platform: ContentPlatform;
  status: "running" | "succeeded" | "partial" | "failed" | "interrupted";
  importedCount: number;
  sourceCount: number;
  warningCount: number;
  errorCode: string | null;
  finishedAt: string | null;
  lastSuccessAt: string | null;
};

export type AiSettingsView = {
  provider: string;
  baseUrl: string;
  model: string;
  configured: boolean;
  enabled: boolean;
  consentGranted: boolean;
};

export type CloudAiAction = "pause" | "resume" | "revoke";

export type LibrarySetup = "empty" | "demo" | "ready";

export type SaveCloudAiSettingsInput = {
  baseUrl: string;
  model: string;
  apiKey?: string;
  privacyConsent: boolean;
};

export type AnalysisBatchView = {
  analyzedCount: number;
  failedCount: number;
  skippedCount: number;
  queuedCount: number;
};

export type AnalysisQueueStatusView = {
  totalCount: number;
  completedCount: number;
  remainingCount: number;
  queuedCount: number;
  runningCount: number;
  failedCount: number;
};

export type AnalysisCardUpdateView = {
  itemId: string;
  summary: string | null;
  tags: string[];
  analysisQuality: AnalysisQuality;
};

export type BackupSummary = {
  version: number;
  createdAt: string;
  items: number;
  memberships: number;
  feedback: number;
  analyses: number;
};

export type BackupPreview = {
  token: string;
  fileName: string;
  canRestoreHere: boolean;
  summary: BackupSummary;
};

export type ExportedFile = { fileName: string; items: number };
export type RestoreTarget = "current_library" | "separate_database";
export type RestoredBackup = { items: number; fileName: string | null };
