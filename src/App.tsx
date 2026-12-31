import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { AlertCircle, ExternalLink, FileText, Globe, MessageSquare, Trash2, Wifi, X } from "lucide-react";
import packageJson from "../package.json";
import {
  api,
  displayErrorText,
  manualUrlFromError,
  parseUiPatchBlockError,
  TAKO_RELEASES_URL,
  type AccountStatus,
  type AppId,
  type AppMode,
  type AppSnapshot,
  type AppUpdateStatus,
  type CliToolId,
  type CliToolsSnapshot,
  type CliToolUpdateEntry,
  type CliUpdateInfo,
  type CloudSeatActionKind,
  type CloudSeatLaunchTarget,
  type CloudSeatsSnapshot,
  type CodexLoginProbe,
  type DashboardPayload,
  type EdgeOneSiteRecord,
  type EdgeOneStatus,
  type ExtensionsSummary,
  type FeedbackOpenEntry,
  type GrowthSnapshot,
  type IdeEditorId,
  type IdePluginId,
  type IdePluginsSnapshot,
  type InstallProgressEvent,
  type McpToolsConfig,
  type SavedKeySummary,
  type SelfUpdateCheckResult,
  type SelfUpdateProgressEvent,
  type SettingsPatch,
  type TakoAnnouncement,
  type TakoAnnouncementAction,
  type UiMode,
  type UiPatchPermissionPrompt,
  type UiPatchProgressEvent,
} from "./lib/api";
import { CHANGELOG_RELEASES, parseReleaseNotesLines } from "./lib/changelog";
import {
  advanceUiPatchProgress,
  applyUiPatchProgressEvent,
  formatUiPatchFailureNote,
} from "./lib/ui-patch-progress";
import {
  formatUnsupportedPlatformMessage,
  isExternalInstallerHandoffError,
  isTerminalInstallStage,
  resolveSimpleLaunchTargetMode,
  shouldApplyInstallProgressEvent,
} from "./lib/install-progress";
import {
  AnnouncementBanner,
  AnnouncementDetailModal,
  AnnouncementDrawer,
  AnnouncementPopupModal,
  announcementReadKey,
  isAnnouncementPopupEligible,
  isAnnouncementPublished,
  isAnnouncementRead,
} from "./components/AnnouncementCenter";
import { ClientRestartConfirm, ClientSettingsPanel } from "./components/ClientSettingsPanel";
import type { ExtensionNavigationGuard } from "./components/extensions/ExtensionPrimitives";
import type { McpToolKey } from "./components/McpInlineTheater";
import type { ModelSquareTarget } from "./components/ModelPickerModal";
import { ModeOnboardingModal } from "./components/ModeOnboardingModal";
import { maskAccountCode, scrubCloudSeatText } from "./components/cloud-seat-format";
import {
  clearCachedRemoteState,
  getCachedRemoteState,
  isRemoteStateStaleError,
  refreshRemoteState,
  subscribeRemoteState,
} from "./lib/remoteApi";
import { OverviewPanel } from "./components/OverviewPanel";
import {
  SimpleOverviewPanel,
  type SimpleModelTier,
} from "./components/SimpleOverviewPanel";
import { SIMPLE_TIER_TARGET_APP } from "./lib/simple-roster";
import { RegisterModal } from "./components/RegisterModal";
import { InviteWelcomeStrip } from "./components/InviteWelcomeStrip";
import { TopHeaderBar } from "./components/TopHeaderBar";
import { UiPatchPermissionModal } from "./components/UiPatchPermissionModal";
import {
  UpdatePreviewModal,
  type UpdatePreviewTarget,
} from "./components/UpdatePreviewModal";

const CliToolDetailPanel = lazy(() =>
  import("./components/CliToolDetailPanel").then((m) => ({
    default: m.CliToolDetailPanel,
  })),
);
const FeedbackModal = lazy(() =>
  import("./components/FeedbackModal").then((m) => ({
    default: m.FeedbackModal,
  })),
);
const GeneralSettingsPanel = lazy(() =>
  import("./components/GeneralSettingsPanel").then((m) => ({
    default: m.GeneralSettingsPanel,
  })),
);
const GrowthPanel = lazy(() =>
  import("./components/GrowthPanel").then((m) => ({
    default: m.GrowthPanel,
  })),
);
const IdePluginsPanel = lazy(() =>
  import("./components/IdePluginsPanel").then((m) => ({
    default: m.IdePluginsPanel,
  })),
);
const ExtensionsHubPanel = lazy(() =>
  import("./components/ExtensionsHubPanel").then((m) => ({
    default: m.ExtensionsHubPanel,
  })),
);
const McpCenterPanel = lazy(() =>
  import("./components/McpCenterPanel").then((m) => ({
    default: m.McpCenterPanel,
  })),
);
const ModelPickerModal = lazy(() =>
  import("./components/ModelPickerModal").then((m) => ({
    default: m.ModelPickerModal,
  })),
);
const NetworkDiagnosticsModal = lazy(() =>
  import("./components/NetworkDiagnosticsModal").then((m) => ({
    default: m.NetworkDiagnosticsModal,
  })),
);
const CloudSeatsPanel = lazy(() =>
  import("./components/CloudSeatsPanel").then((m) => ({
    default: m.CloudSeatsPanel,
  })),
);
const RemoteSyncPanel = lazy(() =>
  import("./components/RemoteSyncPanel").then((m) => ({
    default: m.RemoteSyncPanel,
  })),
);
const WebPagePanel = lazy(() =>
  import("./components/WebPagePanel").then((m) => ({
    default: m.WebPagePanel,
  })),
);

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
import {
  APP_DISPLAY_NAMES,
  extractCliToolId,
  formatTimeHHMM,
  isCliDetailRoute,
  type ExtensionTab,
  type NavRoute,
  type ThemePref,
  type UiDensity,
} from "./components/UiPrimitives";
import {
  useNativeWindowState,
  WindowResizeHandles,
} from "./components/WindowChrome";

type SelfUpdateStatus =
  | "idle"
  | "checking"
  | "latest"
  | "available"
  | "downloading"
  | "installing"
  | "error";

interface SelfUpdateInfo {
  version: string;
  notes: string | null;
  source: string;
}

interface SelfUpdateProgress {
  downloaded: number;
  total: number | null;
  percent: number;
}

const SELF_UPDATE_INTERVAL_MS = 30 * 60 * 1000;
const FOCUS_RECHECK_THRESHOLD_MS = 10 * 60 * 1000;

function isBrowserPreview(): boolean {
  return (
    typeof window !== "undefined" &&
    !("__TAURI_INTERNALS__" in window) &&
    new URLSearchParams(window.location.search).has("preview")
  );
}

function browserPreviewAuth(params: URLSearchParams): CodexLoginProbe {
  const state = params.get("state") ?? "fusion";
  const base = {
    livePath: "~/.codex/auth.json",
    backupPath: "~/.codex/auth.json.tako-switch.bak",
  };
  if (state === "recover") {
    return {
      ...base,
      liveKind: "tako_key_only",
      backupKind: "oauth_chatgpt",
      officialActive: false,
      recoverable: true,
      uncertainKeyring: false,
      recommendedMode: "fusion",
    };
  }
  if (state === "tako" || state === "recover-none" || state === "empty-login") {
    return {
      ...base,
      liveKind: "none",
      backupKind: "missing_or_empty",
      officialActive: false,
      recoverable: false,
      uncertainKeyring: false,
      recommendedMode: "tako",
    };
  }
  return {
    ...base,
    liveKind: "oauth_chatgpt",
    backupKind: "missing_or_empty",
    officialActive: true,
    recoverable: false,
    uncertainKeyring: false,
    recommendedMode: "fusion",
  };
}

function browserPreviewDashboard(): DashboardPayload {
  const app = (
    id: AppId,
    name: string,
    mode: AppMode,
  ): AppSnapshot => ({
    id,
    name,
    mode,
    mcpEnabled: mode !== "official",
    hasBackup: true,
    running: false,
    install: {
      installed: true,
      version: id === "codex" ? "0.141.0" : "1.0.0",
      installPath: id === "codex" ? "~/.codex" : null,
      installKind: "app_bundle",
    },
    diagnostic: { ok: true, issues: [], notes: ["浏览器预览，未读取本机配置"] },
    chineseConfigured: true,
    uiPatch: {
      status: "not_applicable",
      patchVersion: null,
      hasValidBackup: false,
      targetAsarPath: null,
      note: null,
    },
  });
  return {
    account: {
      loggedIn: true,
      baseUrl: "https://example.invalid",
      maskedKey: "cr_***",
      userName: "shiroha",
      planName: "Pro",
      walletRemain: null,
      walletUsed: null,
      walletRemainUsd: 128.4,
      walletUsedUsd: null,
      quota: null,
      error: null,
    },
    state: {
      baseUrl: "https://example.invalid",
      manifestUrl: "",
      fallbackManifestUrl: "",
      autoCheckUpdates: false,
      preferChineseUi: true,
      mcp: {
        image: true,
        video: true,
        audio: true,
        search: true,
        consult: true,
        outputDir: "",
        consultModel: "",
      },
      modelFilters: {
        claude: { mode: "recommended", enabledIds: [] },
        codex: {
          mode: "custom",
          enabledIds: ["tako-claude-opus-5-5", "tako-gpt-5.5", "tako-deepseek-v4-pro"],
        },
        antigravity: { mode: "recommended", enabledIds: [] },
      },
      explicitOfficialApps: [],
    },
    apps: [
      app("claude", "Claude Desktop", "tako"),
      app("codex", "Codex", "fusion"),
      app("antigravity", "Antigravity", "tako"),
      app("workbuddy", "WorkBuddy", "official"),
      app("dsh-tako", "DeepSeek", "tako"),
    ],
    cachedManifest: null,
    localGatewayHealthy: true,
    localGatewayUrl: "http://127.0.0.1:18419",
    appVersion: "preview",
    os: "macos",
  };
}

function browserPreviewAnnouncements(): TakoAnnouncement[] {
  const now = Date.now();
  return [
    {
      id: "preview-gpt63-price",
      content:
        "# GPT-6.3 Astra 限时降价\n\n- 同步 OpenAI 官方 **3 倍用量福利**，Tako 限时降至 **官方 0.03 倍**，直接调用自动生效\n- 1.05M 上下文 / 强推理与代码能力，其余 GPT 系列价格不变",
      extra: "",
      type: "default",
      publishDate: new Date(now - 2 * 3600 * 1000).toISOString(),
      popup: true,
      popupVersion: 1,
    },
    {
      id: "preview-gemini-recovery",
      content:
        "# 谷歌系列模型全面恢复，降价一倍\n\n- 搜索渠道新增 Google 选项，可在个人设置中切换\n- Claude Opus 5.5 / Sonnet 5.5 倍率同步下调",
      extra: "",
      type: "success",
      publishDate: "2026-12-10T02:14:52.245Z",
      popup: false,
      popupVersion: 1,
    },
    {
      id: "preview-swe-ratio",
      content:
        "# SWE 系列模型倍率调整\n\n影响模型：`swe-2`、`swe-2-1`、`swe-2-flash`。",
      extra: "",
      type: "warning",
      publishDate: "2026-12-07T14:26:17.039Z",
      popup: false,
      popupVersion: 1,
    },
  ];
}


function browserPreviewCloudSeats(params: URLSearchParams): CloudSeatsSnapshot {
  const allowed = params.get("seats") === "1";
  if (!allowed) {
    return {
      allowed: false,
      gatewayUrl: "https://seat.shiroha.tech",
      seatsWebUrl: "https://tako.shiroha.tech/seats",
      takoCliInstalled: true,
      takoCliVersion: "0.3.84",
      seatRuntimeReady: true,
      user: null,
      activeLeases: [],
      vehicles: [],
      activeSubscriptions: [],
    };
  }
  const emptySeats = params.get("seats_empty") === "1";
  const now = Date.now();
  const in3h = new Date(now + 3 * 3600 * 1000).toISOString();
  const in5d = new Date(now + 5 * 24 * 3600 * 1000).toISOString();
  const in25d = new Date(now + 25 * 24 * 3600 * 1000).toISOString();
  return {
    allowed: true,
    gatewayUrl: "https://seat.shiroha.tech",
    seatsWebUrl: "https://tako.shiroha.tech/seats",
    takoCliInstalled: params.get("cli") !== "0",
    takoCliVersion: params.get("cli") !== "0" ? "0.3.84" : null,
    seatRuntimeReady: true,
    poolSummary: {
      unitPriceCny: 75,
      minPurchaseSeats: 5,
      seatStep: 5,
      seatsPerAccount: 20,
      purchasable: true,
      maxPurchasableSeats: 40,
    },
    user: {
      userId: 1,
      username: "shiroha",
      group: "vip",
      remainCny: 825.0,
    },
    activeLeases: emptySeats
      ? []
      : [
          {
            id: 101,
            provider: "antigravity",
            accountCode: "U20-••FC8D",
            slotNo: 1,
            autoSwitch: true,
            clientKind: "hub",
            status: "active",
            expiresAt: in3h,
          },
        ],
    vehicles: [],
    activeSubscriptions: emptySeats
      ? []
      : [
          {
            id: 201,
            orderNo: "SEAT-20261224-0001",
            provider: "antigravity",
            planCode: "seat_5x",
            seatsPurchased: 5,
            proUnitsEquiv: 5,
            pinnedAccountCode: "",
            exclusiveLock: false,
            priceCny: 375,
            expiresAt: in25d,
          },
        ],
    mySummary: emptySeats
      ? {
          totalSeats: 0,
          equivalentProCount: 0,
          monthlyDevicesUsed: 0,
          monthlyDevicesLimit: 2,
          activeDevicesUsed: 0,
          activeDevicesLimit: 2,
          unbindsRemaining: 1,
          usable5hPct: 0,
          usable7dPct: 0,
          hasActiveLease: false,
          autoSwitchEnabled: true,
          cycleDaysLeft: 0,
          cycleUsedCny: 0,
          combinedQuota: null,
          assignedAccounts: [],
          boundDevices: [],
        }
      : {
          totalSeats: 5,
          equivalentProCount: 5,
          monthlyDevicesUsed: 1,
          monthlyDevicesLimit: 2,
          activeDevicesUsed: 1,
          activeDevicesLimit: 2,
          unbindsRemaining: 1,
          usable5hPct: 84,
          usable7dPct: 72,
          hasActiveLease: true,
          autoSwitchEnabled: true,
          cycleExpiresAt: in25d,
          cycleDaysLeft: 25,
          cycleUsedCny: 128.4,
          combinedQuota: {
            accountCount: 1,
            quotaKnown: true,
            myUsable5hPct: 84,
            myUsable7dPct: 72,
            geminiUsable5hPct: 84,
            geminiUsable7dPct: 72,
            claudeUsable5hPct: 91,
            claudeUsable7dPct: 79,
            next5hResetAt: in3h,
            next7dResetAt: in5d,
            claude5hResetAt: in3h,
            claude7dResetAt: in5d,
            activeSeats: 5,
            totalAssignedSeats: 5,
          },
          assignedAccounts: [
            {
              index: 1,
              accountTag: "U20-••FC8D",
              provider: "antigravity",
              tierLabel: "Ultra 20",
              assignedSeats: 5,
              totalSeats: 20,
              reservedPct: 25,
              exclusive: false,
              status: "active",
              inUse: true,
              quotaKnown: true,
              myUsable5hPct: 84,
              myUsable7dPct: 72,
              geminiUsable5hPct: 84,
              geminiUsable7dPct: 72,
              claudeUsable5hPct: 91,
              claudeUsable7dPct: 79,
              window5hResetAt: in3h,
              window7dResetAt: in5d,
              claude5hResetAt: in3h,
              claude7dResetAt: in5d,
            },
          ],
          boundDevices: [
            {
              deviceTag: "MAC-••8A2E",
              deviceName: "MacBook Pro",
              deviceOs: "macOS",
              deviceOsVersion: "macOS 15.2",
              isOnline: true,
              locked: false,
            },
          ],
        },
  };
}

function loadInitialTheme(): ThemePref {
  try {
    if (isBrowserPreview()) {
      const t = new URLSearchParams(window.location.search).get("theme");
      if (t === "light" || t === "dark") return t;
    }
    const saved = localStorage.getItem("tako-switch-theme");
    if (saved === "light" || saved === "dark" || saved === "system") return saved;
  } catch {
    // ignore storage errors
  }
  return "system";
}

function loadInitialDensity(): UiDensity {
  try {
    const saved = localStorage.getItem("tako-switch-density");
    if (saved === "compact" || saved === "comfortable") return saved;
  } catch {
    // ignore storage errors
  }
  return "compact";
}

export default function App() {
  const [activeRoute, setActiveRoute] = useState<NavRoute>("overview");
  const [dashboard, setDashboard] = useState<DashboardPayload | null>(null);
  const [updatesMap, setUpdatesMap] = useState<Partial<Record<AppId, AppUpdateStatus>>>({});
  const [installProgress, setInstallProgress] = useState<
    Partial<Record<AppId, InstallProgressEvent>>
  >({});
  const [needsRestart, setNeedsRestart] = useState<Partial<Record<AppId, boolean>>>({});
  const [codexAuth, setCodexAuth] = useState<CodexLoginProbe | null>(null);
  const [codexAuthLoading, setCodexAuthLoading] = useState(false);
  const [codexSwitchError, setCodexSwitchError] = useState<string | null>(null);
  const [modelModalApp, setModelModalApp] = useState<AppId | null>(null);
  const [modelSquareTarget, setModelSquareTarget] = useState<ModelSquareTarget>("dsh-tako");
  const [announcements, setAnnouncements] = useState<TakoAnnouncement[]>([]);
  const [announcementsLoading, setAnnouncementsLoading] = useState(false);
  const [showAnnouncementDrawer, setShowAnnouncementDrawer] = useState(false);
  const [announcementDetail, setAnnouncementDetail] =
    useState<TakoAnnouncement | null>(null);
  const [announcementPopup, setAnnouncementPopup] =
    useState<TakoAnnouncement | null>(null);
  const [dismissedBannerIds, setDismissedBannerIds] = useState<Set<string>>(
    () => new Set(),
  );
  const announcementPopupShownRef = useRef(false);
  const lastAnnouncementBaseUrlRef = useRef<string | null>(null);

  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [busyApps, setBusyApps] = useState<Partial<Record<AppId, boolean>>>({});
  const [agyRecoveryStart, setAgyRecoveryStart] = useState<number | null>(null);
  const busyAppsRef = useRef<Partial<Record<AppId, boolean>>>({});
  const [cancellingApps, setCancellingApps] = useState<Partial<Record<AppId, boolean>>>({});
  const installProgressRef = useRef<Partial<Record<AppId, InstallProgressEvent>>>({});
  const installClearTimersRef = useRef<Partial<Record<AppId, number>>>({});
  const pendingExternalInstallRef = useRef<Set<AppId>>(new Set());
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
  const [fixingGateway, setFixingGateway] = useState(false);
  const [savingMcp, setSavingMcp] = useState(false);
  const [savingSettings, setSavingSettings] = useState(false);
  const [loggingIn, setLoggingIn] = useState(false);

  const [togglingChineseUi, setTogglingChineseUi] = useState(false);
  const togglingChineseUiRef = useRef(false);
  const [uiPatchProgress, setUiPatchProgress] = useState<UiPatchProgressEvent | null>(null);
  const [unpatchedPromptApps, setUnpatchedPromptApps] = useState<AppId[]>([]);
  const initialChinesePromptCheckedRef = useRef(false);
  const uiPatchClearTimerRef = useRef<number | null>(null);
  const uiPatchFloorRef = useRef<number>(0);
  const [permissionPrompts, setPermissionPrompts] = useState<UiPatchPermissionPrompt[]>([]);
  const [retryingPermission, setRetryingPermission] = useState(false);
  const permissionRetryRef = useRef<(() => Promise<void>) | null>(null);

  const [selfUpdate, setSelfUpdate] = useState<SelfUpdateInfo | null>(null);
  const [selfUpdateStatus, setSelfUpdateStatus] = useState<SelfUpdateStatus>("idle");
  const [selfUpdateProgress, setSelfUpdateProgress] = useState<SelfUpdateProgress | null>(null);
  const [selfUpdateError, setSelfUpdateError] = useState<string | null>(null);
  const [lastCheckedAt, setLastCheckedAt] = useState<string | null>(null);
  const lastCheckTsRef = useRef<number>(0);
  const updateCheckInFlightRef = useRef<boolean>(false);

  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [loginFallbackUrl, setLoginFallbackUrl] = useState<string | null>(null);
  const [loginLinkCopied, setLoginLinkCopied] = useState(false);
  const [statusNote, setStatusNote] = useState<string | null>(null);

  const [showKeyModal, setShowKeyModal] = useState(false);
  const [showRegisterModal, setShowRegisterModal] = useState(false);
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [apiKeyAliasInput, setApiKeyAliasInput] = useState("");
  const [activateNewKey, setActivateNewKey] = useState(true);
  const [switchingKeyId, setSwitchingKeyId] = useState<string | null>(null);
  const [pendingRemoveKey, setPendingRemoveKey] = useState<SavedKeySummary | null>(null);
  const [showChangelogModal, setShowChangelogModal] = useState(false);
  const [updatePreviewTarget, setUpdatePreviewTarget] =
    useState<UpdatePreviewTarget | null>(null);
  const [showFeedbackModal, setShowFeedbackModal] = useState(false);
  const [mcpInitialTab, setMcpInitialTab] = useState<McpToolKey | null>(null);
  const [edgeOneStatus, setEdgeOneStatus] = useState<EdgeOneStatus | null>(null);
  const [edgeOneSites, setEdgeOneSites] = useState<EdgeOneSiteRecord[]>([]);
  const [webPageAutoDeploy, setWebPageAutoDeploy] = useState(false);
  const [extensionTab, setExtensionTab] = useState<ExtensionTab>("mcp");
  const [extensionsSummary, setExtensionsSummary] = useState<ExtensionsSummary | null>(null);
  const [growthSummary, setGrowthSummary] = useState<GrowthSnapshot | null>(null);
  const [growthRefreshNonce, setGrowthRefreshNonce] = useState(0);
  const [growthAutoOpenPoster, setGrowthAutoOpenPoster] = useState(false);
  const growthSummarySeqRef = useRef(0);
  const [remoteHubAllowed, setRemoteHubAllowed] = useState(
    () => getCachedRemoteState()?.hubAllowed === true,
  );
  const prevRemoteAccountIdentityRef = useRef<string | null>(null);
  const remoteHubSeqRef = useRef(0);
  const [cloudSeats, setCloudSeats] = useState<CloudSeatsSnapshot | null>(null);
  const [cloudSeatsLoading, setCloudSeatsLoading] = useState(false);
  const [busyCloudSeatKey, setBusyCloudSeatKey] = useState<string | null>(null);
  const cloudSeatsSeqRef = useRef(0);
  const [ideSnapshot, setIdeSnapshot] = useState<IdePluginsSnapshot | null>(null);
  const [ideLoading, setIdeLoading] = useState(false);
  const [busyIdeKey, setBusyIdeKey] = useState<string | null>(null);
  const [needsIdeRestart, setNeedsIdeRestart] = useState<Partial<Record<IdeEditorId, boolean>>>({});
  const [ideFocusPluginId, setIdeFocusPluginId] = useState<IdePluginId | null>(null);
  const [cliSnapshot, setCliSnapshot] = useState<CliToolsSnapshot | null>(null);
  const [cliUpdates, setCliUpdates] = useState<Record<string, CliUpdateInfo> | null>(null);
  const [cliUpdatesCheckedAt, setCliUpdatesCheckedAt] = useState<number | null>(null);
  const [updateAllEntries, setUpdateAllEntries] = useState<CliToolUpdateEntry[] | null>(null);
  const [cliLoading, setCliLoading] = useState(false);
  const [busyCliKey, setBusyCliKey] = useState<string | null>(null);
  const [showModeGuide, setShowModeGuide] = useState(false);
  const [showNetworkDiagModal, setShowNetworkDiagModal] = useState(false);
  const [dismissedInitialGuide, setDismissedInitialGuide] = useState(false);
  const layoutSaveSeqRef = useRef(0);
  const extensionNavigationGuardRef = useRef<ExtensionNavigationGuard | null>(null);
  const onExtensionNavigationGuardChange = useCallback((guard: ExtensionNavigationGuard | null) => {
    extensionNavigationGuardRef.current = guard;
  }, []);
  const navigate = useCallback((route: NavRoute) => {
    const action = () => setActiveRoute(route);
    if (extensionNavigationGuardRef.current) extensionNavigationGuardRef.current(action); else action();
  }, []);
  const changeExtensionTab = useCallback((tab: ExtensionTab) => {
    const action = () => setExtensionTab(tab);
    if (extensionNavigationGuardRef.current) extensionNavigationGuardRef.current(action); else action();
  }, []);

  const [themePref, setThemePref] = useState<ThemePref>(loadInitialTheme);
  const [uiDensity, setUiDensity] = useState<UiDensity>(loadInitialDensity);
  const [headerScrolled, setHeaderScrolled] = useState(false);
  const mainScrollRef = useRef<HTMLElement | null>(null);
  const appearanceHydratedRef = useRef(false);
  const [systemDark, setSystemDark] = useState<boolean>(() =>
    typeof window !== "undefined" &&
    window.matchMedia?.("(prefers-color-scheme: dark)").matches,
  );
  const initialAutoCheckDone = useRef(false);
  const runningSyncInFlight = useRef(false);

  const isDark = themePref === "dark" || (themePref === "system" && systemDark);

  useEffect(() => {
    const mq = window.matchMedia?.("(prefers-color-scheme: dark)");
    if (!mq) return;
    const onChange = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

  const handleChangeTheme = useCallback((next: ThemePref) => {
    setThemePref(next);
    void api
      .saveSettings({ themePref: next })
      .then((saved) => {
        setDashboard((prev) => (prev ? { ...prev, state: saved } : prev));
      })
      .catch(() => {});
  }, []);

  const handleChangeDensity = useCallback((next: UiDensity) => {
    setUiDensity(next);
    void api
      .saveSettings({ uiDensity: next })
      .then((saved) => {
        setDashboard((prev) => (prev ? { ...prev, state: saved } : prev));
      })
      .catch(() => {});
  }, []);

  const toggleThemeQuick = useCallback(() => {
    handleChangeTheme(isDark ? "light" : "dark");
  }, [isDark, handleChangeTheme]);

  useEffect(() => {
    if (activeRoute === "overview") return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if (document.querySelector('[role="dialog"][aria-modal="true"]')) return;
      if (
        showKeyModal ||
        showRegisterModal ||
        showChangelogModal ||
        updatePreviewTarget !== null ||
        modelModalApp !== null ||
        permissionPrompts.length > 0
      ) {
        return;
      }
      // Let inputs or subpage drawers consume Escape first when focused
      const activeTag = document.activeElement?.tagName?.toLowerCase();
      if (activeTag === "input" || activeTag === "textarea") return;
      if (activeRoute === "mcp") return;
      navigate("overview");
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [activeRoute, showKeyModal, showRegisterModal, showChangelogModal, updatePreviewTarget, modelModalApp, permissionPrompts.length, navigate]);

  const selfUpdateNoteLines = useMemo(
    () => parseReleaseNotesLines(selfUpdate?.notes),
    [selfUpdate?.notes],
  );

  useEffect(() => {
    const root = document.documentElement;
    root.setAttribute("data-theme", isDark ? "dark" : "light");
    try {
      localStorage.setItem("tako-switch-theme", themePref);
    } catch {
      // ignore storage errors
    }
    void api.syncWindowTheme(themePref, isDark).catch(() => {});
  }, [themePref, isDark]);

  useEffect(() => {
    const root = document.documentElement;
    root.setAttribute("data-density", uiDensity);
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
      // ignore storage errors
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

  const showTransientNote = useCallback((msg: string) => {
    setStatusNote(msg);
    window.setTimeout(() => {
      setStatusNote((prev) => (prev === msg ? null : prev));
    }, 3000);
  }, []);

  const refreshEdgeOneSites = useCallback(async () => {
    try {
      const raw = await api.listEdgeOneSites();
      const list = Array.isArray(raw) ? raw : [];
      setEdgeOneSites(list);
      return list;
    } catch {
      return [];
    }
  }, []);

  const refreshEdgeOneStatus = useCallback(async (force = false) => {
    try {
      if (!force) {
        // Sub-millisecond cached read first so UI renders immediately without waiting for Node/CLI
        const cached = await api.getEdgeOneStatus(false, true);
        if (!cached || typeof cached !== "object") return null;
        setEdgeOneStatus(cached);
        if (cached.ready && cached.hasLocalCredentials && !cached.authenticated && !cached.cached) {
          void api
            .getEdgeOneStatus(false, false)
            .then((fresh) => {
              if (fresh && typeof fresh === "object") setEdgeOneStatus(fresh);
            })
            .catch(() => {});
        }
        return cached;
      }
      const fresh = await api.getEdgeOneStatus(true, false);
      if (!fresh || typeof fresh !== "object") return null;
      setEdgeOneStatus(fresh);
      return fresh;
    } catch {
      return null;
    }
  }, []);

  useEffect(() => {
    void refreshEdgeOneSites();
    void refreshEdgeOneStatus(false);
    let active = true;
    const unsubs: Array<() => void> = [];
    void listen("edgeone-status-updated", () => {
      if (active) void refreshEdgeOneStatus(false);
    }).then((u) => unsubs.push(u));
    void listen("edgeone-sites-changed", () => {
      if (active) void refreshEdgeOneSites();
    }).then((u) => unsubs.push(u));
    return () => {
      active = false;
      unsubs.forEach((fn) => fn());
    };
  }, [refreshEdgeOneSites, refreshEdgeOneStatus]);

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

  useEffect(() => {
    if (isBrowserPreview()) return;
    let cancelled = false;
    void api.getExtensionsSummary().then((summary) => {
      if (!cancelled) setExtensionsSummary(summary);
    }).catch((err: unknown) => {
      if (!cancelled) setErrorMsg(`读取扩展中心失败：${String(err)}`);
    });
    return () => { cancelled = true; };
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

  const loadIdePlugins = useCallback(async () => {
    setIdeLoading(true);
    try {
      const snap = await api.getIdePluginsSnapshot();
      setIdeSnapshot(snap);
      return snap;
    } catch {
      return null;
    } finally {
      setIdeLoading(false);
    }
  }, []);

  const loadCliTools = useCallback(async () => {
    setCliLoading(true);
    try {
      const snap = await api.getCliToolsSnapshot();
      setCliSnapshot(snap);
      return snap;
    } catch {
      return null;
    } finally {
      setCliLoading(false);
    }
  }, []);

  const loadDashboard = useCallback(async (refreshAccount: boolean) => {
    try {
      const data = await api.getDashboard(refreshAccount);
      setDashboard((prev) => {
        const sameKey =
          prev?.account.activeKeyId && data.account.activeKeyId
            ? prev.account.activeKeyId === data.account.activeKeyId
            : prev?.account.maskedKey === data.account.maskedKey;
        if (
          !refreshAccount &&
          prev?.account.loggedIn &&
          data.account.loggedIn &&
          sameKey &&
          !data.account.userName
        ) {
          return {
            ...data,
            account: {
              ...data.account,
              userName: prev.account.userName,
              keyName: data.account.keyName ?? prev.account.keyName,
              displayLabel: data.account.displayLabel ?? prev.account.displayLabel,
              planName: prev.account.planName,
              walletRemain: prev.account.walletRemain,
              walletUsed: prev.account.walletUsed,
              walletRemainUsd: prev.account.walletRemainUsd,
              walletUsedUsd: prev.account.walletUsedUsd,
              quota: prev.account.quota,
              accountMode: data.account.accountMode ?? prev.account.accountMode,
              usageScope: data.account.usageScope ?? prev.account.usageScope,
              referralEnabled: data.account.referralEnabled ?? prev.account.referralEnabled,
              tokenQuota: data.account.tokenQuota ?? prev.account.tokenQuota,
            },
          };
        }
        return data;
      });
      if (data.cachedUpdates && data.cachedUpdates.length > 0) {
        setUpdatesMap((prev) => {
          let changed = false;
          const next = { ...prev };
          for (const item of data.cachedUpdates!) {
            if (!next[item.appId]) {
              next[item.appId] = item;
              changed = true;
            }
          }
          return changed ? next : prev;
        });
      }
      setErrorMsg(null);
      return data;
    } catch (err) {
      if (isBrowserPreview()) {
        const params = new URLSearchParams(window.location.search);
        const preview = browserPreviewDashboard();
        const state = params.get("state") ?? "fusion";
        preview.apps = preview.apps.map((item) => {
          if (item.id !== "codex") return item;
          if (state === "tako" || state === "recover" || state === "recover-none") {
            return { ...item, mode: "tako", running: state === "recover" };
          }
          if (state === "official") return { ...item, mode: "official" };
          return { ...item, mode: "fusion" };
        });
        if (params.get("models") === "0" && preview.state.modelFilters?.codex) {
          preview.state.modelFilters.codex.enabledIds = [];
        }
        const previewMode = params.get("mode");
        if (previewMode === "simple" || previewMode === "developer") {
          preview.state.uiMode = previewMode;
          preview.state.uiModeSelected = true;
        }
        const previewSeats = browserPreviewCloudSeats(params);
        setDashboard(preview);
        setCloudSeats(previewSeats);
        setCodexAuth(browserPreviewAuth(params));
        setCodexAuthLoading(params.get("loading") === "1");
        setNeedsRestart((prev) => ({ ...prev, codex: params.get("restart") === "1" }));
        if (params.get("error") === "1") {
          setCodexSwitchError(
            "写入 ~/.codex/config.toml 失败（EACCES）。已全部回滚，没有写一半；官方登录和历史都没动。",
          );
        }
        // Route selection for browser preview screenshots & per-page E2E harnesses.
        const previewRoute = params.get("route");
        if (previewRoute === "cloud-seats") {
          setActiveRoute(previewSeats.allowed ? "cloud-seats" : "overview");
        } else if (
          previewRoute === "overview" ||
          previewRoute === "general" ||
          previewRoute === "mcp" ||
          previewRoute === "remote" ||
          previewRoute === "webpage" ||
          previewRoute === "extensions" ||
          previewRoute === "growth" ||
          previewRoute === "ide-plugins" ||
          previewRoute === "model-square" ||
          previewRoute === "claude" ||
          previewRoute === "codex" ||
          previewRoute === "antigravity" ||
          previewRoute === "workbuddy" ||
          previewRoute === "dsh-tako" ||
          (previewRoute && previewRoute.startsWith("cli:"))
        ) {
          setActiveRoute(previewRoute as NavRoute);
        } else {
          setActiveRoute("codex");
        }
        setErrorMsg(null);
        return preview;
      }
      setErrorMsg(String(err));
      return null;
    } finally {
      setLoading(false);
    }
  }, []);

  const loadAnnouncements = useCallback(async (forceRefresh = false) => {
    setAnnouncementsLoading(true);
    try {
      const items = await api.fetchTakoAnnouncements(forceRefresh);
      setAnnouncements(Array.isArray(items) ? items : []);
    } catch {
      // Announcements are decorative: never block the dashboard or surface errors.
      if (isBrowserPreview()) {
        setAnnouncements((prev) =>
          prev.length === 0 ? browserPreviewAnnouncements() : prev,
        );
      }
    } finally {
      setAnnouncementsLoading(false);
    }
  }, []);

  const currentBaseUrl = dashboard?.state.baseUrl?.trim() ?? "";

  useEffect(() => {
    if (!currentBaseUrl) {
      if (lastAnnouncementBaseUrlRef.current === null) {
        lastAnnouncementBaseUrlRef.current = "";
        void loadAnnouncements(false);
      }
      return;
    }
    if (lastAnnouncementBaseUrlRef.current === currentBaseUrl) return;
    const switchedHost =
      lastAnnouncementBaseUrlRef.current !== null &&
      lastAnnouncementBaseUrlRef.current !== "" &&
      lastAnnouncementBaseUrlRef.current !== currentBaseUrl;
    lastAnnouncementBaseUrlRef.current = currentBaseUrl;
    if (switchedHost) {
      announcementPopupShownRef.current = false;
      setDismissedBannerIds(new Set());
      setAnnouncementPopup(null);
    }
    void loadAnnouncements(switchedHost);
  }, [currentBaseUrl, loadAnnouncements]);

  const publishedAnnouncements = useMemo(
    () => announcements.filter((item) => isAnnouncementPublished(item)),
    [announcements],
  );

  const readAnnouncementIds = useMemo(
    () =>
      new Set(
        (dashboard?.state.readAnnouncementIds ?? [])
          .map((id) => id.trim().toLowerCase())
          .filter(Boolean),
      ),
    [dashboard?.state.readAnnouncementIds],
  );
  const unreadAnnouncements = useMemo(
    () =>
      dashboard
        ? publishedAnnouncements.filter(
            (item) => !isAnnouncementRead(item, readAnnouncementIds),
          )
        : [],
    [dashboard, publishedAnnouncements, readAnnouncementIds],
  );

  const markAnnouncementsRead = useCallback(async (ids: string[]) => {
    const clean = Array.from(
      new Set(ids.map((id) => id.trim().toLowerCase()).filter(Boolean)),
    );
    if (clean.length === 0) return;
    setDashboard((prev) => {
      if (!prev) return prev;
      const merged = new Set(
        (prev.state.readAnnouncementIds ?? [])
          .map((id) => id.trim().toLowerCase())
          .filter(Boolean),
      );
      clean.forEach((id) => merged.add(id));
      return {
        ...prev,
        state: { ...prev.state, readAnnouncementIds: Array.from(merged) },
      };
    });
    try {
      const nextState = await api.markAnnouncementsRead(clean);
      if (nextState && typeof nextState === "object") {
        setDashboard((prev) =>
          prev ? { ...prev, state: nextState } : prev,
        );
      }
    } catch {
      // Local optimistic ledger already suppresses repeats for this session.
    }
  }, []);

  const handleAnnouncementQuickAction = useCallback(
    (action: TakoAnnouncementAction) => {
      setShowAnnouncementDrawer(false);
      setAnnouncementDetail(null);
      setAnnouncementPopup(null);
      const url = action.url?.trim() ?? "";
      if (url && /^https?:\/\//i.test(url)) {
        try {
          if (isTauri()) {
            void api.openUrl(url);
            return;
          }
        } catch {
          // Fall through to browser window.open.
        }
        window.open(url, "_blank", "noopener,noreferrer");
        return;
      }
      const harnesses = (action.targetHarnesses ?? []).map((h) =>
        h.trim().toLowerCase(),
      );
      const mappedApp: AppId = harnesses.includes("claude")
        ? "claude"
        : harnesses.includes("codex")
          ? "codex"
          : harnesses.includes("antigravity")
            ? "antigravity"
            : harnesses.includes("workbuddy")
              ? "workbuddy"
              : "dsh-tako";
      setModelSquareTarget(mappedApp);
      setModelModalApp(mappedApp);
    },
    [],
  );

  useEffect(() => {
    if (announcementPopupShownRef.current) return;
    // Wait for the dashboard so the persisted read ledger is available, and do
    // not interrupt unauthenticated first-launch onboarding with popups.
    if (!dashboard) return;
    if (!dashboard.account.loggedIn && !isBrowserPreview()) return;
    if (publishedAnnouncements.length === 0) return;
    const popup = publishedAnnouncements.find((item) =>
      isAnnouncementPopupEligible(item, readAnnouncementIds),
    );
    if (popup) {
      announcementPopupShownRef.current = true;
      setAnnouncementPopup(popup);
    }
  }, [dashboard, publishedAnnouncements, readAnnouncementIds]);

  const bannerAnnouncement = useMemo(
    () =>
      unreadAnnouncements.find(
        (item) => !dismissedBannerIds.has(announcementReadKey(item)),
      ) ?? null,
    [unreadAnnouncements, dismissedBannerIds],
  );

  const applySelfUpdateCheckResult = useCallback((res: SelfUpdateCheckResult) => {
    setSelfUpdateError(null);
    if (res.available && res.version) {
      setSelfUpdate({
        version: res.version,
        notes: res.notes,
        source: res.source,
      });
      setSelfUpdateStatus((prev) =>
        prev === "downloading" || prev === "installing" ? prev : "available",
      );
    } else {
      setSelfUpdate(null);
      setSelfUpdateStatus((prev) =>
        prev === "downloading" || prev === "installing" ? prev : "latest",
      );
    }
  }, []);

  const runUpdateChecks = useCallback(
    async (silent = false) => {
      if (updateCheckInFlightRef.current) return;
      updateCheckInFlightRef.current = true;
      lastCheckTsRef.current = Date.now();
      setCheckingUpdates(true);
      if (!silent) {
        setSelfUpdateStatus((prev) =>
          prev === "downloading" || prev === "installing" ? prev : "checking",
        );
        setSelfUpdateError(null);
      }

      try {
        const [manifestRes, selfRes] = await Promise.allSettled([
          api.checkAppUpdates(),
          api.checkSelfUpdateSmart(),
        ]);

        if (manifestRes.status === "fulfilled") {
          const map: Partial<Record<AppId, AppUpdateStatus>> = {};
          for (const item of manifestRes.value.updates) {
            map[item.appId] = item;
          }
          setUpdatesMap(map);
        } else if (!silent) {
          setErrorMsg(`检查客户端更新失败：${String(manifestRes.reason)}`);
        }

        if (selfRes.status === "fulfilled") {
          applySelfUpdateCheckResult(selfRes.value);
        } else {
          setSelfUpdateStatus((prev) => {
            if (prev === "downloading" || prev === "installing") return prev;
            return silent ? "idle" : "error";
          });
          if (!silent) {
            setSelfUpdateError(String(selfRes.reason));
          }
        }

        lastCheckTsRef.current = Date.now();
        setLastCheckedAt(formatTimeHHMM());
        if (!silent) {
          const selfAvail =
            selfRes.status === "fulfilled" && Boolean(selfRes.value.available);
          const appUpdCount =
            manifestRes.status === "fulfilled"
              ? manifestRes.value.updates.filter((u) => u.installed && u.hasUpdate).length
              : 0;
          const totalAvail = (selfAvail ? 1 : 0) + appUpdCount;
          if (totalAvail > 0) {
            showTransientNote(`检测到 ${totalAvail} 项可用更新`);
          } else if (
            manifestRes.status === "fulfilled" &&
            selfRes.status === "fulfilled"
          ) {
            showTransientNote("当前已是最新版本");
          }
        }
      } finally {
        updateCheckInFlightRef.current = false;
        setCheckingUpdates(false);
      }
    },
    [applySelfUpdateCheckResult, showTransientNote],
  );

  useEffect(() => {
    let disposed = false;

    void loadIdePlugins();
    void loadCliTools();
    void loadDashboard(false).then((data) => {
      if (disposed || !data) return;
      if (data.account.loggedIn) {
        void loadDashboard(true);
      }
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
        if (unpatchedIds.length > 0) {
          setUnpatchedPromptApps(unpatchedIds);
        }
      }
      if (data.state.autoCheckUpdates && !initialAutoCheckDone.current) {
        initialAutoCheckDone.current = true;
        void runUpdateChecks(true);
      }
    });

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
        clearInstallProgress(
          payload.appId,
          payload.stage === "cancelled" ? 500 : 1200,
        );
        void loadDashboard(false);
      }
    });

    const unlistenSelfProgressPromise = listen<SelfUpdateProgressEvent>(
      "self-update-progress",
      (event) => {
        const { stage, downloaded, total } = event.payload;
        if (stage === "started") {
          setSelfUpdateStatus("downloading");
          setSelfUpdateProgress({ downloaded: 0, total, percent: 4 });
        } else if (stage === "progress") {
          const pct =
            total && total > 0
              ? Math.min(96, Math.max(4, Math.round((downloaded / total) * 96)))
              : Math.min(90, Math.round(4 + downloaded / 524_288));
          setSelfUpdateStatus("downloading");
          setSelfUpdateProgress({ downloaded, total, percent: pct });
        } else if (stage === "finished") {
          setSelfUpdateStatus("installing");
          setSelfUpdateProgress({
            downloaded,
            total: total ?? downloaded,
            percent: 100,
          });
        }
      },
    );

    const unlistenSelfStatusPromise = listen<SelfUpdateCheckResult>(
      "self-update-status",
      (event) => {
        applySelfUpdateCheckResult(event.payload);
        lastCheckTsRef.current = Date.now();
        setLastCheckedAt(formatTimeHHMM());
      },
    );

    const unlistenStatePromise = listen("state-changed", () => {
      void loadDashboard(false);
      void loadIdePlugins();
    });

    const unlistenUpdatesPromise = listen("request-check-updates", () => {
      void runUpdateChecks(false);
    });

    const unlistenAccountPromise = listen<AccountStatus>("account-updated", (event) => {
      const nextAccount = event.payload;
      setDashboard((prev) => (prev ? { ...prev, account: nextAccount } : prev));
    });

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
      disposed = true;
      for (const timerId of Object.values(installClearTimersRef.current)) {
        if (timerId !== undefined) {
          window.clearTimeout(timerId);
        }
      }
      installClearTimersRef.current = {};
      if (uiPatchClearTimerRef.current !== null) {
        window.clearTimeout(uiPatchClearTimerRef.current);
        uiPatchClearTimerRef.current = null;
      }
      void unlistenProgressPromise.then((fn) => fn());
      void unlistenSelfProgressPromise.then((fn) => fn());
      void unlistenSelfStatusPromise.then((fn) => fn());
      void unlistenStatePromise.then((fn) => fn());
      void unlistenUpdatesPromise.then((fn) => fn());
      void unlistenAccountPromise.then((fn) => fn());
      void unlistenUiPatchProgressPromise.then((fn) => fn());
      void unlistenUiPatchAutoSyncedPromise.then((fn) => fn());
    };
  }, [
    applySelfUpdateCheckResult,
    clearInstallProgress,
    loadDashboard,
    loadIdePlugins,
    runUpdateChecks,
    setInstallProgressForApp,
    showTransientNote,
  ]);

  // Smoothly advance visual progress between Rust milestones so ASAR repack & codesign never feel frozen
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
      setUiPatchProgress((prev) =>
        advanceUiPatchProgress(prev, uiPatchFloorRef.current, ticks),
      );
    }, 380);
    return () => window.clearInterval(timer);
  }, [uiPatchProgress?.scope, uiPatchProgress?.action, uiPatchProgress?.stage]);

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
      // ignore transient polling errors
    } finally {
      runningSyncInFlight.current = false;
    }
  }, []);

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
              if (app.install.installed) {
                pendingExternalInstallRef.current.delete(app.id);
              }
            }
          });
        }
      }
    };
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") {
        void syncRunningStates();
      }
    }, 2500);
    const updateTimer = autoCheck
      ? window.setInterval(() => {
          void runUpdateChecks(true);
        }, SELF_UPDATE_INTERVAL_MS)
      : null;
    window.addEventListener("focus", onFocusOrVisible);
    document.addEventListener("visibilitychange", onFocusOrVisible);
    return () => {
      window.clearInterval(timer);
      if (updateTimer !== null) {
        window.clearInterval(updateTimer);
      }
      window.removeEventListener("focus", onFocusOrVisible);
      document.removeEventListener("visibilitychange", onFocusOrVisible);
    };
  }, [dashboard?.state.autoCheckUpdates, loadDashboard, runUpdateChecks, syncRunningStates]);

  const growthAccountIdentity = dashboard?.account.loggedIn
    ? `${dashboard.account.activeKeyId ?? ""}|${dashboard.account.maskedKey ?? ""}|${dashboard.account.growthSupported === false ? "0" : "1"}|${dashboard.account.accountMode ?? ""}`
    : "logged_out";

  const refreshGrowthSummary = useCallback(async () => {
    const seq = ++growthSummarySeqRef.current;
    if (!dashboard?.account.loggedIn) {
      setGrowthSummary(null);
      return;
    }
    if (dashboard.account.growthSupported === false) {
      setGrowthSummary({
        supported: false,
        accountKey: null,
        fetchedAtUnix: 0,
        stale: false,
        usage: null,
        referral: null,
        error: null,
      });
      return;
    }
    try {
      const snap = await api.getGrowthSummary();
      if (growthSummarySeqRef.current !== seq) return;
      setGrowthSummary(snap);
    } catch {
      // Keep topbar/overview clean if summary fails silently
    }
  }, [dashboard?.account.loggedIn, dashboard?.account.growthSupported]);

  useEffect(() => {
    setGrowthSummary(null);
    void refreshGrowthSummary();
  }, [growthAccountIdentity, refreshGrowthSummary]);

  const refreshCloudSeats = useCallback(async () => {
    const seq = ++cloudSeatsSeqRef.current;
    if (isBrowserPreview()) {
      setCloudSeats(browserPreviewCloudSeats(new URLSearchParams(window.location.search)));
      return;
    }
    if (!dashboard?.account.loggedIn) {
      setCloudSeats(null);
      return;
    }
    setCloudSeatsLoading(true);
    try {
      const snap = await api.getCloudSeatsSnapshot();
      if (cloudSeatsSeqRef.current !== seq) return;
      setCloudSeats(snap.allowed ? snap : { ...snap, allowed: false });
    } catch {
      if (cloudSeatsSeqRef.current !== seq) return;
      setCloudSeats(null);
    } finally {
      if (cloudSeatsSeqRef.current === seq) {
        setCloudSeatsLoading(false);
      }
    }
  }, [dashboard?.account.loggedIn]);

  useEffect(() => {
    if (isBrowserPreview()) return;
    setCloudSeats(null);
    void refreshCloudSeats();
  }, [growthAccountIdentity, refreshCloudSeats]);

  useEffect(() => {
    if (activeRoute === "cloud-seats" && cloudSeats?.allowed !== true) {
      setActiveRoute("overview");
    }
  }, [activeRoute, cloudSeats?.allowed]);

  const remoteAccountIdentity = dashboard?.account.loggedIn
    ? `${dashboard.account.activeKeyId ?? ""}|${dashboard.account.maskedKey ?? ""}|${dashboard.state.baseUrl ?? ""}`
    : "logged_out";

  useEffect(() => {
    return subscribeRemoteState((next) => {
      if (!next) {
        setRemoteHubAllowed(false);
        return;
      }
      setRemoteHubAllowed(next.hubAllowed === true);
    });
  }, []);

  const refreshRemoteHubAccess = useCallback(
    async (forceRefresh = false, loggedInOverride?: boolean) => {
      const seq = ++remoteHubSeqRef.current;
      const isLoggedIn = loggedInOverride ?? Boolean(dashboard?.account.loggedIn);
      if (!isLoggedIn) {
        clearCachedRemoteState();
        setRemoteHubAllowed(false);
        return;
      }
      try {
        const state = await refreshRemoteState({
          force: forceRefresh,
          silent: !forceRefresh,
        });
        if (remoteHubSeqRef.current !== seq) return;
        setRemoteHubAllowed(state.hubAllowed === true);
      } catch (err) {
        if (isRemoteStateStaleError(err)) return;
        if (remoteHubSeqRef.current !== seq) return;
        // 偶发异常时若此前已确认允许，保持入口可见不闪没
        setRemoteHubAllowed((prev) => prev || getCachedRemoteState()?.hubAllowed === true);
      }
    },
    [dashboard?.account.loggedIn],
  );

  const handleRemoteHubAccessRevoked = useCallback(() => {
    remoteHubSeqRef.current += 1;
    setRemoteHubAllowed(false);
  }, []);

  useEffect(() => {
    const prevIdentity = prevRemoteAccountIdentityRef.current;
    prevRemoteAccountIdentityRef.current = remoteAccountIdentity;
    if (prevIdentity !== null && prevIdentity !== remoteAccountIdentity) {
      remoteHubSeqRef.current += 1;
      clearCachedRemoteState();
      setRemoteHubAllowed(false);
    }
    if (!dashboard?.account.loggedIn) return;
    void refreshRemoteHubAccess(false, true);
  }, [remoteAccountIdentity, dashboard?.account.loggedIn, refreshRemoteHubAccess]);

  useEffect(() => {
    if (activeRoute === "remote" && !remoteHubAllowed) {
      navigate("overview");
    }
  }, [activeRoute, remoteHubAllowed, navigate]);

  const handleLaunchCloudSeat = useCallback(
    async (target: CloudSeatLaunchTarget, accountCode?: string | null) => {
      const key = `${target}:${accountCode ?? "auto"}`;
      if (busyCloudSeatKey !== null) return;
      if (isBrowserPreview()) {
        const label =
          target === "ide"
            ? "Antigravity IDE 云端坐席"
            : target === "hub"
              ? "Antigravity Hub 桌面云端坐席"
              : target === "tui"
                ? "终端坐席 TUI"
                : "Antigravity CLI 云端坐席";
        showTransientNote(
          `预览模式：已触发启动 ${label}${accountCode ? ` (${maskAccountCode(accountCode)})` : ""}`,
        );
        return;
      }
      setBusyCloudSeatKey(key);
      setErrorMsg(null);
      try {
        const msg = await api.launchCloudSeatSession(target, accountCode ?? null);
        showTransientNote(scrubCloudSeatText(msg));
        window.setTimeout(() => {
          void refreshCloudSeats();
        }, 1200);
      } catch (err) {
        setErrorMsg(
          scrubCloudSeatText(err instanceof Error ? err.message : String(err)),
        );
      } finally {
        setBusyCloudSeatKey(null);
      }
    },
    [busyCloudSeatKey, refreshCloudSeats],
  );

  const handleCloudSeatAction = useCallback(
    async (action: CloudSeatActionKind, accountCode?: string | null) => {
      const key = `${action}:${accountCode ?? "auto"}`;
      if (busyCloudSeatKey !== null) return;
      if (isBrowserPreview()) {
        showTransientNote(
          action === "release"
            ? "预览模式：已归还坐席并还原个人号"
            : `预览模式：已热切至${accountCode ? maskAccountCode(accountCode) : "高额度节点"}`,
        );
        return;
      }
      setBusyCloudSeatKey(key);
      setErrorMsg(null);
      try {
        const msg = await api.runCloudSeatAction(action, accountCode ?? null);
        showTransientNote(scrubCloudSeatText(msg));
        await refreshCloudSeats();
      } catch (err) {
        setErrorMsg(
          scrubCloudSeatText(err instanceof Error ? err.message : String(err)),
        );
      } finally {
        setBusyCloudSeatKey(null);
      }
    },
    [busyCloudSeatKey, refreshCloudSeats],
  );

  const handleRefresh = async () => {
    setRefreshing(true);
    const tasks: Promise<unknown>[] = [
      loadDashboard(true),
      loadIdePlugins(),
      loadCliTools(),
      runUpdateChecks(false),
    ];
    if (activeRoute === "growth") {
      setGrowthRefreshNonce((n) => n + 1);
    } else if (dashboard?.account.loggedIn) {
      tasks.push(refreshGrowthSummary());
    }
    if (dashboard?.account.loggedIn) {
      tasks.push(refreshCloudSeats());
      tasks.push(refreshRemoteHubAccess(true, true));
    } else {
      remoteHubSeqRef.current += 1;
      clearCachedRemoteState();
      setRemoteHubAllowed(false);
    }
    await Promise.all(tasks);
    setRefreshing(false);
    showTransientNote("状态与版本信息已刷新");
  };

  const handleEnsureGateway = async () => {
    if (fixingGateway) return;
    setFixingGateway(true);
    try {
      const ok = await api.ensureLocalGateway();
      await Promise.all([loadDashboard(false), loadIdePlugins(), loadCliTools()]);
      if (ok) {
        showTransientNote("本地统一网关已就绪");
      } else {
        setErrorMsg("本地统一网关未能启动，请检查本地端口是否被其他程序占用");
      }
    } catch (err) {
      setErrorMsg(`拉起本地网关失败：${String(err)}`);
    } finally {
      setFixingGateway(false);
    }
  };

  const handleOAuthLogin = async () => {
    setLoggingIn(true);
    setErrorMsg(null);
    setLoginFallbackUrl(null);
    const prevRemoteIdentity = remoteAccountIdentity;
    try {
      await api.loginOAuth();
      const data = await loadDashboard(true);
      const nextRemoteIdentity = data?.account.loggedIn
        ? `${data.account.activeKeyId ?? ""}|${data.account.maskedKey ?? ""}|${data.state.baseUrl ?? ""}`
        : "logged_out";
      if (data?.account.loggedIn && nextRemoteIdentity === prevRemoteIdentity) {
        void refreshRemoteHubAccess(true, true);
      }
      showTransientNote("Tako 账号已登录");
    } catch (err) {
      const raw = String(err);
      const manualUrl = manualUrlFromError(raw);
      setLoginFallbackUrl(manualUrl);
      setLoginLinkCopied(false);
      setErrorMsg(
        manualUrl
          ? "未能自动唤起浏览器。请复制链接，粘贴到 Chrome 或 Edge 打开；本机登录回调会继续等待约 3 分钟"
          : `登录失败：${displayErrorText(raw)}`,
      );
    } finally {
      setLoggingIn(false);
    }
  };

  const handleOpenKeyModal = () => {
    setApiKeyInput("");
    setApiKeyAliasInput("");
    setActivateNewKey(true);
    setShowKeyModal(true);
  };

  const handleKeyLogin = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = apiKeyInput.trim();
    if (!trimmed) return;
    const trimmedAlias = apiKeyAliasInput.trim() || null;
    const wasLoggedIn = Boolean(dashboard?.account.loggedIn);
    const shouldActivate = wasLoggedIn ? activateNewKey : true;
    setLoggingIn(true);
    setErrorMsg(null);
    try {
      const updatedAccount = await api.addSavedKey(trimmed, trimmedAlias, shouldActivate);
      setApiKeyInput("");
      setApiKeyAliasInput("");
      setActivateNewKey(true);
      setShowKeyModal(false);
      setDashboard((prev) => (prev ? { ...prev, account: updatedAccount } : prev));
      await loadDashboard(false);
      const label = updatedAccount.displayLabel ?? updatedAccount.maskedKey ?? "新密钥";
      showTransientNote(
        shouldActivate
          ? wasLoggedIn
            ? `已添加并切换到 ${label}（本地网关即时生效）`
            : `已登录：${label}`
          : "已添加到本地密钥列表",
      );
    } catch (err) {
      setErrorMsg(`Key 验证失败：${String(err)}`);
    } finally {
      setLoggingIn(false);
    }
  };

  const handleSwitchSavedKey = async (keyId: string) => {
    if (switchingKeyId) return;
    setSwitchingKeyId(keyId);
    setErrorMsg(null);
    try {
      const updatedAccount = await api.switchSavedKey(keyId);
      setDashboard((prev) => (prev ? { ...prev, account: updatedAccount } : prev));
      await loadDashboard(false);
      const label = updatedAccount.displayLabel ?? updatedAccount.maskedKey ?? "已选密钥";
      showTransientNote(`已切换密钥：${label}（本地网关即时生效）`);
    } catch (err) {
      setErrorMsg(`切换密钥失败：${String(err)}`);
    } finally {
      setSwitchingKeyId(null);
    }
  };

  useEffect(() => {
    if (!pendingRemoveKey) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !switchingKeyId) {
        setPendingRemoveKey(null);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [pendingRemoveKey, switchingKeyId]);

  const handleRequestRemoveSavedKey = (keyId: string) => {
    if (switchingKeyId) return;
    const target = dashboard?.account.savedKeys?.find((item) => item.id === keyId);
    if (!target) return;
    setPendingRemoveKey(target);
  };

  const handleConfirmRemoveSavedKey = async () => {
    if (!pendingRemoveKey || switchingKeyId) return;
    const keyId = pendingRemoveKey.id;
    setSwitchingKeyId(keyId);
    setErrorMsg(null);
    try {
      const updatedAccount = await api.removeSavedKey(keyId);
      setDashboard((prev) => (prev ? { ...prev, account: updatedAccount } : prev));
      setPendingRemoveKey(null);
      await loadDashboard(false);
      showTransientNote(
        updatedAccount.loggedIn && updatedAccount.displayLabel
          ? `已移除密钥，当前使用 ${updatedAccount.displayLabel}`
          : "已从本地列表移除密钥",
      );
    } catch (err) {
      setErrorMsg(`移除密钥失败：${String(err)}`);
    } finally {
      setSwitchingKeyId(null);
    }
  };

  const handleRenameSavedKeyAlias = async (keyId: string, alias: string | null) => {
    setErrorMsg(null);
    try {
      const updatedAccount = await api.renameSavedKeyAlias(keyId, alias);
      setDashboard((prev) => (prev ? { ...prev, account: updatedAccount } : prev));
      showTransientNote(alias ? `备注已更新为「${alias}」` : "已清除本地备注");
    } catch (err) {
      setErrorMsg(`更新备注失败：${String(err)}`);
    }
  };

  const handleLogout = async () => {
    try {
      growthSummarySeqRef.current += 1;
      setGrowthSummary(null);
      cloudSeatsSeqRef.current += 1;
      setCloudSeats(null);
      remoteHubSeqRef.current += 1;
      clearCachedRemoteState();
      setRemoteHubAllowed(false);
      const updatedAccount = await api.logoutAccount();
      setDashboard((prev) => (prev ? { ...prev, account: updatedAccount } : prev));
      await loadDashboard(false);
      const keptCount = updatedAccount.savedKeys?.length ?? 0;
      showTransientNote(
        keptCount > 0
          ? `已退出当前密钥（本地保留 ${keptCount} 把密钥，可随时重新启用）`
          : "已退出当前账号",
      );
    } catch (err) {
      setErrorMsg(String(err));
    }
  };

  const handleSetMode = async (app: AppSnapshot, mode: AppMode): Promise<boolean> => {
    const pendingAutoTako =
      Boolean(dashboard?.account.loggedIn) &&
      app.mode === "official" &&
      !(dashboard?.state.explicitOfficialApps ?? []).includes(app.id);
    if ((app.mode === mode && !pendingAutoTako) || busyAppsRef.current[app.id]) return true;
    setAppBusy(app.id, true);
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
          state: {
            ...prev.state,
            explicitOfficialApps: nextExplicit,
          },
          apps: prev.apps.map((item) => (item.id === app.id ? updated : item)),
        };
      });
      if (app.id === "codex" || app.id === "antigravity") {
        void loadIdePlugins();
      }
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
        if (activeRoute !== "codex") {
          setErrorMsg(message);
        }
      } else {
        setErrorMsg(message);
      }
      return false;
    } finally {
      setAppBusy(app.id, false);
    }
  };

  const handleRecoverCodexAuth = async () => {
    if (busyAppsRef.current.codex) return;
    setAppBusy("codex", true);
    setCodexSwitchError(null);
    try {
      const updated = await api.codexRecoverOfficialAuth();
      setDashboard((prev) =>
        prev
          ? {
              ...prev,
              apps: prev.apps.map((item) => (item.id === "codex" ? updated : item)),
            }
          : prev,
      );
      setNeedsRestart((prev) => ({ ...prev, codex: true }));
      await refreshCodexAuth();
      showTransientNote("已找回官方账号，并切到融合模式");
    } catch (err) {
      setCodexSwitchError(String(err));
    } finally {
      setAppBusy("codex", false);
    }
  };

  const handleCloseApp = async (appId: AppId) => {
    if (busyAppsRef.current[appId]) return;
    setAppBusy(appId, true);
    setErrorMsg(null);
    try {
      const updated = await api.closeApp(appId);
      setNeedsRestart((prev) => ({ ...prev, [appId]: false }));
      setDashboard((prev) =>
        prev
          ? {
              ...prev,
              apps: prev.apps.map((item) => (item.id === appId ? updated : item)),
            }
          : prev,
      );
      showTransientNote(`${APP_DISPLAY_NAMES[appId]} 已关闭`);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setAppBusy(appId, false);
    }
  };

  const handleRestartApp = async (appId: AppId) => {
    if (busyAppsRef.current[appId]) return;
    setAppBusy(appId, true);
    setErrorMsg(null);
    const prevMode = dashboard?.apps.find((a) => a.id === appId)?.mode;
    try {
      const updated = await api.restartApp(appId);
      setNeedsRestart((prev) => ({ ...prev, [appId]: false }));
      setDashboard((prev) =>
        prev
          ? {
              ...prev,
              apps: prev.apps.map((item) => (item.id === appId ? updated : item)),
            }
          : prev,
      );
      if (prevMode === "official" && updated.mode === "tako") {
        showTransientNote(`已自动切至 Tako 模式并重启 ${APP_DISPLAY_NAMES[appId]}`);
      } else {
        showTransientNote(`${APP_DISPLAY_NAMES[appId]} 已重启`);
      }
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setAppBusy(appId, false);
    }
  };

  const handleLaunchApp = async (appId: AppId, recoverAgySince?: number) => {
    if (busyAppsRef.current[appId]) return;
    setAppBusy(appId, true);
    setErrorMsg(null);
    const prevMode = dashboard?.apps.find((a) => a.id === appId)?.mode;
    try {
      const updated = await api.launchApp(appId, recoverAgySince);
      setNeedsRestart((prev) => ({ ...prev, [appId]: false }));
      setDashboard((prev) =>
        prev
          ? {
              ...prev,
              apps: prev.apps.map((item) => (item.id === appId ? updated : item)),
            }
          : prev,
      );
      if (prevMode === "official" && updated.mode === "tako") {
        showTransientNote(`已自动切至 Tako 模式并启动 ${APP_DISPLAY_NAMES[appId]}`);
      }
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setAppBusy(appId, false);
    }
  };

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
          ? {
              ...prev,
              apps: prev.apps.map((item) => (item.id === appId ? outcome.snapshot : item)),
            }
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
      if (!outcome.snapshot.install.installed) {
        void loadDashboard(false);
      }
      await runUpdateChecks(true);
      if (!options?.quiet) {
        showTransientNote(`${APP_DISPLAY_NAMES[appId]} 安装更新完成`);
      }
      return true;
    } catch (err) {
      const msg = String(err);
      if (msg.includes("已取消下载")) {
        clearInstallProgress(appId, 500);
        if (!options?.quiet) {
          showTransientNote(`已取消 ${APP_DISPLAY_NAMES[appId]} 下载`);
        }
      } else {
        if (
          installProgressRef.current[appId] &&
          !isTerminalInstallStage(installProgressRef.current[appId]!.stage)
        ) {
          setInstallProgressForApp(appId, {
            appId,
            stage: "error",
            percent: 0,
            message: msg,
          });
        }
        clearInstallProgress(appId, 1200);
        if (isExternalInstallerHandoffError(msg)) {
          pendingExternalInstallRef.current.add(appId);
        }
        setErrorMsg(msg);
      }
      return false;
    } finally {
      setAppCancelling(appId, false);
      setAppBusy(appId, false);
    }
  };

  const handleCancelAppInstall = async (appId: AppId) => {
    setAppCancelling(appId, true);
    try {
      await api.cancelAppInstall(appId);
    } catch {
      // ignore cancel race
    }
  };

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
      activeRoute !== "overview" &&
      activeRoute !== "general" &&
      activeRoute !== "remote" &&
      activeRoute !== "mcp" &&
      activeRoute !== "webpage" &&
      activeRoute !== "extensions" &&
      activeRoute !== "growth" &&
      activeRoute !== "ide-plugins" &&
      activeRoute !== "model-square" &&
      activeRoute !== "cloud-seats" &&
      !isCliDetailRoute(activeRoute) &&
      hiddenAppsSet.has(activeRoute)
    ) {
      setActiveRoute("overview");
    }
  }, [activeRoute, hiddenAppsSet]);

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
      const runningTargets = nextDashboard.apps.filter(
        (a) => a.id !== "dsh-tako" && a.running,
      );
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
        a.id !== "dsh-tako" &&
        a.id !== "workbuddy" &&
        a.install.installed &&
        !a.chineseConfigured,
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
          ? {
              ...prev,
              apps: prev.apps.map((item) => (item.id === app.id ? updated : item)),
            }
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
          ? {
              ...prev,
              apps: prev.apps.map((item) => (item.id === app.id ? updated : item)),
            }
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

  const handleSaveSettingsPatch = async (patch: SettingsPatch, note?: string) => {
    const contextPatch = "maxContextWindow" in patch || "seriesOverrides" in patch || "modelOverrides" in patch;
    if (!dashboard || savingSettings) {
      if (contextPatch) throw new Error("设置正在同步，请稍后重试");
      return;
    }
    setSavingSettings(true);
    setErrorMsg(null);
    try {
      const { contextSync, ...saved } = await api.saveSettings(patch);
      setDashboard((prev) => (prev ? { ...prev, state: saved } : prev));
      if (
        (patch.proxyMode !== undefined ||
          patch.bypassSystemProxy !== undefined ||
          patch.baseUrl !== undefined) &&
        dashboard.account.loggedIn
      ) {
        void refreshRemoteHubAccess(true, true);
      }
      if (contextSync?.codexUpdated && dashboard.apps.some((app) => app.id === "codex" && app.running)) {
        setNeedsRestart((prev) => ({ ...prev, codex: true }));
      }
      if (
        patch.workbuddyDefaultModel !== undefined &&
        dashboard.apps.find((a) => a.id === "workbuddy")?.running
      ) {
        setNeedsRestart((prev) => ({ ...prev, workbuddy: true }));
      }
      if (
        patch.claudeWorkspaceMode !== undefined &&
        dashboard.apps.find((a) => a.id === "claude")?.running
      ) {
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
            ...(patch.homeEntryOrder !== undefined
              ? { homeEntryOrder: patch.homeEntryOrder }
              : {}),
            ...(patch.desktopAppOrder !== undefined
              ? { desktopAppOrder: patch.desktopAppOrder }
              : {}),
            ...(patch.idePluginOrder !== undefined
              ? { idePluginOrder: patch.idePluginOrder }
              : {}),
            ...(patch.selectedIdeEditor !== undefined
              ? { selectedIdeEditor: patch.selectedIdeEditor }
              : {}),
            ...(patch.uiMode !== undefined ? { uiMode: patch.uiMode } : {}),
            ...(patch.uiModeSelected !== undefined
              ? { uiModeSelected: patch.uiModeSelected }
              : {}),
            ...(patch.preferredTerminal !== undefined
              ? { preferredTerminal: patch.preferredTerminal }
              : {}),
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
    [showTransientNote],
  );

  const handleSetIdePluginMode = async (
    editorId: IdeEditorId,
    pluginId: IdePluginId,
    mode: AppMode,
  ) => {
    const key = `${editorId}:${pluginId}:mode`;
    if (busyIdeKey) return;
    setBusyIdeKey(key);
    setErrorMsg(null);
    try {
      const outcome = await api.setIdePluginMode(editorId, pluginId, mode);
      setIdeSnapshot(outcome.snapshot);
      if (outcome.needsEditorRestart) {
        setNeedsIdeRestart((prev) => ({ ...prev, [editorId]: true }));
      }
      if (pluginId === "codex" || pluginId === "antigravity" || outcome.snapshot.localGatewayHealthy) {
        void loadDashboard(false);
      }
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(`切换 IDE 插件模式失败：${String(err)}`);
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleBatchClaudeCodeMode = async (mode: AppMode) => {
    if (busyIdeKey) return;
    setBusyIdeKey("batch:claude-code");
    setErrorMsg(null);
    try {
      const res = await api.applyIdeClaudeCodeAllEditors(mode);
      setIdeSnapshot(res.snapshot);
      const runningApplied = res.snapshot.editors
        .filter((ed) => res.appliedEditors.includes(ed.id) && ed.running)
        .map((ed) => ed.id);
      if (runningApplied.length > 0) {
        setNeedsIdeRestart((prev) => {
          const next = { ...prev };
          for (const id of runningApplied) next[id] = true;
          return next;
        });
      }
      void loadDashboard(false);
      showTransientNote(res.message);
    } catch (err) {
      setErrorMsg(`批量配置失败：${String(err)}`);
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleInstallIdePlugin = async (editorId: IdeEditorId, pluginId: IdePluginId) => {
    if (busyIdeKey) return;
    setBusyIdeKey(`${editorId}:${pluginId}:install`);
    setErrorMsg(null);
    try {
      const outcome = await api.installIdePlugin(editorId, pluginId);
      setIdeSnapshot(outcome.snapshot);
      if (outcome.needsEditorRestart) {
        setNeedsIdeRestart((prev) => ({ ...prev, [editorId]: true }));
      }
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleUninstallIdePlugin = async (editorId: IdeEditorId, pluginId: IdePluginId) => {
    if (busyIdeKey) return;
    setBusyIdeKey(`${editorId}:${pluginId}:uninstall`);
    setErrorMsg(null);
    try {
      const outcome = await api.uninstallIdePlugin(editorId, pluginId);
      setIdeSnapshot(outcome.snapshot);
      if (outcome.needsEditorRestart) {
        setNeedsIdeRestart((prev) => ({ ...prev, [editorId]: true }));
      }
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleLaunchIdeEditor = async (editorId: IdeEditorId) => {
    if (busyIdeKey) return;
    setBusyIdeKey(`${editorId}:launch`);
    setErrorMsg(null);
    try {
      const outcome = await api.launchIdeEditor(editorId);
      setIdeSnapshot(outcome.snapshot);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleRestartIdeEditor = async (editorId: IdeEditorId) => {
    if (busyIdeKey) return;
    setBusyIdeKey(`${editorId}:restart`);
    setErrorMsg(null);
    try {
      const outcome = await api.restartIdeEditor(editorId);
      setIdeSnapshot(outcome.snapshot);
      setNeedsIdeRestart((prev) => ({ ...prev, [editorId]: false }));
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleRestoreIdeEditorBackup = async (editorId: IdeEditorId) => {
    if (busyIdeKey) return;
    setBusyIdeKey(`${editorId}:restore`);
    setErrorMsg(null);
    try {
      const outcome = await api.restoreIdeEditorBackup(editorId);
      setIdeSnapshot(outcome.snapshot);
      setNeedsIdeRestart((prev) => ({ ...prev, [editorId]: true }));
      void loadDashboard(false);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleOpenIdePlugins = (editorId?: IdeEditorId, pluginId?: IdePluginId) => {
    if (editorId) {
      handleSaveLayoutPatch({ selectedIdeEditor: editorId });
    }
    setIdeFocusPluginId(pluginId ?? null);
    void loadIdePlugins();
    navigate("ide-plugins");
  };

  const handleSetCliToolMode = async (toolId: CliToolId, mode: AppMode) => {
    if (busyCliKey) return;
    setBusyCliKey(`${toolId}:mode`);
    setErrorMsg(null);
    try {
      const outcome = await api.setCliToolMode(toolId, mode);
      setCliSnapshot(outcome.snapshot);
      void loadDashboard(false);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(`切换 CLI 模式失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleUpdateCliToolConfig = async (
    toolId: CliToolId,
    patch: { model?: string; effort?: string; skipPermissions?: boolean },
  ) => {
    if (busyCliKey) return;
    setBusyCliKey(`${toolId}:config`);
    setErrorMsg(null);
    try {
      const outcome = await api.updateCliToolConfig(
        toolId,
        patch.model,
        patch.effort,
        patch.skipPermissions,
      );
      setCliSnapshot(outcome.snapshot);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(`更新 CLI 配置失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleInstallTakoCli = async () => {
    if (busyCliKey) return;
    setBusyCliKey("tako-cli:install");
    setErrorMsg(null);
    try {
      const outcome = await api.installOrUpdateTakoCli();
      setCliSnapshot(outcome.snapshot);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(`安装/更新 Tako CLI 失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleInstallCliTool = async (toolId: CliToolId) => {
    if (busyCliKey) return;
    setBusyCliKey(`${toolId}:install`);
    setErrorMsg(null);
    try {
      const outcome = await api.installOrUpdateCliTool(toolId);
      setCliSnapshot(outcome.snapshot);
      setUpdateAllEntries(null);
      const cmp =
        outcome.beforeVersion && outcome.afterVersion && outcome.beforeVersion !== outcome.afterVersion
          ? `（${outcome.beforeVersion} → ${outcome.afterVersion}）`
          : "";
      showTransientNote(
        `${outcome.message}${cmp}${outcome.sourceSwitchHint ? `；${outcome.sourceSwitchHint}` : ""}`,
      );
    } catch (err) {
      setErrorMsg(`安装 CLI 工具失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleSyncTakoCliAuth = async () => {
    if (busyCliKey) return;
    setBusyCliKey("tako-cli:sync-auth");
    setErrorMsg(null);
    try {
      const outcome = await api.syncTakoCliAuth();
      setCliSnapshot(outcome.snapshot);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(`同步 Tako CLI 密钥失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleCheckCliUpdates = async () => {
    if (busyCliKey) return;
    setBusyCliKey("cli-updates:check");
    setErrorMsg(null);
    try {
      const result = await api.checkCliUpdates();
      const map: Record<string, CliUpdateInfo> = {};
      for (const item of result.items) {
        map[item.target] = item;
      }
      setCliUpdates(map);
      setCliUpdatesCheckedAt(Date.now());
      const updatable = result.items.filter((i) => i.hasUpdate);
      if (updatable.length > 0) {
        showTransientNote(
          `检测完成：${updatable.length} 个 CLI 有新版本（${updatable.map((i) => i.displayName).join("、")}）`,
        );
      } else {
        const failed = result.items.filter((i) => i.error).length;
        showTransientNote(
          failed > 0
            ? `检测完成：已装 CLI 均为最新（${failed} 项远端检测失败可重试）`
            : "检测完成：已安装 CLI 均已是最新版本",
        );
      }
    } catch (err) {
      setErrorMsg(`检测 CLI 更新失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleUpdateAllCliTools = async () => {
    if (busyCliKey) return;
    setBusyCliKey("cli-updates:update-all");
    setErrorMsg(null);
    try {
      const result = await api.updateAllCliTools();
      setCliSnapshot(result.snapshot);
      setUpdateAllEntries(result.entries);
      void loadDashboard(false);
      showTransientNote(result.message);
      // 更新完成后重新检测远端版本，刷新角标状态
      void api
        .checkCliUpdates()
        .then((check) => {
          const map: Record<string, CliUpdateInfo> = {};
          for (const item of check.items) {
            map[item.target] = item;
          }
          setCliUpdates(map);
          setCliUpdatesCheckedAt(Date.now());
        })
        .catch(() => undefined);
    } catch (err) {
      setErrorMsg(`一键更新 CLI 失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleLaunchCliInTerminal = async (
    toolId: CliToolId,
    terminalId?: string | null,
    workDir?: string | null,
    overrideModel?: string | null,
    useSecondary?: boolean | null,
  ) => {
    if (busyCliKey) return;
    setBusyCliKey(`${toolId}:launch`);
    setErrorMsg(null);
    try {
      const outcome = await api.launchCliInTerminal(
        toolId,
        terminalId,
        workDir,
        overrideModel,
        useSecondary,
      );
      setCliSnapshot(outcome.snapshot);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(`拉起终端失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const openModelSquarePage = useCallback(
    (target: ModelSquareTarget = "dsh-tako") => {
      setModelSquareTarget(target);
      navigate("model-square");
    },
    [navigate],
  );

  const uiMode: UiMode = dashboard?.state.uiMode ?? "simple";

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

  const handleChangeUiMode = useCallback(
    (nextMode: UiMode, note?: string) => {
      setShowModeGuide(false);
      setDismissedInitialGuide(true);
      if (mainScrollRef.current) {
        mainScrollRef.current.scrollTop = 0;
      }
      handleSaveLayoutPatch(
        { uiMode: nextMode, uiModeSelected: true },
        note,
      );
    },
    [handleSaveLayoutPatch],
  );

  const handleDismissModeGuide = useCallback(() => {
    setShowModeGuide(false);
    setDismissedInitialGuide(true);
    if (dashboard && dashboard.state.uiModeSelected === false) {
      handleSaveLayoutPatch({ uiModeSelected: true });
    }
  }, [dashboard, handleSaveLayoutPatch]);

  const handleLaunchSimpleApp = useCallback(
    async (appId: AppId) => {
      if (!dashboard) return;
      if (!dashboard.account.loggedIn) {
        await handleOAuthLogin();
        return;
      }
      const app = dashboard.apps.find((a) => a.id === appId);
      if (!app) return;
      if (!app.install.installed) {
        const update = updatesMap[appId];
        if (update && !update.platformSupported) {
          showTransientNote(
            formatUnsupportedPlatformMessage(
              APP_DISPLAY_NAMES[appId] ?? app.name,
              update,
              dashboard.os,
              dashboard.arch,
            ),
          );
          return;
        }
        await handleInstallOrUpgrade(appId);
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
    },
    [dashboard, updatesMap, showTransientNote, handleOAuthLogin, handleInstallOrUpgrade, handleSetMode, handleLaunchApp],
  );

  const handleLaunchSimpleModelClient = useCallback(
    async (tier: SimpleModelTier) => {
      await handleLaunchSimpleApp(SIMPLE_TIER_TARGET_APP[tier]);
    },
    [handleLaunchSimpleApp],
  );

  const handleToggleSimpleMcp = async () => {
    if (!dashboard || savingMcp) return;
    const currentMcp = dashboard.state.mcp;
    const nextEnabled = mcpEnabledCount === 0;
    const nextMcp: McpToolsConfig = {
      ...currentMcp,
      image: nextEnabled,
      video: nextEnabled,
      audio: nextEnabled,
      search: nextEnabled,
      consult: nextEnabled,
    };
    setSavingMcp(true);
    setDashboard((prev) =>
      prev ? { ...prev, state: { ...prev.state, mcp: nextMcp } } : prev,
    );
    try {
      const saved = await api.saveSettings({ mcp: nextMcp });
      setDashboard((prev) => (prev ? { ...prev, state: saved } : prev));
      showTransientNote(nextEnabled ? "已开启画图、视频与联网搜索能力" : "已关闭画图与联网能力");
    } catch (err) {
      setDashboard((prev) =>
        prev ? { ...prev, state: { ...prev.state, mcp: currentMcp } } : prev,
      );
      setErrorMsg(`更新 MCP 开关失败：${String(err)}`);
    } finally {
      setSavingMcp(false);
    }
  };

  const handleToggleMcpTool = async (key: McpToolKey) => {
    if (!dashboard || savingMcp) return;
    const currentMcp = dashboard.state.mcp;
    const nextMcp: McpToolsConfig = { ...currentMcp, [key]: !currentMcp[key] };

    setSavingMcp(true);
    setDashboard((prev) =>
      prev ? { ...prev, state: { ...prev.state, mcp: nextMcp } } : prev,
    );

    try {
      const savedState = await api.saveSettings({ mcp: nextMcp });
      setDashboard((prev) => (prev ? { ...prev, state: savedState } : prev));
    } catch (err) {
      setDashboard((prev) =>
        prev ? { ...prev, state: { ...prev.state, mcp: currentMcp } } : prev,
      );
      setErrorMsg(`更新 MCP 开关失败：${String(err)}`);
    } finally {
      setSavingMcp(false);
    }
  };

  const handleToggleWebPage = async (next: boolean) => {
    if (!dashboard || savingMcp) return;
    const currentMcp = dashboard.state.mcp;
    const nextMcp: McpToolsConfig = { ...currentMcp, webPage: next };

    setSavingMcp(true);
    setDashboard((prev) =>
      prev ? { ...prev, state: { ...prev.state, mcp: nextMcp } } : prev,
    );

    try {
      const savedState = await api.saveSettings({ mcp: nextMcp });
      setDashboard((prev) => (prev ? { ...prev, state: savedState } : prev));
      showTransientNote(
        next ? "已开启网站上线（Tako Web Page）" : "已关闭网站上线（Tako Web Page）",
      );
    } catch (err) {
      setDashboard((prev) =>
        prev ? { ...prev, state: { ...prev.state, mcp: currentMcp } } : prev,
      );
      setErrorMsg(`更新网站上线开关失败：${String(err)}`);
    } finally {
      setSavingMcp(false);
    }
  };

  const handleSaveEdgeOneConfig = async (token: string, projectName: string) => {
    if (!dashboard || savingMcp) return;
    const currentMcp = dashboard.state.mcp;
    const nextMcp: McpToolsConfig = {
      ...currentMcp,
      edgeoneApiToken: token || null,
      edgeoneProjectName: projectName || null,
    };

    setSavingMcp(true);
    try {
      const savedState = await api.saveSettings({ mcp: nextMcp });
      setDashboard((prev) => (prev ? { ...prev, state: savedState } : prev));
      showTransientNote("EdgeOne 高级配置已保存");
    } catch (err) {
      setErrorMsg(`保存 EdgeOne 配置失败：${String(err)}`);
    } finally {
      setSavingMcp(false);
    }
  };

  const handleSelectConsultModel = async (model: string) => {
    if (!dashboard || savingMcp) return;
    const currentMcp = dashboard.state.mcp;
    if (currentMcp.consultModel === model) return;
    const nextMcp: McpToolsConfig = { ...currentMcp, consultModel: model };

    setSavingMcp(true);
    setDashboard((prev) =>
      prev ? { ...prev, state: { ...prev.state, mcp: nextMcp } } : prev,
    );

    try {
      const savedState = await api.saveSettings({ mcp: nextMcp });
      setDashboard((prev) => (prev ? { ...prev, state: savedState } : prev));
      showTransientNote(`默认外脑参谋模型已切换为 ${model}`);
    } catch (err) {
      setDashboard((prev) =>
        prev ? { ...prev, state: { ...prev.state, mcp: currentMcp } } : prev,
      );
      setErrorMsg(`更新外脑模型失败：${String(err)}`);
    } finally {
      setSavingMcp(false);
    }
  };

  const handleInstallSelfUpdate = async () => {
    if (
      !selfUpdate ||
      selfUpdateStatus === "downloading" ||
      selfUpdateStatus === "installing"
    ) {
      return;
    }
    setSelfUpdateStatus("downloading");
    setSelfUpdateError(null);
    setSelfUpdateProgress({ downloaded: 0, total: null, percent: 2 });

    try {
      await api.installSelfUpdate();
      setSelfUpdateStatus("installing");
    } catch (err) {
      const msg = String(err);
      setSelfUpdateStatus("error");
      setSelfUpdateError(msg);
      setErrorMsg(`Tako Switch 更新失败：${msg}`);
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
    if (app?.install.installed && update?.hasUpdate) {
      setUpdatePreviewTarget({
        kind: "app",
        appId,
        currentVersion: app.install.version,
        running: app.running,
        preferChineseUi: Boolean(dashboard?.state.preferChineseUi),
        update,
      });
      return;
    }
    void handleInstallOrUpgrade(appId);
  };

  const requestUpdateAllClients = () => {
    if (!dashboard) return;
    const apps = dashboard.apps
      .filter(
        (app) =>
          app.install.installed &&
          !hiddenAppsSet.has(app.id) &&
          Boolean(updatesMap[app.id]?.hasUpdate) &&
          !busyAppsRef.current[app.id],
      )
      .map((app) => ({
        appId: app.id,
        currentVersion: app.install.version,
        running: app.running,
        update: updatesMap[app.id]!,
      }));
    if (apps.length === 0) {
      showTransientNote("当前没有可更新的客户端");
      return;
    }
    setUpdatePreviewTarget({
      kind: "batch",
      apps,
      preferChineseUi: Boolean(dashboard.state.preferChineseUi),
    });
  };

  const runBatchClientUpdates = async (
    apps: Array<{ appId: AppId }>,
  ) => {
    const failed: string[] = [];
    let succeeded = 0;
    let skipped = 0;
    for (const item of apps) {
      if (busyAppsRef.current[item.appId]) {
        skipped += 1;
        continue;
      }
      const ok = await handleInstallOrUpgrade(item.appId, { quiet: true });
      if (ok) succeeded += 1;
      else failed.push(APP_DISPLAY_NAMES[item.appId] ?? item.appId);
    }
    if (failed.length === 0 && skipped === 0) {
      showTransientNote(
        succeeded > 0 ? `${succeeded} 个客户端已更新完成` : "没有需要更新的客户端",
      );
    } else if (failed.length === 0) {
      showTransientNote(
        succeeded > 0
          ? `${succeeded} 个已更新，${skipped} 个正在更新中已跳过`
          : `${skipped} 个客户端正在更新中`,
      );
    } else if (succeeded === 0) {
      showTransientNote(`客户端更新失败：${failed.join("、")}`);
    } else {
      showTransientNote(
        `${succeeded} 个已更新，${failed.length} 个失败：${failed.join("、")}`,
      );
    }
  };

  const requestSelfUpdate = () => {
    if (
      selfUpdate?.version &&
      selfUpdateStatus !== "downloading" &&
      selfUpdateStatus !== "installing"
    ) {
      setUpdatePreviewTarget({
        kind: "self",
        currentVersion: dashboard?.appVersion ?? "当前版本",
        targetVersion: selfUpdate.version,
        source: selfUpdate.source,
        notes: selfUpdate.notes,
      });
      return;
    }
    void handleInstallSelfUpdate();
  };

  const handleConfirmUpdatePreview = () => {
    const pending = updatePreviewTarget;
    if (!pending) return;
    setUpdatePreviewTarget(null);
    if (pending.kind === "self") {
      void handleInstallSelfUpdate();
    } else if (pending.kind === "batch") {
      void runBatchClientUpdates(pending.apps);
    } else {
      void handleInstallOrUpgrade(pending.appId);
    }
  };

  const isMac = useMemo(() => {
    if (dashboard?.os) return dashboard.os === "macos";
    return typeof navigator !== "undefined" && navigator.platform.toLowerCase().includes("mac");
  }, [dashboard?.os]);

  const isWindows = useMemo(() => {
    if (dashboard?.os) return dashboard.os === "windows";
    return (
      typeof navigator !== "undefined" &&
      navigator.userAgent.toLowerCase().includes("win")
    );
  }, [dashboard?.os]);

  const nativeWindow = useNativeWindowState(isWindows);

  const mcpEnabledCount = useMemo(() => {
    if (!dashboard) return 0;
    const mcp = dashboard.state.mcp;
    return [
      mcp.image,
      mcp.video,
      mcp.audio,
      mcp.search,
      mcp.consult,
    ].filter(Boolean).length;
  }, [dashboard]);

  const anyTakoMode = useMemo(
    () =>
      Boolean(dashboard?.apps.some((a) => a.id !== "dsh-tako" && a.mode !== "official")) ||
      Boolean(
        ideSnapshot?.editors.some((ed) => ed.plugins.some((p) => p.mode !== "official")),
      ) ||
      Boolean(cliSnapshot?.tools.some((t) => t.mode !== "official")),
    [dashboard?.apps, ideSnapshot, cliSnapshot],
  );

  const detectedDevHints = useMemo(() => {
    const hints: string[] = [];
    const traex = cliSnapshot?.tools.find((t) => t.id === "traex" && t.installed);
    if (traex) {
      hints.push(traex.version ? `TraeX CLI (v${traex.version})` : "TraeX CLI");
    }
    const traeCn = ideSnapshot?.editors.find((e) => e.id === "trae-cn" && e.installed);
    if (traeCn) {
      hints.push("Trae CN IDE");
    } else {
      const anyIde = ideSnapshot?.editors.find((e) => e.installed);
      if (anyIde) hints.push(anyIde.name);
    }
    return hints;
  }, [cliSnapshot, ideSnapshot]);

  const shouldShowModeGuide =
    showModeGuide ||
    (Boolean(dashboard) &&
      dashboard?.state.uiModeSelected === false &&
      !dismissedInitialGuide);

  const selectedCliToolId = extractCliToolId(activeRoute);

  const selectedClientApp = useMemo(() => {
    if (
      !dashboard ||
      activeRoute === "overview" ||
      activeRoute === "general" ||
      activeRoute === "remote" ||
      activeRoute === "mcp" ||
      activeRoute === "webpage" ||
      activeRoute === "extensions" ||
      activeRoute === "growth" ||
      activeRoute === "ide-plugins" ||
      activeRoute === "model-square" ||
      activeRoute === "cloud-seats" ||
      isCliDetailRoute(activeRoute)
    ) {
      return null;
    }
    return dashboard.apps.find((a) => a.id === activeRoute) ?? null;
  }, [dashboard, activeRoute]);

  const hasPendingUpdates =
    selfUpdateStatus === "available" || updatableApps.length > 0;

  return (
    <div
      className="h-screen w-full flex flex-col app-surface overflow-hidden"
    >
      <WindowResizeHandles
        enabled={isWindows && !nativeWindow.isMaximized}
        onStartResize={nativeWindow.startResize}
      />

      {/* Seamless Integrated Header Bar (Windows undecorated + macOS overlay-safe) */}
      <TopHeaderBar
        isMac={isMac}
        isWindows={isWindows}
        scrolled={headerScrolled}
        windowFocused={nativeWindow.isFocused}
        isMaximized={nativeWindow.isMaximized}
        appVersion={dashboard?.appVersion ?? packageJson.version}
        activeRoute={activeRoute}
        uiMode={uiMode}
        onChangeUiMode={(mode) => handleChangeUiMode(mode)}
        onReopenModeGuide={() => setShowModeGuide(true)}
        account={dashboard?.account}
        growthSummary={growthSummary}
        isDark={isDark}
        hasPendingUpdates={hasPendingUpdates}
        refreshing={refreshing}
        checkingUpdates={checkingUpdates}
        loggingIn={loggingIn}
        switchingKeyId={switchingKeyId}
        unreadAnnouncements={unreadAnnouncements.length}
        onOpenAnnouncements={() => setShowAnnouncementDrawer(true)}
        onGoHome={() => navigate("overview")}
        onOpenGrowth={() => {
          setGrowthAutoOpenPoster(false);
          navigate("growth");
        }}
        onToggleTheme={toggleThemeQuick}
        onRefresh={() => void handleRefresh()}
        onOAuthLogin={() => void handleOAuthLogin()}
        onOpenRegister={() => setShowRegisterModal(true)}
        onOpenKeyModal={handleOpenKeyModal}
        onSwitchKey={(keyId) => void handleSwitchSavedKey(keyId)}
        onRemoveKey={handleRequestRemoveSavedKey}
        onLogout={() => void handleLogout()}
        onOpenGeneralSettings={() => navigate("general")}
        onMinimizeWindow={nativeWindow.minimize}
        onToggleMaximizeWindow={nativeWindow.toggleMaximize}
        onCloseWindow={nativeWindow.close}
        onTitleBarContextMenu={() => {
          void api.showWindowSystemMenu().catch(() => {});
        }}
      />

      {/* Single-Column Main Scroll Viewport (Home or Secondary Page) */}
      <main
        ref={mainScrollRef}
        onScroll={(e) => {
          const nextScrolled = e.currentTarget.scrollTop > 4;
          if (nextScrolled !== headerScrolled) {
            setHeaderScrolled(nextScrolled);
          }
        }}
        className={
          activeRoute === "model-square"
            ? "flex-1 min-h-0 overflow-hidden relative flex flex-col"
            : "flex-1 min-h-0 overflow-y-auto subtle-scroll relative"
        }
      >
        {/* Inline Error Strip (dismissible) */}
        {errorMsg && (
          <div className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] pt-3">
            <div
              className="rounded-[10px] border px-3.5 py-2 text-[12px] flex items-center justify-between gap-2"
              style={{
                backgroundColor: "var(--danger-soft)",
                borderColor: "rgba(201, 76, 76, 0.25)",
                color: "var(--danger)",
              }}
            >
              <div className="flex items-center gap-2 min-w-0">
                <AlertCircle className="h-4 w-4 shrink-0" />
                <span className="break-words">{displayErrorText(errorMsg)}</span>
              </div>
              <div className="flex items-center gap-1.5 shrink-0">
                {loginFallbackUrl && (
                  <button
                    type="button"
                    data-testid="copy-login-link"
                    onClick={() => {
                      void navigator.clipboard.writeText(loginFallbackUrl).then(() => {
                        setLoginLinkCopied(true);
                      });
                    }}
                    className="rounded-md border px-2 py-1 text-[11px] font-medium cursor-pointer"
                    style={{ borderColor: "rgba(201, 76, 76, 0.35)" }}
                  >
                    {loginLinkCopied ? "已复制" : "复制登录链接"}
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => {
                    setErrorMsg(null);
                    setLoginFallbackUrl(null);
                  }}
                  className="p-0.5 rounded hover:bg-black/5 cursor-pointer shrink-0"
                  aria-label="关闭错误提示"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          </div>
        )}

        {activeRoute === "overview" && dashboard && (
          <InviteWelcomeStrip
            loggedIn={Boolean(dashboard.account.loggedIn)}
            loggingIn={loggingIn}
            referral={growthSummary?.referral ?? null}
            onOAuthLogin={() => void handleOAuthLogin()}
            onOpenRegister={() => setShowRegisterModal(true)}
            onBound={(updated) => {
              setGrowthSummary(updated);
              void handleRefresh();
            }}
            onToast={showTransientNote}
          />
        )}

        <div
          key={`${activeRoute}:${uiMode}`}
          className={
            activeRoute === "model-square"
              ? "tako-view-enter w-full flex-1 min-h-0 flex flex-col overflow-hidden"
              : activeRoute === "overview" && uiMode === "simple"
                ? "tako-view-enter w-full min-h-full flex flex-col"
                : "tako-view-enter w-full"
          }
        >
        {activeRoute === "overview" && bannerAnnouncement && (
          <div className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] pt-[var(--density-page-py)]">
            <AnnouncementBanner
              announcement={bannerAnnouncement}
              onOpen={() => {
                setAnnouncementDetail(bannerAnnouncement);
                void markAnnouncementsRead([
                  announcementReadKey(bannerAnnouncement),
                ]);
              }}
              onDismiss={() => {
                const key = announcementReadKey(bannerAnnouncement);
                setDismissedBannerIds((prev) => {
                  const next = new Set(prev);
                  next.add(key);
                  return next;
                });
                void markAnnouncementsRead([key]);
              }}
            />
          </div>
        )}
        {activeRoute === "overview" && uiMode === "simple" && (
          <SimpleOverviewPanel
            dashboard={dashboard}
            loading={loading}
            busyApps={busyApps}
            cancellingApps={cancellingApps}
            needsRestart={needsRestart}
            updatesMap={updatesMap}
            installProgress={installProgress}
            checkingUpdates={checkingUpdates}
            selfUpdateSummary={{
              status: selfUpdateStatus,
              version: selfUpdate?.version,
              source: selfUpdate?.source,
              percent: selfUpdateProgress?.percent,
            }}
            togglingChineseUi={togglingChineseUi}
            savingMcp={savingMcp}
            mcpEnabledCount={mcpEnabledCount}
            edgeOneSites={edgeOneSites}
            growthSummary={growthSummary}
            onLaunchModelClient={(tier) => void handleLaunchSimpleModelClient(tier)}
            onLaunchApp={(id) => void handleLaunchSimpleApp(id)}
            onCloseApp={(id) => void handleCloseApp(id)}
            onRestartApp={(id) => void handleRestartApp(id)}
            onInstallApp={requestInstallOrUpgrade}
            onUpdateAllClients={requestUpdateAllClients}
            onCancelInstall={(id) => void handleCancelAppInstall(id)}
            onCheckUpdates={() => void runUpdateChecks(false)}
            onInstallSelfUpdate={requestSelfUpdate}
            onOpenChangelog={() => setShowChangelogModal(true)}
            onToggleSimpleMcp={() => void handleToggleSimpleMcp()}
            onOpenMcpDetail={(tab) => {
              setMcpInitialTab(tab ?? null);
              setActiveRoute("mcp");
            }}
            remoteHubAllowed={remoteHubAllowed}
            remoteAccountIdentity={remoteAccountIdentity}
            onOpenRemote={() => navigate("remote")}
            onRemoteAccessRevoked={handleRemoteHubAccessRevoked}
            onToggleMainChineseUi={() => void handleToggleMainChineseUi()}
            onOpenWebPage={() => {
              setWebPageAutoDeploy(false);
              navigate("webpage");
            }}
            onOpenGrowth={(openPoster = false) => {
              setGrowthAutoOpenPoster(Boolean(openPoster));
              navigate("growth");
            }}
            onHideGrowthCard={() =>
              void handleSaveSettingsPatch(
                { hideGrowthCard: true },
                dashboard?.account.accountMode === "enterprise" ||
                  dashboard?.account.referralEnabled === false ||
                  growthSummary?.accountMode === "enterprise"
                  ? "已隐藏当前密钥用量条，可在通用设置中恢复"
                  : "已隐藏用量与邀请条，可在通用设置中恢复",
              )
            }
            onOpenModelSquare={() => openModelSquarePage("dsh-tako")}
            onOAuthLogin={() => void handleOAuthLogin()}
            onNotify={showTransientNote}
            cloudSeats={cloudSeats}
            busyCloudSeatKey={busyCloudSeatKey}
            onOpenCloudSeats={() => navigate("cloud-seats")}
            onLaunchCloudSeat={(target, accountCode) =>
              void handleLaunchCloudSeat(target, accountCode)
            }
          />
        )}

        {activeRoute === "overview" && uiMode === "developer" && (
          <OverviewPanel
            dashboard={dashboard}
            loading={loading}
            updatesMap={updatesMap}
            installProgress={installProgress}
            needsRestart={needsRestart}
            busyApps={busyApps}
            cancellingApps={cancellingApps}
            togglingChineseUi={togglingChineseUi}
            uiPatchProgress={uiPatchProgress}
            savingMcp={savingMcp}
            mcpEnabledCount={mcpEnabledCount}
            mcpTotalCount={5}
            selfUpdateSummary={{
              status: selfUpdateStatus,
              version: selfUpdate?.version,
              source: selfUpdate?.source,
              percent: selfUpdateProgress?.percent,
            }}
            onNavigate={navigate}
            onOpenMcpDetail={(tab) => {
              setMcpInitialTab(tab ?? null);
              setActiveRoute("mcp");
            }}
            edgeOneStatus={edgeOneStatus}
            edgeOneSites={edgeOneSites}
            onOpenWebPage={(autoDeploy = false) => {
              setWebPageAutoDeploy(Boolean(autoDeploy));
              navigate("webpage");
            }}
            extensionsSummary={extensionsSummary}
            onOpenExtensions={(tab) => {
              if (tab) setExtensionTab(tab);
              setActiveRoute("extensions");
            }}
            growthSummary={growthSummary}
            onOpenGrowth={(openPoster = false) => {
              setGrowthAutoOpenPoster(Boolean(openPoster));
              navigate("growth");
            }}
            onNotify={showTransientNote}
            onSetMode={(app, mode) => void handleSetMode(app, mode)}
            onLaunchApp={(id) => void handleLaunchApp(id)}
            onRestartApp={(id) => void handleRestartApp(id)}
            onCloseApp={(id) => void handleCloseApp(id)}
            onInstallOrUpgrade={requestInstallOrUpgrade}
            onCancelInstall={(id) => void handleCancelAppInstall(id)}
            onToggleMainChineseUi={() => void handleToggleMainChineseUi()}
            onToggleCoreMcp={(key) => void handleToggleMcpTool(key)}
            onToggleWebPageMcp={(next) => void handleToggleWebPage(next)}
            onOpenModelSquare={(targetApp) => openModelSquarePage(targetApp ?? "dsh-tako")}
            onInstallSelfUpdate={requestSelfUpdate}
            onOpenChangelog={() => setShowChangelogModal(true)}
            ideSnapshot={ideSnapshot}
            ideLoading={ideLoading}
            busyIdeKey={busyIdeKey}
            needsIdeRestart={needsIdeRestart}
            onSaveLayoutPatch={handleSaveLayoutPatch}
            onSetIdePluginMode={(editorId, pluginId, mode) =>
              void handleSetIdePluginMode(editorId, pluginId, mode)
            }
            onInstallIdePlugin={(editorId, pluginId) =>
              void handleInstallIdePlugin(editorId, pluginId)
            }
            onLaunchIdeEditor={(editorId) => void handleLaunchIdeEditor(editorId)}
            onRestartIdeEditor={(editorId) => void handleRestartIdeEditor(editorId)}
            onOpenIdePlugins={handleOpenIdePlugins}
            cliSnapshot={cliSnapshot}
            cliLoading={cliLoading}
            busyCliKey={busyCliKey}
            onOpenCliDetail={(toolId) => navigate(`cli:${toolId}`)}
            onSetCliToolMode={(toolId, mode) => void handleSetCliToolMode(toolId, mode)}
            cliUpdates={cliUpdates}
            cliUpdatesCheckedAt={cliUpdatesCheckedAt}
            updateAllEntries={updateAllEntries}
            onCheckCliUpdates={() => void handleCheckCliUpdates()}
            onUpdateAllCliTools={() => void handleUpdateAllCliTools()}
            onInstallTakoCli={() => void handleInstallTakoCli()}
            onInstallCliTool={(toolId) => void handleInstallCliTool(toolId)}
            onSyncTakoCliAuth={() => void handleSyncTakoCliAuth()}
            onLaunchCliInTerminal={(toolId, terminalId, workDir) =>
              void handleLaunchCliInTerminal(toolId, terminalId, workDir)
            }
            onRefreshCliTools={() => void loadCliTools()}
            cloudSeats={cloudSeats}
            busyCloudSeatKey={busyCloudSeatKey}
            onOpenCloudSeats={() => navigate("cloud-seats")}
            onLaunchCloudSeat={(target, accountCode) =>
              void handleLaunchCloudSeat(target, accountCode)
            }
            remoteHubAllowed={remoteHubAllowed}
            remoteAccountIdentity={remoteAccountIdentity}
            onOpenRemote={() => navigate("remote")}
            onRemoteAccessRevoked={handleRemoteHubAccessRevoked}
          />
        )}

        {activeRoute === "general" && (
          <Suspense fallback={<RoutePanelFallback />}>
            <GeneralSettingsPanel
              dashboard={dashboard}
              themePref={themePref}
              onChangeTheme={handleChangeTheme}
              uiDensity={uiDensity}
              onChangeDensity={handleChangeDensity}
              anyTakoMode={anyTakoMode}
              fixingGateway={fixingGateway}
              loggingIn={loggingIn}
              switchingKeyId={switchingKeyId}
              savingSettings={savingSettings}
              checkingUpdates={checkingUpdates}
              lastCheckedAt={lastCheckedAt}
              updatableApps={updatableApps}
              updatesMap={updatesMap}
              installProgress={installProgress}
              cancellingApps={cancellingApps}
              busyApps={busyApps}
              selfUpdateView={{
                status: selfUpdateStatus,
                version: selfUpdate?.version,
                source: selfUpdate?.source,
                percent: selfUpdateProgress?.percent,
                error: selfUpdateError,
              }}
              mcpEnabledCount={mcpEnabledCount}
              mcpTotalCount={5}
              remoteHubAllowed={remoteHubAllowed}
              onEnsureGateway={() => void handleEnsureGateway()}
              onOAuthLogin={() => void handleOAuthLogin()}
              onOpenKeyModal={handleOpenKeyModal}
              onSwitchKey={(keyId) => void handleSwitchSavedKey(keyId)}
              onRemoveKey={handleRequestRemoveSavedKey}
              onRenameKeyAlias={handleRenameSavedKeyAlias}
              onLogout={() => void handleLogout()}
              onRefreshAccount={() => {
                void loadDashboard(true);
                void refreshRemoteHubAccess(true);
              }}
              onSavePatch={handleSaveSettingsPatch}
              onCheckUpdates={() => void runUpdateChecks(false)}
              onInstallSelfUpdate={requestSelfUpdate}
              onInstallOrUpgrade={requestInstallOrUpgrade}
              onCancelInstall={(id) => void handleCancelAppInstall(id)}
              onOpenChangelog={() => setShowChangelogModal(true)}
              onOpenFeedback={() => handleOpenFeedbackModal("general_settings")}
              onNavigate={navigate}
            />
          </Suspense>
        )}

        {activeRoute === "remote" && remoteHubAllowed && (
          <Suspense fallback={<RoutePanelFallback />}>
            <RemoteSyncPanel
              key={remoteAccountIdentity}
              uiMode={uiMode}
              onAccessRevoked={handleRemoteHubAccessRevoked}
            />
          </Suspense>
        )}

        {activeRoute === "mcp" && (
          <Suspense fallback={<RoutePanelFallback />}>
            <McpCenterPanel
              mcp={dashboard?.state.mcp ?? null}
              savingMcp={savingMcp}
              loggedIn={Boolean(dashboard?.account.loggedIn)}
              loggingIn={loggingIn}
              edgeOneStatus={edgeOneStatus}
              edgeOneSites={edgeOneSites}
              initialDrawerTab={mcpInitialTab}
              onConsumeInitialTab={() => setMcpInitialTab(null)}
              onGoHome={() => setActiveRoute("overview")}
              onOpenWebPage={() => navigate("webpage")}
              onToggleCoreTool={(key) => void handleToggleMcpTool(key)}
              onToggleWebPage={handleToggleWebPage}
              onSelectConsultModel={(model) => void handleSelectConsultModel(model)}
              onRequestLogin={() => void handleOAuthLogin()}
              onNotify={showTransientNote}
            />
          </Suspense>
        )}

        {activeRoute === "webpage" && (
          <Suspense fallback={<RoutePanelFallback />}>
            <WebPagePanel
              mcp={dashboard?.state.mcp ?? null}
              savingMcp={savingMcp}
              edgeOneStatus={edgeOneStatus}
              sites={edgeOneSites}
              autoFocusDeploy={webPageAutoDeploy}
              onConsumeAutoFocusDeploy={() => setWebPageAutoDeploy(false)}
              onStatusChange={(st) => {
                setEdgeOneStatus(st);
                void loadDashboard(false);
              }}
              onSitesChange={setEdgeOneSites}
              onRefreshStatus={refreshEdgeOneStatus}
              onRefreshSites={refreshEdgeOneSites}
              onToggleWebPage={handleToggleWebPage}
              onSaveEdgeOneConfig={handleSaveEdgeOneConfig}
              onNotify={showTransientNote}
            />
          </Suspense>
        )}

        {activeRoute === "extensions" && (
          <Suspense fallback={<RoutePanelFallback />}>
            <ExtensionsHubPanel
              activeTab={extensionTab}
              onTabChange={changeExtensionTab}
              summary={extensionsSummary}
              onCountChange={handleExtensionCountChange}
              onGoSuperMcp={() => setActiveRoute("mcp")}
              onNotify={showTransientNote}
              onNavigationGuardChange={onExtensionNavigationGuardChange}
            />
          </Suspense>
        )}

        {activeRoute === "growth" && (
          <Suspense fallback={<RoutePanelFallback />}>
            <GrowthPanel
              account={dashboard?.account}
              baseUrl={dashboard?.state.baseUrl}
              refreshNonce={growthRefreshNonce}
              autoOpenPoster={growthAutoOpenPoster}
              onAutoOpenPosterHandled={() => setGrowthAutoOpenPoster(false)}
              loggingIn={loggingIn}
              switchingKeyId={switchingKeyId}
              onOAuthLogin={() => void handleOAuthLogin()}
              onOpenKeyModal={handleOpenKeyModal}
              onSwitchKey={(keyId) => void handleSwitchSavedKey(keyId)}
              onGoHome={() => navigate("overview")}
              onSummaryUpdated={setGrowthSummary}
              onToast={showTransientNote}
            />
          </Suspense>
        )}

        {activeRoute === "ide-plugins" && (
          <Suspense fallback={<RoutePanelFallback />}>
            <IdePluginsPanel
              dashboard={dashboard}
              snapshot={ideSnapshot}
              loading={ideLoading}
              busyIdeKey={busyIdeKey}
              fixingGateway={fixingGateway}
              needsIdeRestart={needsIdeRestart}
              focusedPluginId={ideFocusPluginId}
              onConsumeFocusPlugin={() => setIdeFocusPluginId(null)}
              onRefresh={() => void loadIdePlugins()}
              onSaveLayoutPatch={handleSaveLayoutPatch}
              onSetIdePluginMode={(editorId, pluginId, mode) =>
                void handleSetIdePluginMode(editorId, pluginId, mode)
              }
              onBatchClaudeCodeMode={(mode) => void handleBatchClaudeCodeMode(mode)}
              onInstallIdePlugin={(editorId, pluginId) =>
                void handleInstallIdePlugin(editorId, pluginId)
              }
              onUninstallIdePlugin={(editorId, pluginId) =>
                void handleUninstallIdePlugin(editorId, pluginId)
              }
              onLaunchIdeEditor={(editorId) => void handleLaunchIdeEditor(editorId)}
              onRestartIdeEditor={(editorId) => void handleRestartIdeEditor(editorId)}
              onRestoreEditorBackup={(editorId) => void handleRestoreIdeEditorBackup(editorId)}
              onEnsureGateway={() => void handleEnsureGateway()}
              onNavigate={navigate}
              onOpenModelSquare={(targetApp) => openModelSquarePage(targetApp)}
              onNotify={showTransientNote}
            />
          </Suspense>
        )}

        {activeRoute === "cloud-seats" && cloudSeats?.allowed === true && (
          <Suspense fallback={<RoutePanelFallback />}>
            <CloudSeatsPanel
              snapshot={cloudSeats}
              loading={cloudSeatsLoading}
              busyKey={busyCloudSeatKey}
              onRefresh={() => void refreshCloudSeats()}
              onLaunch={(target, accountCode) =>
                void handleLaunchCloudSeat(target, accountCode)
              }
              onAction={(action, accountCode) =>
                void handleCloudSeatAction(action, accountCode)
              }
              onOpenWebSeats={(url) => {
                if (isBrowserPreview()) {
                  window.open(url, "_blank", "noopener,noreferrer");
                  return;
                }
                void api.openUrl(url).catch((err) => setErrorMsg(String(err)));
              }}
              onGoCliSetup={() => navigate("overview")}
            />
          </Suspense>
        )}

        {activeRoute === "model-square" && (
          <div className="flex-1 min-h-0 flex flex-col overflow-hidden">
            <Suspense fallback={<RoutePanelFallback />}>
              <ModelPickerModal
                appId={
                  modelSquareTarget.startsWith("cli:") || modelSquareTarget === "pareto"
                    ? "dsh-tako"
                    : (modelSquareTarget as AppId)
                }
                target={modelSquareTarget}
                presentation="page"
                uiMode={uiMode}
                onSwitchToDeveloperMode={() =>
                  handleChangeUiMode(
                    "developer",
                    "已切换到开发者模式，已恢复完整模型目录与原自定义配置",
                  )
                }
                appName={
                  modelSquareTarget.startsWith("cli:") || modelSquareTarget === "pareto"
                    ? ""
                    : APP_DISPLAY_NAMES[modelSquareTarget as AppId]
                }
                appRunning={
                  !modelSquareTarget.startsWith("cli:") &&
                  modelSquareTarget !== "pareto" &&
                  Boolean(
                    dashboard?.apps.find((a) => a.id === modelSquareTarget)?.running,
                  )
                }
                loggedIn={Boolean(dashboard?.account.loggedIn)}
                apps={dashboard?.apps}
                cliSnapshot={cliSnapshot}
                busyCliKey={busyCliKey}
                onSelectCliModel={(toolId, modelId) =>
                  void handleUpdateCliToolConfig(toolId, { model: modelId })
                }
                onLaunchCliWithModel={(toolId, modelId) =>
                  void handleLaunchCliInTerminal(
                    toolId,
                    dashboard?.state.preferredTerminal,
                    dashboard?.state.cliWorkDir,
                    modelId,
                  )
                }
                onInstallCliTool={(toolId) => void handleInstallCliTool(toolId)}
                onOpenCliDetail={(toolId) => navigate(`cli:${toolId}`)}
                onClose={() => navigate("overview")}
                onSaved={(savedAppId, nextState, restarted) => {
                  const wasRunning = Boolean(
                    dashboard?.apps.find((a) => a.id === savedAppId)?.running,
                  );
                  setDashboard((prev) =>
                    prev
                      ? {
                          ...prev,
                          state: nextState,
                          apps: restarted
                            ? prev.apps.map((a) =>
                                a.id === savedAppId ? { ...a, running: true } : a,
                              )
                            : prev.apps,
                        }
                      : prev,
                  );
                  if (restarted) {
                    setNeedsRestart((prev) => ({ ...prev, [savedAppId]: false }));
                    void loadDashboard(false);
                    showTransientNote(
                      `${APP_DISPLAY_NAMES[savedAppId]} 模型列表已保存并重启生效`,
                    );
                  } else if (wasRunning) {
                    setNeedsRestart((prev) => ({ ...prev, [savedAppId]: true }));
                    showTransientNote(
                      `${APP_DISPLAY_NAMES[savedAppId]} 模型设置已保存，重启应用后生效`,
                    );
                  } else {
                    showTransientNote(`${APP_DISPLAY_NAMES[savedAppId]} 模型设置已保存`);
                  }
                }}
              />
            </Suspense>
          </div>
        )}

        {selectedCliToolId && (
          <div className="w-full px-[var(--density-page-px)] py-4">
            <Suspense fallback={<RoutePanelFallback />}>
              <CliToolDetailPanel
                toolId={selectedCliToolId}
                snapshot={cliSnapshot}
                loading={cliLoading}
                loggedIn={Boolean(dashboard?.account.loggedIn)}
                busyCliKey={busyCliKey}
                preferredTerminal={dashboard?.state.preferredTerminal}
                cliWorkDir={dashboard?.state.cliWorkDir}
                onSelectTool={(id) => navigate(`cli:${id}`)}
                onSetMode={(toolId, mode) => void handleSetCliToolMode(toolId, mode)}
                onUpdateConfig={(toolId, patch) =>
                  void handleUpdateCliToolConfig(toolId, patch)
                }
                onInstallTakoCli={() => void handleInstallTakoCli()}
                onInstallCliTool={(toolId) => void handleInstallCliTool(toolId)}
                onSyncTakoCliAuth={() => void handleSyncTakoCliAuth()}
                cliUpdates={cliUpdates}
                onLaunchInTerminal={(toolId, terminalId, workDir, overrideModel, useSecondary) =>
                  void handleLaunchCliInTerminal(
                    toolId,
                    terminalId,
                    workDir,
                    overrideModel,
                    useSecondary,
                  )
                }
                onSelectTerminal={(terminalId) =>
                  handleSaveLayoutPatch(
                    { preferredTerminal: terminalId },
                    "已更新默认启动终端",
                  )
                }
                onChangeWorkDir={(workDir) =>
                  handleSaveLayoutPatch({ cliWorkDir: workDir }, "已更新默认工作目录")
                }
                onRefresh={() => void loadCliTools()}
                onNotify={showTransientNote}
              />
            </Suspense>
          </div>
        )}

        {selectedClientApp && dashboard && (
          <ClientSettingsPanel
            app={selectedClientApp}
            dashboard={dashboard}
            update={updatesMap[selectedClientApp.id]}
            progress={installProgress[selectedClientApp.id]}
            uiPatchProgress={
              uiPatchProgress &&
              (uiPatchProgress.scope === selectedClientApp.id ||
                uiPatchProgress.currentApp === selectedClientApp.id)
                ? uiPatchProgress
                : null
            }
            isBusy={Boolean(busyApps[selectedClientApp.id])}
            cancelling={Boolean(cancellingApps[selectedClientApp.id])}
            needsRestart={Boolean(needsRestart[selectedClientApp.id])}
            savingInlineSetting={savingSettings}
            onSetMode={(app, mode) => void handleSetMode(app, mode)}
            onRecoverCodexAuth={() => void handleRecoverCodexAuth()}
            codexAuth={selectedClientApp.id === "codex" ? codexAuth : null}
            codexAuthLoading={selectedClientApp.id === "codex" && codexAuthLoading}
            codexSwitchError={selectedClientApp.id === "codex" ? codexSwitchError : null}
            onDismissCodexSwitchError={() => setCodexSwitchError(null)}
            onLaunchApp={(id) => void handleLaunchApp(id)}
            onRestartApp={(id) => void handleRestartApp(id)}
            onCloseApp={(id) => void handleCloseApp(id)}
            onInstallOrUpgrade={requestInstallOrUpgrade}
            onCancelInstall={(id) => void handleCancelAppInstall(id)}
            onRediagnose={(id) => void handleRediagnose(id)}
            onPatchAppUi={(app) => void handlePatchAppUi(app)}
            onRestoreAppUi={(app) => void handleRestoreAppUi(app)}
            onOpenModelPicker={(id) => openModelSquarePage(id)}
            onSaveInlineSettings={async (patch, note) => { await handleSaveSettingsPatch(patch, note); }}
            cloudSeats={cloudSeats}
            busyCloudSeatKey={busyCloudSeatKey}
            onOpenCloudSeats={() => navigate("cloud-seats")}
            onLaunchCloudSeat={(target, accountCode) =>
              void handleLaunchCloudSeat(target, accountCode)
            }
          />
        )}

        {activeRoute !== "overview" &&
          activeRoute !== "general" &&
          activeRoute !== "remote" &&
          activeRoute !== "mcp" &&
          activeRoute !== "webpage" &&
          activeRoute !== "extensions" &&
          activeRoute !== "growth" &&
          activeRoute !== "ide-plugins" &&
          activeRoute !== "model-square" &&
          activeRoute !== "cloud-seats" &&
          !selectedCliToolId &&
          !selectedClientApp && (
            <div className="w-full px-5 py-12 text-center text-[13px] text-[var(--text-muted)]">
              {loading ? "正在读取客户端状态..." : "未找到该客户端配置"}
            </div>
          )}
        </div>
      </main>

      {/* Slim Bottom Status Bar */}
      <footer className="tako-statusbar shrink-0 border-t border-[var(--border)] bg-[var(--bg-card)]/80 flex items-center justify-between gap-3 text-[11.5px] text-[var(--text-secondary)] select-none">
        <div className="flex items-center gap-2 min-w-0">
          {!anyTakoMode ? (
            <span className="inline-flex items-center gap-1.5 text-[var(--text-muted)] truncate">
              <span className="h-1.5 w-1.5 rounded-full bg-[var(--text-muted)] shrink-0" />
              <span className="truncate">本地网关待机</span>
            </span>
          ) : dashboard?.localGatewayHealthy ? (
            <span className="inline-flex items-center gap-1.5 text-[var(--text-secondary)] tabular-nums min-w-0">
              <span className="tako-live-dot" />
              <span className="truncate">本地网关 {(dashboard?.localGatewayUrl ?? "http://127.0.0.1:18419").replace(/^https?:\/\//, "")}</span>
              <span className="text-[var(--success)] font-medium shrink-0">· 运行中</span>
            </span>
          ) : (
            <button
              type="button"
              disabled={fixingGateway}
              onClick={() => void handleEnsureGateway()}
              className="inline-flex items-center gap-1.5 text-[var(--warning)] hover:underline cursor-pointer disabled:opacity-60 min-w-0"
            >
              <span className="h-1.5 w-1.5 rounded-full bg-[var(--warning)] shrink-0" />
              <span className="truncate">
                {fixingGateway ? "正在修复网关..." : "本地网关未运行 · 点击修复"}
              </span>
            </button>
          )}
        </div>

        <div className="flex items-center gap-2 min-[820px]:gap-2.5 shrink-0 whitespace-nowrap">
          {!(activeRoute === "overview" && uiMode === "simple") && (
            <>
              <button
                type="button"
                onClick={() => navigate("general")}
                className="text-[var(--text-muted)] hover:text-[var(--text-primary)] tabular-nums transition cursor-pointer whitespace-nowrap"
              >
                {checkingUpdates
                  ? "检查更新中..."
                  : selfUpdateStatus === "available" && selfUpdate
                    ? `Tako Switch v${selfUpdate.version} 可更新`
                    : updatableApps.length > 0
                      ? `${updatableApps.length} 款客户端可更新`
                      : lastCheckedAt
                        ? `${lastCheckedAt} 已检查更新`
                        : "检查更新"}
              </button>
              <span className="h-3 w-px bg-[var(--border)]" />
            </>
          )}
          <button
            type="button"
            data-testid="statusbar-network-diag"
            onClick={() => setShowNetworkDiagModal(true)}
            className="inline-flex items-center gap-1 text-[var(--text-muted)] hover:text-[var(--accent)] transition cursor-pointer"
          >
            <Wifi className="h-3 w-3" />
            <span>网络诊断</span>
          </button>
          <span className="h-3 w-px bg-[var(--border)]" />
          <button
            type="button"
            onClick={() => setShowChangelogModal(true)}
            className="text-[var(--text-muted)] hover:text-[var(--text-primary)] transition cursor-pointer"
          >
            更新日志
          </button>
          <span className="h-3 w-px bg-[var(--border)]" />
          <button
            type="button"
            onClick={() => handleOpenFeedbackModal("status_bar")}
            className="inline-flex items-center gap-1 text-[var(--text-muted)] hover:text-[var(--text-primary)] transition cursor-pointer"
          >
            <MessageSquare className="h-3 w-3" />
            <span>问题反馈</span>
          </button>
          <span className="h-3 w-px bg-[var(--border)]" />
          <button
            type="button"
            data-testid="statusbar-toggle-mode"
            onClick={() => {
              const next: UiMode = uiMode === "simple" ? "developer" : "simple";
              handleChangeUiMode(next);
              if (activeRoute !== "overview") navigate("overview");
            }}
            className="text-[var(--text-muted)] hover:text-[var(--accent)] transition cursor-pointer"
          >
            {uiMode === "simple" ? "切换到开发者模式" : "切换到简洁模式"}
          </button>
        </div>
      </footer>

      {/* First-Run / On-Demand Workbench Mode Chooser */}
      {shouldShowModeGuide && (
        <ModeOnboardingModal
          initialMode={uiMode}
          detectedDevHints={detectedDevHints}
          onSelectMode={(mode) =>
            handleChangeUiMode(
              mode,
              mode === "simple" ? "已进入简洁模式" : "已进入开发者模式",
            )
          }
          onDismiss={handleDismissModeGuide}
        />
      )}

      {/* Transient Floating Toast */}
      {statusNote && (
        <div className="fixed inset-x-0 bottom-5 z-40 flex justify-center px-4 pointer-events-none">
          <div
            role="status"
            className="toast-enter max-w-full px-3.5 py-2 rounded-full bg-[var(--btn-dark-bg)] text-[var(--btn-dark-fg)] text-[12px] font-medium shadow-lg text-center"
          >
            {statusNote}
          </div>
        </div>
      )}

      {showNetworkDiagModal && (
        <Suspense
          fallback={
            <div className="fixed inset-0 z-50 flex items-center justify-center p-4 bg-[var(--backdrop)]">
              <div className="px-4 py-2.5 rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] text-[12px] text-[var(--text-muted)] shadow-[var(--shadow-modal)]">
                正在加载网络诊断…
              </div>
            </div>
          }
        >
          <NetworkDiagnosticsModal
            open={showNetworkDiagModal}
            onClose={() => setShowNetworkDiagModal(false)}
            proxyMode={dashboard?.state.proxyMode}
            bypassSystemProxy={dashboard?.state.bypassSystemProxy}
            savingSettings={savingSettings || !dashboard}
            onSavePatch={handleSaveSettingsPatch}
          />
        </Suspense>
      )}

      {/* Register Tako account Modal */}
      {showRegisterModal && (
        <RegisterModal
          baseUrl={dashboard?.state.baseUrl}
          onClose={() => setShowRegisterModal(false)}
          onRegistered={async () => {
            await loadDashboard(true);
            showTransientNote("注册成功，已自动登录");
          }}
          onToast={showTransientNote}
        />
      )}

      {/* Add / Login API Key Modal */}
      {showKeyModal && (
        <div
          className="fixed inset-0 z-50 modal-backdrop flex items-center justify-center p-4"
          onClick={() => setShowKeyModal(false)}
        >
          <form
            onSubmit={handleKeyLogin}
            onClick={(e) => e.stopPropagation()}
            className="w-full max-w-[404px] rounded-[15px] border border-[var(--border)] bg-[var(--bg-card)] p-5 shadow-[var(--shadow-modal)] flex flex-col gap-3.5"
          >
            <div className="flex items-center justify-between">
              <h3 className="text-[14px] font-semibold text-[var(--text-primary)]">
                {dashboard?.account.loggedIn ? "添加 Tako API Key" : "手动填入 Tako API Key"}
              </h3>
              <button
                type="button"
                aria-label="关闭弹窗"
                onClick={() => setShowKeyModal(false)}
                className="p-1 rounded-md text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] cursor-pointer"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
            <p className="text-[12px] text-[var(--text-secondary)] leading-relaxed">
              粘贴 Tako API Key（如 <code className="font-mono">cr_...</code> 或{" "}
              <code className="font-mono">sk-...</code>），验证后自动识别「账号名 - 密钥名」并保存到本地列表；同一账号可添加多把不同配置的 Key 随时切换。
            </p>
            <div className="flex flex-col gap-2.5">
              <div className="flex flex-col gap-1">
                <label className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                  API Key
                </label>
                <input
                  type="password"
                  autoFocus
                  value={apiKeyInput}
                  onChange={(e) => setApiKeyInput(e.target.value)}
                  placeholder="cr_... 或 sk-..."
                  className="h-9 px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12.5px] font-mono text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
                />
              </div>
              <div className="flex flex-col gap-1">
                <label className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                  本地备注标签 <span className="font-normal text-[var(--text-muted)]">（可选，便于区分多把密钥）</span>
                </label>
                <input
                  type="text"
                  maxLength={40}
                  value={apiKeyAliasInput}
                  onChange={(e) => setApiKeyAliasInput(e.target.value)}
                  placeholder="例如：主力 / 备用 / 测试"
                  className="h-9 px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12.5px] text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
                />
              </div>
              {dashboard?.account.loggedIn && (
                <label className="inline-flex items-center gap-2 text-[12px] text-[var(--text-secondary)] cursor-pointer select-none pt-0.5">
                  <input
                    type="checkbox"
                    checked={activateNewKey}
                    onChange={(e) => setActivateNewKey(e.target.checked)}
                    className="h-3.5 w-3.5 rounded accent-[var(--accent)] cursor-pointer"
                  />
                  <span>添加后立即切换到此密钥</span>
                </label>
              )}
            </div>
            <div className="flex items-center justify-between gap-2 pt-1">
              {dashboard?.account.accountMode !== "enterprise" &&
                dashboard?.account.referralEnabled !== false && (
                  <button
                    type="button"
                    onClick={() => {
                      const rawOrigin = (dashboard?.account.baseUrl || dashboard?.state.baseUrl || "https://tako.shiroha.tech")
                        .trim()
                        .replace(/\/+$/, "");
                      const origin = rawOrigin.endsWith("/v1") ? rawOrigin.slice(0, -3) : rawOrigin;
                      void api.openUrl(`${origin}/keys`);
                    }}
                    className="inline-flex items-center gap-1 text-[11.5px] text-[var(--text-muted)] hover:text-[var(--accent)] cursor-pointer"
                  >
                    <ExternalLink className="h-3 w-3" />
                    <span>去平台管理密钥</span>
                  </button>
                )}
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => setShowKeyModal(false)}
                  className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] cursor-pointer"
                >
                  取消
                </button>
                <button
                  type="submit"
                  disabled={loggingIn || !apiKeyInput.trim()}
                  className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold cursor-pointer disabled:opacity-50"
                >
                  {loggingIn
                    ? "验证中..."
                    : dashboard?.account.loggedIn
                      ? activateNewKey
                        ? "验证并切换"
                        : "验证并添加"
                      : "验证并登录"}
                </button>
              </div>
            </div>
          </form>
        </div>
      )}

      {agyRecoveryStart !== null && (
        <ClientRestartConfirm
          title="重启 Antigravity 以重新加载模型？"
          body="没有检测到本次启动成功加载 Tako 模型目录。重启会中断当前会话，请先保存工作。"
          steps={["先检查本地网关和模型目录，检查失败时不退出。", "检查通过后重新启动 Antigravity。"]}
          confirmLabel="检查并重启"
          busy={Boolean(busyApps.antigravity)}
          onCancel={() => setAgyRecoveryStart(null)}
          onConfirm={() => {
            setAgyRecoveryStart(null);
            void handleLaunchApp("antigravity", agyRecoveryStart);
          }}
        />
      )}
      {/* Confirm Remove Saved Key Modal */}
      {pendingRemoveKey && (() => {
        const isRemoving = switchingKeyId === pendingRemoveKey.id;
        const remainingCount = Math.max(
          0,
          (dashboard?.account.savedKeys?.length ?? 0) - 1,
        );
        return (
          <div
            className="fixed inset-0 z-50 modal-backdrop flex items-center justify-center p-4"
            onClick={() => {
              if (!isRemoving) setPendingRemoveKey(null);
            }}
          >
            <div
              role="dialog"
              aria-modal="true"
              aria-labelledby="remove-key-modal-title"
              onClick={(e) => e.stopPropagation()}
              className="w-full max-w-[392px] rounded-[15px] border border-[var(--border)] bg-[var(--bg-card)] p-5 shadow-[var(--shadow-modal)] flex flex-col gap-3.5"
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <span className="h-7 w-7 rounded-[8px] bg-[var(--danger-soft)] text-[var(--danger)] inline-flex items-center justify-center shrink-0">
                    <Trash2 className="h-3.5 w-3.5" />
                  </span>
                  <h3
                    id="remove-key-modal-title"
                    className="text-[14px] font-semibold text-[var(--text-primary)]"
                  >
                    确认移除本地密钥？
                  </h3>
                </div>
                <button
                  type="button"
                  aria-label="关闭弹窗"
                  disabled={isRemoving}
                  onClick={() => setPendingRemoveKey(null)}
                  className="p-1 rounded-md text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] cursor-pointer disabled:opacity-40"
                >
                  <X className="h-4 w-4" />
                </button>
              </div>

              <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-canvas)] px-3 py-2.5 flex flex-col gap-1">
                <div className="flex items-center gap-1.5 flex-wrap">
                  <span className="text-[12.5px] font-semibold text-[var(--text-primary)] break-all">
                    {pendingRemoveKey.displayLabel}
                  </span>
                  {pendingRemoveKey.alias && (
                    <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded bg-[var(--bg-card)] border border-[var(--border)] text-[var(--accent)] shrink-0">
                      {pendingRemoveKey.alias}
                    </span>
                  )}
                  {pendingRemoveKey.authSource === "oauth" && (
                    <span className="text-[10px] px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-muted)] shrink-0">
                      OAuth
                    </span>
                  )}
                </div>
                <div className="text-[11px] font-mono text-[var(--text-muted)]">
                  {pendingRemoveKey.maskedKey}
                </div>
              </div>

              {pendingRemoveKey.active && (
                <p className="text-[12px] text-[var(--warning)] bg-[var(--warning-soft)] border border-[var(--warning-border)] rounded-[9px] px-3 py-2 leading-relaxed">
                  {remainingCount > 0
                    ? "该密钥当前正在使用，移除后将自动切换到另一把已保存密钥，本地网关同步更新。"
                    : "该密钥当前正在使用且为最后一把本地密钥，移除后将退出当前账号登录状态。"}
                </p>
              )}

              <p className="text-[12px] text-[var(--text-secondary)] leading-relaxed">
                仅从本机列表中移除记录，不会删除或停用 Tako 平台上的密钥，之后仍可随时重新添加。
              </p>

              <div className="flex items-center justify-end gap-2 pt-1">
                <button
                  type="button"
                  disabled={isRemoving}
                  onClick={() => setPendingRemoveKey(null)}
                  className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] cursor-pointer disabled:opacity-50"
                >
                  取消
                </button>
                <button
                  type="button"
                  data-testid="confirm-remove-key-btn"
                  disabled={isRemoving}
                  onClick={() => void handleConfirmRemoveSavedKey()}
                  className="h-8 px-3.5 rounded-[8px] bg-[var(--danger)] hover:opacity-90 text-white text-[12px] font-semibold cursor-pointer disabled:opacity-50"
                >
                  {isRemoving ? "移除中..." : "确认移除"}
                </button>
              </div>
            </div>
          </div>
        );
      })()}

      {/* Changelog Modal */}
      {showChangelogModal && (
        <div
          className="fixed inset-0 z-50 modal-backdrop flex items-center justify-center p-4"
          onClick={() => setShowChangelogModal(false)}
        >
          <div
            className="w-full max-w-[520px] max-h-[82vh] flex flex-col rounded-[16px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="px-5 py-3.5 border-b border-[var(--border)] flex items-center justify-between gap-2 shrink-0">
              <div className="flex items-center gap-2">
                <FileText className="h-4 w-4 text-[var(--accent)]" />
                <h2 className="text-[14px] font-semibold text-[var(--text-primary)]">
                  更新日志
                </h2>
                {dashboard?.appVersion && (
                  <span className="tabular-nums text-[11px] px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-secondary)]">
                    当前 v{dashboard.appVersion}
                  </span>
                )}
              </div>
              <button
                type="button"
                aria-label="关闭更新日志"
                onClick={() => setShowChangelogModal(false)}
                className="p-1 rounded-md text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] cursor-pointer"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="flex-1 overflow-y-auto subtle-scroll px-5 py-4 flex flex-col gap-3.5">
              {selfUpdate &&
                !CHANGELOG_RELEASES.some((rel) => rel.version === selfUpdate.version) && (
                  <div className="rounded-[12px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/70 p-3.5 flex flex-col gap-2">
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-2">
                        <span className="text-[13px] font-semibold text-[var(--accent)] tabular-nums">
                          v{selfUpdate.version}
                        </span>
                        <span className="text-[10px] px-1.5 py-0.5 rounded bg-[var(--accent)] text-white font-medium">
                          新版本可更新
                        </span>
                      </div>
                      {selfUpdateStatus !== "downloading" &&
                        selfUpdateStatus !== "installing" && (
                          <button
                            type="button"
                            onClick={() => {
                              setShowChangelogModal(false);
                              void handleInstallSelfUpdate();
                            }}
                            className="h-6 px-2.5 rounded-md bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11px] font-medium cursor-pointer"
                          >
                            立即更新
                          </button>
                        )}
                    </div>
                    {selfUpdateNoteLines.length > 0 ? (
                      <ul className="space-y-1.5 text-[12px] text-[var(--text-primary)] leading-relaxed">
                        {selfUpdateNoteLines.map((line, idx) => (
                          <li key={idx} className="flex items-start gap-2">
                            <span className="text-[var(--accent)] select-none shrink-0">•</span>
                            <span>{line}</span>
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <div className="text-[12px] text-[var(--text-secondary)]">
                        包含稳定性与体验优化，点击「立即更新」即可升级。
                      </div>
                    )}
                  </div>
                )}

              {CHANGELOG_RELEASES.map((release) => {
                const isCurrent = dashboard?.appVersion === release.version;
                return (
                  <div
                    key={release.version}
                    className="rounded-[12px] border border-[var(--border)] bg-[var(--bg-subtle)]/45 p-3.5 flex flex-col gap-2"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-2">
                        <span className="text-[13px] font-semibold text-[var(--text-primary)] tabular-nums">
                          v{release.version}
                        </span>
                        {isCurrent && (
                          <span className="text-[10px] px-1.5 py-0.5 rounded bg-[var(--accent-soft)] border border-[var(--accent-border)] text-[var(--accent)] font-medium">
                            当前版本
                          </span>
                        )}
                      </div>
                      {release.date && (
                        <span className="text-[11px] text-[var(--text-muted)] tabular-nums">
                          {release.date}
                        </span>
                      )}
                    </div>
                    <ul className="space-y-1.5 text-[12px] text-[var(--text-secondary)] leading-relaxed">
                      {release.items.map((item, idx) => (
                        <li key={idx} className="flex items-start gap-2">
                          <span className="text-[var(--accent)] select-none shrink-0">•</span>
                          <span>{item}</span>
                        </li>
                      ))}
                    </ul>
                  </div>
                );
              })}
            </div>

            <div className="px-5 py-3 border-t border-[var(--border)] flex items-center justify-between gap-2 shrink-0 bg-[var(--bg-card)]">
              <button
                type="button"
                onClick={() => void api.openUrl(TAKO_RELEASES_URL)}
                className="inline-flex items-center gap-1.5 text-[12px] text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"
              >
                <ExternalLink className="h-3.5 w-3.5" />
                <span>GitHub Releases</span>
              </button>
              <button
                type="button"
                onClick={() => setShowChangelogModal(false)}
                className="h-8 px-3.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] cursor-pointer"
              >
                关闭
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Startup Unpatched Chinese Localization Prompt Modal */}
      {unpatchedPromptApps.length > 0 && !uiPatchProgress && (
        <div
          className="fixed inset-0 z-50 bg-black/40 backdrop-blur-[2px] flex items-center justify-center p-4"
          onClick={() => setUnpatchedPromptApps([])}
        >
          <div
            data-testid="startup-chinese-prompt-modal"
            className="w-full max-w-[420px] rounded-[16px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-md)] p-5 flex flex-col gap-3.5"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="flex items-start justify-between gap-3">
              <div className="flex items-center gap-2.5 min-w-0">
                <div className="w-9 h-9 rounded-[10px] bg-[var(--accent-soft)] border border-[var(--accent-border)] text-[var(--accent)] flex items-center justify-center shrink-0">
                  <Globe className="h-4.5 w-4.5" />
                </div>
                <div className="min-w-0">
                  <div className="text-[14.5px] font-semibold text-[var(--text-primary)]">
                    检测到应用尚未汉化
                  </div>
                  <div className="text-[11.5px] text-[var(--text-muted)]">
                    可一键开启简体中文，支持随时无损还原
                  </div>
                </div>
              </div>
              <button
                type="button"
                aria-label="关闭"
                onClick={() => setUnpatchedPromptApps([])}
                className="w-7 h-7 rounded-[8px] flex items-center justify-center text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] cursor-pointer shrink-0"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="text-[12.5px] text-[var(--text-secondary)] leading-relaxed">
              检测到当前已安装的{" "}
              <span className="font-semibold text-[var(--text-primary)]">
                {unpatchedPromptApps.map((id) => APP_DISPLAY_NAMES[id] ?? id).join("、")}
              </span>{" "}
              还没有汉化，是否要直接一键汉化？后续汉化词典更新时，Tako Switch 也会自动帮你同步更新。
            </div>

            <div className="flex items-center justify-end gap-2 pt-1">
              <button
                type="button"
                onClick={() => setUnpatchedPromptApps([])}
                className="h-8.5 px-3.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12.5px] font-medium text-[var(--text-secondary)] cursor-pointer"
              >
                暂不汉化
              </button>
              <button
                type="button"
                data-testid="startup-chinese-prompt-confirm"
                disabled={togglingChineseUi || anyAppBusy}
                onClick={() => {
                  setUnpatchedPromptApps([]);
                  void runSetPreferChineseUi(true);
                }}
                className="h-8.5 px-4 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12.5px] font-medium cursor-pointer disabled:opacity-60"
              >
                立即汉化
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Update Preview & Changelog Confirmation Modal */}
      <UpdatePreviewModal
        target={updatePreviewTarget}
        confirming={
          selfUpdateStatus === "downloading" ||
          (updatePreviewTarget?.kind === "app"
            ? Boolean(busyApps[updatePreviewTarget.appId])
            : false)
        }
        onConfirm={handleConfirmUpdatePreview}
        onCancel={() => setUpdatePreviewTarget(null)}
        onOpenFullChangelog={() => setShowChangelogModal(true)}
      />

      {/* UI Patch Permission Modal */}
      <UiPatchPermissionModal
        prompts={permissionPrompts}
        retrying={retryingPermission || togglingChineseUi || anyAppBusy}
        onOpenMacosSettings={() => void handleOpenMacosAppManagementSettings()}
        onRetry={() => void handleRetryPermissionAction()}
        onDismiss={() => setPermissionPrompts([])}
      />

      {/* Model Picker & Plaza Modal */}
      {modelModalApp !== null && (
        <Suspense
          fallback={
            <div className="fixed inset-0 z-50 flex items-center justify-center p-4 bg-[var(--backdrop)]">
              <div className="px-4 py-2.5 rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] text-[12px] text-[var(--text-muted)] shadow-[var(--shadow-modal)]">
                正在加载模型目录…
              </div>
            </div>
          }
        >
          <ModelPickerModal
            appId={modelModalApp}
            uiMode={uiMode}
            onSwitchToDeveloperMode={() =>
              handleChangeUiMode(
                "developer",
                "已切换到开发者模式，已恢复完整模型目录与原自定义配置",
              )
            }
            appName={APP_DISPLAY_NAMES[modelModalApp]}
            appRunning={Boolean(
              dashboard?.apps.find((a) => a.id === modelModalApp)?.running,
            )}
            loggedIn={Boolean(dashboard?.account.loggedIn)}
            apps={dashboard?.apps}
            onClose={() => setModelModalApp(null)}
            onSaved={(savedAppId, nextState, restarted) => {
              const wasRunning = Boolean(
                dashboard?.apps.find((a) => a.id === savedAppId)?.running,
              );
              setDashboard((prev) =>
                prev
                  ? {
                      ...prev,
                      state: nextState,
                      apps: restarted
                        ? prev.apps.map((a) =>
                            a.id === savedAppId ? { ...a, running: true } : a,
                          )
                        : prev.apps,
                    }
                  : prev,
              );
              setModelModalApp(null);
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
            }}
          />
        </Suspense>
      )}

      {/* Tako In-App Announcements (bell drawer + banner detail + important popup) */}
      {showAnnouncementDrawer && (
        <AnnouncementDrawer
          announcements={publishedAnnouncements}
          readIds={readAnnouncementIds}
          loading={announcementsLoading}
          onClose={() => setShowAnnouncementDrawer(false)}
          onRefresh={() => void loadAnnouncements(true)}
          onMarkRead={(ids) => void markAnnouncementsRead(ids)}
          onOpen={(announcement) => setAnnouncementDetail(announcement)}
        />
      )}
      {announcementDetail && (
        <AnnouncementDetailModal
          announcement={announcementDetail}
          onClose={() => setAnnouncementDetail(null)}
          onMarkRead={(ids) => void markAnnouncementsRead(ids)}
          onQuickAction={handleAnnouncementQuickAction}
        />
      )}
      {announcementPopup && (
        <AnnouncementPopupModal
          announcement={announcementPopup}
          onAcknowledge={() => {
            void markAnnouncementsRead([
              announcementReadKey(announcementPopup),
            ]);
            setAnnouncementPopup(null);
          }}
          onQuickAction={handleAnnouncementQuickAction}
        />
      )}

      {/* In-App Problem Feedback Modal (lazy-loaded on demand) */}
      {showFeedbackModal && (
        <Suspense fallback={null}>
          <FeedbackModal
            open={showFeedbackModal}
            onClose={() => setShowFeedbackModal(false)}
          />
        </Suspense>
      )}
    </div>
  );
}
