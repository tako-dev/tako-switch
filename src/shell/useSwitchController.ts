import { useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  api,
  type AccountStatus,
  type AppId,
  type AppUpdateStatus,
  type DashboardPayload,
  type UiMode,
} from "../lib/api";
import type { NavRoute } from "../components/UiPrimitives";
import type { HostSdkContextValue } from "../sdk/hostSdk";
import { clearCachedRemoteState } from "../lib/remoteApi";
import { isBrowserPreview } from "./browserPreviewData";
import { useAccountAndAuth } from "./controller/useAccountAndAuth";
import { useAppearanceAndShell } from "./controller/useAppearanceAndShell";
import { useCliAndIdeController } from "./controller/useCliAndIdeController";
import { useClientsAndModes } from "./controller/useClientsAndModes";
import { useCloudSeatsAndRemote } from "./controller/useCloudSeatsAndRemote";
import {
  useDashboardLoader,
  type PreviewHydrationHandlers,
} from "./controller/useDashboardLoader";
import { useUiPatchController } from "./controller/useUiPatchController";
import { useUpdatesAndAnnouncements } from "./controller/useUpdatesAndAnnouncements";

export type {
  SelfUpdateInfo,
  SelfUpdateProgress,
  SelfUpdateStatus,
} from "./controller/types";

export function useSwitchController() {
  const [activeRoute, setActiveRoute] = useState<NavRoute>("overview");
  const [dashboard, setDashboard] = useState<DashboardPayload | null>(null);
  const [updatesMap, setUpdatesMap] = useState<Partial<Record<AppId, AppUpdateStatus>>>({});
  const [needsRestart, setNeedsRestart] = useState<Partial<Record<AppId, boolean>>>({});
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);

  const initialAutoCheckDone = useRef(false);
  const initialChinesePromptCheckedRef = useRef(false);
  const previewHandlersRef = useRef<PreviewHydrationHandlers | null>(null);
  const blockingModalCheckRef = useRef<() => boolean>(() => false);

  const uiMode: UiMode = dashboard?.state.uiMode ?? "simple";

  const shell = useAppearanceAndShell({
    activeRoute,
    setActiveRoute,
    dashboard,
    setDashboard,
    uiMode,
    hasBlockingModal: () => blockingModalCheckRef.current(),
  });

  const loadDashboard = useDashboardLoader({
    setDashboard,
    setUpdatesMap,
    setNeedsRestart,
    setActiveRoute,
    setLoading,
    setErrorMsg: shell.setErrorMsg,
    previewHandlersRef,
  });

  const cloudRemote = useCloudSeatsAndRemote({
    activeRoute,
    setActiveRoute,
    navigate: shell.navigate,
    dashboard,
    setDashboard,
    showTransientNote: shell.showTransientNote,
    setErrorMsg: shell.setErrorMsg,
  });

  const cliIde = useCliAndIdeController({
    dashboard,
    loadDashboard,
    handleSaveLayoutPatch: shell.handleSaveLayoutPatch,
    navigate: shell.navigate,
    showTransientNote: shell.showTransientNote,
    setErrorMsg: shell.setErrorMsg,
  });

  const updates = useUpdatesAndAnnouncements({
    dashboard,
    setDashboard,
    setUpdatesMap,
    showTransientNote: shell.showTransientNote,
    setErrorMsg: shell.setErrorMsg,
    setModelSquareTarget: shell.setModelSquareTarget,
    setModelModalApp: shell.setModelModalApp,
  });

  const account = useAccountAndAuth({
    dashboard,
    setDashboard,
    loadDashboard,
    remoteAccountIdentity: cloudRemote.remoteAccountIdentity,
    refreshRemoteHubAccess: cloudRemote.refreshRemoteHubAccess,
    clearCloudSeatsAndRemote: cloudRemote.clearCloudSeatsAndRemote,
    showTransientNote: shell.showTransientNote,
    setErrorMsg: shell.setErrorMsg,
    setLoginFallbackUrl: shell.setLoginFallbackUrl,
    setLoginLinkCopied: shell.setLoginLinkCopied,
  });

  const clients = useClientsAndModes({
    activeRoute,
    setActiveRoute,
    dashboard,
    setDashboard,
    updatesMap,
    needsRestart,
    setNeedsRestart,
    loadDashboard,
    loadIdePlugins: cliIde.loadIdePlugins,
    loadCliTools: cliIde.loadCliTools,
    runUpdateChecks: updates.runUpdateChecks,
    lastCheckTsRef: updates.lastCheckTsRef,
    refreshRemoteHubAccess: cloudRemote.refreshRemoteHubAccess,
    handleOAuthLogin: account.handleOAuthLogin,
    handleSaveLayoutPatch: shell.handleSaveLayoutPatch,
    mainScrollRef: shell.mainScrollRef,
    setModelModalApp: shell.setModelModalApp,
    showTransientNote: shell.showTransientNote,
    setErrorMsg: shell.setErrorMsg,
  });

  const uiPatch = useUiPatchController({
    dashboard,
    setDashboard,
    loadDashboard,
    busyAppsRef: clients.busyAppsRef,
    anyAppBusy: clients.anyAppBusy,
    setAppBusy: clients.setAppBusy,
    setNeedsRestart,
    showTransientNote: shell.showTransientNote,
    setErrorMsg: shell.setErrorMsg,
  });

  previewHandlersRef.current = {
    setCloudSeats: cloudRemote.setCloudSeats,
    setCodexAuth: clients.setCodexAuth,
    setCodexAuthLoading: clients.setCodexAuthLoading,
    setCodexSwitchError: clients.setCodexSwitchError,
  };
  blockingModalCheckRef.current = () =>
    account.showKeyModal || account.showRegisterModal || uiPatch.permissionPrompts.length > 0;

  useEffect(() => {
    let disposed = false;
    void cliIde.loadIdePlugins();
    void cliIde.loadCliTools();
    void loadDashboard(false).then((data) => {
      if (disposed || !data) return;
      if (data.account.loggedIn) void loadDashboard(true);
      if (!initialChinesePromptCheckedRef.current) {
        initialChinesePromptCheckedRef.current = true;
        const unpatchedIds = data.apps
          .filter((a) => {
            if (!a.install.installed || a.id === "dsh-tako") return false;
            if (a.id === "claude" || a.id === "antigravity") {
              return a.uiPatch.status === "unpatched";
            }
            return a.id === "codex" && !a.chineseConfigured;
          })
          .map((a) => a.id);
        if (unpatchedIds.length > 0) uiPatch.setUnpatchedPromptApps(unpatchedIds);
      }
      if (data.state.autoCheckUpdates && !initialAutoCheckDone.current) {
        initialAutoCheckDone.current = true;
        void updates.runUpdateChecks(true);
      }
    });

    const unlistenStatePromise = listen("state-changed", () => {
      void loadDashboard(false);
      void cliIde.loadIdePlugins();
    });
    const unlistenAccountPromise = listen<AccountStatus>("account-updated", (event) => {
      setDashboard((prev) => (prev ? { ...prev, account: event.payload } : prev));
    });

    return () => {
      disposed = true;
      void unlistenStatePromise.then((fn) => fn());
      void unlistenAccountPromise.then((fn) => fn());
    };
  }, [
    cliIde.loadCliTools,
    cliIde.loadIdePlugins,
    loadDashboard,
    uiPatch.setUnpatchedPromptApps,
    updates.runUpdateChecks,
  ]);

  const handleRefresh = async () => {
    setRefreshing(true);
    const tasks: Promise<unknown>[] = [
      loadDashboard(true),
      cliIde.loadIdePlugins(),
      cliIde.loadCliTools(),
      updates.runUpdateChecks(false),
    ];
    if (activeRoute === "growth") account.setGrowthRefreshNonce((n) => n + 1);
    else if (dashboard?.account.loggedIn) tasks.push(account.refreshGrowthSummary());
    if (dashboard?.account.loggedIn) {
      tasks.push(cloudRemote.refreshCloudSeats());
      tasks.push(cloudRemote.refreshRemoteHubAccess(true, true));
    } else {
      cloudRemote.remoteHubSeqRef.current += 1;
      clearCachedRemoteState();
      cloudRemote.setRemoteHubAllowed(false);
    }
    await Promise.all(tasks);
    setRefreshing(false);
    shell.showTransientNote("状态与版本信息已刷新");
  };

  const hasPendingUpdates =
    updates.selfUpdateStatus === "available" || clients.updatableApps.length > 0;

  const hostSdkValue = useMemo<Omit<HostSdkContextValue, "sdkVersion">>(
    () => ({
      uiMode,
      loggedIn: Boolean(dashboard?.account.loggedIn),
      notify: shell.showTransientNote,
      openExternalUrl: (url: string) => {
        if (isBrowserPreview()) {
          window.open(url, "_blank", "noopener,noreferrer");
          return;
        }
        void api.openUrl(url).catch((err) => shell.setErrorMsg(String(err)));
      },
      navigateToRoute: (route: string) => shell.navigate(route as NavRoute),
      openDoctorDrawer: shell.openDoctorDrawer,
    }),
    [
      uiMode,
      dashboard?.account.loggedIn,
      shell.showTransientNote,
      shell.setErrorMsg,
      shell.navigate,
      shell.openDoctorDrawer,
    ],
  );

  return {
    activeRoute,
    setActiveRoute,
    dashboard,
    setDashboard,
    updatesMap,
    loading,
    refreshing,
    hasPendingUpdates,
    hostSdkValue,
    loadDashboard,
    handleRefresh,
    ...shell,
    ...cloudRemote,
    ...cliIde,
    ...updates,
    ...account,
    ...clients,
    ...uiPatch,
  };
}

export type SwitchController = ReturnType<typeof useSwitchController>;
