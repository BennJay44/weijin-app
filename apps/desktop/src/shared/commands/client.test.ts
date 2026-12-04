import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  AppCommandError,
  analyzeLibraryBatch,
  analyzeRecallItem,
  getAnalysisCardUpdates,
  getAnalysisQueueStatus,
  exportBookmarkFile,
  exportLocalBackup,
  previewLocalBackup,
  restoreLocalBackup,
  getAiSettings,
  getBilibiliAuthStatus,
  getFeed,
  getRecallDetail,
  getSyncStatuses,
  getLibrarySetup,
  retryFailedAiJobs,
  setCloudAiMode,
  setDemoMode,
  listLibraryFolders,
  openLibraryItem,
  searchLibrary,
  normalizeCommandError,
  openContentUrl,
  openRecallItem,
  pollBilibiliQrLogin,
  prioritizeAnalysisItems,
  recordFeedVisibility,
  rotateFeed,
  saveCloudAiSettings,
  startBilibiliQrLogin,
  submitFeedback,
  syncBilibiliLibrary,
  syncXiaohongshuLibrary,
  undoFeedback,
} from "./client";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-opener", () => ({
  openUrl: vi.fn(),
}));

const mockedOpenUrl = vi.mocked(openUrl);
const mockedInvoke = vi.mocked(invoke);

beforeEach(() => {
  mockedOpenUrl.mockReset();
  mockedInvoke.mockReset();
});

describe("数据与备份命令", () => {
  it("本机选择文件，前端恢复时只提交预览令牌和目标类型", async () => {
    mockedInvoke.mockResolvedValueOnce(null).mockResolvedValueOnce(null)
      .mockResolvedValueOnce({ token: "preview-token", canRestoreHere: false })
      .mockResolvedValueOnce({ fileName: "独立库.sqlite3", items: 1 });

    await expect(exportBookmarkFile()).resolves.toBeNull();
    await expect(exportLocalBackup()).resolves.toBeNull();
    const preview = await previewLocalBackup();
    expect(preview).toMatchObject({ canRestoreHere: false });
    await expect(restoreLocalBackup(preview!.token, "separate_database"))
      .resolves.toEqual({ fileName: "独立库.sqlite3", items: 1 });
    expect(mockedInvoke.mock.calls).toEqual([
      ["export_bookmark_file"],
      ["export_local_backup"],
      ["preview_local_backup"],
      ["restore_local_backup", { token: "preview-token", target: "separate_database" }],
    ]);
  });
});

describe("AI 控制与体验示例", () => {
  it("运行控制和重试不携带密钥或内容正文", async () => {
    mockedInvoke.mockResolvedValue(undefined);
    await setCloudAiMode("pause");
    await setCloudAiMode("revoke");
    await retryFailedAiJobs();
    expect(mockedInvoke.mock.calls).toEqual([
      ["set_cloud_ai_mode", { action: "pause" }],
      ["set_cloud_ai_mode", { action: "revoke" }],
      ["retry_failed_ai_jobs"],
    ]);
  });

  it("读取首次使用状态后仍需显式进入示例", async () => {
    mockedInvoke.mockResolvedValueOnce("empty").mockResolvedValueOnce("demo");
    await expect(getLibrarySetup()).resolves.toBe("empty");
    await expect(setDemoMode(true)).resolves.toBe("demo");
    expect(mockedInvoke.mock.calls).toEqual([
      ["get_library_setup"],
      ["set_demo_mode", { enabled: true }],
    ]);
  });
});

describe("AI Provider 命令", () => {
  it("只把 API Key 传给保存命令，查询结果只返回脱敏状态", async () => {
    mockedInvoke
      .mockResolvedValueOnce({
        provider: "deepseek",
        baseUrl: "https://api.deepseek.com",
        model: "deepseek-v4-flash",
        configured: false,
        enabled: false,
      })
      .mockResolvedValueOnce({
        provider: "deepseek",
        baseUrl: "https://api.deepseek.com",
        model: "deepseek-v4-flash",
        configured: true,
        enabled: true,
      })
      .mockResolvedValueOnce({ analyzedCount: 5, failedCount: 0, skippedCount: 0, queuedCount: 1 });

    const before = await getAiSettings();
    expect(before).not.toHaveProperty("apiKey");
    await saveCloudAiSettings({
      baseUrl: "https://api.deepseek.com",
      model: "deepseek-v4-flash",
      apiKey: "test-only-secret",
      privacyConsent: true,
    });
    await analyzeLibraryBatch(5);

    expect(mockedInvoke.mock.calls).toEqual([
      ["get_ai_settings"],
      ["save_cloud_ai_settings", {
        input: {
          baseUrl: "https://api.deepseek.com",
          model: "deepseek-v4-flash",
          apiKey: "test-only-secret",
          privacyConsent: true,
        },
      }],
      ["analyze_library_batch", { limit: 5 }],
    ]);
  });
});

describe("推荐详情命令", () => {
  it("只传内容 ID 并返回标准化分析来源", async () => {
    mockedInvoke.mockResolvedValueOnce({
      itemId: "entry-1",
      overview: "系统概览",
      keyPoints: ["一", "二", "三"],
      worthWatching: "适合快速建立框架",
      analysisQuality: "full",
      sourceKind: "bilibili_ai_subtitle",
    });

    await expect(getRecallDetail("entry-1")).resolves.toMatchObject({
      sourceKind: "bilibili_ai_subtitle",
    });
    expect(mockedInvoke).toHaveBeenCalledWith("get_recall_detail", {
      itemId: "entry-1",
    });
  });

  it("按内容 ID 请求补全当前条目的结构化分析", async () => {
    mockedInvoke.mockResolvedValueOnce({
      analyzedCount: 1,
      failedCount: 0,
      skippedCount: 0,
      queuedCount: 0,
    });

    await expect(analyzeRecallItem("entry-1")).resolves.toMatchObject({
      analyzedCount: 1,
    });
    expect(mockedInvoke).toHaveBeenCalledWith("analyze_recall_item", {
      itemId: "entry-1",
    });
  });
});

describe("推荐 V3 命令", () => {
  it("读取固定批次并只传类型化负反馈原因", async () => {
    mockedInvoke
      .mockResolvedValueOnce({
        generationId: "generation-1",
        algorithmVersion: "recall-v3-local-learning",
        limitedByCooldown: false,
        items: [],
      })
      .mockResolvedValueOnce({
        eventId: "feedback-1",
        itemId: "entry-1",
        state: "not_interested",
        deferredUntil: null,
      });

    await getFeed();
    await submitFeedback({
      itemId: "entry-1",
      action: "not_interested",
      reason: "format",
    });

    expect(mockedInvoke.mock.calls).toEqual([
      ["get_feed"],
      ["submit_feedback", {
        input: {
          itemId: "entry-1",
          action: "not_interested",
          reason: "format",
        },
      }],
    ]);
  });

  it("撤销命令只发送反馈事件 ID", async () => {
    mockedInvoke.mockResolvedValueOnce({
      eventId: "feedback-1",
      itemId: "entry-1",
      state: "pending",
      deferredUntil: null,
    });

    await undoFeedback({ eventId: "feedback-1" });

    expect(mockedInvoke).toHaveBeenCalledWith("undo_feedback", {
      input: { eventId: "feedback-1" },
    });
  });
});

describe("今日拾回命令", () => {
  it("把打开和可见条目发到明确的批次，换批使用单独命令", async () => {
    mockedOpenUrl.mockResolvedValue();
    mockedInvoke.mockResolvedValue(undefined);
    await openRecallItem("entry-1", "https://www.bilibili.com/video/BV1Test", "batch-earlier");
    await recordFeedVisibility("batch-current", ["entry-1", "entry-2"]);
    await rotateFeed();
    expect(mockedInvoke.mock.calls).toEqual([
      ["record_item_open", { itemId: "entry-1", generationId: "batch-earlier" }],
      ["record_feed_visibility", { generationId: "batch-current", itemIds: ["entry-1", "entry-2"] }],
      ["rotate_feed"],
    ]);
  });

  it("推荐延后反馈携带本批次和用户选定的天数", async () => {
    mockedInvoke.mockResolvedValue({ eventId: "feedback-1" });
    await submitFeedback({ itemId: "entry-1", action: "later", generationId: "batch-current", deferDays: 7 });
    expect(mockedInvoke.mock.calls).toEqual([
      ["submit_feedback", { input: { itemId: "entry-1", action: "later", generationId: "batch-current", deferDays: 7 } }],
    ]);
  });
});

describe("收藏库命令", () => {
  it("传递联合筛选和分页游标，不读取推荐批次", async () => {
    const folder = { platform: "bilibili", sourceType: "favourite", remoteSourceId: "1" } as const;
    const input = {
      query: "SQLite 量化",
      platform: "bilibili",
      folder,
      status: "deferred",
      savedWithinDays: 30,
      cursor: { savedAt: "2026-12-01T00:00:00+00:00", itemId: "entry-1" },
    } as const;
    const page = { items: [], nextCursor: null };
    mockedInvoke.mockResolvedValueOnce([{ key: folder, name: "技术" }]).mockResolvedValueOnce(page);
    await expect(listLibraryFolders()).resolves.toEqual([{ key: folder, name: "技术" }]);
    await expect(searchLibrary(input)).resolves.toEqual(page);
    expect(mockedInvoke.mock.calls).toEqual([["list_library_folders"], ["search_library", { input }]]);
  });

  it("只在浏览器接收请求后记录收藏库来源", async () => {
    const url = "https://www.bilibili.com/video/BV1Test";
    mockedOpenUrl.mockRejectedValueOnce(new Error("open failed")).mockResolvedValueOnce();
    await expect(openLibraryItem("item-1", url)).rejects.toMatchObject({ code: "external_open_failed" });
    expect(mockedInvoke).not.toHaveBeenCalled();
    await expect(openLibraryItem("item-1", url)).resolves.toEqual({ recorded: true });
    expect(mockedInvoke.mock.calls).toEqual([["record_library_item_open", { itemId: "item-1" }]]);
  });
});

describe("平台同步记录命令", () => {
  it("读取独立结果及最近完整同步时间", async () => {
    const statuses = [
      {
        platform: "bilibili",
        status: "partial",
        importedCount: 2,
        sourceCount: 1,
        warningCount: 1,
        errorCode: "incomplete_snapshot",
        finishedAt: "2026-12-03T03:00:00Z",
        lastSuccessAt: "2026-12-02T03:00:00Z",
      },
      {
        platform: "zhihu",
        status: "failed",
        importedCount: 0,
        sourceCount: 0,
        warningCount: 0,
        errorCode: "rate_limited",
        finishedAt: "2026-12-03T03:01:00Z",
        lastSuccessAt: null,
      },
    ];
    mockedInvoke.mockResolvedValueOnce(statuses);
    await expect(getSyncStatuses()).resolves.toEqual(statuses);
    expect(mockedInvoke.mock.calls).toEqual([["get_sync_statuses"]]);
  });
});

describe("小红书同步命令", () => {
  it("显式区分前台手动读取与后台自动同步", async () => {
    mockedInvoke
      .mockResolvedValueOnce({ importedCount: 73, sourceCount: 1, warningCount: 0 })
      .mockResolvedValueOnce({ importedCount: 73, sourceCount: 1, warningCount: 0 });

    await syncXiaohongshuLibrary();
    await syncXiaohongshuLibrary(true);

    expect(mockedInvoke.mock.calls).toEqual([
      ["sync_xiaohongshu_library", { background: false }],
      ["sync_xiaohongshu_library", { background: true }],
    ]);
  });
});

describe("持久化后台整理命令", () => {
  it("只传当前动态 ID，并读取脱敏进度与卡片更新", async () => {
    const status = {
      totalCount: 1200,
      completedCount: 12,
      remainingCount: 1188,
      queuedCount: 1188,
      runningCount: 0,
      failedCount: 0,
    };
    mockedInvoke
      .mockResolvedValueOnce(status)
      .mockResolvedValueOnce(status)
      .mockResolvedValueOnce([
        {
          itemId: "entry-1",
          summary: "已完成摘要",
          tags: ["王者荣耀"],
          analysisQuality: "limited",
        },
      ]);

    await prioritizeAnalysisItems(["entry-1", "entry-2"]);
    await getAnalysisQueueStatus();
    await getAnalysisCardUpdates(["entry-1", "entry-2"]);

    expect(mockedInvoke.mock.calls).toEqual([
      ["prioritize_analysis_items", { itemIds: ["entry-1", "entry-2"] }],
      ["get_analysis_queue_status"],
      ["get_analysis_card_updates", { itemIds: ["entry-1", "entry-2"] }],
    ]);
  });
});

describe("normalizeCommandError", () => {
  it("保留后端提供的安全错误字段", () => {
    const error = normalizeCommandError({
      code: "invalid_transition",
      message: "当前内容已经处理完成",
      details: null,
      operationId: "op-123",
    });

    expect(error).toBeInstanceOf(AppCommandError);
    expect(error.code).toBe("invalid_transition");
    expect(error.operationId).toBe("op-123");
  });

  it("把未知值转换为统一错误", () => {
    const error = normalizeCommandError("broken");

    expect(error.code).toBe("unexpected_error");
    expect(error.message).toBe("应用遇到了未知错误，请稍后重试");
  });

  it("不向界面泄露底层异常正文", () => {
    const error = normalizeCommandError(
      new Error("Cannot read properties of undefined (reading 'invoke')"),
    );

    expect(error.message).toBe("应用遇到了未知错误，请稍后重试");
    expect(error.message).not.toContain("invoke");
  });
});

describe("openContentUrl", () => {
  it("通过官方 opener 插件打开合法平台内容链接", async () => {
    mockedOpenUrl.mockResolvedValue();

    await openContentUrl("https://www.bilibili.com/video/BV1Test");
    await openContentUrl("https://www.zhihu.com/question/1/answer/2");

    expect(mockedOpenUrl).toHaveBeenNthCalledWith(
      1,
      "https://www.bilibili.com/video/BV1Test",
    );
    expect(mockedOpenUrl).toHaveBeenNthCalledWith(
      2,
      "https://www.zhihu.com/question/1/answer/2",
    );
  });

  it("拒绝非接入平台、伪造子域或非 HTTPS 链接", async () => {
    await expect(openContentUrl("https://example.com/video/BV1Test")).rejects.toMatchObject({
      code: "invalid_external_url",
    });
    await expect(openContentUrl("https://www.zhihu.com.evil.test/question/1")).rejects.toMatchObject({
      code: "invalid_external_url",
    });
    await expect(openContentUrl("http://www.bilibili.com/video/BV1Test")).rejects.toMatchObject({
      code: "invalid_external_url",
    });
    expect(mockedOpenUrl).not.toHaveBeenCalled();
  });

  it("把系统打开失败转换成可读错误", async () => {
    mockedOpenUrl.mockRejectedValue(new Error("system failure"));

    await expect(
      openContentUrl("https://www.bilibili.com/video/BV1Test"),
    ).rejects.toMatchObject({
      code: "external_open_failed",
      message: "无法使用系统浏览器打开内容",
    });
  });
});

describe("openRecallItem", () => {
  it("系统接收打开请求后才记录本地打开事件", async () => {
    mockedOpenUrl.mockResolvedValue();
    mockedInvoke.mockResolvedValue(undefined);

    await expect(
      openRecallItem(
        "entry-watch-later",
        "https://www.bilibili.com/video/BV1Test",
      ),
    ).resolves.toEqual({ recorded: true });

    expect(mockedOpenUrl.mock.invocationCallOrder[0]).toBeLessThan(
      mockedInvoke.mock.invocationCallOrder[0],
    );
    expect(mockedInvoke).toHaveBeenCalledWith("record_item_open", {
      itemId: "entry-watch-later",
    });
  });

  it("系统打开失败时不记录打开事件", async () => {
    mockedOpenUrl.mockRejectedValue(new Error("system failure"));

    await expect(
      openRecallItem(
        "entry-watch-later",
        "https://www.bilibili.com/video/BV1Test",
      ),
    ).rejects.toMatchObject({ code: "external_open_failed" });
    expect(mockedInvoke).not.toHaveBeenCalled();
  });

  it("视频已打开但记录失败时返回可区分结果", async () => {
    mockedOpenUrl.mockResolvedValue();
    mockedInvoke.mockRejectedValue({
      code: "storage_error",
      message: "数据库操作失败",
      operationId: "op-123",
    });

    await expect(
      openRecallItem(
        "entry-watch-later",
        "https://www.bilibili.com/video/BV1Test",
      ),
    ).resolves.toEqual({ recorded: false });
  });
});

describe("B 站登录与同步命令", () => {
  it("使用固定命令名调用后端且不传递凭据", async () => {
    mockedInvoke
      .mockResolvedValueOnce({ connected: false, userId: null, displayName: null })
      .mockResolvedValueOnce({ qrUrl: "https://account.bilibili.com/scan", expiresAt: "2026-07-22T10:03:00Z" })
      .mockResolvedValueOnce({ state: "waiting_for_scan", auth: null })
      .mockResolvedValueOnce({ importedCount: 12, sourceCount: 3, warningCount: 0, syncedAt: "2026-07-22T10:04:00Z" });

    await getBilibiliAuthStatus();
    await startBilibiliQrLogin();
    await pollBilibiliQrLogin();
    await syncBilibiliLibrary();

    expect(mockedInvoke.mock.calls).toEqual([
      ["get_bilibili_auth_status"],
      ["start_bilibili_qr_login"],
      ["poll_bilibili_qr_login"],
      ["sync_bilibili_library"],
    ]);
  });

  it("把同步错误转换成统一的安全错误", async () => {
    mockedInvoke.mockRejectedValue({
      code: "network_error",
      message: "无法连接 B 站，请检查网络后重试",
      operationId: "op-sync",
    });

    await expect(syncBilibiliLibrary()).rejects.toMatchObject({
      code: "network_error",
      operationId: "op-sync",
    });
  });
});
