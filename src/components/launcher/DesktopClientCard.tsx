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
import type { ComputePlan, PlanRegistry } from "../../lib/planLedgerApi";
import { AppBrandIcon } from "../BrandIcons";
import { ComputePlanBrandIcon } from "../plans/PlanAndClientIcons";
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
  planRegistry?: PlanRegistry | null;
  onBindAppPlan?: (app: AppSnapshot, planId: string) => void;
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

function shortPlanLabel(plan?: ComputePlan | null): string {
  if (!plan) return "Tako 钱包";
  if (plan.kind === "tako_payg") return "Tako 钱包";
  if (plan.kind === "cloud_seats") return "云端坐席";
  if (plan.kind === "official") return "官方直连";
  return plan.name;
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
  planRegistry = null,
  onBindAppPlan,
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

  const enabledPlans = (planRegistry?.plans ?? []).filter(
    (p) => p.enabled && p.kind !== "official",
  );
  const defaultPlan = enabledPlans.find((p) => p.id === planRegistry?.defaultPlanId) ?? enabledPlans[0] ?? null;
  const explicitBoundId = planRegistry?.clientBindings?.[app.id] ?? null;
  const activePlan =
    displayMode === "official"
      ? null
      : enabledPlans.find((p) => p.id === explicitBoundId) ?? defaultPlan;

  const selectValue =
    displayMode === "official"
      ? "__official__"
      : explicitBoundId && enabledPlans.some((p) => p.id === explicitBoundId)
        ? explicitBoundId
        : "__default__";

  const statusSubtitle = !app.install.installed
    ? "尚未安装 · 点击右侧一键下载安装"
    : displayMode === "official"
      ? "未接管 · 保持软件原本自带账号直连"
      : app.id === "dsh-tako"
        ? "密钥已同步 · 打开即可直接使用"
        : `已接入 · 当前走 ${shortPlanLabel(activePlan)}${
            preferZh && app.chineseConfigured && (app.id === "claude" || app.id === "antigravity")
              ? " · 中文界面已就绪"
              : ""
          }`;

  return (
    <div
      data-testid={`overview-client-card-${app.id}`}
      draggable={editingOrder}
      onDragStart={(e) => onDragStart(app.id, e)}
      onDragOver={(e) => onDragOver(app.id, e)}
      onDrop={(e) => onDrop(appIndex, e)}
      onDragEnd={onDragEnd}
      className={`relative hover:z-20 focus-within:z-20 transition-colors ${
        isDragOver
          ? "bg-[var(--accent-soft)]/50"
          : "hover:bg-[var(--bg-subtle)]/45"
      } ${isDragging ? "opacity-60" : ""}`}
    >
      <div className="tako-client-row px-3.5 py-2.5 flex flex-wrap sm:flex-nowrap items-center gap-x-2 min-[860px]:gap-x-2.5 gap-y-2">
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

        {/* Brand & Clean 2-Line Title + Status */}
        <button
          type="button"
          tabIndex={dashboard?.state.uiMode === "simple" ? -1 : undefined}
          onClick={(e) => {
            if (e.currentTarget.closest('[data-ui-mode="simple"]')) return;
            onNavigate(app.id);
          }}
          className="tako-pro-drilldown w-full sm:w-auto sm:flex-1 min-w-0 flex items-center gap-3 text-left group cursor-pointer"
        >
          <AppBrandIcon appId={app.id} className="h-7 w-7 rounded-[7px] shrink-0" />
          <div className="min-w-0 flex-1 flex flex-col">
            <div className="flex items-center gap-1.5 min-w-0">
              <span className="text-[13.5px] font-semibold tracking-[-0.01em] text-[var(--text-primary)] group-hover:text-[var(--accent)] transition truncate">
                {APP_DISPLAY_NAMES[app.id]}
              </span>
              {app.id === "antigravity" && (
                <span
                  data-testid="overview-recommended-badge"
                  className="text-[10px] font-semibold px-1.5 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] shrink-0"
                >
                  推荐
                </span>
              )}
              {app.install.installed && app.install.version && (
                <span className="tako-pro-only text-[11px] text-[var(--text-muted)] tabular-nums shrink-0">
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
                  title="检测到新版汉化词典"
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
            <div className="mt-0.5 flex items-center gap-1.5 text-[11.5px] text-[var(--text-muted)] truncate">
              <span
                className={`h-1.5 w-1.5 rounded-full shrink-0 ${
                  !app.install.installed || displayMode === "official"
                    ? "bg-[var(--border-strong)]"
                    : "bg-[var(--success)]"
                }`}
              />
              <span className="truncate">{statusSubtitle}</span>
            </div>
          </div>
        </button>

        {/* Magpie-style Inline Provider Selector right on the client row */}
        {enabledPlans.length > 0 && app.id !== "dsh-tako" && onBindAppPlan && (
          <div className="tako-pro-only hidden min-[900px]:inline-flex items-center gap-1.5 h-[30px] px-2 rounded-[8px] bg-[var(--bg-subtle)] border border-[var(--border)]/60 shrink-0">
            <ComputePlanBrandIcon
              kind={displayMode === "official" ? "official" : activePlan?.kind}
              protocol={activePlan?.protocol}
              name={activePlan?.name}
              baseUrl={activePlan?.baseUrl}
              size="xs"
            />
            <select
              data-testid={`launcher-plan-select-${app.id}`}
              aria-label={`${APP_DISPLAY_NAMES[app.id]} 供应商`}
              value={selectValue}
              disabled={isBusy}
              onChange={(e) => onBindAppPlan(app, e.target.value)}
              className="bg-transparent text-[11.5px] font-medium text-[var(--text-primary)] outline-none cursor-pointer max-w-[138px] truncate"
            >
              <option value="__default__">默认 · {shortPlanLabel(defaultPlan)}</option>
              {enabledPlans.map((p) => (
                <option key={p.id} value={p.id}>
                  {shortPlanLabel(p)}
                </option>
              ))}
              <option value="__official__">官方原版直连</option>
            </select>
          </div>
        )}

        {/* Compact Mode Switcher (Pro-only via CSS projection) */}
        <div
          className={`tako-pro-only ${
            app.id === "codex" ? "w-[112px] min-[860px]:w-[122px]" : "w-[98px] min-[860px]:w-[108px]"
          } shrink-0 grid grid-cols-2 p-0.5 rounded-[8px] bg-[var(--bg-pill)] border border-[var(--border)]/70`}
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
                className={`relative group h-[25px] rounded-[6.5px] text-[11.5px] transition cursor-pointer disabled:opacity-60 ${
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
            className="h-[30px] px-2 min-[860px]:px-2.5 rounded-[8px] bg-[var(--accent-soft)] hover:bg-[var(--accent-border)] text-[var(--accent)] border border-[var(--accent-border)] text-[12px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap"
          >
            <ArrowUpCircle className="h-3.5 w-3.5 shrink-0" />
            <span>更新</span>
          </button>
        )}

        {/* Uniform-Width Primary Action Slot */}
        <div className="w-[84px] min-[860px]:w-[90px] shrink-0 flex items-center justify-end">
          {progress ? (
            progress.stage === "downloading" ? (
              <div className="w-full h-[30px] px-2 rounded-[8px] bg-[var(--accent-soft)] border border-[var(--accent-border)] flex items-center justify-between gap-1 text-[11px] font-medium text-[var(--accent)] tabular-nums">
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
              <div className="w-full h-[30px] px-2 rounded-[8px] bg-[var(--accent-soft)] border border-[var(--accent-border)] flex items-center justify-center text-[11px] font-medium text-[var(--accent)] tabular-nums truncate">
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
                className="w-full h-[30px] rounded-[8px] bg-[var(--bg-subtle)] text-[var(--text-muted)] text-[12px] font-medium flex items-center justify-center cursor-not-allowed"
              >
                暂不支持
              </span>
            ) : (
              <button
                type="button"
                data-testid={`overview-action-${app.id}`}
                disabled={isBusy}
                onClick={() => onInstallOrUpgrade(app.id)}
                className="w-full h-[30px] rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60"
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
              className="w-full h-[30px] rounded-[8px] text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60"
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
                  className="h-[30px] flex-1 mr-1 rounded-[8px] bg-[var(--btn-dark-bg)] hover:bg-[var(--btn-dark-hover)] text-[var(--btn-dark-fg)] text-[12px] font-medium inline-flex items-center justify-center transition cursor-pointer disabled:opacity-60"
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
                  className="w-7 h-[30px] rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] text-[12px] font-medium inline-flex items-center justify-center transition cursor-pointer disabled:opacity-60 shrink-0"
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
                className="w-full h-[30px] rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60"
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
              className="w-full h-[30px] rounded-[8px] border border-[var(--border-strong)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] text-[12px] font-semibold flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60"
            >
              <ExternalLink className="h-3 w-3 text-[var(--text-secondary)]" />
              <span>{isBusy ? "打开中" : "打开"}</span>
            </button>
          )}
        </div>

        {/* Per-Client Deep Settings Icon Button (Pro-only via CSS projection) */}
        <button
          type="button"
          data-testid={`open-client-settings-${app.id}`}
          onClick={() => onNavigate(app.id)}
          title={`进入 ${APP_DISPLAY_NAMES[app.id]} 独立设置`}
          aria-label={`${APP_DISPLAY_NAMES[app.id]} 设置`}
          className="tako-pro-only h-[30px] px-2 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap"
        >
          <SlidersHorizontal className="h-3.5 w-3.5" />
          <span className="hidden min-[960px]:inline">设置</span>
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
