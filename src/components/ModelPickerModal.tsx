import { memo, useCallback, useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  ArrowRight,
  Check,
  CheckCheck,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  Download,
  ExternalLink,
  Flame,
  GitFork,
  Globe,
  Image as ImageIcon,
  Info,
  Layers,
  LayoutGrid,
  Lock,
  MessageSquare,
  Mic,
  Music,
  Percent,
  Play,
  RefreshCw,
  RotateCcw,
  RotateCw,
  Search,
  SlidersHorizontal,
  Sparkles,
  Terminal,
  TrendingUp,
  Video as VideoIcon,
  Volume2,
  X,
} from "lucide-react";
import {
  api,
  type AppId,
  type AppSnapshot,
  type CliToolId,
  type CliToolSnapshot,
  type CliToolsSnapshot,
  type ClientModelFilter,
  type ClientModelOption,
  type ClientModelsResponse,
  type ModelFilterMode,
  type SwitchState,
  type UiMode,
} from "../lib/api";
import { AppBrandIcon, CliToolIcon } from "./BrandIcons";
import { ModelFamilyIcon } from "./ModelIcons";
import { ParetoBoardView } from "./ParetoBoardView";
import { CLI_TOOL_SHORT_NAMES, type CliDetailRoute } from "./UiPrimitives";
import { buildModelPareto } from "../lib/pareto";
import {
  formatOfficialDiscountBadge,
  formatPlazaMoney,
  formatPromoBadge,
  matchesPlazaQuickFilter,
  readStoredPlazaCurrency,
  readStoredPlazaPriceMode,
  readStoredTokenUnit,
  writeStoredPlazaCurrency,
  writeStoredPlazaPriceMode,
  writeStoredTokenUnit,
  type ModelCapability,
  type PlazaCurrency,
  type PlazaPriceMode,
  type PlazaQuickFilterId,
  type TokenUnit,
} from "../lib/plaza-pricing";
import { collapseCodexSimpleIds, foldCodexSeries } from "../lib/codex-series";

export type ModelSquareTarget = AppId | CliDetailRoute | "pareto";

interface ModelPickerModalProps {
  appId: AppId | null;
  target?: ModelSquareTarget | null;
  presentation?: "modal" | "page";
  uiMode?: UiMode;
  appName: string;
  appRunning: boolean;
  loggedIn?: boolean;
  apps?: AppSnapshot[];
  cliSnapshot?: CliToolsSnapshot | null;
  busyCliKey?: string | null;
  onSelectCliModel?: (toolId: CliToolId, modelId: string) => void;
  onLaunchCliWithModel?: (toolId: CliToolId, modelId: string) => void;
  onInstallCliTool?: (toolId: CliToolId) => void;
  onOpenCliDetail?: (toolId: CliToolId) => void;
  onSwitchToDeveloperMode?: () => void;
  onClose: () => void;
  onSaved: (appId: AppId, nextState: SwitchState, restarted: boolean) => void;
}

type CategoryFilter = "__all__" | "__selected__" | string;
type ModelSortBy = "default" | "rank" | "price" | "speed";
type TargetBucket = "plaza" | "pareto" | "desktop" | "cli";

const DESKTOP_TABS: { id: AppId; label: string; shortLabel: string }[] = [
  { id: "claude", label: "Claude", shortLabel: "Claude" },
  { id: "codex", label: "Codex", shortLabel: "Codex" },
  { id: "antigravity", label: "Antigravity", shortLabel: "反重力" },
  { id: "workbuddy", label: "WorkBuddy", shortLabel: "WorkBuddy" },
];

const SIDEBAR_QUICK_FILTERS: {
  id: Extract<PlazaQuickFilterId, "all" | "pareto" | "promo" | "cheap" | "long">;
  label: string;
}[] = [
  { id: "all", label: "全部" },
  { id: "pareto", label: "帕累托前沿" },
  { id: "promo", label: "限时特惠" },
  { id: "cheap", label: "≤9折" },
  { id: "long", label: "1M+ 上下文" },
];

const ALL_QUICK_FILTER_IDS: PlazaQuickFilterId[] = [
  "all",
  "pareto",
  "promo",
  "cheap",
  "code",
  "long",
  "image",
];

const CAPABILITY_FILTERS: {
  id: ModelCapability;
  label: string;
  quickTestId?: "code" | "image";
}[] = [
  { id: "chat", label: "对话" },
  { id: "reason", label: "推理" },
  { id: "vision", label: "视觉" },
  { id: "code", label: "编程", quickTestId: "code" },
  { id: "image", label: "生图", quickTestId: "image" },
  { id: "video", label: "视频" },
  { id: "audio", label: "语音" },
  { id: "embed", label: "向量" },
];

const CAPABILITY_LABELS: Record<string, string> = {
  chat: "对话",
  router: "智能路由",
  reason: "推理",
  vision: "视觉",
  code: "编程",
  image: "生图",
  video: "视频",
  music: "音乐",
  audio: "语音",
  tts: "语音合成",
  asr: "语音识别",
  search: "联网搜索",
  systemone: "决策",
  embed: "向量",
};

const PRIMARY_CAPABILITY_ICONS: Record<
  string,
  React.ComponentType<{ className?: string }>
> = {
  __all__: LayoutGrid,
  chat: MessageSquare,
  image: ImageIcon,
  video: VideoIcon,
  music: Music,
  tts: Volume2,
  asr: Mic,
  audio: Volume2,
  search: Globe,
  systemone: GitFork,
};

const NON_TEXT_CONTEXT_CAPABILITIES = new Set([
  "image",
  "video",
  "music",
  "tts",
  "asr",
  "search",
]);

const SUB_CAPABILITY_TAG_LABELS: Record<string, string> = {
  "video.first_last_frame": "首尾帧",
  "video.audio_sync": "音画同步",
  "video.multi_reference": "多参考图",
  "video.edit": "视频编辑",
  "video.extend": "视频续写",
  "video.camera_control": "运镜控制",
  "video.auto_duration": "智能时长",
  "video.4k": "4K 超清",
  "image.reference": "参考图",
  "image.multi_reference": "多参考图",
  "image.edit": "图像编辑",
  "image.inpaint": "局部重绘",
  "image.inpaint_mask": "局部重绘",
  "image.4k": "4K 画质",
  "music.vocal": "人声演唱",
  "music.instrumental": "纯音乐",
  "music.split_stems": "分轨提取",
  "music.extend": "音乐续写",
  "music.cover": "翻唱改编",
  "tts.voice_clone": "声音克隆",
  "tts.voice_design": "音色设计",
  "tts.multi_speaker": "多角色对话",
  "asr.diarize": "说话人分离",
  "asr.diarization": "说话人分离",
  "asr.timestamps": "词级时间戳",
  reasoning: "深度推理",
  code: "编程专长",
  tool_use: "工具调用",
};

function resolvePrimaryCapabilityOf(m: ClientModelOption): string {
  if (m.primaryCapability && m.primaryCapability.trim()) {
    const p = m.primaryCapability.trim().toLowerCase();
    return p === "router" ? "chat" : p;
  }
  const caps = m.capabilities ?? [];
  if (caps.includes("video")) return "video";
  if (caps.includes("music")) return "music";
  if (caps.includes("image") && !caps.includes("chat")) return "image";
  if (caps.includes("tts")) return "tts";
  if (caps.includes("asr")) return "asr";
  if (caps.includes("audio") && !caps.includes("chat")) return "tts";
  if (caps.includes("search")) return "search";
  if (caps.includes("systemone")) return "systemone";
  if (caps.includes("embed")) return "embed";
  return "chat";
}

function isChatOrRouterModel(m: ClientModelOption): boolean {
  if (m.primaryCapability && m.primaryCapability.trim()) {
    const p = m.primaryCapability.trim().toLowerCase();
    return p === "chat" || p === "router";
  }
  return resolvePrimaryCapabilityOf(m) === "chat";
}

function deriveModelSubCapabilityTags(m: ClientModelOption): string[] {
  const out = new Set<string>(m.capabilityTags ?? []);
  const v = m.mediaSpec?.video;
  if (v) {
    const modes = v.modes ?? [];
    if (modes.includes("first_last_frame")) out.add("video.first_last_frame");
    if (modes.includes("multi_reference") || (v.max_reference_images ?? 0) > 1) {
      out.add("video.multi_reference");
    }
    if (modes.includes("video_edit")) out.add("video.edit");
    if (modes.includes("video_extend")) out.add("video.extend");
    if (v.audio?.native_audio_sync || v.audio?.toggleable_audio) {
      out.add("video.audio_sync");
    }
    if ((v.camera_control ?? []).length > 0) out.add("video.camera_control");
    if (v.durations?.supports_auto_duration) out.add("video.auto_duration");
    if ((v.resolutions ?? []).some((r) => r.toLowerCase() === "4k")) out.add("video.4k");
  }
  const img = m.mediaSpec?.image;
  if (img) {
    const modes = img.modes ?? [];
    if (modes.includes("reference")) out.add("image.reference");
    if (modes.includes("multi_reference") || (img.max_reference_images ?? 0) > 1) {
      out.add("image.multi_reference");
    }
    if (modes.includes("edit")) out.add("image.edit");
    if (modes.includes("inpaint_mask")) out.add("image.inpaint_mask");
    if ((img.resolutions ?? []).some((r) => r.toLowerCase() === "4k")) out.add("image.4k");
  }
  const mus = m.mediaSpec?.music;
  if (mus) {
    const modes = mus.modes ?? [];
    if (modes.includes("vocal")) out.add("music.vocal");
    if (modes.includes("instrumental")) out.add("music.instrumental");
    if (modes.includes("split_stems")) out.add("music.split_stems");
    if (modes.includes("extend")) out.add("music.extend");
    if (modes.includes("cover")) out.add("music.cover");
  }
  return Array.from(out);
}

function isCliTarget(t: ModelSquareTarget): t is CliDetailRoute {
  return t.startsWith("cli:");
}

function getCliIdFromTarget(t: ModelSquareTarget): CliToolId | null {
  return isCliTarget(t) ? (t.slice(4) as CliToolId) : null;
}

function getBucketForTarget(t: ModelSquareTarget): TargetBucket {
  if (t === "pareto") return "pareto";
  if (t === "dsh-tako") return "plaza";
  if (isCliTarget(t)) return "cli";
  return "desktop";
}

function formatContextWindow(tokens: number | null): string | null {
  if (!tokens || tokens <= 0) return null;
  if (tokens >= 1_000_000) {
    const m = tokens / 1_000_000;
    return Number.isInteger(m) ? `${m}M` : `${Number(m.toFixed(2))}M`;
  }
  if (tokens >= 1_000) {
    return `${Math.round(tokens / 1_000)}K`;
  }
  return `${tokens}`;
}

function getPrimaryAggregatedPrice(
  m: ClientModelOption,
): { usd: number; source: "realized" | "standard" | "input" } | null {
  if (m.realizedUsdPerM != null && m.realizedUsdPerM > 0) {
    return { usd: m.realizedUsdPerM, source: "realized" };
  }
  if (m.standardLoadUsdPerM != null && m.standardLoadUsdPerM > 0) {
    return { usd: m.standardLoadUsdPerM, source: "standard" };
  }
  if (m.inputUsdPerM != null && m.inputUsdPerM > 0) {
    return { usd: m.inputUsdPerM, source: "input" };
  }
  return null;
}

function getEffectiveSortPrice(
  m: ClientModelOption,
  priceMode: PlazaPriceMode,
): number | null {
  if (m.isFree) return 0;
  if (m.quotaType === 1 || (m.requestUsd != null && m.inputUsdPerM == null)) {
    return m.requestUsd != null && m.requestUsd > 0 ? m.requestUsd : null;
  }
  if (priceMode === "detail") {
    if (m.inputUsdPerM != null && m.inputUsdPerM > 0) return m.inputUsdPerM;
  }
  const primary = getPrimaryAggregatedPrice(m);
  if (primary) return primary.usd;
  if (m.requestUsd != null && m.requestUsd > 0) return m.requestUsd;
  return null;
}

// Mirrors SIMPLE_MODE_* in src-tauri/src/config.rs
const SIMPLE_MODE_MODELS_BY_APP: Partial<Record<AppId, string[]>> = {
  antigravity: [
    "gemini-4-neon",
    "gemini-4-hydrogen",
    "gemini-4-carbon",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "gemini-3.1-flash-image",
  ],
  claude: ["claude-opus-5-5", "claude-sonnet-5-5", "claude-fable-5-2"],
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
  ]),
  workbuddy: [
    "gemini-4-neon",
    "gemini-4-hydrogen",
    "gemini-4-carbon",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "gpt-6.2-sol",
    "gpt-6.2-astra",
  ],
};

const SIMPLE_MODE_ALL_DEFAULT_IDS = new Set(
  Object.values(SIMPLE_MODE_MODELS_BY_APP)
    .flat()
    .map((id) => id.toLowerCase()),
);

function isGeminiModel(m: ClientModelOption): boolean {
  const f = m.family.toLowerCase();
  const id = m.id.toLowerCase();
  return f.includes("gemini") || f.includes("google") || id.includes("gemini");
}

function isClaudeModel(m: ClientModelOption): boolean {
  const f = m.family.toLowerCase();
  const id = m.id.toLowerCase();
  return f.includes("claude") || f.includes("anthropic") || id.includes("claude");
}

function isGptModel(m: ClientModelOption): boolean {
  const f = m.family.toLowerCase();
  const id = m.id.toLowerCase();
  return (
    f.includes("gpt") ||
    f.includes("openai") ||
    id.startsWith("gpt-") ||
    id.startsWith("o1") ||
    id.startsWith("o3") ||
    id.startsWith("o4")
  );
}

interface ModelRowProps {
  model: ClientModelOption;
  modeKind: "plaza" | "desktop" | "cli";
  readOnlyDesktop?: boolean;
  desktopFilterMode: ModelFilterMode;
  checked: boolean;
  isCliActiveDefault: boolean;
  isCliCandidate: boolean;
  lockedLast: boolean;
  isPrimaryPick: boolean;
  newerSeriesAvailable?: boolean;
  isParetoFrontier?: boolean;
  copied: boolean;
  expanded: boolean;
  saving: boolean;
  currency: PlazaCurrency;
  tokenUnit: TokenUnit;
  priceMode: PlazaPriceMode;
  cliTools: CliToolSnapshot[];
  onRowClick: (modelId: string) => void;
  onRowDoubleClick?: (modelId: string) => void;
  onCopyId: (modelId: string) => void;
  onToggleExpand: (modelId: string) => void;
  onQuickApplyCli?: (toolId: CliToolId, modelId: string, launchNow: boolean) => void;
}

const ModelRow = memo(function ModelRow({
  model,
  modeKind,
  readOnlyDesktop = false,
  desktopFilterMode,
  checked,
  isCliActiveDefault,
  isCliCandidate,
  lockedLast,
  isPrimaryPick,
  newerSeriesAvailable = false,
  isParetoFrontier = false,
  copied,
  expanded,
  saving,
  currency,
  tokenUnit,
  priceMode,
  cliTools,
  onRowClick,
  onRowDoubleClick,
  onCopyId,
  onToggleExpand,
  onQuickApplyCli,
}: ModelRowProps) {
  const [applyMenuOpen, setApplyMenuOpen] = useState(false);

  const isNonTextMedia = NON_TEXT_CONTEXT_CAPABILITIES.has(
    resolvePrimaryCapabilityOf(model),
  );
  const ctxLabel = isNonTextMedia ? null : formatContextWindow(model.contextWindow);
  const speedText =
    model.avgTps != null && model.avgTps > 0
      ? model.avgTps >= 10
        ? `${Math.round(model.avgTps)} t/s`
        : `${model.avgTps.toFixed(1)} t/s`
      : null;

  const discountBadge = formatOfficialDiscountBadge(model.officialMultiplier);
  const promoBadge = formatPromoBadge(model.promoEndsOn);
  const isPerRequest =
    model.quotaType === 1 || (model.requestUsd != null && model.inputUsdPerM == null);

  const inPrice = formatPlazaMoney(model.inputUsdPerM, { currency, tokenUnit });
  const cachePrice = formatPlazaMoney(model.cacheUsdPerM, { currency, tokenUnit });
  const outPrice = formatPlazaMoney(model.outputUsdPerM, { currency, tokenUnit });
  const primaryAvg = getPrimaryAggregatedPrice(model);
  const avgMainText = primaryAvg
    ? formatPlazaMoney(primaryAvg.usd, { currency, tokenUnit })
    : null;
  const stdCompareText =
    model.standardLoadUsdPerM != null && model.standardLoadUsdPerM > 0
      ? formatPlazaMoney(model.standardLoadUsdPerM, { currency, tokenUnit })
      : null;
  const officialCompareText =
    primaryAvg &&
    model.officialMultiplier != null &&
    model.officialMultiplier > 0 &&
    model.officialMultiplier < 0.995
      ? formatPlazaMoney(primaryAvg.usd / model.officialMultiplier, {
          currency,
          tokenUnit,
        })
      : null;
  const reqPriceText = formatPlazaMoney(model.requestUsd, {
    currency,
    tokenUnit,
    perToken: false,
  });

  // Strict single-badge priority per Opus spec (no emoji, linear icons only):
  // 1. Promo -> 2. Discount (<=1x) -> 3. Dynamic pricing -> 4. Primary Pick ("推荐")
  const primaryBadge: {
    kind: "promo" | "discount" | "dynamic" | "recommended";
    label: string;
  } | null = promoBadge
    ? { kind: "promo", label: promoBadge.replace(/^🔥\s*/, "") }
    : discountBadge && (model.officialMultiplier ?? 2) <= 1.005
      ? { kind: "discount", label: discountBadge }
      : model.isDynamicPricing
        ? { kind: "dynamic", label: "阶梯计费" }
        : isPrimaryPick
          ? { kind: "recommended", label: "推荐" }
          : null;

  const isPreviewCheckbox = modeKind === "desktop" && desktopFilterMode !== "custom";
  const radioSelected = isCliCandidate || isCliActiveDefault;

  return (
    <div
      className={`group relative transition-colors ${
        isCliActiveDefault
          ? "bg-[var(--accent-soft)]/50"
          : isCliCandidate
            ? "bg-[var(--accent-soft)]/25"
            : "bg-[var(--bg-card)]"
      }`}
    >
      {/* Main Compact 2-Line Row (~54px) */}
      <div
        role="button"
        tabIndex={0}
        onClick={() => {
          if (!saving) onRowClick(model.id);
        }}
        onDoubleClick={() => {
          if (!saving) onRowDoubleClick?.(model.id);
        }}
        onKeyDown={(e) => {
          if ((e.key === "Enter" || e.key === " ") && !saving) {
            e.preventDefault();
            onRowClick(model.id);
          }
        }}
        className="px-3 py-2.5 flex items-center gap-2.5 min-w-0 cursor-pointer hover:bg-[var(--bg-subtle)]/65 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-[var(--accent-border)] transition-colors"
      >
        {/* Left Selector (Desktop Checkbox / CLI Radio / None in Plaza or Simple ReadOnly) */}
        {modeKind === "desktop" && !readOnlyDesktop && (
          <span
            aria-hidden="true"
            className={`h-4 w-4 rounded-[5px] flex items-center justify-center shrink-0 transition ${
              checked
                ? "bg-[var(--accent)] text-white"
                : "border border-[var(--border-strong)] bg-[var(--bg-card)]"
            } ${isPreviewCheckbox && checked ? "opacity-55" : ""}`}
          >
            {lockedLast ? (
              <Lock className="h-2.5 w-2.5" />
            ) : checked ? (
              <Check className="h-3 w-3 stroke-[2.5]" />
            ) : null}
          </span>
        )}

        {modeKind === "cli" && (
          <span
            aria-hidden="true"
            className={`h-4 w-4 rounded-full border flex items-center justify-center shrink-0 transition ${
              radioSelected
                ? "border-[var(--accent)] bg-[var(--accent-soft)]"
                : "border-[var(--border-strong)] bg-[var(--bg-card)]"
            }`}
          >
            {radioSelected && (
              <span className="h-2 w-2 rounded-full bg-[var(--accent)]" />
            )}
          </span>
        )}

        {/* Vendor / Family Icon */}
        <ModelFamilyIcon family={model.family} size="sm" />

        {/* Center Identity + Meta (Strictly 2 clean lines) */}
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5 min-w-0">
            <span className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
              {model.displayName}
            </span>
            {newerSeriesAvailable && (
              <span
                data-testid={`codex-newer-series-${model.id}`}
                title="同系列已有更新版本，当前选择保持不变"
                className="h-[18px] px-1.5 rounded-[5px] border border-[var(--border)] bg-[var(--bg-subtle)] text-[10px] font-medium text-[var(--text-muted)] inline-flex items-center shrink-0 whitespace-nowrap"
              >
                已有新版
              </span>
            )}

            {model.aihotRank != null && model.aihotRank > 0 && (
              <span
                data-testid={`model-rank-chip-${model.id}`}
                title={
                  model.aihotScore != null
                    ? `AIHOT 综合能力第 #${model.aihotRank} 名（${model.aihotScore.toFixed(1)} 分）`
                    : `AIHOT 综合能力第 #${model.aihotRank} 名`
                }
                className={`h-[18px] px-1.5 rounded-[5px] border text-[10px] font-mono tabular-nums inline-flex items-center shrink-0 whitespace-nowrap ${
                  model.aihotRank <= 3
                    ? "bg-[var(--warning-soft)] text-[var(--warning)] border-[var(--warning)]/30 font-bold"
                    : model.aihotRank <= 10
                      ? "bg-[var(--accent-soft)] text-[var(--accent)] border-[var(--accent-border)] font-semibold"
                      : "bg-[var(--bg-subtle)] text-[var(--text-secondary)] border-[var(--border)] font-medium"
                }`}
              >
                #{model.aihotRank}
              </span>
            )}

            {isParetoFrontier && (
              <span
                title="位于帕累托最优前沿：同能力档位下实付最省"
                className="h-[18px] px-1.5 rounded-[5px] bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent-border)] text-[10px] font-semibold inline-flex items-center gap-0.5 shrink-0 whitespace-nowrap"
              >
                <TrendingUp className="h-2.5 w-2.5 shrink-0" />
                <span>前沿</span>
              </span>
            )}

            {isCliActiveDefault && (
              <span className="h-[18px] px-1.5 rounded-[5px] bg-[var(--accent)] text-white text-[10px] font-semibold inline-flex items-center shrink-0 whitespace-nowrap">
                默认
              </span>
            )}

            {primaryBadge && (
              <span
                className={`h-[18px] px-1.5 rounded-[5px] text-[10px] font-medium inline-flex items-center gap-0.5 shrink-0 whitespace-nowrap tabular-nums ${
                  primaryBadge.kind === "dynamic"
                    ? "border border-[var(--border)] text-[var(--text-secondary)]"
                    : primaryBadge.kind === "recommended"
                      ? "bg-[var(--accent-soft)] text-[var(--accent)] font-semibold"
                      : ""
                }`}
                style={
                  primaryBadge.kind === "promo"
                    ? {
                        backgroundColor: "var(--warning-soft)",
                        color: "var(--warning)",
                      }
                    : primaryBadge.kind === "discount"
                      ? {
                          backgroundColor: "var(--success-soft)",
                          color: "var(--success)",
                        }
                      : undefined
                }
              >
                {primaryBadge.kind === "promo" && (
                  <Flame className="h-2.5 w-2.5 shrink-0" />
                )}
                <span>{primaryBadge.label}</span>
              </span>
            )}
          </div>

          <div className="flex items-center gap-1.5 text-[11px] text-[var(--text-muted)] mt-0.5 min-w-0 tabular-nums">
            <span className="font-mono truncate">{model.id}</span>
            {ctxLabel && (
              <>
                <span className="opacity-50 shrink-0">·</span>
                <span className="shrink-0">{ctxLabel}</span>
              </>
            )}
            {speedText && (
              <>
                <span className="opacity-50 shrink-0">·</span>
                <span className="shrink-0">{speedText}</span>
              </>
            )}
          </div>
        </div>

        {/* Right Vertically-Aligned Price Column */}
        <div className="w-[104px] min-[820px]:w-[116px] text-right tabular-nums shrink-0 leading-tight">
          {model.isFree ? (
            <>
              <div className="text-[14px] font-semibold text-[var(--success)]">
                免费
              </div>
              <div className="text-[10.5px] text-[var(--text-muted)] mt-0.5">
                平台赠送
              </div>
            </>
          ) : isPerRequest && reqPriceText ? (
            <>
              <div className="text-[14.5px] font-semibold text-[var(--text-primary)]">
                {reqPriceText}
              </div>
              <div className="text-[10.5px] text-[var(--text-muted)] mt-0.5">
                / 次
              </div>
            </>
          ) : priceMode === "detail" ? (
            <>
              <div className="text-[12px] font-semibold text-[var(--text-primary)] truncate">
                <span className="text-[10.5px] font-normal text-[var(--text-muted)] mr-1">
                  入
                </span>
                {inPrice ?? "—"}
                {model.isDynamicPricing ? "起" : ""}
              </div>
              <div className="text-[12px] font-semibold text-[var(--text-primary)] truncate mt-0.5">
                <span className="text-[10.5px] font-normal text-[var(--text-muted)] mr-1">
                  出
                </span>
                {outPrice ?? "—"}
                {model.isDynamicPricing ? "起" : ""}
              </div>
            </>
          ) : (
            <>
              <div className="text-[14.5px] font-semibold text-[var(--text-primary)] truncate">
                {avgMainText ?? "—"}
              </div>
              <div className="text-[10.5px] text-[var(--text-muted)] truncate mt-0.5">
                {officialCompareText ? (
                  <>
                    <span className="line-through opacity-75 mr-1">
                      {officialCompareText}
                    </span>
                    <span>/{tokenUnit}</span>
                  </>
                ) : (
                  <>
                    /{tokenUnit}{" "}
                    {primaryAvg?.source === "realized"
                      ? "实付均价"
                      : primaryAvg?.source === "standard"
                        ? "标准均价"
                        : "基准价"}
                  </>
                )}
              </div>
            </>
          )}
        </div>

        {/* Far-Right Contextual Actions + Accordion Chevron */}
        <div
          className="flex items-center gap-1 shrink-0"
          onClick={(e) => e.stopPropagation()}
        >
          {modeKind === "plaza" && (
            <div className="flex items-center gap-1 opacity-75 group-hover:opacity-100 group-focus-within:opacity-100 transition-opacity">
              <button
                type="button"
                onClick={() => onCopyId(model.id)}
                title={copied ? "已复制模型 ID" : "复制模型 ID"}
                aria-label="复制模型 ID"
                className={`h-6 w-6 rounded-[6px] border inline-flex items-center justify-center transition cursor-pointer ${
                  copied
                    ? "border-[var(--success-border)] bg-[var(--success-soft)] text-[var(--success)]"
                    : "border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
              >
                {copied ? (
                  <Check className="h-3 w-3" />
                ) : (
                  <Copy className="h-3 w-3" />
                )}
              </button>

              {cliTools.length > 0 && onQuickApplyCli && (
                <div className="relative">
                  <button
                    type="button"
                    onClick={() => setApplyMenuOpen((prev) => !prev)}
                    title="快速应用到终端 CLI"
                    className="h-6 px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--accent-soft)] hover:border-[var(--accent-border)] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--accent)] inline-flex items-center gap-0.5 transition cursor-pointer whitespace-nowrap"
                  >
                    <span>用到</span>
                    <ChevronDown className="h-3 w-3" />
                  </button>

                  {applyMenuOpen && (
                    <div
                      className="absolute right-0 top-7 w-[228px] rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] p-1.5 z-40 flex flex-col gap-0.5"
                      onMouseLeave={() => setApplyMenuOpen(false)}
                    >
                      <div className="px-2 py-1 text-[10.5px] font-semibold text-[var(--text-muted)]">
                        设为 CLI 默认或立即启动
                      </div>
                      {cliTools.map((cli) => (
                        <div
                          key={cli.id}
                          className="flex items-center justify-between gap-1.5 px-1.5 py-1 rounded-[7px] hover:bg-[var(--bg-subtle)]"
                        >
                          <button
                            type="button"
                            onClick={() => {
                              setApplyMenuOpen(false);
                              onQuickApplyCli(cli.id, model.id, false);
                            }}
                            className="flex-1 min-w-0 text-left cursor-pointer"
                          >
                            <div className="text-[11.5px] font-medium text-[var(--text-primary)] truncate">
                              {CLI_TOOL_SHORT_NAMES[cli.id]}
                            </div>
                            <div className="text-[10px] font-mono text-[var(--text-muted)] truncate">
                              {cli.model}
                            </div>
                          </button>
                          {cli.installed && (
                            <button
                              type="button"
                              onClick={() => {
                                setApplyMenuOpen(false);
                                onQuickApplyCli(cli.id, model.id, true);
                              }}
                              className="h-5 px-1.5 rounded-[5px] bg-[var(--accent-soft)] hover:bg-[var(--accent)] text-[var(--accent)] hover:text-white text-[10px] font-medium inline-flex items-center gap-0.5 cursor-pointer shrink-0 transition"
                            >
                              <Play className="h-2.5 w-2.5 fill-current" />
                              <span>启动</span>
                            </button>
                          )}
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              )}
            </div>
          )}

          <button
            type="button"
            onClick={() => onToggleExpand(model.id)}
            title={expanded ? "收起详情" : "展开价格明细与渠道"}
            aria-label={expanded ? "收起详情" : "展开详情"}
            aria-expanded={expanded}
            className={`h-6 w-6 rounded-[6px] inline-flex items-center justify-center transition cursor-pointer ${
              expanded
                ? "bg-[var(--bg-subtle)] text-[var(--text-primary)]"
                : "text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]"
            }`}
          >
            <ChevronRight
              className={`h-3.5 w-3.5 transition-transform duration-150 ${
                expanded ? "rotate-90" : ""
              }`}
            />
          </button>
        </div>
      </div>

      {/* Accordion Expanded Detail Section */}
      {expanded && (
        <div
          className="border-t border-[var(--border)]/70 bg-[var(--bg-subtle)]/55 px-4 py-3 pl-[42px] min-[820px]:pl-[48px] text-[11px] flex flex-col gap-2.5"
          onClick={(e) => e.stopPropagation()}
        >
          {model.description && (
            <p className="text-[11.5px] leading-relaxed text-[var(--text-primary)]">
              {model.description}
            </p>
          )}

          <div className="grid grid-cols-1 min-[600px]:grid-cols-3 gap-3.5">
            {/* Col 1: Detailed Pricing Breakdown */}
            <div className="flex flex-col gap-1">
              <div className="text-[10.5px] font-semibold text-[var(--text-muted)] mb-0.5">
                价格明细（/{tokenUnit}）
              </div>
              {model.isFree ? (
                <div className="text-[var(--success)] font-medium">
                  免费可用，不消耗额度
                </div>
              ) : isPerRequest && reqPriceText ? (
                <div className="flex items-center justify-between gap-2 tabular-nums">
                  <span className="text-[var(--text-secondary)]">按次计费</span>
                  <span className="font-semibold text-[var(--text-primary)]">
                    {reqPriceText} / 次
                  </span>
                </div>
              ) : (
                <>
                  <div className="flex items-center justify-between gap-2 tabular-nums">
                    <span className="text-[var(--text-secondary)]">输入</span>
                    <span className="font-medium text-[var(--text-primary)]">
                      {inPrice ?? "—"}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-2 tabular-nums">
                    <span className="text-[var(--text-secondary)]">缓存命中</span>
                    <span className="font-medium text-[var(--success)]">
                      {cachePrice ?? "—"}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-2 tabular-nums">
                    <span className="text-[var(--text-secondary)]">输出</span>
                    <span className="font-medium text-[var(--text-primary)]">
                      {outPrice ?? "—"}
                    </span>
                  </div>
                  {stdCompareText && (
                    <div className="flex items-center justify-between gap-2 tabular-nums">
                      <span className="text-[var(--text-secondary)]">标准负载</span>
                      <span className="font-medium text-[var(--text-primary)]">
                        {stdCompareText}
                      </span>
                    </div>
                  )}
                  {model.cacheHitRate != null && (
                    <div className="flex items-center justify-between gap-2 tabular-nums">
                      <span className="text-[var(--text-secondary)]">缓存命中率</span>
                      <span className="font-medium text-[var(--text-primary)]">
                        {(model.cacheHitRate * 100).toFixed(1)}%
                      </span>
                    </div>
                  )}
                </>
              )}
            </div>

            {/* Col 2: Specs & Capabilities */}
            <div className="flex flex-col gap-1.5">
              <div className="text-[10.5px] font-semibold text-[var(--text-muted)]">
                能力与规格
              </div>
              <div className="flex flex-wrap gap-1">
                {(model.capabilities ?? []).length > 0 ? (
                  model.capabilities.map((cap) => (
                    <span
                      key={cap}
                      className="px-1.5 py-0.5 rounded-[5px] border border-[var(--border)] bg-[var(--bg-card)] text-[10.5px] text-[var(--text-secondary)]"
                    >
                      {CAPABILITY_LABELS[cap] ?? cap}
                    </span>
                  ))
                ) : (
                  <span className="text-[var(--text-muted)]">通用对话</span>
                )}
              </div>
              <div className="flex flex-wrap gap-x-3 gap-y-0.5 text-[10.5px] text-[var(--text-secondary)] tabular-nums">
                {model.aihotRank != null && model.aihotRank > 0 && (
                  <span className="font-medium text-[var(--text-primary)]">
                    AIHOT #{model.aihotRank}
                    {model.aihotScore != null ? ` (${model.aihotScore.toFixed(1)}分)` : ""}
                    {isParetoFrontier ? " · 帕累托前沿" : ""}
                  </span>
                )}
                {ctxLabel && <span>上下文 {ctxLabel}</span>}
                {model.effortLevels.length > 0 && (
                  <span>推理 {model.effortLevels.length} 档</span>
                )}
                {model.avgLatencyMs != null && model.avgLatencyMs > 0 && (
                  <span>耗时 {(model.avgLatencyMs / 1000).toFixed(1)}s</span>
                )}
                {model.successRate != null && (
                  <span>成功率 {model.successRate.toFixed(1)}%</span>
                )}
              </div>
            </div>

            {/* Col 3: Channels & Official Ratio */}
            <div className="flex flex-col gap-1">
              <div className="text-[10.5px] font-semibold text-[var(--text-muted)] mb-0.5">
                渠道与官方价
              </div>
              {model.channels.length > 0 ? (
                <div className="flex flex-col gap-1 tabular-nums">
                  {model.channels.slice(0, 4).map((c, idx) => {
                    const diffPct = Math.round((c.ratio - 1) * 100);
                    return (
                      <div
                        key={idx}
                        className="flex items-center justify-between gap-2 text-[10.5px]"
                      >
                        <span className="text-[var(--text-secondary)] truncate">
                          {c.name}
                        </span>
                        <span className="inline-flex items-center gap-1.5 shrink-0">
                          <span className="font-mono text-[var(--text-primary)]">
                            {c.ratio}x
                          </span>
                          {diffPct < 0 && (
                            <span className="text-[var(--success)] font-medium">
                              {diffPct}%
                            </span>
                          )}
                        </span>
                      </div>
                    );
                  })}
                </div>
              ) : (
                <div className="text-[10.5px] text-[var(--text-secondary)] tabular-nums">
                  {model.vendorName ? `${model.vendorName} · ` : ""}
                  {discountBadge ?? "按实时网关折率计费"}
                </div>
              )}
            </div>
          </div>

          <div className="flex items-center justify-end gap-2 pt-0.5">
            {model.aihotUrl && (
              <button
                type="button"
                onClick={() => void api.openUrl(model.aihotUrl!)}
                className="h-6 px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer transition"
              >
                <ExternalLink className="h-3 w-3" />
                <span>AIHOT 评测</span>
              </button>
            )}
            <button
              type="button"
              onClick={() => onCopyId(model.id)}
              className="h-6 px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer transition"
            >
              {copied ? (
                <>
                  <Check className="h-3 w-3 text-[var(--success)]" />
                  <span className="text-[var(--success)]">已复制 ID</span>
                </>
              ) : (
                <>
                  <Copy className="h-3 w-3" />
                  <span>复制 ID</span>
                </>
              )}
            </button>
          </div>
        </div>
      )}
    </div>
  );
});

export function ModelPickerModal({
  appId,
  target = null,
  presentation = "modal",
  uiMode = "developer",
  appName,
  appRunning,
  loggedIn = true,
  apps,
  cliSnapshot = null,
  busyCliKey = null,
  onSelectCliModel,
  onLaunchCliWithModel,
  onInstallCliTool,
  onOpenCliDetail,
  onSwitchToDeveloperMode,
  onClose,
  onSaved,
}: ModelPickerModalProps) {
  const effectiveInitial: ModelSquareTarget | null = target ?? appId;
  const isPage = presentation === "page";
  const isSimpleMode = uiMode === "simple";

  const [activeTarget, setActiveTarget] = useState<ModelSquareTarget>(
    effectiveInitial ?? "dsh-tako",
  );
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [data, setData] = useState<ClientModelsResponse | null>(null);

  const [mode, setMode] = useState<ModelFilterMode>("recommended");
  const [customIds, setCustomIds] = useState<Set<string>>(new Set());
  const [pendingCliModel, setPendingCliModel] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const deferredSearch = useDeferredValue(search);
  const [activeCategory, setActiveCategory] = useState<CategoryFilter>("__all__");
  const [quickFilter, setQuickFilter] = useState<PlazaQuickFilterId>("all");
  const [capabilityFilter, setCapabilityFilter] = useState<ModelCapability | null>(null);
  const [primaryCapTab, setPrimaryCapTab] = useState<string>("chat");
  const [subCapTagFilter, setSubCapTagFilter] = useState<string | null>(null);
  const [simpleShowAll, setSimpleShowAll] = useState<boolean>(false);
  const [showOlderCodex, setShowOlderCodex] = useState(false);
  const [sortBy, setSortBy] = useState<ModelSortBy>("default");
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [expandedId, setExpandedId] = useState<string | null>(null);

  const [currency, setCurrency] = useState<PlazaCurrency>(() =>
    readStoredPlazaCurrency(),
  );
  const [tokenUnit, setTokenUnit] = useState<TokenUnit>(() => readStoredTokenUnit());
  const [priceMode, setPriceMode] = useState<PlazaPriceMode>(() =>
    readStoredPlazaPriceMode(),
  );

  const cacheRef = useRef<Partial<Record<AppId, ClientModelsResponse>>>({});
  const inflightRef = useRef<Partial<Record<AppId, Promise<ClientModelsResponse>>>>({});
  const reqSeqRef = useRef(0);
  const searchInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (effectiveInitial) {
      setActiveTarget(effectiveInitial);
    }
  }, [effectiveInitial]);

  const activeBucket = getBucketForTarget(activeTarget);
  const activeCliId = getCliIdFromTarget(activeTarget);
  const activeFetchAppId: AppId =
    isCliTarget(activeTarget) || activeTarget === "pareto"
      ? "dsh-tako"
      : activeTarget;
  const isPlazaOverview = activeTarget === "dsh-tako";
  const isParetoView = activeTarget === "pareto";
  const isDesktopTarget = activeBucket === "desktop";
  const isCliMode = activeBucket === "cli";

  const cliTools = cliSnapshot?.tools ?? [];
  const activeCliTool = useMemo(
    () => (activeCliId ? cliTools.find((t) => t.id === activeCliId) ?? null : null),
    [activeCliId, cliTools],
  );

  // Reset pending CLI candidate when switching CLI tool or when its saved model updates
  useEffect(() => {
    setPendingCliModel(null);
    setShowOlderCodex(false);
  }, [activeCliId, activeCliTool?.model]);

  const activeClientRunning = useMemo(() => {
    if (!isDesktopTarget) return false;
    const snap = apps?.find((a) => a.id === activeFetchAppId);
    if (snap) return snap.running;
    return activeFetchAppId === appId ? appRunning : false;
  }, [activeFetchAppId, appId, appRunning, apps, isDesktopTarget]);

  const handleSelectCurrency = (next: PlazaCurrency) => {
    setCurrency(next);
    writeStoredPlazaCurrency(next);
  };

  const handleSelectUnit = (next: TokenUnit) => {
    setTokenUnit(next);
    writeStoredTokenUnit(next);
  };

  const handleSelectPriceMode = (next: PlazaPriceMode) => {
    setPriceMode(next);
    writeStoredPlazaPriceMode(next);
  };

  const applyResponse = useCallback((resp: ClientModelsResponse) => {
    setData(resp);
    setMode(resp.filter.mode);
    const seed =
      resp.filter.mode === "custom"
        ? resp.filter.enabledIds
        : resp.models.filter((m) => m.visible).map((m) => m.id);
    setCustomIds(new Set(seed.map((id) => id.toLowerCase())));
  }, []);

  const fetchView = useCallback(
    async (viewApp: AppId, forceRefresh: boolean): Promise<ClientModelsResponse> => {
      if (!forceRefresh) {
        const cached = cacheRef.current[viewApp];
        if (cached) return cached;
        const pending = inflightRef.current[viewApp];
        if (pending) return pending;
      }
      const promise = api.listClientModels(viewApp, forceRefresh);
      inflightRef.current[viewApp] = promise;
      try {
        const resp = await promise;
        cacheRef.current[viewApp] = resp;
        return resp;
      } finally {
        if (inflightRef.current[viewApp] === promise) {
          delete inflightRef.current[viewApp];
        }
      }
    },
    [],
  );

  const loadModels = useCallback(
    async (viewApp: AppId, forceRefresh = false) => {
      const seq = ++reqSeqRef.current;
      if (forceRefresh) {
        cacheRef.current = {};
      } else {
        const cached = cacheRef.current[viewApp];
        if (cached) {
          setError(null);
          setLoading(false);
          applyResponse(cached);
          return;
        }
        setData(null);
      }

      setLoading(true);
      setError(null);
      try {
        const resp = await fetchView(viewApp, forceRefresh);
        cacheRef.current[viewApp] = resp;
        if (seq !== reqSeqRef.current) return;
        applyResponse(resp);
      } catch (err) {
        if (seq !== reqSeqRef.current) return;
        if (!forceRefresh) {
          setData(null);
        }
        setError(String(err));
      } finally {
        if (seq === reqSeqRef.current) {
          setLoading(false);
        }
      }
    },
    [applyResponse, fetchView],
  );

  useEffect(() => {
    if (!effectiveInitial) {
      reqSeqRef.current += 1;
      cacheRef.current = {};
      inflightRef.current = {};
      setLoading(false);
      setData(null);
      setError(null);
      setSearch("");
      setActiveCategory("__all__");
      setQuickFilter("all");
      setCapabilityFilter(null);
      setPrimaryCapTab("chat");
      setSubCapTagFilter(null);
      setSimpleShowAll(false);
      setSortBy("default");
      setExpandedId(null);
      setPendingCliModel(null);
      return;
    }
  }, [effectiveInitial]);

  useEffect(() => {
    if (!effectiveInitial) return;
    if (isSimpleMode && isCliTarget(activeTarget)) {
      setActiveTarget("dsh-tako");
    }
  }, [activeTarget, effectiveInitial, isSimpleMode]);

  useEffect(() => {
    if (!effectiveInitial) return;
    cacheRef.current = {};
    setActiveCategory("__all__");
    setExpandedId(null);
    void loadModels(activeFetchAppId);
  }, [effectiveInitial, activeFetchAppId, uiMode, loadModels]);

  const recommendedSet = useMemo(() => {
    if (!data) return new Set<string>();
    const s = new Set(data.recommendedIds.map((id) => id.toLowerCase()));
    for (const m of data.models) {
      if (m.recommended) s.add(m.id.toLowerCase());
    }
    return s;
  }, [data]);

  const checkedIds = useMemo(() => {
    if (!data) return new Set<string>();
    if (isPlazaOverview) {
      return new Set(data.models.map((m) => m.id.toLowerCase()));
    }
    if (isCliMode && activeCliTool) {
      const targetModel = pendingCliModel ?? activeCliTool.model;
      return new Set([targetModel.toLowerCase()]);
    }
    if (mode === "all") {
      return new Set(data.models.map((m) => m.id.toLowerCase()));
    }
    if (mode === "recommended") {
      const matched = data.models
        .filter((m) => recommendedSet.has(m.id.toLowerCase()))
        .map((m) => m.id.toLowerCase());
      if (matched.length > 0) return new Set(matched);
      return new Set(data.models.slice(0, 3).map((m) => m.id.toLowerCase()));
    }
    return customIds;
  }, [
    activeCliTool,
    customIds,
    data,
    isCliMode,
    isPlazaOverview,
    mode,
    pendingCliModel,
    recommendedSet,
  ]);

  // Track unsaved changes for desktop save indicator dot
  const isDesktopDirty = useMemo(() => {
    if (!isDesktopTarget || !data) return false;
    if (mode !== data.filter.mode) return true;
    if (mode === "custom") {
      const initial = new Set(data.filter.enabledIds.map((id) => id.toLowerCase()));
      if (initial.size !== customIds.size) return true;
      for (const id of customIds) {
        if (!initial.has(id)) return true;
      }
    }
    return false;
  }, [customIds, data, isDesktopTarget, mode]);

  const serverSimpleIdsByApp = useMemo(() => {
    const desktopPresets = data?.clientPresets?.desktop;
    if (!desktopPresets || typeof desktopPresets !== "object") return null;
    const map: Partial<Record<AppId, string[]>> = {};
    for (const appKey of ["antigravity", "claude", "codex", "workbuddy"] as AppId[]) {
      const slot = desktopPresets[appKey] as Record<string, unknown> | undefined;
      const raw = (slot?.featured_models ?? slot?.featuredModels) as unknown;
      if (Array.isArray(raw)) {
        const list = raw
          .filter((x): x is string => typeof x === "string" && x.trim().length > 0)
          .map((x) => x.trim());
        if (list.length > 0) map[appKey] = list;
      }
    }
    return Object.keys(map).length > 0 ? map : null;
  }, [data?.clientPresets]);

  const codexSeriesFold = useMemo(() => {
    if (activeFetchAppId !== "codex" || !data) return null;
    return foldCodexSeries(data.models.map((model) => model.id));
  }, [activeFetchAppId, data]);

  const baseScopedModels = useMemo(() => {
    if (!data) return [];
    // CLI model pickers strictly keep only chat / router models (never video/music/image/TTS)
    const pool = isCliMode ? data.models.filter(isChatOrRouterModel) : data.models;
    if (!isSimpleMode || simpleShowAll || deferredSearch.trim().length > 0) {
      return pool;
    }

    const activePresetMap = serverSimpleIdsByApp ?? SIMPLE_MODE_MODELS_BY_APP;
    if (isDesktopTarget) {
      const targetIds = activePresetMap[activeFetchAppId] ?? SIMPLE_MODE_MODELS_BY_APP[activeFetchAppId] ?? [];
      if (targetIds.length > 0) {
        const allow = new Set(targetIds.map((id) => id.toLowerCase()));
        const exact = pool.filter((m) => allow.has(m.id.toLowerCase()));
        if (exact.length > 0) return exact;
      }
      // Codex simple mode never falls back to every GPT row: an unmatched
      // allowlist still shows only the latest of each series.
      if (activeFetchAppId === "codex" && codexSeriesFold && codexSeriesFold.latestIds.length > 0) {
        const allow = new Set(codexSeriesFold.latestIds.map((id) => id.toLowerCase()));
        if (showOlderCodex) {
          for (const id of codexSeriesFold.foldedIds) allow.add(id.toLowerCase());
        }
        for (const id of checkedIds) {
          if (codexSeriesFold.foldedIds.some((folded) => folded.toLowerCase() === id)) {
            allow.add(id);
          }
        }
        return pool.filter((m) => allow.has(m.id.toLowerCase()));
      }
      const byFamily = pool.filter((m) => {
        if (activeFetchAppId === "antigravity") {
          return isGeminiModel(m) || isClaudeModel(m);
        }
        if (activeFetchAppId === "claude") return isClaudeModel(m);
        if (activeFetchAppId === "codex") return isGptModel(m);
        if (activeFetchAppId === "workbuddy") {
          return isGeminiModel(m) || isClaudeModel(m) || isGptModel(m);
        }
        return true;
      });
      return byFamily.length > 0 ? byFamily : pool;
    }

    const unionSet = serverSimpleIdsByApp
      ? new Set(
          Object.values(serverSimpleIdsByApp)
            .flat()
            .filter((x): x is string => Boolean(x))
            .map((id) => id.toLowerCase()),
        )
      : SIMPLE_MODE_ALL_DEFAULT_IDS;
    const exactUnion = pool.filter((m) => unionSet.has(m.id.toLowerCase()));
    if (exactUnion.length > 0) return exactUnion;
    const familyUnion = pool.filter(
      (m) => isGeminiModel(m) || isClaudeModel(m) || isGptModel(m),
    );
    return familyUnion.length > 0 ? familyUnion : pool;
  }, [
    activeFetchAppId,
    checkedIds,
    codexSeriesFold,
    data,
    deferredSearch,
    isCliMode,
    isDesktopTarget,
    isSimpleMode,
    serverSimpleIdsByApp,
    showOlderCodex,
    simpleShowAll,
  ]);

  const plazaCapabilityTabs = useMemo(() => {
    if (!isPlazaOverview || !data) return [];
    const counts = new Map<string, number>();
    for (const m of baseScopedModels) {
      const p = resolvePrimaryCapabilityOf(m);
      counts.set(p, (counts.get(p) ?? 0) + 1);
    }
    const registry = data.capabilityRegistry ?? [];
    const seen = new Set<string>();
    const tabs: { id: string; label: string; count: number }[] = [];

    // Always lead with Chat (default clean entry) + server-registered open capabilities + any discovered open capabilities
    const defaultOrder = ["chat", "image", "video", "music", "tts", "asr", "search", "systemone"];
    for (const def of registry) {
      const id = def.id === "router" ? "chat" : def.id;
      if (seen.has(id)) continue;
      const count = counts.get(id) ?? 0;
      if (count > 0 || id === "chat") {
        seen.add(id);
        tabs.push({ id, label: def.labelZh || CAPABILITY_LABELS[id] || id, count });
      }
    }
    for (const id of defaultOrder) {
      if (seen.has(id)) continue;
      const count = counts.get(id) ?? 0;
      if (count > 0 || id === "chat") {
        seen.add(id);
        tabs.push({ id, label: CAPABILITY_LABELS[id] || id, count });
      }
    }
    for (const [id, count] of counts.entries()) {
      if (!seen.has(id) && count > 0) {
        seen.add(id);
        tabs.push({ id, label: CAPABILITY_LABELS[id] || id, count });
      }
    }
    tabs.push({ id: "__all__", label: "全部能力", count: baseScopedModels.length });
    return tabs;
  }, [baseScopedModels, data, isPlazaOverview]);

  const scopedModels = useMemo(() => {
    if (!isPlazaOverview) return baseScopedModels;
    if (primaryCapTab === "__all__") return baseScopedModels;
    return baseScopedModels.filter((m) => {
      const p = resolvePrimaryCapabilityOf(m);
      if (primaryCapTab === "audio") return p === "tts" || p === "asr" || p === "audio";
      return p === primaryCapTab;
    });
  }, [baseScopedModels, isPlazaOverview, primaryCapTab]);

  const activeSubCapabilityChips = useMemo(() => {
    if (!isPlazaOverview || primaryCapTab === "__all__") return [];
    const tagLabelMap = new Map<string, string>();
    for (const td of data?.capabilityTagRegistry ?? []) {
      tagLabelMap.set(td.id, td.labelZh);
    }
    const counts = new Map<string, number>();
    for (const m of scopedModels) {
      for (const tag of deriveModelSubCapabilityTags(m)) {
        if (primaryCapTab === "chat" && tag.includes(".")) continue;
        if (
          primaryCapTab !== "chat" &&
          !tag.startsWith(`${primaryCapTab}.`) &&
          !(primaryCapTab === "audio" && (tag.startsWith("tts.") || tag.startsWith("asr.")))
        ) {
          continue;
        }
        counts.set(tag, (counts.get(tag) ?? 0) + 1);
      }
    }
    return Array.from(counts.entries())
      .map(([id, count]) => ({
        id,
        label: tagLabelMap.get(id) ?? SUB_CAPABILITY_TAG_LABELS[id] ?? id.split(".").pop() ?? id,
        count,
      }))
      .sort((a, b) => b.count - a.count || a.id.localeCompare(b.id));
  }, [data?.capabilityTagRegistry, isPlazaOverview, primaryCapTab, scopedModels]);

  const paretoData = useMemo(
    () => buildModelPareto(data?.models ?? []),
    [data],
  );

  const quickFilterCounts = useMemo(() => {
    const counts: Record<PlazaQuickFilterId, number> = {
      all: 0,
      pareto: 0,
      promo: 0,
      cheap: 0,
      code: 0,
      long: 0,
      image: 0,
    };
    if (!data) return counts;
    for (const m of scopedModels) {
      for (const qId of ALL_QUICK_FILTER_IDS) {
        if (qId === "pareto") {
          if (paretoData.frontierIds.has(m.id.toLowerCase())) {
            counts.pareto += 1;
          }
        } else if (matchesPlazaQuickFilter(m, qId)) {
          counts[qId] += 1;
        }
      }
    }
    return counts;
  }, [data, paretoData.frontierIds, scopedModels]);

  const familyStats = useMemo(() => {
    if (!data) return [];
    const map = new Map<string, { family: string; total: number; checked: number }>();
    for (const m of scopedModels) {
      const cur = map.get(m.family) ?? { family: m.family, total: 0, checked: 0 };
      cur.total += 1;
      if (checkedIds.has(m.id.toLowerCase())) cur.checked += 1;
      map.set(m.family, cur);
    }
    return Array.from(map.values());
  }, [checkedIds, data, scopedModels]);

  const filteredModels = useMemo(() => {
    if (!data) return [];
    const q = deferredSearch.trim().toLowerCase();
    const matched = scopedModels.filter((m) => {
      if (quickFilter === "pareto") {
        if (!paretoData.frontierIds.has(m.id.toLowerCase())) return false;
      } else if (!matchesPlazaQuickFilter(m, quickFilter)) {
        return false;
      }
      if (capabilityFilter && !(m.capabilities ?? []).includes(capabilityFilter)) {
        return false;
      }
      if (subCapTagFilter && !deriveModelSubCapabilityTags(m).includes(subCapTagFilter)) {
        return false;
      }
      if (activeCategory === "__selected__") {
        if (!checkedIds.has(m.id.toLowerCase())) return false;
      } else if (activeCategory !== "__all__" && m.family !== activeCategory) {
        return false;
      }
      if (!q) return true;
      return (
        m.id.toLowerCase().includes(q) ||
        m.displayName.toLowerCase().includes(q) ||
        m.family.toLowerCase().includes(q) ||
        (m.vendorName ?? "").toLowerCase().includes(q) ||
        m.description.toLowerCase().includes(q) ||
        (m.tags ?? []).some((t) => t.toLowerCase().includes(q)) ||
        deriveModelSubCapabilityTags(m).some((t) => t.toLowerCase().includes(q))
      );
    });

    const foldedKeys = new Set(
      (codexSeriesFold?.foldedIds ?? []).map((id) => id.toLowerCase()),
    );
    const visible = matched.filter((m) => {
      if (activeFetchAppId !== "codex" || foldedKeys.size === 0) return true;
      const key = m.id.toLowerCase();
      if (!foldedKeys.has(key)) return true;
      // Search, an explicit expand, or an already-selected older model keeps
      // the row visible. Nothing here rewrites the saved selection.
      if (q || showOlderCodex || checkedIds.has(key)) return true;
      return false;
    });

    if (sortBy === "default") return visible;

    const indexed = visible.map((item, idx) => ({ item, idx }));
    if (sortBy === "rank") {
      indexed.sort((a, b) => {
        const ra =
          a.item.aihotRank != null && a.item.aihotRank > 0
            ? a.item.aihotRank
            : null;
        const rb =
          b.item.aihotRank != null && b.item.aihotRank > 0
            ? b.item.aihotRank
            : null;
        if (ra == null && rb == null) return a.idx - b.idx;
        if (ra == null) return 1;
        if (rb == null) return -1;
        return ra !== rb ? ra - rb : a.idx - b.idx;
      });
    } else if (sortBy === "price") {
      indexed.sort((a, b) => {
        const pa = getEffectiveSortPrice(a.item, priceMode);
        const pb = getEffectiveSortPrice(b.item, priceMode);
        if (pa == null && pb == null) return a.idx - b.idx;
        if (pa == null) return 1;
        if (pb == null) return -1;
        return pa !== pb ? pa - pb : a.idx - b.idx;
      });
    } else if (sortBy === "speed") {
      indexed.sort((a, b) => {
        const sa = a.item.avgTps != null && a.item.avgTps > 0 ? a.item.avgTps : null;
        const sb = b.item.avgTps != null && b.item.avgTps > 0 ? b.item.avgTps : null;
        if (sa == null && sb == null) return a.idx - b.idx;
        if (sa == null) return 1;
        if (sb == null) return -1;
        return sb !== sa ? sb - sa : a.idx - b.idx;
      });
    }
    return indexed.map((entry) => entry.item);
  }, [
    activeCategory,
    activeFetchAppId,
    capabilityFilter,
    checkedIds,
    codexSeriesFold,
    data,
    deferredSearch,
    paretoData.frontierIds,
    priceMode,
    quickFilter,
    scopedModels,
    showOlderCodex,
    sortBy,
    subCapTagFilter,
  ]);

  // Semantic grouping in default browsing view (Opus spec: 日常首选 / 难题进阶 / 更多模型 + CLI active default pinned)
  const displayGroups = useMemo(() => {
    const activeDefaultKey =
      isCliMode && activeCliTool ? activeCliTool.model.toLowerCase() : null;

    const pinnedModel =
      activeDefaultKey
        ? filteredModels.find((m) => m.id.toLowerCase() === activeDefaultKey) ?? null
        : null;
    const rest = pinnedModel
      ? filteredModels.filter((m) => m.id.toLowerCase() !== activeDefaultKey)
      : filteredModels;

    const shouldSemanticGroup =
      sortBy === "default" &&
      quickFilter === "all" &&
      !capabilityFilter &&
      activeCategory === "__all__" &&
      !deferredSearch.trim() &&
      rest.length > 0;

    const groups: {
      id: string;
      title?: string;
      subtitle?: string;
      models: ClientModelOption[];
    }[] = [];

    if (pinnedModel) {
      groups.push({
        id: "cli-default",
        title: "当前默认",
        subtitle: activeCliTool ? `${CLI_TOOL_SHORT_NAMES[activeCliTool.id]} 正在使用` : undefined,
        models: [pinnedModel],
      });
    }

    if (!shouldSemanticGroup) {
      if (rest.length > 0) {
        groups.push({
          id: "flat",
          models: rest,
        });
      }
      return groups;
    }

    const daily: ClientModelOption[] = [];
    const advanced: ClientModelOption[] = [];
    const others: ClientModelOption[] = [];

    for (const m of rest) {
      if (isGeminiModel(m)) {
        daily.push(m);
      } else if (isClaudeModel(m)) {
        advanced.push(m);
      } else {
        others.push(m);
      }
    }

    if (daily.length > 0) {
      groups.push({
        id: "daily",
        title: "日常首选",
        subtitle: "高性价比，覆盖大多数日常任务",
        models: daily,
      });
    }
    if (advanced.length > 0) {
      groups.push({
        id: "advanced",
        title: "难题进阶",
        subtitle: "复杂推理与长链路编程",
        models: advanced,
      });
    }
    if (others.length > 0) {
      groups.push({
        id: "others",
        title: daily.length > 0 || advanced.length > 0 ? "更多模型" : undefined,
        subtitle:
          daily.length > 0 || advanced.length > 0
            ? "其他主流厂商与专长模型"
            : undefined,
        models: others,
      });
    }
    return groups;
  }, [
    activeCategory,
    activeCliTool,
    capabilityFilter,
    deferredSearch,
    filteredModels,
    isCliMode,
    quickFilter,
    sortBy,
  ]);

  const handleSelectMode = (nextMode: ModelFilterMode) => {
    if (!data || !isDesktopTarget) return;
    if (nextMode === "custom" && mode !== "custom") {
      setCustomIds(new Set(checkedIds));
    }
    setMode(nextMode);
  };

  const handleCopyId = useCallback((modelId: string) => {
    try {
      void navigator.clipboard?.writeText(modelId);
      setCopiedId(modelId);
      window.setTimeout(() => {
        setCopiedId((prev) => (prev === modelId ? null : prev));
      }, 1200);
    } catch {
      // ignore clipboard failure
    }
  }, []);

  const selectionStateRef = useRef({
    activeBucket,
    activeCliTool,
    isSimpleMode,
    mode,
    customIds,
    checkedIds,
    onSelectCliModel,
  });
  selectionStateRef.current = {
    activeBucket,
    activeCliTool,
    isSimpleMode,
    mode,
    customIds,
    checkedIds,
    onSelectCliModel,
  };

  const handleRowClick = useCallback((modelId: string) => {
    const {
      activeBucket: bucket,
      activeCliTool: cliTool,
      isSimpleMode: simple,
      mode: curMode,
      customIds: curCustom,
      checkedIds: curChecked,
    } = selectionStateRef.current;

    if (bucket === "plaza" || (bucket === "desktop" && simple)) {
      setExpandedId((prev) => (prev === modelId ? null : modelId));
      return;
    }

    if (bucket === "cli") {
      if (cliTool && cliTool.model.toLowerCase() === modelId.toLowerCase()) {
        setPendingCliModel(null);
      } else {
        setPendingCliModel(modelId);
      }
      return;
    }

    const key = modelId.toLowerCase();
    const baseSet = curMode === "custom" ? new Set(curCustom) : new Set(curChecked);
    if (baseSet.has(key)) {
      if (baseSet.size <= 1) return;
      baseSet.delete(key);
    } else {
      baseSet.add(key);
    }
    setMode("custom");
    setCustomIds(baseSet);
  }, []);

  const handleRowDoubleClick = useCallback((modelId: string) => {
    const { activeBucket: bucket, activeCliTool: cliTool, onSelectCliModel: selectCli } =
      selectionStateRef.current;
    if (bucket === "cli" && cliTool) {
      selectCli?.(cliTool.id, modelId);
      setPendingCliModel(null);
    }
  }, []);

  const handleToggleExpand = useCallback((modelId: string) => {
    setExpandedId((prev) => (prev === modelId ? null : modelId));
  }, []);

  const handleQuickApplyCli = useCallback(
    (toolId: CliToolId, modelId: string, launchNow: boolean) => {
      if (launchNow) {
        onLaunchCliWithModel?.(toolId, modelId);
      } else {
        onSelectCliModel?.(toolId, modelId);
      }
    },
    [onLaunchCliWithModel, onSelectCliModel],
  );

  const handleSelectQuickFilter = (
    id: Extract<PlazaQuickFilterId, "all" | "pareto" | "promo" | "cheap" | "long">,
  ) => {
    if (id === "all") {
      setQuickFilter("all");
      setCapabilityFilter(null);
      setSubCapTagFilter(null);
      if (isPlazaOverview) setPrimaryCapTab("__all__");
      if (activeCategory === "__selected__") setActiveCategory("__all__");
      return;
    }
    setQuickFilter((prev) => (prev === id ? "all" : id));
  };

  const handleSelectCapability = (cap: (typeof CAPABILITY_FILTERS)[number]) => {
    setSubCapTagFilter(null);
    if (isPlazaOverview && ["chat", "image", "video", "audio"].includes(cap.id)) {
      setPrimaryCapTab(cap.id);
    }
    if (cap.quickTestId) {
      const targetQuick: PlazaQuickFilterId = cap.quickTestId;
      setCapabilityFilter(null);
      if (isPlazaOverview && targetQuick === "image") {
        setPrimaryCapTab("image");
      }
      setQuickFilter((prev) => (prev === targetQuick ? "all" : targetQuick));
      return;
    }
    if (quickFilter === "code" || quickFilter === "image") {
      setQuickFilter("all");
    }
    setCapabilityFilter((prev) => (prev === cap.id ? null : cap.id));
  };

  const visibleUnselectedCount = useMemo(
    () =>
      filteredModels.filter((m) => !checkedIds.has(m.id.toLowerCase())).length,
    [checkedIds, filteredModels],
  );

  const handleBatchToggleFiltered = () => {
    if (!data || !isDesktopTarget || filteredModels.length === 0) return;
    const next = new Set(mode === "custom" ? customIds : checkedIds);
    if (visibleUnselectedCount > 0) {
      for (const m of filteredModels) next.add(m.id.toLowerCase());
    } else {
      const visibleKeys = new Set(filteredModels.map((m) => m.id.toLowerCase()));
      const remaining = Array.from(next).filter((id) => !visibleKeys.has(id));
      if (remaining.length === 0) {
        const keep = filteredModels[0]?.id.toLowerCase();
        next.clear();
        if (keep) next.add(keep);
      } else {
        for (const k of visibleKeys) next.delete(k);
      }
    }
    setMode("custom");
    setCustomIds(next);
  };

  const handleResetDefault = () => {
    if (isPlazaOverview || isCliMode) {
      setQuickFilter("all");
      setCapabilityFilter(null);
      setSearch("");
      setActiveCategory("__all__");
      setSortBy("default");
      return;
    }
    const defaultMode: ModelFilterMode =
      activeFetchAppId === "claude" || activeFetchAppId === "workbuddy"
        ? "recommended"
        : "all";
    setMode(defaultMode);
    if (data) {
      setCustomIds(new Set(recommendedSet));
    }
  };

  const handleSave = useCallback(
    async (restartNow: boolean) => {
      if (!data || !isDesktopTarget) return;
      setSaving(true);
      setError(null);
      try {
        const orderedIds = data.models
          .filter((m) => checkedIds.has(m.id.toLowerCase()))
          .map((m) => m.id);
        if (orderedIds.length === 0) {
          setError("请至少保留 1 个展示模型");
          setSaving(false);
          return;
        }
        const payload: ClientModelFilter = {
          mode,
          enabledIds: orderedIds,
        };
        const nextState = await api.saveClientModelFilter(activeFetchAppId, payload);
        delete cacheRef.current[activeFetchAppId];
        let restarted = false;
        if (restartNow) {
          await api.restartApp(activeFetchAppId);
          restarted = true;
        }
        onSaved(activeFetchAppId, nextState, restarted);
      } catch (err) {
        setError(String(err));
      } finally {
        setSaving(false);
      }
    },
    [activeFetchAppId, checkedIds, data, isDesktopTarget, mode, onSaved],
  );

  // Keyboard shortcuts: Cmd/Ctrl+F search, Cmd/Ctrl+S save (desktop), Escape
  useEffect(() => {
    if (!effectiveInitial) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s" && isDesktopTarget) {
        e.preventDefault();
        if (!saving && data && checkedIds.size > 0) {
          void handleSave(false);
        }
        return;
      }
      if (e.key === "Escape") {
        if (expandedId) {
          setExpandedId(null);
          return;
        }
        if (!isPage && !saving) {
          onClose();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [checkedIds.size, data, effectiveInitial, expandedId, handleSave, isDesktopTarget, isPage, onClose, saving]);

  if (!effectiveInitial) return null;

  const isAuthMissingError =
    Boolean(error) &&
    (error!.includes("尚未登录") ||
      error!.includes("未配置 API Key") ||
      error!.includes("API Key"));

  const showBucketSwitcher =
    isPage || effectiveInitial === "dsh-tako" || effectiveInitial === "pareto";
  const effectiveCliTargetModel =
    pendingCliModel ?? activeCliTool?.model ?? "";
  const hasCliCandidateChange = Boolean(
    activeCliTool &&
      pendingCliModel &&
      pendingCliModel.toLowerCase() !== activeCliTool.model.toLowerCase(),
  );
  const agySlotExceeded = activeFetchAppId === "antigravity" && checkedIds.size > 32;
  const activeDesktopLabel =
    DESKTOP_TABS.find((t) => t.id === activeFetchAppId)?.shortLabel ??
    appName ??
    activeFetchAppId;

  const surface = (
    <div
      data-testid="model-square-surface"
      onClick={(e) => e.stopPropagation()}
      className={
        isPage
          ? "w-full flex-1 min-h-0 flex flex-col bg-[var(--bg-card)] overflow-hidden"
          : "w-full max-w-[820px] h-[min(620px,90vh)] rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] flex flex-col overflow-hidden"
      }
    >
      {/* Top Bar (~44px): Scope / Target / Search / Refresh */}
      <div className="min-h-[44px] px-3.5 py-1.5 border-b border-[var(--border)] bg-[var(--bg-card)] flex flex-wrap items-center justify-between gap-2 shrink-0">
        <div className="flex flex-wrap items-center gap-1.5 min-w-0 flex-1">
          {showBucketSwitcher ? (
            <>
              <div
                className="tako-tab-seg tako-tab-seg-sm shrink-0"
                role="tablist"
                aria-label="模型广场视角"
              >
                <button
                  type="button"
                  role="tab"
                  data-testid="plaza-bucket-plaza"
                  data-active={activeBucket === "plaza" ? "true" : "false"}
                  data-tone="accent"
                  disabled={saving}
                  onClick={() => setActiveTarget("dsh-tako")}
                  className="tako-tab-seg-btn"
                >
                  <Sparkles className="h-3 w-3" />
                  <span>总览</span>
                </button>
                <button
                  type="button"
                  role="tab"
                  data-testid="plaza-bucket-pareto"
                  data-active={activeBucket === "pareto" ? "true" : "false"}
                  data-tone="accent"
                  disabled={saving}
                  onClick={() => setActiveTarget("pareto")}
                  className="tako-tab-seg-btn"
                >
                  <TrendingUp className="h-3 w-3" />
                  <span>帕累托榜</span>
                </button>
                <button
                  type="button"
                  role="tab"
                  data-testid="plaza-bucket-desktop"
                  data-active={activeBucket === "desktop" ? "true" : "false"}
                  data-tone="accent"
                  disabled={saving}
                  onClick={() => {
                    if (activeBucket !== "desktop") setActiveTarget("claude");
                  }}
                  className="tako-tab-seg-btn"
                >
                  <span>桌面端</span>
                </button>
                {!isSimpleMode && cliTools.length > 0 && (
                  <button
                    type="button"
                    role="tab"
                    data-testid="plaza-bucket-cli"
                    data-active={activeBucket === "cli" ? "true" : "false"}
                    data-tone="accent"
                    disabled={saving}
                    onClick={() => {
                      if (activeBucket !== "cli") {
                        setActiveTarget(`cli:${cliTools[0].id}`);
                      }
                    }}
                    className="tako-tab-seg-btn"
                  >
                    <Terminal className="h-3 w-3" />
                    <span>CLI</span>
                  </button>
                )}
              </div>

              {/* Sub-target chips (compact, zero horizontal scrollbar clipping) */}
              {activeBucket === "desktop" && (
                <div className="tako-tab-seg tako-tab-seg-sm flex-wrap">
                  {DESKTOP_TABS.map((tab) => (
                    <button
                      key={tab.id}
                      type="button"
                      data-testid={`plaza-target-${tab.id}`}
                      data-active={activeTarget === tab.id ? "true" : "false"}
                      data-tone="accent"
                      disabled={saving}
                      onClick={() => setActiveTarget(tab.id)}
                      className="tako-tab-seg-btn !px-2"
                    >
                      <AppBrandIcon
                        appId={tab.id}
                        className="h-3.5 w-3.5 rounded-[4px]"
                      />
                      <span>{tab.shortLabel}</span>
                    </button>
                  ))}
                </div>
              )}

              {activeBucket === "cli" && (
                <div className="tako-tab-seg tako-tab-seg-sm flex-wrap">
                  {cliTools.map((cli) => {
                    const tKey: CliDetailRoute = `cli:${cli.id}`;
                    return (
                      <button
                        key={cli.id}
                        type="button"
                        data-testid={`plaza-target-${cli.id}`}
                        data-active={activeTarget === tKey ? "true" : "false"}
                        data-tone="accent"
                        onClick={() => setActiveTarget(tKey)}
                        className="tako-tab-seg-btn !px-1.5 !gap-1"
                      >
                        <CliToolIcon
                          toolId={cli.id}
                          className="h-3.5 w-3.5 rounded-[4px]"
                          showBadge={false}
                        />
                        <span>{CLI_TOOL_SHORT_NAMES[cli.id]}</span>
                        {cli.installed && (
                          <span className="h-1.5 w-1.5 rounded-full bg-[var(--success)]" />
                        )}
                      </button>
                    );
                  })}
                </div>
              )}
            </>
          ) : (
            <div className="flex items-center gap-2 min-w-0">
              {isCliMode && activeCliTool ? (
                <CliToolIcon toolId={activeCliTool.id} className="h-5 w-5" />
              ) : (
                <AppBrandIcon appId={activeFetchAppId} className="h-5 w-5" />
              )}
              <span className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                为{" "}
                {isCliMode && activeCliTool
                  ? activeCliTool.name
                  : appName || activeDesktopLabel}{" "}
                选择模型
              </span>
            </div>
          )}
        </div>

        {/* Right: Compact Search + Refresh + Modal Close */}
        <div className="flex items-center gap-1.5 shrink-0 ml-auto">
          <div className="relative w-[132px] min-[880px]:w-[164px]">
            <Search className="h-3.5 w-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              ref={searchInputRef}
              type="text"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="搜索模型 ⌘F"
              className="w-full h-7 pl-7 pr-6 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)]/70 focus:bg-[var(--bg-card)] text-[11.5px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none focus:border-[var(--accent)] transition"
            />
            {search && (
              <button
                type="button"
                onClick={() => setSearch("")}
                aria-label="清空搜索"
                className="absolute right-1.5 top-1/2 -translate-y-1/2 text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"
              >
                <X className="h-3 w-3" />
              </button>
            )}
          </div>

          <button
            type="button"
            disabled={loading || saving}
            onClick={() => void loadModels(activeFetchAppId, true)}
            title="重新同步网关最新模型与实付价格"
            className="h-7 w-7 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] flex items-center justify-center transition cursor-pointer disabled:opacity-50 shrink-0"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
          </button>

          {!isPage && (
            <button
              type="button"
              disabled={saving}
              onClick={onClose}
              aria-label="关闭"
              className="h-7 w-7 rounded-[8px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] flex items-center justify-center cursor-pointer shrink-0"
            >
              <X className="h-4 w-4" />
            </button>
          )}
        </div>
      </div>

      {/* Main Split Workspace: Pareto Board OR Unified Left Filter Rail + Model List */}
      {isParetoView ? (
        <ParetoBoardView
          models={data?.models ?? []}
          loading={loading}
          searchQuery={deferredSearch}
          currency={currency}
          tokenUnit={tokenUnit}
          isSimpleMode={isSimpleMode}
          simpleDefaultIds={SIMPLE_MODE_ALL_DEFAULT_IDS}
          cliTools={isSimpleMode ? [] : cliTools}
          copiedId={copiedId}
          onChangeCurrency={handleSelectCurrency}
          onChangeTokenUnit={handleSelectUnit}
          onCopyId={handleCopyId}
          onQuickApplyCli={handleQuickApplyCli}
          onRefresh={() => void loadModels("dsh-tako", true)}
        />
      ) : (
      <div className="flex-1 min-h-0 flex overflow-hidden">
        {/* Left Unified Filter Sidebar (Shortcuts · Capabilities · Vendors) */}
        <aside className="hidden min-[600px]:flex w-[142px] min-[860px]:w-[152px] shrink-0 border-r border-[var(--border)] bg-[var(--bg-canvas)]/60 p-2 overflow-y-auto subtle-scroll flex-col gap-0.5">
          {/* Group 1: Shortcuts (context-aware on non-chat media tabs) */}
          <div className="px-2 pb-1 pt-0.5 text-[10.5px] font-semibold text-[var(--text-muted)]">
            快捷
          </div>
          {SIDEBAR_QUICK_FILTERS.filter((qf) => {
            const isNonChatMediaTab =
              isPlazaOverview &&
              primaryCapTab !== "chat" &&
              primaryCapTab !== "__all__";
            if (isNonChatMediaTab && (qf.id === "pareto" || qf.id === "long")) {
              return false;
            }
            return true;
          }).map((qf) => {
            const active =
              qf.id === "all"
                ? quickFilter === "all" &&
                  !capabilityFilter &&
                  activeCategory !== "__selected__"
                : quickFilter === qf.id;
            const count =
              qf.id === "all"
                ? scopedModels.length
                : quickFilterCounts[qf.id];
            return (
              <button
                key={qf.id}
                type="button"
                data-testid={`plaza-quick-${qf.id}`}
                onClick={() => handleSelectQuickFilter(qf.id)}
                className={`w-full px-2 py-1.5 rounded-[8px] flex items-center justify-between gap-1.5 text-[11.5px] transition cursor-pointer ${
                  active
                    ? "bg-[var(--bg-card)] text-[var(--text-primary)] font-semibold shadow-[var(--shadow-segment)] border border-[var(--border)]"
                    : "border border-transparent text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]/70"
                }`}
              >
                <span className="inline-flex items-center gap-1.5 min-w-0">
                  {qf.id === "all" ? (
                    <LayoutGrid className="h-3.5 w-3.5 text-[var(--text-muted)] shrink-0" />
                  ) : qf.id === "pareto" ? (
                    <TrendingUp className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
                  ) : qf.id === "promo" ? (
                    <Flame className="h-3.5 w-3.5 text-[var(--warning)] shrink-0" />
                  ) : qf.id === "cheap" ? (
                    <Percent className="h-3.5 w-3.5 text-[var(--success)] shrink-0" />
                  ) : (
                    <Layers className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
                  )}
                  <span className="truncate">{qf.label}</span>
                </span>
                {data && (
                  <span className="tabular-nums text-[10.5px] text-[var(--text-muted)] shrink-0">
                    {count}
                  </span>
                )}
              </button>
            );
          })}

          {isDesktopTarget && !isSimpleMode && (
            <button
              type="button"
              onClick={() =>
                setActiveCategory((prev) =>
                  prev === "__selected__" ? "__all__" : "__selected__",
                )
              }
              className={`w-full px-2 py-1.5 rounded-[8px] flex items-center justify-between gap-1.5 text-[11.5px] transition cursor-pointer ${
                activeCategory === "__selected__"
                  ? "bg-[var(--bg-card)] text-[var(--text-primary)] font-semibold shadow-[var(--shadow-segment)] border border-[var(--border)]"
                  : "border border-transparent text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]/70"
              }`}
            >
              <span className="inline-flex items-center gap-1.5 min-w-0">
                <CheckCircle2 className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
                <span className="truncate">仅看已选</span>
              </span>
              {data && (
                <span className="tabular-nums text-[10.5px] font-medium text-[var(--accent)] shrink-0">
                  {checkedIds.size}
                </span>
              )}
            </button>
          )}

          {/* Group 2: Capabilities (hidden on scoped non-chat media tabs where top dock + sub-capability bar own filtering) */}
          {(!isPlazaOverview ||
            primaryCapTab === "chat" ||
            primaryCapTab === "__all__") && (
            <>
              <div className="mt-2 mb-1 px-2 flex items-center justify-between">
                <span className="text-[10.5px] font-semibold text-[var(--text-muted)]">
                  能力
                </span>
                {(capabilityFilter ||
                  quickFilter === "code" ||
                  quickFilter === "image") && (
                  <button
                    type="button"
                    onClick={() => {
                      setCapabilityFilter(null);
                      if (quickFilter === "code" || quickFilter === "image") {
                        setQuickFilter("all");
                      }
                    }}
                    className="text-[10px] text-[var(--accent)] hover:underline cursor-pointer"
                  >
                    清除
                  </button>
                )}
              </div>
              <div className="grid grid-cols-2 gap-1 px-0.5">
                {CAPABILITY_FILTERS.map((cap) => {
                  const active = cap.quickTestId
                    ? quickFilter === cap.quickTestId
                    : capabilityFilter === cap.id;
                  return (
                    <button
                      key={cap.id}
                      type="button"
                      data-testid={
                        cap.quickTestId
                          ? `plaza-quick-${cap.quickTestId}`
                          : undefined
                      }
                      onClick={() => handleSelectCapability(cap)}
                      className={`h-6 rounded-[6px] text-[11px] transition cursor-pointer border ${
                        active
                          ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent)] font-medium"
                          : "bg-[var(--bg-card)]/75 border-[var(--border)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-card)]"
                      }`}
                    >
                      {cap.label}
                    </button>
                  );
                })}
              </div>
            </>
          )}

          {/* Group 3: Vendors */}
          {familyStats.length > 0 && (
            <>
              <div className="mt-2.5 mb-1 px-2 flex items-center justify-between">
                <span className="text-[10.5px] font-semibold text-[var(--text-muted)]">
                  厂商
                </span>
                {activeCategory !== "__all__" && activeCategory !== "__selected__" && (
                  <button
                    type="button"
                    onClick={() => setActiveCategory("__all__")}
                    className="text-[10px] text-[var(--accent)] hover:underline cursor-pointer"
                  >
                    全部
                  </button>
                )}
              </div>

              {familyStats.map((stat) => {
                const active = activeCategory === stat.family;
                return (
                  <button
                    key={stat.family}
                    type="button"
                    onClick={() =>
                      setActiveCategory(active ? "__all__" : stat.family)
                    }
                    className={`w-full px-2 py-1.5 rounded-[8px] flex items-center justify-between gap-1.5 text-[11.5px] transition cursor-pointer ${
                      active
                        ? "bg-[var(--bg-card)] text-[var(--text-primary)] font-semibold shadow-[var(--shadow-segment)] border border-[var(--border)]"
                        : "border border-transparent text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]/70"
                    }`}
                  >
                    <span className="inline-flex items-center gap-1.5 min-w-0">
                      <ModelFamilyIcon family={stat.family} size="sm" />
                      <span className="truncate">{stat.family}</span>
                    </span>
                    <span
                      className={`tabular-nums text-[10.5px] shrink-0 ${
                        isDesktopTarget && !isSimpleMode && stat.checked > 0
                          ? "text-[var(--accent)] font-medium"
                          : "text-[var(--text-muted)]"
                      }`}
                    >
                      {isDesktopTarget && !isSimpleMode
                        ? `${stat.checked}/${stat.total}`
                        : stat.total}
                    </span>
                  </button>
                );
              })}
            </>
          )}
        </aside>

        {/* Right List Column: Sticky List Header (~34px) + Single-Column Grouped Rows */}
        <div className="flex-1 min-w-0 min-h-0 flex flex-col overflow-hidden bg-[var(--bg-canvas)]/35">
          {/* Open Capability Registry Dock + Attached Sub-Capability Tag Chips (aligned with Web Model Square) */}
          {isPlazaOverview && plazaCapabilityTabs.length > 1 && (
            <div className="px-3.5 py-2 border-b border-[var(--border)] bg-[var(--bg-card)]/95 backdrop-blur-sm flex flex-col gap-1.5 shrink-0">
              <div className="flex items-center gap-0.5 p-0.5 rounded-[10px] border border-[var(--border)] bg-[var(--bg-canvas)]/75 overflow-x-auto subtle-scroll">
                {plazaCapabilityTabs.map((tab) => {
                  const active = primaryCapTab === tab.id;
                  const TabIcon = PRIMARY_CAPABILITY_ICONS[tab.id] ?? Sparkles;
                  return (
                    <button
                      key={tab.id}
                      type="button"
                      data-testid={`plaza-cap-tab-${tab.id}`}
                      onClick={() => {
                        setPrimaryCapTab(tab.id);
                        setSubCapTagFilter(null);
                        setCapabilityFilter(null);
                        if (
                          tab.id !== "chat" &&
                          tab.id !== "__all__" &&
                          (quickFilter === "pareto" ||
                            quickFilter === "long" ||
                            quickFilter === "code" ||
                            (quickFilter === "image" && tab.id !== "image"))
                        ) {
                          setQuickFilter("all");
                        }
                      }}
                      className={`h-6 px-2 rounded-[8px] text-[11.5px] whitespace-nowrap inline-flex items-center gap-1 transition-all cursor-pointer shrink-0 ${
                        active
                          ? "bg-[var(--accent)] text-white font-semibold shadow-xs"
                          : "bg-transparent text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]/80"
                      }`}
                    >
                      <TabIcon className="h-3 w-3 shrink-0 opacity-85" />
                      <span>{tab.label}</span>
                      <span
                        className={`rounded px-1 py-px font-mono text-[10px] tabular-nums ${
                          active
                            ? "bg-white/20 text-white"
                            : "bg-[var(--bg-subtle)] text-[var(--text-muted)]"
                        }`}
                      >
                        {tab.count}
                      </span>
                    </button>
                  );
                })}
              </div>
              {activeSubCapabilityChips.length > 0 && (
                <div className="flex items-center gap-1 overflow-x-auto subtle-scroll px-0.5">
                  <span className="inline-flex items-center gap-1 text-[10.5px] font-medium text-[var(--text-muted)] mr-0.5 shrink-0">
                    <Sparkles className="h-3 w-3 opacity-75" />
                    <span>细分能力</span>
                  </span>
                  {activeSubCapabilityChips.map((chip) => {
                    const active = subCapTagFilter === chip.id;
                    return (
                      <button
                        key={chip.id}
                        type="button"
                        onClick={() => setSubCapTagFilter(active ? null : chip.id)}
                        className={`h-5 px-2 rounded-full text-[10.5px] whitespace-nowrap inline-flex items-center gap-1 transition cursor-pointer border ${
                          active
                            ? "bg-[var(--accent)] border-[var(--accent)] text-white font-medium"
                            : "bg-[var(--bg-canvas)]/80 border-[var(--border)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                        }`}
                      >
                        <span>{chip.label}</span>
                        <span className="opacity-75 tabular-nums">{chip.count}</span>
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
          )}

          {/* Sticky List Control Header (Sort on left, Price Column Controls on right) */}
          <div className="min-h-[36px] px-3.5 py-1.5 border-b border-[var(--border)] bg-[var(--bg-card)] flex flex-wrap items-center justify-between gap-2 shrink-0">
            <div className="flex items-center gap-2 shrink-0">
              <span className="text-[11.5px] font-medium text-[var(--text-muted)] tabular-nums whitespace-nowrap">
                {data ? `${filteredModels.length} 个模型` : "加载中..."}
              </span>
              {isSimpleMode && !deferredSearch.trim() && (
                <button
                  type="button"
                  onClick={() => setSimpleShowAll((prev) => !prev)}
                  className="h-6 px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-canvas)]/70 hover:bg-[var(--bg-subtle)] text-[10.5px] text-[var(--accent)] font-medium transition cursor-pointer whitespace-nowrap"
                >
                  {simpleShowAll ? "返回精选推荐" : "展开全部模型"}
                </button>
              )}
              {activeFetchAppId === "codex" &&
                (codexSeriesFold?.foldedIds.length ?? 0) > 0 &&
                !deferredSearch.trim() && (
                  <button
                    type="button"
                    data-testid="codex-older-models-toggle"
                    onClick={() => setShowOlderCodex((prev) => !prev)}
                    className="h-6 px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-canvas)]/70 hover:bg-[var(--bg-subtle)] text-[10.5px] text-[var(--accent)] font-medium transition cursor-pointer whitespace-nowrap"
                  >
                    {showOlderCodex
                      ? "收起旧版模型"
                      : `展开旧版模型 (${codexSeriesFold?.foldedIds.length ?? 0})`}
                  </button>
                )}

              <div className="tako-tab-seg tako-tab-seg-sm">
                {(
                  [
                    { id: "default", label: "推荐" },
                    { id: "rank", label: "能力榜" },
                    { id: "price", label: "价格" },
                    { id: "speed", label: "速度" },
                  ] as const
                ).map((item) => (
                  <button
                    key={item.id}
                    type="button"
                    data-active={sortBy === item.id ? "true" : "false"}
                    data-tone="accent"
                    onClick={() => setSortBy(item.id)}
                    className="tako-tab-seg-btn"
                  >
                    {item.label}
                  </button>
                ))}
              </div>
            </div>

            {/* Pricing Controls aligned above right price column */}
            <div className="flex items-center gap-1.5 shrink-0">
              <div
                className="tako-tab-seg tako-tab-seg-sm"
                title="切换实付均价或输入/输出明细"
              >
                <button
                  type="button"
                  data-testid="plaza-price-mode-avg"
                  data-active={priceMode === "avg" ? "true" : "false"}
                  data-tone="accent"
                  onClick={() => handleSelectPriceMode("avg")}
                  className="tako-tab-seg-btn"
                >
                  均价
                </button>
                <button
                  type="button"
                  data-testid="plaza-price-mode-detail"
                  data-active={priceMode === "detail" ? "true" : "false"}
                  data-tone="accent"
                  onClick={() => handleSelectPriceMode("detail")}
                  className="tako-tab-seg-btn"
                >
                  明细
                </button>
              </div>

              <div className="tako-tab-seg tako-tab-seg-sm" title="选择展示币种">
                <button
                  type="button"
                  data-testid="plaza-currency-cny"
                  data-active={currency === "cny" ? "true" : "false"}
                  data-tone="accent"
                  onClick={() => handleSelectCurrency("cny")}
                  className="tako-tab-seg-btn"
                >
                  ¥
                </button>
                <button
                  type="button"
                  data-testid="plaza-currency-usd"
                  data-active={currency === "internal-usd" ? "true" : "false"}
                  data-tone="accent"
                  onClick={() => handleSelectCurrency("internal-usd")}
                  title="站内美元口径：充值 ¥1 = $3 折算"
                  className="tako-tab-seg-btn"
                >
                  $
                </button>
              </div>

              <div className="tako-tab-seg tako-tab-seg-sm" title="选择计价单位">
                <button
                  type="button"
                  data-testid="plaza-unit-m"
                  data-active={tokenUnit === "M" ? "true" : "false"}
                  data-tone="accent"
                  onClick={() => handleSelectUnit("M")}
                  className="tako-tab-seg-btn tabular-nums"
                >
                  /1M
                </button>
                <button
                  type="button"
                  data-testid="plaza-unit-k"
                  data-active={tokenUnit === "K" ? "true" : "false"}
                  data-tone="accent"
                  onClick={() => handleSelectUnit("K")}
                  className="tako-tab-seg-btn tabular-nums"
                >
                  /1K
                </button>
              </div>
            </div>
          </div>

          {/* Simple Mode Curated Default Models Banner */}
          {isSimpleMode && (
            <div
              data-testid="plaza-simple-mode-banner"
              className="mx-3.5 mt-2 px-3 py-1.5 rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/55 text-[11.5px] flex items-center justify-between gap-2 shrink-0"
            >
              <span className="text-[var(--text-primary)] truncate">
                {isDesktopTarget
                  ? `简洁模式已为 ${activeDesktopLabel} 自动精简默认主力模型，打开客户端即可直接使用`
                  : "简洁模式仅展示各客户端默认主力模型（自动精简客户端下拉列表）"}
              </span>
              {onSwitchToDeveloperMode && (
                <button
                  type="button"
                  data-testid="plaza-switch-to-dev-btn"
                  onClick={onSwitchToDeveloperMode}
                  className="text-[11.5px] font-medium text-[var(--accent)] hover:underline shrink-0 whitespace-nowrap cursor-pointer"
                >
                  切到开发者模式看全部 →
                </button>
              )}
            </div>
          )}

          {/* Internal USD Conversion Hint */}
          {currency === "internal-usd" && (
            <div
              className="mx-3.5 mt-2 px-2.5 py-1 rounded-[8px] text-[11px] flex items-center gap-1.5 shrink-0"
              style={{
                backgroundColor: "var(--warning-soft)",
                color: "var(--warning)",
              }}
            >
              <Info className="h-3.5 w-3.5 shrink-0" />
              <span className="truncate">
                按充值 ¥1 = $3 折算，非美元现金（默认推荐使用 ¥ 人民币实付价）
              </span>
            </div>
          )}

          {/* Error Banner */}
          {error && !isAuthMissingError && (
            <div
              className="mx-3.5 mt-2 rounded-[10px] px-3 py-2 text-[12px] flex items-center justify-between gap-2 border shrink-0"
              style={{
                backgroundColor: "var(--danger-soft)",
                borderColor: "rgba(220, 38, 38, 0.24)",
                color: "var(--danger)",
              }}
            >
              <span className="inline-flex items-center gap-1.5 min-w-0">
                <AlertCircle className="h-3.5 w-3.5 shrink-0" />
                <span className="truncate">{error}</span>
              </span>
              <button
                type="button"
                onClick={() => void loadModels(activeFetchAppId)}
                className="px-2 py-0.5 rounded bg-[var(--bg-card)] text-[11px] font-medium shrink-0 cursor-pointer"
              >
                重试
              </button>
            </div>
          )}

          {/* Scrollable Model List */}
          <div
            data-testid="model-square-scroll-list"
            className="flex-1 min-h-0 overflow-y-auto subtle-scroll px-3.5 py-3 flex flex-col gap-3"
          >
            {loading && !data ? (
              <div className="h-full flex items-center justify-center text-[13px] text-[var(--text-secondary)]">
                正在同步网关模型目录与实付单价...
              </div>
            ) : isAuthMissingError || (isDesktopTarget && !loggedIn && !data) ? (
              <div className="h-full flex flex-col items-center justify-center gap-3 text-center px-6">
                <div className="h-10 w-10 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center">
                  <Lock className="h-5 w-5" />
                </div>
                <div className="text-[13px] font-medium text-[var(--text-primary)]">
                  登录 Tako 账号后即可为 {activeDesktopLabel} 勾选并下发专属模型
                </div>
                <div className="text-[12px] text-[var(--text-secondary)] max-w-[380px]">
                  无需登录也可切换到「总览」或「CLI」，实时查看全量模型的人民币实付单价与吞吐速度。
                </div>
                <button
                  type="button"
                  onClick={() => setActiveTarget("dsh-tako")}
                  className="h-8 px-3.5 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium cursor-pointer"
                >
                  查看广场总览（免登录）
                </button>
              </div>
            ) : filteredModels.length === 0 ? (
              <div className="h-full flex flex-col items-center justify-center gap-2 text-[12.5px] text-[var(--text-muted)]">
                <span>没有匹配的模型</span>
                {(quickFilter !== "all" ||
                  capabilityFilter ||
                  search ||
                  activeCategory !== "__all__") && (
                  <button
                    type="button"
                    onClick={() => {
                      setQuickFilter("all");
                      setCapabilityFilter(null);
                      setSearch("");
                      setActiveCategory("__all__");
                      setSortBy("default");
                    }}
                    className="px-2.5 py-1 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] text-[11.5px] cursor-pointer"
                  >
                    清空筛选条件
                  </button>
                )}
              </div>
            ) : (
              displayGroups.map((group) => (
                <section
                  key={`${activeBucket}:${activeTarget}:${group.id}`}
                  className="tako-view-enter flex flex-col gap-1.5"
                >
                  {group.title && (
                    <div className="px-1 flex items-baseline gap-2">
                      <h2 className="text-[11.5px] font-semibold text-[var(--text-primary)] shrink-0">
                        {group.title}
                      </h2>
                      {group.subtitle && (
                        <span className="text-[11px] text-[var(--text-muted)] truncate">
                          {group.subtitle}
                        </span>
                      )}
                    </div>
                  )}

                  <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] divide-y divide-[var(--border)] tako-stagger-list">
                    {group.models.map((model, idx) => {
                      const key = model.id.toLowerCase();
                      const checked = checkedIds.has(key);
                      const isCliActiveDefault = Boolean(
                        isCliMode &&
                          activeCliTool &&
                          activeCliTool.model.toLowerCase() === key,
                      );
                      const isCliCandidate = Boolean(
                        isCliMode &&
                          pendingCliModel &&
                          pendingCliModel.toLowerCase() === key,
                      );
                      const lockedLast =
                        isDesktopTarget && checked && checkedIds.size <= 1;
                      const isPrimaryPick =
                        (group.id === "daily" && idx === 0) ||
                        recommendedSet.has(key) ||
                        model.recommended;
                      const newerSeriesAvailable = Boolean(
                        codexSeriesFold?.foldedIds.some(
                          (id) => id.toLowerCase() === key,
                        ) && checkedIds.has(key),
                      );

                      return (
                        <ModelRow
                          key={model.id}
                          model={model}
                          modeKind={activeBucket === "pareto" ? "plaza" : activeBucket}
                          readOnlyDesktop={isSimpleMode}
                          desktopFilterMode={mode}
                          checked={checked}
                          isCliActiveDefault={isCliActiveDefault}
                          isCliCandidate={isCliCandidate}
                          lockedLast={lockedLast}
                          isPrimaryPick={isPrimaryPick}
                          newerSeriesAvailable={newerSeriesAvailable}
                          isParetoFrontier={paretoData.frontierIds.has(key)}
                          copied={copiedId === model.id}
                          expanded={expandedId === model.id}
                          saving={saving || Boolean(busyCliKey)}
                          currency={currency}
                          tokenUnit={tokenUnit}
                          priceMode={priceMode}
                          cliTools={isSimpleMode ? [] : cliTools}
                          onRowClick={handleRowClick}
                          onRowDoubleClick={handleRowDoubleClick}
                          onCopyId={handleCopyId}
                          onToggleExpand={handleToggleExpand}
                          onQuickApplyCli={handleQuickApplyCli}
                        />
                      );
                    })}
                  </div>
                </section>
              ))
            )}
          </div>
        </div>
      </div>
      )}

      {/* Perspective-Specific Commit Footer Bar (Hidden in Plaza Page Mode to maximize list space) */}
      {isDesktopTarget && isSimpleMode ? (
        <div className="min-h-[46px] px-4 py-2 border-t border-[var(--border)] bg-[var(--bg-card)] flex flex-wrap items-center justify-between gap-2 shrink-0">
          <span className="text-[11.5px] text-[var(--text-secondary)] truncate">
            简洁模式下 {activeDesktopLabel} 自动下发以上 {filteredModels.length} 款默认主力模型；切回开发者模式自动恢复原有配置。
          </span>
          <div className="flex items-center gap-1.5 shrink-0 ml-auto">
            {onSwitchToDeveloperMode && (
              <button
                type="button"
                onClick={onSwitchToDeveloperMode}
                className="h-8 px-3 rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/70 hover:bg-[var(--accent-soft)] text-[var(--accent)] text-[12px] font-medium cursor-pointer transition whitespace-nowrap"
              >
                切到开发者模式自定义
              </button>
            )}
            {!isPage && (
              <button
                type="button"
                onClick={onClose}
                className="h-8 px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium cursor-pointer"
              >
                完成
              </button>
            )}
          </div>
        </div>
      ) : isDesktopTarget ? (
        <div className="min-h-[48px] px-4 py-2 border-t border-[var(--border)] bg-[var(--bg-card)] flex flex-wrap items-center justify-between gap-2 shrink-0">
          <div className="flex items-center flex-wrap gap-2 min-w-0">
            <div className="tako-tab-seg tako-tab-seg-sm">
              {(
                [
                  { id: "recommended", label: "推荐" },
                  { id: "custom", label: "自选" },
                  { id: "all", label: "全部" },
                ] as const
              ).map((opt) => (
                <button
                  key={opt.id}
                  type="button"
                  data-active={mode === opt.id ? "true" : "false"}
                  data-tone="accent"
                  disabled={!data || loading || saving}
                  onClick={() => handleSelectMode(opt.id)}
                  className="tako-tab-seg-btn disabled:opacity-50"
                >
                  {opt.label}
                </button>
              ))}
            </div>

            {data && (
              <span
                className={`text-[11.5px] tabular-nums whitespace-nowrap ${
                  agySlotExceeded
                    ? "text-[var(--warning)] font-medium"
                    : "text-[var(--text-secondary)]"
                }`}
                title={
                  agySlotExceeded
                    ? "Antigravity 最多映射 32 个自定义槽位，超出部分将被截断"
                    : undefined
                }
              >
                {activeFetchAppId === "antigravity"
                  ? `槽位 ${checkedIds.size}/32${agySlotExceeded ? "（超出将截断）" : ""}`
                  : `已选 ${checkedIds.size}/${data.totalCount}`}
              </span>
            )}

            {filteredModels.length > 0 && (
              <button
                type="button"
                disabled={saving}
                onClick={handleBatchToggleFiltered}
                className="text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50 whitespace-nowrap"
              >
                <CheckCheck className="h-3.5 w-3.5 text-[var(--accent)]" />
                <span>{visibleUnselectedCount > 0 ? "全选当前" : "取消当前"}</span>
              </button>
            )}

            <button
              type="button"
              disabled={!data || saving}
              onClick={handleResetDefault}
              className="text-[11.5px] font-medium text-[var(--text-muted)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50 whitespace-nowrap"
            >
              <RotateCcw className="h-3 w-3" />
              <span>恢复默认</span>
            </button>
          </div>

          <div className="flex items-center gap-1.5 shrink-0 ml-auto">
            {!isPage && (
              <button
                type="button"
                disabled={saving}
                onClick={onClose}
                className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] cursor-pointer disabled:opacity-50"
              >
                取消
              </button>
            )}
            <button
              type="button"
              disabled={!data || saving || checkedIds.size === 0}
              onClick={() => void handleSave(false)}
              className={`relative h-8 px-3.5 rounded-[8px] text-[12px] font-medium inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50 transition ${
                activeClientRunning
                  ? "border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)]"
                  : "bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white"
              }`}
            >
              <span>{saving ? "保存中..." : `保存到 ${activeDesktopLabel}`}</span>
              {isDesktopDirty && !saving && (
                <span className="h-1.5 w-1.5 rounded-full bg-current opacity-85" />
              )}
            </button>
            {activeClientRunning && (
              <button
                type="button"
                disabled={!data || saving || checkedIds.size === 0}
                onClick={() => void handleSave(true)}
                className="h-8 px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50 transition"
              >
                <RotateCw className="h-3.5 w-3.5" />
                <span>{saving ? "处理中..." : "保存并重启"}</span>
              </button>
            )}
          </div>
        </div>
      ) : isCliMode && activeCliTool ? (
        <div className="min-h-[48px] px-4 py-2 border-t border-[var(--border)] bg-[var(--bg-card)] flex flex-wrap items-center justify-between gap-2 shrink-0">
          <div className="flex items-center gap-2 min-w-0 flex-1">
            <CliToolIcon
              toolId={activeCliTool.id}
              className="h-5 w-5 rounded-[5px]"
              showBadge={false}
            />
            <span className="text-[12px] font-semibold text-[var(--text-primary)] shrink-0">
              {CLI_TOOL_SHORT_NAMES[activeCliTool.id]}
            </span>
            <span className="text-[11.5px] font-mono text-[var(--text-secondary)] truncate">
              当前 {activeCliTool.model}
            </span>
            {hasCliCandidateChange && pendingCliModel && (
              <span className="inline-flex items-center gap-1 text-[11.5px] font-mono font-medium text-[var(--accent)] truncate">
                <ArrowRight className="h-3 w-3 shrink-0" />
                <span className="truncate">{pendingCliModel}</span>
              </span>
            )}
          </div>

          <div className="flex items-center gap-1.5 shrink-0">
            {onOpenCliDetail && (
              <button
                type="button"
                onClick={() => onOpenCliDetail(activeCliTool.id)}
                className="h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer transition whitespace-nowrap"
              >
                <SlidersHorizontal className="h-3.5 w-3.5" />
                <span>详情</span>
              </button>
            )}

            {activeCliTool.installed ? (
              <>
                <button
                  type="button"
                  disabled={Boolean(busyCliKey) || !hasCliCandidateChange}
                  onClick={() => {
                    if (!effectiveCliTargetModel) return;
                    onSelectCliModel?.(activeCliTool.id, effectiveCliTargetModel);
                    setPendingCliModel(null);
                  }}
                  className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] cursor-pointer disabled:opacity-45 transition whitespace-nowrap"
                >
                  设为默认
                </button>
                <button
                  type="button"
                  disabled={Boolean(busyCliKey) || !effectiveCliTargetModel}
                  onClick={() => {
                    if (!effectiveCliTargetModel) return;
                    onLaunchCliWithModel?.(activeCliTool.id, effectiveCliTargetModel);
                    setPendingCliModel(null);
                  }}
                  className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50 transition whitespace-nowrap"
                >
                  <Play className="h-3 w-3 fill-current" />
                  <span>立即启动</span>
                </button>
              </>
            ) : activeCliTool.canOneClickInstall && onInstallCliTool ? (
              <button
                type="button"
                disabled={Boolean(busyCliKey)}
                onClick={() => onInstallCliTool(activeCliTool.id)}
                className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50 transition whitespace-nowrap"
              >
                <Download className="h-3.5 w-3.5" />
                <span>一键安装 {CLI_TOOL_SHORT_NAMES[activeCliTool.id]}</span>
              </button>
            ) : null}
          </div>
        </div>
      ) : !isPage ? (
        <div className="min-h-[44px] px-4 py-2 border-t border-[var(--border)] bg-[var(--bg-card)] flex items-center justify-end shrink-0">
          <button
            type="button"
            onClick={onClose}
            className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium cursor-pointer"
          >
            完成
          </button>
        </div>
      ) : null}
    </div>
  );

  if (isPage) {
    return surface;
  }

  return (
    <div
      className="fixed inset-0 z-50 modal-backdrop flex items-center justify-center p-3"
      onClick={() => {
        if (!saving) onClose();
      }}
    >
      {surface}
    </div>
  );
}
