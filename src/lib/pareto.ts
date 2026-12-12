import type { ClientModelOption } from "./api";
import { toPlazaCNY, type PlazaCurrency, type TokenUnit } from "./plaza-pricing";

export type ParetoPriceSource = "realized" | "standard" | "input";
export type ParetoTierRole = "flagship" | "sweetspot" | "budget";

export interface ParetoModelPoint {
  model: ClientModelOption;
  modelId: string;
  displayName: string;
  family: string;
  vendorName: string;
  rank: number;
  score: number | null;
  url: string | null;
  /** Internal USD per 1M tokens (Tako pricing unit; CNY = priceUsd / 3). */
  priceUsd: number;
  priceSource: ParetoPriceSource;
  onFrontier: boolean;
  tierRole: ParetoTierRole | null;
}

export interface ParetoSummary {
  total: number;
  eligible: number;
  frontier: number;
  missingRankOnly: number;
  missingPriceOnly: number;
  missingBoth: number;
}

export interface ParetoPicks {
  flagship: ParetoModelPoint | null;
  sweetspot: ParetoModelPoint | null;
  budget: ParetoModelPoint | null;
}

export interface ParetoBuildResult {
  points: ParetoModelPoint[];
  frontier: ParetoModelPoint[];
  frontierIds: Set<string>;
  summary: ParetoSummary;
  picks: ParetoPicks;
}

export interface ParetoDomain {
  min: number;
  max: number;
}

export interface ParetoChartPoint extends ParetoModelPoint {
  displayPrice: number;
  x: number;
  y: number;
}

export interface ParetoChartLayout {
  width: number;
  height: number;
  plot: { x: number; y: number; width: number; height: number };
  rankDomain: ParetoDomain;
  priceDomain: ParetoDomain;
  points: ParetoChartPoint[];
  frontier: ParetoChartPoint[];
  xTicks: Array<{ value: number; x: number }>;
  yTicks: Array<{ value: number; y: number }>;
}

export type LabelAnchor =
  | "top-left"
  | "top-center"
  | "top-right"
  | "bottom-left"
  | "bottom-center"
  | "bottom-right";

export interface LabelCandidate {
  modelId: string;
  labelText: string;
  x: number;
  y: number;
  frontier: boolean;
}

export interface PlacedLabel {
  modelId: string;
  labelText: string;
  x: number;
  y: number;
  anchor: LabelAnchor;
  frontier: boolean;
  width: number;
  height: number;
}

export interface LabelRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface LabelPlacement {
  labels: PlacedLabel[];
  leaders: Array<{ fromX: number; fromY: number; toX: number; toY: number }>;
}

export interface LabelMetrics {
  charWidth: number;
  lineHeight: number;
  maxChars: number;
  gap: number;
  padding?: number;
}

const CHART_MARGIN = { top: 20, right: 20, bottom: 32, left: 66 };
const MIN_LABEL_WIDTH = 36;
const ANCHOR_ORDER: readonly LabelAnchor[] = [
  "top-right",
  "top-left",
  "bottom-right",
  "bottom-left",
  "top-center",
  "bottom-center",
];

function isPositiveFinite(v: number | null | undefined): v is number {
  return typeof v === "number" && Number.isFinite(v) && v > 0;
}

export function getModelParetoPrice(
  model: Pick<
    ClientModelOption,
    "isFree" | "quotaType" | "realizedUsdPerM" | "standardLoadUsdPerM" | "inputUsdPerM"
  >,
): { usd: number; source: ParetoPriceSource } | null {
  if (model.isFree || model.quotaType === 1) return null;
  if (isPositiveFinite(model.realizedUsdPerM)) {
    return { usd: model.realizedUsdPerM, source: "realized" };
  }
  if (isPositiveFinite(model.standardLoadUsdPerM)) {
    return { usd: model.standardLoadUsdPerM, source: "standard" };
  }
  if (isPositiveFinite(model.inputUsdPerM)) {
    return { usd: model.inputUsdPerM, source: "input" };
  }
  return null;
}

export function convertInternalUsdToDisplayPrice(
  internalUsdPerM: number,
  currency: PlazaCurrency,
  tokenUnit: TokenUnit,
): number {
  const base = currency === "cny" ? toPlazaCNY(internalUsdPerM) : internalUsdPerM;
  return tokenUnit === "K" ? base / 1000 : base;
}

function comparePareto(
  a: { rank: number; priceUsd: number; modelId: string },
  b: { rank: number; priceUsd: number; modelId: string },
): number {
  if (a.rank !== b.rank) return a.rank - b.rank;
  if (a.priceUsd !== b.priceUsd) return a.priceUsd - b.priceUsd;
  return a.modelId.localeCompare(b.modelId);
}

function isParetoChatEligible(model: ClientModelOption): boolean {
  if (model.primaryCapability) {
    return model.primaryCapability === "chat";
  }
  const caps = model.capabilities ?? [];
  if (caps.length === 0) return true;
  if (caps.includes("chat")) return true;
  return !caps.some((c) =>
    ["image", "video", "music", "audio", "tts", "asr", "embed", "search", "systemone"].includes(c),
  );
}

/**
 * Computes the Pareto frontier over (AIHOT rank, Tako realized price).
 * Lower rank (closer to #1) and lower price are both strictly better.
 * A model sits on the frontier iff no other model is simultaneously
 * equal-or-better on both dimensions and strictly better on at least one.
 */
export function buildModelPareto(
  models: readonly ClientModelOption[],
): ParetoBuildResult {
  const chatModels = models.filter(isParetoChatEligible);
  const summary: ParetoSummary = {
    total: chatModels.length,
    eligible: 0,
    frontier: 0,
    missingRankOnly: 0,
    missingPriceOnly: 0,
    missingBoth: 0,
  };

  type RawEligible = Omit<ParetoModelPoint, "onFrontier" | "tierRole">;
  const eligible: RawEligible[] = [];

  for (const model of chatModels) {
    const rank = model.aihotRank;
    const price = getModelParetoPrice(model);
    const hasRank = isPositiveFinite(rank);
    const hasPrice = price != null;

    if (!hasRank && !hasPrice) {
      summary.missingBoth += 1;
      continue;
    }
    if (!hasRank) {
      summary.missingRankOnly += 1;
      continue;
    }
    if (!hasPrice) {
      summary.missingPriceOnly += 1;
      continue;
    }

    eligible.push({
      model,
      modelId: model.id,
      displayName: model.displayName || model.id,
      family: model.family,
      vendorName: model.vendorName ?? model.family,
      rank,
      score: isPositiveFinite(model.aihotScore) ? model.aihotScore : null,
      url: model.aihotUrl ?? null,
      priceUsd: price.usd,
      priceSource: price.source,
    });
  }

  eligible.sort(comparePareto);

  const frontierKeys = new Set<string>();
  let bestPrice = Number.POSITIVE_INFINITY;
  let bestRank = Number.NaN;

  for (const point of eligible) {
    const key = point.modelId.toLowerCase();
    if (point.priceUsd < bestPrice) {
      frontierKeys.add(key);
      bestPrice = point.priceUsd;
      bestRank = point.rank;
    } else if (point.priceUsd === bestPrice && point.rank === bestRank) {
      frontierKeys.add(key);
    }
  }

  const points: ParetoModelPoint[] = eligible.map((point) => ({
    ...point,
    onFrontier: frontierKeys.has(point.modelId.toLowerCase()),
    tierRole: null,
  }));

  const frontier = points.filter((p) => p.onFrontier);

  let flagship: ParetoModelPoint | null = null;
  let sweetspot: ParetoModelPoint | null = null;
  let budget: ParetoModelPoint | null = null;

  if (frontier.length >= 1) {
    flagship = frontier[0];
    flagship.tierRole = "flagship";
  }
  if (frontier.length >= 2) {
    budget = frontier[frontier.length - 1];
    budget.tierRole = "budget";
  }
  if (frontier.length >= 3 && flagship && budget) {
    const minRank = flagship.rank;
    const maxRank = budget.rank;
    const rankSpan = Math.max(1, maxRank - minRank);
    const minLogP = Math.log10(budget.priceUsd);
    const maxLogP = Math.log10(flagship.priceUsd);
    const logSpan = Math.max(1e-6, maxLogP - minLogP);

    let bestCandidate: ParetoModelPoint | null = null;
    let bestDist = Number.POSITIVE_INFINITY;

    for (let i = 1; i < frontier.length - 1; i += 1) {
      const candidate = frontier[i];
      const normRank = (candidate.rank - minRank) / rankSpan;
      const normLogPrice = (Math.log10(candidate.priceUsd) - minLogP) / logSpan;
      const dist = Math.hypot(normRank, normLogPrice);
      if (dist < bestDist) {
        bestDist = dist;
        bestCandidate = candidate;
      }
    }
    if (bestCandidate) {
      sweetspot = bestCandidate;
      sweetspot.tierRole = "sweetspot";
    }
  }

  summary.eligible = points.length;
  summary.frontier = frontier.length;

  return {
    points,
    frontier,
    frontierIds: frontierKeys,
    summary,
    picks: { flagship, sweetspot, budget },
  };
}

function computeRankDomain(ranks: number[]): ParetoDomain {
  const lo = Math.min(...ranks);
  const hi = Math.max(...ranks);
  const pad = Math.max(0.8, (hi - lo) * 0.08);
  return { min: Math.max(0, lo - pad), max: hi + pad };
}

function computePriceDomain(prices: number[]): ParetoDomain {
  const lo = Math.log10(Math.min(...prices));
  const hi = Math.log10(Math.max(...prices));
  const pad = Math.max(0.16, (hi - lo) * 0.14);
  return { min: 10 ** (lo - pad), max: 10 ** (hi + pad) };
}

function computeRankTicks(min: number, max: number): number[] {
  const span = max - min;
  let step = 20;
  if (span <= 8) step = 1;
  else if (span <= 16) step = 2;
  else if (span <= 40) step = 5;
  else if (span <= 80) step = 10;

  const ticks: number[] = [];
  const start = Math.max(1, Math.ceil(min / step) * step);
  for (let value = start; value <= max + 1e-9; value += step) {
    ticks.push(value);
  }
  if (ticks.length === 0) ticks.push(Math.max(1, Math.round((min + max) / 2)));
  return ticks;
}

function computePriceTicks(min: number, max: number): number[] {
  const ticks: number[] = [];
  const lo = Math.floor(Math.log10(min));
  const hi = Math.ceil(Math.log10(max));
  for (let exp = lo; exp <= hi; exp += 1) {
    const value = 10 ** exp;
    if (value >= min && value <= max) ticks.push(value);
  }
  if (ticks.length >= 3) return ticks;

  const dense: number[] = [];
  for (let exp = lo; exp <= hi; exp += 1) {
    for (const mult of [1, 2, 5]) {
      const value = mult * 10 ** exp;
      if (value >= min && value <= max) dense.push(value);
    }
  }
  if (dense.length > 0) return dense;
  return [10 ** ((Math.log10(min) + Math.log10(max)) / 2)];
}

export function layoutParetoChart(
  points: readonly ParetoModelPoint[],
  size: { width: number; height: number },
  currency: PlazaCurrency,
  tokenUnit: TokenUnit,
): ParetoChartLayout | null {
  if (points.length === 0) return null;

  const leftPad = size.width < 580 ? 54 : CHART_MARGIN.left;
  const plot = {
    x: leftPad,
    y: CHART_MARGIN.top,
    width: Math.max(120, size.width - leftPad - CHART_MARGIN.right),
    height: Math.max(120, size.height - CHART_MARGIN.top - CHART_MARGIN.bottom),
  };

  const displayPrices = points.map((p) =>
    convertInternalUsdToDisplayPrice(p.priceUsd, currency, tokenUnit),
  );
  const rankDomain = computeRankDomain(points.map((p) => p.rank));
  const priceDomain = computePriceDomain(displayPrices);

  const rankSpan = rankDomain.max - rankDomain.min || 1;
  const logMin = Math.log10(priceDomain.min);
  const logSpan = Math.log10(priceDomain.max) - logMin || 1;

  const xOf = (rank: number) =>
    plot.x + ((rank - rankDomain.min) / rankSpan) * plot.width;
  const yOf = (displayPrice: number) =>
    plot.y +
    plot.height -
    ((Math.log10(displayPrice) - logMin) / logSpan) * plot.height;

  const laidOut: ParetoChartPoint[] = points.map((point, idx) => {
    const dp = displayPrices[idx];
    return {
      ...point,
      displayPrice: dp,
      x: xOf(point.rank),
      y: yOf(dp),
    };
  });

  return {
    width: size.width,
    height: size.height,
    plot,
    rankDomain,
    priceDomain,
    points: laidOut,
    frontier: laidOut.filter((p) => p.onFrontier),
    xTicks: computeRankTicks(rankDomain.min, rankDomain.max).map((value) => ({
      value,
      x: xOf(value),
    })),
    yTicks: computePriceTicks(priceDomain.min, priceDomain.max).map((value) => ({
      value,
      y: yOf(value),
    })),
  };
}

export function truncateParetoLabel(name: string, maxChars: number): string {
  if (name.length <= maxChars) return name;
  return `${name.slice(0, maxChars - 1)}…`;
}

function measureLabel(text: string, metrics: LabelMetrics): LabelRect {
  const chars = Math.min(text.length, metrics.maxChars);
  const width = Math.max(
    MIN_LABEL_WIDTH,
    chars * metrics.charWidth + 2 * (metrics.padding ?? 0),
  );
  return { x: 0, y: 0, width, height: metrics.lineHeight };
}

function rectsOverlap(a: LabelRect, b: LabelRect, padding: number): boolean {
  return !(
    a.x + a.width + padding <= b.x ||
    b.x + b.width + padding <= a.x ||
    a.y + a.height + padding <= b.y ||
    b.y + b.height + padding <= a.y
  );
}

function candidateRect(
  anchor: LabelAnchor,
  x: number,
  y: number,
  size: LabelRect,
  gap: number,
): LabelRect {
  const right = anchor === "top-right" || anchor === "bottom-right";
  const center = anchor === "top-center" || anchor === "bottom-center";
  const up =
    anchor === "top-left" || anchor === "top-right" || anchor === "top-center";

  let left = x + gap;
  if (center) left = x - size.width / 2;
  else if (!right) left = x - size.width - gap;

  return {
    x: left,
    y: up ? y - size.height - gap : y + gap,
    width: size.width,
    height: size.height,
  };
}

function leaderFor(
  rect: LabelRect,
  point: { x: number; y: number },
  gap: number,
): LabelPlacement["leaders"][number] | null {
  const toX = Math.max(rect.x, Math.min(point.x, rect.x + rect.width));
  const toY = Math.max(rect.y, Math.min(point.y, rect.y + rect.height));
  if (Math.hypot(toX - point.x, toY - point.y) <= gap + 1) return null;
  return { fromX: point.x, fromY: point.y, toX, toY };
}

function segmentCrossesRect(
  segment: LabelPlacement["leaders"][number],
  rect: LabelRect,
  padding: number,
): boolean {
  const box = {
    x: rect.x - padding,
    y: rect.y - padding,
    width: rect.width + padding * 2,
    height: rect.height + padding * 2,
  };
  const dx = segment.toX - segment.fromX;
  const dy = segment.toY - segment.fromY;
  const steps = Math.max(2, Math.ceil(Math.hypot(dx, dy) / 3));
  for (let i = 0; i <= steps; i += 1) {
    const t = i / steps;
    const x = segment.fromX + dx * t;
    const y = segment.fromY + dy * t;
    if (
      x >= box.x &&
      x <= box.x + box.width &&
      y >= box.y &&
      y <= box.y + box.height
    ) {
      return true;
    }
  }
  return false;
}

/**
 * Collision-free label placement for the Pareto scatter plot.
 * Places labels in strict priority order, avoiding every plotted dot,
 * previously placed label, and leader line.
 */
export function placeParetoLabels(
  candidates: readonly LabelCandidate[],
  bounds: { x: number; y: number; width: number; height: number },
  metrics: LabelMetrics,
  priorityOrder: readonly string[],
): LabelPlacement {
  const priority = new Map(priorityOrder.map((id, idx) => [id, idx]));
  const sorted = candidates
    .filter((c) => priority.has(c.modelId))
    .sort((a, b) => {
      const pa = priority.get(a.modelId) ?? Number.MAX_SAFE_INTEGER;
      const pb = priority.get(b.modelId) ?? Number.MAX_SAFE_INTEGER;
      if (pa !== pb) return pa - pb;
      if (a.frontier !== b.frontier) return a.frontier ? -1 : 1;
      return a.y - b.y || a.x - b.x;
    });

  const dots = candidates.map((c) => ({
    x: c.x,
    y: c.y,
    r: c.frontier ? 7 : 4.5,
  }));
  const placed: LabelRect[] = [];
  const labels: PlacedLabel[] = [];
  const leaders: LabelPlacement["leaders"] = [];

  const fits = (rect: LabelRect) =>
    rect.x >= bounds.x - 4 &&
    rect.y >= bounds.y - 4 &&
    rect.x + rect.width <= bounds.x + bounds.width + 4 &&
    rect.y + rect.height <= bounds.y + bounds.height + 4;

  const slotIsFree = (rect: LabelRect, origin: { x: number; y: number }) => {
    if (!fits(rect)) return false;
    if (placed.some((other) => rectsOverlap(rect, other, 3))) return false;
    if (
      dots.some((dot) =>
        rectsOverlap(
          rect,
          {
            x: dot.x - dot.r,
            y: dot.y - dot.r,
            width: dot.r * 2,
            height: dot.r * 2,
          },
          2,
        ),
      )
    ) {
      return false;
    }
    if (leaders.some((leader) => segmentCrossesRect(leader, rect, 2))) {
      return false;
    }
    const own = leaderFor(rect, origin, metrics.gap);
    if (own && placed.some((label) => segmentCrossesRect(own, label, 2))) {
      return false;
    }
    return true;
  };

  for (const point of sorted) {
    const truncated = truncateParetoLabel(point.labelText, metrics.maxChars);
    const size = measureLabel(truncated, metrics);

    let chosen: { anchor: LabelAnchor; rect: LabelRect } | null = null;
    for (const anchor of ANCHOR_ORDER) {
      const rect = candidateRect(anchor, point.x, point.y, size, metrics.gap);
      if (slotIsFree(rect, point)) {
        chosen = { anchor, rect };
        break;
      }
    }

    if (!chosen) {
      const ringSteps = [
        metrics.gap + 12,
        metrics.gap + 26,
        metrics.gap + 42,
        metrics.gap + 62,
      ];
      for (const step of ringSteps) {
        for (const anchor of ANCHOR_ORDER) {
          const rect = candidateRect(anchor, point.x, point.y, size, step);
          if (slotIsFree(rect, point)) {
            chosen = { anchor, rect };
            break;
          }
        }
        if (chosen) break;
      }
    }

    if (!chosen) continue;

    placed.push(chosen.rect);
    labels.push({
      modelId: point.modelId,
      labelText: truncated,
      x: chosen.rect.x,
      y: chosen.rect.y,
      anchor: chosen.anchor,
      frontier: point.frontier,
      width: chosen.rect.width,
      height: chosen.rect.height,
    });

    const leader = leaderFor(chosen.rect, point, metrics.gap);
    if (leader) leaders.push(leader);
  }

  return { labels, leaders };
}
