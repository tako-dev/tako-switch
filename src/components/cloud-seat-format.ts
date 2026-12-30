import type { CloudSeatsSnapshot } from "../lib/api";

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

export function formatExpiryDate(iso: string | null | undefined): string {
  if (!iso) return "长期有效";
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return iso;
  const d = new Date(ts);
  const yyyy = d.getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  return `${yyyy}-${mm}-${dd}`;
}

export function maskAccountCode(raw: string | null | undefined): string {
  const trimmed = (raw ?? "").trim();
  if (!trimmed) return "U20-••AUTO";
  if (/^U\d+-••/i.test(trimmed)) {
    return trimmed.toUpperCase();
  }
  if (/^U20-/i.test(trimmed)) {
    const tail = trimmed
      .slice(4)
      .replace(/[^A-Za-z0-9]/g, "")
      .slice(-4)
      .toUpperCase()
      .padStart(4, "0");
    return `U20-••${tail}`;
  }
  // Deterministic 16-bit FNV-1a hex suffix so internal slugs (e.g. ultra-own-s2) never leak.
  let hash = 0x811c9dc5;
  for (let i = 0; i < trimmed.length; i += 1) {
    hash ^= trimmed.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  const suffix = ((hash >>> 0) & 0xffff).toString(16).toUpperCase().padStart(4, "0");
  return `U20-••${suffix}`;
}

export function resolveActiveSeatTag(snapshot: CloudSeatsSnapshot): string | null {
  const assigned = snapshot.mySummary?.assignedAccounts ?? [];
  const inUseAcc = assigned.find((a) => a.inUse && a.accountTag);
  if (inUseAcc) return maskAccountCode(inUseAcc.accountTag);
  const activeLease = snapshot.activeLeases[0] ?? null;
  if (!activeLease) return null;
  if (assigned.length === 1 && assigned[0]?.accountTag) {
    return maskAccountCode(assigned[0].accountTag);
  }
  return maskAccountCode(activeLease.accountCode);
}

export function resolvePurchasedSeats(snapshot: CloudSeatsSnapshot): number {
  if (snapshot.mySummary && snapshot.mySummary.totalSeats > 0) {
    return snapshot.mySummary.totalSeats;
  }
  return snapshot.activeSubscriptions.reduce((acc, s) => acc + s.seatsPurchased, 0);
}

/**
 * Defensive commercial scrubber for backend messages/diagnostics:
 * ensures internal codenames, raw account slugs, or legacy jargon never leak into UI.
 */
export function scrubCloudSeatText(text: string): string {
  if (!text) return text;
  return text
    .replace(/车舱/g, "云端节点")
    .replace(/3p\s*白名单/gi, "模型允许列表")
    .replace(/\bultra-own-[a-z0-9_-]+\b/gi, (match) => maskAccountCode(match));
}
