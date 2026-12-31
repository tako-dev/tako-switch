import type { AppId } from "./api.ts";
import { collapseCodexSimpleIds } from "./codex-series.ts";

type DesktopClientPresets =
  | Record<string, Record<string, Record<string, unknown>>>
  | null
  | undefined;

type ModelFamily = "gemini" | "claude" | "gpt";

const DESKTOP_APPS: AppId[] = ["antigravity", "claude", "codex", "workbuddy"];

const NOISE_SUBSTRINGS = [
  "image", "video", "audio", "tts", "asr", "transcribe", "diarize", "whisper",
  "speech", "music", "suno", "lyria", "sora", "veo", "flux", "embedding",
  "moderation", "rerank", "systemone",
] as const;

export function isSimpleNoiseModelId(id: string): boolean {
  const lower = id.trim().toLowerCase();
  if (!lower || lower === "hy4flash-free" || lower.startsWith("jev-")) return true;
  return NOISE_SUBSTRINGS.some((token) => lower.includes(token));
}

function familyRank(appId: AppId, id: string): number {
  const lower = id.trim().toLowerCase();
  const family: ModelFamily | null = lower.startsWith("claude-")
    ? "claude"
    : /^(gpt-|o1|o3|o4)/.test(lower)
      ? "gpt"
      : lower.startsWith("gemini-")
        ? "gemini"
        : null;
  const order: ModelFamily[] =
    appId === "claude"
      ? ["claude", "gpt", "gemini"]
      : appId === "codex"
        ? ["gpt", "claude", "gemini"]
        : appId === "workbuddy"
          ? ["gemini", "gpt", "claude"]
          : appId === "antigravity"
            ? ["gemini", "claude"]
            : [];
  const idx = family ? order.indexOf(family) : -1;
  return idx >= 0 ? idx : order.length;
}

function sortByFamily(appId: AppId, ids: readonly string[]): string[] {
  return ids
    .map((id, idx) => ({ id, idx, rank: familyRank(appId, id) }))
    .sort((a, b) => a.rank - b.rank || a.idx - b.idx)
    .map((e) => e.id);
}

function readPresetList(
  slot: Record<string, unknown> | undefined,
  snakeKey: string,
  camelKey: string,
): string[] {
  const raw = slot?.[snakeKey] ?? slot?.[camelKey];
  if (!Array.isArray(raw)) return [];
  const seen = new Set<string>();
  const out: string[] = [];
  for (const item of raw) {
    if (typeof item !== "string") continue;
    const trimmed = item.trim();
    const key = trimmed.toLowerCase();
    if (!trimmed || seen.has(key)) continue;
    seen.add(key);
    out.push(trimmed);
  }
  return out;
}

export const SIMPLE_MODE_MODELS_BY_APP: Partial<Record<AppId, string[]>> = {
  antigravity: [
    "gemini-4-neon", "gemini-4-hydrogen", "gemini-4-carbon", "gemini-helium",
    "gemini-3.8-flash", "claude-opus-5-5", "claude-sonnet-5-5", "gemini-3.1-flash-image",
  ],
  claude: ["claude-opus-5-5", "claude-sonnet-5-5", "claude-fable-5-2", "deepseek-v4.1-flash"],
  codex: collapseCodexSimpleIds([
    "gpt-6.2-sol", "gpt-6.2-astra", "gpt-6.1-sol", "gpt-6.1-terra",
    "gpt-6-sol", "gpt-6-astra", "gpt-6-luna",
    "gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna", "deepseek-v4.1-flash",
  ]),
  workbuddy: [
    "gemini-4-neon", "gemini-4-hydrogen", "gemini-4-carbon", "claude-opus-5-5",
    "claude-sonnet-5-5", "gpt-6.2-sol", "gpt-6.2-astra", "deepseek-v4.1-flash",
  ],
};

const SIMPLE_MODE_ALL_DEFAULT_IDS = new Set(
  Object.values(SIMPLE_MODE_MODELS_BY_APP).flat().map((id) => id.toLowerCase()),
);

export function extractServerSimpleIdsByApp(
  clientPresets: DesktopClientPresets,
): Partial<Record<AppId, string[]>> | null {
  const desktopPresets = clientPresets?.desktop;
  if (!desktopPresets || typeof desktopPresets !== "object") return null;
  const map: Partial<Record<AppId, string[]>> = {};
  for (const appKey of DESKTOP_APPS) {
    const slot = desktopPresets[appKey] as Record<string, unknown> | undefined;
    if (!slot || typeof slot !== "object") continue;
    const seen = new Set<string>();
    const take = (snake: string, camel: string) =>
      readPresetList(slot, snake, camel).filter((id) => {
        const k = id.toLowerCase();
        if (isSimpleNoiseModelId(id) || seen.has(k)) return false;
        seen.add(k);
        return true;
      });
    const pinned = take("pinned_models", "pinnedModels");
    const recommended = take("recommended_models", "recommendedModels");
    if (recommended.length > 0) {
      const combined = [...pinned, ...sortByFamily(appKey, recommended)];
      map[appKey] = appKey === "codex" ? collapseCodexSimpleIds(combined) : combined;
      continue;
    }
    const featured = take("featured_models", "featuredModels");
    if (featured.length > 0 || pinned.length > 0) {
      const combined = [...pinned, ...featured];
      map[appKey] = appKey === "codex" ? collapseCodexSimpleIds(combined) : combined;
    }
  }
  return Object.keys(map).length > 0 ? map : null;
}

export function resolveSimpleModeUnionIds(
  serverSimpleIdsByApp: Partial<Record<AppId, string[]>> | null,
): Set<string> {
  if (!serverSimpleIdsByApp) return SIMPLE_MODE_ALL_DEFAULT_IDS;
  const ids = Object.values(serverSimpleIdsByApp)
    .flat()
    .filter((x): x is string => Boolean(x))
    .map((id) => id.toLowerCase());
  return ids.length > 0 ? new Set(ids) : SIMPLE_MODE_ALL_DEFAULT_IDS;
}
