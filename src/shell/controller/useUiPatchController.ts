import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  api,
  parseUiPatchBlockError,
  type AppId,
  type AppSnapshot,
  type DashboardPayload,
  type UiPatchPermissionPrompt,
  type UiPatchProgressEvent,
} from "../../lib/api";
import {
  advanceUiPatchProgress,
  applyUiPatchProgressEvent,
  formatUiPatchFailureNote,
} from "../../lib/ui-patch-progress";
import { APP_DISPLAY_NAMES } from "../../components/UiPrimitives";
import type { LoadDashboardFn, SetDashboard } from "./types";

interface UseUiPatchControllerParams {
  dashboard: DashboardPayload | null;
  setDashboard: SetDashboard;
  loadDashboard: LoadDashboardFn;
  busyAppsRef: React.MutableRefObject<Partial<Record<AppId, boolean>>>;
  anyAppBusy: boolean;
  setAppBusy: (appId: AppId, busy: boolean) => void;
  setNeedsRestart: React.Dispatch<React.SetStateAction<Partial<Record<AppId, boolean>>>>;
  showTransientNote: (msg: string) => void;
  setErrorMsg: (msg: string | null) => void;
}

export function useUiPatchController({
  dashboard,
  setDashboard,
  loadDashboard,
  busyAppsRef,
  anyAppBusy,
  setAppBusy,
  setNeedsRestart,
  showTransientNote,
  setErrorMsg,
}: UseUiPatchControllerParams) {
  const [togglingChineseUi, setTogglingChineseUi] = useState(false);
  const togglingChineseUiRef = useRef(false);
  const [uiPatchProgress, setUiPatchProgress] = useState<UiPatchProgressEvent | null>(null);
  const [unpatchedPromptApps, setUnpatchedPromptApps] = useState<AppId[]>([]);
  const uiPatchClearTimerRef = useRef<number | null>(null);
  const uiPatchFloorRef = useRef<number>(0);
  const [permissionPrompts, setPermissionPrompts] = useState<UiPatchPermissionPrompt[]>([]);
  const [retryingPermission, setRetryingPermission] = useState(false);
  const permissionRetryRef = useRef<(() => Promise<void>) | null>(null);

  useEffect(() => {
    const unlistenUiPatchProgressPromise = listen<UiPatchProgressEvent>(
      "ui-patch-progress",
      (event) => {
        const payload = event.payload;
        if (uiPatchClearTimerRef.current !== null) {
          window.clearTimeout(uiPatchClearTimerRef.current);
          uiPatchClearTimerRef.current = null;
        }
        setUiPatchProgress((prev) => {
          const next = applyUiPatchProgressEvent(prev, payload);
          uiPatchFloorRef.current = next.floor;
          return next.progress;
        });
        if (payload.stage === "done" || payload.stage === "error") {
          uiPatchClearTimerRef.current = window.setTimeout(
            () => {
              setUiPatchProgress(null);
              uiPatchClearTimerRef.current = null;
            },
            payload.stage === "done" ? 1500 : 800,
          );
        }
      },
    );

    const unlistenUiPatchAutoSyncedPromise = listen<{
      updatedApps: AppId[];
      deferredRunningApps: AppId[];
      failures?: { appId: AppId; message: string }[];
    }>("ui-patch-auto-synced", (event) => {
      const updated = event.payload.updatedApps ?? [];
      const deferred = event.payload.deferredRunningApps ?? [];
      const failures = event.payload.failures ?? [];
      if (failures.length > 0) {
        showTransientNote(formatUiPatchFailureNote(failures, APP_DISPLAY_NAMES));
        void loadDashboard(false);
      } else if (updated.length > 0) {
        const names = updated.map((id) => APP_DISPLAY_NAMES[id] ?? id).join("、");
        showTransientNote(`已自动更新至最新简体中文汉化（${names}）`);
        void loadDashboard(false);
      } else if (deferred.length > 0) {
        const names = deferred.map((id) => APP_DISPLAY_NAMES[id] ?? id).join("、");
        showTransientNote(`检测到 ${names} 有新版汉化，关闭应用后将自动更新，也可在首页立即更新`);
        void loadDashboard(false);
      }
    });

    return () => {
      if (uiPatchClearTimerRef.current !== null) {
        window.clearTimeout(uiPatchClearTimerRef.current);
        uiPatchClearTimerRef.current = null;
      }
      void unlistenUiPatchProgressPromise.then((fn) => fn());
      void unlistenUiPatchAutoSyncedPromise.then((fn) => fn());
    };
  }, [loadDashboard, showTransientNote]);

  useEffect(() => {
    if (
      !uiPatchProgress ||
      uiPatchProgress.stage === "done" ||
      uiPatchProgress.stage === "error"
    ) {
      return;
    }
    let ticks = 0;
    const timer = window.setInterval(() => {
      ticks += 1;
      setUiPatchProgress((prev) => advanceUiPatchProgress(prev, uiPatchFloorRef.current, ticks));
    }, 380);
    return () => window.clearInterval(timer);
  }, [uiPatchProgress?.scope, uiPatchProgress?.action, uiPatchProgress?.stage]);

  const failUiPatchProgress = useCallback((message: string) => {
    if (uiPatchClearTimerRef.current !== null) {
      window.clearTimeout(uiPatchClearTimerRef.current);
      uiPatchClearTimerRef.current = null;
    }
    setUiPatchProgress((prev) =>
      prev && prev.stage !== "done" && prev.stage !== "error"
        ? { ...prev, stage: "error", percent: 100, message }
        : prev,
    );
    uiPatchClearTimerRef.current = window.setTimeout(() => {
      setUiPatchProgress(null);
      uiPatchClearTimerRef.current = null;
    }, 800);
  }, []);

  const runSetPreferChineseUi = async (nextEnable: boolean) => {
    if (togglingChineseUiRef.current) return;
    togglingChineseUiRef.current = true;
    setTogglingChineseUi(true);
    setErrorMsg(null);
    if (uiPatchClearTimerRef.current !== null) {
      window.clearTimeout(uiPatchClearTimerRef.current);
      uiPatchClearTimerRef.current = null;
    }
    uiPatchFloorRef.current = 8;
    setUiPatchProgress({
      scope: "all",
      action: nextEnable ? "patch" : "restore",
      stage: "preparing",
      percent: 8,
      message: nextEnable ? "正在准备三端简体中文汉化..." : "正在准备恢复三端原版界面...",
      currentApp: null,
    });
    try {
      const nextDashboard = await api.setPreferChineseUi(nextEnable, true, false);
      setDashboard(nextDashboard);
      const prompts = nextDashboard.uiPatchPrompts ?? [];
      if (prompts.length > 0) {
        permissionRetryRef.current = () => runSetPreferChineseUi(nextEnable);
        setPermissionPrompts(prompts);
      } else {
        setPermissionPrompts([]);
        permissionRetryRef.current = null;
      }
      const runningTargets = nextDashboard.apps.filter((a) => a.id !== "dsh-tako" && a.running);
      if (runningTargets.length > 0) {
        setNeedsRestart((prev) => {
          const copy = { ...prev };
          for (const a of runningTargets) copy[a.id] = true;
          return copy;
        });
      }
      if (prompts.length > 0) {
        showTransientNote(
          nextEnable
            ? "配置文件级简体中文已生效，界面资源包需授权后完成注入"
            : "配置文件级中文增强已还原，界面资源包需授权后完成还原",
        );
      } else if (nextEnable) {
        showTransientNote(
          runningTargets.length > 0
            ? "三端简体中文汉化已写入，运行中客户端点击「重启生效」即可应用"
            : "三端简体中文汉化已一步到位",
        );
      } else {
        showTransientNote("已关闭客户端中文增强并无损恢复原配置");
      }
    } catch (err) {
      const block = parseUiPatchBlockError(err);
      if (block) {
        permissionRetryRef.current = () => runSetPreferChineseUi(nextEnable);
        setPermissionPrompts([block]);
      } else {
        const message = `切换三端汉化失败：${String(err)}`;
        setErrorMsg(message);
        failUiPatchProgress(message);
      }
    } finally {
      togglingChineseUiRef.current = false;
      setTogglingChineseUi(false);
    }
  };

  const handleToggleMainChineseUi = async () => {
    if (!dashboard || togglingChineseUiRef.current || togglingChineseUi || anyAppBusy) return;
    const currentEnabled = dashboard.state.preferChineseUi ?? true;
    const needsUiPatch = dashboard.apps.some(
      (a) =>
        (a.id === "antigravity" || a.id === "claude") &&
        a.install.installed &&
        (a.uiPatch.status === "unpatched" ||
          a.uiPatch.status === "outdated_after_upgrade" ||
          Boolean(a.uiPatch.updateAvailable)),
    );
    const anyInstalledMissingZh = dashboard.apps.some(
      (a) =>
        a.id !== "dsh-tako" && a.id !== "workbuddy" && a.install.installed && !a.chineseConfigured,
    );
    const nextEnable =
      currentEnabled && (needsUiPatch || anyInstalledMissingZh) ? true : !currentEnabled;
    await runSetPreferChineseUi(nextEnable);
  };

  const handlePatchAppUi = async (app: AppSnapshot) => {
    if (busyAppsRef.current[app.id] || togglingChineseUiRef.current) return;
    const label = APP_DISPLAY_NAMES[app.id] ?? app.name;
    setAppBusy(app.id, true);
    setErrorMsg(null);
    if (uiPatchClearTimerRef.current !== null) {
      window.clearTimeout(uiPatchClearTimerRef.current);
      uiPatchClearTimerRef.current = null;
    }
    uiPatchFloorRef.current = 10;
    setUiPatchProgress({
      scope: app.id,
      action: "patch",
      stage: "preparing",
      percent: 10,
      message: `正在准备 ${label} 简体中文界面补丁...`,
      currentApp: app.id,
    });
    try {
      const updated = await api.patchAppUi(app.id, false);
      setPermissionPrompts([]);
      permissionRetryRef.current = null;
      setDashboard((prev) =>
        prev
          ? { ...prev, apps: prev.apps.map((item) => (item.id === app.id ? updated : item)) }
          : prev,
      );
      if (app.running || updated.running) {
        setNeedsRestart((prev) => ({ ...prev, [app.id]: true }));
        showTransientNote(`${label} 界面汉化已注入，重启应用后生效`);
      } else {
        showTransientNote(`${label} 完整简体中文已生效`);
      }
    } catch (err) {
      const block = parseUiPatchBlockError(err);
      if (block) {
        permissionRetryRef.current = () => handlePatchAppUi(app);
        setPermissionPrompts([block]);
      } else {
        const message = `${label} 界面汉化失败：${String(err)}`;
        setErrorMsg(message);
        failUiPatchProgress(message);
      }
    } finally {
      setAppBusy(app.id, false);
    }
  };

  const handleRestoreAppUi = async (app: AppSnapshot) => {
    if (busyAppsRef.current[app.id] || togglingChineseUiRef.current) return;
    const label = APP_DISPLAY_NAMES[app.id] ?? app.name;
    setAppBusy(app.id, true);
    setErrorMsg(null);
    if (uiPatchClearTimerRef.current !== null) {
      window.clearTimeout(uiPatchClearTimerRef.current);
      uiPatchClearTimerRef.current = null;
    }
    uiPatchFloorRef.current = 10;
    setUiPatchProgress({
      scope: app.id,
      action: "restore",
      stage: "preparing",
      percent: 10,
      message: `正在准备还原 ${label} 原版界面...`,
      currentApp: app.id,
    });
    try {
      const updated = await api.restoreAppUi(app.id, false);
      setPermissionPrompts([]);
      permissionRetryRef.current = null;
      setDashboard((prev) =>
        prev
          ? { ...prev, apps: prev.apps.map((item) => (item.id === app.id ? updated : item)) }
          : prev,
      );
      if (app.running || updated.running) {
        setNeedsRestart((prev) => ({ ...prev, [app.id]: true }));
        showTransientNote(`已无损还原原版 ${label}，重启应用后生效`);
      } else {
        showTransientNote(`已字节级无损还原原版 ${label}`);
      }
    } catch (err) {
      const block = parseUiPatchBlockError(err);
      if (block) {
        permissionRetryRef.current = () => handleRestoreAppUi(app);
        setPermissionPrompts([block]);
      } else {
        const message = `还原 ${label} 原版失败：${String(err)}`;
        setErrorMsg(message);
        failUiPatchProgress(message);
      }
    } finally {
      setAppBusy(app.id, false);
    }
  };

  const handleOpenMacosAppManagementSettings = async () => {
    try {
      await api.openMacosAppManagementSettings();
    } catch (err) {
      setErrorMsg(`打开系统设置失败：${String(err)}`);
    }
  };

  const handleRetryPermissionAction = async () => {
    const retryFn = permissionRetryRef.current;
    if (!retryFn || retryingPermission) return;
    setRetryingPermission(true);
    try {
      await retryFn();
    } finally {
      setRetryingPermission(false);
    }
  };

  return {
    togglingChineseUi,
    uiPatchProgress,
    unpatchedPromptApps,
    setUnpatchedPromptApps,
    permissionPrompts,
    setPermissionPrompts,
    retryingPermission,
    runSetPreferChineseUi,
    handleToggleMainChineseUi,
    handlePatchAppUi,
    handleRestoreAppUi,
    handleOpenMacosAppManagementSettings,
    handleRetryPermissionAction,
  };
}
