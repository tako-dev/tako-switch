import { useMemo, useState } from "react";
import { ArrowRight, BarChart3, Sparkles } from "lucide-react";
import type { DesktopUsage } from "../../lib/api";
import {
  fillDailyGaps,
  formatDayBucketLabel,
  formatShortDate,
  formatUsd,
  hasUsageActivity,
} from "../../lib/growth";

interface UsageTrendProps {
  usage: DesktopUsage | null;
  days: 7 | 30;
  loading: boolean;
  scopeLabel?: string;
  onChangeDays: (days: 7 | 30) => void;
  onGoHome: () => void;
}

export function UsageTrend({
  usage,
  days,
  loading,
  scopeLabel,
  onChangeDays,
  onGoHome,
}: UsageTrendProps) {
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);

  const series = useMemo(
    () => fillDailyGaps(usage?.daily ?? [], usage?.range, days),
    [usage?.daily, usage?.range, days],
  );

  const active = hasUsageActivity(usage);

  const stats = useMemo(() => {
    const total = usage?.summary.totalConsumeUsd ?? series.reduce((s, d) => s + d.consumeUsd, 0);
    const avg = series.length > 0 ? total / series.length : 0;
    let peak = series[0] ?? null;
    for (const d of series) {
      if (!peak || d.consumeUsd > peak.consumeUsd) {
        peak = d;
      }
    }
    const maxVal = peak ? peak.consumeUsd : 0;
    return { total, avg, peak, maxVal };
  }, [series, usage?.summary.totalConsumeUsd]);

  const bucketLabel = formatDayBucketLabel(usage?.range.dayBucket);
  const hovered = hoverIdx !== null ? series[hoverIdx] ?? null : null;

  // Responsive pure-SVG coordinate space
  const svgW = 640;
  const svgH = 128;
  const padTop = 14;
  const padBottom = 22;
  const padX = 6;
  const plotW = svgW - padX * 2;
  const plotH = svgH - padTop - padBottom;
  const count = Math.max(1, series.length);
  const gap = count > 14 ? 4 : 12;
  const barW = Math.max(6, (plotW - gap * (count - 1)) / count);

  return (
    <section
      data-testid="growth-usage-trend"
      className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-3 min-w-0"
    >
      <div className="flex items-center justify-between gap-2 flex-wrap">
        <div className="flex items-center gap-2 min-w-0">
          <span className="h-6 w-6 rounded-[7px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
            <BarChart3 className="h-3.5 w-3.5" strokeWidth={1.9} />
          </span>
          <h2 className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
            消耗趋势
          </h2>
          {scopeLabel && (
            <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded bg-[var(--system-soft)] text-[var(--system)] border border-[var(--system-border)] shrink-0">
              {scopeLabel}
            </span>
          )}
          <span className="text-[11px] text-[var(--text-muted)] shrink-0">
            按{bucketLabel}汇总
          </span>
        </div>

        <div
          role="group"
          aria-label="趋势时间范围"
          className="inline-flex items-center rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)] p-0.5 shrink-0"
        >
          {([7, 30] as const).map((opt) => {
            const selected = days === opt;
            return (
              <button
                key={opt}
                type="button"
                data-testid={`growth-days-${opt}`}
                aria-pressed={selected}
                onClick={() => onChangeDays(opt)}
                className={`h-[24px] px-2.5 rounded-[6px] text-[11.5px] font-medium transition cursor-pointer ${
                  selected
                    ? "bg-[var(--bg-card)] text-[var(--text-primary)] shadow-[var(--shadow-segment)]"
                    : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
              >
                近 {opt} 天
              </button>
            );
          })}
        </div>
      </div>

      {loading && !usage ? (
        <div className="h-[136px] rounded-[9px] bg-[var(--bg-subtle)] animate-pulse" />
      ) : !active ? (
        <div
          data-testid="growth-usage-empty"
          className="rounded-[10px] border border-dashed border-[var(--border-strong)] bg-[var(--bg-subtle)]/60 px-4 py-5 flex flex-col sm:flex-row items-start sm:items-center justify-between gap-3"
        >
          <div className="flex items-start gap-2.5 min-w-0">
            <span className="h-8 w-8 rounded-[9px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0 mt-0.5">
              <Sparkles className="h-4 w-4" />
            </span>
            <div className="min-w-0">
              <div className="text-[12.5px] font-semibold text-[var(--text-primary)]">
                近 {days} 天还没有用量记录
              </div>
              <p className="text-[11.5px] text-[var(--text-secondary)] mt-0.5">
                还没有用量，去首页把 Claude / Codex / Antigravity 切到 Tako 试试。
              </p>
            </div>
          </div>
          <button
            type="button"
            data-testid="growth-empty-go-home"
            onClick={onGoHome}
            className="h-[29px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-hover)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 shrink-0 transition cursor-pointer"
          >
            <span>回首页</span>
            <ArrowRight className="h-3.5 w-3.5" />
          </button>
        </div>
      ) : (
        <>
          <div className="relative rounded-[9px] bg-[var(--bg-subtle)]/50 border border-[var(--border)]/70 px-2.5 pt-2 pb-1">
            {hovered && (
              <div className="absolute right-3 top-2 z-10 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] px-2 py-1 text-[11px] shadow-[var(--shadow-card)] pointer-events-none tabular-nums">
                <span className="text-[var(--text-secondary)]">{hovered.date}</span>
                <span className="mx-1.5 text-[var(--border-strong)]">·</span>
                <span className="font-semibold text-[var(--text-primary)]">
                  消耗 {formatUsd(hovered.consumeUsd)}
                </span>
                {hovered.creditUsd > 0 && (
                  <span className="ml-1.5 text-[var(--success)]">
                    +{formatUsd(hovered.creditUsd)}
                  </span>
                )}
              </div>
            )}

            <svg
              viewBox={`0 0 ${svgW} ${svgH}`}
              className="w-full h-[126px] block select-none"
              role="img"
              aria-label={`近 ${days} 天每日消耗趋势图`}
              onMouseLeave={() => setHoverIdx(null)}
            >
              {/* Horizontal baseline & mid guide */}
              <line
                x1={padX}
                y1={padTop + plotH}
                x2={svgW - padX}
                y2={padTop + plotH}
                stroke="var(--border)"
                strokeWidth="1"
              />
              <line
                x1={padX}
                y1={padTop + plotH / 2}
                x2={svgW - padX}
                y2={padTop + plotH / 2}
                stroke="var(--border)"
                strokeDasharray="3 4"
                strokeWidth="1"
                opacity="0.7"
              />

              {series.map((item, idx) => {
                const ratio = stats.maxVal > 0 ? item.consumeUsd / stats.maxVal : 0;
                const h = item.consumeUsd > 0 ? Math.max(4, ratio * plotH) : 2;
                const x = padX + idx * (barW + gap);
                const y = padTop + plotH - h;
                const isHovered = hoverIdx === idx;
                const showLabel =
                  count <= 7 || idx === 0 || idx === count - 1 || idx % 6 === 0;

                return (
                  <g
                    key={item.date}
                    onMouseEnter={() => setHoverIdx(idx)}
                    className="cursor-pointer"
                  >
                    {/* Transparent hover hit column */}
                    <rect
                      x={x - gap / 2}
                      y={padTop}
                      width={barW + gap}
                      height={plotH + padBottom}
                      fill="transparent"
                    />
                    <rect
                      x={x}
                      y={y}
                      width={barW}
                      height={h}
                      rx={Math.min(4, barW / 2)}
                      fill={
                        item.consumeUsd > 0
                          ? isHovered
                            ? "var(--accent-hover)"
                            : "var(--accent)"
                          : "var(--border-strong)"
                      }
                      opacity={item.consumeUsd > 0 ? (isHovered ? 1 : 0.86) : 0.45}
                    />
                    {showLabel && (
                      <text
                        x={x + barW / 2}
                        y={svgH - 5}
                        textAnchor={
                          idx === 0
                            ? "start"
                            : idx === count - 1
                              ? "end"
                              : "middle"
                        }
                        fill="var(--text-muted)"
                        fontSize="10.5"
                      >
                        {formatShortDate(item.date)}
                      </text>
                    )}
                  </g>
                );
              })}
            </svg>
          </div>

          <div className="flex items-center flex-wrap gap-x-4 gap-y-1 text-[11.5px] text-[var(--text-secondary)] tabular-nums">
            <span>
              合计{" "}
              <strong className="font-semibold text-[var(--text-primary)]">
                {formatUsd(stats.total)}
              </strong>
            </span>
            <span>
              日均{" "}
              <strong className="font-semibold text-[var(--text-primary)]">
                {formatUsd(stats.avg)}
              </strong>
            </span>
            {stats.peak && stats.peak.consumeUsd > 0 && (
              <span>
                峰值 {formatShortDate(stats.peak.date)}{" "}
                <strong className="font-semibold text-[var(--text-primary)]">
                  {formatUsd(stats.peak.consumeUsd)}
                </strong>
              </span>
            )}
          </div>
        </>
      )}
    </section>
  );
}
