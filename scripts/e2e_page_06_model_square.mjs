import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const screenshotDir =
  path.join(process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"), "page-06-model-square");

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

function installPage06Mock(config = {}) {
  const calls = [];
  window.__TAKO_TEST__ = { calls };
  const clone = (v) => JSON.parse(JSON.stringify(v));

  const baseOrigin = "https://tako.shiroha.tech";
  const loggedIn = config.loggedIn !== false;

  const account = {
    loggedIn,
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

  const clientModelFilters = {
    claude: {
      mode: "recommended",
      enabledIds: ["claude-opus-5-5", "claude-sonnet-5-5", "gemini-4-neon"],
    },
    codex: {
      mode: "recommended",
      enabledIds: ["gpt-6.3-astra", "gpt-6.2-sol", "gemini-4-neon"],
    },
    antigravity: {
      mode: "recommended",
      enabledIds: ["gemini-4-neon", "gemini-4-carbon", "claude-opus-5-5"],
    },
    workbuddy: {
      mode: "recommended",
      enabledIds: ["gemini-4-neon", "claude-opus-5-5", "deepseek-v4.1-flash"],
    },
    "dsh-tako": {
      mode: "all",
      enabledIds: [],
    },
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
    uiDensity: "compact",
    hideGrowthCard: false,
    homeEntryView: "desktop",
    homeEntryOrder: ["desktop", "cli", "ide"],
    desktopAppOrder: [],
    idePluginOrder: [],
    hiddenApps: [],
    selectedIdeEditor: "trae-cn",
    uiMode: config.uiMode ?? "developer",
    uiModeSelected: true,
    preferredTerminal: "iterm2",
    cliWorkDir: "~/workspace",
    explicitOfficialApps: [],
    readAnnouncementIds: [],
    clientModelFilters,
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
      mode: "fusion",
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
      mode: "tako",
      mcpEnabled: true,
      hasBackup: true,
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
      name: "科研版",
      mode: "tako",
      mcpEnabled: true,
      hasBackup: false,
      running: false,
      chineseConfigured: true,
      install: {
        installed: false,
        version: null,
        installPath: null,
        installKind: null,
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
      installed: true,
      version: "0.3.69",
      binaryPath: "/Users/demo/.tako/bin/tako",
      keySynced: true,
      installCommand: "curl -fsSL https://cdn.jsdelivr.net/npm/tako-cli/install.sh | bash",
    },
    tools: [
      {
        id: "claude-cli",
        name: "Claude Code CLI",
        subtitle: "Anthropic 官方终端编码 Agent",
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
        model: "gpt-6.3-astra",
        effort: "high",
        skipPermissions: false,
        supportsEffort: false,
        supportsSkipPermissions: true,
        skipPermissionsLabel: "免沙盒审批",
        launchCommand: "tako --codex --model gpt-6.3-astra",
        secondaryLaunchCommand: null,
        secondaryLaunchLabel: null,
        installCommand: "tako install codex latest",
        configPreview: "$ tako --codex --model gpt-6.3-astra",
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

  const catalogModels = [
    {
      id: "gemini-4-neon",
      displayName: "Gemini 4 Neon",
      family: "Google",
      vendorName: "Google",
      description: "主力全能模型，响应快且成本低，高并发编码与推理首选。",
      recommended: true,
      visible: true,
      isFree: false,
      quotaType: 0,
      inputUsdPerM: 1.5,
      cacheUsdPerM: 0.3,
      outputUsdPerM: 6.0,
      realizedUsdPerM: 1.8, // ¥0.6/M
      standardLoadUsdPerM: 2.1,
      requestUsd: null,
      officialMultiplier: 0.7,
      promoEndsOn: "2026-12-31",
      isDynamicPricing: false,
      cacheHitRate: 0.72,
      contextWindow: 1_000_000,
      effortLevels: ["low", "medium", "high"],
      capabilities: ["chat", "reason", "vision", "code"],
      tags: ["推荐", "编程"],
      avgTps: 182,
      avgLatencyMs: 1400,
      successRate: 99.6,
      antigravityCustomSlots: 3,
      channels: [{ name: "Gemini Pro", ratio: 0.7, standardLoadUsdPerM: 2.1 }],
    },
    {
      id: "claude-opus-5-5",
      displayName: "Claude Opus 5.5",
      family: "Anthropic",
      vendorName: "Anthropic",
      description: "旗舰级深度推理与复杂代码库重构模型，支持 1M 上下文。",
      recommended: true,
      visible: true,
      isFree: false,
      quotaType: 0,
      inputUsdPerM: 6.0,
      cacheUsdPerM: 0.6,
      outputUsdPerM: 30.0,
      realizedUsdPerM: 9.0, // ¥3/M
      standardLoadUsdPerM: 10.5,
      requestUsd: null,
      officialMultiplier: 0.8,
      promoEndsOn: null,
      isDynamicPricing: false,
      cacheHitRate: 0.82,
      contextWindow: 1_000_000,
      effortLevels: ["medium", "high", "max"],
      capabilities: ["chat", "reason", "vision", "code"],
      tags: ["旗舰", "编程"],
      avgTps: 78,
      avgLatencyMs: 2200,
      successRate: 99.5,
      antigravityCustomSlots: 2,
      channels: [{ name: "Claude 1P", ratio: 0.8, standardLoadUsdPerM: 10.5 }],
    },
    {
      id: "claude-sonnet-5-5",
      displayName: "Claude Sonnet 5.5",
      family: "Anthropic",
      vendorName: "Anthropic",
      description: "均衡型代码精修与日常工程主力模型。",
      recommended: true,
      visible: true,
      isFree: false,
      quotaType: 0,
      inputUsdPerM: 3.0,
      cacheUsdPerM: 0.3,
      outputUsdPerM: 15.0,
      realizedUsdPerM: 4.5, // ¥1.5/M
      standardLoadUsdPerM: 5.1,
      requestUsd: null,
      officialMultiplier: 0.85,
      promoEndsOn: null,
      isDynamicPricing: false,
      cacheHitRate: 0.81,
      contextWindow: 1_000_000,
      effortLevels: ["medium", "high"],
      capabilities: ["chat", "reason", "vision", "code"],
      tags: ["编程"],
      avgTps: 96,
      avgLatencyMs: 1850,
      successRate: 99.6,
      antigravityCustomSlots: 2,
      channels: [{ name: "Claude 1P", ratio: 0.85, standardLoadUsdPerM: 5.1 }],
    },
    {
      id: "gpt-6.3-astra",
      displayName: "GPT-6.3 Astra",
      family: "OpenAI",
      vendorName: "OpenAI",
      description: "最新一代 Astra 旗舰编码与多步工具调用模型。",
      recommended: true,
      visible: true,
      isFree: false,
      quotaType: 0,
      inputUsdPerM: 2.4,
      cacheUsdPerM: 0.4,
      outputUsdPerM: 9.6,
      realizedUsdPerM: 3.0, // ¥1/M
      standardLoadUsdPerM: 3.6,
      requestUsd: null,
      officialMultiplier: 0.75,
      promoEndsOn: null,
      isDynamicPricing: false,
      cacheHitRate: 0.7,
      contextWindow: 1_050_000,
      effortLevels: ["low", "medium", "high"],
      capabilities: ["chat", "reason", "vision", "code"],
      tags: ["编程"],
      avgTps: 124,
      avgLatencyMs: 1600,
      successRate: 99.5,
      antigravityCustomSlots: 1,
      channels: [{ name: "OpenAI Direct", ratio: 0.75, standardLoadUsdPerM: 3.6 }],
    },
    {
      id: "gpt-6.2-astra",
      displayName: "GPT-6.2 Astra",
      family: "OpenAI",
      vendorName: "OpenAI",
      description: "上一代 Astra 模型（Codex 视图默认自动折叠）。",
      recommended: false,
      visible: true,
      isFree: false,
      quotaType: 0,
      inputUsdPerM: 2.4,
      cacheUsdPerM: 0.4,
      outputUsdPerM: 9.6,
      realizedUsdPerM: 3.0,
      standardLoadUsdPerM: 3.6,
      requestUsd: null,
      officialMultiplier: 0.95,
      promoEndsOn: null,
      isDynamicPricing: false,
      cacheHitRate: 0.65,
      contextWindow: 400_000,
      effortLevels: ["low", "medium", "high"],
      capabilities: ["chat", "reason", "code"],
      tags: ["旧版"],
      avgTps: 115,
      avgLatencyMs: 1700,
      successRate: 99.4,
      antigravityCustomSlots: 1,
      channels: [{ name: "OpenAI Direct", ratio: 0.95, standardLoadUsdPerM: 3.6 }],
    },
    {
      id: "deepseek-v4.1-flash",
      displayName: "DeepSeek V4.1 Flash",
      family: "DeepSeek",
      vendorName: "DeepSeek",
      description: "极高性价比日常编程与批量处理模型。",
      recommended: false,
      visible: true,
      isFree: false,
      quotaType: 0,
      inputUsdPerM: 0.27,
      cacheUsdPerM: 0.06,
      outputUsdPerM: 0.45,
      realizedUsdPerM: 0.3, // ¥0.1/M
      standardLoadUsdPerM: 0.36,
      requestUsd: null,
      officialMultiplier: 0.5,
      promoEndsOn: null,
      isDynamicPricing: false,
      cacheHitRate: 0.78,
      contextWindow: 128_000,
      effortLevels: [],
      capabilities: ["chat", "code"],
      tags: ["高性价比"],
      avgTps: 195,
      avgLatencyMs: 850,
      successRate: 99.8,
      antigravityCustomSlots: 1,
      channels: [{ name: "DeepSeek CN", ratio: 0.5, standardLoadUsdPerM: 0.36 }],
    },
    {
      id: "gemini-3.8-flash-image",
      displayName: "Gemini 3.8 Flash Image",
      family: "Google",
      vendorName: "Google",
      description: "多模态高质感文生图与图像编辑模型。",
      recommended: false,
      visible: true,
      isFree: false,
      quotaType: 1,
      inputUsdPerM: null,
      cacheUsdPerM: null,
      outputUsdPerM: null,
      realizedUsdPerM: null,
      standardLoadUsdPerM: null,
      requestUsd: 0.12, // ¥0.04 / 次
      officialMultiplier: null,
      promoEndsOn: null,
      isDynamicPricing: false,
      cacheHitRate: null,
      contextWindow: null,
      effortLevels: [],
      primaryCapability: "image",
      capabilities: ["image"],
      tags: ["生图"],
      avgTps: null,
      avgLatencyMs: 3200,
      successRate: 99.2,
      antigravityCustomSlots: 1,
      channels: [],
    },
  ];

  const announcements = [
    {
      id: "ann-claude-opus-5-5",
      content:
        "# Claude Opus 5.5 现已开放客户端勾选\n\n支持 1M 上下文窗口与高阶推理，点击下方按钮立即弹窗为 Claude Desktop 配置。",
      extra: "",
      type: "success",
      publishDate: "2026-12-28T08:00:00.000Z",
      popup: false,
      popupVersion: 1,
      action: {
        type: "quick_use_model",
        modelId: "claude-opus-5-5",
        targetHarnesses: ["claude"],
        label: "弹窗选择 Claude 模型",
      },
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
      if (command === "plugin:event|unlisten") return null;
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
        case "get_ide_plugins_snapshot":
          return {
            editors: [],
            localGatewayHealthy: true,
            localGatewayUrl: "http://127.0.0.1:18419",
          };
        case "get_cli_tools_snapshot":
          return clone(cliSnapshot);
        case "get_growth_summary":
        case "get_growth_snapshot":
          return {
            supported: true,
            accountKey: "101",
            fetchedAtUnix: 1767000000,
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
          return clone(announcements);
        case "mark_announcements_read": {
          const merged = new Set([
            ...(state.readAnnouncementIds ?? []),
            ...(args.ids ?? []),
          ]);
          state.readAnnouncementIds = Array.from(merged);
          return clone(state);
        }
        case "list_client_models": {
          const viewApp = args.appId ?? "dsh-tako";
          const currentFilter = clientModelFilters[viewApp] ?? {
            mode: "recommended",
            enabledIds: ["gemini-4-neon", "claude-opus-5-5"],
          };
          const scoped =
            viewApp === "dsh-tako"
              ? catalogModels
              : catalogModels.filter((m) => m.primaryCapability !== "image");
          return clone({
            appId: viewApp,
            filter: currentFilter,
            recommendedIds: [
              "gemini-4-neon",
              "claude-opus-5-5",
              "claude-sonnet-5-5",
              "gpt-6.3-astra",
            ],
            totalCount: scoped.length,
            visibleCount: scoped.length,
            models: scoped,
          });
        }
        case "save_client_model_filter": {
          const targetApp = args.appId;
          clientModelFilters[targetApp] = clone(args.filter);
          state.clientModelFilters = clone(clientModelFilters);
          return clone(state);
        }
        case "restart_app": {
          const app = apps.find((a) => a.id === args.appId);
          if (app) app.running = true;
          return clone(app);
        }
        case "update_cli_tool_config": {
          const tool = cliSnapshot.tools.find((t) => t.id === args.toolId);
          if (tool && args.model) {
            tool.model = args.model;
            tool.launchCommand = `tako --${tool.binary} --model ${args.model}`;
          }
          return clone({
            toolId: args.toolId,
            message: `已将 ${tool?.name ?? args.toolId} 默认模型设为 ${args.model}`,
            snapshot: cliSnapshot,
          });
        }
        case "launch_cli_in_terminal": {
          const tool = cliSnapshot.tools.find((t) => t.id === args.toolId);
          if (tool && args.overrideModel) {
            tool.model = args.overrideModel;
          }
          return clone({
            toolId: args.toolId,
            message: `已启动 ${tool?.name ?? args.toolId}`,
            snapshot: cliSnapshot,
          });
        }
        case "save_settings":
          Object.assign(state, args.input);
          return clone(state);
        case "open_url":
          return null;
        case "check_app_updates":
          return {
            sourceUrl: `${baseOrigin}/manifest.json`,
            manifest: { schemaVersion: 1, generatedAt: "2026-12-30T00:00:00Z", apps: {} },
            updates: apps.map((a) => ({
              appId: a.id,
              installed: a.install.installed,
              installedVersion: a.install.version,
              remoteVersion: a.install.version,
              hasUpdate: false,
              platformSupported: true,
              artifact: null,
              releaseNotes: null,
              highlights: [],
              publishedAt: "2026-12-30T00:00:00Z",
              changelogUrl: null,
              compatibilityNote: null,
            })),
          };
        case "check_self_update_smart":
          return { available: false, version: null, notes: null, source: "oss" };
        case "get_extensions_summary":
          return {
            mcpCount: 5,
            skillsCount: 3,
            skillsUpdatableCount: 0,
            pluginsCount: 2,
            promptsCount: 2,
          };
        case "ensure_local_gateway":
          return true;
        case "get_running_states":
          return Object.fromEntries(apps.map((a) => [a.id, a.running]));
        case "sync_window_theme":
          return null;
        default:
          return null;
      }
    },
  };
}

console.log("Starting Page 06 (Model Square & ModelPickerModal) Playwright E2E Suite...");

const viteServer = await createServer({
  root,
  logLevel: "error",
  server: { port: 0, host: "127.0.0.1", strictPort: false },
});
await viteServer.listen();
const address = viteServer.httpServer.address();
const baseUrl = `http://127.0.0.1:${address.port}`;

const chromium = await loadChromium();
const browser = await launchBrowser(chromium);

const savedScreenshots = [];
const pageErrors = [];

try {
  const context = await browser.newContext({
    viewport: { width: 960, height: 680 },
    deviceScaleFactor: 2,
  });
  await context.addInitScript(installPage06Mock, {
    theme: "light",
    uiMode: "developer",
  });

  const page = await context.newPage();
  page.on("pageerror", (err) => {
    pageErrors.push(`pageerror: ${err.stack || err.message || String(err)}`);
  });

  await page.goto(baseUrl, { waitUntil: "networkidle" });
  await page.getByTestId("open-model-square-btn").waitFor({ state: "visible" });

  // =========================================================================
  // 1. Enter `model-square` Page Mode & Verify Pareto Scatter Bloat Is Gone
  // =========================================================================
  await page.getByTestId("open-model-square-btn").click();
  await page.getByTestId("model-square-surface").waitFor({ state: "visible" });

  assert.equal(
    await page.getByTestId("plaza-bucket-pareto").count(),
    0,
    "Heavy Pareto scatter-chart tab must be removed from ModelPickerModal",
  );
  assert.equal(
    await page.getByTestId("pareto-chart-card").count(),
    0,
    "Pareto SVG scatter chart card must not exist",
  );
  assert.equal(
    await page.getByTestId("pareto-frontier-line").count(),
    0,
    "Pareto SVG polyline must not exist",
  );

  // Clean web leaderboard external link must exist and invoke `open_url`
  const webBoardBtn = page.getByTestId("plaza-open-web-board");
  await webBoardBtn.waitFor({ state: "visible" });
  await webBoardBtn.click();
  const openUrlCalls = await page.evaluate(() =>
    window.__TAKO_TEST__.calls.filter((c) => c.command === "open_url"),
  );
  assert.ok(
    openUrlCalls.some((c) => String(c.args?.url).includes("/pricing")),
    `Expected open_url to main site /pricing, got ${JSON.stringify(openUrlCalls)}`,
  );

  // =========================================================================
  // 2. Verify Clear RMB Pricing (Default Detail + Avg Mode) & Context Window
  // =========================================================================
  const neonDetailDefault = await page.getByTestId("model-price-gemini-4-neon").innerText();
  const opusDetailDefault = await page.getByTestId("model-price-claude-opus-5-5").innerText();
  const dsDetailDefault = await page.getByTestId("model-price-deepseek-v4.1-flash").innerText();
  assert.match(neonDetailDefault, /入.*¥0\.5/s, `Gemini 4 Neon RMB input price mismatch: ${neonDetailDefault}`);
  assert.match(neonDetailDefault, /出.*¥2/s, `Gemini 4 Neon RMB output price mismatch: ${neonDetailDefault}`);
  assert.match(opusDetailDefault, /入.*¥2/s, `Claude Opus 5.5 RMB input price mismatch: ${opusDetailDefault}`);
  assert.match(dsDetailDefault, /入.*¥0\.09/s, `DeepSeek V4.1 Flash RMB input price mismatch: ${dsDetailDefault}`);

  assert.equal(await page.getByTestId("model-ctx-gemini-4-neon").innerText(), "1M");
  assert.equal(await page.getByTestId("model-ctx-claude-opus-5-5").innerText(), "1M");
  assert.equal(await page.getByTestId("model-ctx-deepseek-v4.1-flash").innerText(), "128K");

  // Toggle Avg vs Detail price mode and Internal USD vs RMB
  await page.getByTestId("plaza-price-mode-avg").click();
  const neonAvgPrice = await page.getByTestId("model-price-gemini-4-neon").innerText();
  const opusAvgPrice = await page.getByTestId("model-price-claude-opus-5-5").innerText();
  const dsAvgPrice = await page.getByTestId("model-price-deepseek-v4.1-flash").innerText();
  assert.match(neonAvgPrice, /¥0\.6/, `Gemini 4 Neon avg RMB price mismatch: ${neonAvgPrice}`);
  assert.match(opusAvgPrice, /¥3/, `Claude Opus 5.5 avg RMB price mismatch: ${opusAvgPrice}`);
  assert.match(dsAvgPrice, /¥0\.1/, `DeepSeek V4.1 Flash avg RMB price mismatch: ${dsAvgPrice}`);

  const shot1 = path.join(screenshotDir, "01-page-plaza-overview-light.png");
  await page.screenshot({ path: shot1 });
  savedScreenshots.push(shot1);
  console.log("  [PASS] Page mode Plaza Overview + RMB pricing (Detail & Avg) + context window + Pareto bloat removed");

  await page.getByTestId("plaza-currency-usd").click();
  assert.match(await page.getByTestId("model-price-gemini-4-neon").innerText(), /\$1\.8/);
  await page.getByTestId("plaza-currency-cny").click();

  // =========================================================================
  // 3. Search Box Filtering (`gemini-4-neon`, `claude-opus`, `deepseek`) & Capability Pills
  // =========================================================================
  const searchInput = page.getByTestId("model-square-search-input");

  await searchInput.fill("gemini-4-neon");
  await page.getByTestId("model-row-claude-opus-5-5").waitFor({ state: "detached" });
  await page.getByTestId("model-row-deepseek-v4.1-flash").waitFor({ state: "detached" });
  await page.getByTestId("model-row-gemini-4-neon").waitFor({ state: "visible" });
  assert.equal(await page.getByTestId("model-row-claude-opus-5-5").count(), 0);
  assert.equal(await page.getByTestId("model-row-deepseek-v4.1-flash").count(), 0);

  await searchInput.fill("claude-opus");
  await page.getByTestId("model-row-gemini-4-neon").waitFor({ state: "detached" });
  await page.getByTestId("model-row-claude-opus-5-5").waitFor({ state: "visible" });
  assert.equal(await page.getByTestId("model-row-gemini-4-neon").count(), 0);

  await searchInput.fill("deepseek");
  await page.getByTestId("model-row-claude-opus-5-5").waitFor({ state: "detached" });
  await page.getByTestId("model-row-deepseek-v4.1-flash").waitFor({ state: "visible" });
  assert.equal(await page.getByTestId("model-row-claude-opus-5-5").count(), 0);

  const shot2 = path.join(screenshotDir, "02-page-search-deepseek-light.png");
  await page.screenshot({ path: shot2 });
  savedScreenshots.push(shot2);

  await page.getByTestId("model-square-search-clear").click();
  await page.getByTestId("model-row-gemini-4-neon").waitFor({ state: "visible" });
  await page.getByTestId("model-row-claude-opus-5-5").waitFor({ state: "visible" });

  // Capability & quick filter pills
  await page.getByTestId("plaza-quick-long").click();
  await page.getByTestId("model-row-deepseek-v4.1-flash").waitFor({ state: "detached" });
  await page.getByTestId("model-row-gemini-4-neon").waitFor({ state: "visible" });
  await page.getByTestId("model-row-claude-opus-5-5").waitFor({ state: "visible" });
  assert.equal(
    await page.getByTestId("model-row-deepseek-v4.1-flash").count(),
    0,
    "128K model should be filtered out under 1M+ context quick filter",
  );
  await page.getByTestId("plaza-quick-all").click();
  await page.getByTestId("model-row-deepseek-v4.1-flash").waitFor({ state: "visible" });

  await page.getByTestId("plaza-cap-pill-vision").click();
  await page.getByTestId("model-row-deepseek-v4.1-flash").waitFor({ state: "detached" });
  await page.getByTestId("model-row-claude-opus-5-5").waitFor({ state: "visible" });
  assert.equal(
    await page.getByTestId("model-row-deepseek-v4.1-flash").count(),
    0,
    "Non-vision model should be filtered out under Vision capability pill",
  );
  await page.getByTestId("plaza-cap-clear").click();

  await page.getByTestId("plaza-quick-image").click();
  await page.getByTestId("model-row-gemini-3.8-flash-image").waitFor({ state: "visible" });
  assert.match(
    await page.getByTestId("model-price-gemini-3.8-flash-image").innerText(),
    /¥0\.04/,
  );
  await page.getByTestId("plaza-cap-tab-chat").click();
  console.log("  [PASS] Search box filtering (`gemini-4-neon`, `claude-opus`, `deepseek`) & capability filter pills");

  // =========================================================================
  // 4. Target Switcher Across Desktop Clients & CLI Tools + Applying Models
  // =========================================================================
  await page.getByTestId("plaza-bucket-desktop").click();
  await page.getByTestId("plaza-target-claude").waitFor({ state: "visible" });
  await page.getByTestId("plaza-target-codex").waitFor({ state: "visible" });
  await page.getByTestId("plaza-target-antigravity").waitFor({ state: "visible" });
  await page.getByTestId("plaza-target-workbuddy").waitFor({ state: "visible" });

  // Codex series folding check (`gpt-6.2-astra` folded behind `gpt-6.3-astra`)
  await page.getByTestId("plaza-target-codex").click();
  await page.getByTestId("model-row-gpt-6.3-astra").waitFor({ state: "visible" });
  assert.equal(await page.getByTestId("model-row-gpt-6.2-astra").count(), 0);
  await page.getByTestId("codex-older-models-toggle").click();
  await page.getByTestId("model-row-gpt-6.2-astra").waitFor({ state: "visible" });

  // Antigravity 32-slot indicator check
  await page.getByTestId("plaza-target-antigravity").click();
  assert.match(
    await page.getByTestId("desktop-selected-summary").innerText(),
    /自定义槽位 \d+\/32/,
  );

  // Select & save custom model filter for WorkBuddy
  await page.getByTestId("plaza-target-workbuddy").click();
  await page.getByTestId("model-row-deepseek-v4.1-flash").click();
  assert.equal(
    await page.getByTestId("desktop-filter-mode-custom").getAttribute("data-active"),
    "true",
  );
  const shot3 = path.join(screenshotDir, "03-page-desktop-target-light.png");
  await page.screenshot({ path: shot3 });
  savedScreenshots.push(shot3);

  await page.getByTestId("desktop-save-btn").click();
  const wbSaveCall = await page.evaluate(() =>
    window.__TAKO_TEST__.calls.find(
      (c) => c.command === "save_client_model_filter" && c.args?.appId === "workbuddy",
    ),
  );
  assert.ok(wbSaveCall, "Expected save_client_model_filter IPC call for workbuddy");
  assert.equal(wbSaveCall.args.filter.mode, "custom");
  assert.ok(wbSaveCall.args.filter.enabledIds.includes("deepseek-v4.1-flash"));

  // Switch to CLI target bucket & apply default model for Claude Code CLI
  await page.getByTestId("plaza-bucket-cli").click();
  await page.getByTestId("plaza-target-claude-cli").waitFor({ state: "visible" });
  await page.getByTestId("plaza-target-codex-cli").waitFor({ state: "visible" });
  await page.getByTestId("plaza-target-agy-cli").waitFor({ state: "visible" });

  assert.match(
    await page.getByTestId("cli-current-model-label").innerText(),
    /claude-sonnet-5-5/,
  );
  await page.getByTestId("model-row-claude-opus-5-5").click();
  await page.getByTestId("cli-pending-model-label").waitFor({ state: "visible" });
  assert.match(
    await page.getByTestId("cli-pending-model-label").innerText(),
    /claude-opus-5-5/,
  );

  const shot4 = path.join(screenshotDir, "04-page-cli-target-light.png");
  await page.screenshot({ path: shot4 });
  savedScreenshots.push(shot4);

  await page.getByTestId("cli-set-default-btn").click();
  const cliSaveCall = await page.evaluate(() =>
    window.__TAKO_TEST__.calls.find(
      (c) =>
        c.command === "update_cli_tool_config" &&
        c.args?.toolId === "claude-cli" &&
        c.args?.model === "claude-opus-5-5",
    ),
  );
  assert.ok(cliSaveCall, "Expected update_cli_tool_config IPC call for claude-cli");
  assert.match(
    await page.getByTestId("cli-current-model-label").innerText(),
    /claude-opus-5-5/,
  );
  console.log("  [PASS] Target switcher across Desktop Clients & CLI Tools + applying models");

  // =========================================================================
  // 5. Client Model Selector Entry & Modal Picker Mode (`presentation="modal"`)
  // =========================================================================
  // Return home -> open Claude client settings -> click client's model selector button
  await page.locator('button[title="返回首页"], button:has-text("首页")').first().click().catch(async () => {
    // Fallback: click brand logo button in top header bar
    await page.locator("header button").first().click();
  });
  await page.getByTestId("open-client-settings-claude").waitFor({ state: "visible" });
  await page.getByTestId("open-client-settings-claude").click();

  const clientPickerBtn = page
    .locator("button")
    .filter({ hasText: /推荐模型|已选|全部模型/ })
    .first();
  await clientPickerBtn.waitFor({ state: "visible" });
  await clientPickerBtn.click();
  await page.getByTestId("model-square-surface").waitFor({ state: "visible" });
  assert.equal(
    await page.getByTestId("plaza-target-claude").getAttribute("data-active"),
    "true",
    "Clicking Claude's model selector button should target Claude",
  );

  // Return to Claude Settings so the modal picker overlays a clean client page
  await page.locator("header button").first().click();
  await page.getByTestId("open-client-settings-claude").waitFor({ state: "visible" });
  await page.getByTestId("open-client-settings-claude").click();

  // Now trigger real Modal Picker Mode (`presentation="modal"`) via announcement quick action
  await page.getByTestId("topbar-announcements").click();
  await page.getByText("Claude Opus 5.5 现已开放客户端勾选").first().click();
  await page.getByTestId("announcement-quick-action").waitFor({ state: "visible" });
  await page.getByText("弹窗选择 Claude 模型").click();

  const modal = page.getByTestId("model-picker-modal-backdrop");
  await modal.waitFor({ state: "visible" });
  assert.equal(
    await page.getByTestId("announcement-drawer").count(),
    0,
    "AnnouncementDrawer must close automatically when announcement quick action opens ModelPickerModal",
  );
  await modal.getByTestId("model-picker-modal-title").waitFor({ state: "visible" });
  assert.match(
    await modal.getByTestId("model-picker-modal-title").innerText(),
    /为 Claude Desktop 选择模型/,
  );

  // Toggle `deepseek-v4.1-flash` inside modal picker and save filter
  await modal.getByTestId("model-row-deepseek-v4.1-flash").click();
  const shot5 = path.join(screenshotDir, "05-modal-picker-claude-light.png");
  await page.screenshot({ path: shot5 });
  savedScreenshots.push(shot5);

  await modal.getByTestId("desktop-save-btn").click();
  await modal.waitFor({ state: "hidden" });
  if (await page.getByTestId("announcement-drawer-close").isVisible()) {
    await page.getByTestId("announcement-drawer-close").click();
  }

  const claudeModalSaveCall = await page.evaluate(() =>
    window.__TAKO_TEST__.calls.find(
      (c) => c.command === "save_client_model_filter" && c.args?.appId === "claude",
    ),
  );
  assert.ok(claudeModalSaveCall, "Modal picker must save Claude model filter");
  assert.ok(claudeModalSaveCall.args.filter.enabledIds.includes("deepseek-v4.1-flash"));
  console.log("  [PASS] Client model selector button & Modal picker mode (`presentation='modal'`)");

  // =========================================================================
  // 6. Dark Theme Verification (Page Mode & Modal Mode, 0 `pageerror`)
  // =========================================================================
  await page.getByTestId("topbar-theme-toggle").click();
  await page.waitForFunction(() =>
    document.documentElement.classList.contains("dark") ||
    document.documentElement.getAttribute("data-theme") === "dark",
  );

  // Verify Modal Picker mode in Dark Theme first (over Claude Settings)
  await page.getByTestId("topbar-announcements").click();
  await page.getByText("Claude Opus 5.5 现已开放客户端勾选").first().click();
  await page.getByText("弹窗选择 Claude 模型").click();
  await modal.waitFor({ state: "visible" });
  assert.equal(
    await page.getByTestId("announcement-drawer").count(),
    0,
    "AnnouncementDrawer must close automatically in Dark Theme when announcement quick action opens ModelPickerModal",
  );
  const shot7 = path.join(screenshotDir, "07-modal-picker-claude-dark.png");
  await page.screenshot({ path: shot7 });
  savedScreenshots.push(shot7);

  await modal.getByTestId("model-picker-close-btn").click();
  await modal.waitFor({ state: "hidden" });
  if (await page.getByTestId("announcement-drawer-close").isVisible()) {
    await page.getByTestId("announcement-drawer-close").click();
  }

  // Navigate to `model-square` page mode in Dark Theme
  await page.locator("header button").first().click();
  await page.getByTestId("open-model-square-btn").waitFor({ state: "visible" });
  await page.getByTestId("open-model-square-btn").click();
  await page.getByTestId("plaza-bucket-plaza").click();
  await page.getByTestId("model-row-gemini-4-neon").waitFor({ state: "visible" });
  const shot6 = path.join(screenshotDir, "06-page-plaza-overview-dark.png");
  await page.screenshot({ path: shot6 });
  savedScreenshots.push(shot6);
  console.log("  [PASS] Light & Dark theme rendering verified with 0 pageerror");

  assert.deepEqual(
    pageErrors,
    [],
    `Expected 0 pageerror events, but captured: ${JSON.stringify(pageErrors)}`,
  );
  await context.close();
} finally {
  await browser.close();
  await viteServer.close();
}

console.log(
  `Page 06 E2E Suite PASSED (0 pageerror, ${savedScreenshots.length} screenshots saved to ${screenshotDir}).`,
);
