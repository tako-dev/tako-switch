/**
 * Codex desktop picker folding for the astra / sol / terra / luna series.
 *
 * Default view keeps only the highest version of each series. Older versions
 * stay selectable behind an expand control, and a version the user already
 * picked stays visible so a refresh never hides or rewrites their choice.
 * Version comparison is numeric and prefix-based, so a future 6.4 replaces
 * 6.3 without a hardcoded bump.
 */

export const CODEX_FOLDABLE_SERIES = ["astra", "sol", "terra", "luna"] as const;

export type CodexFoldableSeries = (typeof CODEX_FOLDABLE_SERIES)[number];

export interface CodexSeriesVersion {
  series: CodexFoldableSeries;
  version: number[];
}

export interface CodexSeriesFold {
  /** Latest id of each series present in the catalog, display order. */
  latestIds: string[];
  /** Older generation ids, hidden until the user expands them. */
  foldedIds: string[];
  /** latest id → older ids of the same series, catalog order. */
  olderByLatest: Record<string, string[]>;
}

function stripDatedSnapshot(id: string): string {
  const idx = id.lastIndexOf("-");
  if (idx <= 0) return id;
  const suffix = id.slice(idx + 1);
  if (!/^\d+$/.test(suffix)) return id;
  if (suffix.length === 8) return id.slice(0, idx);
  if (suffix.length === 4) {
    const month = Number(suffix.slice(0, 2));
    const day = Number(suffix.slice(2));
    if (month >= 1 && month <= 12 && day >= 1 && day <= 31) return id.slice(0, idx);
  }
  return id;
}

export function parseCodexSeriesVersion(id: string): CodexSeriesVersion | null {
  const bare = id.trim().toLowerCase().replace(/^models\//, "");
  const base = stripDatedSnapshot(bare);
  if (!base.startsWith("gpt-")) return null;
  const rest = base.slice(4);
  const series = CODEX_FOLDABLE_SERIES.find((name) => rest.endsWith(`-${name}`));
  if (!series) return null;
  const versionText = rest.slice(0, -(series.length + 1));
  if (
    !versionText ||
    versionText.startsWith(".") ||
    versionText.endsWith(".") ||
    versionText.includes("..") ||
    !/^[0-9.]+$/.test(versionText)
  ) {
    return null;
  }
  const version = versionText.split(".").map((part) => Number(part));
  if (version.some((part) => !Number.isInteger(part))) return null;
  return { series, version };
}

function compareVersion(left: number[], right: number[]): number {
  const len = Math.max(left.length, right.length);
  for (let i = 0; i < len; i += 1) {
    const diff = (left[i] ?? 0) - (right[i] ?? 0);
    if (diff !== 0) return diff;
  }
  return left.length - right.length;
}

export function foldCodexSeries(ids: readonly string[]): CodexSeriesFold {
  const best = new Map<CodexFoldableSeries, { id: string; version: number[] }>();
  const ordered: { id: string; parsed: CodexSeriesVersion }[] = [];
  for (const id of ids) {
    const parsed = parseCodexSeriesVersion(id);
    if (!parsed) continue;
    ordered.push({ id, parsed });
    const current = best.get(parsed.series);
    if (!current || compareVersion(parsed.version, current.version) > 0) {
      best.set(parsed.series, { id, version: parsed.version });
    }
  }

  const latestIds = CODEX_FOLDABLE_SERIES.flatMap((series) => {
    const winner = best.get(series);
    return winner ? [winner.id] : [];
  });
  const latestKeys = new Set(latestIds.map((id) => id.toLowerCase()));
  const foldedIds = ordered
    .filter((row) => !latestKeys.has(row.id.toLowerCase()))
    .map((row) => row.id);

  const olderByLatest: Record<string, string[]> = {};
  for (const series of CODEX_FOLDABLE_SERIES) {
    const winner = best.get(series);
    if (!winner) continue;
    olderByLatest[winner.id.toLowerCase()] = ordered
      .filter(
        (row) =>
          row.parsed.series === series && row.id.toLowerCase() !== winner.id.toLowerCase(),
      )
      .map((row) => row.id);
  }

  return { latestIds, foldedIds, olderByLatest };
}

/** Default Codex simple-mode ids: latest of each series, then non-series ids. */
export function collapseCodexSimpleIds(ids: readonly string[]): string[] {
  const fold = foldCodexSeries(ids);
  if (fold.latestIds.length === 0) return [...ids];
  const folded = new Set(fold.foldedIds.map((id) => id.toLowerCase()));
  const seen = new Set<string>();
  const out: string[] = [];
  for (const id of [...fold.latestIds, ...ids]) {
    const key = id.toLowerCase();
    if (folded.has(key) || seen.has(key)) continue;
    seen.add(key);
    out.push(id);
  }
  return out;
}
