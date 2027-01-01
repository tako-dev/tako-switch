import { Suspense } from "react";
import { api, type AppId } from "../lib/api";
import { ClientSettingsPanel } from "../components/ClientSettingsPanel";
import { OverviewPanel } from "../components/OverviewPanel";
import { APP_DISPLAY_NAMES, type NavRoute } from "../components/UiPrimitives";
import { HostSdkProvider } from "../sdk/hostSdk";
import { isBrowserPreview } from "./browserPreviewData";
import {
  CliToolDetailPanel,
  CloudSeatsPanel,
  ExtensionsHubPanel,
  GeneralSettingsPanel,
  GrowthPanel,
  IdePluginsPanel,
  McpCenterPanel,
  ModelPickerModal,
  ModulesBoxPanel,
  PlansAndLedgerPanel,
  RemoteSyncPanel,
  UsageLedgerView,
  WebPagePanel,
} from "./lazyPanels";
import type { SwitchController } from "./useSwitchController";

function RoutePanelFallback() {
  return (
    <div
      aria-busy="true"
      className="w-full flex-1 min-h-[240px] bg-[var(--bg-app,var(--bg-canvas))] px-[var(--density-page-px)] py-6 flex items-start justify-center"
    >
      <div className="w-full max-w-[var(--density-page-max-w)] flex flex-col gap-3 opacity-55">
        <div className="h-7 w-44 rounded-[8px] bg-[var(--bg-subtle)]" />
        <div className="h-28 w-full rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)]/60" />
        <span className="sr-only text-[var(--text-muted)]">加载中…</span>
      </div>
    </div>
  );
}

const KNOWN_PACK_ROUTES = new Set<string>([
  "plans", "usage", "modules", "general", "remote", "mcp", "webpage",
  "extensions", "growth", "ide-plugins", "model-square", "cloud-seats",
]);

export function RouteViewport({ ctrl }: { ctrl: SwitchController }) {
  const { activeRoute, dashboard } = ctrl;

  if (activeRoute === "overview") {
    return (
      <OverviewPanel
        uiMode={ctrl.uiMode}
        onExpandFullView={() => ctrl.handleChangeUiMode("developer")}
        dashboard={dashboard}
        loading={ctrl.loading}
        onOAuthLogin={() => void ctrl.handleOAuthLogin()}
        updatesMap={ctrl.updatesMap}
        installProgress={ctrl.installProgress}
        needsRestart={ctrl.needsRestart}
        busyApps={ctrl.busyApps}
        cancellingApps={ctrl.cancellingApps}
        togglingChineseUi={ctrl.togglingChineseUi}
        uiPatchProgress={ctrl.uiPatchProgress}
        savingMcp={ctrl.savingMcp}
        mcpEnabledCount={ctrl.mcpEnabledCount}
        mcpTotalCount={5}
        selfUpdateSummary={{
          status: ctrl.selfUpdateStatus,
          version: ctrl.selfUpdate?.version,
          source: ctrl.selfUpdate?.source,
          percent: ctrl.selfUpdateProgress?.percent,
        }}
        onNavigate={ctrl.navigate}
        onOpenMcpDetail={(tab) => { ctrl.setMcpInitialTab(tab ?? null); ctrl.setActiveRoute("mcp"); }}
        edgeOneStatus={ctrl.edgeOneStatus}
        edgeOneSites={ctrl.edgeOneSites}
        onOpenWebPage={(autoDeploy = false) => { ctrl.setWebPageAutoDeploy(Boolean(autoDeploy)); ctrl.navigate("webpage"); }}
        extensionsSummary={ctrl.extensionsSummary}
        onOpenExtensions={(tab) => { if (tab) ctrl.setExtensionTab(tab); ctrl.setActiveRoute("extensions"); }}
        growthSummary={ctrl.growthSummary}
        onOpenGrowth={(openPoster = false) => { ctrl.setGrowthAutoOpenPoster(Boolean(openPoster)); ctrl.navigate("growth"); }}
        onNotify={ctrl.showTransientNote}
        onSetMode={(app, mode) => void ctrl.handleSetMode(app, mode)}
        onLaunchApp={(id) => void ctrl.handleOverviewLaunchApp(id)}
        onRestartApp={(id) => void ctrl.handleRestartApp(id)}
        onCloseApp={(id) => void ctrl.handleCloseApp(id)}
        onInstallOrUpgrade={ctrl.requestInstallOrUpgrade}
        onCancelInstall={(id) => void ctrl.handleCancelAppInstall(id)}
        onToggleMainChineseUi={() => void ctrl.handleToggleMainChineseUi()}
        onToggleCoreMcp={(key) => void ctrl.handleToggleMcpTool(key)}
        onToggleWebPageMcp={(next) => void ctrl.handleToggleWebPage(next)}
        onOpenModelSquare={(targetApp) => ctrl.openModelSquarePage(targetApp ?? "dsh-tako")}
        onInstallSelfUpdate={ctrl.requestSelfUpdate}
        onOpenChangelog={() => ctrl.setShowChangelogModal(true)}
        ideSnapshot={ctrl.ideSnapshot}
        ideLoading={ctrl.ideLoading}
        busyIdeKey={ctrl.busyIdeKey}
        needsIdeRestart={ctrl.needsIdeRestart}
        onSaveLayoutPatch={ctrl.handleSaveLayoutPatch}
        onSetIdePluginMode={(e, p, m) => void ctrl.handleSetIdePluginMode(e, p, m)}
        onInstallIdePlugin={(e, p) => void ctrl.handleInstallIdePlugin(e, p)}
        onLaunchIdeEditor={(e) => void ctrl.handleLaunchIdeEditor(e)}
        onRestartIdeEditor={(e) => void ctrl.handleRestartIdeEditor(e)}
        onOpenIdePlugins={ctrl.handleOpenIdePlugins}
        cliSnapshot={ctrl.cliSnapshot}
        cliLoading={ctrl.cliLoading}
        busyCliKey={ctrl.busyCliKey}
        onOpenCliDetail={(toolId) => ctrl.navigate(`cli:${toolId}`)}
        onSetCliToolMode={(t, m) => void ctrl.handleSetCliToolMode(t, m)}
        cliUpdates={ctrl.cliUpdates}
        cliUpdatesCheckedAt={ctrl.cliUpdatesCheckedAt}
        updateAllEntries={ctrl.updateAllEntries}
        onCheckCliUpdates={() => void ctrl.handleCheckCliUpdates()}
        onUpdateAllCliTools={() => void ctrl.handleUpdateAllCliTools()}
        onInstallTakoCli={() => void ctrl.handleInstallTakoCli()}
        onInstallCliTool={(t) => void ctrl.handleInstallCliTool(t)}
        onSyncTakoCliAuth={() => void ctrl.handleSyncTakoCliAuth()}
        onLaunchCliInTerminal={(t, term, dir) => void ctrl.handleLaunchCliInTerminal(t, term, dir)}
        onRefreshCliTools={() => void ctrl.loadCliTools()}
        cloudSeats={ctrl.cloudSeats}
        busyCloudSeatKey={ctrl.busyCloudSeatKey}
        onOpenCloudSeats={() => ctrl.navigate("cloud-seats")}
        onLaunchCloudSeat={(t, code) => void ctrl.handleLaunchCloudSeat(t, code)}
        remoteHubAllowed={ctrl.remoteHubAllowed}
        remoteAccountIdentity={ctrl.remoteAccountIdentity}
        onOpenRemote={() => ctrl.navigate("remote")}
        onRemoteAccessRevoked={ctrl.handleRemoteHubAccessRevoked}
      />
    );
  }

  if (ctrl.selectedClientApp && dashboard) {
    const app = ctrl.selectedClientApp;
    const patchProg =
      ctrl.uiPatchProgress &&
      (ctrl.uiPatchProgress.scope === app.id || ctrl.uiPatchProgress.currentApp === app.id)
        ? ctrl.uiPatchProgress
        : null;
    return (
      <ClientSettingsPanel
        app={app} dashboard={dashboard} update={ctrl.updatesMap[app.id]}
        progress={ctrl.installProgress[app.id]} uiPatchProgress={patchProg}
        isBusy={Boolean(ctrl.busyApps[app.id])} cancelling={Boolean(ctrl.cancellingApps[app.id])}
        needsRestart={Boolean(ctrl.needsRestart[app.id])} savingInlineSetting={ctrl.savingSettings}
        onSetMode={(target, mode) => void ctrl.handleSetMode(target, mode)}
        onRecoverCodexAuth={() => void ctrl.handleRecoverCodexAuth()}
        codexAuth={app.id === "codex" ? ctrl.codexAuth : null}
        codexAuthLoading={app.id === "codex" && ctrl.codexAuthLoading}
        codexSwitchError={app.id === "codex" ? ctrl.codexSwitchError : null}
        onDismissCodexSwitchError={() => ctrl.setCodexSwitchError(null)}
        onLaunchApp={(id) => void ctrl.handleLaunchApp(id)} onRestartApp={(id) => void ctrl.handleRestartApp(id)}
        onCloseApp={(id) => void ctrl.handleCloseApp(id)} onInstallOrUpgrade={ctrl.requestInstallOrUpgrade}
        onCancelInstall={(id) => void ctrl.handleCancelAppInstall(id)} onRediagnose={(id) => void ctrl.handleRediagnose(id)}
        onPatchAppUi={(target) => void ctrl.handlePatchAppUi(target)} onRestoreAppUi={(target) => void ctrl.handleRestoreAppUi(target)}
        onOpenModelPicker={(id) => ctrl.openModelSquarePage(id)}
        onSaveInlineSettings={async (patch, note) => { await ctrl.handleSaveSettingsPatch(patch, note); }}
        cloudSeats={ctrl.cloudSeats} busyCloudSeatKey={ctrl.busyCloudSeatKey}
        onOpenCloudSeats={() => ctrl.navigate("cloud-seats")}
        onLaunchCloudSeat={(t, code) => void ctrl.handleLaunchCloudSeat(t, code)}
      />
    );
  }

  const isSpecialSquare =
    ctrl.modelSquareTarget.startsWith("cli:") || ctrl.modelSquareTarget === "pareto";

  return (
    <HostSdkProvider value={ctrl.hostSdkValue}>
      <Suspense fallback={<RoutePanelFallback />}>
        {activeRoute === "plans" && (
          <PlansAndLedgerPanel
            account={dashboard?.account}
            growthSummary={ctrl.growthSummary}
            cloudSeats={ctrl.cloudSeats}
            onOpenCloudSeats={() => ctrl.navigate("cloud-seats")}
            onOpenModelSquare={() => ctrl.openModelSquarePage("dsh-tako")}
            onOpenRecharge={() => {
              ctrl.setGrowthAutoOpenPoster(false);
              ctrl.navigate("growth");
            }}
            onOAuthLogin={() => void ctrl.handleOAuthLogin()}
            onOpenDoctorImport={() => ctrl.openDoctorDrawer("import-doc")}
            incomingDraft={ctrl.incomingPlanDraft}
            onConsumeIncomingDraft={ctrl.consumeIncomingPlanDraft}
            onNotify={ctrl.showTransientNote}
          />
        )}

        {activeRoute === "usage" && (
          <UsageLedgerView
            account={dashboard?.account}
            growthSummary={ctrl.growthSummary}
            cloudSeats={ctrl.cloudSeats}
            onOpenCloudSeats={
              ctrl.cloudSeats?.allowed ? () => ctrl.navigate("cloud-seats") : undefined
            }
            onNotify={ctrl.showTransientNote}
          />
        )}

        {activeRoute === "modules" && (
          <ModulesBoxPanel
            extensionsSummary={ctrl.extensionsSummary}
            mcpEnabledCount={ctrl.mcpEnabledCount}
            mcpTotalCount={5}
            chineseFullyActive={
              (dashboard?.state.preferChineseUi ?? true) &&
              !(dashboard?.apps ?? []).some(
                (a) => a.id !== "dsh-tako" && a.install.installed && !a.chineseConfigured,
              )
            }
            togglingChineseUi={ctrl.togglingChineseUi}
            onToggleMainChineseUi={() => void ctrl.handleToggleMainChineseUi()}
            onOpenMcpDetail={() => {
              ctrl.setMcpInitialTab(null);
              ctrl.setActiveRoute("mcp");
            }}
            onOpenExtensions={(tab) => {
              if (tab) ctrl.setExtensionTab(tab);
              ctrl.setActiveRoute("extensions");
            }}
            onOpenPackSurface={(surface) => ctrl.navigate(surface as NavRoute)}
            onOpenDoctorDrawer={ctrl.openDoctorDrawer}
            onNotify={ctrl.showTransientNote}
          />
        )}

        {activeRoute === "general" && (
          <GeneralSettingsPanel
            dashboard={dashboard} themePref={ctrl.themePref} onChangeTheme={ctrl.handleChangeTheme}
            uiDensity={ctrl.uiDensity} onChangeDensity={ctrl.handleChangeDensity}
            anyTakoMode={ctrl.anyTakoMode} fixingGateway={ctrl.fixingGateway} loggingIn={ctrl.loggingIn}
            switchingKeyId={ctrl.switchingKeyId} savingSettings={ctrl.savingSettings}
            checkingUpdates={ctrl.checkingUpdates} lastCheckedAt={ctrl.lastCheckedAt}
            updatableApps={ctrl.updatableApps} updatesMap={ctrl.updatesMap}
            installProgress={ctrl.installProgress} cancellingApps={ctrl.cancellingApps} busyApps={ctrl.busyApps}
            selfUpdateView={{
              status: ctrl.selfUpdateStatus, version: ctrl.selfUpdate?.version,
              source: ctrl.selfUpdate?.source, percent: ctrl.selfUpdateProgress?.percent, error: ctrl.selfUpdateError,
            }}
            mcpEnabledCount={ctrl.mcpEnabledCount} mcpTotalCount={5} remoteHubAllowed={ctrl.remoteHubAllowed}
            onEnsureGateway={() => void ctrl.handleEnsureGateway()} onOAuthLogin={() => void ctrl.handleOAuthLogin()}
            onOpenKeyModal={ctrl.handleOpenKeyModal} onSwitchKey={(id) => void ctrl.handleSwitchSavedKey(id)}
            onRemoveKey={ctrl.handleRequestRemoveSavedKey} onRenameKeyAlias={ctrl.handleRenameSavedKeyAlias}
            onLogout={() => void ctrl.handleLogout()}
            onRefreshAccount={() => { void ctrl.loadDashboard(true); void ctrl.refreshRemoteHubAccess(true); }}
            onSavePatch={ctrl.handleSaveSettingsPatch} onCheckUpdates={() => void ctrl.runUpdateChecks(false)}
            onInstallSelfUpdate={ctrl.requestSelfUpdate} onInstallOrUpgrade={ctrl.requestInstallOrUpgrade}
            onCancelInstall={(id) => void ctrl.handleCancelAppInstall(id)}
            onOpenChangelog={() => ctrl.setShowChangelogModal(true)}
            onOpenFeedback={() => ctrl.handleOpenFeedbackModal("general_settings")} onNavigate={ctrl.navigate}
          />
        )}

        {activeRoute === "remote" && ctrl.remoteHubAllowed && (
          <RemoteSyncPanel key={ctrl.remoteAccountIdentity} uiMode={ctrl.uiMode} onAccessRevoked={ctrl.handleRemoteHubAccessRevoked} />
        )}

        {activeRoute === "mcp" && (
          <McpCenterPanel
            mcp={dashboard?.state.mcp ?? null} savingMcp={ctrl.savingMcp}
            loggedIn={Boolean(dashboard?.account.loggedIn)} loggingIn={ctrl.loggingIn}
            edgeOneStatus={ctrl.edgeOneStatus} edgeOneSites={ctrl.edgeOneSites}
            initialDrawerTab={ctrl.mcpInitialTab} onConsumeInitialTab={() => ctrl.setMcpInitialTab(null)}
            onGoHome={() => ctrl.setActiveRoute("overview")} onOpenWebPage={() => ctrl.navigate("webpage")}
            onToggleCoreTool={(k) => void ctrl.handleToggleMcpTool(k)} onToggleWebPage={ctrl.handleToggleWebPage}
            onSelectConsultModel={(m) => void ctrl.handleSelectConsultModel(m)}
            onRequestLogin={() => void ctrl.handleOAuthLogin()} onNotify={ctrl.showTransientNote}
          />
        )}

        {activeRoute === "webpage" && (
          <WebPagePanel
            mcp={dashboard?.state.mcp ?? null} savingMcp={ctrl.savingMcp}
            edgeOneStatus={ctrl.edgeOneStatus} sites={ctrl.edgeOneSites}
            autoFocusDeploy={ctrl.webPageAutoDeploy} onConsumeAutoFocusDeploy={() => ctrl.setWebPageAutoDeploy(false)}
            onStatusChange={(st) => { ctrl.setEdgeOneStatus(st); void ctrl.loadDashboard(false); }}
            onSitesChange={ctrl.setEdgeOneSites} onRefreshStatus={ctrl.refreshEdgeOneStatus}
            onRefreshSites={ctrl.refreshEdgeOneSites} onToggleWebPage={ctrl.handleToggleWebPage}
            onSaveEdgeOneConfig={ctrl.handleSaveEdgeOneConfig} onNotify={ctrl.showTransientNote}
          />
        )}

        {activeRoute === "extensions" && (
          <ExtensionsHubPanel
            activeTab={ctrl.extensionTab}
            onTabChange={ctrl.changeExtensionTab}
            summary={ctrl.extensionsSummary}
            onCountChange={ctrl.handleExtensionCountChange}
            onGoSuperMcp={() => ctrl.setActiveRoute("mcp")}
            onNotify={ctrl.showTransientNote}
            onNavigationGuardChange={ctrl.onExtensionNavigationGuardChange}
          />
        )}

        {activeRoute === "growth" && (
          <GrowthPanel
            account={dashboard?.account}
            baseUrl={dashboard?.state.baseUrl}
            refreshNonce={ctrl.growthRefreshNonce}
            autoOpenPoster={ctrl.growthAutoOpenPoster}
            onAutoOpenPosterHandled={() => ctrl.setGrowthAutoOpenPoster(false)}
            loggingIn={ctrl.loggingIn}
            switchingKeyId={ctrl.switchingKeyId}
            onOAuthLogin={() => void ctrl.handleOAuthLogin()}
            onOpenKeyModal={ctrl.handleOpenKeyModal}
            onSwitchKey={(id) => void ctrl.handleSwitchSavedKey(id)}
            onGoHome={() => ctrl.navigate("overview")}
            onSummaryUpdated={ctrl.setGrowthSummary}
            onToast={ctrl.showTransientNote}
          />
        )}

        {activeRoute === "ide-plugins" && (
          <IdePluginsPanel
            dashboard={dashboard}
            snapshot={ctrl.ideSnapshot}
            loading={ctrl.ideLoading}
            busyIdeKey={ctrl.busyIdeKey}
            fixingGateway={ctrl.fixingGateway}
            needsIdeRestart={ctrl.needsIdeRestart}
            focusedPluginId={ctrl.ideFocusPluginId}
            onConsumeFocusPlugin={() => ctrl.setIdeFocusPluginId(null)}
            onRefresh={() => void ctrl.loadIdePlugins()}
            onSaveLayoutPatch={ctrl.handleSaveLayoutPatch}
            onSetIdePluginMode={(e, p, m) => void ctrl.handleSetIdePluginMode(e, p, m)}
            onBatchClaudeCodeMode={(m) => void ctrl.handleBatchClaudeCodeMode(m)}
            onInstallIdePlugin={(e, p) => void ctrl.handleInstallIdePlugin(e, p)}
            onUninstallIdePlugin={(e, p) => void ctrl.handleUninstallIdePlugin(e, p)}
            onLaunchIdeEditor={(e) => void ctrl.handleLaunchIdeEditor(e)}
            onRestartIdeEditor={(e) => void ctrl.handleRestartIdeEditor(e)}
            onRestoreEditorBackup={(e) => void ctrl.handleRestoreIdeEditorBackup(e)}
            onEnsureGateway={() => void ctrl.handleEnsureGateway()}
            onNavigate={ctrl.navigate}
            onOpenModelSquare={(targetApp) => ctrl.openModelSquarePage(targetApp)}
            onNotify={ctrl.showTransientNote}
          />
        )}

        {activeRoute === "cloud-seats" && ctrl.cloudSeats?.allowed === true && (
          <CloudSeatsPanel
            snapshot={ctrl.cloudSeats}
            loading={ctrl.cloudSeatsLoading}
            busyKey={ctrl.busyCloudSeatKey}
            onRefresh={() => void ctrl.refreshCloudSeats()}
            onLaunch={(t, code) => void ctrl.handleLaunchCloudSeat(t, code)}
            onAction={(a, code) => void ctrl.handleCloudSeatAction(a, code)}
            onOpenWebSeats={(url) => {
              if (isBrowserPreview()) { window.open(url, "_blank", "noopener,noreferrer"); return; }
              void api.openUrl(url).catch((err) => ctrl.setErrorMsg(String(err)));
            }}
            onGoCliSetup={() => ctrl.navigate("overview")}
          />
        )}

        {activeRoute === "model-square" && (
          <div className="flex-1 min-h-0 flex flex-col overflow-hidden">
            <ModelPickerModal
              appId={isSpecialSquare ? "dsh-tako" : (ctrl.modelSquareTarget as AppId)}
              target={ctrl.modelSquareTarget}
              presentation="page"
              uiMode={ctrl.uiMode}
              onSwitchToDeveloperMode={() => ctrl.handleChangeUiMode("developer", "已切换到开发者模式，已恢复完整模型目录与原自定义配置")}
              appName={isSpecialSquare ? "" : APP_DISPLAY_NAMES[ctrl.modelSquareTarget as AppId]}
              appRunning={!isSpecialSquare && Boolean(dashboard?.apps.find((a) => a.id === ctrl.modelSquareTarget)?.running)}
              loggedIn={Boolean(dashboard?.account.loggedIn)}
              apps={dashboard?.apps}
              cliSnapshot={ctrl.cliSnapshot}
              busyCliKey={ctrl.busyCliKey}
              onSelectCliModel={(t, m) => void ctrl.handleUpdateCliToolConfig(t, { model: m })}
              onLaunchCliWithModel={(t, m) => void ctrl.handleLaunchCliInTerminal(t, dashboard?.state.preferredTerminal, dashboard?.state.cliWorkDir, m)}
              onInstallCliTool={(t) => void ctrl.handleInstallCliTool(t)}
              onOpenCliDetail={(t) => ctrl.navigate(`cli:${t}`)}
              onClose={() => ctrl.navigate("overview")}
              onSaved={(id, st, restarted) => ctrl.handleModelSaved(id, st, restarted, false)}
            />
          </div>
        )}

        {ctrl.selectedCliToolId && (
          <div className="w-full px-[var(--density-page-px)] py-4">
            <CliToolDetailPanel
              toolId={ctrl.selectedCliToolId}
              snapshot={ctrl.cliSnapshot}
              loading={ctrl.cliLoading}
              loggedIn={Boolean(dashboard?.account.loggedIn)}
              busyCliKey={ctrl.busyCliKey}
              preferredTerminal={dashboard?.state.preferredTerminal}
              cliWorkDir={dashboard?.state.cliWorkDir}
              onSelectTool={(id) => ctrl.navigate(`cli:${id}`)}
              onSetMode={(t, m) => void ctrl.handleSetCliToolMode(t, m)}
              onUpdateConfig={(t, patch) => void ctrl.handleUpdateCliToolConfig(t, patch)}
              onInstallTakoCli={() => void ctrl.handleInstallTakoCli()}
              onInstallCliTool={(t) => void ctrl.handleInstallCliTool(t)}
              onSyncTakoCliAuth={() => void ctrl.handleSyncTakoCliAuth()}
              cliUpdates={ctrl.cliUpdates}
              onLaunchInTerminal={(t, term, dir, m, sec) => void ctrl.handleLaunchCliInTerminal(t, term, dir, m, sec)}
              onSelectTerminal={(id) => ctrl.handleSaveLayoutPatch({ preferredTerminal: id }, "已更新默认启动终端")}
              onChangeWorkDir={(dir) => ctrl.handleSaveLayoutPatch({ cliWorkDir: dir }, "已更新默认工作目录")}
              onRefresh={() => void ctrl.loadCliTools()}
              onNotify={ctrl.showTransientNote}
            />
          </div>
        )}

        {!KNOWN_PACK_ROUTES.has(activeRoute) && !ctrl.selectedCliToolId && (
          <div className="w-full px-5 py-12 text-center text-[13px] text-[var(--text-muted)]">
            {ctrl.loading ? "正在读取客户端状态..." : "未找到该客户端配置"}
          </div>
        )}
      </Suspense>
    </HostSdkProvider>
  );
}
