import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const outputDir = "/tmp/tako-growth-verify/dual-modes-ui";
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

function installDualModesMock(config) {
  const calls = [];
  window.__TAKO_TEST__ = { calls };
  const clone = (v) => JSON.parse(JSON.stringify(v));

  const baseOrigin = "https://tako.example.com";
  const loggedIn = config.loggedIn !== false;

  const account = {
    loggedIn,
    baseUrl: baseOrigin,
    maskedKey: loggedIn ? "cr_tako…9f2a" : null,
    userName: loggedIn ? "Shiroha" : null,
    keyName: loggedIn ? "takoswitch@mac-m4" : null,
    activeKeyId: loggedIn ? "key-1" : null,
    activeKeyAlias: loggedIn ? "主力" : null,
    displayLabel: loggedIn ? "Shiroha - 主力" : null,
    savedKeys: loggedIn
      ? [
          {
            id: "key-1",
            maskedKey: "cr_tako…9f2a",
            userName: "Shiroha",
            keyName: "takoswitch@mac-m4",
            alias: "主力",
            displayLabel: "Shiroha - 主力",
            active: true,
          },
        ]
      : [],
    planName: loggedIn ? "Pro" : null,
    walletRemain: loggedIn ? 24500000 : null,
    walletUsed: loggedIn ? 48200000 : null,
    walletRemainUsd: loggedIn ? 48.2 : null,
    walletUsedUsd: loggedIn ? 96.4 : null,
    quota: loggedIn
      ? {
          windowCostLimit: 20,
          windowUsed: 3.4,
          windowMinutes: 300,
          dailyCostLimit: 0,
          dailyUsed: 0,
          weeklyCostLimit: 100,
          weeklyUsed: 24.5,
        }
      : null,
    growthSupported: true,
    error: null,
  };

  const state = {
    baseUrl: baseOrigin,
    manifestUrl: `${baseOrigin}/manifest.json`,
    fallbackManifestUrl: `${baseOrigin}/manifest.json`,
    autoCheckUpdates: Boolean(config.autoCheckUpdates),
    preferChineseUi: true,
    showTrayBalance: true,
    bypassSystemProxy: true,
    telemetryEnabled: true,
    autoLaunchAtLogin: true,
    themePref: config.theme ?? "light",
    uiDensity: config.density ?? "compact",
    hideGrowthCard: Boolean(config.hideGrowthCard),
    homeEntryView: config.homeEntryView ?? "desktop",
    homeEntryOrder: config.homeEntryOrder ?? ["desktop", "cli", "ide"],
    desktopAppOrder: [],
    idePluginOrder: [],
    hiddenApps: Array.isArray(config.hiddenApps) ? config.hiddenApps : [],
    selectedIdeEditor: config.selectedIdeEditor ?? "trae-cn",
    uiMode: config.uiMode ?? "developer",
    uiModeSelected:
      config.uiModeSelected !== undefined ? config.uiModeSelected : true,
    preferredTerminal: config.preferredTerminal ?? "iterm2",
    cliWorkDir: config.cliWorkDir ?? "~/workspace",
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
      running: config.agyRunning ?? false,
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
      running: config.claudeRunning ?? false,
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
      running: config.codexRunning ?? false,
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
      mode: config.initialWorkBuddyMode ?? "official",
      mcpEnabled: true,
      hasBackup: false,
      running: false,
      chineseConfigured: true,
      install: {
        installed: config.workbuddyInstalled !== false,
        version: config.workbuddyInstalled !== false ? "2.4.1" : null,
        installPath:
          config.workbuddyInstalled !== false
            ? "/Applications/WorkBuddy.app"
            : null,
        installKind: config.workbuddyInstalled !== false ? "app" : null,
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
        installed: Boolean(config.dshTakoInstalled),
        version: config.dshTakoInstalled ? "1.2.0" : null,
        installPath: config.dshTakoInstalled ? "/Applications/DSH Tako.app" : null,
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
            supportedModes: ["tako", "official"],
            configPath: "~/Library/Application Support/Trae CN/User/settings.json",
            configSummary: "settings.json · claudeCode.environmentVariables",
            sharedWithDesktop: false,
            hasBackup: true,
            diagnostic: { ok: true, issues: [], notes: [] },
          },
          {
            id: "codex",
            name: "Codex 插件",
            installed: true,
            version: "0.42.0",
            mode: "fusion",
            supportedModes: ["fusion", "tako", "official"],
            configPath: "~/.codex/config.toml",
            configSummary: "融合 Profile · 与 Codex 桌面端共享",
            sharedWithDesktop: true,
            hasBackup: true,
            diagnostic: { ok: true, issues: [], notes: [] },
          },
          {
            id: "antigravity",
            name: "Antigravity 插件",
            installed: false,
            version: null,
            mode: "tako",
            supportedModes: ["tako", "official"],
            configPath: "~/.antigravity/config.json",
            configSummary: "统一本地网关 · 127.0.0.1:18419",
            sharedWithDesktop: true,
            hasBackup: false,
            diagnostic: { ok: true, issues: [], notes: [] },
          },
        ],
      },
      {
        id: "vscode",
        name: "VS Code",
        installed: true,
        running: true,
        cliAvailable: true,
        cliPath: "/usr/local/bin/code",
        settingsPath: "~/Library/Application Support/Code/User/settings.json",
        downloadUrl: "https://code.visualstudio.com/",
        plugins: [
          {
            id: "claude-code",
            name: "Claude Code 插件",
            installed: true,
            version: "1.2.4",
            mode: "tako",
            supportedModes: ["tako", "official"],
            configPath: "~/Library/Application Support/Code/User/settings.json",
            configSummary: "settings.json · claudeCode.environmentVariables",
            sharedWithDesktop: false,
            hasBackup: true,
            diagnostic: { ok: true, issues: [], notes: [] },
          },
          {
            id: "codex",
            name: "Codex 插件",
            installed: true,
            version: "0.42.0",
            mode: "fusion",
            supportedModes: ["fusion", "tako", "official"],
            configPath: "~/.codex/config.toml",
            configSummary: "融合 Profile · 与 Codex 桌面端共享",
            sharedWithDesktop: true,
            hasBackup: true,
            diagnostic: { ok: true, issues: [], notes: [] },
          },
          {
            id: "antigravity",
            name: "Antigravity 插件",
            installed: true,
            version: "1.9.2",
            mode: "tako",
            supportedModes: ["tako", "official"],
            configPath: "~/.antigravity/config.json",
            configSummary: "统一本地网关 · 127.0.0.1:18419",
            sharedWithDesktop: true,
            hasBackup: true,
            diagnostic: { ok: true, issues: [], notes: [] },
          },
        ],
      },
      {
        id: "cursor",
        name: "Cursor",
        installed: true,
        running: false,
        cliAvailable: true,
        cliPath: "/usr/local/bin/cursor",
        settingsPath: "~/Library/Application Support/Cursor/User/settings.json",
        downloadUrl: "https://cursor.com/",
        plugins: [
          {
            id: "claude-code",
            name: "Claude Code 插件",
            installed: false,
            version: null,
            mode: "official",
            supportedModes: ["tako", "official"],
            configPath: "~/Library/Application Support/Cursor/User/settings.json",
            configSummary: "未配置",
            sharedWithDesktop: false,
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
        plugins: [],
      },
      {
        id: "vscode-insiders",
        name: "VS Code Insiders",
        installed: false,
        running: false,
        cliAvailable: false,
        cliPath: null,
        settingsPath: "~/Library/Application Support/Code - Insiders/User/settings.json",
        downloadUrl: "https://code.visualstudio.com/insiders/",
        plugins: [],
      },
    ],
    localGatewayHealthy: true,
    localGatewayUrl: "http://127.0.0.1:18419",
  };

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
        skipPermissionsLabel: "免确认执行（--dangerously-skip-permissions）",
        launchCommand: "tako --claude --model claude-sonnet-5-5",
        secondaryLaunchCommand: null,
        secondaryLaunchLabel: null,
        installCommand: "tako install claude-code latest",
        configPreview: "$ tako --claude --model claude-sonnet-5-5",
        hasBackup: true,
        notes: ["通过 Tako CLI 快捷启动并按会话透传模型"],
      },
      {
        id: "codex-cli",
        name: "Codex CLI",
        subtitle: "OpenAI 终端编码 Agent，支持搜索、沙盒审批与多模型切换",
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
        skipPermissionsLabel: "免沙盒审批（--dangerously-bypass-approvals-and-sandbox）",
        launchCommand: "tako --codex --model gpt-6.2-sol",
        secondaryLaunchCommand: null,
        secondaryLaunchLabel: null,
        installCommand: "tako install codex latest",
        configPreview: "$ tako --codex --model gpt-6.2-sol",
        hasBackup: false,
        notes: ["通过 Tako CLI 独立安装于 ~/.tako/tools/codex"],
      },
      {
        id: "agy-cli",
        name: "Antigravity CLI",
        subtitle: "Google Antigravity 命令行 Agent，主力推荐搭配 Gemini 4",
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
        skipPermissionsLabel: "免确认执行（--dangerously-skip-permissions）",
        launchCommand: "tako --agy --model gemini-4-neon",
        secondaryLaunchCommand: null,
        secondaryLaunchLabel: null,
        installCommand: "tako update agy",
        configPreview: "$ tako --agy --model gemini-4-neon",
        hasBackup: false,
        notes: ["通过 Tako 托管渠道一键更新"],
      },
      {
        id: "traex",
        name: "TraeX CLI",
        subtitle: "字节 TRAE 命令行 Agent，支持独立融合 Profile 与全托管",
        binary: "traex",
        takoClientId: null,
        managedByTakoCli: false,
        canOneClickInstall: false,
        installSource: "system",
        installed: true,
        binaryPath: "/usr/local/bin/traex",
        version: "0.213.1",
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
        installCommand: "curl -fsSL https://lf-cdn.trae.com.cn/obj/trae-com-cn/traecli/install.sh | bash",
        configPreview:
          '# ~/.trae/tako.traecli.toml (独立 Profile)\nmodel = "gemini-4-neon"\nmodel_provider = "tako"\nmodel_reasoning_effort = "high"',
        hasBackup: true,
        notes: ["保留原有 ~/.trae/traecli.toml 官方配置"],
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
        notes: ["支持浏览器 Pi Web 界面"],
      },
      {
        id: "grok-cli",
        name: "Grok Build CLI",
        subtitle: "xAI Grok Build 终端编码工具，适合高速探索与代码构建",
        binary: "grok",
        takoClientId: "grok",
        managedByTakoCli: true,
        canOneClickInstall: true,
        installSource: "tako-cli",
        installed: true,
        binaryPath: "~/.tako/tools/grok/bin",
        version: "0.9.1",
        mode: "tako",
        supportedModes: ["tako", "official"],
        configPath: "~/.tako/config.json",
        model: "grok-4.6",
        effort: "high",
        skipPermissions: false,
        supportsEffort: false,
        supportsSkipPermissions: true,
        skipPermissionsLabel: "自动批准操作（--always-approve）",
        launchCommand: "tako --grok --model grok-4.6",
        secondaryLaunchCommand: null,
        secondaryLaunchLabel: null,
        installCommand: "tako install grok latest",
        configPreview: "$ tako --grok --model grok-4.6",
        hasBackup: false,
        notes: ["通过 Tako CLI 自动映射模型"],
      },
    ],
    terminals: [
      {
        id: "iterm2",
        name: "iTerm2",
        subtitle: "macOS 专业终端 · AppleScript 新标签拉起",
        installed: true,
        launchMethod: "osascript",
      },
      {
        id: "warp",
        name: "Warp",
        subtitle: "现代 GPU 终端 · URI / 窗口拉起",
        installed: true,
        launchMethod: "open",
      },
      {
        id: "terminal",
        name: "macOS 终端",
        subtitle: "系统内置 Terminal.app",
        installed: true,
        launchMethod: "osascript",
      },
      {
        id: "ghostty",
        name: "Ghostty",
        subtitle: "未检测到安装",
        installed: false,
        launchMethod: "open",
      },
    ],
    recommendedTerminalId: "iterm2",
    defaultWorkDir: "~/workspace",
    localGatewayHealthy: true,
    localGatewayUrl: "http://127.0.0.1:18419",
  };

  const growthSummary = {
    supported: true,
    accountKey: "101",
    fetchedAtUnix: 1764565200,
    stale: false,
    usage: {
      days: 7,
      todayConsumeUsd: 1.42,
      daily: [{ date: "2026-12-01", consumeUsd: 1.42, requests: 28 }],
      summary: { totalConsumeUsd: 8.65, requests: 194 },
      topModels: [{ model: "gemini-4-neon", consumeUsd: 6.1, requests: 148 }],
    },
    referral: {
      code: "TAKO2026",
      signUpPath: "/register",
      inviterBound: true,
      program: {
        enabled: true,
        rebateRate: 0.1,
        newUserBonusUsd: 5,
        monthlyCapUsd: 200,
      },
      stats: {
        inviteeTotal: 4,
        currentMonthRebateQuota: 6200000,
        currentMonthRebateUsd: 12.4,
        totalRebateQuota: 14000000,
        totalRebateUsd: 28.0,
      },
      invites: [],
    },
    error: null,
  };

  let callbackId = 0;
  const callbacks = new Map();
  const eventListeners = new Map();
  const pendingInstalls = new Map();
  const emitMockEvent = (eventName, payload) => {
    const ids = eventListeners.get(eventName) ?? [];
    for (const id of ids) {
      const cb = callbacks.get(id);
      if (cb) cb({ event: eventName, id, payload });
    }
  };
  const completeMockInstall = (appId) => {
    const app = apps.find((a) => a.id === appId);
    if (app) {
      app.install.installed = true;
      if (app.id === "antigravity") app.install.version = "1.10.0";
      if (app.id === "claude") app.install.version = "0.10.0";
    }
    return clone({
      appId,
      installedVersion: app?.install.version ?? null,
      message: "安装更新完成",
      snapshot: app,
    });
  };
  window.__TAKO_TEST__.emitEvent = emitMockEvent;
  window.__TAKO_TEST__.resolveInstall = (appId) => {
    const pending = pendingInstalls.get(appId);
    if (!pending) return false;
    pendingInstalls.delete(appId);
    emitMockEvent("install-progress", {
      appId,
      stage: "done",
      percent: 100,
      message: "安装更新完成",
    });
    pending.resolve(completeMockInstall(appId));
    return true;
  };
  window.__TAKO_TEST__.rejectInstall = (appId, message = "安装失败") => {
    const pending = pendingInstalls.get(appId);
    if (!pending) return false;
    pendingInstalls.delete(appId);
    emitMockEvent("install-progress", {
      appId,
      stage: "error",
      percent: 0,
      message,
    });
    pending.reject(message);
    return true;
  };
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
        case "get_ide_plugins_snapshot":
          return clone(ideSnapshot);
        case "get_cli_tools_snapshot":
          return clone(cliSnapshot);
        case "set_cli_tool_mode": {
          const tool = cliSnapshot.tools.find((t) => t.id === args.toolId);
          if (tool) {
            tool.mode = args.mode;
            if (tool.id === "traex") {
              tool.launchCommand =
                args.mode === "fusion" ? "traex -p tako" : "traex";
              tool.configPath =
                args.mode === "fusion"
                  ? "~/.trae/tako.traecli.toml"
                  : "~/.trae/traecli.toml";
            }
          }
          return clone({
            toolId: args.toolId,
            message: `${tool?.name ?? args.toolId} 已切至 ${args.mode} 模式`,
            snapshot: cliSnapshot,
          });
        }
        case "update_cli_tool_config": {
          const tool = cliSnapshot.tools.find((t) => t.id === args.toolId);
          if (tool) {
            if (args.model) tool.model = args.model;
            if (args.effort) tool.effort = args.effort;
          }
          return clone({
            toolId: args.toolId,
            message: `已更新 ${tool?.name ?? args.toolId} 模型配置`,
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
            message: `${tool?.name ?? args.toolId} 已安装完成`,
            snapshot: cliSnapshot,
          });
        }
        case "install_or_update_tako_cli":
        case "sync_tako_cli_auth":
          return clone({
            toolId: null,
            message: "Tako CLI 已就绪",
            snapshot: cliSnapshot,
          });
        case "list_client_models":
          return clone({
            appId: args.appId ?? "dsh-tako",
            filter: {
              mode: "recommended",
              enabledIds: ["gemini-4-neon", "gemini-4-carbon", "claude-sonnet-5-5"],
            },
            recommendedIds: [
              "gemini-4-neon",
              "gemini-4-carbon",
              "claude-sonnet-5-5",
              "gpt-6.2-sol",
            ],
            totalCount: 7,
            visibleCount: 7,
            models: [
              {
                id: "claude-fable-5-2",
                displayName: "Claude Fable 5.2",
                family: "Anthropic",
                vendorName: "Anthropic",
                description: "旗舰级深度推理与长文档架构模型，AIHOT 榜首。",
                recommended: true,
                visible: true,
                isFree: false,
                quotaType: 0,
                inputUsdPerM: 6.0,
                cacheUsdPerM: 0.6,
                outputUsdPerM: 28.0,
                realizedUsdPerM: 8.4,
                standardLoadUsdPerM: 9.6,
                requestUsd: null,
                officialMultiplier: 0.9,
                promoEndsOn: null,
                isDynamicPricing: false,
                cacheHitRate: 0.78,
                contextWindow: 1000000,
                effortLevels: ["medium", "high", "max"],
                capabilities: ["chat", "reason", "vision", "code"],
                tags: ["旗舰", "编程"],
                avgTps: 76,
                avgLatencyMs: 2400,
                successRate: 99.5,
                aihotRank: 1,
                aihotScore: 78.3,
                aihotUrl: "https://aihot.news/leaderboard/claude-fable-5-2",
                channels: [{ name: "Claude 1P", ratio: 0.9, standardLoadUsdPerM: 9.6 }],
              },
              {
                id: "gemini-4-neon",
                displayName: "Gemini 4 Neon",
                family: "Google",
                vendorName: "Google",
                description: "主力全能模型，响应快且成本低，90% 场景首选。",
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
                promoEndsOn: "2026-12-31",
                isDynamicPricing: false,
                cacheHitRate: 0.72,
                contextWindow: 1000000,
                effortLevels: ["low", "medium", "high"],
                capabilities: ["chat", "reason", "vision", "code"],
                tags: ["推荐", "编程"],
                avgTps: 182,
                avgLatencyMs: 1400,
                successRate: 99.6,
                aihotRank: 2,
                aihotScore: 77.3,
                aihotUrl: "https://aihot.news/leaderboard/gemini-4-neon",
                channels: [{ name: "Gemini Pro", ratio: 0.7, standardLoadUsdPerM: 2.1 }],
              },
              {
                id: "gemini-4-carbon",
                displayName: "Gemini 4 Carbon",
                family: "Google",
                vendorName: "Google",
                description: "Gemini 4 系列长上下文高阶推理模型，2M 窗口。",
                recommended: true,
                visible: true,
                isFree: false,
                quotaType: 0,
                inputUsdPerM: 2.0,
                cacheUsdPerM: 0.3,
                outputUsdPerM: 8.0,
                realizedUsdPerM: 2.4,
                standardLoadUsdPerM: 2.8,
                requestUsd: null,
                officialMultiplier: 0.06,
                promoEndsOn: null,
                isDynamicPricing: false,
                cacheHitRate: 0.76,
                contextWindow: 2000000,
                effortLevels: ["low", "medium", "high"],
                capabilities: ["chat", "reason", "vision", "code"],
                tags: ["推荐", "编程"],
                avgTps: 165,
                avgLatencyMs: 1700,
                successRate: 99.7,
                aihotRank: 3,
                aihotScore: 76.6,
                aihotUrl: "https://aihot.news/leaderboard/gemini-4-carbon",
                channels: [{ name: "Gemini Pro", ratio: 0.06, standardLoadUsdPerM: 2.8 }],
              },
              {
                id: "gemini-4-hydrogen",
                displayName: "Gemini 4 Hydrogen",
                family: "Google",
                vendorName: "Google",
                description: "轻量高速 Gemini 4 模型，日常高频问答与脚本首选。",
                recommended: true,
                visible: true,
                isFree: false,
                quotaType: 0,
                inputUsdPerM: 0.6,
                cacheUsdPerM: 0.12,
                outputUsdPerM: 2.4,
                realizedUsdPerM: 0.85,
                standardLoadUsdPerM: 1.0,
                requestUsd: null,
                officialMultiplier: 0.55,
                promoEndsOn: null,
                isDynamicPricing: false,
                cacheHitRate: 0.74,
                contextWindow: 1000000,
                effortLevels: ["low", "medium"],
                capabilities: ["chat", "reason", "vision", "code"],
                tags: ["推荐", "快速"],
                avgTps: 215,
                avgLatencyMs: 950,
                successRate: 99.8,
                aihotRank: 7,
                aihotScore: 73.1,
                aihotUrl: "https://aihot.news/leaderboard/gemini-4-hydrogen",
                channels: [{ name: "Gemini Pro", ratio: 0.55, standardLoadUsdPerM: 1.0 }],
              },
              {
                id: "claude-sonnet-5-5",
                displayName: "Claude Sonnet 5.5",
                family: "Anthropic",
                vendorName: "Anthropic",
                description: "复杂架构与代码精修主力模型。",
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
                cacheHitRate: 0.81,
                contextWindow: 1000000,
                effortLevels: ["medium", "high"],
                capabilities: ["chat", "reason", "vision", "code"],
                tags: ["编程"],
                avgTps: 94,
                avgLatencyMs: 2100,
                successRate: 99.4,
                aihotRank: 11,
                aihotScore: 71.7,
                aihotUrl: "https://aihot.news/leaderboard/claude-sonnet-5-5",
                channels: [{ name: "Claude 1P", ratio: 0.85, standardLoadUsdPerM: 5.0 }],
              },
              {
                id: "gpt-6.2-sol",
                displayName: "GPT-6.2 Sol",
                family: "OpenAI",
                vendorName: "OpenAI",
                description: "深度科研推导与数学验证模型。",
                recommended: true,
                visible: true,
                isFree: false,
                quotaType: 0,
                inputUsdPerM: 2.5,
                cacheUsdPerM: 0.6,
                outputUsdPerM: 10.0,
                realizedUsdPerM: 3.1,
                standardLoadUsdPerM: 3.8,
                requestUsd: null,
                officialMultiplier: 0.9,
                promoEndsOn: null,
                isDynamicPricing: false,
                cacheHitRate: 0.64,
                contextWindow: 400000,
                effortLevels: ["low", "medium", "high"],
                capabilities: ["chat", "reason", "code"],
                tags: ["科研"],
                avgTps: 112,
                avgLatencyMs: 1900,
                successRate: 99.5,
                aihotRank: 8,
                aihotScore: 72.8,
                aihotUrl: "https://aihot.news/leaderboard/gpt-6-2-sol",
                channels: [{ name: "OpenAI Direct", ratio: 0.9, standardLoadUsdPerM: 3.8 }],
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
                inputUsdPerM: 0.28,
                cacheUsdPerM: 0.05,
                outputUsdPerM: 0.42,
                realizedUsdPerM: 0.19,
                standardLoadUsdPerM: 0.25,
                requestUsd: null,
                officialMultiplier: 0.5,
                promoEndsOn: null,
                isDynamicPricing: false,
                cacheHitRate: 0.78,
                contextWindow: 128000,
                effortLevels: [],
                capabilities: ["chat", "code"],
                tags: ["省钱"],
                avgTps: 165,
                avgLatencyMs: 900,
                successRate: 99.7,
                aihotRank: 18,
                aihotScore: 67.4,
                aihotUrl: "https://aihot.news/leaderboard/deepseek-v4-1-flash",
                channels: [{ name: "DeepSeek CN", ratio: 0.5, standardLoadUsdPerM: 0.25 }],
              },
            ],
          });
        case "launch_cli_in_terminal": {
          const tool = cliSnapshot.tools.find((t) => t.id === args.toolId);
          if (tool && args.overrideModel) {
            tool.model = args.overrideModel;
            tool.launchCommand = `tako --${tool.binary} --model ${args.overrideModel}`;
          }
          const term = cliSnapshot.terminals.find(
            (t) => t.id === (args.terminalId || state.preferredTerminal),
          );
          return clone({
            toolId: args.toolId,
            message: `已在 ${term?.name ?? "终端"} 启动 ${tool?.launchCommand ?? args.toolId}`,
            snapshot: cliSnapshot,
          });
        }
        case "set_app_mode": {
          const app = apps.find((a) => a.id === args.appId);
          if (app) app.mode = args.mode;
          return clone(app);
        }
        case "antigravity_recovery_start":
          return config.agyRecoveryStart ?? null;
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
        case "ensure_local_gateway":
          return true;
        case "get_running_states":
          return Object.fromEntries(apps.map((a) => [a.id, a.running]));
        case "sync_window_theme":
          return null;
        case "get_edgeone_status":
          return {
            nodeAvailable: true,
            nodeVersion: "v20.11.0",
            cliInstalled: true,
            cliVersion: "1.4.0",
            authenticated: true,
            accountName: "Shiroha",
            accountId: "acc-1",
            workspaceId: "ws-1",
            workspaceName: "default",
            plan: "Free",
            workspaceStatus: "active",
            workspaces: [],
            error: null,
          };
        case "list_edgeone_sites":
          return [
            {
              id: "site-1",
              projectName: "portfolio",
              projectId: "pages-demo-1",
              url: "https://portfolio.edgeone.app",
              consoleUrl: "https://console.cloud.tencent.com/edgeone/pages",
              environment: "production",
              area: "global",
              source: "manual",
              workspaceId: "ws-1",
              workspaceName: "makers-workspace",
              localSourcePath: "/Users/demo/.tako/switch/edgeone/samples/portfolio",
              localSourceExists: true,
              pinned: false,
              note: null,
              deployedAt: Date.now() - 4 * 24 * 3600 * 1000,
              deployCount: 2,
              history: [
                {
                  id: "dep-1",
                  url: "https://portfolio.edgeone.app",
                  environment: "production",
                  area: "global",
                  source: "manual",
                  deployedAt: Date.now() - 4 * 24 * 3600 * 1000,
                  durationMs: 3200,
                },
              ],
            },
          ];
        case "get_extensions_summary":
          return {
            mcpCount: 5,
            skillsCount: 4,
            skillsUpdatableCount: 1,
            pluginsCount: 2,
            promptsCount: 3,
          };
        case "save_settings":
          Object.assign(state, args.input);
          return clone(state);
        case "get_growth_summary":
        case "get_growth_snapshot":
          return clone(growthSummary);
        case "check_app_updates": {
          const hasUpd = Boolean(config.mockAppUpdates);
          return clone({
            sourceUrl: "https://tako.example.com/manifest.json",
            manifest: { schemaVersion: 1, generatedAt: "2026-12-01T00:00:00Z", apps: {} },
            updates: apps.map((a) => ({
              appId: a.id,
              installed: a.install.installed,
              installedVersion: a.install.version,
              remoteVersion:
                hasUpd && (a.id === "antigravity" || a.id === "claude")
                  ? a.id === "antigravity"
                    ? "1.10.0"
                    : "0.10.0"
                  : a.install.version,
              hasUpdate:
                hasUpd &&
                a.install.installed &&
                (a.id === "antigravity" || a.id === "claude"),
              platformSupported: true,
              artifact:
                a.id === "antigravity"
                  ? {
                      url: "https://dl.lven.asia/apps/antigravity/Antigravity.zip",
                      size: 215731561,
                      installType: "zip",
                    }
                  : null,
              releaseNotes:
                a.id === "antigravity"
                  ? "Google Antigravity 1.10.0 维护更新，提升桌面端启动速度与稳定性。"
                  : a.id === "claude"
                    ? "Claude Desktop 0.10.0，内置最新 Claude Code CLI。"
                    : null,
              highlights:
                a.id === "antigravity"
                  ? [
                      "优化长对话滚动与代码面板渲染帧率",
                      "修复 macOS 休眠唤醒后的网关重连偶发延迟",
                    ]
                  : a.id === "claude"
                    ? ["升级内嵌 Claude Code CLI 运行时", "修复本地 MCP 工具重连问题"]
                    : [],
              publishedAt: "2026-12-01T00:00:00Z",
              changelogUrl:
                a.id === "claude"
                  ? "https://github.com/anthropics/claude-code/releases"
                  : null,
              compatibilityNote:
                a.id === "antigravity"
                  ? "已通过 Tako 网关接入、模型映射与简体中文汉化兼容验收。"
                  : null,
            })),
          });
        }
        case "check_self_update_smart":
          return config.mockSelfUpdate
            ? {
                available: true,
                version: "2.3.19",
                notes: "- 简洁模式新增更新入口\n- 修复窄窗布局与图标显示",
                source: "oss",
              }
            : { available: false, version: null, notes: null, source: "oss" };
        case "install_self_update":
          return null;
        case "install_or_upgrade_app": {
          if (config.deferredInstalls) {
            return new Promise((resolve, reject) => {
              pendingInstalls.set(args.appId, { resolve, reject });
              emitMockEvent("install-progress", {
                appId: args.appId,
                stage: "downloading",
                percent: args.appId === "antigravity" ? 32 : 48,
                message: `正在下载 ${args.appId}...`,
              });
            });
          }
          return completeMockInstall(args.appId);
        }
        case "cancel_app_install": {
          const pending = pendingInstalls.get(args.appId);
          if (pending) {
            pendingInstalls.delete(args.appId);
            emitMockEvent("install-progress", {
              appId: args.appId,
              stage: "cancelled",
              percent: 0,
              message: "已取消下载",
            });
            pending.reject("已取消下载");
          }
          return null;
        }
        case "open_url":
        case "track_growth_share":
          return null;
        default:
          return null;
      }
    },
  };
}

const server = await createServer({
  root,
  server: { host: "127.0.0.1", port: 0, strictPort: false },
});

let browser;
async function runBrowserCases() {
  await server.listen();
  const address = server.httpServer.address();
  const port = typeof address === "object" && address ? address.port : 1420;
  const url = `http://127.0.0.1:${port}/`;

  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  async function openPage(mockConfig, viewport = { width: 920, height: 740 }) {
    const context = await browser.newContext({
      viewport,
      deviceScaleFactor: 2,
    });
    const page = await context.newPage();
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    await page.addInitScript(installDualModesMock, mockConfig);
    await page.goto(url, { waitUntil: "networkidle" });
    return { context, page, pageErrors };
  }

  for (const started of [null, 1700000000000]) {
    const { context, page, pageErrors } = await openPage({
      uiMode: "simple", uiModeSelected: true, theme: "light",
      initialAgyMode: "tako", agyRunning: true, agyRecoveryStart: started,
    });
    const launch = page.getByTestId("simple-launch-gemini");
    await page.getByTestId("simple-close-antigravity").waitFor({ state: "visible" });
    await launch.click();
    const appActions = () => page.evaluate(() => window.__TAKO_TEST__.calls.filter(
      ({ command }) => ["launch_app", "restart_app", "close_app", "set_app_mode"].includes(command),
    ));
    if (started !== null) {
      const confirm = page.getByRole("button", { name: "检查并重启" });
      await confirm.waitFor({ state: "visible" });
      await page.getByRole("button", { name: "取消", exact: true }).click();
      await confirm.waitFor({ state: "hidden" });
      assert.deepEqual(await appActions(), []);
      await launch.click();
      await confirm.click();
    }
    await page.waitForFunction(() => window.__TAKO_TEST__.calls.some(({ command }) => command === "launch_app"));
    const actions = await appActions();
    assert.equal(actions.length, 1);
    assert.equal(actions[0].args.appId, "antigravity");
    assert.equal(actions[0].args.recoverAgySince ?? null, started);
    assert.deepEqual(pageErrors, []);
    await context.close();
  }
  console.log("PASS: Simple Mode Antigravity focus, cancellation and confirmed recovery");

  // Running Codex (ChatGPT) must be directly activatable in both Simple and Developer
  // modes without closing it first, while Claude Desktop keeps its existing close-only behavior.
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "simple",
      uiModeSelected: true,
      theme: "light",
      initialCodexMode: "tako",
      codexRunning: true,
      claudeRunning: true,
    });
    const activateCodex = page.getByTestId("simple-launch-gpt");
    await activateCodex.waitFor({ state: "visible" });
    await page.getByTestId("simple-close-codex").waitFor({ state: "visible" });
    // Claude Desktop running card must keep its existing close-only behavior.
    await page.getByTestId("simple-close-claude").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("simple-launch-claude").count(), 0);
    await activateCodex.click();
    await page.waitForFunction(() =>
      window.__TAKO_TEST__.calls.some(
        ({ command, args }) => command === "launch_app" && args?.appId === "codex",
      ),
    );
    const actions = await page.evaluate(() =>
      window.__TAKO_TEST__.calls.filter(({ command }) =>
        ["launch_app", "restart_app", "close_app", "set_app_mode"].includes(command),
      ),
    );
    assert.equal(actions.length, 1);
    assert.equal(actions[0].command, "launch_app");
    assert.equal(actions[0].args.appId, "codex");
    assert.deepEqual(pageErrors, []);
    await context.close();
  }
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "developer",
      uiModeSelected: true,
      theme: "light",
      initialCodexMode: "fusion",
      codexRunning: true,
      claudeRunning: true,
    });
    const activateCodex = page.getByTestId("overview-activate-codex");
    await activateCodex.waitFor({ state: "visible" });
    await page.getByTestId("overview-action-codex").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("overview-activate-claude").count(), 0);
    await activateCodex.click();
    await page.waitForFunction(() =>
      window.__TAKO_TEST__.calls.some(
        ({ command, args }) => command === "launch_app" && args?.appId === "codex",
      ),
    );
    const actions = await page.evaluate(() =>
      window.__TAKO_TEST__.calls.filter(({ command }) =>
        ["launch_app", "restart_app", "close_app", "set_app_mode"].includes(command),
      ),
    );
    assert.equal(actions.length, 1);
    assert.equal(actions[0].command, "launch_app");
    assert.equal(actions[0].args.appId, "codex");
    assert.deepEqual(pageErrors, []);
    await context.close();
  }
  console.log("PASS: Running Codex direct window activation in Simple and Developer modes");
  if (process.argv.includes("--agy-recovery-only")) return;

  // 1. First-run Mode Onboarding Modal (Light & Dark)
  {
    const { context, page, pageErrors } = await openPage({
      uiModeSelected: false,
      uiMode: "developer",
      theme: "light",
    });
    const modal = page.getByTestId("mode-onboarding-modal");
    await modal.waitFor({ state: "visible" });
    assert.ok(
      await page.getByText(/本机已检测到 TraeX CLI.*Trae CN IDE/).isVisible(),
      "Onboarding modal should surface detected TraeX CLI and Trae CN IDE",
    );
    await page.screenshot({ path: path.join(outputDir, "01-onboarding-light.png") });

    // Pick Simple Mode from modal
    await page.getByTestId("onboard-pick-simple").click();
    await modal.waitFor({ state: "hidden" });
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });

    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      calls.some(
        (c) =>
          c.command === "save_settings" &&
          c.args?.input?.uiMode === "simple" &&
          c.args?.input?.uiModeSelected === true,
      ),
      "Choosing Simple Mode should persist uiMode=simple and uiModeSelected=true",
    );
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 2. Onboarding Modal (Dark)
  {
    const { context, page, pageErrors } = await openPage({
      uiModeSelected: false,
      uiMode: "developer",
      theme: "dark",
    });
    await page.getByTestId("mode-onboarding-modal").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "02-onboarding-dark.png") });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 3. Simple Mode (Light + WorkBuddy + auto-configure launches + guide modal)
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "simple",
      uiModeSelected: true,
      theme: "light",
      workbuddyInstalled: true,
      dshTakoInstalled: true,
      initialAgyMode: "official",
      initialWorkBuddyMode: "official",
      initialCodexMode: "official",
    });
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-overview-panel").getAttribute("data-layout"),
      "list",
      "Simple Mode should render Developer-inspired vertical client list layout",
    );
    await page.getByTestId("simple-client-list").waitFor({ state: "visible" });
    await page.getByTestId("simple-hero-gemini").waitFor({ state: "visible" });
    await page.getByTestId("simple-workbuddy-bar").waitFor({ state: "visible" });
    await page.getByTestId("simple-client-card-dsh-tako").waitFor({ state: "visible" });
    await page.getByTestId("simple-client-card-dsh-tako").getByText("DeepSeek", { exact: true }).waitFor({ state: "visible" });
    await page.getByTestId("simple-secondary-claude").waitFor({ state: "visible" });
    await page.getByTestId("simple-tertiary-gpt").waitFor({ state: "visible" });
    await page.getByTestId("simple-mcp-card").waitFor({ state: "visible" });
    await page.getByTestId("simple-mcp-toggle").waitFor({ state: "visible" });
    await page.getByTestId("simple-open-mcp-btn").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("simple-bottom-row").count(), 0, "Simple Mode should not clutter with Chinese/WebPage utility cards");
    assert.equal(await page.getByTestId("overview-webpage-card").count(), 0, "Simple Mode should not render WebPage card");
    assert.equal(await page.getByTestId("ext-hub-home-section").count(), 0, "Simple Mode should not render Extensions Hub card");
    await page.getByTestId("simple-growth-strip").waitFor({ state: "visible" });
    const growthStripText = await page.getByTestId("simple-growth-strip").innerText();
    assert.ok(growthStripText.includes("永久返利") && growthStripText.includes("5%"), `Simple growth strip should mention 5% permanent rebate, got: ${growthStripText}`);
    assert.ok(!growthStripText.includes("本月返利"), `Simple growth strip should omit 本月返利, got: ${growthStripText}`);
    assert.ok(growthStripText.includes("查看详情") && !growthStripText.includes("查看海报"), `Simple growth strip should use 查看详情 instead of 查看海报, got: ${growthStripText}`);
    await page.screenshot({ path: path.join(outputDir, "03-simple-light-wb.png") });

    // Open model guide modal & assert backdrop spans full viewport (no transform trap!)
    await page.getByTestId("simple-open-guide").click();
    await page.getByText("怎么选 · 费用说明").waitFor({ state: "visible" });
    await page.waitForTimeout(260);
    const guideBackdropRect = await page.evaluate(() => {
      const el = document.querySelector('[data-testid="simple-guide-modal"]');
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return {
        top: Math.round(r.top),
        left: Math.round(r.left),
        width: Math.round(r.width),
        height: Math.round(r.height),
        vw: window.innerWidth,
        vh: window.innerHeight,
      };
    });
    assert.ok(guideBackdropRect, "simple-guide-modal backdrop must exist");
    assert.equal(guideBackdropRect.top, 0, "guide modal backdrop must start at viewport top=0");
    assert.equal(guideBackdropRect.width, guideBackdropRect.vw, "guide modal backdrop must cover full viewport width");
    assert.equal(guideBackdropRect.height, guideBackdropRect.vh, "guide modal backdrop must cover full viewport height");
    await page.screenshot({ path: path.join(outputDir, "04-simple-guide-modal.png") });
    await page.keyboard.press("Escape");

    // Assert topbar mode switcher sits on the left beside Tako Switch and does NOT shift horizontally when toggling Simple <-> Developer
    const topbarPos = await page.evaluate(() => {
      const header = document.querySelector("header")?.getBoundingClientRect();
      const brand = document.querySelector('[data-testid="topbar-brand-title"]')?.getBoundingClientRect();
      const mode = document.querySelector('[data-testid="topbar-mode-switcher"]')?.getBoundingClientRect();
      const recharge = document.querySelector('[data-testid="topbar-recharge"]')?.getBoundingClientRect();
      return header && brand && mode && recharge
        ? {
            brandLeft: Math.round(brand.left),
            modeX: Math.round(mode.x),
            gapFromBrand: Math.round(mode.left - brand.right),
            centerGap: Math.round(recharge.left - mode.right),
            rightEdgeRatio: mode.right / header.width,
          }
        : null;
    });
    assert.ok(
      topbarPos &&
        topbarPos.brandLeft <= 64 &&
        topbarPos.gapFromBrand >= 4 &&
        topbarPos.centerGap >= 40 &&
        topbarPos.rightEdgeRatio < 0.5,
      `topbar-mode-switcher must sit flush-left beside Tako Switch while Recharge+ stay right-aligned, got ${JSON.stringify(topbarPos)}`,
    );
    const switcherSimpleX = topbarPos.modeX;
    await page.getByTestId("topbar-mode-developer").click();
    await page.waitForTimeout(100);
    const switcherDevX = await page.evaluate(() => {
      const r = document.querySelector('[data-testid="topbar-mode-switcher"]')?.getBoundingClientRect();
      return r ? Math.round(r.x) : -1;
    });
    assert.equal(
      switcherSimpleX,
      switcherDevX,
      `topbar-mode-switcher must NOT shift horizontally between Simple (${switcherSimpleX}) and Developer (${switcherDevX})`,
    );
    await page.getByTestId("topbar-mode-simple").click();
    await page.waitForTimeout(100);

    // Launch Gemini (official -> auto switches to tako -> launches antigravity)
    await page.getByTestId("simple-launch-gemini").click();
    await page.getByTestId("simple-close-antigravity").waitFor({ state: "visible" });

    // Close running Antigravity directly from Simple Mode
    await page.getByTestId("simple-close-antigravity").click();
    await page.getByTestId("simple-launch-gemini").waitFor({ state: "visible" });

    // Launch WorkBuddy (official -> auto switches to tako -> launches workbuddy)
    await page.getByTestId("simple-workbuddy-bar").getByRole("button").click();
    await page.waitForTimeout(120);

    // Launch GPT via Codex (official -> auto switches to tako -> launches codex)
    await page.getByTestId("simple-launch-gpt").click();
    await page.waitForTimeout(120);

    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      calls.some((c) => c.command === "set_app_mode" && c.args.appId === "antigravity" && c.args.mode === "tako"),
      "Simple Gemini launch should auto-switch Antigravity to tako mode",
    );
    assert.ok(
      calls.some((c) => c.command === "launch_app" && c.args.appId === "antigravity"),
      "Simple Gemini launch should invoke launch_app(antigravity)",
    );
    assert.ok(
      calls.some((c) => c.command === "close_app" && c.args.appId === "antigravity"),
      "Simple Mode close button should invoke close_app(antigravity)",
    );
    assert.ok(
      calls.some((c) => c.command === "set_app_mode" && c.args.appId === "workbuddy" && c.args.mode === "tako"),
      "Simple WorkBuddy click should auto-switch WorkBuddy to tako mode",
    );
    assert.ok(
      calls.some((c) => c.command === "launch_app" && c.args.appId === "workbuddy"),
      "Simple WorkBuddy click should invoke launch_app(workbuddy)",
    );
    assert.ok(
      calls.some((c) => c.command === "set_app_mode" && c.args.appId === "codex" && c.args.mode === "tako"),
      "Simple GPT click should auto-switch Codex to tako mode",
    );
    assert.ok(
      calls.some((c) => c.command === "launch_app" && c.args.appId === "codex"),
      "Simple GPT click should invoke launch_app(codex)",
    );

    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 4a. Simple Mode Light (no WorkBuddy installed -> hides WorkBuddy completely, keeps 4-row launcher list)
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "simple",
      uiModeSelected: true,
      theme: "light",
      workbuddyInstalled: false,
    });
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-overview-panel").getAttribute("data-layout"),
      "list",
      "Simple Mode should render vertical client list layout when WorkBuddy is absent",
    );
    await page.getByTestId("simple-client-list").waitFor({ state: "visible" });
    await page.getByTestId("simple-hero-gemini").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-workbuddy-bar").count(),
      0,
      "Uninstalled WorkBuddy must not be shown in Simple Mode",
    );
    await page.getByTestId("simple-client-card-dsh-tako").waitFor({ state: "visible" });
    await page.getByTestId("simple-client-card-dsh-tako").getByText("DeepSeek", { exact: true }).waitFor({ state: "visible" });
    await page.getByTestId("simple-secondary-claude").waitFor({ state: "visible" });
    await page.getByTestId("simple-tertiary-gpt").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "05a-simple-light-nowb.png") });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 4b. Simple Mode Dark (no WorkBuddy installed)
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "simple",
      uiModeSelected: true,
      theme: "dark",
      workbuddyInstalled: false,
    });
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-overview-panel").getAttribute("data-layout"),
      "list",
    );
    assert.equal(await page.getByTestId("simple-workbuddy-bar").count(), 0);
    await page.getByTestId("simple-client-card-dsh-tako").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "05-simple-dark-nowb.png") });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 4c. Simple Mode Dark & Light (WorkBuddy installed, default 820x650, zero scroll + list pixel alignment check)
  for (const theme of ["dark", "light"]) {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme,
        workbuddyInstalled: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("simple-client-list").waitFor({ state: "visible" });
    const geom = await page.evaluate(() => {
      const m = document.querySelector("main");
      const r = (sel) => document.querySelector(sel)?.getBoundingClientRect() ?? null;
      const list = r('[data-testid="simple-client-list"]');
      const mcp = r('[data-testid="simple-mcp-card"]');
      const growth = r('[data-testid="simple-growth-strip"]');
      const agy = r('[data-testid="simple-hero-gemini"]');
      const wb = r('[data-testid="simple-workbuddy-bar"]');
      const dsh = r('[data-testid="simple-client-card-dsh-tako"]');
      const claude = r('[data-testid="simple-secondary-claude"]');
      const codex = r('[data-testid="simple-tertiary-gpt"]');
      return {
        mainScroll: m ? m.scrollHeight - m.clientHeight : -1,
        listWidth: list ? Math.round(list.width) : 0,
        outerLeftDeltaMcp: list && mcp ? Math.abs(list.left - mcp.left) : 99,
        outerRightDeltaMcp: list && mcp ? Math.abs(list.right - mcp.right) : 99,
        outerLeftDeltaGrowth: list && growth ? Math.abs(list.left - growth.left) : 99,
        outerRightDeltaGrowth: list && growth ? Math.abs(list.right - growth.right) : 99,
        rowLeftAligned:
          agy && wb && dsh && claude && codex
            ? Math.max(
                Math.abs(agy.left - wb.left),
                Math.abs(wb.left - dsh.left),
                Math.abs(dsh.left - claude.left),
                Math.abs(claude.left - codex.left),
              )
            : 99,
        rowRightAligned:
          agy && wb && dsh && claude && codex
            ? Math.max(
                Math.abs(agy.right - wb.right),
                Math.abs(wb.right - dsh.right),
                Math.abs(dsh.right - claude.right),
                Math.abs(claude.right - codex.right),
              )
            : 99,
        verticalOrderOk: Boolean(
          agy &&
            wb &&
            dsh &&
            claude &&
            codex &&
            agy.bottom <= wb.top &&
            wb.bottom <= dsh.top &&
            dsh.bottom <= claude.top &&
            claude.bottom <= codex.top,
        ),
        listToMcpGap: list && mcp ? Math.round(mcp.top - list.bottom) : 999,
        mcpToGrowthGap: mcp && growth ? Math.round(growth.top - mcp.bottom) : 999,
      };
    });
    assert.ok(
      geom.mainScroll >= 0 && geom.mainScroll <= 2,
      `Simple Mode ${theme} 820x650 must fit without vertical scroll (got ${JSON.stringify(geom)})`,
    );
    assert.ok(
      geom.outerLeftDeltaMcp <= 1 && geom.outerRightDeltaMcp <= 1,
      `MCP strip outer edges misaligned with client list: ${JSON.stringify(geom)}`,
    );
    assert.ok(
      geom.outerLeftDeltaGrowth <= 1 && geom.outerRightDeltaGrowth <= 1,
      `Growth strip outer edges misaligned with client list: ${JSON.stringify(geom)}`,
    );
    assert.ok(
      geom.rowLeftAligned <= 1 && geom.rowRightAligned <= 1 && geom.verticalOrderOk,
      `Client list vertical rows misaligned: ${JSON.stringify(geom)}`,
    );
    assert.ok(
      geom.listToMcpGap >= 8 && geom.listToMcpGap <= 24 && geom.mcpToGrowthGap >= 8 && geom.mcpToGrowthGap <= 24,
      `List->MCP->Growth gaps should stay compact: ${JSON.stringify(geom)}`,
    );
    await page.screenshot({
      path: path.join(outputDir, theme === "dark" ? "03b-simple-dark-wb-820.png" : "03c-simple-light-wb-820.png"),
    });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 5. Developer Mode (No "全部" tab, Default Desktop, CLI Tako Engine + Detail Model Picker, Full-Page Model Square, IDE)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "light",
        selectedIdeEditor: "trae-cn",
      },
      { width: 960, height: 780 },
    );

    await page.getByTestId("topbar-mode-switcher").waitFor({ state: "visible" });
    await page.getByTestId("home-entry-view-switcher").waitFor({ state: "visible" });

    // Confirm "全部" tab is gone and Desktop tab is active by default
    assert.equal(await page.getByTestId("home-entry-view-all").count(), 0);
    assert.equal(
      await page.getByTestId("home-entry-view-desktop").getAttribute("data-active"),
      "true",
    );
    await page.getByTestId("overview-desktop-section").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("overview-cli-section").count(), 0);
    assert.equal(await page.getByTestId("overview-ide-section").count(), 0);
    await page.screenshot({ path: path.join(outputDir, "06-dev-light-desktop.png") });

    // Switch to 终端 CLI tab
    await page.getByTestId("home-entry-view-cli").click();
    await page.getByTestId("overview-cli-section").waitFor({ state: "visible" });
    await page.getByTestId("tako-cli-engine-banner").waitFor({ state: "visible" });
    await page.getByTestId("overview-cli-claude-cli").waitFor({ state: "visible" });
    await page.getByTestId("overview-cli-codex-cli").waitFor({ state: "visible" });
    await page.getByTestId("overview-cli-agy-cli").waitFor({ state: "visible" });
    await page.getByTestId("overview-cli-traex").waitFor({ state: "visible" });
    await page.getByTestId("overview-cli-pi-cli").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "07-dev-light-cli-tab.png") });

    // Test one-click install for Pi CLI via Tako CLI
    await page.getByTestId("cli-install-pi-cli").click();
    await page.getByTestId("cli-launch-pi-cli").waitFor({ state: "visible" });

    // Click into Claude Code CLI full-page detail & inline visual model picker (NO drawer!)
    await page.getByTestId("cli-config-claude-cli").click();
    await page.getByTestId("cli-detail-panel-claude-cli").waitFor({ state: "visible" });
    await page.getByTestId("cli-detail-model-picker").waitFor({ state: "visible" });
    await page.getByTestId("cli-model-card-gemini-4-neon").waitFor({ state: "visible" });
    await page.getByTestId("cli-model-card-gemini-4-neon").click();
    await page.waitForTimeout(120);
    await page.screenshot({ path: path.join(outputDir, "08-dev-cli-detail-models.png") });

    // Verify IPC calls for CLI install & model update
    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      calls.some((c) => c.command === "install_or_update_cli_tool" && c.args.toolId === "pi-cli"),
      "Pi CLI install button should invoke install_or_update_cli_tool",
    );
    assert.ok(
      calls.some(
        (c) =>
          c.command === "update_cli_tool_config" &&
          c.args.toolId === "claude-cli" &&
          c.args.model === "gemini-4-neon",
      ),
      "Clicking model card in CLI detail should update CLI model",
    );

    // Go back home and check IDE tab
    await page.keyboard.press("Escape");
    await page.getByTestId("home-entry-view-ide").click();
    await page.getByTestId("overview-ide-editor-tabs").waitFor({ state: "visible" });
    await page.getByTestId("overview-ide-models-claude-code").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "09-dev-light-ide-tab.png") });

    // Open full-page Model Square and test Plaza + CLI tabs
    await page.getByTestId("open-model-square-btn").click();
    await page.getByTestId("model-square-surface").waitFor({ state: "visible" });
    await page.getByTestId("plaza-bucket-plaza").waitFor({ state: "visible" });
    await page.getByTestId("plaza-bucket-desktop").waitFor({ state: "visible" });
    await page.getByTestId("plaza-bucket-cli").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "10-model-square-plaza.png") });

    await page.getByTestId("plaza-bucket-cli").click();
    await page.getByTestId("plaza-target-claude-cli").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "11-model-square-cli.png") });

    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 6. Developer Mode Dark (CLI Tab + Full-Page Model Square)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "dark",
        homeEntryView: "cli",
      },
      { width: 960, height: 780 },
    );
    await page.getByTestId("overview-cli-section").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "12-dev-dark-cli.png") });
    await page.getByTestId("open-model-square-btn").click();
    await page.getByTestId("model-square-surface").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "13-dev-dark-model-square.png") });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  async function assertCleanLayoutAndIcons(page, label) {
    const report = await page.evaluate(() => {
      const vw = window.innerWidth;
      const docOverflow = document.documentElement.scrollWidth - vw;

      // 1. Check all visible images loaded cleanly
      const brokenImgs = [];
      for (const img of document.querySelectorAll("img")) {
        const r = img.getBoundingClientRect();
        if (r.width === 0 && r.height === 0) continue;
        if (!img.complete || img.naturalWidth === 0) {
          brokenImgs.push(img.alt || img.src);
        }
      }

      // 2. Check all visible SVGs have non-zero size
      const zeroSvgs = [];
      for (const svg of document.querySelectorAll("svg")) {
        const style = window.getComputedStyle(svg);
        if (style.display === "none" || style.visibility === "hidden") continue;
        const r = svg.getBoundingClientRect();
        if (r.width < 4 || r.height < 4) {
          zeroSvgs.push(svg.getAttribute("aria-label") || svg.outerHTML.slice(0, 60));
        }
      }

      // 3. Check TopHeaderBar brand title not clipped & no overlap with mode switcher / right actions
      const header = document.querySelector("header");
      const headerOverflow = header ? header.scrollWidth - header.clientWidth : 0;
      const brand = document.querySelector("[data-testid=\"topbar-brand-title\"]");
      const brandClipped = brand ? brand.scrollWidth > brand.clientWidth + 1 : false;
      const modeSeg = document.querySelector("[data-testid=\"topbar-mode-switcher\"]");
      const recharge = document.querySelector("[data-testid=\"topbar-recharge\"]");
      let headerOverlap = false;
      if (brand && modeSeg) {
        if (brand.getBoundingClientRect().right > modeSeg.getBoundingClientRect().left + 1) {
          headerOverlap = true;
        }
      }
      if (modeSeg && recharge) {
        if (modeSeg.getBoundingClientRect().right > recharge.getBoundingClientRect().left + 1) {
          headerOverlap = true;
        }
      }

      // 4. Check footer statusbar fits viewport
      const footer = document.querySelector("footer.tako-statusbar");
      const footerOverflow = footer ? footer.scrollWidth - footer.clientWidth : 0;

      // 5. Check CLI rows have zero horizontal overflow and zero left/right overlap
      const cliIssues = [];
      for (const row of document.querySelectorAll("[data-testid^=\"overview-cli-\"]")) {
        if (row.getAttribute("data-testid") === "overview-cli-section") continue;
        if (row.scrollWidth > row.clientWidth + 1) {
          cliIssues.push(`${row.getAttribute("data-testid")}: scrollOverflow=${row.scrollWidth - row.clientWidth}`);
        }
        const left = row.children[0];
        const right = row.children[1];
        if (left && right) {
          const lr = left.getBoundingClientRect();
          const rr = right.getBoundingClientRect();
          // Only check horizontal overlap when they are on the same horizontal row
          if (Math.abs(lr.top - rr.top) < 20 && lr.right > rr.left + 1) {
            cliIssues.push(`${row.getAttribute("data-testid")}: overlap=${(lr.right - rr.left).toFixed(1)}px`);
          }
          if (rr.right > vw + 1) {
            cliIssues.push(`${row.getAttribute("data-testid")}: rightOutOfViewport=${(rr.right - vw).toFixed(1)}px`);
          }
        }
      }

      // 6. Check all client rows in OverviewPanel do not overflow right edge
      const rowIssues = [];
      for (const row of document.querySelectorAll(".tako-client-row")) {
        const rr = row.getBoundingClientRect();
        if (row.scrollWidth > row.clientWidth + 2 || rr.right > vw + 1) {
          rowIssues.push(`clientRow overflow scroll=${row.scrollWidth - row.clientWidth} right=${(rr.right - vw).toFixed(1)}`);
        }
      }

      // 7. Check CLI terminal corner badges use centered SVG with zero clipping
      const badgeIssues = [];
      for (const badge of document.querySelectorAll("[data-cli-terminal-badge]")) {
        const br = badge.getBoundingClientRect();
        const svg = badge.querySelector("svg");
        if (!svg) {
          badgeIssues.push("badge missing vector svg");
          continue;
        }
        const sr = svg.getBoundingClientRect();
        if (
          sr.top < br.top - 0.5 ||
          sr.bottom > br.bottom + 0.5 ||
          sr.left < br.left - 0.5 ||
          sr.right > br.right + 0.5
        ) {
          badgeIssues.push(
            `badge svg clipped: badge=(${br.left.toFixed(1)},${br.top.toFixed(1)},${br.width.toFixed(1)}x${br.height.toFixed(1)}) svg=(${sr.left.toFixed(1)},${sr.top.toFixed(1)},${sr.width.toFixed(1)}x${sr.height.toFixed(1)})`,
          );
        }
        const dy = Math.abs((sr.top + sr.bottom) / 2 - (br.top + br.bottom) / 2);
        const dx = Math.abs((sr.left + sr.right) / 2 - (br.left + br.right) / 2);
        if (dy > 1 || dx > 1) {
          badgeIssues.push(`badge svg off-center dx=${dx.toFixed(2)} dy=${dy.toFixed(2)}`);
        }
      }

      return {
        vw,
        docOverflow,
        brokenImgs,
        zeroSvgs,
        headerOverflow,
        brandClipped,
        headerOverlap,
        footerOverflow,
        cliIssues,
        rowIssues,
        badgeIssues,
      };
    });

    assert.ok(report.docOverflow <= 1, `[${label}] docOverflow=${report.docOverflow}`);
    assert.deepEqual(report.brokenImgs, [], `[${label}] broken images`);
    assert.deepEqual(report.zeroSvgs, [], `[${label}] zero-size SVGs`);
    assert.ok(report.headerOverflow <= 1, `[${label}] headerOverflow=${report.headerOverflow}`);
    assert.equal(report.brandClipped, false, `[${label}] Tako Switch brand title clipped!`);
    assert.equal(report.headerOverlap, false, `[${label}] TopHeaderBar elements overlap!`);
    assert.ok(report.footerOverflow <= 1, `[${label}] footerOverflow=${report.footerOverflow}`);
    assert.deepEqual(report.cliIssues, [], `[${label}] CLI row layout issues`);
    assert.deepEqual(report.rowIssues, [], `[${label}] Client row overflow issues`);
    assert.deepEqual(report.badgeIssues, [], `[${label}] CLI terminal corner badge issues`);
  }

  // 7. Default Tauri Window (820x650): Simple Mode with Self-Update + Client Updates
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme: "light",
        workbuddyInstalled: true,
        mockSelfUpdate: true,
        mockAppUpdates: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    await page.getByTestId("simple-check-updates-btn").waitFor({ state: "visible" });
    await page.getByTestId("simple-check-updates-btn").click();
    await page.getByTestId("simple-self-update-banner").waitFor({ state: "visible" });
    await page.getByTestId("simple-install-self-update").waitFor({ state: "visible" });
    await page.getByTestId("simple-upgrade-antigravity").waitFor({ state: "visible" });
    await page.getByTestId("simple-upgrade-claude").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "820-simple-updates");
    await page.screenshot({ path: path.join(outputDir, "14-simple-820-updates.png") });

    // Trigger per-app update from Simple Mode -> must open Update Preview Modal first!
    await page.getByTestId("simple-upgrade-antigravity").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "visible" });
    await page.getByText("优化长对话滚动与代码面板渲染帧率").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "25-update-preview-client-820.png") });
    const callsBeforeConfirm = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      !callsBeforeConfirm.some((c) => c.command === "install_or_upgrade_app"),
      "Clicking update must preview changelog BEFORE invoking install_or_upgrade_app",
    );

    // Confirm client update inside preview modal
    await page.getByTestId("update-preview-confirm").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "hidden" });
    await page.waitForTimeout(120);

    // Trigger self-update from banner -> must open Self-Update Preview Modal first!
    await page.getByTestId("simple-install-self-update").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "visible" });
    await page.getByText("简洁模式新增更新入口").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "26-update-preview-self-820.png") });
    await page.getByTestId("update-preview-confirm").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "hidden" });
    await page.waitForTimeout(120);

    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      calls.some((c) => c.command === "check_self_update_smart"),
      "Simple check updates should call check_self_update_smart",
    );
    assert.ok(
      calls.some((c) => c.command === "install_or_upgrade_app" && c.args.appId === "antigravity"),
      "Confirming client update preview should call install_or_upgrade_app(antigravity)",
    );
    assert.ok(
      calls.some((c) => c.command === "install_self_update"),
      "Confirming self-update preview should call install_self_update",
    );
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 8. Default Tauri Window (820x650): Developer Mode Desktop / CLI / IDE (with updates visible)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "light",
        selectedIdeEditor: "trae-cn",
        mockAppUpdates: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("overview-desktop-section").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "820-dev-desktop");
    await page.screenshot({ path: path.join(outputDir, "15-dev-820-desktop.png") });

    await page.getByTestId("home-entry-view-cli").click();
    await page.getByTestId("overview-cli-section").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "820-dev-cli");
    await page.screenshot({ path: path.join(outputDir, "16-dev-820-cli.png") });

    await page.getByTestId("home-entry-view-ide").click();
    await page.getByTestId("overview-ide-section").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "820-dev-ide");
    await page.screenshot({ path: path.join(outputDir, "17-dev-820-ide.png") });

    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 9. Minimum Tauri Window (720x560): Simple + Developer Desktop / CLI / IDE
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme: "light",
        workbuddyInstalled: true,
        mockSelfUpdate: true,
        mockAppUpdates: true,
      },
      { width: 720, height: 560 },
    );
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    await page.getByTestId("simple-check-updates-btn").click();
    await page.getByTestId("simple-self-update-banner").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "720-simple");
    await page.screenshot({ path: path.join(outputDir, "18-simple-720.png") });

    // Switch to Developer mode at 720x560
    await page.getByTestId("topbar-mode-developer").click();
    await page.getByTestId("overview-desktop-section").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "720-dev-desktop");
    await page.screenshot({ path: path.join(outputDir, "19-dev-720-desktop.png") });

    await page.getByTestId("home-entry-view-cli").click();
    await page.getByTestId("overview-cli-section").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "720-dev-cli");
    await page.screenshot({ path: path.join(outputDir, "20-dev-720-cli.png") });

    await page.getByTestId("home-entry-view-ide").click();
    await page.getByTestId("overview-ide-section").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "720-dev-ide");
    await page.screenshot({ path: path.join(outputDir, "21-dev-720-ide.png") });

    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 10. Default Tauri Window (820x650): Redesigned Model Square (Plaza Expanded / Desktop / CLI)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "light",
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("open-model-square-btn").click();
    await page.getByTestId("model-square-surface").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "820-model-square-plaza");

    // Expand first model row accordion detail & verify scroll container is properly height-bounded and scrollable
    await page.getByRole("button", { name: "展开详情" }).first().click();
    await page.getByText("价格明细").waitFor({ state: "visible" });
    const scrollCheck = await page.evaluate(() => {
      const surface = document.querySelector('[data-testid="model-square-surface"]');
      const list = document.querySelector('[data-testid="model-square-scroll-list"]');
      if (!surface || !list) return null;
      const sr = surface.getBoundingClientRect();
      const lr = list.getBoundingClientRect();
      const before = list.scrollTop;
      list.scrollTop = 120;
      const after = list.scrollTop;
      list.scrollTop = 0;
      return {
        vh: window.innerHeight,
        surfaceBottom: Math.round(sr.bottom),
        listBottom: Math.round(lr.bottom),
        clientHeight: list.clientHeight,
        scrollHeight: list.scrollHeight,
        before,
        after,
      };
    });
    assert.ok(scrollCheck, "model-square-scroll-list must exist");
    assert.ok(
      scrollCheck.surfaceBottom <= scrollCheck.vh + 1 &&
        scrollCheck.listBottom <= scrollCheck.vh + 1,
      `Model Square container must stay within viewport height (got ${JSON.stringify(scrollCheck)})`,
    );
    assert.ok(
      scrollCheck.scrollHeight > scrollCheck.clientHeight && scrollCheck.after > scrollCheck.before,
      `Model Square list must actually scroll when overflowing (got ${JSON.stringify(scrollCheck)})`,
    );
    await page.screenshot({ path: path.join(outputDir, "22-model-square-plaza-expanded-820.png") });

    // Switch to Desktop target (Claude)
    await page.getByTestId("plaza-bucket-desktop").click();
    await page.getByTestId("plaza-target-claude").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "820-model-square-desktop");
    await page.screenshot({ path: path.join(outputDir, "23-model-square-desktop-820.png") });

    // Switch to CLI target and verify Grok chip is fully visible inside viewport
    await page.getByTestId("plaza-bucket-cli").click();
    const grokChip = page.getByTestId("plaza-target-grok-cli");
    await grokChip.waitFor({ state: "visible" });
    const grokBox = await grokChip.boundingBox();
    assert.ok(grokBox && grokBox.x + grokBox.width <= 820, "Grok CLI chip must not clip outside 820px viewport");
    await assertCleanLayoutAndIcons(page, "820-model-square-cli");
    await page.screenshot({ path: path.join(outputDir, "24-model-square-cli-820.png") });

    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 11. Simple Mode Model Square (820x650): Curated Default Models Only + Switch Back to Developer Mode
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme: "light",
        workbuddyInstalled: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("simple-open-model-square").click();
    await page.getByTestId("model-square-surface").waitFor({ state: "visible" });
    await page.getByTestId("plaza-simple-mode-banner").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("plaza-bucket-cli").count(),
      0,
      "Simple Mode Model Square should hide CLI bucket",
    );
    await page.getByText("Gemini 4 Neon").waitFor({ state: "visible" });
    await page.getByText("Claude Sonnet 5.5").waitFor({ state: "visible" });
    await page.getByText("GPT-6.2 Sol").waitFor({ state: "visible" });
    assert.ok(
      (await page.getByText("DeepSeek V4.1 Flash").count()) >= 1,
      "Simple Mode Model Square should include cost-effective mainstay models like DeepSeek",
    );
    await assertCleanLayoutAndIcons(page, "820-simple-model-square");
    await page.screenshot({ path: path.join(outputDir, "27-model-square-simple-820.png") });

    // Check Desktop target in Simple Mode: Antigravity shows Gemini 4 (incl. Carbon) + Claude 5.5 duo (no GPT/3.8 Flash), WorkBuddy shows all 3 families
    await page.getByTestId("plaza-bucket-desktop").click();
    await page.getByTestId("plaza-target-antigravity").click();
    await page.getByText("Gemini 4 Neon").waitFor({ state: "visible" });
    await page.getByText("Gemini 4 Carbon").waitFor({ state: "visible" });
    await page.getByText("Claude Sonnet 5.5").waitFor({ state: "visible" });
    assert.equal(
      await page.getByText("GPT-6.2 Sol").count(),
      0,
      "Simple Mode Antigravity should only show Gemini 4 + Claude 5.5 default models (no GPT)",
    );
    assert.equal(
      await page.getByText("Gemini 3.8 Flash").count(),
      0,
      "Simple Mode Antigravity must not recommend Gemini 3.8 Flash",
    );
    await page.getByTestId("plaza-target-workbuddy").click();
    await page.getByText("Gemini 4 Neon").waitFor({ state: "visible" });
    await page.getByText("Gemini 4 Carbon").waitFor({ state: "visible" });
    await page.getByText("Claude Sonnet 5.5").waitFor({ state: "visible" });
    await page.getByText("GPT-6.2 Sol").waitFor({ state: "visible" });
    assert.ok(
      (await page.getByText("DeepSeek V4.1 Flash").count()) >= 1,
      "Simple Mode WorkBuddy roster intentionally includes cost-effective DeepSeek mainstay",
    );

    // Switch back to Developer Mode directly from banner -> full catalog & CLI bucket restore immediately
    await page.getByTestId("plaza-switch-to-dev-btn").click();
    await page.getByTestId("plaza-bucket-cli").waitFor({ state: "visible" });
    await page.getByText("DeepSeek V4.1 Flash").waitFor({ state: "visible" });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 12. Pareto Frontier Ranking Board (820x650 Light + Dark + Simple Mode Direct Entry)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme: "light",
        workbuddyInstalled: true,
      },
      { width: 820, height: 650 },
    );

    // Open guide modal in Simple Mode -> jump straight to Pareto ranking board
    await page.getByTestId("simple-open-guide").click();
    await page.getByTestId("simple-guide-open-pareto").click();
    await page.getByTestId("pareto-board-view").waitFor({ state: "visible" });
    await page.getByTestId("pareto-picks-strip").waitFor({ state: "visible" });
    await page.getByTestId("pareto-pick-flagship").waitFor({ state: "visible" });
    await page.getByTestId("pareto-pick-sweetspot").waitFor({ state: "visible" });
    await page.getByTestId("pareto-pick-budget").waitFor({ state: "visible" });
    await page.getByTestId("pareto-chart-card").waitFor({ state: "visible" });
    await page.getByTestId("pareto-frontier-line").waitFor({ state: "visible" });
    await page.getByTestId("pareto-ranking-table").waitFor({ state: "visible" });

    // Verify full catalog is plotted on Pareto board even in Simple Mode (7 ranked models, 4 frontier)
    const totalRows = await page.locator('[data-testid^="pareto-row-"]').count();
    assert.equal(totalRows, 7, `Pareto board should plot all 7 ranked models (got ${totalRows})`);

    // Filter to frontier-only -> exactly 4 frontier models remain
    await page.getByTestId("pareto-scope-frontier").click();
    const frontierRows = await page.locator('[data-testid^="pareto-row-"]').count();
    assert.equal(frontierRows, 4, `Pareto frontier-only filter should show 4 frontier models (got ${frontierRows})`);
    await page.getByTestId("pareto-scope-all").click();

    // Verify Pareto board scroll container scrolls cleanly
    const paretoScroll = await page.evaluate(() => {
      const el = document.querySelector('[data-testid="pareto-scroll-container"]');
      if (!el) return null;
      const before = el.scrollTop;
      el.scrollTop = 180;
      const after = el.scrollTop;
      el.scrollTop = 0;
      return {
        clientHeight: el.clientHeight,
        scrollHeight: el.scrollHeight,
        before,
        after,
      };
    });
    assert.ok(
      paretoScroll && paretoScroll.scrollHeight > paretoScroll.clientHeight && paretoScroll.after > paretoScroll.before,
      `Pareto board container must scroll cleanly (got ${JSON.stringify(paretoScroll)})`,
    );

    await assertCleanLayoutAndIcons(page, "820-pareto-board-light");
    await page.screenshot({ path: path.join(outputDir, "28-pareto-board-light-820.png") });

    // Switch back to Plaza list -> verify #rank chips & Pareto quick filter work
    await page.getByTestId("plaza-bucket-plaza").click();
    await page.getByTestId("model-rank-chip-gemini-4-neon").waitFor({ state: "visible" });
    await page.getByTestId("plaza-quick-pareto").click();
    await page.getByText("Gemini 4 Neon").waitFor({ state: "visible" });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 13. Pareto Board Dark Theme (820x650)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "dark",
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("open-model-square-btn").click();
    await page.getByTestId("plaza-bucket-pareto").click();
    await page.getByTestId("pareto-board-view").waitFor({ state: "visible" });
    await page.getByTestId("pareto-row-claude-fable-5-2").click();
    await assertCleanLayoutAndIcons(page, "820-pareto-board-dark");
    await page.screenshot({ path: path.join(outputDir, "29-pareto-board-dark-820.png") });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 14. WebPagePanel Site "..." More Menu Portal Unclipped Check (820x650)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "light",
        workbuddyInstalled: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("open-webpage").click();
    const siteRow = page.getByTestId("webpage-site-row-portfolio");
    await siteRow.waitFor({ state: "visible" });
    await page.getByRole("button", { name: "portfolio 更多操作" }).click();
    const menu = page.getByRole("menu");
    await menu.waitFor({ state: "visible" });

    const menuGeom = await page.evaluate(() => {
      const m = document.querySelector('[role="menu"]');
      const row = document.querySelector('[data-testid="webpage-site-row-portfolio"]');
      if (!m || !row) return null;
      const mr = m.getBoundingClientRect();
      const rr = row.getBoundingClientRect();
      const items = Array.from(m.querySelectorAll('[role="menuitem"], [role="menuitemradio"]'));
      return {
        isPortaledToBody: m.parentElement === document.body,
        menuTop: Math.round(mr.top),
        menuBottom: Math.round(mr.bottom),
        menuHeight: Math.round(mr.height),
        rowBottom: Math.round(rr.bottom),
        vh: window.innerHeight,
        itemCount: items.length,
      };
    });
    assert.ok(menuGeom, "WebPage site more menu must exist");
    assert.equal(menuGeom.isPortaledToBody, true, "ExtMoreDropdown must render via portal in document.body");
    assert.ok(
      menuGeom.menuHeight >= 150 && menuGeom.menuTop >= 0 && menuGeom.menuBottom <= menuGeom.vh,
      `WebPage site more menu must be fully visible and unclipped inside viewport (got ${JSON.stringify(menuGeom)})`,
    );
    await page.screenshot({ path: path.join(outputDir, "30-webpage-more-menu-unclipped-820.png") });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 15. Concurrent Multi-App Downloads & Independent Per-App Cancel (Developer + Simple Mode)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "light",
        autoCheckUpdates: true,
        mockAppUpdates: true,
        deferredInstalls: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("overview-desktop-section").waitFor({ state: "visible" });
    await page.getByTestId("overview-upgrade-antigravity").waitFor({ state: "visible" });
    await page.getByTestId("overview-upgrade-claude").waitFor({ state: "visible" });

    // Start Antigravity update (remains downloading)
    await page.getByTestId("overview-upgrade-antigravity").click();
    await page.getByTestId("update-preview-confirm").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "hidden" });
    await page.getByText("32%").waitFor({ state: "visible" });

    // Claude update button MUST remain enabled while Antigravity is downloading!
    const claudeBtnDisabled = await page.getByTestId("overview-upgrade-claude").isDisabled();
    assert.equal(
      claudeBtnDisabled,
      false,
      "Claude upgrade button must remain enabled while Antigravity is downloading",
    );

    // Start Claude update concurrently
    await page.getByTestId("overview-upgrade-claude").click();
    await page.getByTestId("update-preview-confirm").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "hidden" });
    await page.getByText("48%").waitFor({ state: "visible" });

    // Both progress bars/percentages must be visible at the same time
    await page.getByText("正在下载 antigravity...").waitFor({ state: "visible" });
    await page.getByText("正在下载 claude...").waitFor({ state: "visible" });

    // Cancel Antigravity only; Claude must stay at 48%
    await page.getByTestId("overview-cancel-antigravity").click();
    await page.getByText("已取消下载").waitFor({ state: "visible" });
    await page.getByText("48%").waitFor({ state: "visible" });

    // Wait for cancelled progress strip to clear (500ms timer in App.tsx)
    await page.waitForTimeout(600);

    // Switch to Simple Mode while Claude is still downloading -> Claude stays at 48% and Antigravity can start concurrently!
    await page.getByTestId("topbar-mode-simple").click();
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    await page.getByText("48%").waitFor({ state: "visible" });
    await page.getByTestId("simple-upgrade-antigravity").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-upgrade-antigravity").isDisabled(),
      false,
      "Simple Mode Antigravity upgrade button must remain enabled while Claude is downloading",
    );
    await page.getByTestId("simple-upgrade-antigravity").click();
    await page.getByTestId("update-preview-confirm").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "hidden" });
    await page.getByText("32%").waitFor({ state: "visible" });
    await page.getByText("48%").waitFor({ state: "visible" });

    // Complete both concurrent downloads
    assert.equal(
      await page.evaluate(() => window.__TAKO_TEST__.resolveInstall("claude")),
      true,
      "Claude deferred install should resolve",
    );
    await page.getByText("Claude Desktop 安装更新完成").waitFor({ state: "visible" });
    assert.equal(
      await page.evaluate(() => window.__TAKO_TEST__.resolveInstall("antigravity")),
      true,
      "Antigravity deferred install should resolve",
    );
    await page.getByText("Antigravity 安装更新完成").waitFor({ state: "visible" });

    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.equal(
      calls.filter((c) => c.command === "install_or_upgrade_app" && c.args.appId === "antigravity").length,
      2,
    );
    assert.equal(
      calls.filter((c) => c.command === "install_or_upgrade_app" && c.args.appId === "claude").length,
      1,
    );
    assert.ok(
      calls.some((c) => c.command === "cancel_app_install" && c.args.appId === "antigravity"),
      "Per-app cancel should invoke cancel_app_install(antigravity)",
    );
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 16. Simple Mode: one-click update all installed clients, preview first, then sequential installs
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme: "light",
        workbuddyInstalled: true,
        mockAppUpdates: true,
        deferredInstalls: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-update-all-clients").count(),
      0,
      "Update-all stays hidden until a client update is detected",
    );
    await page.getByTestId("simple-check-updates-btn").click();
    const updateAll = page.getByTestId("simple-update-all-clients");
    await updateAll.waitFor({ state: "visible" });
    assert.equal(await updateAll.innerText(), "一键更新所有客户端");
    await page.screenshot({ path: path.join(outputDir, "27-simple-update-all.png") });

    await updateAll.click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("update-preview-modal").getAttribute("data-preview-kind"),
      "batch",
    );
    await page.getByTestId("update-preview-batch-antigravity").waitFor({ state: "visible" });
    await page.getByTestId("update-preview-batch-claude").waitFor({ state: "visible" });
    const callsBeforeConfirm = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      !callsBeforeConfirm.some((c) => c.command === "install_or_upgrade_app"),
      "Update-all must preview before invoking install_or_upgrade_app",
    );
    assert.ok(
      !callsBeforeConfirm.some((c) => c.command === "install_self_update"),
      "Update-all must not restart Tako Switch via install_self_update",
    );

    await page.getByTestId("update-preview-confirm").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "hidden" });
    await page.getByText("32%").waitFor({ state: "visible" });
    assert.equal(await updateAll.isDisabled(), true, "Update-all stays disabled while installing");
    assert.match(await updateAll.innerText(), /更新中/);

    assert.equal(
      await page.evaluate(() => window.__TAKO_TEST__.resolveInstall("antigravity")),
      true,
    );
    await page.getByText("48%").waitFor({ state: "visible" });
    assert.equal(
      await page.evaluate(() => window.__TAKO_TEST__.rejectInstall("claude", "磁盘空间不足")),
      true,
    );
    await page.getByText("1 个已更新，1 个失败：Claude Desktop").waitFor({ state: "visible" });

    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    const installed = calls
      .filter((c) => c.command === "install_or_upgrade_app")
      .map((c) => c.args.appId);
    assert.deepEqual(installed, ["antigravity", "claude"]);
    assert.ok(
      !calls.some((c) => c.command === "install_self_update"),
      "Successful batch must still not call install_self_update",
    );
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 17. Simple Mode: update-all reports a single success summary, not per-app toasts
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme: "light",
        mockAppUpdates: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    await page.getByTestId("simple-check-updates-btn").click();
    await page.getByTestId("simple-update-all-clients").click();
    await page.getByTestId("update-preview-confirm").click();
    await page.getByText("2 个客户端已更新完成").waitFor({ state: "visible" });
    assert.equal(
      await page.getByText("Antigravity 安装更新完成", { exact: true }).count(),
      0,
    );
    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.deepEqual(
      calls.filter((c) => c.command === "install_or_upgrade_app").map((c) => c.args.appId),
      ["antigravity", "claude"],
    );
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 18. Customer-reported regression: hidden clients must stay hidden in Simple Mode
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "developer",
      uiModeSelected: true,
      theme: "light",
      workbuddyInstalled: true,
    });

    // Hide WorkBuddy via General Settings (same flow a user takes);
    // hide Claude too so we can verify its tier shortcut is blocked.
    await page.getByTestId("topbar-general-settings").click();
    await page.getByTestId("settings-visible-tools-card").waitFor({ state: "visible" });
    await page.getByTestId("settings-visible-app-workbuddy").click();
    await page.waitForTimeout(150);
    await page.getByTestId("settings-visible-app-claude").click();
    await page.waitForTimeout(150);
    const saveCalls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      saveCalls.some(
        (c) =>
          c.command === "save_settings" &&
          Array.isArray(c.args?.input?.hiddenApps) &&
          c.args.input.hiddenApps.includes("workbuddy"),
      ),
      "Hiding WorkBuddy should persist hiddenApps=[workbuddy]",
    );

    // Return home first (the mode switcher only renders on the home route),
    // then switch to Simple Mode: WorkBuddy card must be absent, others remain
    await page.getByTestId("topbar-general-settings").click();
    await page.getByTestId("topbar-mode-simple").click();
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    await page.getByTestId("simple-hero-gemini").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-workbuddy-bar").count(),
      0,
      "Simple Mode must not render WorkBuddy after the user hid it in settings",
    );
    await page.screenshot({ path: path.join(outputDir, "18-simple-wb-hidden.png") });

    // Guide modal must not leak WorkBuddy either
    await page.getByTestId("simple-open-guide").click();
    await page.getByTestId("simple-guide-modal").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-guide-modal").getByText(/WorkBuddy/).count(),
      0,
      "Guide modal must not advertise WorkBuddy while hidden",
    );
    await page.keyboard.press("Escape");
    await page.getByTestId("simple-guide-modal").waitFor({ state: "hidden" });

    // Ctrl/Cmd+2 (hidden Claude) must not launch, while Ctrl/Cmd+1 (visible Antigravity) still works
    await page.keyboard.press("Control+2");
    await page.waitForTimeout(150);
    assert.equal(
      await page.evaluate(
        () =>
          window.__TAKO_TEST__.calls.filter(
            (c) => c.command === "launch_app" && c.args.appId === "claude",
          ).length,
      ),
      0,
      "Tier shortcut must not launch a hidden client",
    );
    await page.keyboard.press("Control+1");
    await page.waitForTimeout(150);
    assert.ok(
      (await page.evaluate(
        () =>
          window.__TAKO_TEST__.calls.filter(
            (c) => c.command === "launch_app" && c.args.appId === "antigravity",
          ).length,
      )) >= 1,
      "Tier shortcut for visible Antigravity should still launch",
    );

    // Simulate restart/refresh: reopen with hiddenApps already persisted — WorkBuddy stays hidden
    await context.close();
    const { context: ctx2, page: page2, pageErrors: errors2 } = await openPage({
      uiMode: "simple",
      uiModeSelected: true,
      theme: "light",
      workbuddyInstalled: true,
      hiddenApps: ["workbuddy"],
    });
    await page2.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    await page2.getByTestId("simple-hero-gemini").waitFor({ state: "visible" });
    assert.equal(
      await page2.getByTestId("simple-workbuddy-bar").count(),
      0,
      "WorkBuddy must stay hidden in Simple Mode after refresh/restart",
    );
    assert.deepEqual([...pageErrors, ...errors2], []);
    await ctx2.close();
  }

  // 19. Hidden clients must not leak into update badges, counts, or batch updates
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme: "light",
        workbuddyInstalled: true,
        hiddenApps: ["claude"],
        mockAppUpdates: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    await page.getByTestId("simple-check-updates-btn").click();
    // mockAppUpdates offers updates for antigravity + claude; hiding claude
    // must leave exactly 1 visible update everywhere
    await page.getByText("1 项更新").waitFor({ state: "visible" });
    assert.equal(
      await page.getByText("2 项更新").count(),
      0,
      "Update count must exclude hidden clients",
    );
    await page.getByTestId("simple-update-all-clients").waitFor({ state: "visible" });
    await page.getByTestId("simple-update-all-clients").click();
    await page.getByTestId("update-preview-confirm").click();
    await page.getByText("1 个客户端已更新完成").waitFor({ state: "visible" });
    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.deepEqual(
      calls.filter((c) => c.command === "install_or_upgrade_app").map((c) => c.args.appId),
      ["antigravity"],
      "Batch update must never touch hidden clients",
    );
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 20. Fallback: hiding everything except an uninstalled client must not blank the list
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme: "light",
        workbuddyInstalled: false,
        hiddenApps: ["antigravity", "claude", "codex", "dsh-tako"],
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    // The installed-only rule yields so the user keeps a visible install entry
    await page.getByTestId("simple-workbuddy-bar").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-hero-gemini").count(),
      0,
      "Hidden clients must not come back even in the fallback",
    );
    // Guide modal must still offer the WorkBuddy entry instead of going blank
    await page.getByTestId("simple-open-guide").click();
    await page.getByTestId("simple-guide-modal").waitFor({ state: "visible" });
    assert.ok(
      (await page.getByTestId("simple-guide-modal").getByText(/WorkBuddy/).count()) >= 1,
      "Guide modal must not go blank when only an uninstalled client remains visible",
    );
    await page.screenshot({ path: path.join(outputDir, "20-simple-fallback-not-blank.png") });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  console.log("PASS: All Dual-Mode + Tako CLI + Full-Page Model Square + Pareto Board + WebPage Menu + Concurrent Download + 820/720 Narrow Layout & Icons E2E checks succeeded!");
}

try {
  await runBrowserCases();
} finally {
  if (browser) await browser.close();
  await server.close();
}
