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
  CloudSeatLaunchTarget,
  CloudSeatsSnapshot,
  DashboardPayload,
  InstallProgressEvent,
} from "../../lib/api";
import type { ComputePlan, PlanRegistry } from "../../lib/planLedgerApi";
import { AppBrandIcon, TakoBrandMark } from "../BrandIcons";
import { CloudSeatBrandMark } from "../CloudSeatBrandMark";
import { resolveActiveSeatTag, resolvePurchasedSeats } from "../cloud-seat-format";
import {
  APP_DISPLAY_NAMES,
  formatVersion,
  installStageLabel,
  type NavRoute,
} from "../UiPrimitives";
import { TakoRoutePopover } from "./TakoRoutePopover";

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
  cloudSeats?: CloudSeatsSnapshot | null;
  busyCloudSeatKey?: string | null;
  onOpenCloudSeats?: () => void;
  onLaunchCloudSeat?: (target: CloudSeatLaunchTarget, accountCode?: string | null) => void;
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

function shortPlanLabel(plan?: ComputePlan | null, isCodexFusion = false): string {
  if (!plan || plan.kind === "tako_payg") {
    return isCodexFusion ? "Tako 融合全模型" : "Tako 全模型引擎";
  }
  if (plan.kind === "cloud_seats") return "Tako 云端包月坐席";
  if (plan.kind === "official") return "官方直连";
  return `自带 · ${plan.name}`;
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
  cloudSeats = null,
  busyCloudSeatKey = null,
  onOpenCloudSeats,
  onLaunchCloudSeat,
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

  const enabledPlans = (planRegistry?.plans ?? []).filter(
    (p) => p.enabled && p.kind !== "official",
  );
  const defaultPlan =
    enabledPlans.find((p) => p.id === planRegistry?.defaultPlanId) ??
    enabledPlans[0] ??
    null;
  const explicitBoundId = planRegistry?.clientBindings?.[app.id] ?? null;
  const activePlan =
    displayMode === "official"
      ? null
      : enabledPlans.find((p) => p.id === explicitBoundId) ?? defaultPlan;

  const walletBalanceText =
    dashboard?.account.loggedIn && typeof dashboard.account.walletRemainUsd === "number"
      ? `$${dashboard.account.walletRemainUsd.toFixed(2)}`
      : null;

  // Cloud Seats inline integration on Antigravity row (replaces standalone homepage banner)
  const isAntigravity = app.id === "antigravity";
  const cloudSeatsAllowed = Boolean(cloudSeats?.allowed);
  const purchasedSeats = cloudSeats ? resolvePurchasedSeats(cloudSeats) : 0;
  const activeLease = cloudSeats?.activeLeases?.[0] ?? null;
  const activeSeatTag = cloudSeats ? resolveActiveSeatTag(cloudSeats) : null;
  const hasSeatAccess =
    cloudSeatsAllowed &&
    (purchasedSeats > 0 ||
      Boolean(activeLease) ||
      Boolean(cloudSeats?.mySummary?.hasActiveLease));
  const seatReady = cloudSeats?.seatRuntimeReady ?? true;

  const statusSubtitle = !app.install.installed
    ? "尚未安装 · 点击右侧一键下载安装"
    : displayMode === "official"
      ? "未接管 · 保持软件原本自带账号直连"
      : app.id === "dsh-tako"
        ? "密钥已同步 · 打开即可直接使用"
        : `已接入 · ${shortPlanLabel(
            activePlan,
            app.id === "codex" && displayMode === "fusion",
          )}${
            preferZh && app.chineseConfigured && (app.id === "claude" || app.id === "antigravity")
              ? " · 中文界面已就绪"
              : ""
          }`;

  const versionTitle =
    app.install.installed && app.install.version
      ? `${APP_DISPLAY_NAMES[app.id]} ${formatVersion(app.install.version)} · 点击进入独立设置`
      : `${APP_DISPLAY_NAMES[app.id]} · 点击进入独立设置`;

  return (
    <div
      data-testid={`overview-client-card-${app.id}`}
      draggable={editingOrder}
      onDragStart={(e) => onDragStart(app.id, e)}
      onDragOver={(e) => onDragOver(app.id, e)}
      onDrop={(e) => onDrop(appIndex, e)}
      onDragEnd={onDragEnd}
      className={`relative hover:z-20 focus-within:z-20 transition-colors ${
        isDragOver ? "bg-[var(--accent-soft)]/50" : "hover:bg-[var(--bg-subtle)]/45"
      } ${isDragging ? "opacity-60" : ""}`}
    >
      <div className="tako-client-row px-4 py-3 flex flex-wrap sm:flex-nowrap items-center gap-x-2.5 gap-y-2">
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

        {/* Brand & Clean 2-Line Title + Calm Status (no noisy build version strings!) */}
        <button
          type="button"
          title={versionTitle}
          tabIndex={dashboard?.state.uiMode === "simple" ? -1 : undefined}
          onClick={(e) => {
            if (e.currentTarget.closest('[data-ui-mode="simple"]')) return;
            onNavigate(app.id);
          }}
          className="tako-pro-drilldown w-full sm:w-auto sm:flex-1 min-w-0 flex items-center gap-3.5 text-left group cursor-pointer"
        >
          <AppBrandIcon appId={app.id} className="h-8 w-8 rounded-[8px] shrink-0" />
          <div className="min-w-0 flex-1 flex flex-col">
            <div className="flex items-center gap-1.5 min-w-0">
              <span className="text-[13.5px] font-semibold tracking-[-0.01em] text-[var(--text-primary)] group-hover:text-[var(--accent)] transition truncate">
                {APP_DISPLAY_NAMES[app.id]}
              </span>
              {isAntigravity && (
                <span
                  data-testid="overview-recommended-badge"
                  className="text-[10px] font-semibold px-1.5 py-0.5 rounded-full bg-[var(--coral-soft)] text-[var(--coral)] shrink-0"
                >
                  推荐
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
              {hasIssue && (
                <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--warning-soft)] text-[var(--warning)] shrink-0">
                  需检查
                </span>
              )}
            </div>
            <div className="mt-0.5 flex items-center gap-1.5 text-[12px] text-[var(--text-muted)] truncate">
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

        {/* Single Unified Tako-First Route Pill (replaces the old redundant [官方 | Tako] toggle!) */}
        {app.id === "dsh-tako" ? (
          <button
            type="button"
            disabled={isBusy}
            onClick={() => onSetMode(app, displayMode === "official" ? "tako" : "official")}
            title={
              displayMode === "official"
                ? "点击同步 Tako 密钥"
                : "已同步 Tako 密钥（点击切换为独立模式）"
            }
            className={`tako-pro-only inline-flex items-center gap-1.5 h-[30px] px-2.5 rounded-[8.5px] border text-[11.5px] font-semibold transition cursor-pointer shrink-0 disabled:opacity-55 ${
              displayMode === "official"
                ? "border-[var(--border)] bg-[var(--bg-subtle)] text-[var(--text-secondary)]"
                : "border-[var(--coral)]/30 bg-[var(--coral-soft)]/70 text-[var(--text-primary)]"
            }`}
          >
            {displayMode !== "official" && (
              <TakoBrandMark className="h-4 w-4 rounded-[4px] shrink-0" />
            )}
            <span>{displayMode === "official" ? "独立账号" : "Tako 已同步"}</span>
          </button>
        ) : (
          onBindAppPlan && (
            <TakoRoutePopover
              clientKey={app.id}
              clientLabel={APP_DISPLAY_NAMES[app.id]}
              appMode={displayMode}
              isOfficialMode={displayMode === "official"}
              isCodexFusion={app.id === "codex" && displayMode === "fusion"}
              supportsCloudSeats={isAntigravity && cloudSeatsAllowed}
              hasSeatAccess={hasSeatAccess}
              activeSeatTag={activeSeatTag}
              purchasedSeats={purchasedSeats}
              walletBalanceText={walletBalanceText}
              disabled={isBusy}
              planRegistry={planRegistry}
              onSelectPlan={(planId) => onBindAppPlan(app, planId)}
              onSelectAppMode={(nextMode) => onSetMode(app, nextMode)}
              onLaunchCloudSeatHub={
                onLaunchCloudSeat ? () => onLaunchCloudSeat("hub") : undefined
              }
              onLaunchCloudSeatTui={
                onLaunchCloudSeat ? () => onLaunchCloudSeat("tui") : undefined
              }
              onOpenCloudSeatsPanel={onOpenCloudSeats}
              onOpenPlansPage={() => onNavigate("plans")}
            />
          )
        )}

        {/* Inline 1-Click Cloud Seat Launch Pill on Antigravity Row (zero extra banner clutter!) */}
        {isAntigravity && hasSeatAccess && onLaunchCloudSeat && !editingOrder && (
          <button
            type="button"
            data-testid="overview-cloud-seats-launch-hub"
            disabled={busyCloudSeatKey !== null || !seatReady}
            onClick={() => onLaunchCloudSeat("hub")}
            title={
              activeSeatTag
                ? `一键启动包月云端坐席 (${activeSeatTag})`
                : "一键启动包月云端坐席"
            }
            className="tako-btn-press h-[30px] px-2.5 rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:bg-[var(--accent)] text-[var(--accent)] hover:text-white text-[11.5px] font-semibold inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-45 shrink-0 whitespace-nowrap"
          >
            <CloudSeatBrandMark className="h-3.5 w-3.5 shrink-0" />
            <span>{busyCloudSeatKey === "hub:auto" ? "启动中" : "坐席启动"}</span>
          </button>
        )}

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
            className="h-[30px] px-2.5 rounded-[8px] bg-[var(--accent-soft)] hover:bg-[var(--accent-border)] text-[var(--accent)] border border-[var(--accent-border)] text-[12px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap"
          >
            <ArrowUpCircle className="h-3.5 w-3.5 shrink-0" />
            <span>更新</span>
          </button>
        )}

        {/* Uniform-Width Primary Action Slot */}
        <div className="w-[78px] min-[860px]:w-[84px] shrink-0 flex items-center justify-end">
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
              className={`w-full h-[30px] rounded-[8px] text-[12px] font-semibold flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60 ${
                isAntigravity
                  ? "bg-[var(--btn-dark-bg)] hover:bg-[var(--btn-dark-hover)] text-[var(--btn-dark-fg)]"
                  : "border border-[var(--border-strong)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)]"
              }`}
            >
              {!isAntigravity && <ExternalLink className="h-3 w-3 text-[var(--text-secondary)]" />}
              <span>{isBusy ? "打开中" : "打开"}</span>
            </button>
          )}
        </div>

        {/* Subtle Icon-Only Deep Settings Button (Pro-only) */}
        <button
          type="button"
          data-testid={`open-client-settings-${app.id}`}
          onClick={() => onNavigate(app.id)}
          title={`进入 ${APP_DISPLAY_NAMES[app.id]} 独立设置`}
          aria-label={`${APP_DISPLAY_NAMES[app.id]} 设置`}
          className="tako-pro-only h-[30px] w-[30px] rounded-[8px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center justify-center transition cursor-pointer shrink-0"
        >
          <SlidersHorizontal className="h-3.5 w-3.5" />
        </button>
      </div>

      {/* Inline Download Progress Strip */}
      {progress && (
        <div className="px-4 pb-2.5 flex flex-col gap-1">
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
