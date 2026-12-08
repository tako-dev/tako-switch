import { Cpu } from "lucide-react";
import type { DesktopUsage } from "../../lib/api";
import {
  formatCompactNumber,
  formatUsd,
  inferModelFamily,
} from "../../lib/growth";
import { ModelFamilyIcon } from "../ModelIcons";

interface TopModelsProps {
  usage: DesktopUsage | null;
  days: 7 | 30;
  loading: boolean;
  scopeLabel?: string;
}

export function TopModels({ usage, days, loading, scopeLabel }: TopModelsProps) {
  const models = usage?.topModels?.slice(0, 5) ?? [];
  const totalRequests = usage?.summary.requests ?? 0;

  return (
    <section
      data-testid="growth-top-models"
      className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-3 min-w-0"
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2 min-w-0">
          <span className="h-6 w-6 rounded-[7px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
            <Cpu className="h-3.5 w-3.5" strokeWidth={1.9} />
          </span>
          <h2 className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
            Top 模型
          </h2>
          {scopeLabel && (
            <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded bg-[var(--system-soft)] text-[var(--system)] border border-[var(--system-border)] shrink-0">
              {scopeLabel}
            </span>
          )}
          <span className="text-[11px] text-[var(--text-muted)] shrink-0">
            {days === 30 ? "近 30 天" : "近 7 天"}
          </span>
        </div>
        {totalRequests > 0 && (
          <span className="text-[11.5px] font-medium text-[var(--text-secondary)] tabular-nums shrink-0">
            共 {formatCompactNumber(totalRequests)} 次请求
          </span>
        )}
      </div>

      {loading && !usage ? (
        <div className="flex flex-col gap-2">
          {[0, 1, 2].map((i) => (
            <div
              key={i}
              className="h-9 rounded-[8px] bg-[var(--bg-subtle)] animate-pulse"
            />
          ))}
        </div>
      ) : models.length === 0 ? (
        <div className="flex-1 min-h-[132px] rounded-[9px] border border-dashed border-[var(--border)] bg-[var(--bg-subtle)]/50 px-3 py-5 flex flex-col items-center justify-center text-center">
          <p className="text-[12px] font-medium text-[var(--text-secondary)]">
            暂无模型调用分布
          </p>
          <p className="text-[11px] text-[var(--text-muted)] mt-1">
            使用任意客户端发起对话后，这里会自动汇总 Top 5 模型占比。
          </p>
        </div>
      ) : (
        <div className="flex flex-col gap-2.5">
          {models.map((item) => {
            const meta = inferModelFamily(item.model);
            const pct = Math.min(100, Math.max(1, Math.round((item.share || 0) * 100)));
            return (
              <div key={item.model} className="flex flex-col gap-1 min-w-0">
                <div className="flex items-center justify-between gap-2 min-w-0">
                  <div className="flex items-center gap-2 min-w-0">
                    <ModelFamilyIcon family={meta.family} size="sm" />
                    <span
                      className="text-[12px] font-medium text-[var(--text-primary)] truncate"
                      title={item.model}
                    >
                      {item.model}
                    </span>
                  </div>
                  <div className="flex items-center gap-2 text-[11.5px] tabular-nums shrink-0">
                    <span className="font-semibold text-[var(--text-primary)]">
                      {formatUsd(item.costUsd)}
                    </span>
                    <span className="text-[var(--text-muted)] w-[34px] text-right">
                      {pct}%
                    </span>
                  </div>
                </div>
                <div className="flex items-center gap-2">
                  <div className="h-1.5 flex-1 rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                    <div
                      className="h-full rounded-full transition-all duration-300"
                      style={{
                        width: `${Math.max(3, pct)}%`,
                        backgroundColor: meta.color,
                      }}
                    />
                  </div>
                  <span className="text-[10.5px] text-[var(--text-muted)] tabular-nums shrink-0">
                    {formatCompactNumber(item.requests)} 次
                  </span>
                </div>
              </div>
            );
          })}
          {usage?.topModelsTruncated && (
            <p className="text-[11px] text-[var(--text-muted)] pt-0.5">
              仅展示消耗前 5 的模型，其余已计入总消耗。
            </p>
          )}
        </div>
      )}
    </section>
  );
}
