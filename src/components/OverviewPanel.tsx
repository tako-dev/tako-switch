import { useCallback, useEffect, useState } from "react";
import { ChevronRight } from "lucide-react";
import type {
  AppId,
  AppMode,
  AppSnapshot,
  CliToolId,
  HomeEntryView,
  IdeEditorId,
  IdeEditorSnapshot,
  IdePluginId,
  IdePluginSnapshot,
} from "../lib/api";
import { planLedgerApi, type PlanRegistry } from "../lib/planLedgerApi";
import { resolvePurchasedSeats } from "./cloud-seat-format";
import { CliToolsSection } from "./CliToolsSection";
import { RemoteSyncStrip } from "./RemoteSyncStrip";
import { CLIENT_ORDER, IDE_PLUGIN_ORDER } from "./UiPrimitives";
import { DesktopClientsGrid } from "./launcher/DesktopClientsGrid";
import { IdePluginsHomeSection } from "./launcher/IdePluginsHomeSection";
import { LauncherHeaderToolbar } from "./launcher/LauncherChromeCards";
import {
  DEFAULT_HOME_GROUPS,
  normalizeOrder,
  reorderArray,
  sameOrder,
  type OverviewPanelProps,
} from "./launcher/launcherUtils";
import { countAppendedByokModels } from "./launcher/TakoRoutePopover";

export function OverviewPanel({
  uiMode = "developer",
  onExpandFullView,
  dashboard,
  loading,
  onOAuthLogin,
  updatesMap,
  installProgress,
  needsRestart,
  busyApps,
  cancellingApps,
  togglingChineseUi,
  uiPatchProgress,
  selfUpdateSummary,
  onNavigate,
  onNotify,
  onSetMode,
  onLaunchApp,
  onRestartApp,
  onCloseApp,
  onInstallOrUpgrade,
  onCancelInstall,
  onToggleMainChineseUi,
  onOpenModelSquare,
  onInstallSelfUpdate,
  onOpenChangelog,
  ideSnapshot = null,
  ideLoading = false,
  busyIdeKey = null,
  needsIdeRestart = {},
  onSaveLayoutPatch,
  onSetIdePluginMode,
  onInstallIdePlugin,
  onLaunchIdeEditor,
  onRestartIdeEditor,
  onOpenIdePlugins,
  cliSnapshot = null,
  cliLoading = false,
  busyCliKey = null,
  cliUpdates = null,
  cliUpdatesCheckedAt = null,
  updateAllEntries = null,
  onCheckCliUpdates,
  onUpdateAllCliTools,
  onOpenCliDetail,
  onSetCliToolMode,
  onInstallTakoCli,
  onInstallCliTool,
  onSyncTakoCliAuth,
  onLaunchCliInTerminal,
  onRefreshCliTools,
  cloudSeats = null,
  busyCloudSeatKey = null,
  onOpenCloudSeats,
  onLaunchCloudSeat,
  remoteHubAllowed = false,
  remoteAccountIdentity,
  onOpenRemote,
  onRemoteAccessRevoked,
}: OverviewPanelProps) {
  const appsById = new Map((dashboard?.apps ?? []).map((app) => [app.id, app]));
  const desktopOrder = normalizeOrder(dashboard?.state.desktopAppOrder, CLIENT_ORDER);
  const allOrderedApps = desktopOrder
    .map((id) => appsById.get(id))
    .filter((app): app is AppSnapshot => Boolean(app));
  const hiddenAppsSet = new Set<AppId>(dashboard?.state.hiddenApps ?? []);
  const visibleOrderedApps = allOrderedApps.filter((app) => !hiddenAppsSet.has(app.id));
  const orderedApps = visibleOrderedApps.length > 0 ? visibleOrderedApps : allOrderedApps;
  const hiddenCount = allOrderedApps.length - orderedApps.length;
  const anyAppBusy = Object.values(busyApps).some(Boolean);

  const rawView = dashboard?.state.homeEntryView as string | undefined;
  const homeEntryView: HomeEntryView =
    rawView === "cli" || rawView === "ide" ? rawView : "desktop";
  const idePluginOrder = normalizeOrder<IdePluginId>(
    dashboard?.state.idePluginOrder,
    IDE_PLUGIN_ORDER,
  );
  const hasCustomOrder =
    !sameOrder(desktopOrder, CLIENT_ORDER) || !sameOrder(idePluginOrder, IDE_PLUGIN_ORDER);

  const ideEditors = ideSnapshot?.editors ?? [];
  const editorsById = new Map(ideEditors.map((e) => [e.id, e]));
  const preferredEditorId: IdeEditorId =
    dashboard?.state.selectedIdeEditor ?? ideSnapshot?.recommendedEditor ?? "trae-cn";
  const activeEditor: IdeEditorSnapshot | null =
    editorsById.get(preferredEditorId) ?? ideEditors[0] ?? null;
  const activePluginsById = new Map((activeEditor?.plugins ?? []).map((p) => [p.id, p]));
  const orderedIdePlugins = idePluginOrder
    .map((id) => activePluginsById.get(id))
    .filter((p): p is IdePluginSnapshot => Boolean(p));

  const [editingOrder, setEditingOrder] = useState(false);
  const [planRegistry, setPlanRegistry] = useState<PlanRegistry | null>(null);
  const [agyCloudSeatSelected, setAgyCloudSeatSelected] = useState(false);

  const refreshPlanRegistry = useCallback(async () => {
    try {
      const reg = await planLedgerApi.getPlanRegistry();
      if (reg && Array.isArray(reg.plans)) {
        setPlanRegistry(reg);
        const agyBound = reg.clientBindings?.["antigravity"];
        const boundPlan = reg.plans.find((p) => p.id === agyBound);
        setAgyCloudSeatSelected(boundPlan?.kind === "cloud_seats");
      }
    } catch {
      // optional in legacy mocks
    }
  }, []);

  useEffect(() => {
    void refreshPlanRegistry();
    const onPlansUpdated = () => void refreshPlanRegistry();
    window.addEventListener("tako:plans-updated", onPlansUpdated);
    return () => window.removeEventListener("tako:plans-updated", onPlansUpdated);
  }, [refreshPlanRegistry]);

  const handleBindAppPlan = async (app: AppSnapshot, nextPlanId: string) => {
    if (nextPlanId === "__official__") {
      if (app.id === "antigravity") setAgyCloudSeatSelected(false);
      onSetMode(app, "official");
      return;
    }

    const isCloudSeatsChoice =
      nextPlanId === "__cloud_seats__" ||
      planRegistry?.plans.find((p) => p.id === nextPlanId)?.kind === "cloud_seats";

    if (app.id === "antigravity") {
      setAgyCloudSeatSelected(Boolean(isCloudSeatsChoice));
    }

    if (!planRegistry) {
      if (nextPlanId === "__default__" || isCloudSeatsChoice) {
        if (app.mode === "official") {
          onSetMode(app, app.id === "codex" ? "fusion" : "tako");
        } else if (isCloudSeatsChoice) {
          onNotify?.("已将 Antigravity 切换为云端坐席模式，点「打开」即可走坐席启动");
        }
      }
      return;
    }

    const resolvedBindId = isCloudSeatsChoice
      ? (planRegistry.plans.find((p) => p.kind === "cloud_seats")?.id ?? null)
      : nextPlanId === "__default__"
        ? null
        : nextPlanId;

    try {
      const updated = await planLedgerApi.bindClientComputePlan(
        app.id,
        false,
        resolvedBindId,
      );
      if (updated) setPlanRegistry(updated);
      if (app.mode === "official") {
        onSetMode(app, app.id === "codex" ? "fusion" : "tako");
      } else {
        onNotify?.(
          isCloudSeatsChoice
            ? "已将 Antigravity 切换为云端坐席模式，点「打开」即可走坐席启动"
            : `已切换 ${app.name} 的算力路由`,
        );
      }
      window.dispatchEvent(new CustomEvent("tako:plans-updated"));
    } catch (err) {
      onNotify?.(`切换失败：${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const handleBindCliPlan = async (
    toolId: CliToolId,
    currentMode: AppMode,
    nextPlanId: string,
  ) => {
    if (nextPlanId === "__official__") {
      onSetCliToolMode?.(toolId, "official");
      return;
    }
    try {
      const updated = await planLedgerApi.bindClientComputePlan(
        toolId,
        true,
        nextPlanId === "__default__" ? null : nextPlanId,
      );
      if (updated) setPlanRegistry(updated);
      if (currentMode === "official") {
        onSetCliToolMode?.(toolId, "tako");
      } else {
        onNotify?.(`已更新 ${toolId} 的默认算力源`);
      }
      window.dispatchEvent(new CustomEvent("tako:plans-updated"));
    } catch (err) {
      onNotify?.(`切换失败：${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const purchasedSeats = cloudSeats ? resolvePurchasedSeats(cloudSeats) : 0;
  const cloudSeatsAllowed = Boolean(cloudSeats?.allowed);
  const walletBalanceText =
    dashboard?.account.loggedIn && typeof dashboard.account.walletRemainUsd === "number"
      ? `$${dashboard.account.walletRemainUsd.toFixed(2)}`
      : null;
  const appendedSummary = countAppendedByokModels(planRegistry);

  const handleSetView = (nextView: HomeEntryView) => {
    if (nextView === homeEntryView) return;
    if (nextView === "cli" && editingOrder) setEditingOrder(false);
    onSaveLayoutPatch({ homeEntryView: nextView });
  };

  const handleReorderVisibleDesktop = (fromIndex: number, toIndex: number) => {
    const visibleIds = orderedApps.map((a) => a.id);
    const reorderedVisible = reorderArray(visibleIds, fromIndex, toIndex);
    if (sameOrder(visibleIds, reorderedVisible)) return;
    const visibleSet = new Set<AppId>(visibleIds);
    let cursor = 0;
    const mergedOrder = desktopOrder.map((id) =>
      visibleSet.has(id) ? reorderedVisible[cursor++] : id,
    );
    onSaveLayoutPatch({ desktopAppOrder: mergedOrder });
  };

  const handleReorderIdePlugins = (fromIndex: number, toIndex: number) => {
    const next = reorderArray(idePluginOrder, fromIndex, toIndex);
    if (sameOrder(idePluginOrder, next)) return;
    onSaveLayoutPatch({ idePluginOrder: next });
  };

  const handleResetAllOrder = () => {
    onSaveLayoutPatch(
      {
        homeEntryOrder: [...DEFAULT_HOME_GROUPS],
        desktopAppOrder: [...CLIENT_ORDER],
        idePluginOrder: [...IDE_PLUGIN_ORDER],
      },
      "已恢复默认排序",
    );
  };

  const handleSelectEditor = (editorId: IdeEditorId) => {
    if (editorId === activeEditor?.id && dashboard?.state.selectedIdeEditor === editorId) {
      return;
    }
    onSaveLayoutPatch({ selectedIdeEditor: editorId });
  };

  const installedCliCount = (cliSnapshot?.tools ?? []).filter((t) => t.installed).length;
  const preferZh = dashboard?.state.preferChineseUi ?? true;
  const anyUpdatableUiPatch = orderedApps.some(
    (a) =>
      (a.id === "antigravity" || a.id === "claude") &&
      a.install.installed &&
      (a.uiPatch.status === "outdated_after_upgrade" || Boolean(a.uiPatch.updateAvailable)),
  );

  return (
    <div
      data-testid="overview-panel"
      data-ui-mode={uiMode}
      className="tako-page-overview flex flex-col"
    >
      <LauncherHeaderToolbar
        selfUpdateSummary={selfUpdateSummary}
        homeEntryView={homeEntryView}
        desktopCount={orderedApps.length}
        hiddenCount={hiddenCount}
        appendedByokCount={appendedSummary.modelCount}
        installedCliCount={installedCliCount}
        cliSnapshot={cliSnapshot}
        idePluginCount={orderedIdePlugins.length}
        editingOrder={editingOrder}
        hasCustomOrder={hasCustomOrder}
        onSetView={handleSetView}
        onNavigate={onNavigate}
        onOpenModelSquare={onOpenModelSquare}
        onResetAllOrder={handleResetAllOrder}
        onToggleEditingOrder={() => setEditingOrder((prev) => !prev)}
        onInstallSelfUpdate={onInstallSelfUpdate}
        onOpenChangelog={onOpenChangelog}
      />

      {/* Focused Single-Purpose Launchpad List (Desktop | Terminal CLI | IDE Plugins) */}
      {homeEntryView === "desktop" && (
        <DesktopClientsGrid
          dashboard={dashboard}
          loading={loading}
          orderedApps={orderedApps}
          editingOrder={editingOrder}
          anyAppBusy={anyAppBusy}
          preferZh={preferZh}
          anyUpdatableUiPatch={anyUpdatableUiPatch}
          togglingChineseUi={togglingChineseUi}
          uiPatchProgress={uiPatchProgress}
          updatesMap={updatesMap}
          installProgress={installProgress}
          needsRestart={needsRestart}
          busyApps={busyApps}
          cancellingApps={cancellingApps}
          onOAuthLogin={onOAuthLogin}
          onNavigate={onNavigate}
          onToggleMainChineseUi={onToggleMainChineseUi}
          onReorderVisibleDesktop={handleReorderVisibleDesktop}
          onSetMode={onSetMode}
          onLaunchApp={onLaunchApp}
          onRestartApp={onRestartApp}
          onCloseApp={onCloseApp}
          onInstallOrUpgrade={onInstallOrUpgrade}
          onCancelInstall={onCancelInstall}
          planRegistry={planRegistry}
          agyCloudSeatSelected={agyCloudSeatSelected}
          cloudSeats={cloudSeats}
          busyCloudSeatKey={busyCloudSeatKey}
          onOpenCloudSeats={onOpenCloudSeats}
          onLaunchCloudSeat={onLaunchCloudSeat}
          onBindAppPlan={(app, planId) => void handleBindAppPlan(app, planId)}
        />
      )}

      {homeEntryView === "cli" && (
        <div className="tako-pro-only">
          <CliToolsSection
            snapshot={cliSnapshot}
            loading={cliLoading}
            loggedIn={Boolean(dashboard?.account.loggedIn)}
            busyCliKey={busyCliKey}
            cliUpdates={cliUpdates}
            cliUpdatesCheckedAt={cliUpdatesCheckedAt}
            updateAllEntries={updateAllEntries}
            onCheckCliUpdates={() => onCheckCliUpdates?.()}
            onUpdateAllCliTools={() => onUpdateAllCliTools?.()}
            preferredTerminal={dashboard?.state.preferredTerminal}
            cliWorkDir={dashboard?.state.cliWorkDir}
            onOpenCliDetail={(toolId) => onOpenCliDetail?.(toolId)}
            onSetMode={(toolId, mode) => onSetCliToolMode?.(toolId, mode)}
            onInstallTakoCli={() => onInstallTakoCli?.()}
            onInstallCliTool={(toolId) => onInstallCliTool?.(toolId)}
            onSyncTakoCliAuth={() => onSyncTakoCliAuth?.()}
            onLaunchInTerminal={(toolId, terminalId, workDir) =>
              onLaunchCliInTerminal?.(toolId, terminalId, workDir)
            }
            onSelectTerminal={(terminalId) =>
              onSaveLayoutPatch({ preferredTerminal: terminalId }, "已更新默认启动终端")
            }
            onChangeWorkDir={(workDir) =>
              onSaveLayoutPatch({ cliWorkDir: workDir }, "已更新默认工作目录")
            }
            onRefresh={() => onRefreshCliTools?.()}
            onNotify={(msg) => onNotify?.(msg)}
            planRegistry={planRegistry}
            walletBalanceText={walletBalanceText}
            cloudSeatsAllowed={cloudSeatsAllowed}
            purchasedSeats={purchasedSeats}
            onBindCliPlan={(tid, curMode, pid) => void handleBindCliPlan(tid, curMode, pid)}
            onOpenPlansPage={() => onNavigate("plans")}
          />
        </div>
      )}

      {homeEntryView === "ide" && (
        <IdePluginsHomeSection
          ideSnapshot={ideSnapshot}
          ideLoading={ideLoading}
          editorsById={editorsById}
          activeEditor={activeEditor}
          orderedIdePlugins={orderedIdePlugins}
          editingOrder={editingOrder}
          busyIdeKey={busyIdeKey}
          needsIdeRestart={needsIdeRestart}
          onSelectEditor={handleSelectEditor}
          onReorderIdePlugins={handleReorderIdePlugins}
          onSetIdePluginMode={onSetIdePluginMode}
          onInstallIdePlugin={onInstallIdePlugin}
          onLaunchIdeEditor={onLaunchIdeEditor}
          onRestartIdeEditor={onRestartIdeEditor}
          onOpenIdePlugins={onOpenIdePlugins}
          onOpenModelSquare={onOpenModelSquare}
        />
      )}

      {/* Active Remote Session Strip (ZERO DOM unless user has active remote sync session) */}
      {remoteHubAllowed === true && onOpenRemote && (
        <RemoteSyncStrip
          key={
            remoteAccountIdentity ??
            (dashboard?.account.loggedIn
              ? `${dashboard.account.activeKeyId ?? ""}|${dashboard.account.maskedKey ?? ""}|${dashboard.state.baseUrl ?? ""}`
              : "logged_out")
          }
          onOpenManage={onOpenRemote}
          onNotify={onNotify ?? (() => {})}
          onAccessRevoked={onRemoteAccessRevoked}
        />
      )}

      {/* Option A Simple View Footer: Calm status + lightweight entry into Cloud Seats / Full View */}
      {onExpandFullView && (
        <div className="tako-simple-hint flex items-center justify-between gap-2 px-1 pt-1 text-[11.5px] text-[var(--text-muted)]">
          {cloudSeatsAllowed && onOpenCloudSeats ? (
            <button
              type="button"
              data-testid="open-cloud-seats-panel"
              onClick={onOpenCloudSeats}
              className="inline-flex items-center gap-1.5 hover:text-[var(--text-primary)] transition cursor-pointer"
            >
              <span className="h-1.5 w-1.5 rounded-full bg-[var(--success)] shrink-0" />
              <span>
                {purchasedSeats > 0
                  ? `${purchasedSeats}x 云端坐席已就绪 · 坐席面板 ›`
                  : "云端包月坐席 · 了解 ›"}
              </span>
            </button>
          ) : (
            <span className="inline-flex items-center gap-1.5">
              <span className="h-1.5 w-1.5 rounded-full bg-[var(--success)] shrink-0" />
              <span>
                {dashboard?.localGatewayHealthy
                  ? "本地加速网关已就绪"
                  : "点右侧按钮即可直接打开软件"}
              </span>
            </span>
          )}
          <button
            type="button"
            data-testid="simple-expand-full-view"
            onClick={onExpandFullView}
            className="inline-flex items-center gap-0.5 text-[11.5px] font-medium text-[var(--accent)] hover:underline cursor-pointer"
          >
            <span>展开算力与密钥、用量与扩展</span>
            <ChevronRight className="h-3.5 w-3.5" />
          </button>
        </div>
      )}
    </div>
  );
}
