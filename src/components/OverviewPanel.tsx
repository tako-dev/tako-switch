import { useCallback, useEffect, useState } from "react";
import { ChevronRight, LayoutGrid } from "lucide-react";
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
import {
  LauncherCoreCapabilityCards,
  LauncherHeaderToolbar,
} from "./launcher/LauncherChromeCards";
import { LauncherCloudSeatsCard } from "./launcher/LauncherCloudSeatsCard";
import { LauncherGrowthStrip } from "./launcher/LauncherGrowthStrip";
import {
  DEFAULT_HOME_GROUPS,
  normalizeOrder,
  reorderArray,
  sameOrder,
  type OverviewPanelProps,
} from "./launcher/launcherUtils";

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
  savingMcp: _savingMcp,
  mcpEnabledCount,
  mcpTotalCount,
  selfUpdateSummary,
  onNavigate,
  onOpenMcpDetail,
  edgeOneStatus = null,
  edgeOneSites = [],
  onOpenWebPage,
  extensionsSummary,
  onOpenExtensions,
  growthSummary = null,
  onOpenGrowth,
  onNotify,
  onSetMode,
  onLaunchApp,
  onRestartApp,
  onCloseApp,
  onInstallOrUpgrade,
  onCancelInstall,
  onToggleMainChineseUi,
  onToggleCoreMcp: _onToggleCoreMcp,
  onToggleWebPageMcp: _onToggleWebPageMcp,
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
  const activeIdeTakoCount = orderedIdePlugins.filter((p) => p.mode !== "official").length;

  const [editingOrder, setEditingOrder] = useState(false);
  const [planRegistry, setPlanRegistry] = useState<PlanRegistry | null>(null);

  const refreshPlanRegistry = useCallback(async () => {
    try {
      const reg = await planLedgerApi.getPlanRegistry();
      if (reg && Array.isArray(reg.plans)) setPlanRegistry(reg);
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
      onSetMode(app, "official");
      return;
    }
    try {
      const updated = await planLedgerApi.bindClientComputePlan(
        app.id,
        false,
        nextPlanId === "__default__" ? null : nextPlanId,
      );
      if (updated) setPlanRegistry(updated);
      if (app.mode === "official") {
        onSetMode(app, app.id === "codex" ? "fusion" : "tako");
      } else {
        onNotify?.(`已切换 ${app.name} 的算力路由`);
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
  const anyMissingUiPatch = orderedApps.some(
    (a) =>
      (a.id === "antigravity" || a.id === "claude") &&
      a.install.installed &&
      (a.uiPatch.status === "unpatched" ||
        a.uiPatch.status === "outdated_after_upgrade" ||
        Boolean(a.uiPatch.updateAvailable)),
  );
  const anyMissingZhConfig = orderedApps.some(
    (a) => a.id !== "dsh-tako" && a.install.installed && !a.chineseConfigured,
  );
  const chineseFullyActive = preferZh && !anyMissingUiPatch && !anyMissingZhConfig;

  const extMcpCount = extensionsSummary?.mcpCount ?? 0;
  const extSkillsCount = extensionsSummary?.skillsCount ?? 0;
  const extSkillsUpdatable = extensionsSummary?.skillsUpdatableCount ?? 0;
  const extPluginsCount = extensionsSummary?.pluginsCount ?? 0;
  const extPromptsCount = extensionsSummary?.promptsCount ?? 0;
  const extTotalCount = extMcpCount + extSkillsCount + extPluginsCount + extPromptsCount;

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
        installedCliCount={installedCliCount}
        cliSnapshot={cliSnapshot}
        activeIdeTakoCount={activeIdeTakoCount}
        idePluginCount={orderedIdePlugins.length}
        editingOrder={editingOrder}
        hasCustomOrder={hasCustomOrder}
        onSetView={handleSetView}
        onOpenModelSquare={onOpenModelSquare}
        onResetAllOrder={handleResetAllOrder}
        onToggleEditingOrder={() => setEditingOrder((prev) => !prev)}
        onInstallSelfUpdate={onInstallSelfUpdate}
        onOpenChangelog={onOpenChangelog}
      />

      {/* Section 1: Focused Entry Group (Desktop Clients | Terminal CLI | IDE Plugins) */}
      {homeEntryView === "desktop" && (
        <DesktopClientsGrid
          dashboard={dashboard}
          loading={loading}
          orderedApps={orderedApps}
          hiddenCount={hiddenCount}
          editingOrder={editingOrder}
          anyAppBusy={anyAppBusy}
          preferZh={preferZh}
          anyUpdatableUiPatch={anyUpdatableUiPatch}
          chineseFullyActive={chineseFullyActive}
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
          cloudSeatsAllowed={cloudSeatsAllowed}
          purchasedSeats={purchasedSeats}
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

      {/* Remote Sync Strip (strict 简洁 ⊂ 专业 superset parity; ZERO DOM when not allowed) */}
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

      {/* Cloud Seats Entry Strip (ZERO DOM when not allowed) */}
      <LauncherCloudSeatsCard
        cloudSeats={cloudSeats}
        busyCloudSeatKey={busyCloudSeatKey}
        onOpenCloudSeats={onOpenCloudSeats}
        onLaunchCloudSeat={onLaunchCloudSeat}
      />

      {/* Section 2: Three Equal-Tier Capability Entry Cards */}
      <section className="tako-pro-only grid grid-cols-1 min-[640px]:grid-cols-3 gap-[var(--density-section-gap)] min-w-0">
        <LauncherCoreCapabilityCards
          mcp={dashboard?.state.mcp ?? null}
          mcpEnabledCount={mcpEnabledCount}
          mcpTotalCount={mcpTotalCount}
          edgeOneStatus={edgeOneStatus}
          edgeOneSites={edgeOneSites}
          onOpenMcpDetail={onOpenMcpDetail}
          onOpenWebPage={onOpenWebPage}
        />

        {/* Card 3: Universal Extensions Hub (preserves exact home_extension_contract_ok contract) */}
        <article
          data-testid="ext-hub-home-section"
          className="tako-pro-only tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-2.5 min-w-0 transition-colors"
        >
          <div className="flex items-center justify-between gap-2 min-w-0">
            <div className="flex items-center gap-2 min-w-0">
              <span className="h-7 w-7 rounded-[8px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
                <LayoutGrid className="h-3.5 w-3.5" strokeWidth={1.9} />
              </span>
              <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                通用扩展中心
              </h2>
            </div>
            {extSkillsUpdatable > 0 && (
              <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)] shrink-0 tabular-nums">
                {extSkillsUpdatable} 可更新
              </span>
            )}
          </div>

          <div className="min-w-0">
            <div className="text-[12px] font-semibold text-[var(--text-primary)] tabular-nums">
              共 {extTotalCount} 项扩展
            </div>
            <div className="grid grid-cols-2 min-[760px]:flex min-[760px]:items-center min-[760px]:justify-between gap-x-1.5 gap-y-1 mt-1 text-[11px] text-[var(--text-secondary)] tabular-nums">
              {(
                [
                  { id: "mcp", label: "MCP", count: extMcpCount, updatable: 0 },
                  {
                    id: "skills",
                    label: "Skills",
                    count: extSkillsCount,
                    updatable: extSkillsUpdatable,
                  },
                  { id: "plugins", label: "插件", count: extPluginsCount, updatable: 0 },
                  { id: "prompts", label: "预设", count: extPromptsCount, updatable: 0 },
                ] as const
              ).map((item) => {
                const detailText =
                  item.updatable > 0
                    ? `${item.count} 项 · ${item.updatable} 可更新`
                    : `${item.count} 项`;
                return (
                  <button
                    key={item.id}
                    type="button"
                    data-testid={`open-ext-hub-${item.id}`}
                    onClick={() => onOpenExtensions(item.id)}
                    title={`${item.label}：${detailText}`}
                    className="relative inline-flex items-center gap-1 text-left min-[760px]:justify-center whitespace-nowrap rounded-[5px] px-1 py-0.5 -mx-1 hover:bg-[var(--bg-subtle)] hover:text-[var(--accent)] transition cursor-pointer"
                  >
                    <span aria-hidden="true">
                      {item.label} {item.count}
                    </span>
                    {item.updatable > 0 && (
                      <span
                        aria-hidden="true"
                        className="h-1.5 w-1.5 rounded-full bg-[var(--success)] shrink-0"
                      />
                    )}
                    <span className="sr-only">
                      {item.label} {detailText}
                    </span>
                  </button>
                );
              })}
            </div>
          </div>

          <div className="mt-auto pt-1">
            <button
              type="button"
              data-testid="open-ext-hub"
              onClick={() => onOpenExtensions()}
              className="w-full h-[29px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center justify-center gap-1 transition cursor-pointer"
            >
              <span>打开扩展中心 →</span>
            </button>
          </div>
        </article>
      </section>

      {/* Section 3: Compact Bottom Usage & Invite Strip */}
      <LauncherGrowthStrip
        dashboard={dashboard}
        growthSummary={growthSummary}
        onOpenGrowth={onOpenGrowth}
        onNotify={onNotify}
      />

      {/* Option A Simple View Footer: Calm status + lightweight entry into Full View */}
      {onExpandFullView && (
        <div className="tako-simple-hint flex items-center justify-between gap-2 px-1 pt-1 text-[11.5px] text-[var(--text-muted)]">
          <span className="inline-flex items-center gap-1.5">
            <span className="h-1.5 w-1.5 rounded-full bg-[var(--success)] shrink-0" />
            <span>
              {cloudSeats?.mySummary?.totalSeats
                ? `${cloudSeats.mySummary.totalSeats}x 云端坐席已就绪`
                : dashboard?.localGatewayHealthy
                  ? "本地加速网关已就绪"
                  : "点右侧按钮即可直接打开软件"}
            </span>
          </span>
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
