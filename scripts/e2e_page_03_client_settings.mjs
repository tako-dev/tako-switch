import assert from "node:assert/strict";
import { mkdir, readdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const screenshotDir =
  path.join(process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"), "page-03-client-settings");
await mkdir(screenshotDir, { recursive: true });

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

function installPage03Mock(config) {
  const calls = [];
  window.__TAKO_TEST__ = { calls };
  const clone = (v) => JSON.parse(JSON.stringify(v));
  const baseOrigin = "https://tako.example.com";

  const account = {
    loggedIn: true,
    baseUrl: baseOrigin,
    maskedKey: "cr_tako…9f2a",
    userName: "Shiroha",
    keyName: "takoswitch@mac-m4",
    activeKeyId: "key-1",
    activeKeyAlias: "主力",
    displayLabel: "Shiroha - 主力",
    savedKeys: [
      {
        id: "key-1",
        maskedKey: "cr_tako…9f2a",
        userName: "Shiroha",
        keyName: "takoswitch@mac-m4",
        alias: "主力",
        displayLabel: "Shiroha - 主力",
        active: true,
      },
    ],
    planName: "Pro",
    walletRemain: 24500000,
    walletUsed: 48200000,
    walletRemainUsd: 48.2,
    walletUsedUsd: 96.4,
    quota: {
      windowCostLimit: 20,
      windowUsed: 3.4,
      windowMinutes: 300,
      dailyCostLimit: 0,
      dailyUsed: 0,
      weeklyCostLimit: 100,
      weeklyUsed: 24.5,
    },
    growthSupported: true,
    error: null,
  };

  const state = {
    baseUrl: baseOrigin,
    manifestUrl: `${baseOrigin}/manifest.json`,
    fallbackManifestUrl: `${baseOrigin}/manifest.json`,
    autoCheckUpdates: false,
    preferChineseUi: true,
    agyFeedbackPreset: true,
    showTrayBalance: true,
    bypassSystemProxy: true,
    telemetryEnabled: true,
    autoLaunchAtLogin: true,
    themePref: config.theme ?? "light",
    uiDensity: "compact",
    hideGrowthCard: false,
    homeEntryView: "desktop",
    homeEntryOrder: ["desktop", "cli", "ide"],
    desktopAppOrder: [],
    idePluginOrder: [],
    hiddenApps: [],
    selectedIdeEditor: "trae-cn",
    uiMode: "developer",
    uiModeSelected: true,
    preferredTerminal: "iterm2",
    cliWorkDir: "~/workspace",
    explicitOfficialApps: ["workbuddy"],
    claudeWorkspaceMode: "agent_only",
    claudePermissionMode: "bypassPermissions",
    workbuddyDefaultModel: "",
    maxContextWindow: null,
    seriesOverrides: {},
    modelOverrides: {},
    modelFilters: {
      claude: { mode: "recommended", enabledIds: ["claude-sonnet-5-5", "claude-opus-5-5"] },
      codex: { mode: "custom", enabledIds: ["gpt-6.2-sol", "claude-sonnet-5-5"] },
      antigravity: { mode: "recommended", enabledIds: ["gemini-4-neon", "gemini-4-carbon"] },
      workbuddy: { mode: "recommended", enabledIds: ["gemini-4-neon", "claude-sonnet-5-5"] },
    },
    mcp: {
      image: true,
      video: true,
      audio: true,
      search: true,
      consult: true,
      webPage: false,
      outputDir: "/tmp/tako-media",
      consultModel: "gemini-4-neon",
    },
  };

  const rawDiagnosticNotes = [
    "本地统一网关: 运行中 (127.0.0.1:18419)",
    "inferenceGatewayApiKey: sk-ant-placeholder-token-999",
    "tokenMode: tako-managed-local-gateway",
    "MCP 自动放行: mcp(tako/*) 已写入本地配置",
  ];

  const apps = [
    {
      id: "claude",
      name: "Claude Desktop",
      mode: "tako",
      mcpEnabled: true,
      hasBackup: true,
      running: true,
      chineseConfigured: true,
      install: {
        installed: true,
        version: "0.9.4",
        installPath: "/Applications/Claude.app",
        installKind: "app",
      },
      diagnostic: { ok: true, issues: [], notes: clone(rawDiagnosticNotes) },
      uiPatch: {
        status: config.claudeInitialPatchStatus ?? "patched",
        patchVersion: "2.1.0",
        updateAvailable: false,
        hasValidBackup: (config.claudeInitialPatchStatus ?? "patched") === "patched",
        targetAsarPath: "/Applications/Claude.app/Contents/Resources/app.asar",
        note: null,
      },
    },
    {
      id: "codex",
      name: "Codex Desktop",
      mode: config.codexInitialMode ?? "tako",
      mcpEnabled: true,
      hasBackup: true,
      running: true,
      chineseConfigured: true,
      install: {
        installed: true,
        version: "0.42.0",
        installPath: "/Applications/Codex.app",
        installKind: "app",
      },
      diagnostic: { ok: true, issues: [], notes: clone(rawDiagnosticNotes) },
      uiPatch: {
        status: "unsupported",
        patchVersion: null,
        updateAvailable: false,
        hasValidBackup: false,
        targetAsarPath: null,
        note: null,
      },
    },
    {
      id: "antigravity",
      name: "Antigravity",
      mode: "tako",
      mcpEnabled: true,
      hasBackup: true,
      running: false,
      chineseConfigured: true,
      install: {
        installed: true,
        version: "1.9.2",
        installPath: "/Applications/Antigravity.app",
        installKind: "app",
      },
      diagnostic: { ok: true, issues: [], notes: clone(rawDiagnosticNotes) },
      uiPatch: {
        status: "patched",
        patchVersion: "2.1.0",
        updateAvailable: false,
        hasValidBackup: true,
        targetAsarPath: "/Applications/Antigravity.app/Contents/Resources/app.asar",
        note: null,
      },
    },
    {
      id: "workbuddy",
      name: "WorkBuddy",
      mode: "official",
      mcpEnabled: true,
      hasBackup: false,
      running: false,
      chineseConfigured: true,
      install: {
        installed: true,
        version: "2.4.1",
        installPath: "/Applications/WorkBuddy.app",
        installKind: "app",
      },
      diagnostic: { ok: true, issues: [], notes: ["应用路径: /Applications/WorkBuddy.app"] },
      uiPatch: {
        status: "unsupported",
        patchVersion: null,
        updateAvailable: false,
        hasValidBackup: false,
        targetAsarPath: null,
        note: null,
      },
    },
    {
      id: "dsh-tako",
      name: "DeepSeek",
      mode: "tako",
      mcpEnabled: true,
      hasBackup: false,
      running: false,
      chineseConfigured: true,
      install: {
        installed: true,
        version: "1.2.0",
        installPath: "/Applications/DeepSeek.app",
        installKind: "app",
      },
      diagnostic: { ok: true, issues: [], notes: ["TAKO_API_KEY: 已同步"] },
      uiPatch: {
        status: "not_applicable",
        patchVersion: null,
        updateAvailable: false,
        hasValidBackup: false,
        targetAsarPath: null,
        note: null,
      },
    },
  ];

  let codexProbeState = {
    liveKind: config.codexRecoverable ? "tako_key_only" : "oauth_chatgpt",
    backupKind: config.codexRecoverable ? "oauth_chatgpt" : "missing_or_empty",
    officialActive: !config.codexRecoverable,
    recoverable: Boolean(config.codexRecoverable),
    uncertainKeyring: false,
    recommendedMode: "fusion",
    livePath: "~/.codex/auth.json",
    backupPath: "~/.codex/auth.json.tako-switch.bak",
  };

  let pendingProbeResolve = null;
  window.__TAKO_TEST__.resolveCodexProbe = () => {
    if (pendingProbeResolve) {
      const fn = pendingProbeResolve;
      pendingProbeResolve = null;
      fn(clone(codexProbeState));
      return true;
    }
    return false;
  };

  const now = Date.now();
  const in3h = new Date(now + 3 * 3600 * 1000).toISOString();
  const in25d = new Date(now + 25 * 24 * 3600 * 1000).toISOString();

  // Deliberately sets takoCliInstalled: false AND raw internal accountCode slug
  // to verify agy-cloud-seats-card works without Tako CLI and masks raw codes!
  const cloudSeatsSnapshot = {
    allowed: true,
    gatewayUrl: "https://seat.shiroha.tech",
    seatsWebUrl: "https://tako.shiroha.tech/seats",
    takoCliInstalled: false,
    takoCliVersion: null,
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
      username: "Shiroha",
      group: "vip",
      remainCny: 825.0,
    },
    activeLeases: [
      {
        id: 101,
        provider: "antigravity",
        accountCode: "ultra-own-s2-internal-raw",
        slotNo: 2,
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
      usable5hPct: 86,
      usable7dPct: 74,
      hasActiveLease: true,
      autoSwitchEnabled: true,
      cycleExpiresAt: in25d,
      cycleDaysLeft: 25,
      cycleUsedCny: 120.0,
      combinedQuota: null,
      assignedAccounts: [
        {
          index: 1,
          accountTag: "ultra-own-s2-internal-raw",
          provider: "antigravity",
          tierLabel: "Ultra 20",
          assignedSeats: 5,
          totalSeats: 20,
          reservedPct: 25,
          exclusive: false,
          status: "active",
          inUse: true,
          quotaKnown: true,
          myUsable5hPct: 86,
          myUsable7dPct: 74,
          geminiUsable5hPct: 86,
          geminiUsable7dPct: 74,
          claudeUsable5hPct: 92,
          claudeUsable7dPct: 80,
          window5hResetAt: in3h,
          window7dResetAt: in25d,
          claude5hResetAt: in3h,
          claude7dResetAt: in25d,
        },
      ],
      boundDevices: [],
    },
  };

  const contextCatalog = [
    {
      id: "gpt-6.2-sol",
      family: "GPT",
      displayName: "GPT-6.2 Sol",
      series: "codex",
      maxWindow: 400000,
      defaultWindow: 400000,
    },
    {
      id: "claude-sonnet-5-5",
      family: "Claude",
      displayName: "Claude Sonnet 5.5",
      series: "claude",
      maxWindow: 1000000,
      defaultWindow: 400000,
    },
    {
      id: "gemini-4-neon",
      family: "Gemini",
      displayName: "Gemini 4 Neon",
      series: "other",
      maxWindow: 1000000,
      defaultWindow: 400000,
    },
  ];

  const clientModelsList = [
    {
      id: "gemini-4-neon",
      displayName: "Gemini 4 Neon",
      family: "Google",
      vendorName: "Google",
      description: "主力全能模型",
      recommended: true,
      visible: true,
      isFree: false,
      quotaType: 0,
      inputUsdPerM: 1.5,
      cacheUsdPerM: 0.3,
      outputUsdPerM: 6.0,
      realizedUsdPerM: 1.8,
      standardLoadUsdPerM: 2.1,
      requestUsd: null,
      officialMultiplier: 0.7,
      promoEndsOn: null,
      isDynamicPricing: false,
      cacheHitRate: 0.72,
      contextWindow: 1000000,
      effortLevels: ["low", "medium", "high"],
      capabilities: ["chat", "code"],
      tags: ["推荐"],
      avgTps: 180,
      avgLatencyMs: 1400,
      successRate: 99.6,
      channels: [],
    },
    {
      id: "claude-sonnet-5-5",
      displayName: "Claude Sonnet 5.5",
      family: "Anthropic",
      vendorName: "Anthropic",
      description: "代码精修主力模型",
      recommended: true,
      visible: true,
      isFree: false,
      quotaType: 0,
      inputUsdPerM: 3.0,
      cacheUsdPerM: 0.3,
      outputUsdPerM: 15.0,
      realizedUsdPerM: 4.2,
      standardLoadUsdPerM: 5.0,
      requestUsd: null,
      officialMultiplier: 0.85,
      promoEndsOn: null,
      isDynamicPricing: false,
      cacheHitRate: 0.8,
      contextWindow: 1000000,
      effortLevels: ["medium", "high"],
      capabilities: ["chat", "code"],
      tags: ["编程"],
      avgTps: 94,
      avgLatencyMs: 2100,
      successRate: 99.4,
      channels: [],
    },
  ];

  let callbackId = 0;
  const callbacks = new Map();
  const eventListeners = new Map();

  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener: (eventName, eventId) => {
      const ids = eventListeners.get(eventName);
      if (ids) {
        eventListeners.set(
          eventName,
          ids.filter((id) => id !== eventId),
        );
      }
    },
  };

  window.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { label: "main", windowLabel: "main" },
    },
    transformCallback: (cb) => {
      const id = ++callbackId;
      if (typeof cb === "function") callbacks.set(id, cb);
      return id;
    },
    unregisterCallback: (id) => {
      callbacks.delete(id);
    },
    invoke: async (command, args = {}) => {
      calls.push({ command, args: clone(args) });
      if (command === "plugin:event|listen") {
        const list = eventListeners.get(args.event) ?? [];
        list.push(args.handler);
        eventListeners.set(args.event, list);
        return args.handler;
      }
      if (command === "plugin:event|unlisten") {
        const list = eventListeners.get(args.event) ?? [];
        eventListeners.set(
          args.event,
          list.filter((id) => id !== args.eventId),
        );
        return null;
      }
      if (command.startsWith("plugin:event|")) return ++callbackId;

      switch (command) {
        case "get_dashboard":
          return clone({
            account,
            state,
            apps,
            cachedManifest: null,
            localGatewayHealthy: true,
            localGatewayUrl: "http://127.0.0.1:18419",
            appVersion: "2.3.16",
            os: "macos",
            uiPatchPrompts: [],
          });
        case "get_running_states":
          return Object.fromEntries(apps.map((a) => [a.id, a.running]));
        case "get_cloud_seats_snapshot":
          return clone(cloudSeatsSnapshot);
        case "launch_cloud_seat_session":
          return `已启动云端坐席 (${args.target})`;
        case "run_cloud_seat_action":
          return `已执行云端坐席操作 (${args.action})`;
        case "get_ide_plugins_snapshot":
          return {
            editors: [],
            recommendedEditor: "trae-cn",
            installedEditorCount: 0,
            activeTakoPluginCount: 0,
            localGatewayHealthy: true,
            localGatewayUrl: "http://127.0.0.1:18419",
            claudeCodeGatewayUrl: "http://127.0.0.1:18419",
          };
        case "get_cli_tools_snapshot":
          return {
            takoCli: {
              installed: false,
              version: null,
              binaryPath: null,
              keySynced: false,
              installCommand: "",
            },
            tools: [],
            terminals: [],
            recommendedTerminalId: "iterm2",
            defaultWorkDir: "~/workspace",
            localGatewayHealthy: true,
            localGatewayUrl: "http://127.0.0.1:18419",
          };
        case "get_extensions_summary":
          return {
            mcpCount: 5,
            skillsCount: 3,
            skillsUpdatableCount: 0,
            pluginsCount: 2,
            promptsCount: 2,
          };
        case "get_growth_summary":
        case "get_growth_snapshot":
          return {
            supported: true,
            accountKey: "101",
            fetchedAtUnix: 1764565200,
            stale: false,
            usage: {
              days: 7,
              todayConsumeUsd: 1.2,
              daily: [],
              summary: { totalConsumeUsd: 6.4, requests: 120 },
              topModels: [],
            },
            referral: null,
            error: null,
          };
        case "fetch_tako_announcements":
          return [];
        case "get_edgeone_status":
          return {
            nodeAvailable: true,
            nodeVersion: "22.0.0",
            nodeManaged: false,
            cliInstalled: false,
            cliVersion: null,
            cliPath: null,
            ready: false,
            authenticated: false,
            authMode: "none",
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
        case "ensure_local_gateway":
          return true;
        case "set_app_mode": {
          const target = apps.find((a) => a.id === args.appId);
          if (target) {
            target.mode = args.mode;
            target.mcpEnabled = args.mode !== "official";
          }
          if (args.mode === "official") {
            if (!state.explicitOfficialApps.includes(args.appId)) {
              state.explicitOfficialApps.push(args.appId);
            }
          } else {
            state.explicitOfficialApps = state.explicitOfficialApps.filter(
              (id) => id !== args.appId,
            );
          }
          return clone(target);
        }
        case "codex_login_probe": {
          if (config.deferFirstCodexProbe) {
            config.deferFirstCodexProbe = false;
            return new Promise((resolve) => {
              pendingProbeResolve = resolve;
            });
          }
          return clone(codexProbeState);
        }
        case "codex_recover_official_auth": {
          const codex = apps.find((a) => a.id === "codex");
          if (codex) codex.mode = "fusion";
          codexProbeState = {
            ...codexProbeState,
            liveKind: "oauth_chatgpt",
            backupKind: "missing_or_empty",
            officialActive: true,
            recoverable: false,
          };
          return clone(codex);
        }
        case "launch_app": {
          const target = apps.find((a) => a.id === args.appId);
          if (target) target.running = true;
          return clone(target);
        }
        case "restart_app": {
          const target = apps.find((a) => a.id === args.appId);
          if (target) target.running = true;
          return clone(target);
        }
        case "close_app": {
          const target = apps.find((a) => a.id === args.appId);
          if (target) target.running = false;
          return clone(target);
        }
        case "diagnose_app": {
          const target = apps.find((a) => a.id === args.appId);
          const diag = {
            ok: true,
            issues: [],
            notes: [
              ...rawDiagnosticNotes,
              `重新检测完成 (${args.appId})`,
            ],
          };
          if (target) target.diagnostic = clone(diag);
          return clone(diag);
        }
        case "patch_app_ui": {
          const target = apps.find((a) => a.id === args.appId);
          if (target) {
            target.uiPatch = {
              status: "patched",
              patchVersion: "2.1.0",
              updateAvailable: false,
              hasValidBackup: true,
              targetAsarPath: "/Applications/App.asar",
              note: null,
            };
          }
          return clone(target);
        }
        case "restore_app_ui": {
          const target = apps.find((a) => a.id === args.appId);
          if (target) {
            target.uiPatch = {
              status: "unpatched",
              patchVersion: null,
              updateAvailable: false,
              hasValidBackup: false,
              targetAsarPath: "/Applications/App.asar",
              note: null,
            };
          }
          return clone(target);
        }
        case "save_settings": {
          const patch = args.input ?? {};
          Object.assign(state, patch);
          const syncCtx =
            "maxContextWindow" in patch ||
            "seriesOverrides" in patch ||
            "modelOverrides" in patch;
          return clone({
            ...state,
            ...(syncCtx
              ? { contextSync: { failures: {}, codexUpdated: true } }
              : {}),
          });
        }
        case "list_client_models":
          return clone({
            appId: args.appId ?? "workbuddy",
            filter: state.modelFilters?.[args.appId] ?? {
              mode: "recommended",
              enabledIds: ["gemini-4-neon"],
            },
            recommendedIds: ["gemini-4-neon", "claude-sonnet-5-5"],
            totalCount: clientModelsList.length,
            visibleCount: clientModelsList.length,
            models: clientModelsList,
          });
        case "list_context_models":
          return clone(contextCatalog);
        case "sync_window_theme":
        case "report_frontend_error":
        case "track_frontend_ui_event":
        case "open_url":
          return null;
        default:
          return null;
      }
    },
  };
}

async function assertZeroHorizontalOverflow(page, label) {
  await page.evaluate(
    () =>
      new Promise((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(resolve)),
      ),
  );
  const overflow = await page.evaluate(() => {
    const rows = [
      ...document.querySelectorAll(
        ".tako-setting-row, [data-testid='settings-max-context-card'] div, [data-testid='settings-max-context-card'] button",
      ),
    ];
    return rows
      .filter((n) => n.clientWidth > 0 && n.scrollWidth > n.clientWidth + 1)
      .map((n) => n.getAttribute("data-testid") || n.className);
  });
  assert.deepEqual(
    overflow,
    [],
    `[${label}] unexpected horizontal overflow: ${overflow.join(", ")}`,
  );
}

const server = await createServer({
  root,
  server: { port: 0, strictPort: false, hmr: false },
});

let browser;
try {
  await server.listen();
  const baseUrl = server.resolvedUrls.local[0];
  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  async function openHarness(mockConfig, viewport = { width: 820, height: 650 }) {
    const theme = mockConfig.theme ?? "light";
    const context = await browser.newContext({
      viewport,
      colorScheme: theme,
    });
    await context.addInitScript(installPage03Mock, mockConfig);
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    await page.goto(baseUrl);
    await page.evaluate((t) => {
      document.documentElement.dataset.theme = t;
    }, theme);
    await page.getByTestId("overview-desktop-section").waitFor({ state: "visible" });
    return { context, page, pageErrors };
  }

  // =========================================================================
  // CASE 1 (Light Theme, 820x650): All 5 Client Detail Pages + Mode Switch +
  // Cloud Seats (takoCliInstalled: false) + UI Patch + Max Context + Diagnose
  // =========================================================================
  {
    const { context, page, pageErrors } = await openHarness({
      theme: "light",
      claudeInitialPatchStatus: "patched",
      codexInitialMode: "fusion",
      codexRecoverable: false,
    });

    // --- 1A. Claude Desktop detail page ---
    await page.getByTestId("open-client-settings-claude").click();
    await page.getByTestId("client-settings-panel-claude").waitFor({ state: "visible" });
    await assertZeroHorizontalOverflow(page, "light-claude");

    // Verify Chinese UI Patch restore & re-patch flow
    const claudeRestoreBtn = page.getByTestId("claude-ui-restore-btn");
    await claudeRestoreBtn.waitFor({ state: "visible" });
    await claudeRestoreBtn.click();
    await page.getByText("开启界面汉化").waitFor({ state: "visible" });

    const claudePatchBtn = page.getByTestId("claude-ui-patch-btn");
    await claudePatchBtn.click();
    await page.getByTestId("claude-ui-restore-btn").waitFor({ state: "visible" });

    // Verify Official <-> Tako mode switch while Claude is running -> triggers restart prompt
    await page.getByTestId("client-mode-segment-official").click();
    await page.getByTestId("client-restart-banner").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("client-status-mode").innerText(), "官方原版");
    await page.getByTestId("client-mode-segment-tako").click();
    assert.equal(await page.getByTestId("client-status-mode").innerText(), "Tako 已接管");
    await page.getByTestId("client-restart-banner-action").click();
    await page.getByTestId("client-restart-banner").waitFor({ state: "hidden" });

    // Verify Max Context Length presets, custom input, and per-model overrides on detail page
    const ctxCard = page.getByTestId("settings-max-context-card");
    await ctxCard.waitFor({ state: "visible" });
    await page.getByTestId("ctx-option-600000").click();
    await page.getByTestId("ctx-high-warn-strip").waitFor({ state: "visible" });
    await page.getByTestId("ctx-option-custom").click();
    await page.getByTestId("ctx-custom-input").fill("512");
    await page.getByTestId("ctx-apply-custom").click();
    await page.getByTestId("ctx-inline-saved").waitFor({ state: "visible" });

    const ovrToggle = page.getByRole("button", { name: /按模型单独配置/ });
    await ovrToggle.click();
    await page
      .getByRole("radiogroup", { name: "Codex 系列上下文上限" })
      .getByRole("radio", { name: "400K", exact: true })
      .click();
    await ovrToggle.click();

    // Verify Diagnose collapsed by default + Rediagnose button + sanitized raw notes
    assert.equal(await page.getByTestId("client-diag-panel").count(), 0);
    const bodyBeforeDiag = await page.evaluate(() => document.body.innerText);
    assert.ok(!bodyBeforeDiag.includes("127.0.0.1:18419") || bodyBeforeDiag.includes("本地网关 127.0.0.1:18419"));
    assert.ok(!bodyBeforeDiag.includes("sk-ant-placeholder-token-999"));

    await page.getByTestId("client-rediagnose-btn").click();
    await page.getByTestId("client-diag-toggle").click();
    await page.getByTestId("client-diag-panel").waitFor({ state: "visible" });
    // Raw notes are nested inside closed <details> and sanitized!
    const rawDetails = page.getByTestId("client-diag-raw-notes");
    await rawDetails.waitFor({ state: "visible" });
    assert.equal(await rawDetails.evaluate((el) => el.hasAttribute("open")), false);
    await rawDetails.locator("summary").click();
    const diagHtml = await page.getByTestId("client-diag-panel").innerHTML();
    assert.ok(!diagHtml.includes("127.0.0.1:18419"), "Diagnostic panel must sanitize internal gateway port walls");
    assert.ok(!diagHtml.includes("sk-ant-placeholder-token-999"), "Diagnostic panel must sanitize placeholder tokens");
    assert.ok(!diagHtml.includes("tako-managed-local-gateway"), "Diagnostic panel must sanitize internal token markers");
    await page.getByTestId("client-diag-toggle").click();

    await page.screenshot({
      path: path.join(screenshotDir, "09-context-and-maintenance-light.png"),
    });
    await page.evaluate(() => {
      const main = document.querySelector("main");
      if (main) main.scrollTop = 0;
    });
    await page.waitForTimeout(180);
    await page.screenshot({
      path: path.join(screenshotDir, "01-claude-light.png"),
    });

    // --- 1B. Codex detail page (Official <-> Fusion <-> Tako 3-mode switch + restart banner) ---
    await page.getByTestId("topbar-back-home").click();
    await page.getByTestId("open-client-settings-codex").click();
    await page.getByTestId("client-settings-panel-codex").waitFor({ state: "visible" });
    await page.getByTestId("codex-auth-probe-status").waitFor({ state: "visible" });
    assert.match(await page.getByTestId("codex-auth-probe-status").innerText(), /已检测到官方登录/);

    // Switch Fusion -> Tako -> Official -> Fusion
    await page.getByTestId("codex-mode-tako").click();
    assert.equal(await page.getByTestId("client-status-mode").innerText(), "Tako 全托管");
    await page.getByTestId("client-restart-banner").waitFor({ state: "visible" });

    await page.getByTestId("codex-mode-official").click();
    assert.equal(await page.getByTestId("client-status-mode").innerText(), "官方");

    await page.getByTestId("codex-mode-fusion").click();
    assert.equal(await page.getByTestId("client-status-mode").innerText(), "融合");
    await assertZeroHorizontalOverflow(page, "light-codex");

    await page.evaluate(() => {
      const main = document.querySelector("main");
      if (main) main.scrollTop = 0;
    });
    await page.waitForTimeout(150);
    await page.screenshot({
      path: path.join(screenshotDir, "02-codex-light.png"),
    });

    // Restart from Codex restart banner clears banner
    await page.getByTestId("client-restart-banner-action").click();
    await page.getByTestId("client-restart-banner").waitFor({ state: "hidden" });

    // --- 1C. Antigravity detail page (Cloud Seats card without Tako CLI + zero legacy leaks + One-Go toggle) ---
    await page.getByTestId("topbar-back-home").click();
    await page.getByTestId("open-client-settings-antigravity").click();
    await page.getByTestId("client-settings-panel-antigravity").waitFor({ state: "visible" });

    const seatCard = page.getByTestId("agy-cloud-seats-card");
    await seatCard.waitFor({ state: "visible" });
    const hubBtn = page.getByTestId("agy-cloud-seats-launch-hub");
    const tuiBtn = page.getByTestId("agy-cloud-seats-launch-tui");
    assert.equal(await hubBtn.isDisabled(), false, "Hub launch must work when takoCliInstalled is false");
    assert.equal(await tuiBtn.isDisabled(), false, "TUI launch must work when takoCliInstalled is false");

    await hubBtn.click();
    await tuiBtn.click();

    const agyText = await page.getByTestId("client-settings-panel-antigravity").innerText();
    const agyHtml = await page.getByTestId("client-settings-panel-antigravity").innerHTML();
    for (const forbidden of ["白名单", "选车", "车舱", "ultra-own-s2-internal-raw"]) {
      assert.ok(
        !agyText.includes(forbidden) && !agyHtml.includes(forbidden),
        `Antigravity page leaked forbidden term "${forbidden}"`,
      );
    }
    assert.match(agyText, /双轨独立额度/);
    assert.match(agyText, /U20-••[0-9A-F]{4}/);

    // Verify One-Go / Stop Guard harness toggle & UI patch controls
    const oneGoToggle = page.getByTestId("agy-feedback-preset-toggle");
    assert.equal(await oneGoToggle.getAttribute("aria-checked"), "true");
    await oneGoToggle.click();
    assert.equal(await oneGoToggle.getAttribute("aria-checked"), "false");
    await oneGoToggle.click();
    assert.equal(await oneGoToggle.getAttribute("aria-checked"), "true");

    await page.getByTestId("agy-ui-patch-btn").waitFor({ state: "visible" });
    await page.getByTestId("agy-ui-restore-btn").waitFor({ state: "visible" });
    await assertZeroHorizontalOverflow(page, "light-antigravity");

    await page.evaluate(() => {
      const main = document.querySelector("main");
      if (main) main.scrollTop = 0;
    });
    await page.waitForTimeout(150);
    await page.screenshot({
      path: path.join(screenshotDir, "03-antigravity-cloud-seats-light.png"),
    });

    // --- 1D. WorkBuddy detail page ---
    await page.getByTestId("topbar-back-home").click();
    await page.getByTestId("open-client-settings-workbuddy").click();
    await page.getByTestId("client-settings-panel-workbuddy").waitFor({ state: "visible" });
    await page.getByTestId("client-mode-segment-tako").click();
    assert.equal(await page.getByTestId("client-status-mode").innerText(), "Tako 已接管");
    await page.getByTestId("workbuddy-default-model-select").selectOption("claude-sonnet-5-5");
    await assertZeroHorizontalOverflow(page, "light-workbuddy");

    await page.evaluate(() => {
      const main = document.querySelector("main");
      if (main) main.scrollTop = 0;
    });
    await page.waitForTimeout(150);
    await page.screenshot({
      path: path.join(screenshotDir, "04-workbuddy-light.png"),
    });

    // --- 1E. DeepSeek (dsh-tako) detail page ---
    await page.getByTestId("topbar-back-home").click();
    await page.getByTestId("open-client-settings-dsh-tako").click();
    await page.getByTestId("client-settings-panel-dsh-tako").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("settings-max-context-card").count(), 0);
    assert.equal(await page.getByTestId("client-harness-card").count(), 0);
    await page.getByTestId("client-mode-segment-official").click();
    assert.equal(await page.getByTestId("client-status-mode").innerText(), "独立登录");
    await page.getByTestId("client-mode-segment-tako").click();
    assert.equal(await page.getByTestId("client-status-mode").innerText(), "密钥已同步");
    await assertZeroHorizontalOverflow(page, "light-dsh-tako");

    await page.screenshot({
      path: path.join(screenshotDir, "05-dsh-tako-light.png"),
      fullPage: true,
    });

    // Verify expected IPC invocations occurred
    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(calls.some((c) => c.command === "patch_app_ui" && c.args.appId === "claude"));
    assert.ok(calls.some((c) => c.command === "restore_app_ui" && c.args.appId === "claude"));
    assert.ok(calls.some((c) => c.command === "diagnose_app" && c.args.appId === "claude"));
    assert.ok(calls.some((c) => c.command === "set_app_mode" && c.args.appId === "codex" && c.args.mode === "tako"));
    assert.ok(calls.some((c) => c.command === "set_app_mode" && c.args.appId === "codex" && c.args.mode === "official"));
    assert.ok(calls.some((c) => c.command === "set_app_mode" && c.args.appId === "codex" && c.args.mode === "fusion"));
    assert.ok(calls.some((c) => c.command === "launch_cloud_seat_session" && c.args.target === "hub"));
    assert.ok(calls.some((c) => c.command === "launch_cloud_seat_session" && c.args.target === "tui"));
    assert.ok(calls.some((c) => c.command === "save_settings" && c.args.input?.maxContextWindow === 512000));
    assert.ok(calls.some((c) => c.command === "save_settings" && c.args.input?.agyFeedbackPreset === false));
    assert.ok(calls.some((c) => c.command === "save_settings" && c.args.input?.workbuddyDefaultModel === "claude-sonnet-5-5"));

    assert.deepEqual(pageErrors, [], `Light theme pageErrors: ${pageErrors.join(", ")}`);
    await context.close();
  }

  // =========================================================================
  // CASE 2 (Dark Theme, 820x650 & 720x560): Codex Probe Loading + Official
  // Account Recovery Flow + Dark Theme Screenshots across Claude/Codex/Agy
  // =========================================================================
  {
    const { context, page, pageErrors } = await openHarness(
      {
        theme: "dark",
        claudeInitialPatchStatus: "patched",
        codexInitialMode: "tako",
        codexRecoverable: true,
        deferFirstCodexProbe: true,
      },
      { width: 820, height: 650 },
    );

    // Navigate to Codex -> verify deferred probe loading banner first
    await page.getByTestId("open-client-settings-codex").click();
    await page.getByTestId("client-settings-panel-codex").waitFor({ state: "visible" });
    await page.getByTestId("codex-auth-loading-banner").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("codex-mode-fusion").isDisabled(), true);

    // Resolve Codex probe -> recoverable official account banner appears
    assert.equal(
      await page.evaluate(() => window.__TAKO_TEST__.resolveCodexProbe()),
      true,
    );
    await page.getByTestId("codex-recoverable-banner").waitFor({ state: "visible" });

    await page.screenshot({
      path: path.join(screenshotDir, "06-codex-recovery-dark.png"),
      fullPage: true,
    });

    // Trigger official account recovery -> switches to Fusion + shows restart prompt
    await page.getByTestId("codex-recover-open-btn").click();
    await page.getByRole("button", { name: "退出 Codex 并找回" }).click();
    assert.equal(await page.getByTestId("client-status-mode").innerText(), "融合");
    await page.getByTestId("client-restart-banner").waitFor({ state: "visible" });
    await assertZeroHorizontalOverflow(page, "dark-codex");

    // Dark theme Claude
    await page.getByTestId("topbar-back-home").click();
    await page.getByTestId("open-client-settings-claude").click();
    await page.getByTestId("client-settings-panel-claude").waitFor({ state: "visible" });
    await assertZeroHorizontalOverflow(page, "dark-claude");
    await page.screenshot({
      path: path.join(screenshotDir, "07-claude-dark.png"),
      fullPage: true,
    });

    // Dark theme Antigravity + narrow 720x560 layout verification
    await page.getByTestId("topbar-back-home").click();
    await page.getByTestId("open-client-settings-antigravity").click();
    await page.getByTestId("client-settings-panel-antigravity").waitFor({ state: "visible" });
    await page.getByTestId("agy-cloud-seats-card").waitFor({ state: "visible" });
    await assertZeroHorizontalOverflow(page, "dark-antigravity-820");
    await page.screenshot({
      path: path.join(screenshotDir, "08-antigravity-cloud-seats-dark.png"),
      fullPage: true,
    });

    await page.setViewportSize({ width: 720, height: 560 });
    await assertZeroHorizontalOverflow(page, "dark-antigravity-720");

    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(calls.some((c) => c.command === "codex_recover_official_auth"));
    assert.deepEqual(pageErrors, [], `Dark theme pageErrors: ${pageErrors.join(", ")}`);
    await context.close();
  }

  const savedScreenshots = (await readdir(screenshotDir)).filter((f) =>
    f.endsWith(".png"),
  );
  assert.ok(
    savedScreenshots.length >= 8,
    `Expected >= 8 screenshots, got ${savedScreenshots.length}`,
  );
  console.log(
    `PASS: Page 03 ClientSettingsPanel + MaxContextLengthCard + ContextOverrides E2E passed (${savedScreenshots.length} screenshots saved, 0 pageerror)!`,
  );
} finally {
  await browser?.close();
  await server.close();
}
