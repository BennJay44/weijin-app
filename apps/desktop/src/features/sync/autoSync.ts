export const AUTO_SYNC_INTERVAL_MS = 6 * 60 * 60 * 1_000;

export type AutoSyncSource = {
  connected: boolean;
  sync: () => Promise<void>;
};

export function isAutoSyncDue(
  lastSyncedAt: number | null,
  now: number,
  intervalMs = AUTO_SYNC_INTERVAL_MS,
): boolean {
  return lastSyncedAt === null || now - lastSyncedAt >= intervalMs;
}

export async function syncConnectedSources(sources: AutoSyncSource[]): Promise<void> {
  for (const source of sources) {
    if (source.connected) {
      try {
        await source.sync();
      } catch {
        // 每个平台独立失败；继续尝试下一项，具体错误由平台同步函数展示。
      }
    }
  }
}
