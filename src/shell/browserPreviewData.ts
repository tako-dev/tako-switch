import type {
  AppId,
  AppMode,
  AppSnapshot,
  CloudSeatsSnapshot,
  CodexLoginProbe,
  DashboardPayload,
  TakoAnnouncement,
} from "../lib/api";
import type { ThemePref, UiDensity } from "../components/UiPrimitives";

export function isBrowserPreview(): boolean {
  return (
    typeof window !== "undefined" &&
    !("__TAURI_INTERNALS__" in window) &&
    new URLSearchParams(window.location.search).has("preview")
  );
}

export function browserPreviewAuth(params: URLSearchParams): CodexLoginProbe {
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

export function browserPreviewDashboard(): DashboardPayload {
  const app = (id: AppId, name: string, mode: AppMode): AppSnapshot => ({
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

export function browserPreviewAnnouncements(): TakoAnnouncement[] {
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

export function browserPreviewCloudSeats(params: URLSearchParams): CloudSeatsSnapshot {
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
    user: { userId: 1, username: "shiroha", group: "vip", remainCny: 825.0 },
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

export function loadInitialTheme(): ThemePref {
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

export function loadInitialDensity(): UiDensity {
  try {
    const saved = localStorage.getItem("tako-switch-density");
    if (saved === "compact" || saved === "comfortable") return saved;
  } catch {
    // ignore storage errors
  }
  return "compact";
}
