export function clampPct(value: number | null | undefined): number {
  if (value == null || Number.isNaN(value)) return 0;
  return Math.max(0, Math.min(100, value));
}

export function quotaToneClass(pct: number): { bar: string; text: string } {
  if (pct >= 60) return { bar: "bg-[var(--success)]", text: "text-[var(--success)]" };
  if (pct >= 25) return { bar: "bg-[var(--warning)]", text: "text-[var(--warning)]" };
  return { bar: "bg-[var(--danger)]", text: "text-[var(--danger)]" };
}

export function formatResetShort(iso: string | null | undefined): string | null {
  if (!iso) return null;
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return null;
  const diffMin = Math.round((ts - Date.now()) / 60000);
  if (diffMin <= 0) return "即将刷新";
  if (diffMin < 60) return `${diffMin}m 后刷新`;
  const hours = Math.floor(diffMin / 60);
  const mins = diffMin % 60;
  if (hours < 24) return mins > 0 ? `${hours}h${mins}m 后刷新` : `${hours}h 后刷新`;
  const days = Math.floor(hours / 24);
  const remH = hours % 24;
  return remH > 0 ? `${days}d${remH}h 后刷新` : `${days}d 后刷新`;
}

