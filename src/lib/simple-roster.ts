import type { AppId } from "./api.ts";
import { collapseCodexSimpleIds } from "./codex-series.ts";

export type SimpleModelTier = "gemini" | "claude" | "gpt";
export type SimpleModelLabelMap = Partial<Record<AppId, string[]>>;

/** Simple-mode model tier → the desktop client that owns it. */
export const SIMPLE_TIER_TARGET_APP: Record<SimpleModelTier, AppId> = {
  gemini: "antigravity",
  claude: "claude",
  gpt: "codex",
};

/**
 * Mirrors the "never hide everything" normalization enforced by the backend
 * and `App.tsx`: when every present client is hidden the setting is treated
 * as empty instead of rendering a blank home. Returns a Set for O(1) lookup.
 */
export function resolveEffectiveHiddenApps(
  hiddenApps: readonly AppId[] | null | undefined,
  presentAppIds: readonly AppId[],
): Set<AppId> {
  const set = new Set(hiddenApps ?? []);
  if (
    presentAppIds.length > 0 &&
    presentAppIds.every((id) => set.has(id))
  ) {
    return new Set();
  }
  return set;
}

/**
 * Simple Mode visibility rule for one client row: honor the persisted
 * `hiddenApps` setting (shared with Developer Mode), plus the historical
 * special case that WorkBuddy only shows once installed. When the strict
 * filtering would empty the list, the installed-only rule is dropped first
 * (so a WorkBuddy install card still offers a way forward); if hidden apps
 * alone already cover everything, `resolveEffectiveHiddenApps` has already
 * normalized the hidden set to empty before this ever runs.
 */
export function resolveVisibleSimpleAppIds<T extends AppId>(
  rowAppIds: readonly T[],
  hiddenApps: ReadonlySet<AppId>,
  workbuddyInstalled: boolean,
): T[] {
  const strict = rowAppIds.filter(
    (id) => !hiddenApps.has(id) && (id !== "workbuddy" || workbuddyInstalled),
  );
  if (strict.length > 0) return strict;
  return rowAppIds.filter((id) => !hiddenApps.has(id));
}

/** Whether a ⌘/Ctrl+N tier shortcut may launch its client in Simple Mode. */
export function isSimpleTierLaunchable(
  tier: SimpleModelTier,
  hiddenApps: ReadonlySet<AppId>,
): boolean {
  return !hiddenApps.has(SIMPLE_TIER_TARGET_APP[tier]);
}

export interface SimpleModelGuideItem {
  id: SimpleModelTier | "workbuddy" | "deepseek";
  appId: AppId;
  title: string;
  models: string[];
  desc: string;
  price: string;
  recommended?: boolean;
}

type DesktopClientPresets = Record<string, Record<string, Record<string, unknown>>> | null | undefined;

const DESKTOP_APPS: AppId[] = ["antigravity", "claude", "codex", "workbuddy"];

const NOISE_SUBSTRINGS = [
  "image",
  "video",
  "audio",
  "tts",
  "asr",
  "transcribe",
  "diarize",
  "whisper",
  "speech",
  "music",
  "suno",
  "lyria",
  "sora",
  "veo",
  "flux",
  "embedding",
  "moderation",
  "rerank",
  "systemone",
] as const;

/** Mirrors `is_non_chat_or_noise_model` in `src-tauri/src/agy_proxy.rs`. */
export function isSimpleNoiseModelId(id: string): boolean {
  const lower = id.trim().toLowerCase();
  if (!lower || lower === "hy4flash-free" || lower.startsWith("jev-")) {
    return true;
  }
  return NOISE_SUBSTRINGS.some((token) => lower.includes(token));
}

function simpleFamilyRank(appId: AppId, id: string): number {
  const lower = id.trim().toLowerCase();
  let family: SimpleModelTier | null = null;
  if (lower.startsWith("claude-")) {
    family = "claude";
  } else if (
    lower.startsWith("gpt-") ||
    lower.startsWith("o1") ||
    lower.startsWith("o3") ||
    lower.startsWith("o4")
  ) {
    family = "gpt";
  } else if (lower.startsWith("gemini-")) {
    family = "gemini";
  }

  const order: SimpleModelTier[] =
    appId === "claude"
      ? ["claude", "gpt", "gemini"]
      : appId === "codex"
        ? ["gpt", "claude", "gemini"]
        : appId === "workbuddy"
          ? ["gemini", "gpt", "claude"]
          : appId === "antigravity"
            ? ["gemini", "claude"]
            : [];

  if (!family) return order.length;
  const idx = order.indexOf(family);
  return idx >= 0 ? idx : order.length;
}

function sortSimpleIdsByFamily(appId: AppId, ids: readonly string[]): string[] {
  return ids
    .map((id, idx) => ({ id, idx, rank: simpleFamilyRank(appId, id) }))
    .sort((a, b) => a.rank - b.rank || a.idx - b.idx)
    .map((entry) => entry.id);
}

function readPresetStringList(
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
    if (!trimmed) continue;
    const key = trimmed.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(trimmed);
  }
  return out;
}

/** Mirrors `SIMPLE_MODE_*` offline fallback constants in `src-tauri/src/config.rs`. */
export const SIMPLE_MODE_MODELS_BY_APP: Partial<Record<AppId, string[]>> = {
  antigravity: [
    "gemini-4-neon",
    "gemini-4-hydrogen",
    "gemini-4-carbon",
    "gemini-helium",
    "gemini-3.8-flash",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "gemini-3.1-flash-image",
  ],
  claude: [
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "claude-fable-5-2",
    "deepseek-v4.1-flash",
  ],
  codex: collapseCodexSimpleIds([
    "gpt-6.2-sol",
    "gpt-6.2-astra",
    "gpt-6.1-sol",
    "gpt-6.1-terra",
    "gpt-6-sol",
    "gpt-6-astra",
    "gpt-6-luna",
    "gpt-5.6-sol",
    "gpt-5.6-terra",
    "gpt-5.6-luna",
    "deepseek-v4.1-flash",
  ]),
  workbuddy: [
    "gemini-4-neon",
    "gemini-4-hydrogen",
    "gemini-4-carbon",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "gpt-6.2-sol",
    "gpt-6.2-astra",
    "deepseek-v4.1-flash",
  ],
};

export const SIMPLE_MODE_ALL_DEFAULT_IDS = new Set(
  Object.values(SIMPLE_MODE_MODELS_BY_APP)
    .flat()
    .map((id) => id.toLowerCase()),
);

/**
 * Extracts Simple Mode model rosters from server `client_presets.desktop`.
 *
 * Follows server `recommended_models` first (with `pinned_models` ahead),
 * falling back to `featured_models` only if `recommended_models` is absent.
 * Strips non-chat/noise models, preserves native-family-first ordering (with
 * cost-effective models such as DeepSeek / GLM / MiniMax / Kimi keeping their
 * server order), and collapses older Codex GPT series.
 */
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
    const pinned = readPresetStringList(slot, "pinned_models", "pinnedModels").filter((id) => {
      if (isSimpleNoiseModelId(id)) return false;
      const key = id.toLowerCase();
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });

    const recommended = readPresetStringList(
      slot,
      "recommended_models",
      "recommendedModels",
    ).filter((id) => {
      if (isSimpleNoiseModelId(id)) return false;
      const key = id.toLowerCase();
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });

    if (recommended.length > 0) {
      const combined = [...pinned, ...sortSimpleIdsByFamily(appKey, recommended)];
      map[appKey] = appKey === "codex" ? collapseCodexSimpleIds(combined) : combined;
      continue;
    }

    const featured = readPresetStringList(slot, "featured_models", "featuredModels").filter(
      (id) => {
        if (isSimpleNoiseModelId(id)) return false;
        const key = id.toLowerCase();
        if (seen.has(key)) return false;
        seen.add(key);
        return true;
      },
    );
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

export function familyLabels(
  labels: string[] | undefined,
  family: SimpleModelTier,
): string[] {
  if (!labels) return [];
  const pattern =
    family === "gpt"
      ? /^gpt[\s-]/i
      : family === "claude"
        ? /^claude[\s-]/i
        : /^gemini[\s-]/i;
  return labels.filter((label) => pattern.test(label.trim()));
}

/** High-value / cost-effective daily models outside GPT/Claude/Gemini (e.g. DeepSeek, GLM, MiniMax, Kimi, SWE). */
export function valueModelLabels(labels: string[] | undefined): string[] {
  if (!labels) return [];
  return labels.filter((label) => {
    const trimmed = label.trim();
    if (!trimmed) return false;
    return !/^(gpt|claude|gemini)[\s-]/i.test(trimmed);
  });
}

export function buildSimpleDynamicSubtitles(
  labels: SimpleModelLabelMap,
): Partial<Record<AppId, string>> {
  const first = (appId: AppId, family: SimpleModelTier) =>
    familyLabels(labels[appId], family)[0];
  const gemini = first("antigravity", "gemini") ?? first("workbuddy", "gemini");
  const claude = first("claude", "claude") ?? first("antigravity", "claude");
  const gpt = first("codex", "gpt") ?? first("claude", "gpt");
  const wbValue = valueModelLabels(labels.workbuddy)[0];
  const claudeValue = valueModelLabels(labels.claude)[0];
  const codexValue = valueModelLabels(labels.codex)[0];

  const out: Partial<Record<AppId, string>> = {};
  if (gemini && claude) {
    out.antigravity = `日常聊天、读长文档与写代码首选 · 内置 ${gemini} / ${claude}`;
  }
  if (gemini && claude && gpt) {
    out.workbuddy = wbValue
      ? `旗舰与高性价比一站切换 · 默认 ${gemini} / ${claude} / ${gpt} 等，含 ${wbValue}`
      : `三家顶尖模型一站切换 · 默认 ${gemini} / ${claude} / ${gpt}`;
  }
  if (claude) {
    out.claude = claudeValue
      ? `Anthropic 原生桌面端 · 默认 ${claude}，另含 ${claudeValue} 等高性价比档`
      : `Anthropic 原生桌面端 · 细腻写作与长文分析 · 默认 ${claude}`;
  }
  if (gpt) {
    out.codex = codexValue
      ? `硬核数学推导与论文复现 · 默认 ${gpt}，另含 ${codexValue} 等高性价比档`
      : `硬核数学推导与论文复现 · 默认 ${gpt}`;
  }
  return out;
}

export function buildSimpleModelGuideItems(
  labels: SimpleModelLabelMap,
): SimpleModelGuideItem[] {
  const fallback = (list: string[], defaults: string[]) =>
    list.length > 0 ? list : defaults;
  const agyGemini = fallback(familyLabels(labels.antigravity, "gemini"), [
    "Gemini 最新主力",
    "Gemini 3.8 Flash",
  ]);
  const agyClaude = fallback(familyLabels(labels.antigravity, "claude"), [
    "Claude 最新主力",
  ]);
  const wbGemini = fallback(familyLabels(labels.workbuddy, "gemini"), [
    "Gemini 最新主力",
  ]);
  const wbClaude = fallback(familyLabels(labels.workbuddy, "claude"), [
    "Claude 最新主力",
  ]);
  const wbGpt = fallback(familyLabels(labels.workbuddy, "gpt"), [
    "GPT 最新主力",
  ]);
  const wbValue = fallback(valueModelLabels(labels.workbuddy), [
    "DeepSeek V4.1 Flash",
  ]);
  const claudeOwn = fallback(familyLabels(labels.claude, "claude"), [
    "Claude 最新主力",
  ]);
  const claudeValue = fallback(valueModelLabels(labels.claude), [
    "DeepSeek V4.1 Flash",
  ]);
  const gptOwn = fallback(
    familyLabels(labels.codex, "gpt").length > 0
      ? familyLabels(labels.codex, "gpt")
      : familyLabels(labels.claude, "gpt"),
    ["GPT 最新主力"],
  );
  const codexValue = fallback(valueModelLabels(labels.codex), [
    "DeepSeek V4.1 Flash",
  ]);

  return [
    {
      id: "gemini",
      appId: "antigravity",
      title: "主力首选 · Google Antigravity",
      models: [
        `${agyGemini[0]}（默认）`,
        ...agyGemini.slice(1, 5),
        ...agyClaude.slice(0, 2),
      ],
      desc: "已同时内置 Gemini 旗舰/轻量 Flash 与 Claude 主力模型；日常办公、读 PDF 长文档、看图与常规编程直接用它就够了。",
      price: "约 ¥0.02 / 次",
      recommended: true,
    },
    {
      id: "workbuddy",
      appId: "workbuddy",
      title: "旗舰与省钱全能 · WorkBuddy",
      models: [
        `${wbGemini[0]}（默认）`,
        ...wbClaude.slice(0, 2),
        ...wbGpt.slice(0, 2),
        ...wbValue.slice(0, 3),
      ],
      desc: "同一工作台无缝切换 Gemini / Claude / GPT 旗舰及 DeepSeek / GLM / MiniMax 等高性价比主力模型，适合多任务办公与控成本日常使用。",
      price: "按所选模型计费",
    },
    {
      id: "deepseek",
      appId: "dsh-tako",
      title: "轻量原生 · DeepSeek（原 DSH Tako）",
      models: ["DeepSeek V4.1 Flash", "全量 Tako 模型", "内置联网"],
      desc: "原生集成 Tako 账号与多模型对话能力，无需本地代理网关，安装后自动同步账号即可使用。",
      price: "按所选模型计费",
    },
    {
      id: "claude",
      appId: "claude",
      title: "独立桌面端 · Claude Desktop",
      models: [
        `${claudeOwn[0]}（默认）`,
        ...claudeOwn.slice(1, 3),
        ...claudeValue.slice(0, 3),
      ],
      desc: "Antigravity 已可直接调用 Claude 主力模型；独立桌面端同样默认包含 DeepSeek 等高性价比日常档，按需切换省钱。",
      price: "约 ¥0.08 / 次",
    },
    {
      id: "gpt",
      appId: "codex",
      title: "仅科研考虑 · Codex（GPT）",
      models: [
        `${gptOwn[0]}（默认）`,
        ...gptOwn.slice(1, 3),
        ...codexValue.slice(0, 2),
      ],
      desc: "硬核数学推导、理论验证与论文复现等特定科研场景，同时保留 DeepSeek 等高性价比日常档；其余日常场景优先用 Antigravity。",
      price: "约 ¥0.10 / 次",
    },
  ];
}
