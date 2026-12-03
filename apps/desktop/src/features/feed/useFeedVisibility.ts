import { useEffect, useRef, type RefObject } from "react";
import { recordFeedVisibility } from "../../shared/commands/client";

type VisibilityCache = { generationId: string; reported: Set<string> };

export function useFeedVisibility(
  rootRef: RefObject<HTMLDivElement | null>,
  generationId: string | null,
  itemIdsKey: string,
) {
  const cache = useRef<VisibilityCache | null>(null);

  useEffect(() => {
    const root = rootRef.current;
    if (!root || !generationId || !itemIdsKey || typeof IntersectionObserver === "undefined") return;
    if (cache.current?.generationId !== generationId) {
      cache.current = { generationId, reported: new Set() };
    }
    const batchId = generationId;
    const { reported } = cache.current;
    const timers = new Map<number, string[]>();
    let active = true;

    function report(ids: string[], retry = true) {
      void recordFeedVisibility(batchId, ids).catch(() => {
        if (active && retry) {
          const timer = window.setTimeout(() => {
            timers.delete(timer);
            report(ids, false);
          }, 1000);
          timers.set(timer, ids);
        } else {
          for (const id of ids) reported.delete(id);
        }
      });
    }

    const observer = new IntersectionObserver((entries) => {
      if (!active || document.visibilityState !== "visible") return;
      const ids: string[] = [];
      for (const entry of entries) {
        const itemId = entry.target.getAttribute("data-recall-item-id");
        if (itemId && entry.isIntersecting && entry.intersectionRatio >= 0.5 && !reported.has(itemId)) {
          reported.add(itemId);
          ids.push(itemId);
        }
      }
      if (ids.length > 0) report(ids);
    }, { root, threshold: 0.5 });

    function observeCards() {
      observer.disconnect();
      if (document.visibilityState === "visible") {
        root?.querySelectorAll("[data-recall-item-id]").forEach((card) => observer.observe(card));
      }
    }

    observeCards();
    document.addEventListener("visibilitychange", observeCards);
    return () => {
      active = false;
      observer.disconnect();
      document.removeEventListener("visibilitychange", observeCards);
      for (const [timer, ids] of timers) {
        window.clearTimeout(timer);
        for (const id of ids) reported.delete(id);
      }
    };
  }, [rootRef, generationId, itemIdsKey]);
}
