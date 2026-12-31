import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  api,
  type AppId,
  type DashboardPayload,
  type ExtensionsSummary,
  type FeedbackOpenEntry,
  type SettingsPatch,
  type UiMode,
} from "../../lib/api";
import type { ExtensionNavigationGuard } from "../../components/extensions/ExtensionPrimitives";
import type { ModelSquareTarget } from "../../components/ModelPickerModal";
import {
  isPrimaryTabRoute,
  type ExtensionTab,
  type NavRoute,
  type ThemePref,
  type UiDensity,
} from "../../components/UiPrimitives";
import { useNativeWindowState } from "../../components/WindowChrome";
import type { DoctorDrawerTab } from "../../sdk/hostSdk";
import type { ProposedPlanDraft } from "../../lib/planLedgerApi";
import {
  isBrowserPreview,
  loadInitialDensity,
  loadInitialTheme,
} from "../browserPreviewData";
import type { SetDashboard } from "./types";

interface UseAppearanceAndShellParams {
  activeRoute: NavRoute;
  setActiveRoute: (route: NavRoute) => void;
  dashboard: DashboardPayload | null;
  setDashboard: SetDashboard;
  uiMode: UiMode;
  hasBlockingModal: () => boolean;
}

export function useAppearanceAndShell({
  activeRoute,
  setActiveRoute,
  dashboard,
  setDashboard,
  uiMode,
  hasBlockingModal,
}: UseAppearanceAndShellParams) {
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [loginFallbackUrl, setLoginFallbackUrl] = useState<string | null>(null);
  const [loginLinkCopied, setLoginLinkCopied] = useState(false);
  const [statusNote, setStatusNote] = useState<string | null>(null);

  const [modelModalApp, setModelModalApp] = useState<AppId | null>(null);
  const [modelSquareTarget, setModelSquareTarget] = useState<ModelSquareTarget>("dsh-tako");
  const [doctorDrawerOpen, setDoctorDrawerOpen] = useState(false);
  const [doctorDrawerTab, setDoctorDrawerTab] = useState<DoctorDrawerTab>("import-doc");
  const [incomingPlanDraft, setIncomingPlanDraft] = useState<ProposedPlanDraft | null>(null);
  const [showChangelogModal, setShowChangelogModal] = useState(false);
  const [showFeedbackModal, setShowFeedbackModal] = useState(false);
  const [showNetworkDiagModal, setShowNetworkDiagModal] = useState(false);

  const [extensionTab, setExtensionTab] = useState<ExtensionTab>("mcp");
  const [extensionsSummary, setExtensionsSummary] = useState<ExtensionsSummary | null>(null);
  const extensionNavigationGuardRef = useRef<ExtensionNavigationGuard | null>(null);
  const layoutSaveSeqRef = useRef(0);

  const [themePref, setThemePref] = useState<ThemePref>(loadInitialTheme);
  const [uiDensity, setUiDensity] = useState<UiDensity>(loadInitialDensity);
  const [headerScrolled, setHeaderScrolled] = useState(false);
  const mainScrollRef = useRef<HTMLElement | null>(null);
  const appearanceHydratedRef = useRef(false);
  const [systemDark, setSystemDark] = useState<boolean>(
    () =>
      typeof window !== "undefined" &&
      window.matchMedia?.("(prefers-color-scheme: dark)").matches,
  );
  const isDark = themePref === "dark" || (themePref === "system" && systemDark);

  const showTransientNote = useCallback((msg: string) => {
    setStatusNote(msg);
    window.setTimeout(() => {
      setStatusNote((prev) => (prev === msg ? null : prev));
    }, 3000);
  }, []);

  const onExtensionNavigationGuardChange = useCallback((guard: ExtensionNavigationGuard | null) => {
    extensionNavigationGuardRef.current = guard;
  }, []);

  const navigate = useCallback(
    (route: NavRoute) => {
      const action = () => setActiveRoute(route);
      if (extensionNavigationGuardRef.current) extensionNavigationGuardRef.current(action);
      else action();
    },
    [setActiveRoute],
  );

  const changeExtensionTab = useCallback((tab: ExtensionTab) => {
    const action = () => setExtensionTab(tab);
    if (extensionNavigationGuardRef.current) extensionNavigationGuardRef.current(action);
    else action();
  }, []);

  const openDoctorDrawer = useCallback((tab: DoctorDrawerTab = "import-doc") => {
    setDoctorDrawerTab(tab);
    setDoctorDrawerOpen(true);
  }, []);
  const closeDoctorDrawer = useCallback(() => setDoctorDrawerOpen(false), []);
  const handleApplyDoctorDraft = useCallback(
    (draft: ProposedPlanDraft) => {
      setIncomingPlanDraft(draft);
      navigate("plans");
    },
    [navigate],
  );
  const consumeIncomingPlanDraft = useCallback(() => setIncomingPlanDraft(null), []);

  const openModelSquarePage = useCallback(
    (target: ModelSquareTarget = "dsh-tako") => {
      setModelSquareTarget(target);
      navigate("model-square");
    },
    [navigate],
  );

  const handleOpenFeedbackModal = useCallback(
    (entry: FeedbackOpenEntry) => {
      setShowFeedbackModal(true);
      void api.trackFrontendUiEvent({
        eventName: "feedback_open",
        entry,
        uiMode: uiMode === "simple" ? "simple" : "pro",
      });
    },
    [uiMode],
  );

  const handleSaveLayoutPatch = useCallback(
    (patch: SettingsPatch, note?: string) => {
      const seq = ++layoutSaveSeqRef.current;
      setDashboard((prev) => {
        if (!prev) return prev;
        return {
          ...prev,
          state: {
            ...prev.state,
            ...(patch.homeEntryView !== undefined ? { homeEntryView: patch.homeEntryView } : {}),
            ...(patch.homeEntryOrder !== undefined ? { homeEntryOrder: patch.homeEntryOrder } : {}),
            ...(patch.desktopAppOrder !== undefined ? { desktopAppOrder: patch.desktopAppOrder } : {}),
            ...(patch.idePluginOrder !== undefined ? { idePluginOrder: patch.idePluginOrder } : {}),
            ...(patch.selectedIdeEditor !== undefined ? { selectedIdeEditor: patch.selectedIdeEditor } : {}),
            ...(patch.uiMode !== undefined ? { uiMode: patch.uiMode } : {}),
            ...(patch.uiModeSelected !== undefined ? { uiModeSelected: patch.uiModeSelected } : {}),
            ...(patch.preferredTerminal !== undefined ? { preferredTerminal: patch.preferredTerminal } : {}),
            ...(patch.cliWorkDir !== undefined ? { cliWorkDir: patch.cliWorkDir } : {}),
          },
        };
      });
      if (note) showTransientNote(note);
      void api
        .saveSettings(patch)
        .then((saved) => {
          if (layoutSaveSeqRef.current !== seq) return;
          setDashboard((prev) => (prev ? { ...prev, state: saved } : prev));
        })
        .catch((err) => {
          if (layoutSaveSeqRef.current !== seq) return;
          setErrorMsg(`保存首页布局失败：${String(err)}`);
        });
    },
    [setDashboard, showTransientNote],
  );

  useEffect(() => {
    const mq = window.matchMedia?.("(prefers-color-scheme: dark)");
    if (!mq) return;
    const onChange = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

  const handleChangeTheme = useCallback(
    (next: ThemePref) => {
      setThemePref(next);
      void api
        .saveSettings({ themePref: next })
        .then((saved) => setDashboard((prev) => (prev ? { ...prev, state: saved } : prev)))
        .catch(() => {});
    },
    [setDashboard],
  );

  const handleChangeDensity = useCallback(
    (next: UiDensity) => {
      setUiDensity(next);
      void api
        .saveSettings({ uiDensity: next })
        .then((saved) => setDashboard((prev) => (prev ? { ...prev, state: saved } : prev)))
        .catch(() => {});
    },
    [setDashboard],
  );

  const toggleThemeQuick = useCallback(() => {
    handleChangeTheme(isDark ? "light" : "dark");
  }, [isDark, handleChangeTheme]);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", isDark ? "dark" : "light");
    try {
      localStorage.setItem("tako-switch-theme", themePref);
    } catch {
      // ignore storage errors
    }
    void api.syncWindowTheme(themePref, isDark).catch(() => {});
  }, [themePref, isDark]);

  useEffect(() => {
    document.documentElement.setAttribute("data-density", uiDensity);
    try {
      localStorage.setItem("tako-switch-density", uiDensity);
    } catch {
      // ignore storage errors
    }
  }, [uiDensity]);

  useEffect(() => {
    if (appearanceHydratedRef.current || !dashboard) return;
    appearanceHydratedRef.current = true;
    let storedDensity: string | null = null;
    let storedTheme: string | null = null;
    try {
      storedDensity = localStorage.getItem("tako-switch-density");
      storedTheme = localStorage.getItem("tako-switch-theme");
    } catch {
      // ignore
    }
    if (
      dashboard.state.uiDensity &&
      (storedDensity === null || dashboard.state.uiDensity !== "compact")
    ) {
      setUiDensity(dashboard.state.uiDensity);
    }
    if (
      dashboard.state.themePref &&
      (storedTheme === null || dashboard.state.themePref !== "system")
    ) {
      setThemePref(dashboard.state.themePref);
    }
  }, [dashboard]);

  useEffect(() => {
    mainScrollRef.current?.scrollTo({ top: 0 });
    setHeaderScrolled(false);
  }, [activeRoute]);

  const blockingRef = useRef(hasBlockingModal);
  blockingRef.current = hasBlockingModal;

  useEffect(() => {
    if (isPrimaryTabRoute(activeRoute)) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if (document.querySelector('[role="dialog"][aria-modal="true"]')) return;
      if (showChangelogModal || doctorDrawerOpen || modelModalApp !== null || blockingRef.current()) {
        return;
      }
      const activeTag = document.activeElement?.tagName?.toLowerCase();
      if (activeTag === "input" || activeTag === "textarea") return;
      if (activeRoute === "mcp") return;
      navigate("overview");
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [activeRoute, showChangelogModal, doctorDrawerOpen, modelModalApp, navigate]);

  useEffect(() => {
    if (isBrowserPreview()) return;
    let cancelled = false;
    void api
      .getExtensionsSummary()
      .then((summary) => {
        if (!cancelled) setExtensionsSummary(summary);
      })
      .catch((err: unknown) => {
        if (!cancelled) setErrorMsg(`读取扩展中心失败：${String(err)}`);
      });
    return () => {
      cancelled = true;
    };
  }, [activeRoute]);

  const handleExtensionCountChange = useCallback(
    (tab: ExtensionTab, count: number, updatableCount?: number, systemCount?: number) => {
      const keys: Record<ExtensionTab, keyof ExtensionsSummary> = {
        mcp: "mcpCount",
        skills: "skillsCount",
        plugins: "pluginsCount",
        prompts: "promptsCount",
      };
      setExtensionsSummary((previous) => ({
        mcpCount: 0,
        skillsCount: 0,
        skillsUpdatableCount: 0,
        pluginsCount: 0,
        promptsCount: 0,
        ...previous,
        [keys[tab]]: count,
        ...(tab === "skills" && updatableCount !== undefined
          ? { skillsUpdatableCount: updatableCount }
          : {}),
        ...(tab === "skills" && systemCount !== undefined
          ? { systemSkillsCount: systemCount }
          : {}),
      }));
    },
    [],
  );

  const isMac = useMemo(() => {
    if (dashboard?.os) return dashboard.os === "macos";
    return typeof navigator !== "undefined" && navigator.platform.toLowerCase().includes("mac");
  }, [dashboard?.os]);

  const isWindows = useMemo(() => {
    if (dashboard?.os) return dashboard.os === "windows";
    return typeof navigator !== "undefined" && navigator.userAgent.toLowerCase().includes("win");
  }, [dashboard?.os]);

  const nativeWindow = useNativeWindowState(isWindows);

  return {
    errorMsg,
    setErrorMsg,
    loginFallbackUrl,
    setLoginFallbackUrl,
    loginLinkCopied,
    setLoginLinkCopied,
    statusNote,
    showTransientNote,
    modelModalApp,
    setModelModalApp,
    modelSquareTarget,
    setModelSquareTarget,
    doctorDrawerOpen,
    doctorDrawerTab,
    openDoctorDrawer,
    closeDoctorDrawer,
    incomingPlanDraft,
    handleApplyDoctorDraft,
    consumeIncomingPlanDraft,
    showChangelogModal,
    setShowChangelogModal,
    showFeedbackModal,
    setShowFeedbackModal,
    showNetworkDiagModal,
    setShowNetworkDiagModal,
    extensionTab,
    setExtensionTab,
    changeExtensionTab,
    extensionsSummary,
    handleExtensionCountChange,
    onExtensionNavigationGuardChange,
    navigate,
    openModelSquarePage,
    handleOpenFeedbackModal,
    handleSaveLayoutPatch,
    themePref,
    uiDensity,
    isDark,
    handleChangeTheme,
    handleChangeDensity,
    toggleThemeQuick,
    headerScrolled,
    setHeaderScrolled,
    mainScrollRef,
    isMac,
    isWindows,
    nativeWindow,
  };
}
