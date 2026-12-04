import { useState } from "react";
import { exportBookmarkFile, exportLocalBackup, previewLocalBackup, restoreLocalBackup } from "../../shared/commands/client";
import type { BackupPreview, RestoreTarget } from "../../shared/commands/contracts";

const backupDate = new Intl.DateTimeFormat("zh-CN", { dateStyle: "medium", timeStyle: "short" });

type BackupPanelProps = {
  onLibraryRestored: () => Promise<void>;
};

export function BackupPanel({ onLibraryRestored }: BackupPanelProps) {
  const [preview, setPreview] = useState<BackupPreview | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function run(label: string, operation: () => Promise<void>) {
    setBusy(label);
    setStatus(null);
    setError(null);
    try {
      await operation();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "备份操作失败，请重试");
    } finally {
      setBusy(null);
    }
  }

  async function exportData(kind: "bookmarks" | "backup") {
    await run("正在导出…", async () => {
      const result = await (kind === "bookmarks" ? exportBookmarkFile() : exportLocalBackup());
      if (result) setStatus(`已保存 ${result.fileName}，共 ${result.items} 条收藏。`);
    });
  }

  async function selectBackup() {
    setPreview(null);
    await run("正在检查备份…", async () => {
      setPreview(await previewLocalBackup());
    });
  }

  async function restore(target: RestoreTarget) {
    if (!preview) return;
    await run("正在恢复…", async () => {
      const result = await restoreLocalBackup(preview.token, target);
      if (!result) return;
      setPreview(null);
      if (target === "current_library") await onLibraryRestored();
      setStatus(result.fileName
        ? `已保存独立数据库 ${result.fileName}，共 ${result.items} 条收藏。`
        : `已恢复 ${result.items} 条收藏，AI 整理已暂停。`);
    });
  }

  return (
    <section aria-labelledby="backup-title" className="settings-section">
      <div className="settings-section-heading">
        <div><h2 id="backup-title">数据与备份</h2><p>导出浏览器书签，或在本机备份和恢复收藏。</p></div>
      </div>
      <div className="settings-card backup-card" aria-busy={busy !== null}>
        <div className="settings-actions">
          <button className="secondary-button" disabled={busy !== null} onClick={() => void exportData("bookmarks")} type="button">
            导出 HTML 书签
          </button>
          <button className="secondary-button" disabled={busy !== null} onClick={() => void exportData("backup")} type="button">
            创建本地备份
          </button>
          <button className="secondary-button" disabled={busy !== null} onClick={() => void selectBackup()} type="button">
            选择备份
          </button>
        </div>
        <p>备份包含收藏、来源归属、反馈和可信整理结果。文件未加密，平台登录、AI 密钥和封面链接不包含在内。</p>
        {busy || status ? <p role="status">{busy ?? status}</p> : null}
        {error ? <p role="alert">{error}</p> : null}
        {preview ? (
          <div className="backup-preview">
            <h3>已校验 {preview.fileName}</h3>
            <p>版本 {preview.summary.version} · {backupDate.format(new Date(preview.summary.createdAt))}</p>
            <p>{preview.summary.items} 条收藏 · {preview.summary.memberships} 个来源归属 · {preview.summary.feedback} 条反馈 · {preview.summary.analyses} 条整理结果</p>
            <p>{preview.canRestoreHere
              ? "可以恢复到当前空库。恢复后会暂停 AI 整理。"
              : "现用库已有数据，可以将备份保存为独立 SQLite 数据库。"}</p>
            <div className="settings-actions">
              {preview.canRestoreHere ? <button className="primary-button" disabled={busy !== null}
                onClick={() => void restore("current_library")} type="button">恢复到当前空库</button> : null}
              <button className="secondary-button" disabled={busy !== null}
                onClick={() => void restore("separate_database")} type="button">恢复为独立数据库</button>
              <button className="text-button" disabled={busy !== null} onClick={() => setPreview(null)} type="button">关闭预览</button>
            </div>
          </div>
        ) : null}
      </div>
    </section>
  );
}
