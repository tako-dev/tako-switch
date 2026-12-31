import { useCallback, useEffect, useMemo, useState } from "react";
import {
  api,
  type AppId,
  type AppMode,
  type AppSnapshot,
  type AppUpdateStatus,
  type CodexLoginProbe,
  type DashboardPayload,
  type SettingsPatch,
  type UiMode,
} from "../../lib/api";
import { resolveSimpleLaunchTargetMode } from "../../lib/install-progress";
import { planLedgerApi } from "../../lib/planLedgerApi";
import {
  APP_DISPLAY_NAMES,
  extractCliToolId,
  isCliDetailRoute,
  type NavRoute,
} from "../../components/UiPrimitives";
import { isBrowserPreview } from "../browserPreviewData";
import { NON_CLIENT_ROUTES, type LoadDashboardFn, type SetDashboard } from "./types";
import { useClientInstallAndSync } from "./useClientInstallAndSync";

interface UseClientsAndModesParams {
  activeRoute: NavRoute;
  setActiveRoute: (route: NavRoute) => void;
  dashboard: DashboardPayload | null;
  setDashboard: SetDashboard;
  updatesMap: Partial<Record<AppId, AppUpdateStatus>>;
  needsRestart: Partial<Record<AppId, boolean>>;
  setNeedsRestart: React.Dispatch<React.SetStateAction<Partial<Record<AppId, boolean>>>>;
  loadDashboard: LoadDashboardFn;
  loadIdePlugins: () => Promise<unknown>;
  loadCliTools: () => Promise<unknown>;
  runUpdateChecks: (silent?: boolean) => Promise<void>;
  lastCheckTsRef: React.MutableRefObject<number>;
  refreshRemoteHubAccess: (forceRefresh?: boolean, loggedInOverride?: boolean) => Promise<void>;
  handleOAuthLogin: () => Promise<void>;
  handleSaveLayoutPatch: (patch: SettingsPatch, note?: string) => void;
  mainScrollRef: React.MutableRefObject<HTMLElement | null>;
  setModelModalApp: (app: AppId | null) => void;
  showTransientNote: (msg: string) => void;
  setErrorMsg: (msg: string | null) => void;
}

export function useClientsAndModes({
  activeRoute,
  setActiveRoute,
  dashboard,
  setDashboard,
  updatesMap,
  needsRestart,
  setNeedsRestart,
  loadDashboard,
  loadIdePlugins,
  loadCliTools,
  runUpdateChecks,
  lastCheckTsRef,
  refreshRemoteHubAccess,
  handleOAuthLogin,
  handleSaveLayoutPatch,
  mainScrollRef,
  setModelModalApp,
  showTransientNote,
  setErrorMsg,
}: UseClientsAndModesParams) {
  const installSync = useClientInstallAndSync({
    dashboard,
    setDashboard,
    updatesMap,
    setNeedsRestart,
    loadDashboard,
    runUpdateChecks,
    lastCheckTsRef,
    showTransientNote,
    setErrorMsg,
  });

  const [codexAuth, setCodexAuth] = useState<CodexLoginProbe | null>(null);
  const [codexAuthLoading, setCodexAuthLoading] = useState(false);
  const [codexSwitchError, setCodexSwitchError] = useState<string | null>(null);
  const [agyRecoveryStart, setAgyRecoveryStart] = useState<number | null>(null);
  const [fixingGateway, setFixingGateway] = useState(false);
  const [savingSettings, setSavingSettings] = useState(false);
  const [showModeGuide, setShowModeGuide] = useState(false);
  const [dismissedInitialGuide, setDismissedInitialGuide] = useState(false);

  const uiMode: UiMode = dashboard?.state.uiMode ?? "simple";

  const refreshCodexAuth = useCallback(async () => {
    setCodexAuthLoading(true);
    try {
      setCodexAuth(await api.codexLoginProbe());
    } catch {
      setCodexAuth(null);
    } finally {
      setCodexAuthLoading(false);
    }
  }, []);

  useEffect(() => {
    if (activeRoute !== "codex" || isBrowserPreview()) return;
    void refreshCodexAuth();
  }, [activeRoute, refreshCodexAuth]);

  const hiddenAppsSet = useMemo(() => {
    const raw = dashboard?.state.hiddenApps ?? [];
    const set = new Set<AppId>(raw);
    if (dashboard && dashboard.apps.length > 0 && dashboard.apps.every((a) => set.has(a.id))) {
      return new Set<AppId>();
    }
    return set;
  }, [dashboard]);

  const updatableApps = useMemo(() => {
    if (!dashboard) return [];
    return dashboard.apps.filter(
      (app) => !hiddenAppsSet.has(app.id) && Boolean(updatesMap[app.id]?.hasUpdate),
    );
  }, [dashboard, hiddenAppsSet, updatesMap]);

  useEffect(() => {
    if (
      !NON_CLIENT_ROUTES.has(activeRoute) &&
      !isCliDetailRoute(activeRoute) &&
      hiddenAppsSet.has(activeRoute as AppId)
    ) {
      setActiveRoute("overview");
    }
  }, [activeRoute, hiddenAppsSet, setActiveRoute]);

  const handleEnsureGateway = async () => {
    if (fixingGateway) return;
    setFixingGateway(true);
    try {
      const ok = await api.ensureLocalGateway();
      await Promise.all([loadDashboard(false), loadIdePlugins(), loadCliTools()]);
      if (ok) showTransientNote("本地统一网关已就绪");
      else setErrorMsg("本地统一网关未能启动，请检查本地端口是否被其他程序占用");
    } catch (err) {
      setErrorMsg(`拉起本地网关失败：${String(err)}`);
    } finally {
      setFixingGateway(false);
    }
  };

  const handleSetMode = async (app: AppSnapshot, mode: AppMode): Promise<boolean> => {
    const pendingAutoTako =
      Boolean(dashboard?.account.loggedIn) &&
      app.mode === "official" &&
      !(dashboard?.state.explicitOfficialApps ?? []).includes(app.id);
    if ((app.mode === mode && !pendingAutoTako) || installSync.busyAppsRef.current[app.id]) {
      return true;
    }
    installSync.setAppBusy(app.id, true);
    setErrorMsg(null);
    if (app.id === "codex") setCodexSwitchError(null);
    try {
      const updated = await api.setAppMode(app.id, mode, false);
      const gwOk =
        app.id !== "dsh-tako" && updated.mode === "tako"
          ? await api.ensureLocalGateway().catch(() => true)
          : undefined;
      setDashboard((prev) => {
        if (!prev) return prev;
        const prevExplicit = prev.state.explicitOfficialApps ?? [];
        const nextExplicit =
          mode === "official"
            ? Array.from(new Set([...prevExplicit, app.id]))
            : prevExplicit.filter((id) => id !== app.id);
        return {
          ...prev,
          localGatewayHealthy: gwOk ?? prev.localGatewayHealthy,
          state: { ...prev.state, explicitOfficialApps: nextExplicit },
          apps: prev.apps.map((item) => (item.id === app.id ? updated : item)),
        };
      });
      if (app.id === "codex" || app.id === "antigravity") void loadIdePlugins();
      if (mode === "official" && pendingAutoTako) {
        showTransientNote(`${APP_DISPLAY_NAMES[app.id]} 已固定为官方模式`);
      } else if (updated.running) {
        setNeedsRestart((prev) => ({ ...prev, [app.id]: true }));
        showTransientNote(`${APP_DISPLAY_NAMES[app.id]} 已切换模式，重启应用后生效`);
      } else {
        showTransientNote(`${APP_DISPLAY_NAMES[app.id]} 模式已切换`);
      }
      return true;
    } catch (err) {
      const message = String(err);
      if (app.id === "codex") {
        setCodexSwitchError(message);
        if (activeRoute !== "codex") setErrorMsg(message);
      } else {
        setErrorMsg(message);
      }
      return false;
    } finally {
      installSync.setAppBusy(app.id, false);
    }
  };

  const handleRecoverCodexAuth = async () => {
    if (installSync.busyAppsRef.current.codex) return;
    installSync.setAppBusy("codex", true);
    setCodexSwitchError(null);
    try {
      const updated = await api.codexRecoverOfficialAuth();
      setDashboard((prev) =>
        prev
          ? { ...prev, apps: prev.apps.map((item) => (item.id === "codex" ? updated : item)) }
          : prev,
      );
      setNeedsRestart((prev) => ({ ...prev, codex: true }));
      await refreshCodexAuth();
      showTransientNote("已找回官方账号，并切到融合模式");
    } catch (err) {
      setCodexSwitchError(String(err));
    } finally {
      installSync.setAppBusy("codex", false);
    }
  };

  const handleCloseApp = async (appId: AppId) => {
    if (installSync.busyAppsRef.current[appId]) return;
    installSync.setAppBusy(appId, true);
    setErrorMsg(null);
    try {
      const updated = await api.closeApp(appId);
      setNeedsRestart((prev) => ({ ...prev, [appId]: false }));
      setDashboard((prev) =>
        prev ? { ...prev, apps: prev.apps.map((item) => (item.id === appId ? updated : item)) } : prev,
      );
      showTransientNote(`${APP_DISPLAY_NAMES[appId]} 已关闭`);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      installSync.setAppBusy(appId, false);
    }
  };

  const handleRestartApp = async (appId: AppId) => {
    if (installSync.busyAppsRef.current[appId]) return;
    installSync.setAppBusy(appId, true);
    setErrorMsg(null);
    const prevMode = dashboard?.apps.find((a) => a.id === appId)?.mode;
    try {
      const updated = await api.restartApp(appId);
      setNeedsRestart((prev) => ({ ...prev, [appId]: false }));
      setDashboard((prev) =>
        prev ? { ...prev, apps: prev.apps.map((item) => (item.id === appId ? updated : item)) } : prev,
      );
      showTransientNote(
        prevMode === "official" && updated.mode === "tako"
          ? `已自动切至 Tako 模式并重启 ${APP_DISPLAY_NAMES[appId]}`
          : `${APP_DISPLAY_NAMES[appId]} 已重启`,
      );
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      installSync.setAppBusy(appId, false);
    }
  };

  const handleLaunchApp = async (appId: AppId, recoverAgySince?: number) => {
    if (installSync.busyAppsRef.current[appId]) return;
    installSync.setAppBusy(appId, true);
    setErrorMsg(null);
    const prevMode = dashboard?.apps.find((a) => a.id === appId)?.mode;
    try {
      const updated = await api.launchApp(appId, recoverAgySince);
      setNeedsRestart((prev) => ({ ...prev, [appId]: false }));
      setDashboard((prev) =>
        prev ? { ...prev, apps: prev.apps.map((item) => (item.id === appId ? updated : item)) } : prev,
      );
      if (prevMode === "official" && updated.mode === "tako") {
        showTransientNote(`已自动切至 Tako 模式并启动 ${APP_DISPLAY_NAMES[appId]}`);
      }
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      installSync.setAppBusy(appId, false);
    }
  };

  const handleRediagnose = async (appId: AppId) => {
    try {
      const result = await api.diagnoseApp(appId);
      setDashboard((prev) =>
        prev
          ? {
              ...prev,
              apps: prev.apps.map((item) =>
                item.id === appId ? { ...item, diagnostic: result } : item,
              ),
            }
          : prev,
      );
      showTransientNote(`${APP_DISPLAY_NAMES[appId]} 诊断已完成`);
    } catch (err) {
      setErrorMsg(String(err));
    }
  };

  const handleSaveSettingsPatch = async (patch: SettingsPatch, note?: string) => {
    const contextPatch =
      "maxContextWindow" in patch || "seriesOverrides" in patch || "modelOverrides" in patch;
    if (!dashboard || savingSettings) {
      if (contextPatch) throw new Error("设置正在同步，请稍后重试");
      return;
    }
    setSavingSettings(true);
    setErrorMsg(null);
    try {
      const { contextSync, ...saved } = await api.saveSettings(patch);
      setDashboard((prev) => (prev ? { ...prev, state: saved } : prev));
      const networkChanged =
        patch.proxyMode !== undefined ||
        patch.bypassSystemProxy !== undefined ||
        patch.baseUrl !== undefined;
      if (networkChanged && dashboard.account.loggedIn) void refreshRemoteHubAccess(true, true);
      const isRunning = (id: AppId) => Boolean(dashboard.apps.find((a) => a.id === id)?.running);
      if (contextSync?.codexUpdated && isRunning("codex")) {
        setNeedsRestart((prev) => ({ ...prev, codex: true }));
      }
      if (patch.workbuddyDefaultModel !== undefined && isRunning("workbuddy")) {
        setNeedsRestart((prev) => ({ ...prev, workbuddy: true }));
      }
      if (patch.claudeWorkspaceMode !== undefined && isRunning("claude")) {
        setNeedsRestart((prev) => ({ ...prev, claude: true }));
      }
      if (note && !Object.keys(contextSync?.failures ?? {}).length) showTransientNote(note);
      return contextSync;
    } catch (err) {
      setErrorMsg(`保存设置失败：${String(err)}`);
      if (contextPatch) throw err;
    } finally {
      setSavingSettings(false);
    }
  };

  const handleChangeUiMode = useCallback(
    (nextMode: UiMode, note?: string) => {
      setShowModeGuide(false);
      setDismissedInitialGuide(true);
      if (
        nextMode === "simple" &&
        (activeRoute === "plans" || activeRoute === "usage" || activeRoute === "modules")
      ) {
        setActiveRoute("overview");
      }
      if (mainScrollRef.current) mainScrollRef.current.scrollTop = 0;
      handleSaveLayoutPatch(
        {
          uiMode: nextMode,
          uiModeSelected: true,
          ...(nextMode === "simple" ? { homeEntryView: "desktop" as const } : {}),
        },
        note,
      );
    },
    [activeRoute, handleSaveLayoutPatch, mainScrollRef, setActiveRoute],
  );

  const handleDismissModeGuide = useCallback(() => {
    setShowModeGuide(false);
    setDismissedInitialGuide(true);
    if (dashboard && dashboard.state.uiModeSelected === false) {
      handleSaveLayoutPatch({ uiModeSelected: true });
    }
  }, [dashboard, handleSaveLayoutPatch]);

  const handleOverviewLaunchApp = async (appId: AppId) => {
    if (!dashboard) return;
    if (uiMode !== "simple") {
      await handleLaunchApp(appId);
      return;
    }
    const app = dashboard.apps.find((a) => a.id === appId);
    if (!app) return;
    if (!dashboard.account.loggedIn) {
      const reg = await planLedgerApi.getPlanRegistry().catch(() => null);
      const boundPlanId = reg ? (reg.clientBindings?.[app.id] ?? reg.defaultPlanId) : null;
      const resolvedPlan =
        reg?.plans.find((p) => p.id === boundPlanId && p.enabled) ??
        reg?.plans.find((p) => p.id === reg.defaultPlanId && p.enabled);
      const hasThirdPartyPlan = resolvedPlan?.kind === "third_party_token_plan";
      if (!hasThirdPartyPlan) {
        await handleOAuthLogin();
        return;
      }
    }
    if (!app.install.installed) {
      installSync.requestInstallOrUpgrade(appId);
      return;
    }
    const targetMode = resolveSimpleLaunchTargetMode(appId, app.mode, app.running);
    if (targetMode) {
      const ok = await handleSetMode(app, targetMode);
      if (!ok) return;
    } else if (appId === "antigravity" && app.mode === "tako") {
      try {
        const started = await api.antigravityRecoveryStart();
        if (started != null) {
          setAgyRecoveryStart(started);
          return;
        }
      } catch (err) {
        setErrorMsg(String(err));
        return;
      }
    }
    await handleLaunchApp(appId);
  };

  const handleModelSaved = useCallback(
    (savedAppId: AppId, nextState: DashboardPayload["state"], restarted: boolean, closeModal = false) => {
      const wasRunning = Boolean(dashboard?.apps.find((a) => a.id === savedAppId)?.running);
      setDashboard((prev) =>
        prev
          ? {
              ...prev,
              state: nextState,
              apps: restarted
                ? prev.apps.map((a) => (a.id === savedAppId ? { ...a, running: true } : a))
                : prev.apps,
            }
          : prev,
      );
      if (closeModal) setModelModalApp(null);
      if (restarted) {
        setNeedsRestart((prev) => ({ ...prev, [savedAppId]: false }));
        void loadDashboard(false);
        showTransientNote(`${APP_DISPLAY_NAMES[savedAppId]} 模型列表已保存并重启生效`);
      } else if (wasRunning) {
        setNeedsRestart((prev) => ({ ...prev, [savedAppId]: true }));
        showTransientNote(`${APP_DISPLAY_NAMES[savedAppId]} 模型设置已保存，重启应用后生效`);
      } else {
        showTransientNote(`${APP_DISPLAY_NAMES[savedAppId]} 模型设置已保存`);
      }
    },
    [dashboard?.apps, loadDashboard, setDashboard, setModelModalApp, setNeedsRestart, showTransientNote],
  );

  const shouldShowModeGuide =
    showModeGuide ||
    (Boolean(dashboard) && dashboard?.state.uiModeSelected === false && !dismissedInitialGuide);

  const selectedCliToolId = extractCliToolId(activeRoute);
  const selectedClientApp = useMemo(() => {
    if (!dashboard || NON_CLIENT_ROUTES.has(activeRoute) || isCliDetailRoute(activeRoute)) {
      return null;
    }
    return dashboard.apps.find((a) => a.id === activeRoute) ?? null;
  }, [dashboard, activeRoute]);

  return {
    ...installSync,
    needsRestart,
    codexAuth,
    setCodexAuth,
    codexAuthLoading,
    setCodexAuthLoading,
    codexSwitchError,
    setCodexSwitchError,
    agyRecoveryStart,
    setAgyRecoveryStart,
    fixingGateway,
    savingSettings,
    showModeGuide,
    setShowModeGuide,
    shouldShowModeGuide,
    uiMode,
    updatableApps,
    selectedCliToolId,
    selectedClientApp,
    handleEnsureGateway,
    handleSetMode,
    handleRecoverCodexAuth,
    handleCloseApp,
    handleRestartApp,
    handleLaunchApp,
    handleOverviewLaunchApp,
    handleRediagnose,
    handleSaveSettingsPatch,
    handleChangeUiMode,
    handleDismissModeGuide,
    handleModelSaved,
  };
}
