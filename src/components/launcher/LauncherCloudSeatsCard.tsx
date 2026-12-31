import { Laptop, ShieldCheck, Terminal } from "lucide-react";
import type { CloudSeatLaunchTarget, CloudSeatsSnapshot } from "../../lib/api";
import { CloudSeatBrandMark } from "../CloudSeatBrandMark";
import { resolveActiveSeatTag, resolvePurchasedSeats } from "../cloud-seat-format";

interface LauncherCloudSeatsCardProps {
  cloudSeats: CloudSeatsSnapshot | null;
  busyCloudSeatKey: string | null;
  onOpenCloudSeats?: () => void;
  onLaunchCloudSeat?: (target: CloudSeatLaunchTarget, accountCode?: string | null) => void;
}

export function LauncherCloudSeatsCard({
  cloudSeats,
  busyCloudSeatKey,
  onOpenCloudSeats,
  onLaunchCloudSeat,
}: LauncherCloudSeatsCardProps) {
  if (cloudSeats?.allowed !== true) return null;

  const activeLease = cloudSeats.activeLeases[0] ?? null;
  const activeSeatTag = resolveActiveSeatTag(cloudSeats);
  const purchasedSeats = resolvePurchasedSeats(cloudSeats);
  const hasSeatAccess =
    purchasedSeats > 0 ||
    Boolean(activeLease) ||
    Boolean(cloudSeats.mySummary?.hasActiveLease);
  const seatReady = cloudSeats.seatRuntimeReady ?? true;
  const remainCny = cloudSeats.user?.remainCny;
  const summaryParts: string[] = [];

  if (activeLease && activeSeatTag) {
    summaryParts.push(`当前在线 ${activeSeatTag}`);
  } else if (purchasedSeats > 0) {
    summaryParts.push(`已开通 ${purchasedSeats}x 双轨坐席`);
  } else {
    summaryParts.push("Gemini + Claude 双轨独立额度");
    summaryParts.push("5x 起购");
  }
  if (typeof remainCny === "number") {
    summaryParts.push(`余额 ¥${remainCny.toFixed(2)}`);
  }

  return (
    <section
      data-testid="cloud-seats-entry-card"
      aria-label="Antigravity 云端坐席"
      className="tako-card-surface border border-[var(--accent-border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-2.5 flex flex-wrap items-center justify-between gap-2.5 min-w-0 transition-colors"
    >
      <div className="flex items-center gap-2.5 min-w-0 flex-1">
        <CloudSeatBrandMark className="h-7 w-7 shrink-0" />
        <div className="min-w-0">
          <div className="flex items-center gap-1.5 flex-wrap">
            <span className="text-[13px] font-semibold text-[var(--text-primary)]">
              Antigravity 云端坐席
            </span>
            <span className="inline-flex items-center gap-1 text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent-border)] shrink-0">
              <ShieldCheck className="h-2.5 w-2.5" />
              <span>双轨独立额度</span>
            </span>
            {(activeLease || cloudSeats.mySummary?.hasActiveLease) && (
              <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--success-soft)] text-[var(--success)] shrink-0">
                租约在线
              </span>
            )}
          </div>
          <p className="text-[11.5px] text-[var(--text-secondary)] truncate mt-0.5 tabular-nums">
            {summaryParts.join(" · ")}
          </p>
        </div>
      </div>

      <div className="flex items-center gap-1.5 flex-wrap shrink-0">
        {hasSeatAccess && onLaunchCloudSeat && (
          <>
            <button
              type="button"
              data-testid="overview-cloud-seats-launch-hub"
              disabled={busyCloudSeatKey !== null || !seatReady}
              onClick={() => onLaunchCloudSeat("hub")}
              className="tako-btn-press h-[28px] px-2.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
            >
              <Laptop className="h-3 w-3 shrink-0" />
              <span>{busyCloudSeatKey === "hub:auto" ? "启动中..." : "启动桌面坐席"}</span>
            </button>
            <button
              type="button"
              data-testid="overview-cloud-seats-launch-tui"
              disabled={busyCloudSeatKey !== null}
              onClick={() => onLaunchCloudSeat("tui")}
              className="tako-btn-press h-[28px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
            >
              <Terminal className="h-3 w-3 text-[var(--accent)] shrink-0" />
              <span>终端坐席 TUI</span>
            </button>
          </>
        )}
        {onOpenCloudSeats && (
          <button
            type="button"
            data-testid="open-cloud-seats-panel"
            onClick={onOpenCloudSeats}
            className={
              hasSeatAccess
                ? "tako-btn-press h-[28px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer whitespace-nowrap"
                : "tako-btn-press h-[28px] px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium inline-flex items-center gap-1 transition cursor-pointer whitespace-nowrap"
            }
          >
            <span>{hasSeatAccess ? "坐席面板 →" : "前往开通 →"}</span>
          </button>
        )}
      </div>
    </section>
  );
}
