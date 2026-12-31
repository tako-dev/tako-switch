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
import { CLI_TOOL_SHORT_NAMES, type CliDetailRoute } from "./UiPrimitives";
import { DEFAULT_TAKO_ORIGIN } from "../lib/growth";
import {
  formatOfficialDiscountBadge,
  formatPlazaMoney,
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
import { foldCodexSeries } from "../lib/codex-series";
import {
  SIMPLE_MODE_MODELS_BY_APP,
  extractServerSimpleIdsByApp,
  isSimpleNoiseModelId,
  resolveSimpleModeUnionIds,
} from "../lib/model-curated-filter";

export type ModelSquareTarget = AppId | CliDetailRoute | "pareto";
type ActiveSquareTarget = Exclude<ModelSquareTarget, "pareto">;

const TAKO_WEB_PRICING_URL = `${DEFAULT_TAKO_ORIGIN}/pricing`;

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
type ModelSortBy = "default" | "price" | "speed";
type TargetBucket = "plaza" | "desktop" | "cli";

const DESKTOP_TABS: { id: AppId; label: string; shortLabel: string }[] = [
  { id: "claude", label: "Claude", shortLabel: "Claude" },
  { id: "codex", label: "Codex", shortLabel: "Codex" },
  { id: "antigravity", label: "Antigravity", shortLabel: "反重力" },
  { id: "workbuddy", label: "WorkBuddy", shortLabel: "WorkBuddy" },
];

const SIDEBAR_QUICK_FILTERS: {
  id: Extract<PlazaQuickFilterId, "all" | "cheap" | "long">;
  label: string;
}[] = [
  { id: "all", label: "全部" },
  { id: "cheap", label: "≤9折" },
  { id: "long", label: "1M+ 上下文" },
];

const ACTIVE_QUICK_FILTER_IDS: PlazaQuickFilterId[] = [
  "all",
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

function normalizeSquareTarget(
  t: ModelSquareTarget | null | undefined,
): ActiveSquareTarget | null {
  if (!t) return null;
  return t === "pareto" ? "dsh-tako" : t;
}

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

function isCliTarget(t: ActiveSquareTarget): t is CliDetailRoute {
  return t.startsWith("cli:");
}

function getCliIdFromTarget(t: ActiveSquareTarget): CliToolId | null {
  return isCliTarget(t) ? (t.slice(4) as CliToolId) : null;
}

function getBucketForTarget(t: ActiveSquareTarget): TargetBucket {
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

  const isPerRequest =
    model.quotaType === 1 || (model.requestUsd != null && model.inputUsdPerM == null);
  const discountBadge =
    !model.isFree && !isPerRequest
      ? formatOfficialDiscountBadge(model.officialMultiplier)
      : null;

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

  // Single concise utility badge: Discount (<=1x) -> Dynamic pricing -> Recommended
  const primaryBadge: {
    kind: "discount" | "dynamic" | "recommended";
    label: string;
  } | null =
    discountBadge && (model.officialMultiplier ?? 2) <= 1.005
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
      data-testid={`model-row-${model.id}`}
      className={`group relative transition-colors ${
        isCliActiveDefault
          ? "bg-[var(--accent-soft)]/50"
          : isCliCandidate
            ? "bg-[var(--accent-soft)]/25"
            : "bg-[var(--bg-card)]"
      }`}
    >
      {/* Main Compact 2-Line Row (~52px) */}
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
            data-testid={`model-check-${model.id}`}
            data-checked={checked ? "true" : "false"}
            className={`h-4 w-4 rounded-[5px] flex items-center justify-center shrink-0 ${
              checked
                ? "bg-[var(--accent)] text-white"
                : "border border-[var(--border-strong)] bg-[var(--bg-card)]"
            } ${isPreviewCheckbox && checked ? "opacity-60" : ""}`}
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
            data-testid={`model-radio-${model.id}`}
            data-selected={radioSelected ? "true" : "false"}
            className={`h-4 w-4 rounded-full border flex items-center justify-center shrink-0 ${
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

        {/* Center Identity + Context Window / Speed Meta */}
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

            {isCliActiveDefault && (
              <span className="h-[18px] px-1.5 rounded-[5px] bg-[var(--accent)] text-white text-[10px] font-semibold inline-flex items-center shrink-0 whitespace-nowrap">
                默认
              </span>
            )}

            {primaryBadge && (
              <span
                className={`h-[18px] px-1.5 rounded-[5px] text-[10px] font-medium inline-flex items-center shrink-0 whitespace-nowrap tabular-nums ${
                  primaryBadge.kind === "dynamic"
                    ? "border border-[var(--border)] text-[var(--text-secondary)]"
                    : primaryBadge.kind === "recommended"
                      ? "bg-[var(--accent-soft)] text-[var(--accent)] font-semibold"
                      : ""
                }`}
                style={
                  primaryBadge.kind === "discount"
                    ? {
                        backgroundColor: "var(--success-soft)",
                        color: "var(--success)",
                      }
                    : undefined
                }
              >
                <span>{primaryBadge.label}</span>
              </span>
            )}
          </div>

          <div className="flex items-center gap-1.5 text-[11px] text-[var(--text-muted)] mt-0.5 min-w-0 tabular-nums">
            <span className="font-mono truncate">{model.id}</span>
            {ctxLabel && (
              <>
                <span className="opacity-50 shrink-0">·</span>
                <span
                  data-testid={`model-ctx-${model.id}`}
                  className="shrink-0 font-medium text-[var(--text-secondary)]"
                >
                  {ctxLabel}
                </span>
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
        <div
          data-testid={`model-price-${model.id}`}
          className="w-[104px] min-[820px]:w-[116px] text-right tabular-nums shrink-0 leading-tight"
        >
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
                    data-testid={`model-quick-cli-${model.id}`}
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
            title={expanded ? "收起详情" : "展开价格与规格明细"}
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

      {/* Accordion Expanded Detail Section (2-Column Focused Pricing & Specs) */}
      {expanded && (
        <div
          className="border-t border-[var(--border)]/70 bg-[var(--bg-subtle)]/55 px-4 py-2.5 pl-[42px] min-[820px]:pl-[48px] text-[11px] flex flex-col gap-2"
          onClick={(e) => e.stopPropagation()}
        >
          {model.description && (
            <p className="text-[11.5px] leading-relaxed text-[var(--text-primary)]">
              {model.description}
            </p>
          )}

          <div className="grid grid-cols-1 min-[560px]:grid-cols-2 gap-3.5">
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
                </>
              )}
            </div>

            {/* Col 2: Specs & Capabilities */}
            <div className="flex flex-col gap-1.5">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[10.5px] font-semibold text-[var(--text-muted)]">
                  能力与规格
                </span>
                <button
                  type="button"
                  onClick={() => onCopyId(model.id)}
                  className="h-5 px-1.5 rounded-[5px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[10.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer transition"
                >
                  {copied ? (
                    <>
                      <Check className="h-2.5 w-2.5 text-[var(--success)]" />
                      <span className="text-[var(--success)]">已复制</span>
                    </>
                  ) : (
                    <>
                      <Copy className="h-2.5 w-2.5" />
                      <span>复制 ID</span>
                    </>
                  )}
                </button>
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
                {ctxLabel && <span>上下文 {ctxLabel}</span>}
                {model.effortLevels.length > 0 && (
                  <span>
                    推理 {model.effortLevels.length} 档 · {model.effortLevels.join(" / ")}
                  </span>
                )}
                {model.avgLatencyMs != null && model.avgLatencyMs > 0 && (
                  <span>耗时 {(model.avgLatencyMs / 1000).toFixed(1)}s</span>
                )}
                {model.successRate != null && (
                  <span>成功率 {model.successRate.toFixed(1)}%</span>
                )}
              </div>
            </div>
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
  const rawInitial: ModelSquareTarget | null = target ?? appId;
  const effectiveInitial: ActiveSquareTarget | null =
    normalizeSquareTarget(rawInitial);
  const isPage = presentation === "page";
  const isSimpleMode = uiMode === "simple";

  const [activeTarget, setActiveTarget] = useState<ActiveSquareTarget>(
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
  const activeFetchAppId: AppId = isCliTarget(activeTarget)
    ? "dsh-tako"
    : activeTarget;
  const isPlazaOverview = activeTarget === "dsh-tako";
  const isDesktopTarget = activeBucket === "desktop";
  const isCliMode = activeBucket === "cli";

  const cliTools = cliSnapshot?.tools ?? [];
  const activeCliTool = useMemo(
    () => (activeCliId ? cliTools.find((t) => t.id === activeCliId) ?? null : null),
    [activeCliId, cliTools],
  );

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
        if (inflightRef.current[viewApp] === promise) {
          cacheRef.current[viewApp] = resp;
        }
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
    if (activeTarget !== "dsh-tako") {
      setQuickFilter((prev) => (prev === "image" ? "all" : prev));
      setCapabilityFilter((prev) => (prev === "image" ? null : prev));
    }
    void loadModels(activeFetchAppId);
  }, [activeFetchAppId, activeTarget, effectiveInitial, uiMode, loadModels]);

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

  const serverSimpleIdsByApp = useMemo(
    () => extractServerSimpleIdsByApp(data?.clientPresets),
    [data?.clientPresets],
  );

  const simpleUnionIds = useMemo(
    () => resolveSimpleModeUnionIds(serverSimpleIdsByApp),
    [serverSimpleIdsByApp],
  );

  const codexSeriesFold = useMemo(() => {
    if (activeFetchAppId !== "codex" || !data) return null;
    return foldCodexSeries(data.models.map((model) => model.id));
  }, [activeFetchAppId, data]);

  const baseScopedModels = useMemo(() => {
    if (!data) return [];
    const pool = isCliMode ? data.models.filter(isChatOrRouterModel) : data.models;
    if (!isSimpleMode || simpleShowAll || deferredSearch.trim().length > 0) {
      return pool;
    }

    const activePresetMap = serverSimpleIdsByApp ?? SIMPLE_MODE_MODELS_BY_APP;
    if (isDesktopTarget) {
      const backendSimpleIds =
        data.filter.mode === "custom" && data.filter.enabledIds.length > 0
          ? data.filter.enabledIds
          : null;
      const targetIds =
        backendSimpleIds ??
        activePresetMap[activeFetchAppId] ??
        SIMPLE_MODE_MODELS_BY_APP[activeFetchAppId] ??
        [];
      if (targetIds.length > 0) {
        const allow = new Set(targetIds.map((id) => id.toLowerCase()));
        if (activeFetchAppId === "codex" && showOlderCodex && codexSeriesFold) {
          for (const id of codexSeriesFold.foldedIds) allow.add(id.toLowerCase());
        }
        const exact = pool.filter((m) => allow.has(m.id.toLowerCase()));
        if (exact.length > 0) return exact;
      }
      if (
        activeFetchAppId === "codex" &&
        codexSeriesFold &&
        codexSeriesFold.latestIds.length > 0
      ) {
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

    const exactUnion = pool.filter(
      (m) =>
        simpleUnionIds.has(m.id.toLowerCase()) &&
        isChatOrRouterModel(m) &&
        !isSimpleNoiseModelId(m.id),
    );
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
    simpleUnionIds,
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

    const defaultOrder = [
      "chat",
      "image",
      "video",
      "music",
      "tts",
      "asr",
      "search",
      "systemone",
    ];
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
      for (const qId of ACTIVE_QUICK_FILTER_IDS) {
        if (matchesPlazaQuickFilter(m, qId)) {
          counts[qId] += 1;
        }
      }
    }
    return counts;
  }, [data, scopedModels]);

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
      if (!matchesPlazaQuickFilter(m, quickFilter)) {
        return false;
      }
      if (capabilityFilter && !(m.capabilities ?? []).includes(capabilityFilter)) {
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
        (m.tags ?? []).some((t) => t.toLowerCase().includes(q))
      );
    });

    const foldedKeys = new Set(
      (codexSeriesFold?.foldedIds ?? []).map((id) => id.toLowerCase()),
    );
    const visible = matched.filter((m) => {
      if (activeFetchAppId !== "codex" || foldedKeys.size === 0) return true;
      const key = m.id.toLowerCase();
      if (!foldedKeys.has(key)) return true;
      if (q || showOlderCodex || checkedIds.has(key)) return true;
      return false;
    });

    if (sortBy === "default") return visible;

    const indexed = visible.map((item, idx) => ({ item, idx }));
    if (sortBy === "price") {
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
    priceMode,
    quickFilter,
    scopedModels,
    showOlderCodex,
    sortBy,
  ]);

  // Unified flat list (only CLI active default is pinned to top in CLI mode)
  const displayGroups = useMemo(() => {
    const activeDefaultKey =
      isCliMode && activeCliTool ? activeCliTool.model.toLowerCase() : null;

    const pinnedModel = activeDefaultKey
      ? filteredModels.find((m) => m.id.toLowerCase() === activeDefaultKey) ?? null
      : null;
    const rest = pinnedModel
      ? filteredModels.filter((m) => m.id.toLowerCase() !== activeDefaultKey)
      : filteredModels;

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
        subtitle: activeCliTool
          ? `${CLI_TOOL_SHORT_NAMES[activeCliTool.id]} 正在使用`
          : undefined,
        models: [pinnedModel],
      });
    }

    if (rest.length > 0) {
      groups.push({
        id: "models",
        title: pinnedModel ? "可选模型" : undefined,
        models: rest,
      });
    }
    return groups;
  }, [activeCliTool, filteredModels, isCliMode]);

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
    id: Extract<PlazaQuickFilterId, "all" | "cheap" | "long">,
  ) => {
    if (id === "all") {
      setQuickFilter("all");
      setCapabilityFilter(null);
      if (isPlazaOverview) setPrimaryCapTab("__all__");
      if (activeCategory === "__selected__") setActiveCategory("__all__");
      return;
    }
    setQuickFilter((prev) => (prev === id ? "all" : id));
  };

  const handleSelectCapability = (cap: (typeof CAPABILITY_FILTERS)[number]) => {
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
  }, [
    checkedIds.size,
    data,
    effectiveInitial,
    expandedId,
    handleSave,
    isDesktopTarget,
    isPage,
    onClose,
    saving,
  ]);

  if (!effectiveInitial) return null;

  const isAuthMissingError =
    Boolean(error) &&
    (error!.includes("尚未登录") ||
      error!.includes("未配置 API Key") ||
      error!.includes("API Key"));

  const showBucketSwitcher = isPage || effectiveInitial === "dsh-tako";
  const effectiveCliTargetModel =
    pendingCliModel ?? activeCliTool?.model ?? "";
  const hasCliCandidateChange = Boolean(
    activeCliTool &&
      pendingCliModel &&
      pendingCliModel.toLowerCase() !== activeCliTool.model.toLowerCase(),
  );
  const agySlots =
    activeFetchAppId === "antigravity" && data
      ? data.models.reduce(
          (total, model) =>
            checkedIds.has(model.id.toLowerCase())
              ? total + (model.antigravityCustomSlots ?? 1)
              : total,
          0,
        )
      : 0;
  const agySlotExceeded = agySlots > 32;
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
      {/* Top Bar (~44px): Client Scope / Target Switcher / Search / Web Plaza Link / Refresh */}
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

              {/* Sub-target chips */}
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
            <div
              data-testid="model-picker-modal-title"
              className="flex items-center gap-2 min-w-0"
            >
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

        {/* Right: Search + Clean Web Board External Link + Refresh + Modal Close */}
        <div className="flex items-center gap-1.5 shrink-0 ml-auto">
          <div className="relative w-[136px] min-[880px]:w-[172px]">
            <Search className="h-3.5 w-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              ref={searchInputRef}
              type="text"
              data-testid="model-square-search-input"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="搜索模型 ⌘F"
              className="w-full h-7 pl-7 pr-6 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)]/70 focus:bg-[var(--bg-card)] text-[11.5px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none focus:border-[var(--accent)] transition"
            />
            {search && (
              <button
                type="button"
                data-testid="model-square-search-clear"
                onClick={() => setSearch("")}
                aria-label="清空搜索"
                className="absolute right-1.5 top-1/2 -translate-y-1/2 text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"
              >
                <X className="h-3 w-3" />
              </button>
            )}
          </div>

          {showBucketSwitcher && (
            <button
              type="button"
              data-testid="plaza-open-web-board"
              onClick={() => void api.openUrl(TAKO_WEB_PRICING_URL)}
              title="在浏览器打开主站模型广场查看完整评测榜单"
              className="h-7 px-2 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap"
            >
              <span>主站榜单</span>
              <ExternalLink className="h-3 w-3 opacity-75" />
            </button>
          )}

          <button
            type="button"
            data-testid="model-square-refresh-btn"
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
              data-testid="model-picker-close-btn"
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

      {/* Main Split Workspace: Unified Left Filter Rail + Focused Model List */}
      <div className="flex-1 min-h-0 flex overflow-hidden">
        {/* Left Unified Filter Sidebar (Shortcuts · Capabilities · Vendors) */}
        <aside className="hidden min-[600px]:flex w-[142px] min-[860px]:w-[152px] shrink-0 border-r border-[var(--border)] bg-[var(--bg-canvas)]/60 p-2 overflow-y-auto subtle-scroll flex-col gap-0.5">
          {/* Group 1: Shortcuts */}
          <div className="px-2 pb-1 pt-0.5 text-[10.5px] font-semibold text-[var(--text-muted)]">
            筛选
          </div>
          {SIDEBAR_QUICK_FILTERS.filter((qf) => {
            const isNonChatMediaTab =
              isPlazaOverview &&
              primaryCapTab !== "chat" &&
              primaryCapTab !== "__all__";
            if (isNonChatMediaTab && qf.id === "long") {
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
              data-testid="plaza-filter-selected"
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

          {/* Group 2: Capabilities */}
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
                    data-testid="plaza-cap-clear"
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
                          : `plaza-cap-pill-${cap.id}`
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
                    data-testid={`plaza-vendor-${stat.family}`}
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

        {/* Right List Column: Sticky List Header + Unified Model List */}
        <div className="flex-1 min-w-0 min-h-0 flex flex-col overflow-hidden bg-[var(--bg-canvas)]/35">
          {/* Primary Modality Tabs in Plaza Overview (only when >1 primary modality exists) */}
          {isPlazaOverview && plazaCapabilityTabs.length > 1 && (
            <div className="px-3.5 py-1.5 border-b border-[var(--border)] bg-[var(--bg-card)]/95 flex items-center shrink-0">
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
                        setCapabilityFilter(null);
                        if (
                          tab.id !== "image" &&
                          tab.id !== "__all__" &&
                          quickFilter === "image"
                        ) {
                          setQuickFilter("all");
                        } else if (
                          tab.id !== "chat" &&
                          tab.id !== "__all__" &&
                          (quickFilter === "long" || quickFilter === "code")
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
            </div>
          )}

          {/* Sticky List Control Header (Count + Sort on left, Price Controls on right) */}
          <div className="min-h-[36px] px-3.5 py-1.5 border-b border-[var(--border)] bg-[var(--bg-card)] flex flex-wrap items-center justify-between gap-2 shrink-0">
            <div className="flex items-center gap-2 shrink-0">
              <span
                data-testid="model-square-count"
                className="text-[11.5px] font-medium text-[var(--text-muted)] tabular-nums whitespace-nowrap"
              >
                {data ? `${filteredModels.length} 个模型` : "加载中..."}
              </span>
              {isSimpleMode && (
                <div
                  data-testid="plaza-simple-mode-banner"
                  className="inline-flex items-center gap-1.5 shrink-0"
                >
                  {!deferredSearch.trim() && (
                    <button
                      type="button"
                      onClick={() => setSimpleShowAll((prev) => !prev)}
                      className="h-6 px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-canvas)]/70 hover:bg-[var(--bg-subtle)] text-[10.5px] text-[var(--accent)] font-medium transition cursor-pointer whitespace-nowrap"
                    >
                      {simpleShowAll ? "仅看精选" : "展开全部"}
                    </button>
                  )}
                  {onSwitchToDeveloperMode && (
                    <button
                      type="button"
                      data-testid="plaza-switch-to-dev-btn"
                      onClick={onSwitchToDeveloperMode}
                      className="text-[11px] font-medium text-[var(--accent)] hover:underline shrink-0 whitespace-nowrap cursor-pointer"
                    >
                      开发者模式 →
                    </button>
                  )}
                </div>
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
                    { id: "price", label: "价格" },
                    { id: "speed", label: "速度" },
                  ] as const
                ).map((item) => (
                  <button
                    key={item.id}
                    type="button"
                    data-testid={`plaza-sort-${item.id}`}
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
                  title="站内内部额度美元：按充值 ¥1 = $3 折算"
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

          {/* Required Internal Quota USD Clarification */}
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
                内部额度美元（按充值 ¥1 = $3 折算，默认推荐使用 ¥ 人民币实付价）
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
                    data-testid="model-square-reset-filters"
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

                  <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] divide-y divide-[var(--border)]">
                    {group.models.map((model) => {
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
                        recommendedSet.has(key) || model.recommended;
                      const newerSeriesAvailable = Boolean(
                        codexSeriesFold?.foldedIds.some(
                          (id) => id.toLowerCase() === key,
                        ) && checkedIds.has(key),
                      );

                      return (
                        <ModelRow
                          key={model.id}
                          model={model}
                          modeKind={activeBucket}
                          readOnlyDesktop={isSimpleMode}
                          desktopFilterMode={mode}
                          checked={checked}
                          isCliActiveDefault={isCliActiveDefault}
                          isCliCandidate={isCliCandidate}
                          lockedLast={lockedLast}
                          isPrimaryPick={isPrimaryPick}
                          newerSeriesAvailable={newerSeriesAvailable}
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

      {/* Perspective-Specific Commit Footer Bar */}
      {isDesktopTarget && isSimpleMode ? (
        <div className="min-h-[44px] px-4 py-2 border-t border-[var(--border)] bg-[var(--bg-card)] flex flex-wrap items-center justify-between gap-2 shrink-0">
          <span className="text-[11.5px] text-[var(--text-secondary)] truncate">
            {activeDesktopLabel} 已自动配置 {filteredModels.length} 款主力模型
          </span>
          <div className="flex items-center gap-1.5 shrink-0 ml-auto">
            {onSwitchToDeveloperMode && (
              <button
                type="button"
                onClick={onSwitchToDeveloperMode}
                className="h-8 px-3 rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/70 hover:bg-[var(--accent-soft)] text-[var(--accent)] text-[12px] font-medium cursor-pointer transition whitespace-nowrap"
              >
                开发者模式自定义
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
                  data-testid={`desktop-filter-mode-${opt.id}`}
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
                data-testid="desktop-selected-summary"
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
                  ? `自定义槽位 ${agySlots}/32${agySlotExceeded ? "（超出将截断）" : ""}`
                  : `已选 ${checkedIds.size}/${data.totalCount}`}
              </span>
            )}

            {filteredModels.length > 0 && (
              <button
                type="button"
                data-testid="desktop-batch-toggle-btn"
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
              data-testid="desktop-reset-default-btn"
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
                data-testid="desktop-cancel-btn"
                disabled={saving}
                onClick={onClose}
                className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] cursor-pointer disabled:opacity-50"
              >
                取消
              </button>
            )}
            <button
              type="button"
              data-testid="desktop-save-btn"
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
                data-testid="desktop-save-restart-btn"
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
            <span
              data-testid="cli-current-model-label"
              className="text-[11.5px] font-mono text-[var(--text-secondary)] truncate"
            >
              当前 {activeCliTool.model}
            </span>
            {hasCliCandidateChange && pendingCliModel && (
              <span
                data-testid="cli-pending-model-label"
                className="inline-flex items-center gap-1 text-[11.5px] font-mono font-medium text-[var(--accent)] truncate"
              >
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
                  data-testid="cli-set-default-btn"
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
                  data-testid="cli-launch-now-btn"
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
      data-testid="model-picker-modal-backdrop"
      className="fixed inset-0 z-[65] modal-backdrop flex items-center justify-center p-3"
      onClick={() => {
        if (!saving) onClose();
      }}
    >
      {surface}
    </div>
  );
}
