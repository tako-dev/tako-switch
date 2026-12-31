import { useMemo } from "react";
import {
  ArrowRightLeft,
  CheckCircle2,
  Code2,
  Laptop,
  LogOut,
  Plus,
  RefreshCw,
  Sparkles,
  Terminal,
} from "lucide-react";
import { CloudSeatBrandMark } from "./CloudSeatBrandMark";
import {
  AssignedNodesCard,
  BoundDevicesCard,
  DualTrackQuotaGrid,
} from "./CloudSeatSections";
import {
  formatExpiryDate,
  resolveActiveSeatTag,
  resolvePurchasedSeats,
} from "./cloud-seat-format";
import type {
  CloudSeatActionKind,
  CloudSeatLaunchTarget,
  CloudSeatsSnapshot,
} from "../lib/api";

export { CloudSeatBrandMark };

interface CloudSeatsPanelProps {
  snapshot: CloudSeatsSnapshot;
  loading: boolean;
  busyKey: string | null;
  onRefresh: () => void;
  onLaunch: (target: CloudSeatLaunchTarget, accountCode?: string | null) => void;
  onAction: (action: CloudSeatActionKind, accountCode?: string | null) => void;
  onOpenWebSeats: (url: string) => void;
  onGoCliSetup?: () => void;
}

export function CloudSeatsPanel({
  snapshot,
  loading,
  busyKey,
  onRefresh,
  onLaunch,
  onAction,
  onOpenWebSeats,
}: CloudSeatsPanelProps) {
  const activeLease = snapshot.activeLeases[0] ?? null;
  const mySummary = snapshot.mySummary ?? null;
  const usageTelemetry = snapshot.usageTelemetry ?? null;
  const poolSummary = snapshot.poolSummary ?? null;
  const seatReady = snapshot.seatRuntimeReady ?? true;

  const totalPurchasedSeats = useMemo(
    () => resolvePurchasedSeats(snapshot),
    [snapshot],
  );
  const minPurchaseSeats =
    poolSummary?.minPurchaseSeats && poolSummary.minPurchaseSeats > 0
      ? poolSummary.minPurchaseSeats
      : 5;
  const unitPriceCny =
    poolSummary?.unitPriceCny && poolSummary.unitPriceCny > 0
      ? poolSummary.unitPriceCny
      : 75;
  const packPriceCny = Math.round(unitPriceCny * minPurchaseSeats);
  const packCount = Math.max(1, Math.round(totalPurchasedSeats / minPurchaseSeats));

  const cycleUsedCny =
    mySummary?.cycleUsedCny ??
    usageTelemetry?.cycleCostCny ??
    usageTelemetry?.last7dCostCny ??
    0;
  const devicesLimit =
    mySummary?.activeDevicesLimit && mySummary.activeDevicesLimit > 0
      ? mySummary.activeDevicesLimit
      : 2;
  const devicesUsedActive =
    mySummary?.activeDevicesUsed ?? mySummary?.boundDevices?.length ?? 0;
  const unbindsRemaining =
    totalPurchasedSeats > 0 ? Math.max(0, mySummary?.unbindsRemaining ?? 1) : 0;
  const canUnbind = totalPurchasedSeats > 0 && unbindsRemaining > 0;
  const assignedAccounts = mySummary?.assignedAccounts ?? [];
  const boundDevices = mySummary?.boundDevices ?? [];
  const combinedQuota = mySummary?.combinedQuota ?? null;

  const activeSeatTag = useMemo(() => resolveActiveSeatTag(snapshot), [snapshot]);
  const hasActiveSession = Boolean(activeLease || mySummary?.hasActiveLease);
  const isBusy = busyKey !== null;
  const cycleExpiresAt =
    mySummary?.cycleExpiresAt ?? snapshot.activeSubscriptions[0]?.expiresAt;

  return (
    <div
      data-testid="cloud-seats-panel"
      className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] py-[var(--density-subpage-py)] flex flex-col gap-3"
    >
      {totalPurchasedSeats > 0 ? (
        <>
          {/* Unified Hero Summary Card */}
          <section
            data-testid="cloud-seats-hero-active"
            className="tako-card-surface border border-[var(--success-border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-3.5 flex flex-col gap-3"
          >
            <div className="flex flex-wrap items-center justify-between gap-2.5">
              <div className="flex items-center gap-2 flex-wrap min-w-0">
                <CloudSeatBrandMark className="h-6 w-6 shrink-0" />
                <h1 className="text-[14.5px] font-semibold text-[var(--text-primary)] tracking-tight">
                  Antigravity 云端坐席
                </h1>
                <span className="text-[10.5px] font-semibold px-2 py-0.5 rounded-full border border-[var(--success-border)] bg-[var(--success-soft)] text-[var(--success)]">
                  生效中
                </span>
                <span className="text-[10.5px] font-medium px-2 py-0.5 rounded-full bg-[var(--bg-pill)] text-[var(--text-secondary)]">
                  月费包干 · 不扣钱包
                </span>
                {hasActiveSession && (
                  <span className="text-[10.5px] font-semibold px-2 py-0.5 rounded-full border border-[var(--accent-border)] bg-[var(--accent-soft)] text-[var(--accent)] font-mono">
                    本机在线{activeSeatTag ? ` · ${activeSeatTag}` : ""}
                  </span>
                )}
              </div>

              <div className="flex items-center gap-2 shrink-0">
                <button
                  type="button"
                  data-testid="cloud-seats-open-web"
                  onClick={() => onOpenWebSeats(snapshot.seatsWebUrl)}
                  className="tako-btn-press h-[30px] px-3 rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:brightness-95 text-[12px] font-semibold text-[var(--accent)] inline-flex items-center gap-1 transition cursor-pointer whitespace-nowrap"
                >
                  <Plus className="h-3.5 w-3.5 shrink-0" />
                  <span>加购 / 续费席位</span>
                </button>
                <button
                  type="button"
                  data-testid="cloud-seats-refresh"
                  disabled={loading}
                  onClick={onRefresh}
                  className="tako-btn-press h-[30px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50 whitespace-nowrap"
                >
                  <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
                  <span>刷新</span>
                </button>
              </div>
            </div>

            <div className="flex flex-wrap items-end justify-between gap-3 pt-2.5 border-t border-[var(--border)]">
              <div>
                <div className="flex flex-wrap items-baseline gap-2.5 tabular-nums">
                  <span className="text-[40px] font-extrabold leading-none tracking-tight text-[var(--text-primary)]">
                    {totalPurchasedSeats}x
                  </span>
                  <span className="text-[13.5px] font-semibold text-[var(--success)]">
                    {packCount} 份 · Gemini + Claude 双轨独立额度
                  </span>
                </div>
                {cycleExpiresAt && (
                  <div className="mt-1.5 text-[11.5px] text-[var(--text-muted)] tabular-nums">
                    30 天循环回满
                    {typeof mySummary?.cycleDaysLeft === "number"
                      ? ` · 剩余 ${mySummary.cycleDaysLeft} 天`
                      : ""}
                    {" · "}
                    {formatExpiryDate(cycleExpiresAt)} 到期
                  </div>
                )}
              </div>

              <div className="flex flex-wrap items-center gap-4 sm:gap-5 tabular-nums">
                <div data-testid="cloud-seats-kpi-usage" className="min-w-[110px]">
                  <div className="text-[11px] text-[var(--text-muted)]">本周期折算参考</div>
                  <div className="text-[16px] font-bold text-[var(--text-primary)] mt-0.5">
                    ¥{cycleUsedCny.toFixed(2)}
                  </div>
                </div>
                <div
                  data-testid="cloud-seats-kpi-devices"
                  className="pl-4 sm:pl-5 border-l border-[var(--border)] min-w-[110px]"
                >
                  <div className="text-[11px] text-[var(--text-muted)]">并发设备</div>
                  <div className="text-[16px] font-bold text-[var(--text-primary)] mt-0.5">
                    {devicesUsedActive}
                    <span className="text-[12px] font-normal text-[var(--text-muted)] ml-1">
                      / {devicesLimit} 台
                    </span>
                  </div>
                </div>
              </div>
            </div>
          </section>

          <DualTrackQuotaGrid
            combinedQuota={combinedQuota}
            fallback5hPct={mySummary?.usable5hPct ?? 0}
            fallback7dPct={mySummary?.usable7dPct ?? 0}
          />
        </>
      ) : (
        /* Crisp 0-Seat Commercial Onboarding Card */
        <section
          data-testid="cloud-seats-hero-onboarding"
          className="tako-card-surface border border-[var(--accent-border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-3.5 flex flex-col gap-3"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 flex-wrap">
              <CloudSeatBrandMark className="h-6 w-6 shrink-0" />
              <h1 className="text-[14.5px] font-semibold text-[var(--text-primary)] tracking-tight">
                Antigravity 云端坐席
              </h1>
              <span className="inline-flex items-center gap-1 text-[10.5px] font-semibold px-2 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent-border)]">
                <Sparkles className="h-3 w-3" />
                <span>双轨独立额度</span>
              </span>
            </div>

            <button
              type="button"
              data-testid="cloud-seats-refresh"
              disabled={loading}
              onClick={onRefresh}
              className="tako-btn-press h-[30px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50 whitespace-nowrap"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
              <span>刷新</span>
            </button>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 pt-2.5 border-t border-[var(--border)]">
            <div className="flex flex-col gap-2 max-w-[580px]">
              <div className="flex flex-wrap items-baseline gap-2 tabular-nums">
                <h2 className="text-[20px] font-extrabold text-[var(--text-primary)] tracking-tight">
                  {minPurchaseSeats}x 起购 · ¥{packPriceCny} / 份
                </h2>
                <span className="text-[11.5px] font-semibold text-[var(--accent)]">
                  30 天包月循环回满
                </span>
              </div>

              <div className="flex flex-col gap-1 text-[12px] text-[var(--text-secondary)]">
                <div className="inline-flex items-center gap-1.5">
                  <CheckCircle2 className="h-3.5 w-3.5 text-[var(--success)] shrink-0" />
                  <span>
                    <strong className="text-[var(--text-primary)]">Gemini + Claude 双轨独立额度</strong>
                    ，互不挤占，耗尽自动无感热切
                  </span>
                </div>
                <div
                  data-testid="cloud-seats-kpi-usage"
                  className="inline-flex items-center gap-1.5"
                >
                  <CheckCircle2 className="h-3.5 w-3.5 text-[var(--success)] shrink-0" />
                  <span>
                    <strong className="text-[var(--text-primary)]">月费包干 · 不扣钱包</strong>
                    ，5 小时与周窗口持续循环回满
                  </span>
                </div>
                <div
                  data-testid="cloud-seats-kpi-devices"
                  className="inline-flex items-center gap-1.5"
                >
                  <CheckCircle2 className="h-3.5 w-3.5 text-[var(--success)] shrink-0" />
                  <span>
                    <strong className="text-[var(--text-primary)]">最多 {devicesLimit} 台设备同时在线</strong>
                    ，同机多开算 1 台，每月可换绑 1 次
                  </span>
                </div>
              </div>
            </div>

            <button
              type="button"
              data-testid="cloud-seats-open-web"
              onClick={() => onOpenWebSeats(snapshot.seatsWebUrl)}
              className="tako-btn-press h-[36px] px-4 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12.5px] font-semibold inline-flex items-center gap-1.5 transition cursor-pointer whitespace-nowrap shrink-0"
            >
              <span>前往开通云端坐席 →</span>
            </button>
          </div>
        </section>
      )}

      {/* Native Desktop & CLI Launch Bar (only when user has active seats or live lease) */}
      {(totalPurchasedSeats > 0 || hasActiveSession) && (
        <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-2.5 flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <div className="inline-flex items-center rounded-[8px] border border-[var(--accent-border)] overflow-hidden">
              <button
                type="button"
                data-testid="cloud-seats-launch-ide"
                disabled={isBusy || !seatReady}
                onClick={() => onLaunch("ide")}
                className="tako-btn-press h-[32px] px-3 bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
              >
                <Code2 className="h-3.5 w-3.5 shrink-0" />
                <span>{busyKey === "ide:auto" ? "正在启动 IDE..." : "启动 IDE 编辑器"}</span>
              </button>

              <button
                type="button"
                data-testid="cloud-seats-launch-hub"
                disabled={isBusy || !seatReady}
                onClick={() => onLaunch("hub")}
                title="启动 Antigravity Hub 桌面端"
                className="tako-btn-press h-[32px] px-2.5 bg-[var(--accent-soft)] hover:brightness-95 text-[11.5px] font-medium text-[var(--accent)] inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap border-l border-[var(--accent-border)]"
              >
                <Laptop className="h-3.5 w-3.5 shrink-0" />
                <span>{busyKey === "hub:auto" ? "启动中..." : "Hub 桌面端"}</span>
              </button>
            </div>

            <div className="inline-flex items-center rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] overflow-hidden divide-x divide-[var(--border)]">
              <button
                type="button"
                data-testid="cloud-seats-launch-cli"
                disabled={isBusy || !seatReady}
                onClick={() => onLaunch("cli")}
                className="tako-btn-press h-[32px] px-3 bg-transparent hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
              >
                <Terminal className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
                <span>{busyKey === "cli:auto" ? "正在启动 CLI..." : "CLI 坐席启动"}</span>
              </button>

              <button
                type="button"
                data-testid="cloud-seats-launch-tui"
                disabled={isBusy || !seatReady}
                onClick={() => onLaunch("tui")}
                title="打开终端坐席交互面板 (TUI)"
                className="tako-btn-press h-[32px] px-2.5 bg-[var(--bg-subtle)]/55 hover:bg-[var(--bg-subtle)] text-[11px] font-mono font-semibold text-[var(--text-secondary)] hover:text-[var(--accent)] inline-flex items-center transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
              >
                <span>{busyKey === "tui:auto" ? "..." : "TUI"}</span>
              </button>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="cloud-seats-hot-switch"
              disabled={isBusy || !seatReady}
              onClick={() => onAction("switch")}
              className="tako-btn-press h-[32px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
            >
              <ArrowRightLeft className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
              <span>{busyKey === "switch:auto" ? "热切中..." : "零重启热切高额度"}</span>
            </button>

            {hasActiveSession && (
              <button
                type="button"
                data-testid="cloud-seats-release"
                disabled={isBusy || !seatReady}
                onClick={() => onAction("release")}
                className="tako-btn-press h-[32px] px-3 rounded-[8px] border border-[var(--danger-border)] bg-[var(--danger-soft)] hover:brightness-95 text-[12px] font-medium text-[var(--danger)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
              >
                <LogOut className="h-3.5 w-3.5 shrink-0" />
                <span>{busyKey === "release:auto" ? "归还中..." : "归还并还原个人号"}</span>
              </button>
            )}
          </div>
        </section>
      )}

      <AssignedNodesCard assignedAccounts={assignedAccounts} />

      {(totalPurchasedSeats > 0 || boundDevices.length > 0) && (
        <BoundDevicesCard
          boundDevices={boundDevices}
          devicesUsedActive={devicesUsedActive}
          devicesLimit={devicesLimit}
          totalPurchasedSeats={totalPurchasedSeats}
          unbindsRemaining={unbindsRemaining}
          canUnbind={canUnbind}
          deviceCycleUnlockAt={mySummary?.deviceCycleUnlockAt}
          onOpenWeb={() => onOpenWebSeats(snapshot.seatsWebUrl)}
        />
      )}
    </div>
  );
}
