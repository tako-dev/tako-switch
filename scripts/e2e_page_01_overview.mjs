import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const screenshotDir =
  path.join(process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"), "page-01-overview");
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

function installPage01Mock(config = {}) {
  localStorage.setItem("tako-switch-theme", config.theme ?? "light");
  localStorage.setItem("tako-switch-density", config.density ?? "compact");

  const calls = [];
  window.__PAGE01_TEST__ = { calls };
  const clone = (v) => JSON.parse(JSON.stringify(v));

  const baseOrigin = "https://tako.example.com";
  const loggedIn = config.loggedIn !== false;
  const accountMode = config.accountMode ?? "personal"; // "personal" | "enterprise_capped" | "enterprise_unlimited"
  const isEnterprise = accountMode.startsWith("enterprise");
  const isUnlimited = accountMode === "enterprise_unlimited";

  const account = {
    loggedIn,
    baseUrl: baseOrigin,
    maskedKey: loggedIn ? "cr_tako…9f2a" : null,
    userName: loggedIn ? "Shiroha" : null,
    keyName: loggedIn
      ? isEnterprise
        ? "研发A-专属Key"
        : "takoswitch@mac-m4"
      : null,
    activeKeyId: loggedIn ? "key-1" : null,
    activeKeyAlias: loggedIn ? (isEnterprise ? null : "主力") : null,
    displayLabel: loggedIn
      ? isEnterprise
        ? "Shiroha - 研发A-专属Key"
        : "Shiroha - 主力"
      : null,
    savedKeys: loggedIn
      ? [
          {
            id: "key-1",
            maskedKey: "cr_tako…9f2a",
            userName: "Shiroha",
            keyName: isEnterprise ? "研发A-专属Key" : "takoswitch@mac-m4",
            alias: isEnterprise ? null : "主力",
            displayLabel: isEnterprise
              ? "Shiroha - 研发A-专属Key"
              : "Shiroha - 主力",
            authSource: isEnterprise ? "manual" : "oauth",
            active: true,
          },
        ]
      : [],
    planName: !loggedIn || isEnterprise ? null : "Pro",
    walletRemain: !loggedIn || isUnlimited ? null : isEnterprise ? 5000000 : 24500000,
    walletUsed: !loggedIn ? null : isUnlimited ? 2500000 : isEnterprise ? 1250000 : 48200000,
    walletRemainUsd: !loggedIn || isUnlimited ? null : isEnterprise ? 10.0 : 48.2,
    walletUsedUsd: !loggedIn ? null : isUnlimited ? 5.0 : isEnterprise ? 2.5 : 96.4,
    quota:
      !loggedIn || isEnterprise
        ? null
        : {
            windowCostLimit: 20,
            windowUsed: 3.4,
            windowMinutes: 300,
            dailyCostLimit: 0,
            dailyUsed: 0,
            weeklyCostLimit: 100,
            weeklyUsed: 24.5,
          },
    growthSupported: true,
    accountMode: isEnterprise ? "enterprise" : "personal",
    usageScope: isEnterprise ? "token" : "account",
    referralEnabled: !isEnterprise,
    tokenQuota:
      loggedIn && isEnterprise
        ? {
            id: isUnlimited ? 202 : 101,
            name: "研发A-专属Key",
            unlimitedQuota: isUnlimited,
            remainQuota: isUnlimited ? null : 5000000,
            usedQuota: isUnlimited ? 2500000 : 1250000,
            remainUsd: isUnlimited ? null : 10.0,
            usedUsd: isUnlimited ? 5.0 : 2.5,
            expiredTime: isUnlimited ? 0 : 1893427200,
          }
        : null,
    error: null,
  };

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
    hideGrowthCard: false,
    homeEntryView: config.homeEntryView ?? "desktop",
    homeEntryOrder: ["desktop", "cli", "ide"],
    desktopAppOrder: [],
    idePluginOrder: [],
    hiddenApps: Array.isArray(config.hiddenApps) ? config.hiddenApps : [],
    selectedIdeEditor: "trae-cn",
    uiMode: config.uiMode ?? "developer",
    uiModeSelected: true,
    preferredTerminal: "iterm2",
    cliWorkDir: "~/workspace",
    explicitOfficialApps: [],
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

  const apps = [
    {
      id: "antigravity",
      name: "Antigravity",
      mode: config.initialAgyMode ?? "tako",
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
      diagnostic: { ok: true, issues: [], notes: [] },
      uiPatch: {
        status: "patched",
        patchVersion: "2.1.0",
        updateAvailable: false,
        hasValidBackup: true,
        targetAsarPath: null,
        note: null,
      },
    },
    {
      id: "claude",
      name: "Claude Desktop",
      mode: config.initialClaudeMode ?? "tako",
      mcpEnabled: true,
      hasBackup: true,
      running: false,
      chineseConfigured: true,
      install: {
        installed: true,
        version: "0.9.4",
        installPath: "/Applications/Claude.app",
        installKind: "app",
      },
      diagnostic: { ok: true, issues: [], notes: [] },
      uiPatch: {
        status: "patched",
        patchVersion: "2.1.0",
        updateAvailable: false,
        hasValidBackup: true,
        targetAsarPath: null,
        note: null,
      },
    },
    {
      id: "codex",
      name: "Codex Desktop",
      mode: config.initialCodexMode ?? "fusion",
      mcpEnabled: true,
      hasBackup: true,
      running: false,
      chineseConfigured: true,
      install: {
        installed: true,
        version: "0.42.0",
        installPath: "/Applications/Codex.app",
        installKind: "app",
      },
      diagnostic: { ok: true, issues: [], notes: [] },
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
      id: "workbuddy",
      name: "WorkBuddy",
      mode: config.initialWorkBuddyMode ?? "tako",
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
      diagnostic: { ok: true, issues: [], notes: [] },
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
        installed: Boolean(config.dshTakoInstalled),
        version: config.dshTakoInstalled ? "1.2.0" : null,
        installPath: config.dshTakoInstalled ? "/Applications/DeepSeek.app" : null,
        installKind: config.dshTakoInstalled ? "app" : null,
      },
      diagnostic: { ok: true, issues: [], notes: [] },
      uiPatch: {
        status: "unsupported",
        patchVersion: null,
        updateAvailable: false,
        hasValidBackup: false,
        targetAsarPath: null,
        note: null,
      },
    },
  ];

  const cliSnapshot = {
    takoCli: {
      installed: config.takoCliInstalled !== false,
      version: config.takoCliInstalled !== false ? "0.3.69" : null,
      binaryPath:
        config.takoCliInstalled !== false ? "/Users/demo/.tako/bin/tako" : null,
      keySynced: config.takoCliInstalled !== false,
      installCommand:
        "curl -fsSL https://cdn.jsdelivr.net/npm/tako-cli/install.sh | bash",
    },
    tools: [
      {
        id: "claude-cli",
        name: "Claude Code CLI",
        subtitle: "Anthropic 官方终端编码 Agent，支持 1M 上下文与超级 MCP",
        binary: "claude",
        takoClientId: "claude-code",
        managedByTakoCli: true,
        canOneClickInstall: true,
        installSource: "tako-cli",
        installed: true,
        binaryPath: "~/.tako/tools/claude-code",
        version: "2.1.322",
        mode: "tako",
        supportedModes: ["tako", "official"],
        configPath: "~/.tako/config.json",
        model: "claude-sonnet-5-5",
        effort: "high",
        skipPermissions: false,
        supportsEffort: false,
        supportsSkipPermissions: true,
        skipPermissionsLabel: "免确认执行",
        launchCommand: "tako --claude --model claude-sonnet-5-5",
        secondaryLaunchCommand: null,
        secondaryLaunchLabel: null,
        installCommand: "tako install claude-code latest",
        configPreview: "$ tako --claude --model claude-sonnet-5-5",
        hasBackup: true,
        notes: [],
      },
      {
        id: "codex-cli",
        name: "Codex CLI",
        subtitle: "OpenAI 终端编码 Agent",
        binary: "codex",
        takoClientId: "codex",
        managedByTakoCli: true,
        canOneClickInstall: true,
        installSource: "tako-cli",
        installed: true,
        binaryPath: "~/.tako/tools/codex",
        version: "0.170.0",
        mode: "tako",
        supportedModes: ["tako", "official"],
        configPath: "~/.tako/config.json",
        model: "gpt-6.2-sol",
        effort: "high",
        skipPermissions: false,
        supportsEffort: false,
        supportsSkipPermissions: true,
        skipPermissionsLabel: "免沙盒审批",
        launchCommand: "tako --codex --model gpt-6.2-sol",
        secondaryLaunchCommand: null,
        secondaryLaunchLabel: null,
        installCommand: "tako install codex latest",
        configPreview: "$ tako --codex --model gpt-6.2-sol",
        hasBackup: false,
        notes: [],
      },
      {
        id: "agy-cli",
        name: "Antigravity CLI",
        subtitle: "Google Antigravity 命令行 Agent",
        binary: "agy",
        takoClientId: "agy",
        managedByTakoCli: true,
        canOneClickInstall: true,
        installSource: "tako-cli",
        installed: true,
        binaryPath: "~/.local/bin/agy",
        version: "0.3.12",
        mode: "tako",
        supportedModes: ["tako", "official"],
        configPath: "~/.tako/config.json",
        model: "gemini-4-neon",
        effort: "high",
        skipPermissions: false,
        supportsEffort: false,
        supportsSkipPermissions: true,
        skipPermissionsLabel: "免确认执行",
        launchCommand: "tako --agy --model gemini-4-neon",
        secondaryLaunchCommand: null,
        secondaryLaunchLabel: null,
        installCommand: "tako update agy",
        configPreview: "$ tako --agy --model gemini-4-neon",
        hasBackup: false,
        notes: [],
      },
      {
        id: "traex",
        name: "TraeX CLI",
        subtitle: "字节 TRAE 命令行 Agent",
        binary: "traex",
        takoClientId: null,
        managedByTakoCli: false,
        canOneClickInstall: false,
        installSource: config.traexInstalled === false ? "none" : "system",
        installed: config.traexInstalled !== false,
        binaryPath: config.traexInstalled === false ? null : "/usr/local/bin/traex",
        version: config.traexInstalled === false ? null : "0.213.1",
        mode: "fusion",
        supportedModes: ["fusion", "tako", "official"],
        configPath: "~/.trae/tako.traecli.toml",
        model: "gemini-4-neon",
        effort: "high",
        skipPermissions: false,
        supportsEffort: true,
        supportsSkipPermissions: false,
        skipPermissionsLabel: null,
        launchCommand: "traex -p tako",
        secondaryLaunchCommand: null,
        secondaryLaunchLabel: null,
        installCommand:
          "curl -fsSL https://lf-cdn.trae.com.cn/obj/trae-com-cn/traecli/install.sh | bash",
        configPreview: 'model = "gemini-4-neon"',
        hasBackup: true,
        notes: [],
      },
      {
        id: "pi-cli",
        name: "Pi CLI",
        subtitle: "轻量多模型终端编程助手，支持一键启动浏览器 Pi Web 界面",
        binary: "pi",
        takoClientId: "pi",
        managedByTakoCli: true,
        canOneClickInstall: true,
        installSource: "none",
        installed: false,
        binaryPath: null,
        version: null,
        mode: "tako",
        supportedModes: ["tako", "official"],
        configPath: "~/.tako/config.json",
        model: "claude-sonnet-5-5",
        effort: "high",
        skipPermissions: false,
        supportsEffort: false,
        supportsSkipPermissions: false,
        skipPermissionsLabel: null,
        launchCommand: "tako --pi --provider tako --model claude-sonnet-5-5",
        secondaryLaunchCommand: "tako --pi-web",
        secondaryLaunchLabel: "打开 Pi Web",
        installCommand: "tako install pi latest",
        configPreview: "$ tako install pi latest",
        hasBackup: false,
        notes: [],
      },
    ],
    terminals: [
      {
        id: "iterm2",
        name: "iTerm2",
        subtitle: "macOS 专业终端",
        installed: true,
        launchMethod: "osascript",
      },
    ],
    recommendedTerminalId: "iterm2",
    defaultWorkDir: "~/workspace",
    localGatewayHealthy: true,
    localGatewayUrl: "http://127.0.0.1:18419",
  };

  const ideSnapshot = {
    editors: [
      {
        id: "trae-cn",
        name: "Trae CN",
        installed: true,
        running: false,
        cliAvailable: true,
        cliPath: "/usr/local/bin/trae-cn",
        settingsPath: "~/Library/Application Support/Trae CN/User/settings.json",
        downloadUrl: "https://www.trae.cn/",
        plugins: [
          {
            id: "claude-code",
            name: "Claude Code 插件",
            installed: true,
            version: "1.2.4",
            mode: "tako",
            mcpEnabled: true,
            sharesDesktopConfig: false,
            supportedModes: ["tako", "official"],
            configPath: "~/Library/Application Support/Trae CN/User/settings.json",
            configSummary: "settings.json",
            hasBackup: true,
            diagnostic: { ok: true, issues: [], notes: [] },
          },
          {
            id: "codex",
            name: "Codex 插件",
            installed: true,
            version: "0.42.0",
            mode: "fusion",
            mcpEnabled: true,
            sharesDesktopConfig: true,
            supportedModes: ["fusion", "tako", "official"],
            configPath: "~/.codex/config.toml",
            configSummary: "融合 Profile",
            hasBackup: true,
            diagnostic: { ok: true, issues: [], notes: [] },
          },
          {
            id: "antigravity",
            name: "Antigravity 插件",
            installed: false,
            version: null,
            mode: "tako",
            mcpEnabled: false,
            sharesDesktopConfig: true,
            supportedModes: ["tako", "official"],
            configPath: "~/.antigravity/config.json",
            configSummary: "本地网关",
            hasBackup: false,
            diagnostic: { ok: true, issues: [], notes: [] },
          },
        ],
      },
      {
        id: "windsurf",
        name: "Windsurf",
        installed: false,
        running: false,
        cliAvailable: false,
        cliPath: null,
        settingsPath: "~/Library/Application Support/Windsurf/User/settings.json",
        downloadUrl: "https://windsurf.com/",
        plugins: [
          {
            id: "codex",
            name: "Codex 插件",
            installed: false,
            version: null,
            mode: "fusion",
            mcpEnabled: false,
            sharesDesktopConfig: true,
            supportedModes: ["fusion", "tako", "official"],
            configPath: "~/.codex/config.toml",
            configSummary: "融合 Profile",
            hasBackup: false,
            diagnostic: { ok: true, issues: [], notes: [] },
          },
        ],
      },
    ],
    recommendedEditor: "trae-cn",
    localGatewayHealthy: true,
    localGatewayUrl: "http://127.0.0.1:18419",
  };

  const cloudSeatsAllowed = Boolean(config.cloudSeatsAllowed && loggedIn);
  const cloudSeatsSnapshot = {
    allowed: cloudSeatsAllowed,
    gatewayUrl: "https://seats.tako.example.com",
    seatsWebUrl: "https://tako.example.com/cloud-seats",
    takoCliInstalled: true,
    takoCliVersion: "0.3.69",
    seatRuntimeReady: true,
    poolSummary: {
      unitPriceCny: 75,
      minPurchaseSeats: 5,
      seatStep: 5,
      seatsPerAccount: 20,
      purchasable: true,
      maxPurchasableSeats: 20,
    },
    user: cloudSeatsAllowed
      ? {
          userId: 101,
          username: "Shiroha",
          group: "vip",
          remainCny: 520.5,
        }
      : null,
    activeLeases: cloudSeatsAllowed
      ? [
          {
            id: 901,
            provider: "antigravity",
            accountCode: "ultra-own-s2",
            slotNo: 2,
            autoSwitch: true,
            clientKind: "hub",
            status: "active",
            expiresAt: "2027-01-30T00:00:00Z",
          },
        ]
      : [],
    vehicles: [],
    activeSubscriptions: cloudSeatsAllowed
      ? [
          {
            id: 501,
            orderNo: "ORD-20261230",
            provider: "antigravity",
            planCode: "agy-5x",
            seatsPurchased: 10,
            proUnitsEquiv: 10,
            pinnedAccountCode: "",
            exclusiveLock: false,
            priceCny: 750,
            expiresAt: "2027-01-30T00:00:00Z",
          },
        ]
      : [],
    mySummary: cloudSeatsAllowed
      ? {
          totalSeats: 10,
          equivalentProCount: 10,
          monthlyDevicesUsed: 1,
          monthlyDevicesLimit: 3,
          usable5hPct: 86,
          usable7dPct: 91,
          hasActiveLease: true,
          autoSwitchEnabled: true,
          cycleDaysLeft: 26,
          cycleUsedCny: 42.0,
          assignedAccounts: [
            {
              index: 1,
              accountTag: "ultra-own-s2",
              provider: "antigravity",
              tierLabel: "Ultra 20x",
              assignedSeats: 10,
              totalSeats: 20,
              reservedPct: 50,
              exclusive: false,
              status: "active",
              inUse: true,
              quotaKnown: true,
              myUsable5hPct: 86,
              myUsable7dPct: 91,
              geminiUsable5hPct: 92,
              geminiUsable7dPct: 94,
              claudeUsable5hPct: 81,
              claudeUsable7dPct: 88,
            },
          ],
          boundDevices: [],
        }
      : null,
  };

  const growthSnapshot = isEnterprise
    ? {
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
            remainQuota: isUnlimited ? 0 : 5000000,
            usedQuota: isUnlimited ? 2500000 : 1250000,
            remainUsd: isUnlimited ? 0 : 10.0,
            usedUsd: isUnlimited ? 5.0 : 2.5,
            planName: "",
          },
          token: {
            id: isUnlimited ? 202 : 101,
            name: "研发A-专属Key",
            unlimitedQuota: isUnlimited,
            remainQuota: isUnlimited ? 0 : 5000000,
            usedQuota: isUnlimited ? 2500000 : 1250000,
            remainUsd: isUnlimited ? 0 : 10.0,
            usedUsd: isUnlimited ? 5.0 : 2.5,
            expiredTime: isUnlimited ? 0 : 1893427200,
          },
          windows: [],
          mainQuota: null,
          range: {
            days: 7,
            start: 1795536000,
            end: 1796101200,
            dayBucket: "Asia/Shanghai",
          },
          todayConsumeUsd: 0.62,
          daily: [
            { date: "2026-11-29", consumeUsd: 0.52, creditUsd: 0 },
            { date: "2026-11-30", consumeUsd: 0.56, creditUsd: 0 },
            { date: "2026-12-01", consumeUsd: 0.62, creditUsd: 0 },
          ],
          summary: { totalConsumeUsd: 2.5, requests: 210 },
          topModels: [],
          topModelsTruncated: false,
        },
        referral: null,
        error: null,
      }
    : {
        supported: true,
        accountKey: "101",
        accountMode: "personal",
        usageScope: "account",
        fetchedAtUnix: 1796101200,
        stale: false,
        usage: {
          schemaVersion: 1,
          generatedAt: 1796101200,
          quotaPerUnit: 500000,
          account: {
            remainQuota: 24500000,
            usedQuota: 48200000,
            remainUsd: 48.2,
            usedUsd: 96.4,
            planName: "Pro",
          },
          windows: [],
          mainQuota: null,
          range: {
            days: 7,
            start: 1795536000,
            end: 1796101200,
            dayBucket: "Asia/Shanghai",
          },
          todayConsumeUsd: 1.42,
          daily: [
            { date: "2026-11-28", consumeUsd: 2.1, creditUsd: 0 },
            { date: "2026-11-30", consumeUsd: 1.85, creditUsd: 0 },
            { date: "2026-12-01", consumeUsd: 1.42, creditUsd: 0 },
          ],
          summary: { totalConsumeUsd: 8.65, requests: 194 },
          topModels: [
            {
              model: "gemini-4-neon",
              requests: 148,
              promptTokens: 5200000,
              completionTokens: 280000,
              costUsd: 6.1,
              share: 0.7,
            },
          ],
          topModelsTruncated: false,
        },
        referral: {
          schemaVersion: 1,
          code: "TAKO2026OVERVIEW",
          signUpPath: "/sign-up?aff=",
          rewardsFrozen: false,
          inviterBound: false,
          program: {
            trialActive: true,
            trialUsd: "5",
            rebateRateBps: 500,
            availableSlots: 3,
            slotExpiringAt: 1893427200,
            rewardedInviteLimit: 0,
            rewardedInvitesUsed: 0,
          },
          stats: {
            inviteeTotal: 4,
            currentMonthRebateQuota: 6200000,
            currentMonthRebateUsd: 12.4,
            totalRebateQuota: 14000000,
            totalRebateUsd: 28.0,
          },
          invites: [],
          hasMore: false,
        },
        error: null,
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
            account,
            state,
            apps,
            cachedManifest: null,
            localGatewayHealthy: true,
            localGatewayUrl: "http://127.0.0.1:18419",
            appVersion: "2.4.0",
            os: "macos",
            uiPatchPrompts: [],
          });
        case "get_running_states":
          return Object.fromEntries(apps.map((a) => [a.id, a.running]));
        case "sync_window_theme":
          return null;
        case "get_ide_plugins_snapshot":
          return clone(ideSnapshot);
        case "get_cli_tools_snapshot":
          return clone(cliSnapshot);
        case "get_cloud_seats_snapshot":
          return clone(cloudSeatsSnapshot);
        case "launch_cloud_seat_session":
          return `已启动云端坐席 (${args.target})`;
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
        case "get_extensions_summary":
          return {
            mcpCount: 5,
            skillsCount: 6,
            skillsUpdatableCount: 1,
            pluginsCount: 2,
            promptsCount: 3,
          };
        case "get_growth_summary":
        case "get_growth_snapshot":
          return clone(growthSnapshot);
        case "list_client_models":
          return {
            appId: args.appId ?? "antigravity",
            filter: { mode: "recommended", enabledIds: [] },
            recommendedIds: [
              "gemini-4-neon",
              "claude-sonnet-5-5",
              "gpt-6.2-sol",
              "deepseek-v4.1-flash",
            ],
            totalCount: 4,
            visibleCount: 4,
            models: [
              {
                id: "gemini-4-neon",
                displayName: "Gemini 4 Neon",
                family: "Google",
                vendorName: "Google",
                recommended: true,
                visible: true,
              },
              {
                id: "claude-sonnet-5-5",
                displayName: "Claude Sonnet 5.5",
                family: "Anthropic",
                vendorName: "Anthropic",
                recommended: true,
                visible: true,
              },
              {
                id: "gpt-6.2-sol",
                displayName: "GPT-6.2 Sol",
                family: "OpenAI",
                vendorName: "OpenAI",
                recommended: true,
                visible: true,
              },
              {
                id: "deepseek-v4.1-flash",
                displayName: "DeepSeek V4.1 Flash",
                family: "DeepSeek",
                vendorName: "DeepSeek",
                recommended: false,
                visible: true,
              },
            ],
          };
        case "set_app_mode": {
          const app = apps.find((a) => a.id === args.appId);
          if (app) app.mode = args.mode;
          return clone(app);
        }
        case "launch_app": {
          const app = apps.find((a) => a.id === args.appId);
          if (app) app.running = true;
          return clone(app);
        }
        case "close_app": {
          const app = apps.find((a) => a.id === args.appId);
          if (app) app.running = false;
          return clone(app);
        }
        case "install_or_upgrade_app": {
          const app = apps.find((a) => a.id === args.appId);
          if (app) {
            app.install.installed = true;
            app.install.version = "1.2.0";
          }
          return clone({
            appId: args.appId,
            installedVersion: "1.2.0",
            message: "安装完成",
            snapshot: app,
          });
        }
        case "install_or_update_tako_cli": {
          cliSnapshot.takoCli.installed = true;
          cliSnapshot.takoCli.version = "0.3.69";
          cliSnapshot.takoCli.keySynced = true;
          return clone({
            toolId: null,
            message: "Tako CLI 已启用",
            snapshot: cliSnapshot,
          });
        }
        case "install_or_update_cli_tool": {
          const tool = cliSnapshot.tools.find((t) => t.id === args.toolId);
          if (tool) {
            tool.installed = true;
            tool.installSource = "tako-cli";
            tool.version = "1.0.0";
          }
          return clone({
            toolId: args.toolId,
            message: `${tool?.name ?? args.toolId} 已安装`,
            snapshot: cliSnapshot,
          });
        }
        case "set_cli_tool_mode": {
          const tool = cliSnapshot.tools.find((t) => t.id === args.toolId);
          if (tool) tool.mode = args.mode;
          return clone({
            toolId: args.toolId,
            message: "模式已切换",
            snapshot: cliSnapshot,
          });
        }
        case "launch_cli_in_terminal":
          return clone({
            toolId: args.toolId,
            message: "已在终端启动",
            snapshot: cliSnapshot,
          });
        case "save_settings":
          Object.assign(state, args.input);
          return clone(state);
        case "ensure_local_gateway":
          return true;
        default:
          return null;
      }
    },
  };
}

const FORBIDDEN_JARGON = ["白名单", "选车", "车舱", "拼车", "上车", "内测", "绿色保底"];

async function assertZeroJargonAndCleanLayout(page, label) {
  const audit = await page.evaluate((forbidden) => {
    const bodyText = document.body.innerText || "";
    const titlesText = Array.from(document.querySelectorAll("[title]"))
      .map((el) => el.getAttribute("title") || "")
      .join("\n");
    const combinedText = `${bodyText}\n${titlesText}`;
    const hitJargon = forbidden.filter((word) => bodyText.includes(word));
    const rawInstallRe =
      /\b(?:curl|wget|irm|iwr)\b[\s\S]*?\|\s*(?:sudo\s+)?(?:ba|z)?sh\b|\b(?:irm|iwr)\b[\s\S]*?\|\s*iex\b/i;
    const hasRawInstallScript = rawInstallRe.test(combinedText);
    const vw = window.innerWidth;
    const docOverflow = document.documentElement.scrollWidth - vw;

    const brokenImgs = [];
    for (const img of document.querySelectorAll("img")) {
      const r = img.getBoundingClientRect();
      if (r.width === 0 && r.height === 0) continue;
      if (!img.complete || img.naturalWidth === 0) {
        brokenImgs.push(img.alt || img.src);
      }
    }

    const rowOverflows = [];
    for (const row of document.querySelectorAll(".tako-client-row")) {
      const rr = row.getBoundingClientRect();
      if (row.scrollWidth > row.clientWidth + 2 || rr.right > vw + 1) {
        rowOverflows.push(
          `scroll=${row.scrollWidth - row.clientWidth},right=${(rr.right - vw).toFixed(1)}`,
        );
      }
    }

    return {
      hitJargon,
      hasRawInstallScript,
      docOverflow,
      brokenImgs,
      rowOverflows,
      hasRawInternalSeatSlug: bodyText.includes("ultra-own-s2"),
    };
  }, FORBIDDEN_JARGON);

  assert.deepEqual(
    audit.hitJargon,
    [],
    `[${label}] Forbidden jargon detected: ${audit.hitJargon.join(", ")}`,
  );
  assert.equal(
    audit.hasRawInstallScript,
    false,
    `[${label}] Raw curl|bash or irm|iex install script leaked into DOM or title attribute!`,
  );
  assert.equal(
    audit.hasRawInternalSeatSlug,
    false,
    `[${label}] Internal unmasked Cloud Seat slug leaked into DOM!`,
  );
  assert.ok(
    audit.docOverflow <= 1,
    `[${label}] Horizontal overflow ${audit.docOverflow}px`,
  );
  assert.deepEqual(audit.brokenImgs, [], `[${label}] Broken images detected`);
  assert.deepEqual(audit.rowOverflows, [], `[${label}] Client row overflow detected`);
}

const server = await createServer({
  root,
  server: { host: "127.0.0.1", port: 0, strictPort: false },
});

let browser;
try {
  await server.listen();
  const address = server.httpServer.address();
  const port = typeof address === "object" && address ? address.port : 1420;
  const url = `http://127.0.0.1:${port}/`;

  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  async function openOverview(mockConfig, viewport = { width: 920, height: 740 }) {
    const context = await browser.newContext({
      viewport,
      deviceScaleFactor: 2,
    });
    const page = await context.newPage();
    const pageErrors = [];
    const consoleErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    page.on("console", (msg) => {
      if (msg.type() === "error") {
        consoleErrors.push(msg.text());
      }
    });
    await page.addInitScript(installPage01Mock, mockConfig);
    await page.goto(url, { waitUntil: "networkidle" });
    return {
      context,
      page,
      assertZeroRuntimeErrors: (label) => {
        assert.deepEqual(pageErrors, [], `[${label}] Uncaught pageerror: ${pageErrors.join("; ")}`);
        assert.deepEqual(
          consoleErrors,
          [],
          `[${label}] Console errors: ${consoleErrors.join("; ")}`,
        );
      },
    };
  }

  // =========================================================================
  // CASE 1: Developer Overview Light — Desktop Cards, Mode Switch IPC, Cloud Seat Dual-Track Strip, Personal Usage Strip
  // =========================================================================
  {
    const { context, page, assertZeroRuntimeErrors } = await openOverview({
      uiMode: "developer",
      theme: "light",
      cloudSeatsAllowed: true,
      dshTakoInstalled: false,
    });

    await page.getByTestId("overview-desktop-section").waitFor({ state: "visible" });
    for (const appId of ["antigravity", "claude", "codex", "workbuddy", "dsh-tako"]) {
      await page.getByTestId(`overview-action-${appId}`).waitFor({ state: "visible" });
      await page.getByTestId(`open-client-settings-${appId}`).waitFor({ state: "visible" });
    }

    // Confirm redundant instructional/marketing copy was surgically removed
    const bodyText = await page.evaluate(() => document.body.innerText);
    assert.ok(
      !bodyText.includes("点右侧「设置」进入各软件独立配置"),
      "Redundant settings hint should be removed from OverviewPanel",
    );
    assert.ok(
      !bodyText.includes("拖入目录或对话一句话上线"),
      "Marketing WebPage slogan should be replaced with factual status",
    );
    assert.ok(
      bodyText.includes("暂无托管站点"),
      "WebPage card should display factual 暂无托管站点 when empty",
    );

    // Cloud Seat Quick-Access Strip: clean commercial copy + masked U20-•• tag + zero jargon
    const seatCard = page.getByTestId("cloud-seats-entry-card");
    await seatCard.waitFor({ state: "visible" });
    const seatText = await seatCard.innerText();
    assert.ok(seatText.includes("Antigravity 云端坐席"), `Unexpected seat title: ${seatText}`);
    assert.ok(seatText.includes("双轨独立额度"), `Missing dual-track badge: ${seatText}`);
    assert.ok(seatText.includes("租约在线"), `Missing active lease badge: ${seatText}`);
    assert.match(seatText, /当前在线 U20-••[0-9A-F]{4}/, `Seat tag must be masked: ${seatText}`);
    assert.ok(
      !seatText.includes("¥375/份"),
      `Subscribed active lease strip should omit upsell pricing pitch: ${seatText}`,
    );

    // Personal Usage Strip
    const growthCard = page.getByTestId("overview-growth-card");
    await growthCard.waitFor({ state: "visible" });
    assert.equal(await growthCard.getAttribute("data-account-mode"), "personal");
    const growthText = await growthCard.innerText();
    assert.ok(growthText.includes("$1.42") && growthText.includes("$8.65"));
    await page.getByTestId("overview-growth-copy-link").waitFor({ state: "visible" });
    await page.getByTestId("overview-growth-poster").waitFor({ state: "visible" });

    await assertZeroJargonAndCleanLayout(page, "case1-dev-light");
    await page.screenshot({
      path: path.join(screenshotDir, "01-dev-overview-desktop-light.png"),
    });

    // Trigger desktop mode switching, app launch, 1-click install, and Cloud Seat Hub/TUI launch
    await page.getByRole("button", { name: /^官方：还原为客户端官方原版配置/ }).first().click();
    await page.getByRole("button", { name: /^全托管：无需官方账号/ }).click();
    await page.getByTestId("overview-action-antigravity").click();
    await page.getByTestId("overview-action-dsh-tako").click();
    await page.getByTestId("overview-cloud-seats-launch-hub").click();
    await page.getByTestId("overview-cloud-seats-launch-tui").click();

    const calls = await page.evaluate(() => window.__PAGE01_TEST__.calls);
    assert.ok(
      calls.some((c) => c.command === "set_app_mode" && c.args.mode === "official"),
      "Mode switch to Official must invoke set_app_mode",
    );
    assert.ok(
      calls.some(
        (c) => c.command === "set_app_mode" && c.args.appId === "codex" && c.args.mode === "tako",
      ),
      "Codex mode switch to 全托管 must invoke set_app_mode(codex, tako)",
    );
    assert.ok(
      calls.some((c) => c.command === "launch_app" && c.args.appId === "antigravity"),
      "Clicking 打开 must invoke launch_app(antigravity)",
    );
    assert.ok(
      calls.some((c) => c.command === "install_or_upgrade_app" && c.args.appId === "dsh-tako"),
      "Clicking 安装 on uninstalled DeepSeek must invoke install_or_upgrade_app(dsh-tako)",
    );
    assert.ok(
      calls.some(
        (c) => c.command === "launch_cloud_seat_session" && c.args.target === "hub",
      ),
      "Cloud Seat desktop button must invoke launch_cloud_seat_session(hub)",
    );
    assert.ok(
      calls.some(
        (c) => c.command === "launch_cloud_seat_session" && c.args.target === "tui",
      ),
      "Cloud Seat TUI button must invoke launch_cloud_seat_session(tui)",
    );

    assertZeroRuntimeErrors("case1-dev-light");
    await context.close();
  }

  // =========================================================================
  // CASE 2: Developer CLI Section — On-Demand Calm Status (Uninstalled -> Enabled) & Dark Theme + IDE Tab
  // =========================================================================
  {
    const { context, page, assertZeroRuntimeErrors } = await openOverview({
      uiMode: "developer",
      theme: "light",
      homeEntryView: "cli",
      takoCliInstalled: false,
      traexInstalled: false,
      cloudSeatsAllowed: false,
    });

    await page.getByTestId("overview-cli-section").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("cloud-seats-entry-card").count(),
      0,
      "Cloud Seats strip must render ZERO DOM when not allowed",
    );

    // Uninstalled TraeX (whose backend installCommand is curl ... | bash) must NEVER expose raw script
    const traexRow = page.getByTestId("overview-cli-traex");
    const traexText = await traexRow.innerText();
    assert.ok(
      traexText.includes("安装官方客户端并启用命令行工具后自动识别") &&
        !traexText.includes("curl") &&
        !traexText.includes("bash"),
      `Uninstalled TraeX must display calm Chinese manual hint without curl|bash, got: ${traexText}`,
    );
    await page.getByTestId("cli-guide-traex").waitFor({ state: "visible" });

    const banner = page.getByTestId("tako-cli-engine-banner");
    await banner.waitFor({ state: "visible" });
    const bannerText = await banner.innerText();
    assert.ok(
      bannerText.includes("待启用") && bannerText.includes("按需启用 · 未启用零后台占用"),
      `Expected calm on-demand CLI status copy, got: ${bannerText}`,
    );
    assert.ok(
      !bannerText.includes("安装 Tako CLI 后可一键帮用户安装"),
      "Nagging warning paragraph must be removed from CliToolsSection",
    );

    // Uninstalled Pi CLI row shows factual $ install command instead of marketing subtitle
    const piRowText = await page.getByTestId("overview-cli-pi-cli").innerText();
    assert.ok(
      piRowText.includes("$ tako install pi latest") &&
        !piRowText.includes("支持一键启动浏览器"),
      `Uninstalled CLI row should show factual command instead of marketing subtitle, got: ${piRowText}`,
    );

    await assertZeroJargonAndCleanLayout(page, "case2-cli-ondemand-light");
    await page.screenshot({
      path: path.join(screenshotDir, "02-dev-cli-ondemand-uninstalled-light.png"),
    });

    // Enable Tako CLI on-demand + install Pi CLI + switch TraeX mode + launch Claude CLI
    await page.getByTestId("tako-cli-install-btn").click();
    await page.getByText("已启用 v0.3.69").waitFor({ state: "visible" });
    await page.getByTestId("cli-install-pi-cli").click();
    await page.getByTestId("cli-launch-pi-cli").waitFor({ state: "visible" });
    await page.getByTestId("cli-mode-traex-tako").click();
    await page.getByTestId("cli-launch-claude-cli").click();

    const calls = await page.evaluate(() => window.__PAGE01_TEST__.calls);
    assert.ok(calls.some((c) => c.command === "install_or_update_tako_cli"));
    assert.ok(
      calls.some((c) => c.command === "install_or_update_cli_tool" && c.args.toolId === "pi-cli"),
    );
    assert.ok(
      calls.some(
        (c) => c.command === "set_cli_tool_mode" && c.args.toolId === "traex" && c.args.mode === "tako",
      ),
    );
    assert.ok(
      calls.some((c) => c.command === "launch_cli_in_terminal" && c.args.toolId === "claude-cli"),
    );

    assertZeroRuntimeErrors("case2-cli-ondemand-light");
    await context.close();
  }

  // =========================================================================
  // CASE 3: Developer Dark Theme — CLI Enabled + IDE Plugins + Enterprise Usage Strip
  // =========================================================================
  {
    const { context, page, assertZeroRuntimeErrors } = await openOverview({
      uiMode: "developer",
      theme: "dark",
      homeEntryView: "cli",
      takoCliInstalled: true,
      accountMode: "enterprise_capped",
      cloudSeatsAllowed: true,
    });

    await page.getByTestId("overview-cli-section").waitFor({ state: "visible" });
    const growthCard = page.getByTestId("overview-growth-card");
    await growthCard.waitFor({ state: "visible" });
    assert.equal(await growthCard.getAttribute("data-account-mode"), "enterprise");
    await page.getByTestId("overview-enterprise-badge").waitFor({ state: "visible" });
    const entText = await growthCard.innerText();
    assert.ok(
      entText.includes("当前密钥用量") &&
        entText.includes("剩余额度 $10.00") &&
        !entText.includes("邀请") &&
        !entText.includes("返利"),
      `Enterprise developer growth card unexpected: ${entText}`,
    );
    assert.equal(await page.getByTestId("overview-growth-copy-link").count(), 0);
    assert.equal(await page.getByTestId("overview-growth-poster").count(), 0);

    await assertZeroJargonAndCleanLayout(page, "case3-dev-cli-enterprise-dark");
    await page.screenshot({
      path: path.join(screenshotDir, "03-dev-cli-enterprise-dark.png"),
    });

    // Switch to IDE tab in Dark Theme & verify concise plugin summary
    await page.getByTestId("home-entry-view-ide").click();
    await page.getByTestId("overview-ide-section").waitFor({ state: "visible" });
    const ideText = await page.getByTestId("overview-ide-section").innerText();
    assert.ok(
      !ideText.includes("Settings Sync 安全"),
      `Verbose duplicate IDE summary should be simplified: ${ideText}`,
    );
    await assertZeroJargonAndCleanLayout(page, "case3-dev-ide-dark");
    await page.screenshot({
      path: path.join(screenshotDir, "04-dev-ide-enterprise-dark.png"),
    });

    assertZeroRuntimeErrors("case3-dev-dark");
    await context.close();
  }

  // =========================================================================
  // CASE 4: Simple Subset Overview (`简洁 ⊂ 专业`) — Light (Personal + Cloud Seat) & Dark (Enterprise)
  // =========================================================================
  {
    const { context, page, assertZeroRuntimeErrors } = await openOverview(
      {
        uiMode: "simple",
        theme: "light",
        cloudSeatsAllowed: true,
        dshTakoInstalled: true,
        initialAgyMode: "official",
        initialCodexMode: "official",
      },
      { width: 860, height: 700 },
    );

    const overviewRoot = page.getByTestId("overview-panel");
    await overviewRoot.waitFor({ state: "visible" });
    assert.equal(await overviewRoot.getAttribute("data-ui-mode"), "simple");
    await page.getByTestId("overview-client-card-antigravity").waitFor({ state: "visible" });
    await page.getByTestId("overview-recommended-badge").waitFor({ state: "visible" });
    await page.getByTestId("overview-client-card-workbuddy").waitFor({ state: "visible" });
    await page.getByTestId("overview-client-card-dsh-tako").waitFor({ state: "visible" });
    await page.getByTestId("overview-client-card-claude").waitFor({ state: "visible" });
    await page.getByTestId("overview-client-card-codex").waitFor({ state: "visible" });

    // Subset verification (`简洁 ⊂ 专业` single DOM tree): pro-only controls hidden via CSS projection
    assert.equal(await page.getByTestId("home-entry-view-switcher").isVisible(), false);
    assert.equal(await page.getByTestId("overview-webpage-card").isVisible(), false);
    assert.equal(await page.getByTestId("ext-hub-home-section").isVisible(), false);
    assert.equal(await page.getByTestId("open-client-settings-antigravity").isVisible(), false);

    const listText = await page.getByTestId("overview-desktop-section").innerText();
    for (const removedPhrase of [
      "仅科研",
      "全能办公",
      "轻量原生",
      "硬核数学推导",
      "日常聊天、读长文档",
      "另含",
      "内置 Gemini",
      "SWE-2.1",
    ]) {
      assert.ok(
        !listText.includes(removedPhrase),
        `Simple client list must not contain noisy/conflicting copy "${removedPhrase}", got: ${listText}`,
      );
    }
    assert.ok(
      listText.includes("推荐") &&
        listText.includes("Antigravity") &&
        listText.includes("Claude Desktop") &&
        listText.includes("Codex"),
      `Simple client list should display clean 推荐 badge and desktop clients, got: ${listText}`,
    );

    // Unified Cloud Seat strip: clean dual-track masked summary
    const simpleSeat = page.getByTestId("cloud-seats-entry-card");
    await simpleSeat.waitFor({ state: "visible" });
    const simpleSeatText = await simpleSeat.innerText();
    assert.match(simpleSeatText, /当前在线 U20-••[0-9A-F]{4}/);
    assert.ok(simpleSeatText.includes("双轨独立额度"));
    await page.getByTestId("overview-cloud-seats-launch-hub").click();

    // Unified Personal Growth strip
    const simpleGrowth = page.getByTestId("overview-growth-card");
    await simpleGrowth.waitFor({ state: "visible" });
    const simpleGrowthText = await simpleGrowth.innerText();
    assert.ok(
      simpleGrowthText.includes("$1.42") &&
        simpleGrowthText.includes("用量与邀请"),
      `Unexpected simple growth strip: ${simpleGrowthText}`,
    );

    await assertZeroJargonAndCleanLayout(page, "case4-simple-personal-light");
    await page.screenshot({
      path: path.join(screenshotDir, "05-simple-overview-personal-light.png"),
    });

    // Launch Antigravity & Codex via unified overview-action-* -> auto-switch to tako + launch
    await page.getByTestId("overview-action-antigravity").click();
    await page.waitForFunction(
      () =>
        document
          .querySelector('[data-testid="overview-action-antigravity"]')
          ?.innerText.includes("关闭"),
    );
    await page.getByTestId("overview-action-antigravity").click();
    await page.getByTestId("overview-action-codex").click();

    const calls = await page.evaluate(() => window.__PAGE01_TEST__.calls);
    assert.ok(
      calls.some(
        (c) => c.command === "set_app_mode" && c.args.appId === "antigravity" && c.args.mode === "tako",
      ),
    );
    assert.ok(
      calls.some((c) => c.command === "launch_app" && c.args.appId === "antigravity"),
    );
    assert.ok(
      calls.some((c) => c.command === "close_app" && c.args.appId === "antigravity"),
    );
    assert.ok(
      calls.some((c) => c.command === "launch_app" && c.args.appId === "codex"),
    );
    assert.ok(
      calls.some(
        (c) => c.command === "launch_cloud_seat_session" && c.args.target === "hub",
      ),
    );

    assertZeroRuntimeErrors("case4-simple-personal-light");
    await context.close();
  }

  {
    const { context, page, assertZeroRuntimeErrors } = await openOverview(
      {
        uiMode: "simple",
        theme: "dark",
        accountMode: "enterprise_unlimited",
        cloudSeatsAllowed: false,
        dshTakoInstalled: true,
      },
      { width: 820, height: 650 },
    );

    const overviewRoot = page.getByTestId("overview-panel");
    await overviewRoot.waitFor({ state: "visible" });
    assert.equal(await overviewRoot.getAttribute("data-ui-mode"), "simple");
    assert.equal(await page.getByTestId("cloud-seats-entry-card").count(), 0);
    const simpleGrowth = page.getByTestId("overview-growth-card");
    await simpleGrowth.waitFor({ state: "visible" });
    assert.equal(await simpleGrowth.getAttribute("data-account-mode"), "enterprise");
    const entStripText = await simpleGrowth.innerText();
    assert.ok(
      entStripText.includes("当前密钥用量") &&
        entStripText.includes("$0.62") &&
        entStripText.includes("无限额") &&
        !entStripText.includes("邀请好友") &&
        !entStripText.includes("返利"),
      `Simple enterprise strip unexpected: ${entStripText}`,
    );

    await assertZeroJargonAndCleanLayout(page, "case4b-simple-enterprise-dark");
    await page.screenshot({
      path: path.join(screenshotDir, "06-simple-overview-enterprise-dark.png"),
    });

    assertZeroRuntimeErrors("case4b-simple-enterprise-dark");
    await context.close();
  }

  // =========================================================================
  // CASE 5: Guest (Logged-Out) State — Developer Dark (720x560 min window) & Simple Light (820x650)
  // =========================================================================
  {
    const { context, page, assertZeroRuntimeErrors } = await openOverview(
      {
        uiMode: "developer",
        theme: "dark",
        loggedIn: false,
      },
      { width: 720, height: 560 },
    );

    await page.getByTestId("overview-desktop-section").waitFor({ state: "visible" });
    const guestGrowth = page.getByTestId("overview-growth-card");
    await guestGrowth.waitFor({ state: "visible" });
    const guestText = await guestGrowth.innerText();
    assert.ok(
      guestText.includes("用量与邀请") && !guestText.includes("注册 Tako 领新人体验金"),
      `Guest developer strip should use calm utility copy instead of ad slogan, got: ${guestText}`,
    );
    await page.getByTestId("overview-growth-guest-signup").waitFor({ state: "visible" });
    await page.getByTestId("overview-growth-detail").waitFor({ state: "visible" });

    await assertZeroJargonAndCleanLayout(page, "case5a-guest-dev-dark-720");
    await page.screenshot({
      path: path.join(screenshotDir, "07-guest-dev-overview-dark-720.png"),
    });

    assertZeroRuntimeErrors("case5a-guest-dev-dark-720");
    await context.close();
  }

  {
    const { context, page, assertZeroRuntimeErrors } = await openOverview(
      {
        uiMode: "simple",
        theme: "light",
        loggedIn: false,
      },
      { width: 820, height: 650 },
    );

    const overviewRoot = page.getByTestId("overview-panel");
    await overviewRoot.waitFor({ state: "visible" });
    assert.equal(await overviewRoot.getAttribute("data-ui-mode"), "simple");
    const loginBanner = page.getByTestId("overview-guest-login-banner");
    await loginBanner.waitFor({ state: "visible" });
    assert.ok(
      (await loginBanner.innerText()).includes("登录账号后点击「打开」即可自动完成客户端配置"),
    );
    await page.getByTestId("overview-action-antigravity").waitFor({ state: "visible" });

    await assertZeroJargonAndCleanLayout(page, "case5b-guest-simple-light-820");
    await page.screenshot({
      path: path.join(screenshotDir, "08-guest-simple-overview-light-820.png"),
    });

    assertZeroRuntimeErrors("case5b-guest-simple-light-820");
    await context.close();
  }

  console.log(
    `PASS: Page 01 Overview E2E suite passed (7 scenarios, 8 screenshots saved to ${screenshotDir})!`,
  );
} finally {
  if (browser) await browser.close();
  await server.close();
}
