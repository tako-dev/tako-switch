import { useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  ChevronDown,
  Coins,
  Copy,
  Crown,
  ExternalLink,
  Info,
  Play,
  RefreshCw,
  Sparkles,
  TrendingUp,
} from "lucide-react";
import {
  api,
  type CliToolId,
  type CliToolSnapshot,
  type ClientModelOption,
} from "../lib/api";
import {
  buildModelPareto,
  layoutParetoChart,
  placeParetoLabels,
  type ParetoChartPoint,
  type ParetoModelPoint,
  type ParetoTierRole,
} from "../lib/pareto";
import {
  formatOfficialDiscountBadge,
  formatPlazaMoney,
  formatPlazaNumber,
  type PlazaCurrency,
  type TokenUnit,
} from "../lib/plaza-pricing";
import { CliToolIcon } from "./BrandIcons";
import { ModelFamilyIcon } from "./ModelIcons";

const CHART_HEIGHT = 276;
const AIHOT_LEADERBOARD_URL = "https://aihot.news/leaderboard";

const LABEL_METRICS = {
  charWidth: 6.65,
  lineHeight: 19,
  maxChars: 20,
  gap: 7,
  padding: 6,
};

interface ParetoBoardViewProps {
  models: ClientModelOption[];
  loading: boolean;
  searchQuery: string;
  currency: PlazaCurrency;
  tokenUnit: TokenUnit;
  isSimpleMode: boolean;
  simpleDefaultIds?: ReadonlySet<string>;
  cliTools: CliToolSnapshot[];
  copiedId: string | null;
  onChangeCurrency: (next: PlazaCurrency) => void;
  onChangeTokenUnit: (next: TokenUnit) => void;
  onCopyId: (modelId: string) => void;
  onQuickApplyCli?: (
    toolId: CliToolId,
    modelId: string,
    launchNow: boolean,
  ) => void;
  onRefresh: () => void;
}

function formatAxisTickPrice(
  displayValue: number,
  currency: PlazaCurrency,
): string {
  const symbol = currency === "cny" ? "¥" : "$";
  return `${symbol}${formatPlazaNumber(displayValue)}`;
}

function formatContextShort(tokens: number | null): string | null {
  if (!tokens || tokens <= 0) return null;
  if (tokens >= 1_000_000) {
    const m = tokens / 1_000_000;
    return Number.isInteger(m) ? `${m}M` : `${Number(m.toFixed(1))}M`;
  }
  if (tokens >= 1_000) return `${Math.round(tokens / 1_000)}K`;
  return `${tokens}`;
}

function formatSpeedShort(tps: number | null): string | null {
  if (tps == null || tps <= 0) return null;
  return tps >= 10 ? `${Math.round(tps)} t/s` : `${tps.toFixed(1)} t/s`;
}

function tierRoleBadge(role: ParetoTierRole | null): {
  label: string;
  className: string;
} | null {
  switch (role) {
    case "flagship":
      return {
        label: "最强旗舰",
        className:
          "bg-[var(--warning-soft)] text-[var(--warning)] border border-[var(--warning)]/25",
      };
    case "sweetspot":
      return {
        label: "性价比甜点",
        className:
          "bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent-border)]",
      };
    case "budget":
      return {
        label: "极致省钱",
        className:
          "bg-[var(--success-soft)] text-[var(--success)] border border-[var(--success)]/25",
      };
    default:
      return null;
  }
}

function rankPillStyle(rank: number): string {
  if (rank === 1) {
    return "bg-amber-500/15 text-amber-600 dark:text-amber-300 border-amber-500/35 font-bold";
  }
  if (rank <= 3) {
    return "bg-[var(--warning-soft)] text-[var(--warning)] border-[var(--warning)]/30 font-bold";
  }
  if (rank <= 10) {
    return "bg-[var(--accent-soft)] text-[var(--accent)] border-[var(--accent-border)] font-semibold";
  }
  return "bg-[var(--bg-subtle)] text-[var(--text-secondary)] border-[var(--border)] font-medium";
}

function percentCoord(value: number, total: number): string {
  return `${(value / Math.max(1, total)) * 100}%`;
}

export function ParetoBoardView({
  models,
  loading,
  searchQuery,
  currency,
  tokenUnit,
  isSimpleMode,
  simpleDefaultIds,
  cliTools,
  copiedId,
  onChangeCurrency,
  onChangeTokenUnit,
  onCopyId,
  onQuickApplyCli,
  onRefresh,
}: ParetoBoardViewProps) {
  const [frontierOnly, setFrontierOnly] = useState(false);
  const [selectedFamily, setSelectedFamily] = useState<string>("__all__");
  const [activeId, setActiveId] = useState<string | null>(null);
  const [inspectorCliOpen, setInspectorCliOpen] = useState(false);
  const chartContainerRef = useRef<HTMLDivElement | null>(null);
  const [chartWidth, setChartWidth] = useState(680);

  useEffect(() => {
    const el = chartContainerRef.current;
    if (!el) return;
    const syncWidth = () => {
      const next = Math.round(el.getBoundingClientRect().width);
      if (next >= 240) setChartWidth(next);
    };
    syncWidth();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(syncWidth);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const pareto = useMemo(() => buildModelPareto(models), [models]);

  const familyOptions = useMemo(() => {
    const counts = new Map<string, number>();
    for (const pt of pareto.points) {
      counts.set(pt.family, (counts.get(pt.family) ?? 0) + 1);
    }
    return Array.from(counts.entries())
      .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
      .slice(0, 7)
      .map(([family, count]) => ({ family, count }));
  }, [pareto.points]);

  const normalizedSearch = searchQuery.trim().toLowerCase();

  const matchesActiveFilters = (pt: ParetoModelPoint) => {
    if (frontierOnly && !pt.onFrontier) return false;
    if (selectedFamily !== "__all__" && pt.family !== selectedFamily) {
      return false;
    }
    if (normalizedSearch) {
      return (
        pt.modelId.toLowerCase().includes(normalizedSearch) ||
        pt.displayName.toLowerCase().includes(normalizedSearch) ||
        pt.family.toLowerCase().includes(normalizedSearch) ||
        pt.vendorName.toLowerCase().includes(normalizedSearch)
      );
    }
    return true;
  };

  const visibleTablePoints = useMemo(
    () => pareto.points.filter(matchesActiveFilters),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [pareto.points, frontierOnly, selectedFamily, normalizedSearch],
  );

  const visibleSet = useMemo(
    () => new Set(visibleTablePoints.map((p) => p.modelId)),
    [visibleTablePoints],
  );

  // Default highlighted point: sweetspot -> flagship -> first visible point
  const defaultActiveId = useMemo(() => {
    if (pareto.picks.sweetspot && visibleSet.has(pareto.picks.sweetspot.modelId)) {
      return pareto.picks.sweetspot.modelId;
    }
    if (pareto.picks.flagship && visibleSet.has(pareto.picks.flagship.modelId)) {
      return pareto.picks.flagship.modelId;
    }
    return visibleTablePoints[0]?.modelId ?? pareto.points[0]?.modelId ?? null;
  }, [pareto.picks, pareto.points, visibleSet, visibleTablePoints]);

  const resolvedActiveId =
    activeId && pareto.points.some((p) => p.modelId === activeId)
      ? activeId
      : defaultActiveId;

  const activePoint = useMemo(
    () => pareto.points.find((p) => p.modelId === resolvedActiveId) ?? null,
    [pareto.points, resolvedActiveId],
  );

  useEffect(() => {
    setInspectorCliOpen(false);
  }, [resolvedActiveId]);

  const chartPointsSource = useMemo(
    () => (frontierOnly ? pareto.frontier : pareto.points),
    [frontierOnly, pareto.frontier, pareto.points],
  );

  const layout = useMemo(
    () =>
      layoutParetoChart(
        chartPointsSource,
        { width: chartWidth, height: CHART_HEIGHT },
        currency,
        tokenUnit,
      ),
    [chartPointsSource, chartWidth, currency, tokenUnit],
  );

  const labelPlacement = useMemo(() => {
    if (!layout) return { labels: [], leaders: [] };
    const candidates = layout.points.map((pt) => ({
      modelId: pt.modelId,
      labelText: pt.displayName || pt.modelId,
      x: pt.x,
      y: pt.y,
      frontier: pt.onFrontier,
    }));

    const priority: string[] = [];
    if (resolvedActiveId) priority.push(resolvedActiveId);
    for (const pt of layout.frontier) {
      if (!priority.includes(pt.modelId)) priority.push(pt.modelId);
    }
    for (const pt of layout.points) {
      if (priority.length >= 12) break;
      if (!priority.includes(pt.modelId) && visibleSet.has(pt.modelId)) {
        priority.push(pt.modelId);
      }
    }

    return placeParetoLabels(candidates, layout.plot, LABEL_METRICS, priority);
  }, [layout, resolvedActiveId, visibleSet]);

  const activeChartPoint: ParetoChartPoint | null = useMemo(() => {
    if (!layout || !resolvedActiveId) return null;
    return layout.points.find((p) => p.modelId === resolvedActiveId) ?? null;
  }, [layout, resolvedActiveId]);

  const frontierPolyline = useMemo(() => {
    if (!layout || layout.frontier.length < 2) return "";
    return layout.frontier.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(" ");
  }, [layout]);

  const pickCards = useMemo(() => {
    const list: Array<{
      role: ParetoTierRole;
      title: string;
      reason: string;
      point: ParetoModelPoint;
      accentClass: string;
      iconBgClass: string;
    }> = [];
    if (pareto.picks.flagship) {
      list.push({
        role: "flagship",
        title: "最强旗舰",
        reason: `综合第 #${pareto.picks.flagship.rank}，复杂架构与难题首选`,
        point: pareto.picks.flagship,
        accentClass: "border-[var(--warning)]/30 hover:border-[var(--warning)]/60",
        iconBgClass: "bg-[var(--warning-soft)] text-[var(--warning)]",
      });
    }
    if (pareto.picks.sweetspot) {
      list.push({
        role: "sweetspot",
        title: "性价比甜点",
        reason: "前沿拐点，能力与单价最均衡",
        point: pareto.picks.sweetspot,
        accentClass: "border-[var(--accent-border)] hover:border-[var(--accent)]",
        iconBgClass: "bg-[var(--accent-soft)] text-[var(--accent)]",
      });
    }
    if (pareto.picks.budget) {
      list.push({
        role: "budget",
        title: "极致省钱",
        reason: "前沿最低价，高频日常任务最划算",
        point: pareto.picks.budget,
        accentClass: "border-[var(--success)]/30 hover:border-[var(--success)]/60",
        iconBgClass: "bg-[var(--success-soft)] text-[var(--success)]",
      });
    }
    return list;
  }, [pareto.picks]);

  const handleFocusModel = (modelId: string) => {
    setActiveId(modelId);
  };

  return (
    <div
      data-testid="pareto-board-view"
      className="flex-1 min-w-0 min-h-0 flex flex-col overflow-hidden bg-[var(--bg-canvas)]/35"
    >
      {/* Sticky Sub-Header Bar */}
      <div className="min-h-[36px] px-3.5 py-1.5 border-b border-[var(--border)] bg-[var(--bg-card)] flex flex-wrap items-center justify-between gap-2 shrink-0">
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          <span className="inline-flex items-center gap-1.5 text-[11.5px] font-medium text-[var(--text-secondary)] whitespace-nowrap tabular-nums">
            <TrendingUp className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
            <span>
              {pareto.summary.eligible > 0
                ? `${pareto.summary.eligible} 款上榜 · ${pareto.summary.frontier} 款帕累托前沿`
                : loading
                  ? "正在拉取 AIHOT 能力榜与实付均价..."
                  : "暂未匹配到能力榜排名"}
            </span>
          </span>

          <button
            type="button"
            onClick={() => void api.openUrl(AIHOT_LEADERBOARD_URL)}
            className="text-[11px] text-[var(--text-muted)] hover:text-[var(--accent)] inline-flex items-center gap-0.5 cursor-pointer transition whitespace-nowrap"
            title="查看 AIHOT 公开综合能力评测榜"
          >
            <span>AIHOT 能力榜</span>
            <ExternalLink className="h-2.5 w-2.5" />
          </button>
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          <div className="tako-tab-seg tako-tab-seg-sm">
            <button
              type="button"
              data-testid="pareto-scope-all"
              data-active={!frontierOnly ? "true" : "false"}
              data-tone="accent"
              onClick={() => setFrontierOnly(false)}
              className="tako-tab-seg-btn"
            >
              全部上榜
            </button>
            <button
              type="button"
              data-testid="pareto-scope-frontier"
              data-active={frontierOnly ? "true" : "false"}
              data-tone="accent"
              onClick={() => setFrontierOnly(true)}
              className="tako-tab-seg-btn"
            >
              仅看前沿
            </button>
          </div>

          <div className="tako-tab-seg tako-tab-seg-sm" title="选择展示币种">
            <button
              type="button"
              data-active={currency === "cny" ? "true" : "false"}
              data-tone="accent"
              onClick={() => onChangeCurrency("cny")}
              className="tako-tab-seg-btn"
            >
              ¥
            </button>
            <button
              type="button"
              data-active={currency === "internal-usd" ? "true" : "false"}
              data-tone="accent"
              onClick={() => onChangeCurrency("internal-usd")}
              className="tako-tab-seg-btn"
            >
              $
            </button>
          </div>

          <div className="tako-tab-seg tako-tab-seg-sm" title="选择计价单位">
            <button
              type="button"
              data-active={tokenUnit === "M" ? "true" : "false"}
              data-tone="accent"
              onClick={() => onChangeTokenUnit("M")}
              className="tako-tab-seg-btn tabular-nums"
            >
              /1M
            </button>
            <button
              type="button"
              data-active={tokenUnit === "K" ? "true" : "false"}
              data-tone="accent"
              onClick={() => onChangeTokenUnit("K")}
              className="tako-tab-seg-btn tabular-nums"
            >
              /1K
            </button>
          </div>
        </div>
      </div>

      {/* Main Scrollable Content */}
      <div
        data-testid="pareto-scroll-container"
        className="flex-1 min-h-0 overflow-y-auto subtle-scroll px-3.5 py-3 flex flex-col gap-3"
      >
        {loading && pareto.points.length === 0 ? (
          <div className="h-full min-h-[260px] flex items-center justify-center text-[13px] text-[var(--text-secondary)]">
            正在同步 AIHOT 能力榜与 Tako 实时实付价格...
          </div>
        ) : pareto.points.length === 0 ? (
          <div className="h-full min-h-[260px] flex flex-col items-center justify-center gap-2.5 text-center px-6">
            <div className="h-10 w-10 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center">
              <Info className="h-5 w-5" />
            </div>
            <div className="text-[13px] font-semibold text-[var(--text-primary)]">
              暂未获取到帕累托能力排名数据
            </div>
            <p className="text-[12px] text-[var(--text-secondary)] max-w-[380px]">
              帕累托前沿需要同时匹配 AIHOT 综合能力榜与 Tako 实时实付价格。请检查网络连接后重试同步。
            </p>
            <button
              type="button"
              onClick={onRefresh}
              className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 cursor-pointer"
            >
              <RefreshCw className="h-3.5 w-3.5" />
              <span>重新同步榜单</span>
            </button>
          </div>
        ) : (
          <>
            {/* 1. Three-Tier Pareto Quick Decision Picks */}
            {pickCards.length > 0 && (
              <section
                data-testid="pareto-picks-strip"
                className="shrink-0 grid grid-cols-1 min-[620px]:grid-cols-3 gap-2.5 tako-view-enter"
              >
                {pickCards.map((card) => {
                  const pt = card.point;
                  const isActive = pt.modelId === resolvedActiveId;
                  const priceText =
                    formatPlazaMoney(pt.priceUsd, { currency, tokenUnit }) ?? "—";
                  const isSimpleIncluded = Boolean(
                    isSimpleMode &&
                      simpleDefaultIds?.has(pt.modelId.toLowerCase()),
                  );
                  return (
                    <button
                      key={card.role}
                      type="button"
                      data-testid={`pareto-pick-${card.role}`}
                      onClick={() => handleFocusModel(pt.modelId)}
                      className={`text-left rounded-[11px] border bg-[var(--bg-card)] px-3 py-2.5 transition cursor-pointer shadow-[var(--shadow-card)] flex flex-col gap-1.5 ${
                        card.accentClass
                      } ${
                        isActive
                          ? "ring-2 ring-[var(--accent)]/25 bg-[var(--accent-soft)]/25"
                          : ""
                      }`}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="inline-flex items-center gap-1.5 min-w-0">
                          <span
                            className={`h-5 w-5 rounded-[6px] inline-flex items-center justify-center shrink-0 ${card.iconBgClass}`}
                          >
                            {card.role === "flagship" ? (
                              <Crown className="h-3 w-3" />
                            ) : card.role === "sweetspot" ? (
                              <Sparkles className="h-3 w-3" />
                            ) : (
                              <Coins className="h-3 w-3" />
                            )}
                          </span>
                          <span className="text-[11.5px] font-semibold text-[var(--text-primary)] truncate">
                            {card.title}
                          </span>
                        </span>
                        <span
                          className={`px-1.5 py-[1px] rounded-[5px] border text-[10.5px] font-mono tabular-nums shrink-0 ${rankPillStyle(pt.rank)}`}
                        >
                          #{pt.rank}
                        </span>
                      </div>

                      <div className="flex items-center justify-between gap-2 min-w-0">
                        <div className="flex items-center gap-1.5 min-w-0">
                          <ModelFamilyIcon family={pt.family} size="sm" />
                          <span className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                            {pt.displayName}
                          </span>
                        </div>
                        <span className="text-[12px] font-semibold font-mono text-[var(--text-primary)] tabular-nums shrink-0">
                          {priceText}
                          <span className="text-[10px] font-normal text-[var(--text-muted)]">
                            /{tokenUnit}
                          </span>
                        </span>
                      </div>

                      <div className="flex items-center justify-between gap-1.5 text-[10.5px] text-[var(--text-muted)]">
                        <span className="truncate">{card.reason}</span>
                        {isSimpleIncluded && (
                          <span className="px-1.5 py-[1px] rounded bg-[var(--accent-soft)] text-[var(--accent)] text-[10px] font-medium shrink-0 whitespace-nowrap">
                            已配默认
                          </span>
                        )}
                      </div>
                    </button>
                  );
                })}
              </section>
            )}

            {/* 2. Interactive Pareto Frontier Scatter Chart Card */}
            <section
              data-testid="pareto-chart-card"
              className="shrink-0 rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden flex flex-col"
            >
              {/* Chart Card Header */}
              <div className="px-3.5 py-2 border-b border-[var(--border)]/80 flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2 min-w-0">
                  <h2 className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                    帕累托前沿图 · 能力排名 × 实付均价
                  </h2>
                  <span className="hidden min-[640px]:inline text-[11px] text-[var(--text-muted)] whitespace-nowrap">
                    越靠左下越强越便宜
                  </span>
                </div>

                <div className="flex items-center gap-3 text-[11px] text-[var(--text-secondary)] shrink-0">
                  <span className="inline-flex items-center gap-1.5">
                    <span className="h-2.5 w-2.5 rounded-full bg-[var(--accent)] ring-2 ring-[var(--accent-soft)]" />
                    <span>帕累托前沿 ({pareto.summary.frontier})</span>
                  </span>
                  {!frontierOnly && (
                    <span className="inline-flex items-center gap-1.5">
                      <span className="h-2 w-2 rounded-full bg-[var(--text-muted)]/55" />
                      <span>其他上榜</span>
                    </span>
                  )}
                </div>
              </div>

              {/* Family Filter Chips inside Chart Card */}
              {familyOptions.length > 1 && (
                <div className="px-3.5 py-1.5 border-b border-[var(--border)]/60 bg-[var(--bg-canvas)]/55 flex flex-wrap items-center gap-1">
                  <button
                    type="button"
                    onClick={() => setSelectedFamily("__all__")}
                    className={`h-5 px-2 rounded-full text-[10.5px] transition cursor-pointer border ${
                      selectedFamily === "__all__"
                        ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent)] font-semibold"
                        : "bg-[var(--bg-card)] border-[var(--border)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    全部厂商
                  </button>
                  {familyOptions.map((item) => {
                    const active = selectedFamily === item.family;
                    return (
                      <button
                        key={item.family}
                        type="button"
                        onClick={() =>
                          setSelectedFamily((prev) =>
                            prev === item.family ? "__all__" : item.family,
                          )
                        }
                        className={`h-5 px-2 rounded-full text-[10.5px] inline-flex items-center gap-1 transition cursor-pointer border ${
                          active
                            ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent)] font-semibold"
                            : "bg-[var(--bg-card)] border-[var(--border)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                        }`}
                      >
                        <span>{item.family}</span>
                        <span className="opacity-65 tabular-nums">{item.count}</span>
                      </button>
                    );
                  })}
                </div>
              )}

              {/* SVG Scatter Plot Area */}
              <div
                ref={chartContainerRef}
                data-testid="pareto-chart-plot"
                className="relative w-full select-none bg-[var(--bg-card)]"
                style={{ height: CHART_HEIGHT }}
              >
                {layout && (
                  <>
                    <svg
                      viewBox={`0 0 ${layout.width} ${layout.height}`}
                      className="pointer-events-none absolute inset-0 h-full w-full"
                      aria-hidden="true"
                    >
                      <defs>
                        <radialGradient
                          id="tako-pareto-sweet-glow"
                          cx="0%"
                          cy="100%"
                          r="75%"
                        >
                          <stop
                            offset="0%"
                            stopColor="var(--accent)"
                            stopOpacity="0.11"
                          />
                          <stop
                            offset="100%"
                            stopColor="var(--accent)"
                            stopOpacity="0"
                          />
                        </radialGradient>
                      </defs>

                      {/* Bottom-left utopian sweet-spot subtle tint */}
                      <rect
                        x={layout.plot.x}
                        y={layout.plot.y}
                        width={layout.plot.width}
                        height={layout.plot.height}
                        fill="url(#tako-pareto-sweet-glow)"
                        rx={4}
                      />

                      {/* Horizontal grid lines */}
                      {layout.yTicks.map((tick) => (
                        <line
                          key={`y-${tick.value}`}
                          x1={layout.plot.x}
                          x2={layout.plot.x + layout.plot.width}
                          y1={tick.y}
                          y2={tick.y}
                          stroke="var(--border)"
                          strokeOpacity={0.75}
                          strokeDasharray="3 4"
                        />
                      ))}

                      {/* Vertical grid lines */}
                      {layout.xTicks.map((tick) => (
                        <line
                          key={`x-${tick.value}`}
                          x1={tick.x}
                          x2={tick.x}
                          y1={layout.plot.y}
                          y2={layout.plot.y + layout.plot.height}
                          stroke="var(--border)"
                          strokeOpacity={0.75}
                          strokeDasharray="3 4"
                        />
                      ))}

                      {/* Axes */}
                      <line
                        x1={layout.plot.x}
                        x2={layout.plot.x}
                        y1={layout.plot.y}
                        y2={layout.plot.y + layout.plot.height}
                        stroke="var(--border-strong)"
                      />
                      <line
                        x1={layout.plot.x}
                        x2={layout.plot.x + layout.plot.width}
                        y1={layout.plot.y + layout.plot.height}
                        y2={layout.plot.y + layout.plot.height}
                        stroke="var(--border-strong)"
                      />

                      {/* Frontier Curve (Glow + Solid Line) */}
                      {frontierPolyline && (
                        <>
                          <polyline
                            points={frontierPolyline}
                            fill="none"
                            stroke="var(--accent)"
                            strokeOpacity={0.18}
                            strokeWidth={6}
                            strokeLinejoin="round"
                            strokeLinecap="round"
                          />
                          <polyline
                            data-testid="pareto-frontier-line"
                            points={frontierPolyline}
                            fill="none"
                            stroke="var(--accent)"
                            strokeWidth={2.2}
                            strokeLinejoin="round"
                            strokeLinecap="round"
                          />
                        </>
                      )}

                      {/* Active Point Crosshair + Halo */}
                      {activeChartPoint && (
                        <>
                          <line
                            x1={activeChartPoint.x}
                            x2={activeChartPoint.x}
                            y1={layout.plot.y}
                            y2={layout.plot.y + layout.plot.height}
                            stroke="var(--accent)"
                            strokeOpacity={0.22}
                            strokeDasharray="2 3"
                          />
                          <line
                            x1={layout.plot.x}
                            x2={layout.plot.x + layout.plot.width}
                            y1={activeChartPoint.y}
                            y2={activeChartPoint.y}
                            stroke="var(--accent)"
                            strokeOpacity={0.22}
                            strokeDasharray="2 3"
                          />
                          <circle
                            cx={activeChartPoint.x}
                            cy={activeChartPoint.y}
                            r={12}
                            fill="var(--accent)"
                            fillOpacity={0.12}
                            stroke="var(--accent)"
                            strokeWidth={1.5}
                          />
                        </>
                      )}

                      {/* Non-frontier Dots */}
                      {layout.points
                        .filter((p) => !p.onFrontier)
                        .map((pt) => {
                          const dimmed = !visibleSet.has(pt.modelId);
                          const isAct = pt.modelId === resolvedActiveId;
                          return (
                            <circle
                              key={`dot-${pt.modelId}`}
                              data-pareto-point={pt.modelId}
                              cx={pt.x}
                              cy={pt.y}
                              r={isAct ? 5.5 : 4}
                              fill={isAct ? "var(--accent)" : "var(--text-muted)"}
                              fillOpacity={dimmed ? 0.16 : isAct ? 1 : 0.52}
                            />
                          );
                        })}

                      {/* Frontier Dots */}
                      {layout.frontier.map((pt) => {
                        const dimmed = !visibleSet.has(pt.modelId);
                        const isAct = pt.modelId === resolvedActiveId;
                        const fillColor =
                          pt.tierRole === "budget"
                            ? "var(--success)"
                            : pt.tierRole === "flagship"
                              ? "var(--warning)"
                              : "var(--accent)";
                        return (
                          <circle
                            key={`fdot-${pt.modelId}`}
                            data-pareto-point={pt.modelId}
                            data-pareto-frontier="true"
                            cx={pt.x}
                            cy={pt.y}
                            r={isAct ? 7 : 6}
                            fill={fillColor}
                            fillOpacity={dimmed ? 0.25 : 1}
                            stroke="var(--bg-card)"
                            strokeWidth={2}
                          />
                        );
                      })}

                      {/* Label Leader Lines */}
                      {labelPlacement.leaders.map((leader, idx) => (
                        <line
                          key={`leader-${idx}`}
                          x1={leader.fromX}
                          y1={leader.fromY}
                          x2={leader.toX}
                          y2={leader.toY}
                          stroke="var(--text-muted)"
                          strokeOpacity={0.45}
                          strokeWidth={1}
                        />
                      ))}

                      {/* Collision-Free Model Labels */}
                      {labelPlacement.labels.map((label) => {
                        const selected = label.modelId === resolvedActiveId;
                        const dimmed = !visibleSet.has(label.modelId);
                        return (
                          <g
                            key={`lbl-${label.modelId}`}
                            opacity={dimmed && !selected ? 0.3 : 1}
                          >
                            <rect
                              x={label.x}
                              y={label.y}
                              width={label.width}
                              height={label.height}
                              rx={4}
                              fill="var(--bg-card)"
                              fillOpacity={0.94}
                              stroke={selected ? "var(--accent)" : "var(--border)"}
                              strokeWidth={selected ? 1.2 : 0.75}
                            />
                            <text
                              x={label.x + (LABEL_METRICS.padding ?? 5)}
                              y={label.y + 13}
                              fontSize={10.5}
                              fontFamily="ui-monospace, SFMono-Regular, Menlo, monospace"
                              fontWeight={label.frontier || selected ? 600 : 500}
                              fill={
                                selected
                                  ? "var(--accent)"
                                  : label.frontier
                                    ? "var(--text-primary)"
                                    : "var(--text-secondary)"
                              }
                            >
                              {label.labelText}
                            </text>
                          </g>
                        );
                      })}
                    </svg>

                    {/* Corner sweet-spot guidance caption */}
                    <span
                      className="pointer-events-none absolute text-[10px] font-medium text-[var(--accent)]/80"
                      style={{
                        left: layout.plot.x + 8,
                        top: layout.plot.y + layout.plot.height - 18,
                      }}
                    >
                      ↖ 越强越省钱
                    </span>

                    {/* Y-Axis Tick Labels */}
                    {layout.yTicks.map((tick) => (
                      <span
                        key={`ylbl-${tick.value}`}
                        className="pointer-events-none absolute pr-2 text-right text-[10px] text-[var(--text-muted)] tabular-nums truncate"
                        style={{
                          left: 0,
                          width: layout.plot.x,
                          top: percentCoord(tick.y, layout.height),
                          transform: "translateY(-50%)",
                        }}
                      >
                        {formatAxisTickPrice(tick.value, currency)}
                      </span>
                    ))}

                    {/* X-Axis Tick Labels */}
                    {layout.xTicks.map((tick) => (
                      <span
                        key={`xlbl-${tick.value}`}
                        className="pointer-events-none absolute text-[10px] text-[var(--text-muted)] tabular-nums"
                        style={{
                          left: percentCoord(tick.x, layout.width),
                          top: percentCoord(
                            layout.plot.y + layout.plot.height,
                            layout.height,
                          ),
                          transform: "translate(-50%, 6px)",
                        }}
                      >
                        #{Math.round(tick.value)}
                      </span>
                    ))}

                    {/* Axis Titles */}
                    <span
                      className="pointer-events-none absolute text-[9.5px] text-[var(--text-muted)]"
                      style={{ left: 6, top: 3 }}
                    >
                      实付/{tokenUnit}
                    </span>
                    <span
                      className="pointer-events-none absolute text-[9.5px] text-[var(--text-muted)]"
                      style={{ right: 16, bottom: 2 }}
                    >
                      AIHOT 综合排名（越小越强）
                    </span>

                    {/* Accessible Interactive Hit Targets */}
                    {layout.points.map((pt) => {
                      const selected = pt.modelId === resolvedActiveId;
                      const priceLabel =
                        formatPlazaMoney(pt.priceUsd, { currency, tokenUnit }) ??
                        "";
                      return (
                        <button
                          key={`hit-${pt.modelId}`}
                          type="button"
                          data-testid={`pareto-dot-${pt.modelId}`}
                          aria-pressed={selected}
                          aria-label={`${pt.displayName}，AIHOT 第 ${pt.rank} 名，实付均价 ${priceLabel}/${tokenUnit}`}
                          onMouseEnter={() => setActiveId(pt.modelId)}
                          onFocus={() => setActiveId(pt.modelId)}
                          onClick={() => setActiveId(pt.modelId)}
                          className="absolute z-10 h-7 w-7 -translate-x-1/2 -translate-y-1/2 rounded-full cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                          style={{
                            left: percentCoord(pt.x, layout.width),
                            top: percentCoord(pt.y, layout.height),
                          }}
                        />
                      );
                    })}
                  </>
                )}
              </div>

              {/* Active Model Inspector Bar */}
              {activePoint && (
                <div
                  data-testid="pareto-active-inspector"
                  className="px-3.5 py-2.5 border-t border-[var(--border)] bg-[var(--bg-subtle)]/55 flex flex-wrap items-center justify-between gap-2.5"
                >
                  <div className="flex items-center gap-2.5 min-w-0 flex-1">
                    <ModelFamilyIcon family={activePoint.family} size="sm" />
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                        <span
                          className={`px-1.5 py-[1px] rounded-[5px] border text-[10.5px] font-mono tabular-nums shrink-0 ${rankPillStyle(activePoint.rank)}`}
                        >
                          #{activePoint.rank}
                        </span>
                        <span className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                          {activePoint.displayName}
                        </span>
                        {activePoint.score != null && (
                          <span className="text-[11px] font-mono text-[var(--text-secondary)] tabular-nums shrink-0">
                            {activePoint.score.toFixed(1)} 分
                          </span>
                        )}
                        {(() => {
                          const roleBadge = tierRoleBadge(activePoint.tierRole);
                          if (roleBadge) {
                            return (
                              <span
                                className={`px-1.5 py-[1px] rounded-[5px] text-[10px] font-semibold shrink-0 whitespace-nowrap ${roleBadge.className}`}
                              >
                                {roleBadge.label}
                              </span>
                            );
                          }
                          if (activePoint.onFrontier) {
                            return (
                              <span className="px-1.5 py-[1px] rounded-[5px] bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent-border)] text-[10px] font-semibold shrink-0 whitespace-nowrap">
                                帕累托前沿
                              </span>
                            );
                          }
                          return null;
                        })()}
                      </div>
                      <div className="mt-0.5 flex flex-wrap items-center gap-1.5 text-[11px] text-[var(--text-muted)] tabular-nums">
                        <span className="font-mono truncate">
                          {activePoint.modelId}
                        </span>
                        {formatContextShort(activePoint.model.contextWindow) && (
                          <>
                            <span className="opacity-50">·</span>
                            <span>
                              {formatContextShort(activePoint.model.contextWindow)}
                            </span>
                          </>
                        )}
                        {formatSpeedShort(activePoint.model.avgTps) && (
                          <>
                            <span className="opacity-50">·</span>
                            <span>{formatSpeedShort(activePoint.model.avgTps)}</span>
                          </>
                        )}
                        {formatOfficialDiscountBadge(
                          activePoint.model.officialMultiplier,
                        ) && (
                          <>
                            <span className="opacity-50">·</span>
                            <span className="text-[var(--success)] font-medium">
                              {formatOfficialDiscountBadge(
                                activePoint.model.officialMultiplier,
                              )}
                            </span>
                          </>
                        )}
                      </div>
                    </div>
                  </div>

                  <div className="flex items-center gap-2 shrink-0 ml-auto">
                    <div className="text-right leading-tight tabular-nums mr-1">
                      <div className="text-[13.5px] font-semibold font-mono text-[var(--text-primary)]">
                        {formatPlazaMoney(activePoint.priceUsd, {
                          currency,
                          tokenUnit,
                        }) ?? "—"}
                        <span className="text-[10.5px] font-normal text-[var(--text-muted)]">
                          /{tokenUnit}
                        </span>
                      </div>
                      <div className="text-[10px] text-[var(--text-muted)]">
                        {activePoint.priceSource === "realized"
                          ? "实付均价"
                          : activePoint.priceSource === "standard"
                            ? "标准负载"
                            : "输入单价"}
                      </div>
                    </div>

                    <button
                      type="button"
                      onClick={() => onCopyId(activePoint.modelId)}
                      className="h-7 px-2 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer transition whitespace-nowrap"
                    >
                      {copiedId === activePoint.modelId ? (
                        <>
                          <Check className="h-3 w-3 text-[var(--success)]" />
                          <span className="text-[var(--success)]">已复制</span>
                        </>
                      ) : (
                        <>
                          <Copy className="h-3 w-3" />
                          <span>复制 ID</span>
                        </>
                      )}
                    </button>

                    {!isSimpleMode && cliTools.length > 0 && onQuickApplyCli && (
                      <div className="relative">
                        <button
                          type="button"
                          onClick={() => setInspectorCliOpen((prev) => !prev)}
                          className="h-7 px-2 rounded-[7px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:bg-[var(--accent)] text-[var(--accent)] hover:text-white text-[11px] font-medium inline-flex items-center gap-0.5 cursor-pointer transition whitespace-nowrap"
                        >
                          <span>用到 CLI</span>
                          <ChevronDown className="h-3 w-3" />
                        </button>
                        {inspectorCliOpen && (
                          <div
                            className="absolute right-0 bottom-8 w-[220px] rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] p-1.5 z-40 flex flex-col gap-0.5"
                            onMouseLeave={() => setInspectorCliOpen(false)}
                          >
                            {cliTools.map((cli) => (
                              <div
                                key={cli.id}
                                className="flex items-center justify-between gap-1 px-1.5 py-1 rounded-[7px] hover:bg-[var(--bg-subtle)]"
                              >
                                <button
                                  type="button"
                                  onClick={() => {
                                    setInspectorCliOpen(false);
                                    onQuickApplyCli(cli.id, activePoint.modelId, false);
                                  }}
                                  className="flex items-center gap-1.5 min-w-0 flex-1 text-left cursor-pointer"
                                >
                                  <CliToolIcon
                                    toolId={cli.id}
                                    className="h-4 w-4 rounded-[4px]"
                                    showBadge={false}
                                  />
                                  <span className="text-[11px] font-medium text-[var(--text-primary)] truncate">
                                    设为 {cli.name}
                                  </span>
                                </button>
                                {cli.installed && (
                                  <button
                                    type="button"
                                    onClick={() => {
                                      setInspectorCliOpen(false);
                                      onQuickApplyCli(
                                        cli.id,
                                        activePoint.modelId,
                                        true,
                                      );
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

                    {activePoint.url && (
                      <button
                        type="button"
                        onClick={() => void api.openUrl(activePoint.url!)}
                        title="在 AIHOT 官网查看该模型评测详情"
                        aria-label={`查看 ${activePoint.displayName} 的 AIHOT 评测`}
                        className="h-7 w-7 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-muted)] hover:text-[var(--text-primary)] inline-flex items-center justify-center cursor-pointer transition shrink-0"
                      >
                        <ExternalLink className="h-3.5 w-3.5" />
                      </button>
                    )}
                  </div>
                </div>
              )}
            </section>

            {/* 3. Synced Pareto Ranking Table */}
            <section
              data-testid="pareto-ranking-table"
              className="shrink-0 rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden"
            >
              <div className="px-3.5 py-2 border-b border-[var(--border)]/80 flex items-center justify-between gap-2">
                <div className="flex items-center gap-2 min-w-0">
                  <h3 className="text-[12px] font-semibold text-[var(--text-primary)]">
                    能力与实付单价榜单
                  </h3>
                  <span className="text-[11px] text-[var(--text-muted)] tabular-nums">
                    共 {visibleTablePoints.length} 款
                  </span>
                </div>
                <span className="text-[10.5px] text-[var(--text-muted)] hidden min-[600px]:inline">
                  悬停或点击行可在上方帕累托图同步定位
                </span>
              </div>

              {visibleTablePoints.length === 0 ? (
                <div className="py-8 text-center text-[12px] text-[var(--text-muted)]">
                  当前筛选条件下暂无上榜模型
                </div>
              ) : (
                <div className="divide-y divide-[var(--border)]/75">
                  {visibleTablePoints.map((pt) => {
                    const isAct = pt.modelId === resolvedActiveId;
                    const priceText =
                      formatPlazaMoney(pt.priceUsd, { currency, tokenUnit }) ??
                      "—";
                    const discountText = formatOfficialDiscountBadge(
                      pt.model.officialMultiplier,
                    );
                    const roleBadge = tierRoleBadge(pt.tierRole);
                    const isSimpleIncluded = Boolean(
                      isSimpleMode &&
                        simpleDefaultIds?.has(pt.modelId.toLowerCase()),
                    );

                    return (
                      <div
                        key={pt.modelId}
                        role="button"
                        tabIndex={0}
                        data-testid={`pareto-row-${pt.modelId}`}
                        data-frontier={pt.onFrontier ? "true" : "false"}
                        onMouseEnter={() => setActiveId(pt.modelId)}
                        onClick={() => setActiveId(pt.modelId)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter" || e.key === " ") {
                            e.preventDefault();
                            setActiveId(pt.modelId);
                          }
                        }}
                        className={`px-3.5 py-2 flex items-center gap-2.5 min-w-0 cursor-pointer transition-colors ${
                          isAct
                            ? "bg-[var(--accent-soft)]/50"
                            : "hover:bg-[var(--bg-subtle)]/55"
                        }`}
                      >
                        {/* Rank */}
                        <span
                          className={`w-[42px] py-0.5 rounded-[6px] border text-center text-[11px] font-mono tabular-nums shrink-0 ${rankPillStyle(pt.rank)}`}
                        >
                          #{pt.rank}
                        </span>

                        {/* Icon + Name + Frontier Status */}
                        <ModelFamilyIcon family={pt.family} size="sm" />
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5 min-w-0">
                            <span className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                              {pt.displayName}
                            </span>
                            {roleBadge ? (
                              <span
                                className={`px-1.5 py-[1px] rounded-[5px] text-[10px] font-semibold shrink-0 whitespace-nowrap ${roleBadge.className}`}
                              >
                                {roleBadge.label}
                              </span>
                            ) : pt.onFrontier ? (
                              <span className="px-1.5 py-[1px] rounded-[5px] bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent-border)] text-[10px] font-semibold shrink-0 whitespace-nowrap">
                                帕累托前沿
                              </span>
                            ) : null}
                            {isSimpleIncluded && (
                              <span className="px-1.5 py-[1px] rounded-[5px] bg-[var(--bg-subtle)] text-[var(--text-secondary)] text-[10px] font-medium shrink-0 whitespace-nowrap">
                                已配默认
                              </span>
                            )}
                          </div>
                          <div className="mt-0.5 flex items-center gap-1.5 text-[10.5px] text-[var(--text-muted)] tabular-nums min-w-0">
                            <span className="font-mono truncate">{pt.modelId}</span>
                            {formatContextShort(pt.model.contextWindow) && (
                              <>
                                <span className="opacity-50 shrink-0">·</span>
                                <span className="shrink-0">
                                  {formatContextShort(pt.model.contextWindow)}
                                </span>
                              </>
                            )}
                            {formatSpeedShort(pt.model.avgTps) && (
                              <>
                                <span className="opacity-50 shrink-0">·</span>
                                <span className="shrink-0">
                                  {formatSpeedShort(pt.model.avgTps)}
                                </span>
                              </>
                            )}
                          </div>
                        </div>

                        {/* Capability Score */}
                        <div className="hidden min-[620px]:flex flex-col items-end w-[74px] shrink-0 tabular-nums">
                          {pt.score != null ? (
                            <>
                              <span className="text-[11.5px] font-mono font-semibold text-[var(--text-primary)]">
                                {pt.score.toFixed(1)}
                              </span>
                              <div className="mt-1 h-1 w-14 rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                                <div
                                  className="h-full rounded-full"
                                  style={{
                                    width: `${Math.max(8, Math.min(100, pt.score))}%`,
                                    backgroundColor: pt.onFrontier
                                      ? "var(--accent)"
                                      : "var(--text-muted)",
                                  }}
                                />
                              </div>
                            </>
                          ) : (
                            <span className="text-[11px] text-[var(--text-muted)]">
                              —
                            </span>
                          )}
                        </div>

                        {/* Realized Price */}
                        <div className="w-[96px] min-[820px]:w-[112px] text-right tabular-nums shrink-0 leading-tight">
                          <div className="text-[13px] font-semibold font-mono text-[var(--text-primary)]">
                            {priceText}
                            <span className="text-[10px] font-normal text-[var(--text-muted)]">
                              /{tokenUnit}
                            </span>
                          </div>
                          {discountText ? (
                            <div className="text-[10px] text-[var(--success)] truncate mt-0.5">
                              {discountText}
                            </div>
                          ) : (
                            <div className="text-[10px] text-[var(--text-muted)] mt-0.5">
                              {pt.priceSource === "realized"
                                ? "实付均价"
                                : "标准负载"}
                            </div>
                          )}
                        </div>

                        {/* Copy Action */}
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            onCopyId(pt.modelId);
                          }}
                          title="复制模型 ID"
                          aria-label={`复制 ${pt.modelId}`}
                          className={`h-6 w-6 rounded-[6px] inline-flex items-center justify-center shrink-0 transition cursor-pointer ${
                            copiedId === pt.modelId
                              ? "text-[var(--success)] bg-[var(--success-soft)]"
                              : "text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]"
                          }`}
                        >
                          {copiedId === pt.modelId ? (
                            <Check className="h-3 w-3" />
                          ) : (
                            <Copy className="h-3 w-3" />
                          )}
                        </button>
                      </div>
                    );
                  })}
                </div>
              )}
            </section>
          </>
        )}
      </div>
    </div>
  );
}
