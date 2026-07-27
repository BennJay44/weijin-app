import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { QRCodeSVG } from "qrcode.react";
import { BrandMark } from "./features/branding/BrandMark";
import { RecallCard } from "./features/feed/RecallCard";
import { RecallDetailPanel } from "./features/feed/RecallDetailPanel";
import {
  AUTO_SYNC_INTERVAL_MS,
  isAutoSyncDue,
  syncConnectedSources,
} from "./features/sync/autoSync";
import {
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
  getRecallDetail,
  getXiaohongshuAuthStatus,
  getZhihuAuthStatus,
  openRecallItem,
  pollBilibiliQrLogin,
  prioritizeAnalysisItems,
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
  DouyinAuthStatus,
  FeedbackAction,
  NegativeFeedbackReason,
  QrLoginView,
  QrPollState,
  RecallDetailView,
  RecallItemView,
  XiaohongshuAuthStatus,
  ZhihuAuthStatus,
} from "./shared/commands/contracts";

type SourceCardProps = {
  badge: string;
  name: string;
  scope: string;
  status: string;
  isConnected: boolean;
  isConnecting?: boolean;
  isSyncing: boolean;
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
  syncLabel = "同步",
  onConnect,
  onComplete,
  onDisconnect,
  onSync,
}: SourceCardProps) {
  return (
    <article className="source-card">
      <div className="source-card-heading">
        <span className="source-badge" aria-hidden="true">{badge}</span>
        <div>
          <h3>{name}</h3>
          <p>{scope}</p>
        </div>
        <span className={`connection-dot${isConnected ? " connected" : ""}`} aria-hidden="true" />
      </div>
      <div className="source-card-footer">
        <span className="source-status">{status}</span>
        <div className="source-actions">
          {isConnected ? (
            <>
              {onDisconnect ? (
                <button className="quiet-button" disabled={isSyncing} onClick={onDisconnect} type="button">
                  断开
                </button>
              ) : null}
              <button className="secondary-button" disabled={isSyncing} onClick={onSync} type="button">
                {isSyncing ? "同步中…" : syncLabel}
              </button>
            </>
          ) : (
            <>
              <button className="secondary-button" disabled={isConnecting} onClick={onConnect} type="button">
                {isConnecting ? "等待登录…" : "连接"}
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

export function App() {
  const [page, setPage] = useState<"feed" | "settings">("feed");
  const [items, setItems] = useState<RecallItemView[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [detail, setDetail] = useState<RecallDetailView | null>(null);
  const [isLoading, setIsLoading] = useState(true);
  const [limitedByCooldown, setLimitedByCooldown] = useState(false);
  const [isDetailLoading, setIsDetailLoading] = useState(false);
  const [submittingId, setSubmittingId] = useState<string | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [auth, setAuth] = useState<BilibiliAuthStatus | null>(null);
  const [zhihuAuth, setZhihuAuth] = useState<ZhihuAuthStatus | null>(null);
  const [douyinAuth, setDouyinAuth] = useState<DouyinAuthStatus | null>(null);
  const [xiaohongshuAuth, setXiaohongshuAuth] = useState<XiaohongshuAuthStatus | null>(null);
  const [qrLogin, setQrLogin] = useState<QrLoginView | null>(null);
  const [qrState, setQrState] = useState<QrPollState>("waiting_for_scan");
  const [isConnecting, setIsConnecting] = useState(false);
  const [isSyncing, setIsSyncing] = useState(false);
  const [isZhihuConnecting, setIsZhihuConnecting] = useState(false);
  const [isZhihuSyncing, setIsZhihuSyncing] = useState(false);
  const [isDouyinConnecting, setIsDouyinConnecting] = useState(false);
  const [isDouyinSyncing, setIsDouyinSyncing] = useState(false);
  const [isXiaohongshuConnecting, setIsXiaohongshuConnecting] = useState(false);
  const [isXiaohongshuSyncing, setIsXiaohongshuSyncing] = useState(false);
  const [syncMessage, setSyncMessage] = useState<string | null>(null);
  const [aiSettings, setAiSettings] = useState<AiSettingsView | null>(null);
  const [isSavingAi, setIsSavingAi] = useState(false);
  const [isAnalyzing, setIsAnalyzing] = useState(false);
  const [analysisMessage, setAnalysisMessage] = useState<string | null>(null);
  const [queueStatus, setQueueStatus] = useState<AnalysisQueueStatusView | null>(null);
  const [autoAnalyzingId, setAutoAnalyzingId] = useState<string | null>(null);
  const [undoState, setUndoState] = useState<{
    eventId: string;
    item: RecallItemView;
    index: number;
    wasSelected: boolean;
    message: string;
  } | null>(null);
  const autoAnalysisAttempted = useRef(new Set<string>());
  const autoSyncInFlight = useRef(false);
  const initialized = useRef(false);
  const itemsRef = useRef<RecallItemView[]>([]);
  const lastAutoSyncAt = useRef<number | null>(null);
  const latestSelectedId = useRef<string | null>(null);

  itemsRef.current = items;
  latestSelectedId.current = selectedId;

  const selectedItem = useMemo(
    () => items.find((item) => item.id === selectedId) ?? null,
    [items, selectedId],
  );

  const visibleItemIds = useMemo(() => items.map((item) => item.id), [items]);

  const activityStatus = useMemo(() => {
    if (autoAnalyzingId !== null) {
      return { text: "正在整理当前内容", isBusy: true };
    }
    if (isAnalyzing) {
      return { text: "正在整理收藏", isBusy: true };
    }
    if (isSyncing || isZhihuSyncing || isDouyinSyncing || isXiaohongshuSyncing) {
      return { text: syncMessage ?? "正在同步收藏", isBusy: true };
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
    isDouyinSyncing,
    isSyncing,
    isXiaohongshuSyncing,
    isZhihuSyncing,
    queueStatus,
    syncMessage,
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

  const loadFeed = useCallback(async (): Promise<number | null> => {
    setIsLoading(true);
    setErrorMessage(null);
    try {
      const feed = await getFeed();
      setItems(feed.items);
      setLimitedByCooldown(feed.limitedByCooldown);
      setUndoState(null);
      setSelectedId((current) =>
        current && feed.items.some((item) => item.id === current)
          ? current
          : (feed.items[0]?.id ?? null),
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
      setIsLoading(false);
    }
  }, []);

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

  const syncLibrary = useCallback(async () => {
    setIsSyncing(true);
    setSyncMessage("正在读取稍后再看、收藏夹和观看进度…");
    setErrorMessage(null);
    try {
      const summary = await syncBilibiliLibrary();
      const warning = summary.warningCount > 0 ? `，${summary.warningCount} 个来源稍后重试` : "";
      setSyncMessage(`已同步 ${summary.importedCount} 条收藏，来自 ${summary.sourceCount} 个来源${warning}`);
    } catch (error) {
      setSyncMessage(null);
      setErrorMessage(error instanceof Error ? error.message : "同步失败，请稍后重试");
    } finally {
      setIsSyncing(false);
    }
  }, []);

  const syncZhihu = useCallback(async () => {
    setIsZhihuSyncing(true);
    setSyncMessage("正在读取知乎收藏夹中的回答和文章…");
    setErrorMessage(null);
    try {
      const summary = await syncZhihuLibrary();
      const warning = summary.warningCount > 0 ? `，${summary.warningCount} 条内容或来源已跳过` : "";
      setSyncMessage(`知乎已同步 ${summary.importedCount} 条收藏，来自 ${summary.sourceCount} 个收藏夹${warning}`);
    } catch (error) {
      setSyncMessage(null);
      setErrorMessage(error instanceof Error ? error.message : "知乎同步失败，请稍后重试");
    } finally {
      setIsZhihuSyncing(false);
    }
  }, []);

  const syncDouyin = useCallback(async () => {
    setIsDouyinSyncing(true);
    setSyncMessage("正在读取抖音收藏视频…");
    setErrorMessage(null);
    try {
      const summary = await syncDouyinLibrary();
      const warning = summary.warningCount > 0 ? `，${summary.warningCount} 条内容已跳过` : "";
      setSyncMessage(`抖音已同步 ${summary.importedCount} 条收藏视频${warning}`);
    } catch (error) {
      setSyncMessage(null);
      setErrorMessage(error instanceof Error ? error.message : "抖音同步失败，请稍后重试");
    } finally {
      setIsDouyinSyncing(false);
    }
  }, []);

  const syncXiaohongshu = useCallback(async (background = false) => {
    setIsXiaohongshuSyncing(true);
    setSyncMessage(
      background
        ? "正在低速读取小红书收藏…"
        : "正在打开“我的－收藏”并低速读取小红书笔记…",
    );
    setErrorMessage(null);
    try {
      const summary = await syncXiaohongshuLibrary(background);
      const warning = summary.warningCount > 0 ? `，${summary.warningCount} 条内容已跳过` : "";
      setSyncMessage(`小红书已同步 ${summary.importedCount} 条收藏笔记${warning}`);
    } catch (error) {
      if (background) {
        setSyncMessage("小红书本次未完整读完，已保留上次收藏");
      } else {
        setSyncMessage(null);
        setErrorMessage(error instanceof Error ? error.message : "小红书同步失败，请稍后重试");
      }
    } finally {
      setIsXiaohongshuSyncing(false);
    }
  }, []);

  const runAutoSync = useCallback(async (
    connected: {
      bilibili: boolean;
      zhihu: boolean;
      douyin: boolean;
      xiaohongshu: boolean;
    },
    refreshFeedWhenEmpty: boolean,
    force = false,
  ) => {
    const now = Date.now();
    if (
      autoSyncInFlight.current ||
      (!force && !isAutoSyncDue(lastAutoSyncAt.current, now))
    ) {
      return;
    }
    if (!Object.values(connected).some(Boolean)) return;

    autoSyncInFlight.current = true;
    try {
      await syncConnectedSources([
        { connected: connected.bilibili, sync: syncLibrary },
        { connected: connected.zhihu, sync: syncZhihu },
        { connected: connected.douyin, sync: syncDouyin },
        {
          connected: connected.xiaohongshu,
          sync: () => syncXiaohongshu(true),
        },
      ]);
      if (refreshFeedWhenEmpty) {
        await loadFeed();
      }
    } finally {
      lastAutoSyncAt.current = Date.now();
      autoSyncInFlight.current = false;
    }
  }, [loadFeed, syncDouyin, syncLibrary, syncXiaohongshu, syncZhihu]);

  useEffect(() => {
    if (initialized.current) return;
    initialized.current = true;
    let active = true;
    const initialize = async () => {
      const initialItemCount = await loadFeed();
      const disconnected = { connected: false, userId: null, displayName: null };
      const [settings, bilibili, zhihu, douyin, xiaohongshu] = await Promise.all([
        getAiSettings().catch(() => null),
        getBilibiliAuthStatus().catch(() => disconnected),
        getZhihuAuthStatus().catch(() => disconnected),
        getDouyinAuthStatus().catch(() => disconnected),
        getXiaohongshuAuthStatus().catch(() => disconnected),
      ]);
      if (!active) return;
      setAiSettings(settings);
      setAuth(bilibili);
      setZhihuAuth(zhihu);
      setDouyinAuth(douyin);
      setXiaohongshuAuth(xiaohongshu);
      await runAutoSync(
        {
          bilibili: bilibili.connected,
          zhihu: zhihu.connected,
          douyin: douyin.connected,
          xiaohongshu: xiaohongshu.connected,
        },
        initialItemCount === 0,
        true,
      );
    };
    void initialize();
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
      bilibili: Boolean(auth?.connected),
      zhihu: Boolean(zhihuAuth?.connected),
      douyin: Boolean(douyinAuth?.connected),
      xiaohongshu: Boolean(xiaohongshuAuth?.connected),
    };
    const syncIfDue = () => {
      void runAutoSync(connected, itemsRef.current.length === 0);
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
      !aiSettings?.enabled ||
      autoAnalyzingId !== null ||
      autoAnalysisAttempted.current.has(selectedId)
    ) {
      return;
    }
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
        : "正在根据当前内容的标题与摘要补全系统总结…",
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
          setAnalysisMessage("已请求 B 站生成站内总结；当前先基于简介完成整理，稍后会自动尝试升级。");
        } else if (result.analyzedCount > 0) {
          setAnalysisMessage("当前内容的系统总结已补全。");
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
  }, [aiSettings?.enabled, autoAnalyzingId, detail, mergeAnalysisUpdates, selectedId, selectedItem?.platform]);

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
          await syncLibrary();
          lastAutoSyncAt.current = Date.now();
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
  }, [qrLogin, syncLibrary]);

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
      await syncZhihu();
      lastAutoSyncAt.current = Date.now();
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
      await syncDouyin();
      lastAutoSyncAt.current = Date.now();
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
      await syncXiaohongshu();
      lastAutoSyncAt.current = Date.now();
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

  const handleOpen = async (item: RecallItemView) => {
    setErrorMessage(null);
    try {
      const result = await openRecallItem(item.id, item.contentUrl);
      if (!result.recorded) setErrorMessage("内容已打开，但本地打开记录保存失败");
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "无法打开内容");
    }
  };

  const handleFeedback = async (
    itemId: string,
    action: FeedbackAction,
    reason?: NegativeFeedbackReason,
  ) => {
    const previousItems = items;
    const previousSelectedId = selectedId;
    const removedItem = items.find((item) => item.id === itemId);
    const removedIndex = items.findIndex((item) => item.id === itemId);
    if (!removedItem || removedIndex < 0) return;
    const remaining = items.filter((item) => item.id !== itemId);
    setSubmittingId(itemId);
    setErrorMessage(null);
    setItems(remaining);
    if (selectedId === itemId) setSelectedId(remaining[0]?.id ?? null);
    try {
      const result = await submitFeedback({
        itemId,
        action,
        deferDays: action === "later" ? 3 : undefined,
        reason,
      });
      const message = action === "not_interested"
        ? "已减少对应类型的推荐"
        : action === "later"
          ? "已安排以后再看"
          : action === "outdated"
            ? "已标记为过时"
            : "已标记为掌握";
      setUndoState({
        eventId: result.eventId,
        item: removedItem,
        index: removedIndex,
        wasSelected: previousSelectedId === itemId,
        message,
      });
    } catch (error) {
      setItems(previousItems);
      setSelectedId(previousSelectedId);
      setErrorMessage(error instanceof Error ? error.message : "反馈保存失败");
    } finally {
      setSubmittingId(null);
    }
  };

  const handleUndoFeedback = async () => {
    if (!undoState) return;
    const pendingUndo = undoState;
    setErrorMessage(null);
    try {
      await undoFeedback({ eventId: pendingUndo.eventId });
      setItems((current) => {
        if (current.some((item) => item.id === pendingUndo.item.id)) return current;
        const restored = [...current];
        restored.splice(Math.min(pendingUndo.index, restored.length), 0, pendingUndo.item);
        return restored;
      });
      if (pendingUndo.wasSelected) setSelectedId(pendingUndo.item.id);
      setUndoState(null);
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "无法撤销反馈");
    }
  };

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

  return (
    <main className="app-shell">
      <header className="topbar">
        <div className="brand">
          <div className="brand-mark"><BrandMark /></div>
          <div><strong>未尽</strong><span>把值得的，再捡回来</span></div>
        </div>
        <nav aria-label="主导航">
          <button className={page === "feed" ? "active" : undefined} onClick={() => setPage("feed")} type="button">未尽</button>
          <button className={page === "settings" ? "active" : undefined} onClick={() => setPage("settings")} type="button">设置</button>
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

      {page === "feed" ? (
        <section className="recall-workspace" aria-label="推荐动态">
          <aside className="feed-column" aria-busy={isLoading}>
            <div className="feed-heading">
              <div><p className="eyebrow">本次拾回</p><h1>这些还未尽</h1></div>
              <div className="feed-heading-actions">
                <span>{items.length}</span>
                <button aria-label="换一批推荐" disabled={isLoading} onClick={() => void loadFeed()} type="button">
                  <span aria-hidden="true">↻</span>{isLoading ? "整理中" : "换一批"}
                </button>
              </div>
            </div>
            <div className="feed-list">
              {isLoading && items.length === 0 ? <p className="empty-state">正在拾回一批内容…</p> : null}
              {!isLoading && items.length === 0 ? <div className="empty-state"><h2>暂时没有可拾回的内容</h2><p>{anySourceConnected ? "正在自动同步已连接的收藏；完成后会再为你找一批。" : "先到设置中连接一个内容来源。"}</p></div> : null}
              {items.map((item) => <RecallCard isSelected={item.id === selectedId} item={item} key={item.id} onSelect={setSelectedId} />)}
              {!isLoading && limitedByCooldown ? (
                <p className="cooldown-note">优先遵守 5 天未操作、20 天已打开冷却；候选不足时会从较久未出现的内容中温和补足。</p>
              ) : null}
            </div>
          </aside>
          <div className="detail-column">
            <RecallDetailPanel detail={detail?.itemId === selectedId ? detail : null} isAnalyzing={autoAnalyzingId === selectedId} isLoading={isDetailLoading} isSubmitting={submittingId === selectedId} item={selectedItem} onFeedback={handleFeedback} onOpen={(item) => void handleOpen(item)} />
          </div>
        </section>
      ) : null}

      {undoState ? (
        <div className="undo-toast" role="status">
          <span>{undoState.message}</span>
          <button onClick={() => void handleUndoFeedback()} type="button">撤销</button>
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
              <div className="source-grid">
                <SourceCard
                  badge="B"
                  isConnected={auth?.connected ?? false}
                  isConnecting={isConnecting}
                  isSyncing={isSyncing}
                  name="B 站"
                  onConnect={() => void startLogin()}
                  onSync={() => void syncLibrary()}
                  scope="稍后再看与收藏夹"
                  status={auth === null ? "检查中" : auth.connected ? (auth.displayName ?? "已连接") : "未连接"}
                />
                <SourceCard
                  badge="知"
                  isConnected={zhihuAuth?.connected ?? false}
                  isConnecting={isZhihuConnecting}
                  isSyncing={isZhihuSyncing}
                  name="知乎"
                  onComplete={() => void completeZhihuConnection()}
                  onConnect={() => void handleZhihuLogin()}
                  onDisconnect={() => void handleZhihuDisconnect()}
                  onSync={() => void syncZhihu()}
                  scope="回答与文章收藏"
                  status={zhihuAuth === null ? "检查中" : zhihuAuth.connected ? (zhihuAuth.displayName ?? "已连接") : "未连接"}
                />
                <SourceCard
                  badge="抖"
                  isConnected={douyinAuth?.connected ?? false}
                  isConnecting={isDouyinConnecting}
                  isSyncing={isDouyinSyncing}
                  name="抖音"
                  onComplete={() => void completeDouyinConnection()}
                  onConnect={() => void handleDouyinLogin()}
                  onDisconnect={() => void handleDouyinDisconnect()}
                  onSync={() => void syncDouyin()}
                  scope="收藏视频"
                  status={douyinAuth === null ? "检查中" : douyinAuth.connected ? "已连接" : "未连接"}
                />
                <SourceCard
                  badge="红"
                  isConnected={xiaohongshuAuth?.connected ?? false}
                  isConnecting={isXiaohongshuConnecting}
                  isSyncing={isXiaohongshuSyncing}
                  name="小红书"
                  onComplete={() => void completeXiaohongshuConnection()}
                  onConnect={() => void handleXiaohongshuLogin()}
                  onDisconnect={() => void handleXiaohongshuDisconnect()}
                  onSync={() => void syncXiaohongshu()}
                  scope="收藏笔记"
                  status={xiaohongshuAuth === null ? "检查中" : xiaohongshuAuth.connected ? "已连接" : "未连接"}
                  syncLabel="读取"
                />
              </div>
            </section>

            <section className="settings-section" aria-labelledby="ai-title">
              <div className="settings-section-heading">
                <div><h2 id="ai-title">AI 整理</h2><p>为收藏生成摘要、要点与观看价值。</p></div>
                <span className={`settings-chip${aiSettings?.configured ? " connected" : ""}`}>
                  {aiSettings?.configured ? aiSettings.model : "未配置"}
                </span>
              </div>
              <form className="settings-card ai-card" key={`${aiSettings?.baseUrl ?? "default"}:${aiSettings?.model ?? "default"}`} onSubmit={(event) => void handleSaveAiSettings(event)}>
                <div className="settings-field-grid">
                  <label><span>服务地址</span><input defaultValue={aiSettings?.baseUrl ?? "https://api.deepseek.com"} name="baseUrl" required type="url" /></label>
                  <label><span>模型</span><input defaultValue={aiSettings?.model ?? "deepseek-v4-flash"} name="model" required type="text" /></label>
                </div>
                <label><span>API Key</span><input autoComplete="off" name="apiKey" placeholder={aiSettings?.configured ? "留空表示不更换" : "输入 API Key"} required={!aiSettings?.configured} type="password" /></label>
                <label className="consent-row"><input name="privacyConsent" required type="checkbox" /><span>允许将待整理的内容文本发送给所配置的 AI 服务。</span></label>
                <div className="settings-actions">
                  <button className="primary-button" disabled={isSavingAi} type="submit">{isSavingAi ? "保存中…" : "保存配置"}</button>
                  <button className="secondary-button" disabled={!aiSettings?.enabled || isAnalyzing} onClick={() => void handleAnalyzeBatch()} type="button">{isAnalyzing ? "整理中…" : "整理 5 条"}</button>
                </div>
              </form>
            </section>
          </div>
        </section>
      ) : null}
    </main>
  );
}
