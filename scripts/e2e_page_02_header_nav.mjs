import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const outputDir =
  process.env.PAGE02_SCREENSHOT_DIR ??
  path.join(process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"), "page-02-header-nav");
await mkdir(outputDir, { recursive: true });

async function loadChromium() {
  const customModule = process.env.PLAYWRIGHT_MODULE;
  const mod = customModule
    ? await import(pathToFileURL(path.resolve(customModule)).href)
    : await import("playwright");
  return mod.chromium;
}

async function launchBrowser(chromium) {
  const candidates = [
    ...(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH
      ? [
          {
            headless: true,
            executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH,
          },
        ]
      : []),
    { headless: true },
    { headless: true, channel: "chrome" },
    {
      headless: true,
      executablePath:
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    },
  ];
  let lastErr;
  for (const opts of candidates) {
    try {
      return await chromium.launch(opts);
    } catch (err) {
      lastErr = err;
    }
  }
  throw lastErr;
}

function installPage02Mock(config) {
  localStorage.setItem("tako-switch-theme", config.theme ?? "light");
  localStorage.setItem("tako-switch-density", config.density ?? "compact");

  const clone = (v) => structuredClone(v);
  const calls = [];
  const openUrls = [];
  window.__PAGE02_CALLS__ = calls;
  window.__OPEN_URLS__ = openUrls;

  const scenario = config.scenario ?? "personal";
  const isEnterpriseScenario =
    scenario === "enterprise_capped" || scenario === "enterprise_unlimited";
  const isEnterpriseUnlimited = scenario === "enterprise_unlimited";
  const baseOrigin = "https://tako.shiroha.tech";
  let loggedIn = scenario !== "guest" && scenario !== "guest_with_saved";
  let activeKeyId = loggedIn ? "key-a" : null;

  const savedKeysList =
    scenario === "guest"
      ? []
      : [
          {
            id: "key-a",
            maskedKey: "cr_aaaa…1111",
            userName: "ShirohaAlice",
            keyName: isEnterpriseScenario
              ? "研发A-专属Key"
              : "takoswitch@mac-a1b2",
            alias: null,
            displayLabel: isEnterpriseScenario
              ? "ShirohaAlice - 研发A-专属Key"
              : "ShirohaAlice - 主力密钥",
            authSource: isEnterpriseScenario ? "manual" : "oauth",
            active: activeKeyId === "key-a",
          },
          {
            id: "key-b",
            maskedKey: "cr_bbbb…2222",
            userName: "BetaBob",
            keyName: "takoswitch@win-b3c4",
            alias: "副号",
            displayLabel: "BetaBob - 副号",
            authSource: "manual",
            active: activeKeyId === "key-b",
          },
        ];

  const keyProfiles = {
    "key-a": {
      maskedKey: "cr_aaaa…1111",
      userName: "ShirohaAlice",
      keyName: isEnterpriseScenario ? "研发A-专属Key" : "takoswitch@mac-a1b2",
      activeKeyAlias: null,
      displayLabel: isEnterpriseScenario
        ? "ShirohaAlice - 研发A-专属Key"
        : "ShirohaAlice - 主力密钥",
      planName: isEnterpriseScenario ? null : "Pro",
      walletRemain: isEnterpriseUnlimited
        ? null
        : isEnterpriseScenario
          ? 5000000
          : 6170000,
      walletUsed: isEnterpriseUnlimited
        ? 2500000
        : isEnterpriseScenario
          ? 1250000
          : 44050000,
      walletRemainUsd: isEnterpriseUnlimited
        ? null
        : isEnterpriseScenario
          ? 10.0
          : 12.34,
      walletUsedUsd: isEnterpriseUnlimited
        ? 5.0
        : isEnterpriseScenario
          ? 2.5
          : 88.1,
      quota: isEnterpriseScenario
        ? null
        : {
            windowCostLimit: 10,
            windowUsed: 4.2,
            windowMinutes: 300,
            dailyCostLimit: 0,
            dailyUsed: 0,
            weeklyCostLimit: 50,
            weeklyUsed: 15.5,
          },
    },
    "key-b": {
      maskedKey: "cr_bbbb…2222",
      userName: "BetaBob",
      keyName: "takoswitch@win-b3c4",
      activeKeyAlias: "副号",
      displayLabel: "BetaBob - 副号",
      planName: "Lite",
      walletRemain: 20000000,
      walletUsed: 500000,
      walletRemainUsd: 40.0,
      walletUsedUsd: 1.0,
      quota: null,
    },
  };

  function syncActiveFlags() {
    for (const k of savedKeysList) {
      k.active = loggedIn && k.id === activeKeyId;
    }
  }

  function buildCurrentAccount() {
    syncActiveFlags();
    if (!loggedIn || !activeKeyId) {
      return {
        loggedIn: false,
        baseUrl: baseOrigin,
        maskedKey: null,
        userName: null,
        keyName: null,
        activeKeyId: null,
        activeKeyAlias: null,
        displayLabel: null,
        savedKeys: clone(savedKeysList),
        planName: null,
        walletRemain: null,
        walletUsed: null,
        walletRemainUsd: null,
        walletUsedUsd: null,
        quota: null,
        growthSupported: true,
        accountMode: "personal",
        usageScope: "account",
        referralEnabled: true,
        tokenQuota: null,
        error: null,
      };
    }
    const p = keyProfiles[activeKeyId];
    return {
      loggedIn: true,
      baseUrl: baseOrigin,
      maskedKey: p.maskedKey,
      userName: p.userName,
      keyName: p.keyName,
      activeKeyId,
      activeKeyAlias: p.activeKeyAlias,
      displayLabel: p.displayLabel,
      savedKeys: clone(savedKeysList),
      planName: p.planName,
      walletRemain: p.walletRemain,
      walletUsed: p.walletUsed,
      walletRemainUsd: p.walletRemainUsd,
      walletUsedUsd: p.walletUsedUsd,
      quota: p.quota,
      growthSupported: true,
      accountMode: isEnterpriseScenario ? "enterprise" : "personal",
      usageScope: isEnterpriseScenario ? "token" : "account",
      referralEnabled: !isEnterpriseScenario,
      tokenQuota: isEnterpriseScenario
        ? {
            id: isEnterpriseUnlimited ? 202 : 101,
            name: "研发A-专属Key",
            unlimitedQuota: isEnterpriseUnlimited,
            remainQuota: isEnterpriseUnlimited ? null : 5000000,
            usedQuota: isEnterpriseUnlimited ? 2500000 : 1250000,
            remainUsd: isEnterpriseUnlimited ? null : 10.0,
            usedUsd: isEnterpriseUnlimited ? 5.0 : 2.5,
            expiredTime: isEnterpriseUnlimited ? 0 : 1893427200,
          }
        : null,
      error: null,
    };
  }

  function buildGrowthSnapshot(days = 7) {
    if (!loggedIn || !activeKeyId) {
      return {
        supported: true,
        accountKey: "guest",
        fetchedAtUnix: 1796101200,
        stale: false,
        usage: null,
        referral: null,
        error: null,
      };
    }
    const p = keyProfiles[activeKeyId];
    if (isEnterpriseScenario) {
      return {
        supported: true,
        accountKey: "101:ent",
        accountMode: "enterprise",
        usageScope: "token",
        fetchedAtUnix: 1796101200,
        stale: false,
        usage: {
          schemaVersion: 1,
          generatedAt: 1796101200,
          quotaPerUnit: 500000,
          accountMode: "enterprise",
          usageScope: "token",
          account: {
            remainQuota: isEnterpriseUnlimited ? 0 : 5000000,
            usedQuota: isEnterpriseUnlimited ? 2500000 : 1250000,
            remainUsd: isEnterpriseUnlimited ? 0 : 10.0,
            usedUsd: isEnterpriseUnlimited ? 5.0 : 2.5,
            planName: "",
          },
          token: {
            id: isEnterpriseUnlimited ? 202 : 101,
            name: "研发A-专属Key",
            unlimitedQuota: isEnterpriseUnlimited,
            remainQuota: isEnterpriseUnlimited ? 0 : 5000000,
            usedQuota: isEnterpriseUnlimited ? 2500000 : 1250000,
            remainUsd: isEnterpriseUnlimited ? 0 : 10.0,
            usedUsd: isEnterpriseUnlimited ? 5.0 : 2.5,
            expiredTime: isEnterpriseUnlimited ? 0 : 1893427200,
          },
          windows: [],
          mainQuota: null,
          range: {
            days,
            start: 1795536000,
            end: 1796101200,
            dayBucket: "Asia/Shanghai",
          },
          todayConsumeUsd: 0.62,
          daily: [{ date: "2026-12-01", consumeUsd: 0.62, creditUsd: 0 }],
          summary: { totalConsumeUsd: 2.5, requests: 210 },
          topModels: [
            {
              model: "claude-sonnet-4-5",
              requests: 126,
              promptTokens: 3200000,
              completionTokens: 165000,
              costUsd: 1.55,
              share: 0.62,
            },
          ],
          topModelsTruncated: false,
        },
        referral: null,
        error: null,
      };
    }
    return {
      supported: true,
      accountKey: activeKeyId,
      fetchedAtUnix: 1796101200,
      stale: false,
      usage: {
        schemaVersion: 1,
        generatedAt: 1796101200,
        quotaPerUnit: 500000,
        account: {
          remainQuota: p.walletRemain ?? 0,
          usedQuota: p.walletUsed ?? 0,
          remainUsd: p.walletRemainUsd ?? 0,
          usedUsd: p.walletUsedUsd ?? 0,
          planName: p.planName ?? "Pro",
        },
        windows: [],
        mainQuota: null,
        range: {
          days,
          start: 1795536000,
          end: 1796101200,
          dayBucket: "Asia/Shanghai",
        },
        todayConsumeUsd: 0.84,
        daily: [{ date: "2026-12-01", consumeUsd: 0.84, creditUsd: 0 }],
        summary: { totalConsumeUsd: 5.12, requests: 320 },
        topModels: [
          {
            model: "claude-sonnet-4-5",
            requests: 200,
            promptTokens: 2000000,
            completionTokens: 100000,
            costUsd: 3.1,
            share: 0.61,
          },
        ],
        topModelsTruncated: false,
      },
      referral: {
        schemaVersion: 1,
        code: "a1B2c3D4e5F6g7H8i9J0kL",
        signUpPath: "/sign-up?aff=",
        rewardsFrozen: false,
        inviterBound: true,
        program: {
          trialActive: true,
          trialUsd: "5",
          rebateRateBps: 500,
          availableSlots: 2,
          slotExpiringAt: 1796500000,
          rewardedInviteLimit: 0,
          rewardedInvitesUsed: 0,
        },
        stats: {
          inviteeTotal: 3,
          currentMonthRebateQuota: 600000,
          currentMonthRebateUsd: 1.2,
          totalRebateQuota: 2400000,
          totalRebateUsd: 4.8,
        },
        invites: [],
        hasMore: false,
      },
      error: null,
    };
  }

  const nowIso = new Date(Date.now() - 3600 * 1000).toISOString();
  const announcements =
    config.announcements ?? [
      {
        id: "ann-1",
        content:
          "# Claude Sonnet 4.6 极速通道上线\n\n- 全量密钥自动升级高并发路由\n- 支持 200K 上下文缓存加速",
        extra: "遇到问题可在通用设置中运行网络诊断。",
        type: "default",
        publishDate: nowIso,
        popup: false,
        popupVersion: 1,
      },
      {
        id: "ann-2",
        content:
          "# Gemini 系列推理价格下调 50%\n\n`gemini-2.5-pro` 与 `gemini-2.5-flash` 输入输出计费同步减半。",
        extra: "",
        type: "success",
        publishDate: "2026-12-20T08:30:00.000Z",
        popup: false,
        popupVersion: 1,
      },
      {
        id: "ann-3",
        content:
          "# 凌晨机房链路热切换维护完成\n\n全部网关节点零中断平滑迁移完毕。",
        extra: "",
        type: "ongoing",
        publishDate: "2026-12-18T02:00:00.000Z",
        popup: false,
        popupVersion: 1,
      },
    ];

  const state = {
    baseUrl: baseOrigin,
    manifestUrl: `${baseOrigin}/manifest.json`,
    fallbackManifestUrl: `${baseOrigin}/manifest.json`,
    autoCheckUpdates: false,
    preferChineseUi: true,
    showTrayBalance: true,
    bypassSystemProxy: true,
    telemetryEnabled: true,
    autoLaunchAtLogin: true,
    themePref: config.theme ?? "light",
    uiDensity: config.density ?? "compact",
    uiMode: config.uiMode ?? "developer",
    uiModeSelected: true,
    hideGrowthCard: false,
    readAnnouncementIds: config.readAnnouncementIds ?? [],
    mcp: {
      image: true,
      video: true,
      audio: true,
      search: true,
      consult: true,
      webPage: false,
      outputDir: "/tmp/tako-media",
      consultModel: "claude-sonnet-4-5",
    },
  };

  const apps = ["claude", "codex", "antigravity", "workbuddy", "dsh-tako"].map(
    (id) => ({
      id,
      name: id,
      mode: "tako",
      mcpEnabled: true,
      hasBackup: true,
      running: false,
      chineseConfigured: true,
      install: {
        installed: true,
        version: "1.5.0",
        installPath: null,
        installKind: null,
      },
      diagnostic: { ok: true, issues: [], notes: [] },
      uiPatch: {
        status: "patched",
        patchVersion: "1.0.0",
        updateAvailable: false,
        hasValidBackup: true,
        targetAsarPath: null,
        note: null,
      },
    }),
  );

  // Simulate pending update in cachedManifest to verify TopHeaderBar does NOT render noisy update nag dots
  const cachedManifest = config.mockPendingUpdate
    ? {
        updatedAt: "2026-12-30T00:00:00Z",
        apps: {
          claude: {
            version: "9.9.9",
            notes: "mock update",
            platforms: {},
          },
        },
      }
    : null;

  const now = Date.now();
  const in3h = new Date(now + 3 * 3600 * 1000).toISOString();
  const in5d = new Date(now + 5 * 24 * 3600 * 1000).toISOString();
  const in25d = new Date(now + 25 * 24 * 3600 * 1000).toISOString();

  const cloudSeatsSnapshot = {
    allowed: Boolean(config.cloudSeatsAllowed ?? true),
    gatewayUrl: "https://seat.shiroha.tech",
    seatsWebUrl: "https://tako.shiroha.tech/seats",
    takoCliInstalled: true,
    takoCliVersion: "0.3.84",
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
    activeLeases: [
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
    activeSubscriptions: [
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
    mySummary: {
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
      assignedAccounts: [],
      boundDevices: [],
    },
  };

  let callbackId = 0;
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener: () => {},
  };
  window.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { label: "main", windowLabel: "main" },
    },
    transformCallback: () => ++callbackId,
    unregisterCallback: () => {},
    invoke: async (command, args = {}) => {
      calls.push({ command, args: clone(args) });
      if (command.startsWith("plugin:event|")) return ++callbackId;
      switch (command) {
        case "get_dashboard":
          return clone({
            account: buildCurrentAccount(),
            state,
            apps,
            cachedManifest,
            localGatewayHealthy: true,
            localGatewayUrl: "http://127.0.0.1:18419",
            appVersion: "2.4.38",
            os: config.os ?? "macos",
            uiPatchPrompts: [],
          });
        case "get_running_states":
          return Object.fromEntries(apps.map((a) => [a.id, false]));
        case "sync_window_theme":
          return null;
        case "save_settings":
          Object.assign(state, args.input);
          return clone(state);
        case "open_url":
          openUrls.push(args.url);
          return null;
        case "login_oauth": {
          loggedIn = true;
          if (!savedKeysList.some((k) => k.id === "key-a")) {
            savedKeysList.push({
              id: "key-a",
              maskedKey: "cr_aaaa…1111",
              userName: "ShirohaAlice",
              keyName: "takoswitch@mac-a1b2",
              alias: null,
              displayLabel: "ShirohaAlice - 主力密钥",
              authSource: "oauth",
              active: true,
            });
          }
          activeKeyId = "key-a";
          return clone(buildCurrentAccount());
        }
        case "add_saved_key": {
          const newId = `key-${savedKeysList.length + 1}`;
          const alias = args.alias || "新密钥";
          const displayLabel = `Charlie - ${alias}`;
          keyProfiles[newId] = {
            maskedKey: "cr_cccc…3333",
            userName: "Charlie",
            keyName: "takoswitch@cli-c5d6",
            activeKeyAlias: alias,
            displayLabel,
            planName: "Pro",
            walletRemain: 12500000,
            walletUsed: 1000000,
            walletRemainUsd: 25.0,
            walletUsedUsd: 2.0,
            quota: null,
          };
          savedKeysList.push({
            id: newId,
            maskedKey: "cr_cccc…3333",
            userName: "Charlie",
            keyName: "takoswitch@cli-c5d6",
            alias,
            displayLabel,
            authSource: "manual",
            active: Boolean(args.activate),
          });
          if (args.activate || !loggedIn) {
            loggedIn = true;
            activeKeyId = newId;
          }
          return clone(buildCurrentAccount());
        }
        case "switch_saved_key":
          loggedIn = true;
          activeKeyId = args.keyId;
          return clone(buildCurrentAccount());
        case "remove_saved_key": {
          const idx = savedKeysList.findIndex((k) => k.id === args.keyId);
          if (idx >= 0) savedKeysList.splice(idx, 1);
          if (activeKeyId === args.keyId) {
            activeKeyId = savedKeysList[0]?.id ?? null;
            loggedIn = Boolean(activeKeyId);
          }
          return clone(buildCurrentAccount());
        }
        case "logout_account":
          loggedIn = false;
          activeKeyId = null;
          return clone(buildCurrentAccount());
        case "fetch_tako_announcements":
          return clone(announcements);
        case "mark_announcements_read": {
          const merged = new Set([
            ...(state.readAnnouncementIds ?? []),
            ...(args.ids ?? []),
          ]);
          state.readAnnouncementIds = Array.from(merged);
          return clone(state);
        }
        case "get_growth_summary":
          return clone(buildGrowthSnapshot(7));
        case "get_growth_snapshot":
          return clone(buildGrowthSnapshot(args.days === 30 ? 30 : 7));
        case "get_cloud_seats_snapshot":
          return clone(cloudSeatsSnapshot);
        case "get_extensions_summary":
          return {
            mcpCount: 2,
            skillsCount: 3,
            skillsUpdatableCount: 0,
            pluginsCount: 1,
            promptsCount: 2,
          };
        case "get_edgeone_status":
          return {
            nodeAvailable: true,
            nodeVersion: "v20.11.0",
            cliInstalled: false,
            cliVersion: null,
            authenticated: false,
            accountName: null,
            accountId: null,
            workspaceId: null,
            workspaceName: null,
            plan: null,
            workspaceStatus: null,
            workspaces: [],
            error: null,
          };
        case "list_edgeone_sites":
          return [];
        case "get_ide_plugins_snapshot":
          return { editors: [] };
        case "get_cli_tools_snapshot":
          return {
            takoCliInstalled: true,
            takoCliVersion: "0.3.84",
            takoCliUpdateAvailable: false,
            takoCliLatestVersion: "0.3.84",
            authSynced: true,
            terminals: [],
            tools: [],
          };
        case "codex_login_probe":
          return { loggedIn: false, authMode: null, email: null };
        case "check_app_updates":
          return { manifest: cachedManifest, updates: {} };
        case "check_self_update_smart":
          return { available: false, version: null, notes: null, source: null };
        default:
          return null;
      }
    },
  };
}

async function assertHeaderGeometry(page, label) {
  const report = await page.evaluate(() => {
    const header = document.querySelector("header");
    if (!header) return null;
    const children = Array.from(header.children).map((el) =>
      el.getBoundingClientRect(),
    );
    const headerOverflow = header.scrollWidth - header.clientWidth;
    const docOverflow =
      document.documentElement.scrollWidth -
      document.documentElement.clientWidth;
    const headerOverlap =
      children.length === 3 &&
      (children[0].right > children[2].left + 1 ||
        (children[1].width > 10 &&
          (children[0].right > children[1].left + 1 ||
            children[1].right > children[2].left + 1)));
    const winClose = header.querySelector('[data-testid="win-btn-close"]');
    const winCloseRight = winClose ? winClose.getBoundingClientRect().right : null;
    const vw = window.innerWidth;
    const headerText = header.innerText || "";
    return {
      headerOverflow,
      docOverflow,
      headerOverlap,
      winCloseOverflow: winCloseRight !== null ? winCloseRight - vw : 0,
      hasVersionPill: /\bv\d+\.\d+\.\d+\b/.test(headerText),
      hasWhitelistWord:
        headerText.includes("白名单") || headerText.includes("内测"),
      hasUpdatePulseNag: Boolean(
        header.querySelector(
          '[data-testid="topbar-general-settings"] .animate-pulse',
        ),
      ),
    };
  });
  assert.ok(report, `[${label}] header must exist`);
  assert.ok(
    report.headerOverflow <= 1,
    `[${label}] header horizontal overflow=${report.headerOverflow}`,
  );
  assert.ok(
    report.docOverflow <= 1,
    `[${label}] document horizontal overflow=${report.docOverflow}`,
  );
  assert.ok(
    report.winCloseOverflow <= 1,
    `[${label}] win-btn-close right edge overflow=${report.winCloseOverflow}`,
  );
  assert.equal(
    report.headerOverlap,
    false,
    `[${label}] header left/right clusters overlapped`,
  );
  assert.equal(
    report.hasVersionPill,
    false,
    `[${label}] redundant version pill should be cut from header`,
  );
  assert.equal(
    report.hasWhitelistWord,
    false,
    `[${label}] header must never contain 白名单 or 内测`,
  );
  assert.equal(
    report.hasUpdatePulseNag,
    false,
    `[${label}] settings gear must not render pulsing update nag badge`,
  );
}

const server = await createServer({
  root,
  server: {
    host: "127.0.0.1",
    port: 0,
    strictPort: false,
    hmr: false,
    watch: null,
  },
});

const savedScreenshots = [];

let browser;
try {
  await server.listen();
  const address = server.httpServer.address();
  const port = typeof address === "object" && address ? address.port : 1420;
  const url = `http://127.0.0.1:${port}/`;

  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  async function openPage(mockConfig, viewport = { width: 980, height: 720 }) {
    const context = await browser.newContext({
      viewport,
      reducedMotion: "reduce",
    });
    const page = await context.newPage();
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    await page.addInitScript(installPage02Mock, mockConfig);
    await page.goto(url, { waitUntil: "networkidle" });
    return { context, page, pageErrors };
  }

  async function capture(page, filename) {
    await page.waitForTimeout(220);
    const fullPath = path.join(outputDir, filename);
    await page.screenshot({ path: fullPath, fullPage: false });
    savedScreenshots.push(fullPath);
  }

  // =========================================================================
  // Flow (a): Logged-out Guest Header -> Key Modal & OAuth Login CTA
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      scenario: "guest",
      theme: "light",
      uiMode: "simple",
      readAnnouncementIds: ["ann-1", "ann-2", "ann-3"],
    });

    await page.getByTestId("topbar-brand-title").waitFor({ state: "visible" });
    // Option A: pure brand lockup on top-left (no top-left mode switcher pill clutter)
    assert.equal(await page.getByTestId("topbar-mode-switcher").count(), 0);
    assert.equal(await page.getByTestId("primary-nav-tabs").count(), 0);
    await page.getByTestId("topbar-key-login").waitFor({ state: "visible" });
    await page.getByTestId("header-register").waitFor({ state: "visible" });
    await page.getByTestId("topbar-oauth-login").waitFor({ state: "visible" });

    assert.equal(await page.getByTestId("topbar-recharge").count(), 0);
    assert.equal(await page.getByTestId("topbar-key-switcher").count(), 0);
    await assertHeaderGeometry(page, "guest-light");

    await capture(page, "01-guest-header-light.png");

    // Key login modal opens & cancels cleanly
    await page.getByTestId("topbar-key-login").click();
    const keyInput = page.locator('input[placeholder="cr_... 或 sk-..."]');
    await keyInput.waitFor({ state: "visible" });
    await page.getByRole("button", { name: "取消", exact: true }).click();
    await keyInput.waitFor({ state: "hidden" });

    // Primary login CTA triggers login_oauth and switches header to logged-in state
    await page.getByTestId("topbar-oauth-login").click();
    await page.getByTestId("topbar-key-switcher").waitFor({ state: "visible" });
    assert.ok(
      (await page.getByTestId("topbar-key-switcher").innerText()).includes(
        "$12.34",
      ),
      "Guest OAuth login should transition header to logged-in balance view",
    );

    assert.deepEqual(pageErrors, [], `Flow (a) pageErrors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  // =========================================================================
  // Flow (b): Personal Logged-in Header -> Balance, Multi-Key Switcher,
  //           Add Key, Open Settings, Mode Toggle, Route Navigation & Breadcrumbs
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      scenario: "personal",
      theme: "light",
      uiMode: "simple",
      mockPendingUpdate: true,
      cloudSeatsAllowed: true,
      readAnnouncementIds: ["ann-1", "ann-2", "ann-3"],
    });

    await page.getByTestId("topbar-brand-title").waitFor({ state: "visible" });
    await assertHeaderGeometry(page, "personal-simple-light");

    // Option A: Simple View hides center 4-tab nav; bottom link or Gear popover toggles Simple <-> Full view
    assert.equal(await page.getByTestId("primary-nav-tabs").count(), 0);
    await page.getByTestId("simple-expand-full-view").click();
    await page.getByTestId("primary-nav-tabs").waitFor({ state: "visible" });
    await assertHeaderGeometry(page, "personal-full-light");

    // Toggle back to Simple View via Gear popover switch, then back to Full View
    await page.getByTestId("topbar-gear-menu").click();
    await page.getByTestId("topbar-mode-switcher").waitFor({ state: "visible" });
    await page.getByTestId("gear-simple-view-switch").click();
    assert.equal(await page.getByTestId("primary-nav-tabs").count(), 0);
    await page.getByTestId("gear-simple-view-switch").click();
    await page.getByTestId("primary-nav-tabs").waitFor({ state: "visible" });
    await page.keyboard.press("Escape");

    // Recharge button opens /wallet
    await page.getByTestId("topbar-recharge").click();
    assert.equal(
      await page.evaluate(() => window.__OPEN_URLS__.at(-1)),
      "https://tako.shiroha.tech/wallet",
    );

    // Verify initial balance & clean collapsed pill (no inline planName "Pro" clutter)
    const initialPillText = await page
      .getByTestId("topbar-key-switcher")
      .innerText();
    assert.ok(initialPillText.includes("ShirohaAlice - 主力密钥"));
    assert.ok(initialPillText.includes("$12.34"));
    assert.ok(
      !initialPillText.includes("Pro"),
      `Collapsed key pill should omit planName clutter, got: ${initialPillText}`,
    );

    // Open multi-key switcher dropdown & verify subtracted clutter is absent
    await page.getByTestId("topbar-key-switcher").click();
    await page.getByTestId("popover-add-key").waitFor({ state: "visible" });
    await page.getByTestId("popover-growth-strip").waitFor({ state: "visible" });
    assert.equal(
      await page.getByText("5 小时窗口已用").count(),
      0,
      "Duplicate 5h quota bar must be cut from key switcher popover",
    );
    assert.equal(
      await page.getByTestId("popover-reopen-mode-guide").count(),
      0,
      "Redundant mode guide link must be cut from key switcher popover",
    );

    await capture(page, "02-personal-key-switcher-light.png");

    // Switch key -> BetaBob ($40.00), ensure alias "副号" is not duplicated in collapsed pill
    await page.getByText("BetaBob - 副号").click();
    await page.waitForFunction(() =>
      document
        .querySelector('[data-testid="topbar-key-switcher"]')
        ?.innerText.includes("$40.00"),
    );
    const bobPillText = await page
      .getByTestId("topbar-key-switcher")
      .innerText();
    assert.equal(
      (bobPillText.match(/副号/g) ?? []).length,
      1,
      `Collapsed pill must not duplicate alias '副号': ${bobPillText}`,
    );

    // Add key from dropdown -> Charlie ($25.00)
    await page.getByTestId("topbar-key-switcher").click();
    await page.getByTestId("popover-add-key").click();
    await page
      .locator('input[placeholder="cr_... 或 sk-..."]')
      .fill("cr_cccc333344445555");
    await page
      .locator('input[placeholder="例如：主力 / 备用 / 测试"]')
      .fill("测试Key");
    await page
      .getByRole("button", { name: "验证并切换", exact: true })
      .click();
    await page.waitForFunction(() =>
      document
        .querySelector('[data-testid="topbar-key-switcher"]')
        ?.innerText.includes("$25.00"),
    );

    // Open settings from dropdown -> verify subpage breadcrumb & mode switcher hidden on subpage
    await page.getByTestId("topbar-key-switcher").click();
    await page
      .locator("header")
      .getByRole("button", { name: "设置", exact: true })
      .click();
    await page.getByTestId("topbar-back-home").waitFor({ state: "visible" });
    await page
      .getByTestId("settings-account-keys-card")
      .waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("topbar-subpage-title").innerText(),
      "偏好设置",
    );
    assert.equal(await page.getByTestId("primary-nav-tabs").count(), 0);
    await assertHeaderGeometry(page, "subpage-settings-light");
    await capture(page, "03-subpage-breadcrumb-settings-light.png");

    // Return home via breadcrumb button
    await page.getByTestId("topbar-back-home").click();
    await page.getByTestId("topbar-brand-title").waitFor({ state: "visible" });

    // Navigate to Cloud Seats via Antigravity's unified Route Popover -> verify commercial breadcrumb naming ("云端坐席", no "白名单"/"内测")
    await page.getByTestId("launcher-plan-select-antigravity").click();
    await page.getByTestId("popover-open-seats-panel").click();
    await page.getByTestId("topbar-back-home").waitFor({ state: "visible" });
    await page
      .getByTestId("cloud-seats-launch-hub")
      .waitFor({ state: "visible" });
    const seatsTitle = await page
      .getByTestId("topbar-subpage-title")
      .innerText();
    assert.equal(seatsTitle, "云端坐席");
    assert.ok(!seatsTitle.includes("白名单") && !seatsTitle.includes("内测"));
    await assertHeaderGeometry(page, "subpage-cloud-seats-light");
    await capture(page, "04-subpage-breadcrumb-cloud-seats-light.png");

    // Return home via Escape shortcut
    await page.keyboard.press("Escape");
    await page.getByTestId("topbar-brand-title").waitFor({ state: "visible" });

    // Also verify Simple Mode Cloud Seats quick entry (unified single component tree) -> breadcrumb -> return home
    await page.getByTestId("topbar-gear-menu").click();
    await page.getByTestId("gear-simple-view-switch").click();
    await page.keyboard.press("Escape");
    await page
      .getByTestId("open-cloud-seats-panel")
      .waitFor({ state: "visible" });
    await page.getByTestId("open-cloud-seats-panel").click();
    assert.equal(
      await page.getByTestId("topbar-subpage-title").innerText(),
      "云端坐席",
    );
    await page.getByTestId("topbar-back-home").click();
    await page.getByTestId("topbar-brand-title").waitFor({ state: "visible" });

    assert.deepEqual(pageErrors, [], `Flow (b) pageErrors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  // =========================================================================
  // Flow (c): Enterprise Capped & Enterprise Unlimited Header
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      scenario: "enterprise_capped",
      theme: "light",
      uiMode: "developer",
      readAnnouncementIds: ["ann-1", "ann-2", "ann-3"],
    });

    await page
      .getByTestId("topbar-enterprise-badge")
      .waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("topbar-recharge").count(),
      0,
      "Enterprise header must hide personal recharge button",
    );
    const switcherText = await page
      .getByTestId("topbar-key-switcher")
      .innerText();
    assert.ok(
      switcherText.includes("企业") && switcherText.includes("$10.00"),
      `Enterprise capped switcher unexpected: ${switcherText}`,
    );
    await assertHeaderGeometry(page, "enterprise-capped-light");

    await page.getByTestId("topbar-key-switcher").click();
    await page
      .getByTestId("popover-enterprise-badge")
      .waitFor({ state: "visible" });
    const quotaText = await page
      .getByTestId("popover-enterprise-quota")
      .innerText();
    assert.ok(
      quotaText.includes("当前密钥额度") &&
        quotaText.includes("$10.00") &&
        quotaText.includes("$2.50"),
      `Enterprise quota box unexpected: ${quotaText}`,
    );
    assert.equal(
      await page.getByTestId("popover-growth-strip").count(),
      0,
      "Enterprise popover must hide personal referral strip",
    );
    assert.equal(
      await page.getByRole("button", { name: "平台管理" }).count(),
      0,
      "Enterprise popover must hide personal console link",
    );
    await capture(page, "05-enterprise-capped-popover-light.png");

    await page.getByTestId("popover-enterprise-usage-strip").click();
    assert.equal(
      await page.getByTestId("topbar-subpage-title").innerText(),
      "当前密钥用量",
    );

    assert.deepEqual(
      pageErrors,
      [],
      `Flow (c-capped) pageErrors: ${pageErrors.join("; ")}`,
    );
    await context.close();
  }

  {
    const { context, page, pageErrors } = await openPage({
      scenario: "enterprise_unlimited",
      theme: "dark",
      uiMode: "simple",
      readAnnouncementIds: ["ann-1", "ann-2", "ann-3"],
    });

    assert.equal(await page.getByTestId("topbar-recharge").count(), 0);
    await page
      .getByTestId("topbar-token-unlimited")
      .waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("topbar-token-unlimited").innerText(),
      "无限额",
    );
    await assertHeaderGeometry(page, "enterprise-unlimited-dark");
    await capture(page, "06-enterprise-unlimited-dark.png");

    assert.deepEqual(
      pageErrors,
      [],
      `Flow (c-unlimited) pageErrors: ${pageErrors.join("; ")}`,
    );
    await context.close();
  }

  // =========================================================================
  // Flow (d) & (e): Announcement Banner -> Detail -> Mark Read -> Dismiss ->
  //                 Drawer View + Light <-> Dark Theme Toggle
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      scenario: "personal",
      theme: "light",
      uiMode: "simple",
      readAnnouncementIds: [],
    });

    // Bell dot is calm 7px indicator (no noisy numeric text inside dot)
    const bellDot = page.getByTestId("topbar-announcements-dot");
    await bellDot.waitFor({ state: "visible" });
    assert.equal(await bellDot.getAttribute("data-unread-count"), "3");
    assert.equal((await bellDot.innerText()).trim(), "");

    // Single-line compact non-intrusive announcement banner
    const banner = page.getByTestId("announcement-banner");
    await banner.waitFor({ state: "visible" });
    const bannerHeight = await banner.evaluate(
      (el) => el.getBoundingClientRect().height,
    );
    assert.ok(
      bannerHeight <= 42,
      `AnnouncementBanner must be compact single-line (<=42px), got ${bannerHeight}px`,
    );
    assert.ok(
      (await banner.innerText()).includes("Claude Sonnet 4.6 极速通道上线"),
    );
    await capture(page, "07-announcement-banner-light.png");

    // Click banner -> opens detail modal & marks ann-1 read -> banner advances to ann-2
    await page.getByTestId("announcement-banner-open").click();
    const detailModal = page.getByTestId("announcement-detail-modal");
    await detailModal.waitFor({ state: "visible" });
    assert.ok((await detailModal.innerText()).includes("200K 上下文缓存加速"));
    await capture(page, "08-announcement-detail-modal-light.png");

    await page.getByTestId("announcement-detail-ack").click();
    await detailModal.waitFor({ state: "hidden" });
    assert.equal(await bellDot.getAttribute("data-unread-count"), "2");
    assert.ok(
      (await banner.innerText()).includes("Gemini 系列推理价格下调 50%"),
    );

    // Dismiss ann-2 via X button -> marks ann-2 read -> banner advances to ann-3
    await page.getByTestId("announcement-banner-dismiss").click();
    assert.equal(await bellDot.getAttribute("data-unread-count"), "1");
    assert.ok(
      (await banner.innerText()).includes("凌晨机房链路热切换维护完成"),
    );

    // Open Announcement Drawer via bell button
    await page.getByTestId("topbar-announcements").click();
    const drawer = page.getByTestId("announcement-drawer");
    await drawer.waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("announcement-item-ann-1").getAttribute("data-unread"),
      "false",
    );
    assert.equal(
      await page.getByTestId("announcement-item-ann-2").getAttribute("data-unread"),
      "false",
    );
    assert.equal(
      await page.getByTestId("announcement-item-ann-3").getAttribute("data-unread"),
      "true",
    );
    await capture(page, "09-announcement-drawer-light.png");

    // Switch Light -> Dark theme & capture Dark theme header + drawer
    await page.getByTestId("announcement-drawer-close").click();
    await drawer.waitFor({ state: "hidden" });

    assert.equal(
      await page.evaluate(() =>
        document.documentElement.getAttribute("data-theme"),
      ),
      "light",
    );
    await page.getByTestId("topbar-theme-toggle").click();
    assert.equal(
      await page.evaluate(() =>
        document.documentElement.getAttribute("data-theme"),
      ),
      "dark",
    );
    await assertHeaderGeometry(page, "personal-dark");

    // Reopen drawer in Dark mode, mark all read, capture dark screenshot
    await page.getByTestId("topbar-announcements").click();
    await drawer.waitFor({ state: "visible" });
    await capture(page, "10-header-and-drawer-dark.png");

    await page.getByTestId("announcement-mark-all").click();
    assert.equal(
      await page.getByTestId("announcement-item-ann-3").getAttribute("data-unread"),
      "false",
    );
    await page.keyboard.press("Escape");
    await drawer.waitFor({ state: "hidden" });

    // All unread cleared -> bell dot & overview banner both gone
    assert.equal(await page.getByTestId("topbar-announcements-dot").count(), 0);
    assert.equal(await page.getByTestId("announcement-banner").count(), 0);

    // Toggle Dark -> Light back cleanly
    await page.getByTestId("topbar-theme-toggle").click();
    assert.equal(
      await page.evaluate(() =>
        document.documentElement.getAttribute("data-theme"),
      ),
      "light",
    );

    assert.deepEqual(
      pageErrors,
      [],
      `Flow (d/e) pageErrors: ${pageErrors.join("; ")}`,
    );
    await context.close();
  }

  // =========================================================================
  // Flow (f): 720x560 Minimum-Window Zero-Overflow Audit (Windows & macOS,
  //           comfortable & compact, Guest+SavedKeys, Personal, Enterprise, Subpage)
  // =========================================================================
  for (const os of ["windows", "macos"]) {
    for (const density of ["comfortable", "compact"]) {
      for (const scenario of ["guest_with_saved", "personal", "enterprise_unlimited"]) {
        const { context, page, pageErrors } = await openPage(
          {
            os,
            density,
            scenario,
            theme: os === "windows" ? "light" : "dark",
            uiMode: "developer",
            readAnnouncementIds: ["ann-1", "ann-2", "ann-3"],
          },
          { width: 720, height: 560 },
        );
        await page.getByTestId("primary-nav-tabs").waitFor({ state: "visible" });
        if (os === "windows") {
          await page.getByTestId("win-btn-close").waitFor({ state: "visible" });
        }
        await assertHeaderGeometry(page, `720-${os}-${density}-${scenario}-home`);

        // Verify subpage truncation & zero overflow at 720x560 via Gear -> Preferences
        await page.getByTestId("topbar-gear-menu").click();
        await page.getByTestId("topbar-general-settings").click();
        await page.getByTestId("topbar-back-home").waitFor({ state: "visible" });
        await assertHeaderGeometry(page, `720-${os}-${density}-${scenario}-subpage`);

        assert.deepEqual(
          pageErrors,
          [],
          `Flow (f) 720-${os}-${density}-${scenario} pageErrors: ${pageErrors.join("; ")}`,
        );
        await context.close();
      }
    }
  }

  console.log(
    `PASS: Page 02 Header & Announcement E2E succeeded (${savedScreenshots.length} screenshots saved to ${outputDir})`,
  );
} finally {
  if (browser) await browser.close();
  await server.close();
}
