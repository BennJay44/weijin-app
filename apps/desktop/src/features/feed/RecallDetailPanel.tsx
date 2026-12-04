import { useEffect, useState } from "react";
import type {
  AnalysisSourceKind,
  FeedbackAction,
  NegativeFeedbackReason,
  RecallDetailView,
  ContentCardView,
} from "../../shared/commands/contracts";
import { formatDuration } from "./RecallCard";

type RecallDetailPanelProps = {
  item: ContentCardView | null;
  detail: RecallDetailView | null;
  isLoading: boolean;
  isAnalyzing: boolean;
  isSubmitting: boolean;
  onOpen: (item: ContentCardView) => void;
  emptyMessage?: string;
  demo?: boolean;
  onFeedback?: (
    itemId: string,
    action: FeedbackAction,
    reason?: NegativeFeedbackReason,
    deferDays?: number,
  ) => void;
};

const sourceLabels: Record<AnalysisSourceKind, string> = {
  subtitle: "B 站已有字幕",
  bilibili_ai_subtitle: "B 站站内 AI 字幕",
  bilibili_ai_summary: "B 站站内 AI 总结",
  metadata: "标题、简介与标签",
  fixture: "演示内容",
  pending: "等待分析",
};

const feedbackActions: ReadonlyArray<{ action: FeedbackAction; label: string }> = [
  { action: "mastered", label: "已掌握" },
  { action: "outdated", label: "已过时" },
];

const negativeReasons: ReadonlyArray<{
  reason: NegativeFeedbackReason;
  label: string;
}> = [
  { reason: "item_only", label: "只是不想看这条" },
  { reason: "topic", label: "不喜欢这个主题" },
  { reason: "format", label: "不喜欢这种形式" },
  { reason: "creator", label: "不喜欢这个作者" },
];

export function RecallDetailPanel({
  item,
  detail,
  isLoading,
  isAnalyzing,
  isSubmitting,
  onOpen,
  onFeedback,
  emptyMessage,
  demo = false,
}: RecallDetailPanelProps) {
  const [showNegativeReasons, setShowNegativeReasons] = useState(false);
  const [showDeferChoices, setShowDeferChoices] = useState(false);

  useEffect(() => {
    setShowNegativeReasons(false);
    setShowDeferChoices(false);
  }, [item?.id]);

  if (!item) {
    return <div className="detail-empty"><span aria-hidden="true">○</span>{emptyMessage ? (
      <p>{emptyMessage}</p>
    ) : (
      <><h2>从一条未尽开始</h2><p>选择左侧内容，重新接上当时的兴趣。</p></>
    )}</div>;
  }

  const sourceKind = detail?.sourceKind ?? "pending";
  const metadataOnly = sourceKind === "metadata"
    || (sourceKind === "pending" && item.platform !== "bilibili");
  const example = demo || sourceKind === "fixture";
  const overview = metadataOnly ? item.summary : detail?.overview ?? item.summary;
  const platformLabel = {
    bilibili: "B 站",
    zhihu: "知乎",
    douyin: "抖音",
    xiaohongshu: "小红书",
  }[item.platform];

  return (
    <article className="detail-panel" aria-busy={isLoading || isAnalyzing}>
      <div className="detail-cover">
        <div className="detail-cover-fallback">{item.tags[0] ?? "未尽"}</div>
        {item.coverUrl ? (
          <img
            alt={`${item.title}的内容封面`}
            onError={(event) => { event.currentTarget.hidden = true; }}
            src={item.coverUrl.replace(/^http:/, "https:")}
          />
        ) : null}
        <span>{item.durationSeconds > 0 ? formatDuration(item.durationSeconds) : platformLabel}</span>
      </div>

      <div className="detail-body">
        {isAnalyzing ? (
          <div className="detail-analysis-status">
            <span />
            {item.platform === "bilibili"
              ? "正在获取可用字幕并生成完整整理…"
              : "正在根据平台提供的标题与简介整理内容线索…"}
          </div>
        ) : null}
        <div className="detail-kicker">
          <span>{item.reason}</span>
          <em className={detail?.analysisQuality === "limited" ? "limited" : ""}>
            {sourceLabels[sourceKind]}
          </em>
        </div>
        <h1>{item.title}</h1>
        <p className="detail-creator">{platformLabel} · {item.creator}</p>

        <div className="detail-actions">
          {!example ? (
            <button className="watch-button" onClick={() => onOpen(item)} type="button">
              <span>↗</span> 查看原内容
            </button>
          ) : null}
          {onFeedback ? <div className="detail-feedback" aria-label="处理这条内容">
            <button aria-expanded={showDeferChoices} disabled={isSubmitting} onClick={() => {
              setShowNegativeReasons(false);
              setShowDeferChoices((current) => !current);
            }} type="button">以后再看</button>
            {feedbackActions.map(({ action, label }) => (
              <button
                disabled={isSubmitting}
                key={action}
                onClick={() => onFeedback(item.id, action)}
                type="button"
              >{label}</button>
            ))}
            <button
              aria-expanded={showNegativeReasons}
              disabled={isSubmitting}
              onClick={() => {
                setShowDeferChoices(false);
                setShowNegativeReasons((current) => !current);
              }}
              type="button"
            >
              不感兴趣
            </button>
          </div> : null}
        </div>
        {showDeferChoices && onFeedback ? (
          <div className="negative-reasons" role="group" aria-label="选择延后时间">
            <span>什么时候再看？</span>
            {[1, 3, 7].map((days) => (
              <button disabled={isSubmitting} key={days} onClick={() => {
                setShowDeferChoices(false);
                onFeedback(item.id, "later", undefined, days);
              }} type="button">{days} 天后</button>
            ))}
          </div>
        ) : null}

        {showNegativeReasons && onFeedback ? (
          <div className="negative-reasons" aria-label="选择不感兴趣的原因">
            <span>减少哪一类推荐？</span>
            {negativeReasons.map(({ reason, label }) => (
              <button
                disabled={isSubmitting}
                key={reason}
                onClick={() => onFeedback(item.id, "not_interested", reason)}
                type="button"
              >
                {label}
              </button>
            ))}
          </div>
        ) : null}

        <section className="summary-section">
          <div className="section-heading"><span>01</span><h2>{metadataOnly ? "内容线索" : "内容概览"}</h2></div>
          <p>{isLoading ? "正在读取本地整理…" : overview ?? "暂无可用整理。"}</p>
          {metadataOnly ? <p className="detail-placeholder">可用来源只有平台元数据，内容线索仅供判断是否打开原文。</p> : null}
        </section>

        {!metadataOnly && !example ? (
          <>
        <section className="summary-section">
          <div className="section-heading"><span>02</span><h2>关键要点</h2></div>
          {detail?.keyPoints.length ? (
            <ol className="key-points">
              {detail.keyPoints.map((point, index) => (
                <li key={`${index}-${point}`}><span>{String(index + 1).padStart(2, "0")}</span><p>{point}</p></li>
              ))}
            </ol>
          ) : <p className="detail-placeholder">{isAnalyzing ? (item.platform === "bilibili" ? "正在从字幕中提取关键要点…" : "正在从内容信息中提取关键要点…") : "正在等待完整整理。"}</p>}
        </section>

        <section className="worth-section">
          <div><span>✦</span><h2>为什么现在值得看</h2></div>
          <p>{detail?.worthWatching ?? (isAnalyzing ? "正在判断内容价值和适合的使用场景…" : "正在等待完整整理。")}</p>
        </section>

          </>
        ) : null}

        <div className="detail-tags">
          {item.tags.map((tag) => <span key={tag}>#{tag}</span>)}
        </div>
      </div>
    </article>
  );
}
