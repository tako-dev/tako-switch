import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  api,
  type AppId,
  type AppUpdateStatus,
  type DashboardPayload,
  type InstallProgressEvent,
} from "../../lib/api";
import {
  formatUnsupportedPlatformMessage,
  isExternalInstallerHandoffError,
  isTerminalInstallStage,
  shouldApplyInstallProgressEvent,
} from "../../lib/install-progress";
import { APP_DISPLAY_NAMES } from "../../components/UiPrimitives";
import {
  FOCUS_RECHECK_THRESHOLD_MS,
  SELF_UPDATE_INTERVAL_MS,
  type LoadDashboardFn,
  type SetDashboard,
} from "./types";

interface UseClientInstallAndSyncParams {
  dashboard: DashboardPayload | null;
  setDashboard: SetDashboard;
  updatesMap: Partial<Record<AppId, AppUpdateStatus>>;
  setNeedsRestart: React.Dispatch<React.SetStateAction<Partial<Record<AppId, boolean>>>>;
  loadDashboard: LoadDashboardFn;
  runUpdateChecks: (silent?: boolean) => Promise<void>;
  lastCheckTsRef: React.MutableRefObject<number>;
  showTransientNote: (msg: string) => void;
  setErrorMsg: (msg: string | null) => void;
}

export function useClientInstallAndSync({
  dashboard,
  setDashboard,
  updatesMap,
  setNeedsRestart,
  loadDashboard,
  runUpdateChecks,
  lastCheckTsRef,
  showTransientNote,
  setErrorMsg,
}: UseClientInstallAndSyncParams) {
  const [installProgress, setInstallProgress] = useState<
    Partial<Record<AppId, InstallProgressEvent>>
  >({});
  const [busyApps, setBusyApps] = useState<Partial<Record<AppId, boolean>>>({});
  const busyAppsRef = useRef<Partial<Record<AppId, boolean>>>({});
  const [cancellingApps, setCancellingApps] = useState<Partial<Record<AppId, boolean>>>({});
  const installProgressRef = useRef<Partial<Record<AppId, InstallProgressEvent>>>({});
  const installClearTimersRef = useRef<Partial<Record<AppId, number>>>({});
  const pendingExternalInstallRef = useRef<Set<AppId>>(new Set());
  const runningSyncInFlight = useRef(false);

  const anyAppBusy = useMemo(() => Object.values(busyApps).some(Boolean), [busyApps]);

  const setInstallProgressForApp = useCallback(
    (appId: AppId, next: InstallProgressEvent | null) => {
      if (next === null) {
        delete installProgressRef.current[appId];
        setInstallProgress((prev) => {
          if (!(appId in prev)) return prev;
          const copy = { ...prev };
          delete copy[appId];
          return copy;
        });
      } else {
        installProgressRef.current[appId] = next;
        setInstallProgress((prev) => ({ ...prev, [appId]: next }));
      }
    },
    [],
  );

  const clearInstallProgress = useCallback(
    (appId: AppId, delayMs = 0) => {
      const existingTimer = installClearTimersRef.current[appId];
      if (existingTimer !== undefined) {
        window.clearTimeout(existingTimer);
        delete installClearTimersRef.current[appId];
      }
      if (delayMs <= 0) {
        setInstallProgressForApp(appId, null);
        return;
      }
      installClearTimersRef.current[appId] = window.setTimeout(() => {
        delete installClearTimersRef.current[appId];
        setInstallProgressForApp(appId, null);
      }, delayMs);
    },
    [setInstallProgressForApp],
  );

  const setAppBusy = useCallback((appId: AppId, busy: boolean) => {
    if (busy) {
      busyAppsRef.current = { ...busyAppsRef.current, [appId]: true };
    } else {
      const next = { ...busyAppsRef.current };
      delete next[appId];
      busyAppsRef.current = next;
    }
    setBusyApps((prev) => {
      if (busy) return { ...prev, [appId]: true };
      const copy = { ...prev };
      delete copy[appId];
      return copy;
    });
  }, []);

  const setAppCancelling = useCallback((appId: AppId, cancelling: boolean) => {
    setCancellingApps((prev) => {
      if (cancelling) return { ...prev, [appId]: true };
      const copy = { ...prev };
      delete copy[appId];
      return copy;
    });
  }, []);

  useEffect(() => {
    const unlistenProgressPromise = listen<InstallProgressEvent>("install-progress", (event) => {
      const payload = event.payload;
      if (
        !shouldApplyInstallProgressEvent(
          installProgressRef.current[payload.appId],
          payload,
          Boolean(busyAppsRef.current[payload.appId]),
        )
      ) {
        return;
      }
      const existingTimer = installClearTimersRef.current[payload.appId];
      if (existingTimer !== undefined) {
        window.clearTimeout(existingTimer);
        delete installClearTimersRef.current[payload.appId];
      }
      setInstallProgressForApp(payload.appId, payload);
      if (isTerminalInstallStage(payload.stage)) {
        clearInstallProgress(payload.appId, payload.stage === "cancelled" ? 500 : 1200);
        void loadDashboard(false);
      }
    });
    return () => {
      for (const timerId of Object.values(installClearTimersRef.current)) {
        if (timerId !== undefined) window.clearTimeout(timerId);
      }
      installClearTimersRef.current = {};
      void unlistenProgressPromise.then((fn) => fn());
    };
  }, [clearInstallProgress, loadDashboard, setInstallProgressForApp]);

  const syncRunningStates = useCallback(async () => {
    if (runningSyncInFlight.current) return;
    runningSyncInFlight.current = true;
    try {
      const states = await api.getRunningStates();
      setDashboard((prev) => {
        if (!prev) return prev;
        let changed = false;
        const nextApps = prev.apps.map((app) => {
          const nextRunning = Boolean(states[app.id]);
          if (nextRunning !== app.running) {
            changed = true;
            return { ...app, running: nextRunning };
          }
          return app;
        });
        return changed ? { ...prev, apps: nextApps } : prev;
      });
      setNeedsRestart((prev) => {
        let changed = false;
        const next = { ...prev };
        for (const id of Object.keys(prev) as AppId[]) {
          if (prev[id] && !states[id]) {
            next[id] = false;
            changed = true;
          }
        }
        return changed ? next : prev;
      });
    } catch {
      // ignore transient errors
    } finally {
      runningSyncInFlight.current = false;
    }
  }, [setDashboard, setNeedsRestart]);

  useEffect(() => {
    const autoCheck = Boolean(dashboard?.state.autoCheckUpdates);
    const maybeRecheckOnFocus = () => {
      if (!autoCheck || document.visibilityState !== "visible") return;
      if (Date.now() - lastCheckTsRef.current >= FOCUS_RECHECK_THRESHOLD_MS) {
        void runUpdateChecks(true);
      }
    };
    const onFocusOrVisible = () => {
      if (document.visibilityState === "visible") {
        void syncRunningStates();
        maybeRecheckOnFocus();
        if (pendingExternalInstallRef.current.size > 0) {
          void loadDashboard(false).then((data) => {
            if (!data) return;
            for (const app of data.apps) {
              if (app.install.installed) pendingExternalInstallRef.current.delete(app.id);
            }
          });
        }
      }
    };
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void syncRunningStates();
    }, 2500);
    const updateTimer = autoCheck
      ? window.setInterval(() => void runUpdateChecks(true), SELF_UPDATE_INTERVAL_MS)
      : null;
    window.addEventListener("focus", onFocusOrVisible);
    document.addEventListener("visibilitychange", onFocusOrVisible);
    return () => {
      window.clearInterval(timer);
      if (updateTimer !== null) window.clearInterval(updateTimer);
      window.removeEventListener("focus", onFocusOrVisible);
      document.removeEventListener("visibilitychange", onFocusOrVisible);
    };
  }, [dashboard?.state.autoCheckUpdates, lastCheckTsRef, loadDashboard, runUpdateChecks, syncRunningStates]);

  const handleInstallOrUpgrade = async (
    appId: AppId,
    options?: { quiet?: boolean },
  ): Promise<boolean> => {
    if (busyAppsRef.current[appId]) return false;
    clearInstallProgress(appId, 0);
    setAppBusy(appId, true);
    setErrorMsg(null);
    try {
      const outcome = await api.installOrUpgradeApp(appId);
      pendingExternalInstallRef.current.delete(appId);
      setNeedsRestart((prev) => ({ ...prev, [appId]: false }));
      setDashboard((prev) =>
        prev
          ? { ...prev, apps: prev.apps.map((item) => (item.id === appId ? outcome.snapshot : item)) }
          : prev,
      );
      if (installProgressRef.current[appId]) {
        setInstallProgressForApp(appId, {
          appId,
          stage: "done",
          percent: 100,
          message:
            installProgressRef.current[appId]?.stage === "done"
              ? installProgressRef.current[appId]!.message
              : "安装升级完成",
        });
        clearInstallProgress(appId, 1200);
      }
      if (!outcome.snapshot.install.installed) void loadDashboard(false);
      await runUpdateChecks(true);
      if (!options?.quiet) showTransientNote(`${APP_DISPLAY_NAMES[appId]} 安装更新完成`);
      return true;
    } catch (err) {
      const msg = String(err);
      if (msg.includes("已取消下载")) {
        clearInstallProgress(appId, 500);
        if (!options?.quiet) showTransientNote(`已取消 ${APP_DISPLAY_NAMES[appId]} 下载`);
      } else {
        if (
          installProgressRef.current[appId] &&
          !isTerminalInstallStage(installProgressRef.current[appId]!.stage)
        ) {
          setInstallProgressForApp(appId, { appId, stage: "error", percent: 0, message: msg });
        }
        clearInstallProgress(appId, 1200);
        if (isExternalInstallerHandoffError(msg)) pendingExternalInstallRef.current.add(appId);
        setErrorMsg(msg);
      }
      return false;
    } finally {
      setAppCancelling(appId, false);
      setAppBusy(appId, false);
    }
  };

  const requestInstallOrUpgrade = (appId: AppId) => {
    const app = dashboard?.apps.find((a) => a.id === appId);
    const update = updatesMap[appId];
    if (update && !update.platformSupported) {
      showTransientNote(
        formatUnsupportedPlatformMessage(
          APP_DISPLAY_NAMES[appId] ?? app?.name ?? appId,
          update,
          dashboard?.os,
          dashboard?.arch,
        ),
      );
      return;
    }
    void handleInstallOrUpgrade(appId);
  };

  const handleCancelAppInstall = async (appId: AppId) => {
    setAppCancelling(appId, true);
    try {
      await api.cancelAppInstall(appId);
    } catch {
      // ignore cancel race
    }
  };

  return {
    installProgress,
    busyApps,
    busyAppsRef,
    cancellingApps,
    anyAppBusy,
    setAppBusy,
    requestInstallOrUpgrade,
    handleCancelAppInstall,
  };
}
