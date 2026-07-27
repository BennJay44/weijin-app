import { describe, expect, it, vi } from "vitest";
import {
  AUTO_SYNC_INTERVAL_MS,
  isAutoSyncDue,
  syncConnectedSources,
} from "./autoSync";

describe("auto sync", () => {
  it("runs connected sources sequentially and skips disconnected ones", async () => {
    const order: string[] = [];
    const first = vi.fn(async () => {
      order.push("first:start");
      await Promise.resolve();
      order.push("first:end");
    });
    const skipped = vi.fn(async () => {
      order.push("skipped");
    });
    const second = vi.fn(async () => {
      order.push("second");
    });

    await syncConnectedSources([
      { connected: true, sync: first },
      { connected: false, sync: skipped },
      { connected: true, sync: second },
    ]);

    expect(order).toEqual(["first:start", "first:end", "second"]);
    expect(skipped).not.toHaveBeenCalled();
  });

  it("becomes due only after the six hour interval", () => {
    const now = 1_000_000;
    expect(isAutoSyncDue(null, now)).toBe(true);
    expect(isAutoSyncDue(now, now + AUTO_SYNC_INTERVAL_MS - 1)).toBe(false);
    expect(isAutoSyncDue(now, now + AUTO_SYNC_INTERVAL_MS)).toBe(true);
  });

  it("continues with later sources when one sync fails", async () => {
    const later = vi.fn(async () => undefined);

    await syncConnectedSources([
      { connected: true, sync: async () => Promise.reject(new Error("failed")) },
      { connected: true, sync: later },
    ]);

    expect(later).toHaveBeenCalledOnce();
  });
});
