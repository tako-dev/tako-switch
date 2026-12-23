import type { RouteProbeResult } from "../lib/api";
import {
  formatLatencyMs,
  formatStageTimings,
  probeErrorCategoryLabel,
} from "../lib/network-diagnostics";
import { StatusPill } from "./UiPrimitives";

export interface NetworkRouteProbeCardProps {
  title: string;
  testId: string;
  probe: RouteProbeResult;
  isActiveRoute: boolean;
  bypassedByRuleNote?: boolean;
}

export function NetworkRouteProbeCard({
  title,
  testId,
  probe,
  isActiveRoute,
  bypassedByRuleNote = false,
}: NetworkRouteProbeCardProps) {
  const stages = formatStageTimings(probe);
  const tone: "ok" | "warn" | "neutral" = probe.ok
    ? "ok"
    : !probe.configured
      ? "neutral"
      : "warn";

  return (
    <div
      data-testid={testId}
      className={`rounded-[10px] border px-3 py-2.5 flex flex-col gap-1.5 min-w-0 ${
        probe.ok
          ? "border-[var(--success-border)] bg-[var(--success-soft)]/35"
          : !probe.configured
            ? "border-[var(--border)] bg-[var(--bg-canvas)]/60"
            : "border-[var(--danger-border)] bg-[var(--danger-soft)]/50"
      }`}
    >
      <div className="flex items-center justify-between gap-2 min-w-0">
        <div className="flex items-center gap-1.5 min-w-0">
          <span className="text-[12px] font-semibold text-[var(--text-primary)] truncate">
            {title}
          </span>
          {isActiveRoute && (
            <span
              data-testid={`${testId}-active-badge`}
              className="text-[10px] font-semibold px-1.5 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] shrink-0"
            >
              当前
            </span>
          )}
        </div>
        <StatusPill tone={tone}>
          {probe.ok
            ? probe.httpStatus
              ? `HTTP ${probe.httpStatus}`
              : "正常"
            : probeErrorCategoryLabel(probe.errorCategory)}
        </StatusPill>
      </div>

      <div className="flex items-baseline justify-between gap-2 min-w-0">
        <span className="text-[16px] font-bold tabular-nums text-[var(--text-primary)]">
          {probe.ok
            ? formatLatencyMs(probe.totalMs)
            : !probe.configured
              ? "未启用"
              : probe.totalMs !== null &&
                  probe.totalMs !== undefined &&
                  probe.totalMs > 0
                ? formatLatencyMs(probe.totalMs)
                : "不可达"}
        </span>
        {probe.proxyEndpoint && (
          <span
            title={probe.proxyEndpoint}
            className="text-[10.5px] font-mono text-[var(--text-muted)] truncate max-w-[60%]"
          >
            {probe.proxyEndpoint}
          </span>
        )}
      </div>

      {stages && (
        <div className="text-[10.5px] text-[var(--text-secondary)] tabular-nums truncate">
          {stages}
        </div>
      )}

      {bypassedByRuleNote && probe.ok && (
        <div className="text-[10.5px] text-[var(--accent)] leading-snug">
          已命中系统代理绕过规则（实际走直连）
        </div>
      )}

      {probe.errorDetail && !bypassedByRuleNote && (
        <div
          className={`text-[11px] leading-snug break-words ${
            !probe.configured
              ? "text-[var(--text-secondary)]"
              : "text-[var(--danger)]"
          }`}
        >
          {probe.errorDetail}
        </div>
      )}
    </div>
  );
}
