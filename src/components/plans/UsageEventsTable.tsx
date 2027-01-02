import type { ComputePlan, UsageEventRecord } from "../../lib/planLedgerApi";
import {
  ClientTargetIcon,
  friendlyClientLabel,
  ModelNameIcon,
} from "./PlanAndClientIcons";
import { CleanProviderLogo } from "./vendorPresets";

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

function fmtEventTime(tsMs: number): string {
  if (!tsMs) return "--";
  const d = new Date(tsMs);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function friendlyPlanLabel(p?: ComputePlan, fallback?: string): string {
  if (!p) return fallback || "Tako 账户";
  if (p.kind === "tako_payg") return "Tako 账户";
  if (p.kind === "cloud_seats") return "云端坐席";
  if (p.kind === "official") return "官方原版";
  return p.name;
}

export function UsageEventsTable({
  events,
  loading,
  plansById,
}: {
  events: UsageEventRecord[];
  loading: boolean;
  plansById: Map<string, ComputePlan>;
}) {
  return (
    <div className="rounded-[13px] border border-[var(--border)] bg-[var(--bg-card)] overflow-x-auto">
      <table
        data-testid="ledger-events-table"
        className="w-full border-collapse text-left text-[11.5px] tabular-nums"
      >
        <thead>
          <tr className="bg-[var(--bg-subtle)] text-[var(--text-muted)] border-b border-[var(--border)]">
            <th className="py-2 px-3 font-medium whitespace-nowrap">时间</th>
            <th className="py-2 px-2 font-medium whitespace-nowrap">软件</th>
            <th className="py-2 px-2 font-medium whitespace-nowrap">供应商</th>
            <th className="py-2 px-2 font-medium whitespace-nowrap">模型</th>
            <th className="py-2 px-2 font-medium text-right whitespace-nowrap">输入 / 输出</th>
            <th className="py-2 px-2 font-medium text-right whitespace-nowrap">响应耗时</th>
            <th className="py-2 px-3 font-medium text-right whitespace-nowrap">状态</th>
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
              const matchedPlan = plansById.get(ev.planId);
              return (
                <tr
                  key={`${ev.tsMs}-${ev.clientId}-${idx}`}
                  className="border-b last:border-b-0 border-[var(--border)] hover:bg-[var(--bg-subtle)]/50"
                >
                  <td className="py-2 px-3 text-[var(--text-muted)] whitespace-nowrap font-mono text-[11px]">
                    {fmtEventTime(ev.tsMs)}
                  </td>
                  <td className="py-2 px-2 text-[var(--text-primary)] whitespace-nowrap">
                    <span className="inline-flex items-center gap-1.5">
                      <ClientTargetIcon clientId={ev.clientId} size="xs" />
                      <span>{friendlyClientLabel(ev.clientId)}</span>
                    </span>
                  </td>
                  <td className="py-2 px-2 text-[var(--text-secondary)] max-w-[140px]">
                    <span className="inline-flex items-center gap-1.5 max-w-full">
                      <CleanProviderLogo
                        kind={matchedPlan?.kind}
                        name={ev.planName || ev.planId}
                        baseUrl={matchedPlan?.baseUrl}
                        protocol={matchedPlan?.protocol}
                        className="h-4 w-4"
                      />
                      <span className="truncate">
                        {friendlyPlanLabel(matchedPlan, ev.planName)}
                      </span>
                    </span>
                  </td>
                  <td className="py-2 px-2 text-[var(--text-primary)] font-mono text-[11px] max-w-[175px]">
                    <span className="inline-flex items-center gap-1.5 max-w-full">
                      <ModelNameIcon model={ev.model} size="sm" />
                      <span className="truncate">{ev.model}</span>
                    </span>
                  </td>
                  <td className="py-2 px-2 text-right text-[var(--text-secondary)] whitespace-nowrap">
                    {fmtCompact(ev.inputTokens)} / {fmtCompact(ev.outputTokens)}
                  </td>
                  <td className="py-2 px-2 text-right text-[var(--text-secondary)] whitespace-nowrap">
                    {fmtLatency(ev.ttftMs)}
                  </td>
                  <td className="py-2 px-3 text-right whitespace-nowrap">
                    <span
                      className={`inline-block px-1.5 py-0.5 rounded-[5px] text-[10.5px] font-semibold ${
                        isOk
                          ? "bg-[var(--success-soft)] text-[var(--success)]"
                          : "bg-[var(--danger-soft)] text-[var(--danger)]"
                      }`}
                    >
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
  );
}
