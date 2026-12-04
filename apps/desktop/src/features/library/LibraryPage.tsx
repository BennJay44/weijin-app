import { useEffect, useRef, useState } from "react";
import { getRecallDetail, listLibraryFolders, openLibraryItem, searchLibrary } from "../../shared/commands/client";
import type {
  ContentPlatform, FeedbackAction, LibraryCursor, LibraryFolderView, LibraryItemView,
  LibraryPageView, LibraryStatusFilter, NegativeFeedbackReason, RecallDetailView,
} from "../../shared/commands/contracts";
import { RecallCard } from "../feed/RecallCard";
import { RecallDetailPanel } from "../feed/RecallDetailPanel";

const platforms: Record<ContentPlatform, string> = {
  bilibili: "B 站",
  zhihu: "知乎",
  douyin: "抖音",
  xiaohongshu: "小红书",
};

const statuses: Record<LibraryStatusFilter, string> = {
  pending: "待回看",
  deferred: "已延后",
  mastered: "已掌握",
  outdated: "已过时",
  not_interested: "不感兴趣",
  unavailable: "来源暂不可用",
};

const savedDate = new Intl.DateTimeFormat("zh-CN", { dateStyle: "medium" });

function folderId(folder: LibraryFolderView): string {
  return JSON.stringify(folder.key);
}

function toCard(item: LibraryItemView) {
  const deferred = item.state === "pending" && item.deferredUntil && Date.parse(item.deferredUntil) > Date.now();
  const status = deferred ? "deferred" : item.state;
  const unavailable = item.unavailable ? ` · ${statuses.unavailable}` : "";
  const date = savedDate.format(new Date(item.savedAt));
  return { ...item, reason: `${statuses[status]}${unavailable} · ${date}` };
}

type LibraryPageProps = {
  revision: number;
  demo: boolean;
  submitting: boolean;
  onFeedback: (itemId: string, action: FeedbackAction, reason?: NegativeFeedbackReason, deferDays?: number) => void;
};

export function LibraryPage({ revision, demo, submitting, onFeedback }: LibraryPageProps) {
  const [draft, setDraft] = useState("");
  const [query, setQuery] = useState("");
  const [platform, setPlatform] = useState<ContentPlatform | "">("");
  const [folder, setFolder] = useState("");
  const [status, setStatus] = useState<LibraryStatusFilter | "">("");
  const [days, setDays] = useState("");
  const [cursors, setCursors] = useState<LibraryCursor[]>([]);
  const [refresh, setRefresh] = useState(0);
  const [folders, setFolders] = useState<LibraryFolderView[]>([]);
  const [folderError, setFolderError] = useState(false);
  const [result, setResult] = useState<LibraryPageView>({ items: [], nextCursor: null });
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [detail, setDetail] = useState<RecallDetailView | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [openError, setOpenError] = useState<string | null>(null);
  const resultsList = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (draft.trim() === query) return;
    const delay = window.setTimeout(() => {
      setCursors([]);
      setQuery(draft.trim());
    }, 220);
    return () => window.clearTimeout(delay);
  }, [draft, query]);

  useEffect(() => {
    let active = true;
    void listLibraryFolders()
      .then((value) => {
        if (!active) return;
        setFolders(value);
        setFolder((current) => value.some((candidate) => folderId(candidate) === current) ? current : "");
        setFolderError(false);
      })
      .catch(() => { if (active) setFolderError(true); });
    return () => { active = false; };
  }, [refresh, revision]);

  const selectedFolder = folders.find((candidate) => folderId(candidate) === folder)?.key;
  const cursor = cursors.at(-1);
  useEffect(() => {
    if (resultsList.current) resultsList.current.scrollTop = 0;
  }, [cursor, days, folder, platform, query, status]);

  useEffect(() => {
    let active = true;
    setLoading(true);
    setError(null);
    void searchLibrary({
      query,
      platform: platform || undefined,
      folder: selectedFolder,
      status: status || undefined,
      savedWithinDays: days ? Number(days) : undefined,
      cursor,
    }).then((value) => {
      if (!active) return;
      if (value.items.length === 0 && cursor) {
        setCursors((current) => current.slice(0, -1));
        return;
      }
      setResult(value);
      setSelectedId((current) =>
        current && value.items.some((item) => item.id === current) ? current : value.items[0]?.id ?? null,
      );
    }).catch((failure) => {
      if (!active) return;
      setResult({ items: [], nextCursor: null });
      setSelectedId(null);
      setError(failure instanceof Error ? failure.message : "收藏库读取失败");
    }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [cursor, days, platform, query, refresh, revision, selectedFolder, status]);

  useEffect(() => {
    let active = true;
    setDetail(null);
    setDetailError(null);
    setOpenError(null);
    if (!selectedId) {
      setDetailLoading(false);
      return;
    }
    setDetailLoading(true);
    void getRecallDetail(selectedId)
      .then((value) => { if (active) setDetail(value); })
      .catch((failure) => {
        if (active) setDetailError(failure instanceof Error ? failure.message : "收藏详情读取失败");
      })
      .finally(() => { if (active) setDetailLoading(false); });
    return () => { active = false; };
  }, [refresh, revision, selectedId]);

  async function openItem(id: string, contentUrl: string) {
    setOpenError(null);
    try {
      if (!(await openLibraryItem(id, contentUrl)).recorded) {
        setOpenError("内容已打开，但本地打开记录保存失败");
      }
    } catch (failure) {
      setOpenError(failure instanceof Error ? failure.message : "无法打开内容");
    }
  }

  const selected = result.items.find((item) => item.id === selectedId);
  const card = selected ? toCard(selected) : null;
  const filteredFolders = folders.filter((candidate) => !platform || platform === candidate.key.platform);
  const busy = loading || draft.trim() !== query;
  const filtersActive = Boolean(query || platform || folder || status || days);

  return (
    <section className="recall-workspace" aria-label="收藏库">
      <aside className="feed-column" aria-label="收藏搜索与结果">
        <div className="library-controls">
          <div className="feed-heading"><h1>收藏库</h1></div>
          <form className="library-search-form" role="search" onSubmit={(event) => {
            event.preventDefault();
            setCursors([]);
            setQuery(draft.trim());
            setRefresh((value) => value + 1);
          }}>
            <input aria-label="搜索收藏" maxLength={200} onChange={(event) => setDraft(event.target.value)}
              placeholder="搜索标题、作者、标签或摘要" type="search" value={draft} />
            <button className="secondary-button" type="submit">搜索</button>
          </form>
          <div className="library-filters">
            <label><span>平台</span><select value={platform} onChange={(event) => {
              setPlatform(event.target.value as ContentPlatform | "");
              setFolder("");
              setCursors([]);
            }}>
              <option value="">全部平台</option>
              {Object.entries(platforms).map(([id, label]) => <option key={id} value={id}>{label}</option>)}
            </select></label>
            <label><span>收藏夹</span><select value={folder} onChange={(event) => {
              setFolder(event.target.value);
              setCursors([]);
            }}>
              <option value="">全部收藏夹</option>
              {filteredFolders.map((candidate) => <option key={folderId(candidate)} value={folderId(candidate)}>
                {platform ? candidate.name : `${platforms[candidate.key.platform]} · ${candidate.name}`}
              </option>)}
            </select></label>
            <label><span>状态</span><select value={status} onChange={(event) => {
              setStatus(event.target.value as LibraryStatusFilter | "");
              setCursors([]);
            }}>
              <option value="">全部状态</option>
              {Object.entries(statuses).map(([id, label]) => <option key={id} value={id}>{label}</option>)}
            </select></label>
            <label><span>收藏时间</span><select value={days} onChange={(event) => {
              setDays(event.target.value);
              setCursors([]);
            }}>
              <option value="">不限时间</option>
              <option value="7">最近 7 天</option>
              <option value="30">最近 30 天</option>
              <option value="365">最近一年</option>
            </select></label>
          </div>
          {folderError ? <p className="library-warning" role="status">暂时无法读取收藏夹，仍可搜索。再次搜索会重试。</p> : null}
        </div>

        <div className="feed-list" aria-busy={busy} ref={resultsList}>
          {error ? <p className="library-warning" role="alert">{error}</p> : null}
          {busy && result.items.length === 0 ? <p className="empty-state">正在读取收藏…</p> : null}
          {!busy && !error && result.items.length === 0 ? (
            <div className="empty-state"><h2>{filtersActive ? "没有匹配的收藏" : "收藏库暂无内容"}</h2>
              <p>{filtersActive ? "试试修改关键词或筛选条件。" : "可以在设置中连接平台并同步收藏。"}</p>
            </div>
          ) : null}
          {result.items.map((item) => <RecallCard isSelected={item.id === selectedId} item={toCard(item)}
            key={item.id} onSelect={setSelectedId} />)}
        </div>

        {cursor || result.nextCursor ? (
          <div className="library-pagination">
            <button className="secondary-button" disabled={!cursor || busy} onClick={() => setCursors((current) => current.slice(0, -1))} type="button">上一页</button>
            <span aria-live="polite">第 {cursors.length + 1} 页</span>
            <button className="secondary-button" disabled={!result.nextCursor || busy || Boolean(error)} onClick={() => {
              if (result.nextCursor) setCursors([...cursors, result.nextCursor]);
            }} type="button">下一页</button>
          </div>
        ) : null}
      </aside>

      <div className="detail-column">
        {detailError || openError ? <p className="library-warning" role="alert">{openError ?? detailError}</p> : null}
        <RecallDetailPanel demo={demo} detail={detail?.itemId === selectedId ? detail : null} emptyMessage="选择一条收藏查看详情。"
          isAnalyzing={false} isLoading={detailLoading} isSubmitting={submitting} item={card}
          onFeedback={selected?.state === "pending" ? onFeedback : undefined}
          onOpen={(item) => void openItem(item.id, item.contentUrl)} />
      </div>
    </section>
  );
}
