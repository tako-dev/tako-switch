import type { UiPatchProgressEvent } from "./api";

/**
 * Pure progress reducer for the `ui-patch-progress` event stream.
 *
 * - Terminal events (`done` / `error`) always jump to 100% so the progress card can never
 *   stall forever at an intermediate milestone (e.g. auto-sync start 18% -> visual 40%).
 * - Non-terminal events within the same run (`scope` + `action`) never move backwards.
 * - A new run (different scope/action, e.g. background auto-sync interrupting a manual run)
 *   starts from its own reported percent.
 */
export function applyUiPatchProgressEvent(
  prev: UiPatchProgressEvent | null,
  incoming: UiPatchProgressEvent,
): { progress: UiPatchProgressEvent; floor: number } {
  const sameRun = Boolean(
    prev &&
      prev.stage !== "done" &&
      prev.stage !== "error" &&
      prev.scope === incoming.scope &&
      prev.action === incoming.action,
  );
  const terminal = incoming.stage === "done" || incoming.stage === "error";
  const percent = terminal
    ? 100
    : sameRun
      ? Math.max(prev!.percent, incoming.percent)
      : incoming.percent;
  return {
    progress: { ...incoming, percent },
    floor: incoming.percent,
  };
}

/**
 * Smoothly advance the visual progress between Rust milestones.
 *
 * First climbs to `floor + 22` (capped at 94) so quick phases feel responsive, then creeps
 * slowly toward 92% so long ASAR repack / codesign phases never look permanently frozen at
 * the first milestone (the reported "stuck at 40%" symptom).
 */
export function advanceUiPatchProgress(
  prev: UiPatchProgressEvent | null,
  floor: number,
  tick: number,
): UiPatchProgressEvent | null {
  if (!prev || prev.stage === "done" || prev.stage === "error") {
    return prev;
  }
  const ceiling = Math.min(94, floor + 22);
  if (prev.percent < ceiling) {
    const step = prev.percent < ceiling - 8 ? 2 : 1;
    return { ...prev, percent: Math.min(ceiling, prev.percent + step) };
  }
  if (tick % 12 === 0 && prev.percent < 92) {
    return { ...prev, percent: prev.percent + 1 };
  }
  return prev;
}

export interface UiPatchFailureLike {
  appId: string;
  message: string;
}

export function formatUiPatchFailureNote(
  failures: UiPatchFailureLike[],
  displayNames: Record<string, string>,
): string {
  const detail = failures
    .map((item) => `${displayNames[item.appId] ?? item.appId}：${item.message}`)
    .join("；");
  return `自动更新汉化未完成（${detail}）`;
}
