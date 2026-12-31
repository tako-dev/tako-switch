import { useCallback, useEffect, useMemo, useState } from "react";
import { ChevronDown, ChevronUp, RefreshCw } from "lucide-react";
import type { AccountStatus, CloudSeatsSnapshot, GrowthSnapshot } from "../../lib/api";
import {
  isEnterpriseAccount,
  isTokenUnlimited,
  resolveEnterpriseRemainUsd,
} from "../../lib/growth";
import {
  planLedgerApi,
  type ComputePlan,
  type LedgerSummary,
  type PlanQuotaStatus,
  type UsageEventRecord,
} from "../../lib/planLedgerApi";
import { useHostSdk } from "../../sdk/hostSdk";
import { friendlyClientLabel } from "./PlanAndClientIcons";
import { UsageEventsTable } from "./UsageEventsTable";
import { CleanProviderLogo } from "./vendorPresets";

export interface UsageLedgerViewProps {
  account?: AccountStatus;
  growthSummary?: GrowthSnapshot | null;
  cloudSeats?: CloudSeatsSnapshot | null;
  onOpenCloudSeats?: () => void;
  onNotify?: (msg: string) => void;
}

const WINDOW_OPTIONS = [
  { hours: 24, label: "今天" },
  { hours: 168, label: "7 天" },
  { hours: 720, label: "30 天" },
  { hours: 5, label: "近 5 小时" },
] as const;

const KNOWN_CLIENTS = [
  { id: "antigravity", label: "Antigravity" },
  { id: "claude", label: "Claude" },
  { id: "codex", label: "Codex" },
  { id: "workbuddy", label: "WorkBuddy" },
  { id: "claude-cli", label: "Claude Code" },
  { id: "codex-cli", label: "Codex CLI" },
  { id: "agy-cli", label: "AGY CLI" },
];

const PAGE_SIZE = 12;

function fmtCompact(v: number): string {
  if (!Number.isFinite(v) || v <= 0) return "0";
  if (v >= 1_000_000) return `${(v / 1_000_000).toFixed(1)}M`;
  if (v >= 1_000) return `${(v / 1_000).toFixed(1)}K`;
  return String(Math.round(v));
}

function fmtLatency(ms?: number | null): string {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms <= 0) return "--";
  if (ms >= 1000) return `${(ms / 1000).toFixed(1)} s`;
  return `${Math.round(ms)} ms`;
}

function friendlyPlanLabel(p?: ComputePlan, fallback?: string): string {
  if (!p) return fallback || "Tako 钱包";
  if (p.kind === "tako_payg") return "Tako 钱包";
  if (p.kind === "cloud_seats") return "云端坐席";
  if (p.kind === "official") return "官方原版";
  return p.name;
}

export function UsageLedgerView({
  account,
  growthSummary,
  cloudSeats,
  onOpenCloudSeats,
  onNotify,
}: UsageLedgerViewProps) {
  const hostSdk = useHostSdk();
  const notify = onNotify ?? hostSdk.notify;

  const [plans, setPlans] = useState<ComputePlan[]>([]);
  const [windowHours, setWindowHours] = useState<number>(720);
  const [planFilter, setPlanFilter] = useState<string>("");
  const [clientFilter, setClientFilter] = useState<string>("");
  const [page, setPage] = useState<number>(0);

  const [summary, setSummary] = useState<LedgerSummary | null>(null);
  const [events, setEvents] = useState<UsageEventRecord[]>([]);
  const [showEvents, setShowEvents] = useState<boolean>(false);
  const [thirdPartyQuota, setThirdPartyQuota] = useState<PlanQuotaStatus | null>(null);
  const [probingQuota, setProbingQuota] = useState(false);

  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);
  const [clearing, setClearing] = useState(false);

  const loadAll = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const [regRes, sumRes, evRes] = await Promise.all([
        planLedgerApi.getPlanRegistry(),
        planLedgerApi.getUsageLedgerSummary(
          windowHours,
          planFilter || null,
          clientFilter || null,
        ),
        planLedgerApi.getUsageRecentEvents(
          PAGE_SIZE,
          page * PAGE_SIZE,
          planFilter || null,
          clientFilter || null,
        ),
      ]);
      if (regRes?.plans) setPlans(regRes.plans);
      setSummary(sumRes);
      setEvents(evRes);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [windowHours, planFilter, clientFilter, page]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  useEffect(() => {
    const onPlansUpdated = () => void loadAll();
    window.addEventListener("tako:plans-updated", onPlansUpdated);
    return () => window.removeEventListener("tako:plans-updated", onPlansUpdated);
  }, [loadAll]);

  useEffect(() => {
    if (!confirmClear) return;
    const timer = window.setTimeout(() => setConfirmClear(false), 4000);
    return () => window.clearTimeout(timer);
  }, [confirmClear]);

  const plansById = useMemo(() => new Map(plans.map((p) => [p.id, p])), [plans]);
  const primaryThirdParty = useMemo(
    () => plans.find((p) => p.kind === "third_party_token_plan" && p.enabled) ?? null,
    [plans],
  );

  const handleProbeThirdParty = async (plan: ComputePlan) => {
    setProbingQuota(true);
    try {
      const res = await planLedgerApi.probePlanQuota(plan.id);
      setThirdPartyQuota(res);
    } catch {
      // ignore probe failure
    } finally {
      setProbingQuota(false);
    }
  };

  const handleClear = async () => {
    if (!confirmClear) {
      setConfirmClear(true);
      return;
    }
    setClearing(true);
    try {
      await planLedgerApi.clearUsageLedger();
      setConfirmClear(false);
      setPage(0);
      notify("已清空本地用量统计");
      await loadAll();
    } catch (err) {
      notify(`清空失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setClearing(false);
    }
  };

  const clientOptions = useMemo(() => {
    const map = new Map<string, string>(KNOWN_CLIENTS.map((c) => [c.id, c.label]));
    for (const c of summary?.byClient ?? []) {
      if (!map.has(c.clientId)) map.set(c.clientId, friendlyClientLabel(c.clientId));
    }
    return Array.from(map.entries());
  }, [summary]);

  // Row 1 Balances
  const isEnterprise = isEnterpriseAccount(account, growthSummary);
  const unlimited = isEnterprise && isTokenUnlimited(account, growthSummary?.usage);
  const remainUsd = isEnterprise
    ? resolveEnterpriseRemainUsd(account, growthSummary?.usage)
    : account?.walletRemainUsd;
  const takoBalText = !account?.loggedIn
    ? "未登录"
    : unlimited
      ? "无限额"
      : typeof remainUsd === "number"
        ? `$${remainUsd.toFixed(2)}`
        : "--";

  const seatSum = cloudSeats?.mySummary;
  const gemPct = seatSum?.combinedQuota?.geminiUsable7dPct ?? seatSum?.usable7dPct;
  const claPct = seatSum?.combinedQuota?.claudeUsable7dPct;
  const seatValueText = seatSum?.totalSeats
    ? typeof gemPct === "number" && typeof claPct === "number"
      ? `${Math.round(gemPct)}% · ${Math.round(claPct)}%`
      : typeof gemPct === "number"
        ? `${Math.round(gemPct)}%`
        : `${seatSum.totalSeats}x 在线`
    : "按需开通";

  // Row 2 KPI calculations
  const inTok = summary?.inputTokens ?? 0;
  const outTok = summary?.outputTokens ?? 0;
  const cacheTok = summary?.cacheReadTokens ?? 0;
  const totalTok = inTok + outTok;
  const cacheHitPct =
    inTok + cacheTok > 0 ? Math.round((cacheTok / (inTok + cacheTok)) * 100) : 0;
  const totalReq = summary?.totalRequests ?? 0;
  const okReq = summary?.successRequests ?? 0;
  const successRate = totalReq > 0 ? ((okReq / totalReq) * 100).toFixed(1) : "100";
  const topClientsText =
    (summary?.byClient ?? []).length > 0
      ? (summary?.byClient ?? [])
          .slice(0, 3)
          .map((c) => `${friendlyClientLabel(c.clientId)} ${c.requests}`)
          .join(" · ")
      : "尚未产生调用";

  // Row 3 Stacked Two-Tone Bar Chart
  const series = summary?.series ?? [];
  const maxSeriesTokens = useMemo(() => {
    let maxVal = 1;
    for (const b of series) {
      const t = b.inputTokens + b.outputTokens + b.cacheReadTokens;
      if (t > maxVal) maxVal = t;
    }
    return maxVal;
  }, [series]);

  const svgW = 760;
  const svgH = 126;
  const padX = 10;
  const padTop = 8;
  const plotW = svgW - padX * 2;
  const plotH = svgH - padTop - 22;

  return (
    <div
      data-testid="usage-ledger-section"
      className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] py-[var(--density-subpage-py)] flex flex-col gap-3.5 overflow-x-hidden min-w-0"
    >
      {/* Top Filter Bar matching design-05-usage.png */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="inline-flex items-center p-[3px] rounded-[9.5px] bg-[var(--bg-pill)] gap-0.5">
          {WINDOW_OPTIONS.map((opt) => {
            const active = windowHours === opt.hours;
            return (
              <button
                key={opt.hours}
                type="button"
                data-testid={`ledger-window-${opt.hours}`}
                onClick={() => {
                  setWindowHours(opt.hours);
                  setPage(0);
                }}
                className={`h-[26px] px-3 rounded-[7px] text-[12px] transition cursor-pointer ${
                  active
                    ? "bg-[var(--bg-card)] text-[var(--text-primary)] font-semibold shadow-[var(--shadow-segment)]"
                    : "text-[var(--text-secondary)] hover:text-[var(--text-primary)] font-medium"
                }`}
              >
                {opt.label}
              </button>
            );
          })}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <select
            data-testid="ledger-filter-plan"
            value={planFilter}
            onChange={(e) => {
              setPlanFilter(e.target.value);
              setPage(0);
            }}
            className="h-[28px] max-w-[156px] rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 text-[12px] font-medium text-[var(--text-primary)] outline-none cursor-pointer"
          >
            <option value="">全部供应商</option>
            {plans.map((p) => (
              <option key={p.id} value={p.id}>
                {friendlyPlanLabel(p)}
              </option>
            ))}
          </select>

          <select
            data-testid="ledger-filter-client"
            value={clientFilter}
            onChange={(e) => {
              setClientFilter(e.target.value);
              setPage(0);
            }}
            className="h-[28px] max-w-[144px] rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 text-[12px] font-medium text-[var(--text-primary)] outline-none cursor-pointer"
          >
            <option value="">全部软件</option>
            {clientOptions.map(([id, label]) => (
              <option key={id} value={id}>
                {label}
              </option>
            ))}
          </select>

          <button
            type="button"
            data-testid="ledger-refresh-btn"
            disabled={loading}
            onClick={() => void loadAll()}
            title="刷新用量统计"
            className="h-[28px] w-[28px] rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] inline-flex items-center justify-center cursor-pointer disabled:opacity-50"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
          </button>
        </div>
      </div>

      {error && (
        <div className="rounded-[10px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3.5 py-2 text-[12px] text-[var(--danger)]">
          读取失败：{error}
        </div>
      )}

      {/* Row 1: 3 Clean Balance Cards */}
      <div className="grid grid-cols-1 sm:grid-cols-3 gap-3 tabular-nums">
        <div className="rounded-[13px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-4 py-3 flex flex-col justify-between gap-3">
          <div className="flex items-center gap-2 text-[13px] font-semibold text-[var(--text-primary)]">
            <CleanProviderLogo kind="tako_payg" className="h-5 w-5" />
            <span>Tako 钱包</span>
          </div>
          <div className="flex items-baseline justify-between gap-2">
            <span className="text-[12px] text-[var(--text-muted)]">可用余额</span>
            <span className="text-[18px] font-bold tracking-tight text-[var(--text-primary)]">
              {takoBalText}
            </span>
          </div>
        </div>

        <div
          onClick={() => onOpenCloudSeats?.()}
          className={`rounded-[13px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-4 py-3 flex flex-col justify-between gap-3 ${
            onOpenCloudSeats ? "cursor-pointer hover:border-[var(--border-strong)]" : ""
          }`}
        >
          <div className="flex items-center gap-2 text-[13px] font-semibold text-[var(--text-primary)]">
            <CleanProviderLogo kind="cloud_seats" className="h-5 w-5" />
            <span>
              云端坐席{seatSum?.totalSeats ? ` (${seatSum.totalSeats}x)` : ""}
            </span>
          </div>
          <div className="flex items-baseline justify-between gap-2">
            <span className="text-[12px] text-[var(--text-muted)]">
              {seatSum?.totalSeats ? "Gemini · Claude 余量" : "包月专属席位"}
            </span>
            <span className="text-[18px] font-bold tracking-tight text-[var(--text-primary)]">
              {seatValueText}
            </span>
          </div>
        </div>

        <div className="rounded-[13px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-4 py-3 flex flex-col justify-between gap-3">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-[13px] font-semibold text-[var(--text-primary)] min-w-0">
              <CleanProviderLogo
                kind={primaryThirdParty ? "third_party_token_plan" : "official"}
                name={primaryThirdParty?.name}
                baseUrl={primaryThirdParty?.baseUrl}
                protocol={primaryThirdParty?.protocol}
                className="h-5 w-5"
              />
              <span className="truncate">
                {primaryThirdParty ? primaryThirdParty.name : "第三方供应商"}
              </span>
            </div>
            {primaryThirdParty && primaryThirdParty.quotaTracker.mode !== "none" && (
              <button
                type="button"
                disabled={probingQuota}
                onClick={() => void handleProbeThirdParty(primaryThirdParty)}
                className="text-[11px] text-[var(--accent)] hover:underline shrink-0 cursor-pointer"
              >
                {probingQuota ? "查询中..." : "刷新"}
              </button>
            )}
          </div>
          <div className="flex items-baseline justify-between gap-2">
            <span className="text-[12px] text-[var(--text-muted)]">
              {primaryThirdParty ? "套餐状态" : "自带 API Key"}
            </span>
            <span className="text-[18px] font-bold tracking-tight text-[var(--text-primary)]">
              {thirdPartyQuota && typeof thirdPartyQuota.remaining === "number"
                ? `${fmtCompact(thirdPartyQuota.remaining)} ${thirdPartyQuota.currencyLabel}`
                : primaryThirdParty
                  ? "生效中"
                  : `已接入 ${plans.filter((p) => p.kind === "third_party_token_plan").length} 家`}
            </span>
          </div>
        </div>
      </div>

      {/* Row 2: 4-Column Big Stat Strip */}
      <div className="rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] grid grid-cols-2 sm:grid-cols-4 divide-y sm:divide-y-0 sm:divide-x divide-[var(--border)] overflow-hidden tabular-nums">
        <div className="p-4 flex flex-col gap-1">
          <div className="text-[22px] font-bold tracking-tight text-[var(--text-primary)]">
            {fmtCompact(totalTok)}
          </div>
          <div className="text-[11px] font-semibold text-[var(--text-secondary)]">总 TOKEN</div>
          <div className="text-[11.5px] text-[var(--text-muted)] truncate">
            输入 {fmtCompact(inTok)} · 输出 {fmtCompact(outTok)}
          </div>
        </div>

        <div className="p-4 flex flex-col gap-1">
          <div className="text-[22px] font-bold tracking-tight text-[var(--text-primary)]">
            {fmtCompact(cacheTok)}
          </div>
          <div className="text-[11px] font-semibold text-[var(--text-secondary)]">缓存命中读取</div>
          <div className="text-[11.5px] text-[var(--text-muted)] truncate">
            命中率 {cacheHitPct}%
          </div>
        </div>

        <div className="p-4 flex flex-col gap-1">
          <div className="text-[22px] font-bold tracking-tight text-[var(--text-primary)]">
            {fmtLatency(summary?.avgTtftMs)}
          </div>
          <div className="text-[11px] font-semibold text-[var(--text-secondary)]">平均响应耗时</div>
          <div className="text-[11.5px] text-[var(--text-muted)] truncate">
            成功率 {successRate}%
          </div>
        </div>

        <div className="p-4 flex flex-col gap-1">
          <div className="text-[22px] font-bold tracking-tight text-[var(--text-primary)]">
            {totalReq}
          </div>
          <div className="text-[11px] font-semibold text-[var(--text-secondary)]">次调用</div>
          <div className="text-[11.5px] text-[var(--text-muted)] truncate">{topClientsText}</div>
        </div>
      </div>

      {/* Row 3: Minimalist Two-Tone Stacked Trend Bar Chart */}
      <div className="rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-4 pt-3.5 pb-3 flex flex-col gap-2">
        <div className="flex items-center justify-between text-[11.5px] text-[var(--text-muted)]">
          <span>消耗趋势（深色：输出 · 浅色：输入与缓存）</span>
          {totalReq > 0 && <span className="tabular-nums">{fmtCompact(maxSeriesTokens)}</span>}
        </div>

        <svg
          data-testid="ledger-trend-svg"
          viewBox={`0 0 ${svgW} ${svgH}`}
          className="w-full h-[116px] block"
          role="img"
          aria-label="Token 用量趋势图"
        >
          {series.length > 0 ? (
            series.map((b, idx) => {
              const inAndCache = b.inputTokens + b.cacheReadTokens;
              const out = b.outputTokens;
              const total = inAndCache + out;
              const slotW = plotW / Math.max(series.length, 1);
              const barW = Math.max(6, Math.min(26, slotW * 0.72));
              const x = padX + idx * slotW + (slotW - barW) / 2;
              const totalH = Math.max(total > 0 ? 5 : 0, (total / maxSeriesTokens) * plotH);
              const capH = total > 0 ? Math.max(3.5, Math.min(totalH, (out / total) * totalH)) : 0;
              const bodyH = Math.max(0, totalH - capH);
              const topY = padTop + plotH - totalH;
              const showLabel =
                series.length <= 8 ||
                idx === 0 ||
                idx === series.length - 1 ||
                idx % Math.ceil(series.length / 5) === 0;
              return (
                <g key={`${b.bucketTsMs}-${idx}`}>
                  {bodyH > 0 && (
                    <rect
                      x={x}
                      y={topY + capH}
                      width={barW}
                      height={bodyH}
                      rx="1.5"
                      fill="var(--accent)"
                      fillOpacity="0.28"
                    />
                  )}
                  {capH > 0 && (
                    <rect
                      x={x}
                      y={topY}
                      width={barW}
                      height={capH}
                      rx="2"
                      fill="var(--accent)"
                    >
                      <title>{`${b.label} · ${b.requests} 次 · ${fmtCompact(total)} Tokens`}</title>
                    </rect>
                  )}
                  {showLabel && (
                    <text
                      x={x + barW / 2}
                      y={svgH - 4}
                      textAnchor="middle"
                      fontSize="10.5"
                      fill="var(--text-muted)"
                    >
                      {b.label}
                    </text>
                  )}
                </g>
              );
            })
          ) : (
            <text
              x={svgW / 2}
              y={svgH / 2}
              textAnchor="middle"
              fontSize="12"
              fill="var(--text-muted)"
            >
              所选时间范围内暂无调用记录
            </text>
          )}
        </svg>
      </div>

      {/* Calm Footer + Collapsible Call Detail Table */}
      <div className="flex flex-wrap items-center justify-between gap-2 px-1 text-[12px] text-[var(--text-muted)]">
        <button
          type="button"
          data-testid="toggle-ledger-events-btn"
          onClick={() => setShowEvents((v) => !v)}
          className="inline-flex items-center gap-1 font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
        >
          <span>{showEvents ? "收起单次调用明细" : "查看最近单次调用明细"}</span>
          {showEvents ? <ChevronUp className="h-3.5 w-3.5" /> : <ChevronDown className="h-3.5 w-3.5" />}
        </button>

        <div className="flex items-center gap-3">
          <span>仅在本机统计次数与字数，不记录任何聊天内容</span>
          <button
            type="button"
            data-testid="ledger-clear-btn"
            disabled={clearing}
            onClick={() => void handleClear()}
            className={`font-medium cursor-pointer disabled:opacity-50 ${
              confirmClear
                ? "text-[var(--danger)] underline"
                : "text-[var(--text-muted)] hover:text-[var(--danger)]"
            }`}
          >
            {confirmClear ? "再次点击确认清空" : "清空统计"}
          </button>
        </div>
      </div>

      {showEvents && (
        <UsageEventsTable events={events} loading={loading} plansById={plansById} />
      )}
    </div>
  );
}
