import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Activity,
  ArrowDownLeft,
  ArrowUpRight,
  BarChart3,
  RefreshCw,
  ShieldCheck,
  Trash2,
  Zap,
} from "lucide-react";
import {
  planLedgerApi,
  type ComputePlan,
  type LedgerSummary,
  type UsageEventRecord,
} from "../../lib/planLedgerApi";
import { useHostSdk } from "../../sdk/hostSdk";
import {
  ClientTargetIcon,
  ComputePlanBrandIcon,
  friendlyClientLabel,
  ModelNameIcon,
} from "./PlanAndClientIcons";

export interface UsageLedgerViewProps {
  plans: ComputePlan[];
  loadingParent?: boolean;
  refreshSignal?: number;
  onNotify?: (msg: string) => void;
}

const WINDOW_OPTIONS = [
  { hours: 5, label: "近 5 小时" },
  { hours: 24, label: "今天 (24h)" },
  { hours: 168, label: "近 7 天" },
  { hours: 720, label: "近 30 天" },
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
const SELECT_CLS =
  "h-[28px] max-w-[175px] rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] px-2 text-[11.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]";
const KPI_CARD_CLS =
  "rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)] px-3 py-2.5 flex items-start justify-between gap-2";

function fmtCompact(v: number): string {
  if (!Number.isFinite(v) || v <= 0) return "0";
  if (v >= 1_000_000) return `${(v / 1_000_000).toFixed(2)}M`;
  if (v >= 1_000) return `${(v / 1_000).toFixed(1)}K`;
  return String(Math.round(v));
}

function fmtLatency(ms?: number | null): string {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms <= 0) return "--";
  if (ms >= 1000) return `${(ms / 1000).toFixed(1)} 秒`;
  return `${Math.round(ms)} 毫秒`;
}

function fmtEventTime(tsMs: number): string {
  if (!tsMs) return "--";
  const d = new Date(tsMs);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function friendlyPlanLabel(p?: ComputePlan, fallback?: string): string {
  if (!p) return fallback || "Tako 账号";
  if (p.kind === "tako_payg") return "Tako 账号";
  if (p.kind === "cloud_seats") return "云端包月坐席";
  if (p.kind === "official") return "软件官方原版";
  return p.name;
}

export function UsageLedgerView({
  plans,
  refreshSignal = 0,
  onNotify,
}: UsageLedgerViewProps) {
  const hostSdk = useHostSdk();
  const notify = onNotify ?? hostSdk.notify;

  const [windowHours, setWindowHours] = useState<number>(24);
  const [planFilter, setPlanFilter] = useState<string>("");
  const [clientFilter, setClientFilter] = useState<string>("");
  const [page, setPage] = useState<number>(0);

  const [summary, setSummary] = useState<LedgerSummary | null>(null);
  const [events, setEvents] = useState<UsageEventRecord[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);
  const [clearing, setClearing] = useState(false);

  const plansById = useMemo(() => new Map(plans.map((p) => [p.id, p])), [plans]);

  const loadLedger = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const [sumRes, evRes] = await Promise.all([
        planLedgerApi.getUsageLedgerSummary(windowHours, planFilter || null, clientFilter || null),
        planLedgerApi.getUsageRecentEvents(PAGE_SIZE, page * PAGE_SIZE, planFilter || null, clientFilter || null),
      ]);
      setSummary(sumRes);
      setEvents(evRes);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [windowHours, planFilter, clientFilter, page]);

  useEffect(() => {
    void loadLedger();
  }, [loadLedger, refreshSignal]);

  useEffect(() => {
    if (!confirmClear) return;
    const timer = window.setTimeout(() => setConfirmClear(false), 4000);
    return () => window.clearTimeout(timer);
  }, [confirmClear]);

  const handleClear = async () => {
    if (!confirmClear) { setConfirmClear(true); return; }
    setClearing(true);
    try {
      await planLedgerApi.clearUsageLedger();
      setConfirmClear(false);
      setPage(0);
      notify("已清空使用记录");
      await loadLedger();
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

  const series = summary?.series ?? [];
  const maxSeriesTokens = useMemo(() => {
    let maxVal = 1;
    for (const b of series) {
      const total = b.inputTokens + b.outputTokens + b.cacheReadTokens;
      if (total > maxVal) maxVal = total;
    }
    return maxVal;
  }, [series]);

  const svgW = 640;
  const svgH = 104;
  const padX = 12;
  const padTop = 10;
  const plotW = svgW - padX * 2;
  const plotH = svgH - padTop - 22;

  const areaPath = useMemo(() => {
    if (series.length === 0) return "";
    const step = series.length > 1 ? plotW / (series.length - 1) : plotW;
    const pts = series.map((b, idx) => {
      const total = b.inputTokens + b.outputTokens + b.cacheReadTokens;
      const x = padX + (series.length > 1 ? idx * step : plotW / 2);
      const y = padTop + plotH - (total / maxSeriesTokens) * plotH;
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    });
    const baseY = (padTop + plotH).toFixed(1);
    const firstX = (series.length > 1 ? padX : padX + plotW / 2).toFixed(1);
    const lastX = (series.length > 1 ? padX + plotW : padX + plotW / 2).toFixed(1);
    return `M ${firstX},${baseY} L ${pts.join(" L ")} L ${lastX},${baseY} Z`;
  }, [series, plotW, plotH, maxSeriesTokens]);

  return (
    <section
      data-testid="usage-ledger-section"
      className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-3.5 flex flex-col gap-3 min-w-0"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          <span className="h-7 w-7 rounded-[8px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
            <BarChart3 className="h-3.5 w-3.5" />
          </span>
          <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">使用统计</h2>
          <span className="inline-flex items-center gap-1 text-[10.5px] font-medium px-2 py-0.5 rounded-full border border-[var(--success-border)] bg-[var(--success-soft)] text-[var(--success)]">
            <ShieldCheck className="h-3 w-3 shrink-0" />
            <span>仅在本地统计次数与字数，不记录任何聊天内容</span>
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-1.5 shrink-0">
          <button
            type="button"
            data-testid="ledger-refresh-btn"
            disabled={loading}
            onClick={() => void loadLedger()}
            className="tako-btn-press h-[28px] px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
          >
            <RefreshCw className={`h-3 w-3 ${loading ? "animate-spin" : ""}`} />
            <span>刷新</span>
          </button>
          <button
            type="button"
            data-testid="ledger-clear-btn"
            disabled={clearing}
            onClick={() => void handleClear()}
            className={`tako-btn-press h-[28px] px-2.5 rounded-[7px] border text-[11.5px] font-medium inline-flex items-center gap-1 cursor-pointer disabled:opacity-50 ${
              confirmClear
                ? "border-[var(--danger-border)] bg-[var(--danger-soft)] text-[var(--danger)]"
                : "border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)]"
            }`}
          >
            <Trash2 className="h-3 w-3" />
            <span>{confirmClear ? "再次点击确认清空" : "清空记录"}</span>
          </button>
        </div>
      </div>

      {/* Filter Bar */}
      <div className="flex flex-wrap items-center justify-between gap-2 pt-1 border-t border-[var(--border)]">
        <div className="inline-flex items-center gap-1 p-0.5 rounded-[8px] bg-[var(--bg-subtle)] border border-[var(--border)]">
          {WINDOW_OPTIONS.map((opt) => (
            <button
              key={opt.hours}
              type="button"
              data-testid={`ledger-window-${opt.hours}`}
              onClick={() => { setWindowHours(opt.hours); setPage(0); }}
              className={`h-[24px] px-2.5 rounded-[6px] text-[11.5px] font-medium transition cursor-pointer ${
                windowHours === opt.hours
                  ? "bg-[var(--bg-card)] text-[var(--accent)] shadow-[var(--shadow-segment)]"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
            >
              {opt.label}
            </button>
          ))}
        </div>

        <div className="flex flex-wrap items-center gap-2 min-w-0">
          <select
            data-testid="ledger-filter-plan"
            value={planFilter}
            onChange={(e) => { setPlanFilter(e.target.value); setPage(0); }}
            className={SELECT_CLS}
          >
            <option value="">全部账号</option>
            {plans.map((p) => <option key={p.id} value={p.id}>{friendlyPlanLabel(p)}</option>)}
          </select>
          <select
            data-testid="ledger-filter-client"
            value={clientFilter}
            onChange={(e) => { setClientFilter(e.target.value); setPage(0); }}
            className={SELECT_CLS}
          >
            <option value="">全部软件</option>
            {clientOptions.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
          </select>
        </div>
      </div>

      {error && (
        <div className="rounded-[8px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3 py-2 text-[12px] text-[var(--danger)]">
          读取失败：{error}
        </div>
      )}

      {/* 4 Human-Friendly KPI Cards */}
      <div className="grid grid-cols-2 sm:grid-cols-4 gap-2.5 tabular-nums">
        <div className={KPI_CARD_CLS}>
          <div>
            <div className="text-[11px] text-[var(--text-muted)]">对话次数</div>
            <div className="mt-1 text-[16px] font-bold text-[var(--text-primary)]">
              {summary?.totalRequests ?? 0} 次
            </div>
          </div>
          <span className="h-7 w-7 rounded-[8px] bg-[var(--success-soft)] text-[var(--success)] inline-flex items-center justify-center shrink-0">
            <Activity className="h-3.5 w-3.5" />
          </span>
        </div>

        <div className={KPI_CARD_CLS}>
          <div className="min-w-0">
            <div className="text-[11px] text-[var(--text-muted)] truncate">提问字数 (Tokens)</div>
            <div className="mt-1 flex items-baseline gap-1.5 flex-wrap">
              <span className="text-[16px] font-bold text-[var(--text-primary)]">{fmtCompact(summary?.inputTokens ?? 0)}</span>
              {(summary?.cacheReadTokens ?? 0) > 0 && (
                <span className="text-[10.5px] text-[var(--accent)]">省流 {fmtCompact(summary?.cacheReadTokens ?? 0)}</span>
              )}
            </div>
          </div>
          <span className="h-7 w-7 rounded-[8px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
            <ArrowDownLeft className="h-3.5 w-3.5" />
          </span>
        </div>

        <div className={KPI_CARD_CLS}>
          <div>
            <div className="text-[11px] text-[var(--text-muted)]">回答字数 (Tokens)</div>
            <div className="mt-1 text-[16px] font-bold text-[var(--text-primary)]">{fmtCompact(summary?.outputTokens ?? 0)}</div>
          </div>
          <span className="h-7 w-7 rounded-[8px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
            <ArrowUpRight className="h-3.5 w-3.5" />
          </span>
        </div>

        <div className={KPI_CARD_CLS}>
          <div>
            <div className="text-[11px] text-[var(--text-muted)]">平均响应速度</div>
            <div className="mt-1 text-[16px] font-bold text-[var(--text-primary)]">
              {fmtLatency(summary?.avgTtftMs)}
            </div>
          </div>
          <span className="h-7 w-7 rounded-[8px] bg-[var(--warning-soft)] text-[var(--warning)] inline-flex items-center justify-center shrink-0">
            <Zap className="h-3.5 w-3.5" />
          </span>
        </div>
      </div>

      {/* Trend Chart + Per-App Chips */}
      <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)] px-3 py-2.5 flex flex-col gap-2">
        <div className="flex items-center justify-between text-[11px] text-[var(--text-muted)]">
          <span>使用量趋势</span>
          {(summary?.totalRequests ?? 0) > 0 && <span>最高 {fmtCompact(maxSeriesTokens)}</span>}
        </div>

        <svg data-testid="ledger-trend-svg" viewBox={`0 0 ${svgW} ${svgH}`} className="w-full h-[104px] block" role="img" aria-label="使用量趋势图">
          <line x1={padX} y1={padTop + plotH} x2={svgW - padX} y2={padTop + plotH} stroke="var(--border)" strokeWidth="1" />
          {series.length > 0 ? (
            <>
              {areaPath && <path d={areaPath} fill="var(--accent)" fillOpacity="0.14" />}
              {series.map((b, idx) => {
                const total = b.inputTokens + b.outputTokens + b.cacheReadTokens;
                const slotW = plotW / Math.max(series.length, 1);
                const barW = Math.max(4, Math.min(18, slotW * 0.56));
                const x = padX + idx * slotW + (slotW - barW) / 2;
                const barH = Math.max(total > 0 ? 3 : 0, (total / maxSeriesTokens) * plotH);
                const showLabel = series.length <= 8 || idx === 0 || idx === series.length - 1 || idx % Math.ceil(series.length / 6) === 0;
                return (
                  <g key={`${b.bucketTsMs}-${idx}`}>
                    <rect x={x} y={padTop + plotH - barH} width={barW} height={barH} rx="2" fill="var(--accent)" fillOpacity="0.82">
                      <title>{`${b.label} · ${b.requests} 次`}</title>
                    </rect>
                    {showLabel && (
                      <text x={x + barW / 2} y={svgH - 6} textAnchor="middle" fontSize="9.5" fill="var(--text-muted)">
                        {b.label}
                      </text>
                    )}
                  </g>
                );
              })}
            </>
          ) : (
            <text x={svgW / 2} y={svgH / 2} textAnchor="middle" fontSize="11.5" fill="var(--text-muted)">
              这段时间内还没有使用记录
            </text>
          )}
        </svg>

        {summary && (summary.byPlan.length > 0 || summary.byClient.length > 0) && (
          <div className="flex flex-wrap items-center gap-1.5 pt-1 border-t border-[var(--border)]">
            {summary.byPlan.map((item) => {
              const p = plansById.get(item.planId);
              return (
                <span key={`p-${item.planId}`} className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full bg-[var(--bg-card)] border border-[var(--border)] text-[11px] text-[var(--text-secondary)] tabular-nums">
                  <ComputePlanBrandIcon kind={p?.kind} protocol={p?.protocol} name={item.planName || item.planId} baseUrl={p?.baseUrl} size="xs" />
                  <span className="font-medium text-[var(--text-primary)]">{friendlyPlanLabel(p, item.planName)}</span>
                  <span>{item.requests} 次</span>
                </span>
              );
            })}
            {summary.byClient.map((c) => (
              <span key={`c-${c.clientId}`} className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full bg-[var(--bg-card)] border border-[var(--border)] text-[11px] text-[var(--text-secondary)] tabular-nums">
                <ClientTargetIcon clientId={c.clientId} size="xs" />
                <span className="font-medium text-[var(--text-primary)]">{friendlyClientLabel(c.clientId)}</span>
                <span>{c.requests} 次</span>
              </span>
            ))}
          </div>
        )}
      </div>

      {/* Recent Call Events Table */}
      <div className="overflow-x-auto rounded-[10px] border border-[var(--border)]">
        <table data-testid="ledger-events-table" className="w-full border-collapse text-left text-[11.5px] tabular-nums">
          <thead>
            <tr className="bg-[var(--bg-subtle)] text-[var(--text-muted)] border-b border-[var(--border)]">
              <th className="py-2 px-2.5 font-medium whitespace-nowrap">时间</th>
              <th className="py-2 px-2 font-medium whitespace-nowrap">软件</th>
              <th className="py-2 px-2 font-medium whitespace-nowrap">使用账号</th>
              <th className="py-2 px-2 font-medium whitespace-nowrap">模型</th>
              <th className="py-2 px-2 font-medium text-right whitespace-nowrap">提问 / 回答</th>
              <th className="py-2 px-2 font-medium text-right whitespace-nowrap">响应速度</th>
              <th className="py-2 px-2.5 font-medium text-right whitespace-nowrap">结果</th>
            </tr>
          </thead>
          <tbody>
            {events.length === 0 ? (
              <tr>
                <td colSpan={7} className="py-6 text-center text-[12px] text-[var(--text-muted)]">
                  {loading ? "正在读取记录..." : "暂无调用明细记录"}
                </td>
              </tr>
            ) : (
              events.map((ev, idx) => {
                const isOk = ev.statusCode >= 200 && ev.statusCode < 300;
                const isErr = ev.statusCode >= 400 || ev.statusCode === 0;
                const badgeCls = isOk
                  ? "border-[var(--success-border)] bg-[var(--success-soft)] text-[var(--success)]"
                  : isErr
                    ? "border-[var(--danger-border)] bg-[var(--danger-soft)] text-[var(--danger)]"
                    : "border-[var(--warning-border)] bg-[var(--warning-soft)] text-[var(--warning)]";
                const matchedPlan = plansById.get(ev.planId);
                return (
                  <tr key={`${ev.tsMs}-${ev.clientId}-${idx}`} className="border-b last:border-b-0 border-[var(--border)] hover:bg-[var(--bg-subtle)]">
                    <td className="py-1.5 px-2.5 text-[var(--text-muted)] whitespace-nowrap font-mono text-[11px]">{fmtEventTime(ev.tsMs)}</td>
                    <td className="py-1.5 px-2 text-[var(--text-primary)] whitespace-nowrap">
                      <span className="inline-flex items-center gap-1.5">
                        <ClientTargetIcon clientId={ev.clientId} size="xs" />
                        <span>{friendlyClientLabel(ev.clientId)}</span>
                      </span>
                    </td>
                    <td className="py-1.5 px-2 text-[var(--text-secondary)] max-w-[140px]">
                      <span className="inline-flex items-center gap-1.5 max-w-full">
                        <ComputePlanBrandIcon kind={matchedPlan?.kind} protocol={matchedPlan?.protocol} name={ev.planName || ev.planId} baseUrl={matchedPlan?.baseUrl} size="xs" />
                        <span className="truncate">{friendlyPlanLabel(matchedPlan, ev.planName)}</span>
                      </span>
                    </td>
                    <td className="py-1.5 px-2 text-[var(--text-primary)] font-mono text-[11px] max-w-[165px]">
                      <span className="inline-flex items-center gap-1.5 max-w-full">
                        <ModelNameIcon model={ev.model} size="sm" />
                        <span className="truncate">{ev.model}</span>
                      </span>
                    </td>
                    <td className="py-1.5 px-2 text-right text-[var(--text-secondary)] whitespace-nowrap">
                      {fmtCompact(ev.inputTokens)} / {fmtCompact(ev.outputTokens)}
                    </td>
                    <td className="py-1.5 px-2 text-right text-[var(--text-secondary)] whitespace-nowrap">
                      {fmtLatency(ev.ttftMs)}
                    </td>
                    <td className="py-1.5 px-2.5 text-right whitespace-nowrap">
                      <span className={`inline-block px-1.5 py-0.5 rounded-[5px] text-[10.5px] font-semibold border ${badgeCls}`}>
                        {isOk ? "成功" : `失败 (${ev.statusCode})`}
                      </span>
                    </td>
                  </tr>
                );
              })
            )}
          </tbody>
        </table>
      </div>

      {events.length >= PAGE_SIZE || page > 0 ? (
        <div className="flex items-center justify-between text-[11.5px] text-[var(--text-muted)]">
          <span>第 {page + 1} 页</span>
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              disabled={page === 0 || loading}
              onClick={() => setPage((p) => Math.max(0, p - 1))}
              className="h-[26px] px-2.5 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] disabled:opacity-40 cursor-pointer"
            >
              上一页
            </button>
            <button
              type="button"
              disabled={events.length < PAGE_SIZE || loading}
              onClick={() => setPage((p) => p + 1)}
              className="h-[26px] px-2.5 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] disabled:opacity-40 cursor-pointer"
            >
              下一页
            </button>
          </div>
        </div>
      ) : null}
    </section>
  );
}
