import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { QRCodeSVG } from "qrcode.react";
import { BrandMark } from "./features/branding/BrandMark";
import { RecallCard } from "./features/feed/RecallCard";
import { RecallDetailPanel } from "./features/feed/RecallDetailPanel";
import { useFeedVisibility } from "./features/feed/useFeedVisibility";
import { LibraryPage } from "./features/library/LibraryPage";
import { BackupPanel } from "./features/settings/BackupPanel";
import {
  AUTO_SYNC_INTERVAL_MS,
  isAutoSyncDue,
  syncConnectedSources,
} from "./features/sync/autoSync";
import {
  AppCommandError,
  analyzeLibraryBatch,
  analyzeRecallItem,
  completeDouyinLogin,
  completeXiaohongshuLogin,
  completeZhihuLogin,
  disconnectDouyin,
  disconnectXiaohongshu,
  disconnectZhihu,
  getAnalysisCardUpdates,
  getAnalysisQueueStatus,
  getAiSettings,
  getBilibiliAuthStatus,
  getDouyinAuthStatus,
  getFeed,
  getLibrarySetup,
  getRecallDetail,
  getSyncStatuses,
  getXiaohongshuAuthStatus,
  getZhihuAuthStatus,
  openRecallItem,
  pollBilibiliQrLogin,
  prioritizeAnalysisItems,
  rotateFeed,
  retryFailedAiJobs,
  setCloudAiMode,
  setDemoMode,
  saveCloudAiSettings,
  startBilibiliQrLogin,
  startDouyinLogin,
  startXiaohongshuLogin,
  startZhihuLogin,
  submitFeedback,
  syncBilibiliLibrary,
  syncDouyinLibrary,
  syncXiaohongshuLibrary,
  syncZhihuLibrary,
  undoFeedback,
} from "./shared/commands/client";
import type {
  AiSettingsView,
  AnalysisCardUpdateView,
  AnalysisQueueStatusView,
  BilibiliAuthStatus,
  ContentCardView,
  ContentPlatform,
  CloudAiAction,
  LibrarySetup,
  DouyinAuthStatus,
  FeedbackAction,
  NegativeFeedbackReason,
  QrLoginView,
  QrPollState,
  RecallDetailView,
  RecallItemView,
  SyncStatusView,
  XiaohongshuAuthStatus,
  ZhihuAuthStatus,
} from "./shared/commands/contracts";

const platformNames: Record<ContentPlatform, string> = {
  bilibili: "B 站",
  zhihu: "知乎",
  douyin: "抖音",
  xiaohongshu: "小红书",
};

const disconnected = { connected: false, userId: null, displayName: null };
const statusDate = new Intl.DateTimeFormat("zh-CN", { dateStyle: "short", timeStyle: "short" });

type SyncStatuses = Partial<Record<ContentPlatform, SyncStatusView>>;

function syncResultText(result: SyncStatusView): string {
  if (result.status === "running") return "同步中…";
  if (result.status === "interrupted") return "上次同步中断，可重新读取";
  const reasons: Record<string, string> = {
    not_authenticated: "登录失效，请重新连接",
    rate_limited: "平台请求过于频繁，请稍后重试",
    network_error: "网络连接失败",
    incomplete_snapshot: "读取不完整，已保留先前收藏归属",
    storage_error: "本地内容保存失败",
    credential_error: "本机登录信息不可用，请重新连接",
    credential_storage_error: "无法读写本地登录文件",
    xiaohongshu_window_error: "未能读取收藏页，请检查登录后重试",
  };
  const reason = result.errorCode ? reasons[result.errorCode] : undefined;
  const count = `读取 ${result.importedCount} 条`;
  if (result.status === "succeeded") return `同步完成 · ${count}`;
  if (result.status === "partial") return `部分完成 · ${count} · ${reason ?? "有来源待重试"}`;
  return `同步失败 · ${reason ?? "请稍后重试"}`;
}

type SourceCardProps = {
  badge: string;
  name: string;
  scope: string;
  status: string;
  isConnected: boolean;
  isConnecting?: boolean;
  isSyncing: boolean;
  lastSync?: SyncStatusView;
  syncLabel?: string;
  onConnect: () => void;
  onComplete?: () => void;
  onDisconnect?: () => void;
  onSync: () => void;
};

function SourceCard({
  badge,
  name,
  scope,
  status,
  isConnected,
  isConnecting = false,
  isSyncing,
  lastSync,
  syncLabel = "同步",
  onConnect,
  onComplete,
  onDisconnect,
  onSync,
}: SourceCardProps) {
  const needsLogin = needsReconnection(lastSync);
  const showConnected = isConnected && (!needsLogin || isSyncing);
  const canRetry = lastSync && ["partial", "failed", "interrupted"].includes(lastSync.status);
  return (
    <article className="source-card">
      <div className="source-card-heading">
        <span className="source-badge" aria-hidden="true">{badge}</span>
        <div>
          <h3>{name}</h3>
          <p>{scope}</p>
        </div>
        <span className={`connection-dot${showConnected ? " connected" : ""}`} aria-hidden="true" />
      </div>
      {lastSync ? (
        <div className="source-sync-result" role="status">
          <p>{syncResultText(lastSync)}</p>
          {lastSync.lastSuccessAt ? (
            <p>最近完整同步 <time dateTime={lastSync.lastSuccessAt}>{statusDate.format(new Date(lastSync.lastSuccessAt))}</time></p>
          ) : null}
        </div>
      ) : null}
      <div className="source-card-footer">
        <span className="source-status">{isConnected && needsLogin ? "登录已失效" : status}</span>
        <div className="source-actions">
          {showConnected ? (
            <>
              {onDisconnect ? (
                <button className="quiet-button" disabled={isSyncing} onClick={onDisconnect} type="button">
                  断开
                </button>
              ) : null}
              <button className="secondary-button" disabled={isSyncing} onClick={onSync} type="button">
                {isSyncing ? "同步中…" : canRetry ? "重试" : syncLabel}
              </button>
            </>
          ) : (
            <>
              <button className="secondary-button" disabled={isConnecting} onClick={onConnect} type="button">
                {isConnecting ? "等待登录…" : needsLogin ? "重新连接" : "连接"}
              </button>
              {isConnecting && onComplete ? (
                <button className="primary-button" onClick={onComplete} type="button">完成连接</button>
              ) : null}
            </>
          )}
        </div>
      </div>
    </article>
  );
}

function currentLocalDay(): string {
  const now = new Date();
  const month = String(now.getMonth() + 1).padStart(2, "0");
  const day = String(now.getDate()).padStart(2, "0");
  return `${now.getFullYear()}-${month}-${day}`;
}

async function loadInitialState(loadFeed: () => Promise<number | null>) {
  await loadFeed();
  const [settings, bilibili, zhihu, douyin, xiaohongshu, statuses] = await Promise.all([
    getAiSettings().catch(() => null),
    getBilibiliAuthStatus().catch(() => disconnected),
    getZhihuAuthStatus().catch(() => disconnected),
    getDouyinAuthStatus().catch(() => disconnected),
    getXiaohongshuAuthStatus().catch(() => disconnected),
    getSyncStatuses().catch(() => null),
  ]);
  return { settings, bilibili, zhihu, douyin, xiaohongshu, statuses };
}

function needsReconnection(status: SyncStatusView | undefined): boolean {
  return status?.errorCode === "not_authenticated" || status?.errorCode === "credential_error";
}

function mayAutoSync(connected: boolean, status: SyncStatusView | undefined): boolean {
  return connected && !needsReconnection(status);
}

export function App() {
  const [librarySetup, setLibrarySetup] = useState<LibrarySetup | null>(null);
  const [demoPending, setDemoPending] = useState(false);
  const [page, setPage] = useState<"feed" | "library" | "settings">("feed");
  const [items, setItems] = useState<RecallItemView[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [detail, setDetail] = useState<RecallDetailView | null>(null);
  const [isLoading, setIsLoading] = useState(true);
  const [limitedByCooldown, setLimitedByCooldown] = useState(false);
  const [savedGenerationId, setSavedGenerationId] = useState<string | null>(null);
  const [isDetailLoading, setIsDetailLoading] = useState(false);
  const [submittingId, setSubmittingId] = useState<string | null>(null);
  const [libraryRevision, setLibraryRevision] = useState(0);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [auth, setAuth] = useState<BilibiliAuthStatus | null>(null);
  const [zhihuAuth, setZhihuAuth] = useState<ZhihuAuthStatus | null>(null);
  const [douyinAuth, setDouyinAuth] = useState<DouyinAuthStatus | null>(null);
  const [xiaohongshuAuth, setXiaohongshuAuth] = useState<XiaohongshuAuthStatus | null>(null);
  const [qrLogin, setQrLogin] = useState<QrLoginView | null>(null);
  const [qrState, setQrState] = useState<QrPollState>("waiting_for_scan");
  const [isConnecting, setIsConnecting] = useState(false);
  const [isZhihuConnecting, setIsZhihuConnecting] = useState(false);
  const [isDouyinConnecting, setIsDouyinConnecting] = useState(false);
  const [isXiaohongshuConnecting, setIsXiaohongshuConnecting] = useState(false);
  const [syncingPlatforms, setSyncingPlatforms] = useState<ContentPlatform[]>([]);
  const [syncStatuses, setSyncStatuses] = useState<SyncStatuses>({});
  const [syncStatusError, setSyncStatusError] = useState(false);
  const [syncMessage, setSyncMessage] = useState<string | null>(null);
  const [aiSettings, setAiSettings] = useState<AiSettingsView | null>(null);
  const [isSavingAi, setIsSavingAi] = useState(false);
  const [aiAction, setAiAction] = useState<CloudAiAction | "retry" | null>(null);
  const [isAnalyzing, setIsAnalyzing] = useState(false);
  const [analysisMessage, setAnalysisMessage] = useState<string | null>(null);
  const [queueStatus, setQueueStatus] = useState<AnalysisQueueStatusView | null>(null);
  const [autoAnalyzingId, setAutoAnalyzingId] = useState<string | null>(null);
  const [undoState, setUndoState] = useState<{
    eventId: string;
    itemId: string;
    item: RecallItemView | undefined;
    generationId: string | null;
    index: number;
    wasSelected: boolean;
    message: string;
  } | null>(null);
  const autoAnalysisAttempted = useRef(new Set<string>());
  const autoSyncInFlight = useRef(false);
  const initialLoad = useRef<ReturnType<typeof loadInitialState> | null>(null);
  const syncingRef = useRef(new Set<ContentPlatform>());
  const feedGenerationId = useRef<string | null>(null);
  const feedDay = useRef<string | null>(null);
  const feedLoadPending = useRef<Promise<number | null> | null>(null);
  const feedListRef = useRef<HTMLDivElement>(null);
  const feedbackInFlight = useRef(false);
  const lastAutoSyncAt = useRef<number | null>(null);
  const latestSelectedId = useRef<string | null>(null);

  latestSelectedId.current = selectedId;

  const selectedItem = useMemo(
    () => items.find((item) => item.id === selectedId) ?? null,
    [items, selectedId],
  );

  const visibleItemIds = useMemo(() => items.map((item) => item.id), [items]);
  useFeedVisibility(feedListRef, page === "feed" ? savedGenerationId : null, visibleItemIds.join("|"));

  const activityStatus = useMemo(() => {
    if (autoAnalyzingId !== null) {
      return { text: "正在整理当前内容", isBusy: true };
    }
    if (isAnalyzing) {
      return { text: "正在整理收藏", isBusy: true };
    }
    if (syncingPlatforms.length > 0) {
      return { text: `正在同步 ${syncingPlatforms.map((platform) => platformNames[platform]).join("、")}`, isBusy: true };
    }
    if (
      aiSettings?.enabled &&
      queueStatus &&
      (queueStatus.runningCount > 0 || queueStatus.remainingCount > 0)
    ) {
      return {
        text: `后台整理 ${queueStatus.completedCount}/${queueStatus.totalCount}`,
        isBusy: true,
      };
    }
    const settledMessage = analysisMessage ?? syncMessage;
    return settledMessage ? { text: settledMessage, isBusy: false } : null;
  }, [
    aiSettings?.enabled,
    analysisMessage,
    autoAnalyzingId,
    isAnalyzing,
    queueStatus,
    syncMessage,
    syncingPlatforms,
  ]);

  const mergeAnalysisUpdates = useCallback((updates: AnalysisCardUpdateView[]) => {
    const byId = new Map(updates.map((update) => [update.itemId, update]));
    setItems((current) =>
      current.map((item) => {
        const update = byId.get(item.id);
        return update
          ? {
              ...item,
              summary: update.summary,
              tags: update.tags,
              analysisQuality: update.analysisQuality,
            }
          : item;
      }),
    );
  }, []);

  const loadFeed = useCallback((replace = false): Promise<number | null> => {
    if (feedLoadPending.current) return feedLoadPending.current;
    setIsLoading(true);
    setErrorMessage(null);
    const pending = (async () => {
      try {
        const [feed, setup] = await Promise.all([
          replace ? rotateFeed() : getFeed(),
          getLibrarySetup().catch(() => null),
        ]);
        if (setup) setLibrarySetup(setup);
        const generationId = feed.savedBatch ? feed.generationId : null;
        if (feedGenerationId.current !== generationId) {
          setUndoState(null);
          if (feedListRef.current) feedListRef.current.scrollTop = 0;
        }
        feedGenerationId.current = generationId;
        feedDay.current = feed.localDay;
        setSavedGenerationId(generationId);
        setItems(feed.items);
        setLimitedByCooldown(feed.limitedByCooldown);
        setSelectedId((current) =>
          current && feed.items.some((item) => item.id === current)
            ? current
            : (feed.items.find((item) => !item.openedInBatch)?.id ?? feed.items[0]?.id ?? null),
        );
        try {
          setQueueStatus(await prioritizeAnalysisItems(feed.items.map((item) => item.id)));
        } catch (error) {
          setErrorMessage(error instanceof Error ? error.message : "后台整理队列初始化失败");
        }
        return feed.items.length;
      } catch (error) {
        setErrorMessage(error instanceof Error ? error.message : "动态加载失败");
        return null;
      } finally {
        feedLoadPending.current = null;
        setIsLoading(false);
      }
    })();
    feedLoadPending.current = pending;
    return pending;
  }, []);

  useEffect(() => {
    if (page !== "feed") return;
    // On return from another screen, reconcile feedback and library opens in the saved batch.
    if (feedDay.current !== null) void loadFeed();
    const checkDay = () => {
      if (feedDay.current !== currentLocalDay()) void loadFeed();
    };
    window.addEventListener("focus", checkDay);
    const timer = window.setInterval(checkDay, 60_000);
    return () => {
      window.removeEventListener("focus", checkDay);
      window.clearInterval(timer);
    };
  }, [loadFeed, page]);

  useEffect(() => {
    if (page !== "feed" || !aiSettings?.enabled || visibleItemIds.length === 0) return;
    let active = true;
    const refresh = async () => {
      try {
        const [status, updates] = await Promise.all([
          getAnalysisQueueStatus(),
          getAnalysisCardUpdates(visibleItemIds),
        ]);
        if (!active) return;
        setQueueStatus(status);
        mergeAnalysisUpdates(updates);
      } catch {
        // 后台轮询失败不覆盖用户正在阅读的内容；显式操作仍会显示错误。
      }
    };
    const timer = window.setInterval(() => void refresh(), 12_000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [aiSettings?.enabled, mergeAnalysisUpdates, page, visibleItemIds]);

  useEffect(() => {
    if (page !== "settings") return;
    let active = true;
    const readQueue = () => {
      void getAnalysisQueueStatus()
        .then((status) => { if (active) setQueueStatus(status); })
        .catch(() => { /* 设置仍可操作，显式重试会返回结果。 */ });
    };
    readQueue();
    const timer = aiSettings?.enabled ? window.setInterval(readQueue, 12_000) : undefined;
    return () => {
      active = false;
      if (timer !== undefined) window.clearInterval(timer);
    };
  }, [aiSettings?.enabled, page]);

  const syncPlatform = useCallback(async (platform: ContentPlatform, background = false) => {
    const pending = syncingRef.current;
    if (pending.has(platform)) return false;
    pending.add(platform);
    setSyncingPlatforms([...pending]);
    try {
      const commands = {
        bilibili: syncBilibiliLibrary,
        zhihu: syncZhihuLibrary,
        douyin: syncDouyinLibrary,
        xiaohongshu: () => syncXiaohongshuLibrary(background),
      };
      const result = await commands[platform]();
      setLibraryRevision((value) => value + 1);
      setSyncMessage(`${platformNames[platform]}已读取 ${result.importedCount} 条，${result.warningCount > 0 ? "部分完成" : "同步完成"}`);
      return true;
    } catch (error) {
      if (error instanceof AppCommandError && error.code === "sync_in_progress") return false;
      if (!background) setErrorMessage(error instanceof Error ? error.message : "同步失败，请稍后重试");
      return false;
    } finally {
      try {
        const statuses = await getSyncStatuses();
        const current = statuses.find((status) => status.platform === platform);
        if (current && current.status !== "running") {
          setSyncStatuses((previous) => ({ ...previous, [platform]: current }));
        }
        setSyncStatusError(false);
      } catch {
        setSyncStatusError(true);
      }
      pending.delete(platform);
      setSyncingPlatforms([...pending]);
    }
  }, []);

  const syncManually = useCallback(async (platform: ContentPlatform) => {
    if (await syncPlatform(platform)) await loadFeed();
  }, [loadFeed, syncPlatform]);

  const runAutoSync = useCallback(async (
    connected: Record<ContentPlatform, boolean>,
  ) => {
    const now = Date.now();
    if (
      autoSyncInFlight.current ||
      !isAutoSyncDue(lastAutoSyncAt.current, now)
    ) {
      return;
    }
    if (!Object.values(connected).some(Boolean)) return;

    autoSyncInFlight.current = true;
    try {
      const platforms: ContentPlatform[] = ["bilibili", "zhihu", "douyin", "xiaohongshu"];
      let syncedAny = false;
      await syncConnectedSources(platforms.map((platform) => ({
        connected: connected[platform],
        sync: async () => {
          if (await syncPlatform(platform, true)) syncedAny = true;
        },
      })));
      if (syncedAny) {
        await loadFeed();
      }
    } finally {
      lastAutoSyncAt.current = Date.now();
      autoSyncInFlight.current = false;
    }
  }, [loadFeed, syncPlatform]);

  useEffect(() => {
    const pending = initialLoad.current ??= loadInitialState(loadFeed);
    let active = true;
    void pending.then(({ settings, bilibili, zhihu, douyin, xiaohongshu, statuses }) => {
      if (!active) return;
      const previousStatuses: SyncStatuses = {};
      for (const status of statuses ?? []) previousStatuses[status.platform] = status;
      setSyncStatuses((previous) => ({ ...previousStatuses, ...previous }));
      setSyncStatusError(statuses === null);
      setAiSettings(settings);
      setAuth(bilibili);
      setZhihuAuth(zhihu);
      setDouyinAuth(douyin);
      setXiaohongshuAuth(xiaohongshu);
      void runAutoSync({
        bilibili: mayAutoSync(bilibili.connected, previousStatuses.bilibili),
        zhihu: mayAutoSync(zhihu.connected, previousStatuses.zhihu),
        douyin: mayAutoSync(douyin.connected, previousStatuses.douyin),
        xiaohongshu: mayAutoSync(xiaohongshu.connected, previousStatuses.xiaohongshu),
      });
    });
    return () => { active = false; };
  }, [loadFeed, runAutoSync]);

  const anySourceConnected =
    Boolean(auth?.connected) ||
    Boolean(zhihuAuth?.connected) ||
    Boolean(douyinAuth?.connected) ||
    Boolean(xiaohongshuAuth?.connected);

  useEffect(() => {
    if (!anySourceConnected) return;
    const connected = {
      bilibili: mayAutoSync(Boolean(auth?.connected), syncStatuses.bilibili),
      zhihu: mayAutoSync(Boolean(zhihuAuth?.connected), syncStatuses.zhihu),
      douyin: mayAutoSync(Boolean(douyinAuth?.connected), syncStatuses.douyin),
      xiaohongshu: mayAutoSync(Boolean(xiaohongshuAuth?.connected), syncStatuses.xiaohongshu),
    };
    const syncIfDue = () => {
      void runAutoSync(connected);
    };
    const timer = window.setInterval(syncIfDue, AUTO_SYNC_INTERVAL_MS);
    window.addEventListener("focus", syncIfDue);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", syncIfDue);
    };
  }, [
    anySourceConnected,
    auth?.connected,
    douyinAuth?.connected,
    runAutoSync,
    syncStatuses,
    xiaohongshuAuth?.connected,
    zhihuAuth?.connected,
  ]);

  useEffect(() => {
    if (!selectedId) {
      setDetail(null);
      return;
    }
    let active = true;
    setIsDetailLoading(true);
    void getRecallDetail(selectedId)
      .then((value) => { if (active) setDetail(value); })
      .catch((error) => {
        if (active) setErrorMessage(error instanceof Error ? error.message : "详情读取失败");
      })
      .finally(() => { if (active) setIsDetailLoading(false); });
    return () => { active = false; };
  }, [selectedId, items]);

  useEffect(() => {
    if (
      !selectedId ||
      detail?.itemId !== selectedId ||
      librarySetup === "demo" ||
      detail?.sourceKind === "fixture" ||
      !aiSettings?.enabled ||
      autoAnalyzingId !== null ||
      autoAnalysisAttempted.current.has(selectedId)
    ) {
      return;
    }
    if (detail.sourceKind === "metadata" && selectedItem?.platform !== "bilibili") return;
    const needsCompletion =
      detail.analysisQuality !== "full" ||
      detail.keyPoints.length < 3 ||
      !detail.worthWatching;
    if (!needsCompletion) return;

    const itemId = selectedId;
    autoAnalysisAttempted.current.add(itemId);
    setAutoAnalyzingId(itemId);
    setAnalysisMessage(
      selectedItem?.platform === "bilibili"
        ? "正在为当前视频查找字幕并补全系统总结…"
        : "正在根据标题、简介和标签整理内容线索…",
    );
    void analyzeRecallItem(itemId)
      .then(async (result) => {
        const [refreshed, updates, status] = await Promise.all([
          getRecallDetail(itemId),
          getAnalysisCardUpdates([itemId]),
          getAnalysisQueueStatus(),
        ]);
        if (latestSelectedId.current === itemId) setDetail(refreshed);
        mergeAnalysisUpdates(updates);
        setQueueStatus(status);
        if (result.failedCount > 0 && result.analyzedCount === 0) {
          setAnalysisMessage(null);
          setErrorMessage("AI 返回的内容未通过来源与证据校验，已保留现有结果。可稍后重新选择该内容重试。");
        } else if (result.queuedCount > 0) {
          setAnalysisMessage("已请求 B 站生成站内总结，本次整理依据可在详情中查看。");
        } else if (result.analyzedCount > 0) {
          setAnalysisMessage(refreshed.sourceKind === "metadata" ? "已生成内容线索。" : "当前内容的系统总结已补全。");
        } else {
          setAnalysisMessage("当前内容已经是最新整理结果。");
        }
      })
      .catch((error) => {
        if (latestSelectedId.current === itemId) {
          setErrorMessage(error instanceof Error ? error.message : "当前内容自动整理失败");
        }
        setAnalysisMessage(null);
      })
      .finally(() => setAutoAnalyzingId(null));
  }, [aiSettings?.enabled, autoAnalyzingId, detail, librarySetup, mergeAnalysisUpdates, selectedId, selectedItem?.platform]);

  useEffect(() => {
    if (!qrLogin) return;
    let cancelled = false;
    let timer: number | undefined;
    const poll = async () => {
      try {
        const result = await pollBilibiliQrLogin();
        if (cancelled) return;
        setQrState(result.state);
        if (result.state === "authorized" && result.auth) {
          setAuth(result.auth);
          setSyncMessage(`已连接 ${result.auth.displayName ?? "B 站账号"}，开始首次同步…`);
          await syncManually("bilibili");
          if (!cancelled) setQrLogin(null);
          return;
        }
        if (result.state === "expired") return;
        timer = window.setTimeout(() => void poll(), 1800);
      } catch (error) {
        if (!cancelled) setErrorMessage(error instanceof Error ? error.message : "登录状态检查失败");
      }
    };
    timer = window.setTimeout(() => void poll(), 1000);
    return () => {
      cancelled = true;
      if (timer !== undefined) window.clearTimeout(timer);
    };
  }, [qrLogin, syncManually]);

  const startLogin = async () => {
    setIsConnecting(true);
    setErrorMessage(null);
    setSyncMessage(null);
    try {
      setQrLogin(await startBilibiliQrLogin());
      setQrState("waiting_for_scan");
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "无法生成登录二维码");
    } finally {
      setIsConnecting(false);
    }
  };

  const handleZhihuLogin = async () => {
    setIsZhihuConnecting(true);
    setErrorMessage(null);
    setSyncMessage("请在新窗口完成知乎登录，然后回到这里点击“完成连接”。");
    try {
      await startZhihuLogin();
    } catch (error) {
      setSyncMessage(null);
      setErrorMessage(error instanceof Error ? error.message : "无法打开知乎登录窗口");
      setIsZhihuConnecting(false);
    }
  };

  const completeZhihuConnection = async () => {
    setIsZhihuConnecting(true);
    setErrorMessage(null);
    try {
      const status = await completeZhihuLogin();
      setZhihuAuth(status);
      setSyncMessage(`已连接 ${status.displayName ?? "知乎账号"}，开始首次同步…`);
      await syncManually("zhihu");
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "尚未检测到有效的知乎登录");
    } finally {
      setIsZhihuConnecting(false);
    }
  };

  const handleZhihuDisconnect = async () => {
    setErrorMessage(null);
    try {
      await disconnectZhihu();
      setZhihuAuth({ connected: false, userId: null, displayName: null });
      setSyncMessage("已断开知乎；本地已导入内容和整理结果仍然保留。");
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "无法断开知乎");
    }
  };

  const handleDouyinLogin = async () => {
    setIsDouyinConnecting(true);
    setErrorMessage(null);
    setSyncMessage("请在新窗口完成抖音登录，然后回到这里点击“完成连接”。");
    try {
      await startDouyinLogin();
    } catch (error) {
      setSyncMessage(null);
      setErrorMessage(error instanceof Error ? error.message : "无法打开抖音登录窗口");
      setIsDouyinConnecting(false);
    }
  };

  const completeDouyinConnection = async () => {
    setIsDouyinConnecting(true);
    setErrorMessage(null);
    try {
      const status = await completeDouyinLogin();
      setDouyinAuth(status);
      setSyncMessage("已连接抖音账号，开始首次同步…");
      await syncManually("douyin");
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "尚未检测到有效的抖音登录");
    } finally {
      setIsDouyinConnecting(false);
    }
  };

  const handleDouyinDisconnect = async () => {
    setErrorMessage(null);
    try {
      await disconnectDouyin();
      setDouyinAuth({ connected: false, userId: null, displayName: null });
      setSyncMessage("已断开抖音；本地已导入内容和整理结果仍然保留。");
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "无法断开抖音");
    }
  };

  const handleXiaohongshuLogin = async () => {
    setIsXiaohongshuConnecting(true);
    setErrorMessage(null);
    setSyncMessage("请在新窗口完成小红书登录，然后回到这里点击“完成连接”。");
    try {
      await startXiaohongshuLogin();
    } catch (error) {
      setSyncMessage(null);
      setErrorMessage(error instanceof Error ? error.message : "无法打开小红书登录窗口");
      setIsXiaohongshuConnecting(false);
    }
  };

  const completeXiaohongshuConnection = async () => {
    setIsXiaohongshuConnecting(true);
    setErrorMessage(null);
    try {
      const status = await completeXiaohongshuLogin();
      setXiaohongshuAuth(status);
      setSyncMessage("已连接小红书账号，开始首次同步…");
      await syncManually("xiaohongshu");
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "尚未检测到有效的小红书登录");
    } finally {
      setIsXiaohongshuConnecting(false);
    }
  };

  const handleXiaohongshuDisconnect = async () => {
    setErrorMessage(null);
    try {
      await disconnectXiaohongshu();
      setXiaohongshuAuth({ connected: false, userId: null, displayName: null });
      setSyncMessage("已断开小红书；本地已导入内容和整理结果仍然保留。");
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "无法断开小红书");
    }
  };

  const handleOpen = async (item: ContentCardView, batchId: string | null) => {
    setErrorMessage(null);
    try {
      const result = await openRecallItem(item.id, item.contentUrl, batchId ?? undefined);
      if (!result.recorded) {
        setErrorMessage("内容已打开，但本地打开记录保存失败");
      } else if (batchId && batchId === feedGenerationId.current) {
        setItems((current) => current.map((entry) =>
          entry.id === item.id ? { ...entry, openedInBatch: true } : entry,
        ));
      } else {
        setItems((current) => current.filter((entry) => entry.id !== item.id));
        setSelectedId((current) => current === item.id ? null : current);
      }
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "无法打开内容");
    }
  };

  const handleFeedback = async (
    itemId: string,
    action: FeedbackAction,
    reason?: NegativeFeedbackReason,
    deferDays?: number,
    originGenerationId?: string,
  ) => {
    if (feedbackInFlight.current) return;
    feedbackInFlight.current = true;
    const generationId = feedGenerationId.current;
    const previousSelectedId = selectedId;
    const removedIndex = items.findIndex((item) => item.id === itemId);
    const removedItem = items[removedIndex];
    setSubmittingId(itemId);
    setErrorMessage(null);
    if (removedItem) {
      const remaining = items.filter((item) => item.id !== itemId);
      setItems(remaining);
      if (selectedId === itemId) setSelectedId(remaining[0]?.id ?? null);
    }
    try {
      const result = await submitFeedback({
        itemId,
        action,
        deferDays,
        reason,
        generationId: originGenerationId,
      });
      const message = action === "not_interested"
        ? "已减少对应类型的推荐"
        : action === "later"
          ? `已安排 ${deferDays ?? 3} 天后再看`
          : action === "outdated"
            ? "已标记为过时"
            : "已标记为掌握";
      setLibraryRevision((value) => value + 1);
      setUndoState({
        eventId: result.eventId,
        itemId,
        item: removedItem,
        generationId,
        index: removedIndex,
        wasSelected: previousSelectedId === itemId,
        message,
      });
    } catch (error) {
      restoreFeedItem(removedItem, removedIndex, generationId, previousSelectedId === itemId);
      setErrorMessage(error instanceof Error ? error.message : "反馈保存失败");
    } finally {
      feedbackInFlight.current = false;
      setSubmittingId(null);
    }
  };

  function restoreFeedItem(
    item: RecallItemView | undefined,
    index: number,
    generationId: string | null,
    wasSelected: boolean,
  ) {
    if (!item || generationId !== feedGenerationId.current) return;
    setItems((current) => {
      if (current.some((entry) => entry.id === item.id)) return current;
      const restored = [...current];
      restored.splice(Math.min(index, restored.length), 0, item);
      return restored;
    });
    if (wasSelected) setSelectedId(item.id);
  }

  const handleUndoFeedback = async () => {
    if (!undoState || feedbackInFlight.current) return;
    feedbackInFlight.current = true;
    const pendingUndo = undoState;
    setSubmittingId(pendingUndo.itemId);
    setErrorMessage(null);
    try {
      await undoFeedback({ eventId: pendingUndo.eventId });
      restoreFeedItem(pendingUndo.item, pendingUndo.index, pendingUndo.generationId, pendingUndo.wasSelected);
      setLibraryRevision((value) => value + 1);
      setUndoState(null);
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "无法撤销反馈");
    } finally {
      feedbackInFlight.current = false;
      setSubmittingId(null);
    }
  };

  async function handleLibraryRestored() {
    setAiSettings(null);
    setLibraryRevision((value) => value + 1);
    await Promise.all([
      loadFeed(),
      getAiSettings().then(setAiSettings).catch(() => undefined),
    ]);
  }

  async function handleDemoChange(enabled: boolean) {
    setDemoPending(true);
    setErrorMessage(null);
    try {
      setLibrarySetup(await setDemoMode(enabled));
      setLibraryRevision((value) => value + 1);
      await loadFeed();
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "无法切换示例");
    } finally {
      setDemoPending(false);
    }
  }

  async function handleAiAction(action: CloudAiAction | "retry") {
    setAiAction(action);
    setErrorMessage(null);
    try {
      if (action === "retry") {
        const status = await retryFailedAiJobs();
        setQueueStatus(status);
        setAnalysisMessage(aiSettings?.enabled ? "失败任务已重新排队。" : "失败任务已重新排队，恢复整理后会继续。");
      } else {
        setAiSettings(await setCloudAiMode(action));
        autoAnalysisAttempted.current.clear();
        setAnalysisMessage({
          pause: "已暂停 AI 整理。",
          resume: "已恢复 AI 整理。",
          revoke: "已撤回云端授权，暂停新的内容发送。",
        }[action]);
      }
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "无法更新 AI 整理");
    } finally {
      setAiAction(null);
    }
  }

  const handleSaveAiSettings = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = event.currentTarget;
    const data = new FormData(form);
    const apiKey = String(data.get("apiKey") ?? "").trim();
    setIsSavingAi(true);
    setErrorMessage(null);
    setAnalysisMessage(null);
    try {
      const settings = await saveCloudAiSettings({
        baseUrl: String(data.get("baseUrl") ?? ""),
        model: String(data.get("model") ?? ""),
        apiKey: apiKey || undefined,
        privacyConsent: data.get("privacyConsent") === "on",
      });
      setAiSettings(settings);
      autoAnalysisAttempted.current.clear();
      const secretInput = form.elements.namedItem("apiKey");
      if (secretInput instanceof HTMLInputElement) secretInput.value = "";
      const consentInput = form.elements.namedItem("privacyConsent");
      if (consentInput instanceof HTMLInputElement) consentInput.checked = false;
      setAnalysisMessage("配置已保存，API Key 只存在本机应用数据目录中。");
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "AI 配置保存失败");
    } finally {
      setIsSavingAi(false);
    }
  };

  const handleAnalyzeBatch = async () => {
    setIsAnalyzing(true);
    setErrorMessage(null);
    setAnalysisMessage("正在整理下一批 5 条收藏，请保持应用打开…");
    try {
      const result = await analyzeLibraryBatch(5);
      const queued = result.queuedCount > 0 ? `，${result.queuedCount} 条已请求 B 站生成站内总结` : "";
      const skipped = result.skippedCount > 0 ? `，跳过 ${result.skippedCount} 条未变化内容` : "";
      setAnalysisMessage(`已生成 ${result.analyzedCount} 条系统总结${queued}${skipped}`);
      mergeAnalysisUpdates(await getAnalysisCardUpdates(visibleItemIds));
    } catch (error) {
      setAnalysisMessage(null);
      setErrorMessage(error instanceof Error ? error.message : "内容整理失败");
    } finally {
      setIsAnalyzing(false);
    }
  };

  const aiMode = !aiSettings?.configured ? "未配置" : !aiSettings.consentGranted ? "授权已撤回"
    : aiSettings.enabled ? "正在运行" : "已暂停";
  const aiControlsBusy = isSavingAi || aiAction !== null;

  return (
    <main className="app-shell">
      <header className="topbar">
        <div className="brand">
          <div className="brand-mark"><BrandMark /></div>
          <div><strong>未尽</strong><span>把值得的，再捡回来</span></div>
        </div>
        <nav aria-label="主导航">
          <button aria-current={page === "feed" ? "page" : undefined} className={page === "feed" ? "active" : undefined} onClick={() => setPage("feed")} type="button">未尽</button>
          <button aria-current={page === "library" ? "page" : undefined} className={page === "library" ? "active" : undefined} onClick={() => setPage("library")} type="button">收藏库</button>
          <button aria-current={page === "settings" ? "page" : undefined} className={page === "settings" ? "active" : undefined} onClick={() => setPage("settings")} type="button">设置</button>
        </nav>
        <div className="topbar-status-slot">
          {activityStatus ? (
            <div className={`activity-pill${activityStatus.isBusy ? " busy" : ""}`} role="status">
              <span aria-hidden="true" />
              <p>{activityStatus.text}</p>
            </div>
          ) : <span className="idle-mark" aria-hidden="true">○</span>}
        </div>
      </header>

      {qrLogin ? (
        <section className="login-panel" aria-live="polite">
          <div className="qr-frame"><QRCodeSVG level="M" size={184} value={qrLogin.qrUrl} /></div>
          <div><p className="eyebrow">连接 B 站</p><h2>用手机 B 站扫码</h2><p>{qrState === "waiting_for_confirmation" ? "已扫码，请在手机上确认。" : qrState === "expired" ? "二维码已过期。" : "确认后，未尽会开始同步你的收藏。"}</p>{qrState === "expired" ? <button className="primary-button" onClick={() => void startLogin()} type="button">重新生成</button> : null}<button className="text-button" onClick={() => setQrLogin(null)} type="button">取消</button></div>
        </section>
      ) : null}

      {errorMessage ? <div className="error-banner" role="alert"><span>{errorMessage}</span><button onClick={() => setErrorMessage(null)} type="button">关闭</button></div> : null}

      {librarySetup === "demo" ? (
        <div className="demo-banner" role="status">
          <span>正在体验本地示例</span>
          <button className="text-button" onClick={() => setPage("settings")} type="button">连接平台</button>
          <button className="text-button" disabled={demoPending} onClick={() => void handleDemoChange(false)} type="button">结束示例</button>
        </div>
      ) : null}

      {page === "feed" ? (
        <section className="recall-workspace" aria-label="推荐动态">
          <aside className="feed-column" aria-busy={isLoading}>
            <div className="feed-heading">
              <div><h1>今日拾回</h1></div>
              <div className="feed-heading-actions">
                <span>{items.length}</span>
                <button aria-label="换一批推荐" disabled={isLoading} onClick={() => void loadFeed(true)} type="button">
                  <span aria-hidden="true">↻</span>{isLoading ? "整理中" : "换一批"}
                </button>
              </div>
            </div>
            <div className="feed-list" ref={feedListRef}>
              {isLoading && items.length === 0 ? <p className="empty-state">正在拾回一批内容…</p> : null}
              {!isLoading && items.length === 0 ? (
                librarySetup === "empty" && !anySourceConnected ? (
                  <div className="empty-state library-welcome">
                    <h2>从你的收藏开始</h2>
                    <p>连接一个平台，或先用本地示例试试拾回。</p>
                    <div className="settings-actions">
                      <button className="primary-button" onClick={() => setPage("settings")} type="button">连接平台</button>
                      <button className="secondary-button" disabled={demoPending} onClick={() => void handleDemoChange(true)} type="button">
                        {demoPending ? "正在准备…" : "体验示例"}
                      </button>
                    </div>
                  </div>
                ) : (
                  <div className="empty-state">
                    <h2>{savedGenerationId ? "本批暂无待处理内容" : "暂时没有可拾回的内容"}</h2>
                    <p>{savedGenerationId ? "可以换一批继续拾回。" : syncingPlatforms.length > 0 ? "正在同步收藏，完成后会再试一次。" : anySourceConnected ? "可以去设置查看各平台同步结果。" : "先到设置中连接一个内容来源。"}</p>
                  </div>
                )
              ) : null}
              {items.map((item) => <RecallCard isSelected={item.id === selectedId} item={item} key={item.id} onSelect={setSelectedId} openedInBatch={item.openedInBatch} />)}
              {!isLoading && limitedByCooldown ? (
                <p className="cooldown-note">优先遵守 5 天未操作、20 天已打开冷却；候选不足时会从较久未出现的内容中温和补足。</p>
              ) : null}
            </div>
          </aside>
          <div className="detail-column">
            <RecallDetailPanel demo={librarySetup === "demo"} detail={detail?.itemId === selectedId ? detail : null} isAnalyzing={autoAnalyzingId === selectedId} isLoading={isDetailLoading} isSubmitting={submittingId !== null} item={selectedItem} onFeedback={(id, action, reason, days) => void handleFeedback(id, action, reason, days, savedGenerationId ?? undefined)}
              onOpen={(item) => void handleOpen(item, savedGenerationId)} />
          </div>
        </section>
      ) : null}

      {page === "library" ? (
        <LibraryPage demo={librarySetup === "demo"} onFeedback={(itemId, action, reason, days) => void handleFeedback(itemId, action, reason, days)}
          revision={libraryRevision} submitting={submittingId !== null} />
      ) : null}

      {undoState ? (
        <div className="undo-toast" role="status">
          <span>{undoState.message}</span>
          <button disabled={submittingId !== null} onClick={() => void handleUndoFeedback()} type="button">撤销</button>
          <button aria-label="关闭撤销提示" onClick={() => setUndoState(null)} type="button">×</button>
        </div>
      ) : null}

      {page === "settings" ? (
        <section className="settings-page" aria-label="平台与 AI 设置">
          <div className="settings-container">
            <header className="settings-heading">
              <div><p className="eyebrow">偏好</p><h1>设置</h1></div>
              <p>连接与配置只保存在这台 Mac。</p>
            </header>

            <section className="settings-section" aria-labelledby="sources-title">
              <div className="settings-section-heading">
                <div><h2 id="sources-title">内容来源</h2><p>登录有效时，打开应用并每 6 小时低速自动同步。</p></div>
              </div>
              {syncStatusError ? <p role="status">暂时无法读取同步记录，可以重试同步。</p> : null}
              <div className="source-grid">
                <SourceCard
                  badge="B"
                  isConnected={auth?.connected ?? false}
                  isConnecting={isConnecting}
                  isSyncing={syncingPlatforms.includes("bilibili")}
                  lastSync={syncStatuses.bilibili}
                  name="B 站"
                  onConnect={() => void startLogin()}
                  onSync={() => void syncManually("bilibili")}
                  scope="稍后再看与收藏夹"
                  status={auth === null ? "检查中" : auth.connected ? (auth.displayName ?? "已连接") : "未连接"}
                />
                <SourceCard
                  badge="知"
                  isConnected={zhihuAuth?.connected ?? false}
                  isConnecting={isZhihuConnecting}
                  isSyncing={syncingPlatforms.includes("zhihu")}
                  lastSync={syncStatuses.zhihu}
                  name="知乎"
                  onComplete={() => void completeZhihuConnection()}
                  onConnect={() => void handleZhihuLogin()}
                  onDisconnect={() => void handleZhihuDisconnect()}
                  onSync={() => void syncManually("zhihu")}
                  scope="回答与文章收藏"
                  status={zhihuAuth === null ? "检查中" : zhihuAuth.connected ? (zhihuAuth.displayName ?? "已连接") : "未连接"}
                />
                <SourceCard
                  badge="抖"
                  isConnected={douyinAuth?.connected ?? false}
                  isConnecting={isDouyinConnecting}
                  isSyncing={syncingPlatforms.includes("douyin")}
                  lastSync={syncStatuses.douyin}
                  name="抖音"
                  onComplete={() => void completeDouyinConnection()}
                  onConnect={() => void handleDouyinLogin()}
                  onDisconnect={() => void handleDouyinDisconnect()}
                  onSync={() => void syncManually("douyin")}
                  scope="收藏视频"
                  status={douyinAuth === null ? "检查中" : douyinAuth.connected ? "已连接" : "未连接"}
                />
                <SourceCard
                  badge="红"
                  isConnected={xiaohongshuAuth?.connected ?? false}
                  isConnecting={isXiaohongshuConnecting}
                  isSyncing={syncingPlatforms.includes("xiaohongshu")}
                  lastSync={syncStatuses.xiaohongshu}
                  name="小红书"
                  onComplete={() => void completeXiaohongshuConnection()}
                  onConnect={() => void handleXiaohongshuLogin()}
                  onDisconnect={() => void handleXiaohongshuDisconnect()}
                  onSync={() => void syncManually("xiaohongshu")}
                  scope="收藏笔记"
                  status={xiaohongshuAuth === null ? "检查中" : xiaohongshuAuth.connected ? "已连接" : "未连接"}
                  syncLabel="读取"
                />
              </div>
            </section>

            <BackupPanel onLibraryRestored={handleLibraryRestored} />

            <section className="settings-section" aria-labelledby="ai-title">
              <div className="settings-section-heading">
                <div><h2 id="ai-title">AI 整理</h2><p>根据可用来源生成摘要或内容线索。</p></div>
                <span className={`settings-chip${aiSettings?.configured ? " connected" : ""}`}>
                  {aiMode}
                </span>
              </div>
              <form className="settings-card ai-card" aria-busy={aiControlsBusy} key={`${aiSettings?.baseUrl ?? "default"}:${aiSettings?.model ?? "default"}:${aiSettings?.consentGranted ?? false}`} onSubmit={(event) => void handleSaveAiSettings(event)}>
                <div className="settings-field-grid">
                  <label><span>服务地址</span><input defaultValue={aiSettings?.baseUrl ?? "https://api.deepseek.com"} name="baseUrl" required type="url" /></label>
                  <label><span>模型</span><input defaultValue={aiSettings?.model ?? "deepseek-v4-flash"} name="model" required type="text" /></label>
                </div>
                <label><span>API Key</span><input autoComplete="off" name="apiKey" placeholder={aiSettings?.configured ? "留空表示不更换" : "输入 API Key"} required={!aiSettings?.configured} type="password" /></label>
                <label className="consent-row"><input name="privacyConsent" required type="checkbox" /><span>允许向该 AI 服务发送标题、作者、标签及可用的简介、字幕或站内总结。</span></label>
                <div className="settings-actions">
                  <button className="primary-button" disabled={aiControlsBusy} type="submit">{isSavingAi ? "保存中…" : "保存并启用"}</button>
                  <button className="secondary-button" disabled={aiControlsBusy || !aiSettings?.enabled || isAnalyzing} onClick={() => void handleAnalyzeBatch()} type="button">{isAnalyzing ? "整理中…" : "整理 5 条"}</button>
                </div>
              </form>
              {aiSettings?.consentGranted || Boolean(queueStatus?.failedCount) ? (
                <div className="settings-card ai-controls">
                  <div className="settings-actions">
                    {aiSettings?.configured && aiSettings.consentGranted ? (
                      <button className="secondary-button" disabled={aiControlsBusy} onClick={() => void handleAiAction(aiSettings.enabled ? "pause" : "resume")} type="button">
                        {aiSettings.enabled ? "暂停整理" : "恢复整理"}
                      </button>
                    ) : null}
                    {aiSettings?.consentGranted ? (
                      <button className="quiet-button" disabled={aiControlsBusy} onClick={() => void handleAiAction("revoke")} type="button">撤回云端授权</button>
                    ) : null}
                    {queueStatus?.failedCount ? (
                      <button className="secondary-button" disabled={aiControlsBusy} onClick={() => void handleAiAction("retry")} type="button">
                        重试 {queueStatus.failedCount} 条失败任务
                      </button>
                    ) : null}
                  </div>
                  {aiAction === "pause" || aiAction === "revoke" ? (
                    <p role="status">正在更新授权状态。已发出的请求会先结束。</p>
                  ) : null}
                </div>
              ) : null}
            </section>
          </div>
        </section>
      ) : null}
    </main>
  );
}
