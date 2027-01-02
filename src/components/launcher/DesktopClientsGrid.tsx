import { useState } from "react";
import { CheckCircle2, Globe, Loader2 } from "lucide-react";
import type {
  AppId,
  AppMode,
  AppSnapshot,
  AppUpdateStatus,
  CloudSeatLaunchTarget,
  CloudSeatsSnapshot,
  DashboardPayload,
  InstallProgressEvent,
  UiPatchProgressEvent,
} from "../../lib/api";
import type { PlanRegistry } from "../../lib/planLedgerApi";
import { APP_DISPLAY_NAMES, type NavRoute } from "../UiPrimitives";
import { DesktopClientCard } from "./DesktopClientCard";

interface DesktopClientsGridProps {
  dashboard: DashboardPayload | null;
  loading: boolean;
  orderedApps: AppSnapshot[];
  editingOrder: boolean;
  anyAppBusy: boolean;
  preferZh: boolean;
  anyUpdatableUiPatch: boolean;
  togglingChineseUi: boolean;
  uiPatchProgress: UiPatchProgressEvent | null;
  updatesMap: Partial<Record<AppId, AppUpdateStatus>>;
  installProgress: Partial<Record<AppId, InstallProgressEvent>>;
  needsRestart: Partial<Record<AppId, boolean>>;
  busyApps: Partial<Record<AppId, boolean>>;
  cancellingApps: Partial<Record<AppId, boolean>>;
  onOAuthLogin?: () => void;
  onNavigate: (route: NavRoute) => void;
  onToggleMainChineseUi: () => void;
  onReorderVisibleDesktop: (fromIndex: number, toIndex: number) => void;
  onSetMode: (app: AppSnapshot, mode: AppMode) => void;
  onLaunchApp: (appId: AppId) => void;
  onRestartApp: (appId: AppId) => void;
  onCloseApp: (appId: AppId) => void;
  onInstallOrUpgrade: (appId: AppId) => void;
  onCancelInstall: (appId: AppId) => void;
  planRegistry?: PlanRegistry | null;
  agyCloudSeatSelected?: boolean;
  cloudSeats?: CloudSeatsSnapshot | null;
  busyCloudSeatKey?: string | null;
  onOpenCloudSeats?: () => void;
  onLaunchCloudSeat?: (target: CloudSeatLaunchTarget, accountCode?: string | null) => void;
  onBindAppPlan?: (app: AppSnapshot, planId: string) => void;
}

export function DesktopClientsGrid({
  dashboard,
  loading,
  orderedApps,
  editingOrder,
  anyAppBusy,
  preferZh,
  anyUpdatableUiPatch,
  togglingChineseUi,
  uiPatchProgress,
  updatesMap,
  installProgress,
  needsRestart,
  busyApps,
  cancellingApps,
  onOAuthLogin,
  onNavigate,
  onToggleMainChineseUi,
  onReorderVisibleDesktop,
  onSetMode,
  onLaunchApp,
  onRestartApp,
  onCloseApp,
  onInstallOrUpgrade,
  onCancelInstall,
  planRegistry = null,
  agyCloudSeatSelected = false,
  cloudSeats = null,
  busyCloudSeatKey = null,
  onOpenCloudSeats,
  onLaunchCloudSeat,
  onBindAppPlan,
}: DesktopClientsGridProps) {
  const [draggingDesktopId, setDraggingDesktopId] = useState<AppId | null>(null);
  const [dragOverDesktopId, setDragOverDesktopId] = useState<AppId | null>(null);

  const handleDragStart = (appId: AppId, e: React.DragEvent<HTMLDivElement>) => {
    if (!editingOrder) return;
    setDraggingDesktopId(appId);
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("text/plain", appId);
  };

  const handleDragOver = (appId: AppId, e: React.DragEvent<HTMLDivElement>) => {
    if (!editingOrder || !draggingDesktopId) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
    if (dragOverDesktopId !== appId) setDragOverDesktopId(appId);
  };

  const handleDrop = (targetIndex: number, e: React.DragEvent<HTMLDivElement>) => {
    if (!editingOrder || !draggingDesktopId) return;
    e.preventDefault();
    const fromIdx = orderedApps.findIndex((item) => item.id === draggingDesktopId);
    if (fromIdx >= 0 && fromIdx !== targetIndex) {
      onReorderVisibleDesktop(fromIdx, targetIndex);
    }
    setDraggingDesktopId(null);
    setDragOverDesktopId(null);
  };

  const handleDragEnd = () => {
    setDraggingDesktopId(null);
    setDragOverDesktopId(null);
  };

  return (
    <section data-testid="overview-desktop-section" className="flex flex-col gap-2.5 min-w-0">
      {/* Live Chinese Localization Progress / Update Banner (ONLY shown while actively patching or updatable) */}
      {uiPatchProgress ? (
        <div
          data-testid="ui-patch-progress-card"
          className="rounded-[12px] border px-3.5 py-2.5 flex flex-col gap-1.5 transition-all"
          style={{
            backgroundColor:
              uiPatchProgress.stage === "done"
                ? "var(--success-soft)"
                : uiPatchProgress.stage === "error"
                  ? "var(--danger-soft)"
                  : "var(--accent-soft)",
            borderColor:
              uiPatchProgress.stage === "done"
                ? "var(--success-border)"
                : uiPatchProgress.stage === "error"
                  ? "rgba(201, 76, 76, 0.28)"
                  : "var(--accent-border)",
          }}
        >
          <div className="flex items-center justify-between gap-2 text-[12px]">
            <div className="flex items-center gap-2 min-w-0 font-medium text-[var(--text-primary)]">
              {uiPatchProgress.stage === "done" ? (
                <CheckCircle2 className="h-3.5 w-3.5 text-[var(--success)] shrink-0" />
              ) : (
                <Loader2 className="h-3.5 w-3.5 text-[var(--accent)] animate-spin shrink-0" />
              )}
              <span className="truncate">{uiPatchProgress.message}</span>
            </div>
            <span
              className="tabular-nums font-semibold shrink-0"
              style={{
                color:
                  uiPatchProgress.stage === "done"
                    ? "var(--success)"
                    : uiPatchProgress.stage === "error"
                      ? "var(--danger)"
                      : "var(--accent)",
              }}
            >
              {Math.round(uiPatchProgress.percent)}%
            </span>
          </div>
          <div className="h-1.5 w-full rounded-full bg-[var(--bg-card)]/75 overflow-hidden">
            <div
              className="h-full rounded-full transition-all duration-300 ease-out"
              style={{
                width: `${Math.max(4, Math.min(100, uiPatchProgress.percent))}%`,
                backgroundColor:
                  uiPatchProgress.stage === "done"
                    ? "var(--success)"
                    : uiPatchProgress.stage === "error"
                      ? "var(--danger)"
                      : "var(--accent)",
              }}
            />
          </div>
        </div>
      ) : preferZh && anyUpdatableUiPatch ? (
        <div
          data-testid="ui-patch-update-banner"
          className="rounded-[12px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/75 px-3.5 py-2 flex flex-wrap items-center justify-between gap-2"
        >
          <div className="flex items-center gap-2 min-w-0 text-[12px] text-[var(--text-primary)]">
            <Globe className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
            <span className="truncate">
              检测到新版简体中文汉化（
              {orderedApps
                .filter(
                  (a) =>
                    (a.id === "antigravity" || a.id === "claude") &&
                    a.install.installed &&
                    (a.uiPatch.status === "outdated_after_upgrade" ||
                      Boolean(a.uiPatch.updateAvailable)),
                )
                .map((a) => APP_DISPLAY_NAMES[a.id] ?? a.name)
                .join("、")}
              ），关闭应用后将自动更新
            </span>
          </div>
          <button
            type="button"
            disabled={togglingChineseUi || anyAppBusy}
            onClick={onToggleMainChineseUi}
            className="h-7 px-2.5 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium cursor-pointer disabled:opacity-60 shrink-0"
          >
            立即更新汉化
          </button>
        </div>
      ) : null}

      {dashboard && !dashboard.account.loggedIn && (
        <div
          data-testid="overview-guest-login-banner"
          className="tako-simple-hint rounded-[12px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/70 px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2"
        >
          <span className="text-[12px] text-[var(--text-primary)]">
            登录账号后点击「打开」即可自动完成客户端配置
          </span>
          {onOAuthLogin && (
            <button
              type="button"
              data-testid="overview-guest-login-btn"
              onClick={onOAuthLogin}
              className="h-7 px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[11.5px] font-semibold cursor-pointer shrink-0"
            >
              一键登录
            </button>
          )}
        </div>
      )}

      {loading ? (
        <div className="rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] p-6 text-center text-[13px] text-[var(--text-secondary)]">
          正在读取本机客户端与配置...
        </div>
      ) : (
        <div className="rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] divide-y divide-[var(--border)] overflow-hidden">
          {orderedApps.map((app, appIndex) => (
            <DesktopClientCard
              key={app.id}
              app={app}
              appIndex={appIndex}
              totalApps={orderedApps.length}
              dashboard={dashboard}
              preferZh={preferZh}
              editingOrder={editingOrder}
              isDragging={editingOrder && draggingDesktopId === app.id}
              isDragOver={
                editingOrder && dragOverDesktopId === app.id && draggingDesktopId !== app.id
              }
              update={updatesMap[app.id]}
              progress={installProgress[app.id]}
              isBusy={Boolean(busyApps[app.id])}
              isCancelling={Boolean(cancellingApps[app.id])}
              restartRequired={Boolean(needsRestart[app.id])}
              planRegistry={planRegistry}
              agyCloudSeatSelected={agyCloudSeatSelected}
              cloudSeats={cloudSeats}
              busyCloudSeatKey={busyCloudSeatKey}
              onOpenCloudSeats={onOpenCloudSeats}
              onLaunchCloudSeat={onLaunchCloudSeat}
              onBindAppPlan={onBindAppPlan}
              onDragStart={handleDragStart}
              onDragOver={handleDragOver}
              onDrop={handleDrop}
              onDragEnd={handleDragEnd}
              onReorder={onReorderVisibleDesktop}
              onNavigate={onNavigate}
              onSetMode={onSetMode}
              onLaunchApp={onLaunchApp}
              onRestartApp={onRestartApp}
              onCloseApp={onCloseApp}
              onInstallOrUpgrade={onInstallOrUpgrade}
              onCancelInstall={onCancelInstall}
            />
          ))}
        </div>
      )}
    </section>
  );
}
