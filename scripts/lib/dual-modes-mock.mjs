import path from "node:path";
import { pathToFileURL } from "node:url";


export async function loadChromium() {
  const customModule = process.env.PLAYWRIGHT_MODULE;
  const mod = customModule
    ? await import(pathToFileURL(path.resolve(customModule)).href)
    : await import("playwright");
  return mod.chromium;
}

export async function launchBrowser(chromium) {
  const candidates = [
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

export function installDualModesMock(config) {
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
        case "codex_login_probe":
          return clone({
            liveKind: config.codexProbeLiveKind ?? "oauth_chatgpt",
            backupKind: "oauth_chatgpt",
            officialActive: config.codexOfficialActive !== false,
            recoverable: false,
            uncertainKeyring: false,
            recommendedMode:
              config.codexOfficialActive !== false ? "fusion" : "tako",
            livePath: "~/.codex/auth.json",
            backupPath: "~/.tako/switch/backups/codex/auth.json",
          });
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
