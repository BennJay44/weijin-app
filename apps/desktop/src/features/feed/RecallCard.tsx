import type { ContentCardView } from "../../shared/commands/contracts";

type RecallCardProps = {
  item: ContentCardView;
  isSelected: boolean;
  openedInBatch?: boolean;
  onSelect: (itemId: string) => void;
};

export function formatDuration(seconds: number): string {
  const minutes = Math.floor(seconds / 60);
  const remainingSeconds = seconds % 60;
  return `${minutes}:${remainingSeconds.toString().padStart(2, "0")}`;
}

export function RecallCard({ item, isSelected, openedInBatch, onSelect }: RecallCardProps) {
  const progress = Math.round(item.progressRatio * 100);
  const platformLabel = {
    bilibili: "B 站",
    zhihu: "知乎",
    douyin: "抖音",
    xiaohongshu: "小红书",
  }[item.platform];

  return (
    <article className={`recall-list-item${isSelected ? " selected" : ""}`} data-recall-item-id={item.id}>
      <button
        aria-pressed={isSelected}
        className="recall-select"
        onClick={() => onSelect(item.id)}
        type="button"
      >
        <div className="list-cover" aria-hidden="true">
          <span className="cover-fallback">{item.tags[0]?.slice(0, 4) ?? "未尽"}</span>
          {item.coverUrl ? (
            <img
              alt=""
              loading="lazy"
              onError={(event) => { event.currentTarget.hidden = true; }}
              src={item.coverUrl.replace(/^http:/, "https:")}
            />
          ) : null}
          <small>{item.durationSeconds > 0 ? formatDuration(item.durationSeconds) : platformLabel}</small>
          {progress > 0 ? <span className="cover-progress" style={{ width: `${progress}%` }} /> : null}
        </div>
        <div className="list-copy">
          <div className="list-reason"><span />{item.reason}</div>
          <h2>{item.title}</h2>
          <p className="list-meta">{platformLabel} · {item.creator}{progress > 0 ? ` · 已看 ${progress}%` : ""}{openedInBatch ? " · 本批已打开" : ""}</p>
          <p className="list-summary">{item.summary ?? "等待整理"}</p>
          <div className="list-tags">
            {item.tags.slice(0, 3).map((tag) => <span key={tag}>{tag}</span>)}
            {item.analysisQuality === "limited" ? <em>内容线索</em> : null}
          </div>
        </div>
      </button>
    </article>
  );
}
