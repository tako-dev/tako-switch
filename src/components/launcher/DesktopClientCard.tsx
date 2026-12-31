import {
  ArrowDown,
  ArrowUp,
  ArrowUpCircle,
  Download,
  ExternalLink,
  GripVertical,
  Power,
  RotateCw,
  SlidersHorizontal,
} from "lucide-react";
import { formatUnsupportedPlatformMessage } from "../../lib/install-progress";
import type {
  AppId,
  AppMode,
  AppSnapshot,
  AppUpdateStatus,
  DashboardPayload,
  InstallProgressEvent,
} from "../../lib/api";
import { AppBrandIcon } from "../BrandIcons";
import {
  APP_DISPLAY_NAMES,
  formatVersion,
  installStageLabel,
  type NavRoute,
} from "../UiPrimitives";
import { MODE_OPTIONS, modeOptionTooltip } from "./launcherUtils";

interface DesktopClientCardProps {
  app: AppSnapshot;
  appIndex: number;
  totalApps: number;
  dashboard: DashboardPayload | null;
  preferZh: boolean;
  editingOrder: boolean;
  isDragging: boolean;
  isDragOver: boolean;
  update?: AppUpdateStatus;
  progress?: InstallProgressEvent;
  isBusy: boolean;
  isCancelling: boolean;
  restartRequired: boolean;
  onDragStart: (appId: AppId, e: React.DragEvent<HTMLDivElement>) => void;
  onDragOver: (appId: AppId, e: React.DragEvent<HTMLDivElement>) => void;
  onDrop: (targetIndex: number, e: React.DragEvent<HTMLDivElement>) => void;
  onDragEnd: () => void;
  onReorder: (fromIndex: number, toIndex: number) => void;
  onNavigate: (route: NavRoute) => void;
  onSetMode: (app: AppSnapshot, mode: AppMode) => void;
  onLaunchApp: (appId: AppId) => void;
  onRestartApp: (appId: AppId) => void;
  onCloseApp: (appId: AppId) => void;
  onInstallOrUpgrade: (appId: AppId) => void;
  onCancelInstall: (appId: AppId) => void;
}

export function DesktopClientCard({
  app,
  appIndex,
  totalApps,
  dashboard,
  preferZh,
  editingOrder,
  isDragging,
  isDragOver,
  update,
  progress,
  isBusy,
  isCancelling,
  restartRequired,
  onDragStart,
  onDragOver,
  onDrop,
  onDragEnd,
  onReorder,
  onNavigate,
  onSetMode,
  onLaunchApp,
  onRestartApp,
  onCloseApp,
  onInstallOrUpgrade,
  onCancelInstall,
}: DesktopClientCardProps) {
  const hasIssue = app.diagnostic.issues.length > 0;
  const pendingAutoTako =
    Boolean(dashboard?.account.loggedIn) &&
    app.mode === "official" &&
    app.id !== "codex" &&
    !(dashboard?.state.explicitOfficialApps ?? []).includes(app.id);
  const codexPendingFusion =
    app.id === "codex" &&
    Boolean(dashboard?.account.loggedIn) &&
    app.mode === "official" &&
    !(dashboard?.state.explicitOfficialApps ?? []).includes(app.id);
  const displayMode: AppMode = pendingAutoTako
    ? "tako"
    : codexPendingFusion
      ? "fusion"
      : app.mode;
  const modeChoices: { id: AppMode; label: string }[] =
    app.id === "codex"
      ? [
          { id: "fusion", label: "融合" },
          { id: "tako", label: "全托管" },
        ]
      : MODE_OPTIONS;

  return (
    <div
      data-testid={`overview-client-card-${app.id}`}
      draggable={editingOrder}
      onDragStart={(e) => onDragStart(app.id, e)}
      onDragOver={(e) => onDragOver(app.id, e)}
      onDrop={(e) => onDrop(appIndex, e)}
      onDragEnd={onDragEnd}
      className={`relative hover:z-20 focus-within:z-20 tako-card-surface tako-card-lift border bg-[var(--bg-card)] shadow-[var(--shadow-card)] ${
        isDragOver
          ? "border-[var(--accent)] ring-1 ring-[var(--accent-border)]"
          : app.running
            ? "border-[var(--success-border)]"
            : "border-[var(--border)] hover:border-[var(--border-strong)]"
      } ${isDragging ? "opacity-60" : ""}`}
    >
      <div className="tako-client-row flex flex-wrap sm:flex-nowrap items-center gap-x-2 min-[860px]:gap-x-3 gap-y-2">
        {editingOrder && (
          <div className="flex items-center gap-0.5 shrink-0">
            <span
              className="text-[var(--text-muted)] cursor-grab active:cursor-grabbing p-0.5"
              title="拖动排序"
            >
              <GripVertical className="h-3.5 w-3.5" />
            </span>
            <button
              type="button"
              data-testid={`desktop-order-up-${app.id}`}
              disabled={appIndex === 0}
              onClick={() => onReorder(appIndex, appIndex - 1)}
              aria-label={`上移 ${APP_DISPLAY_NAMES[app.id]}`}
              className="h-6 w-6 rounded-[6px] border border-[var(--border)] bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center transition cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed"
            >
              <ArrowUp className="h-3 w-3" />
            </button>
            <button
              type="button"
              data-testid={`desktop-order-down-${app.id}`}
              disabled={appIndex === totalApps - 1}
              onClick={() => onReorder(appIndex, appIndex + 1)}
              aria-label={`下移 ${APP_DISPLAY_NAMES[app.id]}`}
              className="h-6 w-6 rounded-[6px] border border-[var(--border)] bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center transition cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed"
            >
              <ArrowDown className="h-3 w-3" />
            </button>
          </div>
        )}

        {/* Brand & Summary (Pro-mode drill-down disabled in Simple mode via CSS & keyboard guard) */}
        <button
          type="button"
          tabIndex={dashboard?.state.uiMode === "simple" ? -1 : undefined}
          onClick={(e) => {
            if (e.currentTarget.closest('[data-ui-mode="simple"]')) return;
            onNavigate(app.id);
          }}
          className="tako-pro-drilldown w-full sm:w-auto sm:flex-1 min-w-0 flex items-center gap-3 text-left group cursor-pointer"
        >
          <AppBrandIcon appId={app.id} className="tako-brand-size" />
          <div className="min-w-0 flex-1 flex items-center gap-1.5">
            <span className="text-[13.5px] font-semibold tracking-[-0.01em] text-[var(--text-primary)] group-hover:text-[var(--accent)] transition truncate">
              {APP_DISPLAY_NAMES[app.id]}
            </span>
            {app.id === "antigravity" && (
              <span
                data-testid="overview-recommended-badge"
                className="tako-simple-hint text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent-border)] shrink-0"
              >
                推荐
              </span>
            )}
            {app.install.installed && app.install.version && (
              <span className="text-[11px] text-[var(--text-muted)] tabular-nums shrink-0">
                {formatVersion(app.install.version)}
              </span>
            )}
            {!app.install.installed && (
              <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-muted)] shrink-0">
                未安装
              </span>
            )}
            {app.running && (
              <span
                className="inline-flex items-center gap-1 text-[11px] text-[var(--success)] shrink-0"
                title="正在运行"
              >
                <span className="tako-live-dot" />
                <span>运行中</span>
              </span>
            )}
            {update?.hasUpdate && (
              <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] shrink-0">
                有更新
              </span>
            )}
            {preferZh && app.uiPatch.updateAvailable && !update?.hasUpdate && (
              <span
                className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] shrink-0"
                title="检测到新版汉化词典，关闭客户端后将自动同步，或点顶部「更新三端汉化」立即应用"
              >
                汉化可更新
              </span>
            )}
            {hasIssue && (
              <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--warning-soft)] text-[var(--warning)] shrink-0">
                需检查
              </span>
            )}
          </div>
        </button>

        {/* Fixed-Width Mode Switcher (Pro-only via CSS projection) */}
        <div
          className={`tako-pro-only ${app.id === "codex" ? "w-[122px] min-[860px]:w-[132px]" : "w-[108px] min-[860px]:w-[116px]"} shrink-0 grid grid-cols-2 p-0.5 rounded-[9px] bg-[var(--bg-pill)] border border-[var(--border)]`}
        >
          {modeChoices.map((option) => {
            const active = displayMode === option.id;
            const label =
              app.id === "dsh-tako"
                ? option.id === "tako"
                  ? "同步"
                  : "独立"
                : option.label;
            const tooltip = modeOptionTooltip(app.id, option.id);
            return (
              <button
                key={option.id}
                type="button"
                disabled={isBusy}
                onClick={() => onSetMode(app, option.id)}
                aria-label={`${label}：${tooltip}`}
                className={`relative group h-[var(--density-ctrl-sm-h)] rounded-[7px] text-[12px] transition cursor-pointer disabled:opacity-60 ${
                  active
                    ? "bg-[var(--bg-card)] font-semibold shadow-[var(--shadow-segment)]"
                    : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
                style={
                  active
                    ? {
                        color: option.id === "official" ? "var(--text-primary)" : "var(--accent)",
                      }
                    : undefined
                }
              >
                <span>{label}</span>
                <span
                  role="tooltip"
                  data-testid={`overview-mode-tooltip-${app.id}-${option.id}`}
                  className="pointer-events-none absolute top-full left-1/2 -translate-x-1/2 z-30 mt-2 w-[min(230px,56vw)] whitespace-normal text-left rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] px-3 py-2 text-[11.5px] font-normal leading-relaxed text-[var(--text-secondary)] opacity-0 invisible transition duration-150 group-hover:opacity-100 group-hover:visible group-focus-visible:opacity-100 group-focus-visible:visible"
                >
                  {tooltip}
                </span>
              </button>
            );
          })}
        </div>

        {/* Standalone Per-App Update Button */}
        {!editingOrder && app.install.installed && update?.hasUpdate && !progress && (
          <button
            type="button"
            data-testid={`overview-upgrade-${app.id}`}
            disabled={isBusy}
            onClick={() => onInstallOrUpgrade(app.id)}
            title={`单独更新 ${APP_DISPLAY_NAMES[app.id]}${
              update.remoteVersion ? ` 至 ${formatVersion(update.remoteVersion)}` : ""
            }`}
            className="tako-ctrl-h px-2 min-[860px]:px-2.5 rounded-[9px] bg-[var(--accent-soft)] hover:bg-[var(--accent-border)] text-[var(--accent)] border border-[var(--accent-border)] text-[12px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap"
          >
            <ArrowUpCircle className="h-3.5 w-3.5 shrink-0" />
            <span>更新</span>
          </button>
        )}

        {/* Fixed-Width Primary Action Slot */}
        <div className="w-[86px] min-[860px]:w-[96px] shrink-0 flex items-center justify-end">
          {progress ? (
            progress.stage === "downloading" ? (
              <div className="w-full h-8 px-2 rounded-[9px] bg-[var(--accent-soft)] border border-[var(--accent-border)] flex items-center justify-between gap-1 text-[11px] font-medium text-[var(--accent)] tabular-nums">
                <span className="truncate">{Math.round(progress.percent)}%</span>
                <button
                  type="button"
                  data-testid={`overview-cancel-${app.id}`}
                  disabled={isCancelling}
                  onClick={() => onCancelInstall(app.id)}
                  className="px-1 py-0.5 rounded bg-[var(--bg-card)]/80 hover:bg-[var(--bg-card)] text-[var(--text-secondary)] hover:text-[var(--danger)] text-[10.5px] shrink-0 cursor-pointer disabled:opacity-50"
                >
                  {isCancelling ? "..." : "取消"}
                </button>
              </div>
            ) : (
              <div className="w-full h-8 px-2 rounded-[9px] bg-[var(--accent-soft)] border border-[var(--accent-border)] flex items-center justify-center text-[11px] font-medium text-[var(--accent)] tabular-nums truncate">
                {installStageLabel(progress.stage)} {Math.round(progress.percent)}%
              </div>
            )
          ) : !app.install.installed ? (
            update && !update.platformSupported ? (
              <span
                data-testid={`overview-unsupported-${app.id}`}
                title={formatUnsupportedPlatformMessage(
                  APP_DISPLAY_NAMES[app.id] ?? app.name,
                  update,
                  dashboard?.os,
                  dashboard?.arch,
                )}
                className="w-full tako-ctrl-h rounded-[9px] bg-[var(--bg-subtle)] text-[var(--text-muted)] text-[12px] font-medium flex items-center justify-center cursor-not-allowed"
              >
                暂不支持
              </span>
            ) : (
              <button
                type="button"
                data-testid={`overview-action-${app.id}`}
                disabled={isBusy}
                onClick={() => onInstallOrUpgrade(app.id)}
                className="w-full tako-ctrl-h rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60"
              >
                <Download className="h-3.5 w-3.5" />
                <span>{isBusy ? "安装中" : "安装"}</span>
              </button>
            )
          ) : restartRequired ? (
            <button
              type="button"
              data-testid={`overview-action-${app.id}`}
              disabled={isBusy}
              onClick={() => onRestartApp(app.id)}
              title="重启应用使最新配置生效"
              className="w-full tako-ctrl-h rounded-[9px] text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60"
              style={{
                backgroundColor: "var(--warning-soft)",
                color: "var(--warning)",
              }}
            >
              <RotateCw className={`h-3.5 w-3.5 ${isBusy ? "animate-spin" : ""}`} />
              <span>重启生效</span>
            </button>
          ) : app.running ? (
            app.id === "codex" ? (
              <>
                <button
                  type="button"
                  data-testid={`overview-activate-${app.id}`}
                  disabled={isBusy}
                  onClick={() => onLaunchApp(app.id)}
                  title={`唤醒或打开 ${APP_DISPLAY_NAMES[app.id]}`}
                  className="tako-ctrl-h flex-1 mr-1.5 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center justify-center transition cursor-pointer disabled:opacity-60"
                >
                  打开
                </button>
                <button
                  type="button"
                  data-testid={`overview-action-${app.id}`}
                  disabled={isBusy}
                  onClick={() => onCloseApp(app.id)}
                  title={`关闭 ${APP_DISPLAY_NAMES[app.id]}`}
                  aria-label={`关闭 ${APP_DISPLAY_NAMES[app.id]}`}
                  className="w-8 tako-ctrl-h rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] text-[12px] font-medium inline-flex items-center justify-center transition cursor-pointer disabled:opacity-60 shrink-0"
                >
                  <Power className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                </button>
              </>
            ) : (
              <button
                type="button"
                data-testid={`overview-action-${app.id}`}
                disabled={isBusy}
                onClick={() => onCloseApp(app.id)}
                title={`关闭 ${APP_DISPLAY_NAMES[app.id]}`}
                className="w-full tako-ctrl-h rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60"
              >
                <Power className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                <span>{isBusy ? "关闭中" : "关闭"}</span>
              </button>
            )
          ) : (
            <button
              type="button"
              data-testid={`overview-action-${app.id}`}
              disabled={isBusy}
              onClick={() => onLaunchApp(app.id)}
              title={`一键打开 ${APP_DISPLAY_NAMES[app.id]}`}
              className="w-full tako-ctrl-h rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60"
            >
              <ExternalLink className="h-3.5 w-3.5" />
              <span>{isBusy ? "打开中" : "打开"}</span>
            </button>
          )}
        </div>

        {/* Secondary Page Entry: Per-Client Settings (Pro-only via CSS projection) */}
        <button
          type="button"
          data-testid={`open-client-settings-${app.id}`}
          onClick={() => onNavigate(app.id)}
          title={`进入 ${APP_DISPLAY_NAMES[app.id]} 独立设置（模型、汉化、升级与诊断）`}
          className="tako-pro-only tako-ctrl-h px-2 min-[860px]:px-2.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap"
        >
          <SlidersHorizontal className="h-3.5 w-3.5" />
          <span>设置</span>
        </button>
      </div>

      {/* Inline Download Progress Strip */}
      {progress && (
        <div className="px-3.5 pb-2.5 flex flex-col gap-1">
          <div className="h-1 w-full rounded-full bg-[var(--bg-subtle)] overflow-hidden">
            <div
              className="h-full rounded-full transition-all duration-200"
              style={{
                width: `${Math.max(4, Math.min(100, progress.percent))}%`,
                backgroundColor: progress.stage === "error" ? "var(--danger)" : "var(--accent)",
              }}
            />
          </div>
          <span className="tabular-nums text-[11px] text-[var(--text-secondary)] truncate">
            {progress.message}
          </span>
        </div>
      )}
    </div>
  );
}
