import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const screenshotDir =
  path.join(process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"), "page-04-cli-detail");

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

function installPage04Mock(config = {}) {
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
    showTrayBalance: true,
    bypassSystemProxy: true,
    telemetryEnabled: true,
    autoLaunchAtLogin: true,
    themePref: config.theme ?? "light",
    uiDensity: "compact",
    hideGrowthCard: false,
    homeEntryView: "cli",
    homeEntryOrder: ["desktop", "cli", "ide"],
    desktopAppOrder: [],
    idePluginOrder: [],
    hiddenApps: [],
    selectedIdeEditor: "trae-cn",
    uiMode: "developer",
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
  ];

  const uninstalledSet = new Set(config.uninstalledTools ?? []);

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
        installSource: uninstalledSet.has("claude-cli") ? "none" : "tako-cli",
        installed: !uninstalledSet.has("claude-cli"),
        binaryPath: uninstalledSet.has("claude-cli")
          ? null
          : "~/.tako/tools/claude-code",
        version: uninstalledSet.has("claude-cli") ? null : "2.1.322",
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
        installCommand:
          "curl -fsSL https://claude.ai/install.sh | bash",
        configPreview: [
          "# 通过 Tako CLI 快捷启动",
          "$ tako --claude --model claude-sonnet-5-5",
          "",
          "// ~/.claude/settings.json",
          "{",
          '  "env": {',
          '    "ANTHROPIC_BASE_URL": "http://127.0.0.1:18419",',
          '    "ANTHROPIC_MODEL": "claude-sonnet-5-5"',
          "  }",
          "}",
        ].join("\n"),
        hasBackup: true,
        notes: [
          "通过 Tako 托管隔离安装与运行，按会话透传模型且自动启用 1M 协议",
          "Windows 旧版脚本 irm https://example.com/install.ps1 | iex 已被静默初始化替代",
        ],
      },
      {
        id: "codex-cli",
        name: "Codex CLI",
        subtitle: "OpenAI 终端编码 Agent，支持搜索、沙盒审批与多模型切换",
        binary: "codex",
        takoClientId: "codex",
        managedByTakoCli: true,
        canOneClickInstall: true,
        installSource: uninstalledSet.has("codex-cli") ? "none" : "tako-cli",
        installed: !uninstalledSet.has("codex-cli"),
        binaryPath: uninstalledSet.has("codex-cli")
          ? null
          : "~/.tako/tools/codex",
        version: uninstalledSet.has("codex-cli") ? null : "0.170.0",
        mode: "tako",
        supportedModes: ["tako", "official"],
        configPath: "~/.tako/config.json",
        model: "gpt-6.2-sol",
        effort: "high",
        skipPermissions: false,
        supportsEffort: false,
        supportsSkipPermissions: true,
        skipPermissionsLabel:
          "免沙盒审批（--dangerously-bypass-approvals-and-sandbox）",
        launchCommand: "tako --codex --model gpt-6.2-sol",
        secondaryLaunchCommand: null,
        secondaryLaunchLabel: null,
        installCommand: "tako install codex latest",
        configPreview: "$ tako --codex --model gpt-6.2-sol",
        hasBackup: false,
        notes: ["独立安装于 ~/.tako/tools/codex，不污染全局 npm 包"],
      },
      {
        id: "agy-cli",
        name: "Antigravity CLI",
        subtitle: "Google Antigravity 命令行 Agent，主力推荐搭配 Gemini 4",
        binary: "agy",
        takoClientId: "agy",
        managedByTakoCli: true,
        canOneClickInstall: true,
        installSource: uninstalledSet.has("agy-cli") ? "none" : "tako-cli",
        installed: !uninstalledSet.has("agy-cli"),
        binaryPath: uninstalledSet.has("agy-cli") ? null : "~/.local/bin/agy",
        version: uninstalledSet.has("agy-cli") ? null : "1.6.6",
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
        notes: ["启动时自动注入 Tako MCP 与状态栏配置"],
      },
      {
        id: "traex",
        name: "TraeX CLI",
        subtitle: "字节 TRAE 命令行 Agent，支持独立融合 Profile 与全托管",
        binary: "traex",
        takoClientId: null,
        managedByTakoCli: false,
        canOneClickInstall: false,
        installSource: uninstalledSet.has("traex") ? "none" : "system",
        installed: !uninstalledSet.has("traex"),
        binaryPath: uninstalledSet.has("traex") ? null : "/usr/local/bin/traex",
        version: uninstalledSet.has("traex") ? null : "0.213.1",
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
        configPreview: [
          "# ~/.trae/tako.traecli.toml (独立 Profile)",
          'model = "gemini-4-neon"',
          'model_provider = "tako"',
          'model_reasoning_effort = "high"',
        ].join("\n"),
        hasBackup: true,
        notes: ["融合模式使用独立 Profile，完全保留官方 ~/.trae/traecli.toml 默认配置"],
      },
      {
        id: "pi-cli",
        name: "Pi CLI",
        subtitle: "轻量多模型终端编程助手，支持一键启动浏览器 Pi Web 界面",
        binary: "pi",
        takoClientId: "pi",
        managedByTakoCli: true,
        canOneClickInstall: true,
        installSource: uninstalledSet.has("pi-cli") ? "none" : "tako-cli",
        installed: !uninstalledSet.has("pi-cli"),
        binaryPath: uninstalledSet.has("pi-cli")
          ? null
          : "~/.tako/tools/pi/bin/pi",
        version: uninstalledSet.has("pi-cli") ? null : "0.14.2",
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
        configPreview: "$ tako --pi --provider tako --model claude-sonnet-5-5",
        hasBackup: false,
        notes: ["除终端外还支持一键打开浏览器版 Pi Web"],
      },
      {
        id: "grok-cli",
        name: "Grok Build CLI",
        subtitle: "xAI Grok Build 终端编码工具，适合高速探索与代码构建",
        binary: "grok",
        takoClientId: "grok",
        managedByTakoCli: true,
        canOneClickInstall: true,
        installSource: uninstalledSet.has("grok-cli") ? "none" : "tako-cli",
        installed: !uninstalledSet.has("grok-cli"),
        binaryPath: uninstalledSet.has("grok-cli")
          ? null
          : "~/.tako/tools/grok/bin",
        version: uninstalledSet.has("grok-cli") ? null : "0.9.1",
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
        installCommand:
          "curl -fsSL https://x.ai/cli/install.sh | bash",
        configPreview: "$ tako --grok --model grok-4.6",
        hasBackup: false,
        notes: ["自动映射模型为 tako/<slug> 协议启动"],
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
    ],
    recommendedTerminalId: "iterm2",
    defaultWorkDir: "~/workspace",
    localGatewayHealthy: true,
    localGatewayUrl: "http://127.0.0.1:18419",
  };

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
            appVersion: "2.4.38",
            os: "macos",
            uiPatchPrompts: [],
          });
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
            } else if (args.mode === "official") {
              tool.launchCommand = tool.binary;
            } else {
              tool.launchCommand = `tako --${tool.binary} --model ${tool.model}`;
            }
          }
          return clone({
            toolId: args.toolId,
            message: `${tool?.name ?? args.toolId} 已切换至 ${args.mode}`,
            snapshot: cliSnapshot,
          });
        }
        case "update_cli_tool_config": {
          const tool = cliSnapshot.tools.find((t) => t.id === args.toolId);
          if (tool) {
            if (args.model != null) tool.model = args.model;
            if (args.effort != null) tool.effort = args.effort;
            if (args.skipPermissions != null) {
              tool.skipPermissions = Boolean(args.skipPermissions);
            }
            if (tool.id !== "traex" && tool.mode !== "official") {
              const flag =
                tool.skipPermissions && tool.id === "claude-cli"
                  ? " --dangerously-skip-permissions"
                  : "";
              tool.launchCommand = `tako --${tool.binary} --model ${tool.model}${flag}`;
            }
          }
          return clone({
            toolId: args.toolId,
            message: `已更新 ${tool?.name ?? args.toolId} 配置`,
            snapshot: cliSnapshot,
          });
        }
        case "install_or_update_cli_tool": {
          cliSnapshot.takoCli.installed = true;
          cliSnapshot.takoCli.version = "0.3.69";
          cliSnapshot.takoCli.keySynced = true;
          const tool = cliSnapshot.tools.find((t) => t.id === args.toolId);
          if (tool) {
            tool.installed = true;
            tool.installSource = "tako-cli";
            tool.version = tool.version || "0.14.2";
          }
          return clone({
            toolId: args.toolId,
            message: `${tool?.name ?? args.toolId} 已安装完成`,
            snapshot: cliSnapshot,
          });
        }
        case "launch_cli_in_terminal": {
          const tool = cliSnapshot.tools.find((t) => t.id === args.toolId);
          if (tool && args.overrideModel) {
            tool.model = args.overrideModel;
            tool.launchCommand = `tako --${tool.binary} --model ${args.overrideModel}`;
          }
          return clone({
            toolId: args.toolId,
            message: `已在终端启动 ${tool?.name ?? args.toolId}`,
            snapshot: cliSnapshot,
          });
        }
        case "check_cli_updates":
          return {
            items: [
              {
                target: "agy-cli",
                toolId: "agy-cli",
                displayName: "Antigravity CLI",
                installed: true,
                currentVersion: "1.6.6",
                latestVersion: "1.7.0",
                hasUpdate: true,
                error: null,
                guidance: null,
              },
            ],
          };
        case "list_client_models":
          return clone({
            appId: args.appId ?? "dsh-tako",
            filter: {
              mode: "recommended",
              enabledIds: ["gemini-4-neon", "claude-sonnet-5-5", "gpt-6.2-sol"],
            },
            recommendedIds: [
              "gemini-4-neon",
              "claude-sonnet-5-5",
              "gpt-6.2-sol",
              "grok-4.6",
            ],
            totalCount: 5,
            visibleCount: 5,
            models: [
              {
                id: "gemini-4-neon",
                displayName: "Gemini 4 Neon",
                family: "Google",
                vendorName: "Google",
                description: "主力全能模型，响应快且成本低。",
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
                reasoningDeclared: true,
                defaultReasoningLevel: "high",
                effortLevels: ["low", "medium", "high"],
                capabilities: ["chat", "reason", "vision", "code"],
                tags: ["推荐", "编程"],
                avgTps: 182,
                avgLatencyMs: 1400,
                successRate: 99.6,
                channels: [{ name: "Gemini Pro", ratio: 0.7, standardLoadUsdPerM: 2.1 }],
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
                channels: [{ name: "Claude 1P", ratio: 0.85, standardLoadUsdPerM: 5.0 }],
              },
              {
                id: "gpt-6.2-sol",
                displayName: "GPT-6.2 Sol",
                family: "OpenAI",
                vendorName: "OpenAI",
                description: "深度科研推导与代码推理模型。",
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
                tags: ["编程"],
                avgTps: 112,
                avgLatencyMs: 1900,
                successRate: 99.5,
                channels: [{ name: "OpenAI", ratio: 0.9, standardLoadUsdPerM: 3.8 }],
              },
              {
                id: "grok-4.6",
                displayName: "Grok 4.6",
                family: "xAI",
                vendorName: "xAI",
                description: "高速探索与构建模型。",
                recommended: true,
                visible: true,
                isFree: false,
                quotaType: 0,
                inputUsdPerM: 2.0,
                cacheUsdPerM: 0.4,
                outputUsdPerM: 8.0,
                realizedUsdPerM: 2.6,
                standardLoadUsdPerM: 3.0,
                requestUsd: null,
                officialMultiplier: 0.8,
                promoEndsOn: null,
                isDynamicPricing: false,
                cacheHitRate: 0.68,
                contextWindow: 256000,
                effortLevels: ["medium", "high"],
                capabilities: ["chat", "code"],
                tags: ["快速"],
                avgTps: 148,
                avgLatencyMs: 1200,
                successRate: 99.4,
                channels: [{ name: "xAI", ratio: 0.8, standardLoadUsdPerM: 3.0 }],
              },
              {
                id: "deepseek-v4.1-flash",
                displayName: "DeepSeek V4.1 Flash",
                family: "DeepSeek",
                vendorName: "DeepSeek",
                description: "高性价比日常编码模型。",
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
                channels: [{ name: "DeepSeek", ratio: 0.5, standardLoadUsdPerM: 0.25 }],
              },
            ],
          });
        case "save_settings":
          Object.assign(state, args.input);
          return clone(state);
        case "get_running_states":
          return { antigravity: false };
        case "get_extensions_summary":
          return {
            mcpCount: 3,
            skillsCount: 2,
            skillsUpdatableCount: 0,
            pluginsCount: 1,
            promptsCount: 1,
          };
        case "get_cloud_seats_snapshot":
          return {
            seats: [],
            totalCount: 0,
            activeAccountCode: null,
            takoCliInstalled: true,
            takoCliVersion: "0.3.69",
          };
        case "check_app_updates":
          return {
            sourceUrl: `${baseOrigin}/manifest.json`,
            manifest: { schemaVersion: 1, generatedAt: "2026-12-30T00:00:00Z", apps: {} },
            updates: [],
          };
        case "check_self_update_smart":
          return { available: false, version: null, notes: null, source: "oss" };
        case "ensure_local_gateway":
          return true;
        default:
          return null;
      }
    },
  };
}

async function assertZeroRawInstallNoiseAndCleanLayout(page, label) {
  const audit = await page.evaluate(() => {
    const panel = document.querySelector('[data-testid^="cli-detail-panel-"]');
    const text = panel ? panel.innerText : document.body.innerText;
    const rawScriptMatch =
      /\b(?:curl|wget|irm|iwr)\b[\s\S]*?\|\s*(?:sudo\s+)?(?:ba|z)?sh\b|\b(?:irm|iwr)\b[\s\S]*?\|\s*iex\b/i.test(
        text,
      );
    const hasEngineWall =
      text.includes("尚未安装 Tako CLI") ||
      text.includes("Tako CLI 引擎与密钥联动") ||
      /Tako CLI engine not installed/i.test(text);
    const docOverflow = document.documentElement.scrollWidth - window.innerWidth;
    const themeAttr = document.documentElement.getAttribute("data-theme");
    return {
      rawScriptMatch,
      hasEngineWall,
      docOverflow,
      themeAttr,
    };
  });

  assert.equal(
    audit.rawScriptMatch,
    false,
    `[${label}] Must have ZERO curl|bash or irm|iex raw install script clutter`,
  );
  assert.equal(
    audit.hasEngineWall,
    false,
    `[${label}] Must have ZERO alarming 'Tako CLI engine not installed' walls`,
  );
  assert.ok(
    audit.docOverflow <= 1,
    `[${label}] Horizontal overflow detected: ${audit.docOverflow}px`,
  );
  return audit;
}

const server = await createServer({
  root,
  server: {
    host: "127.0.0.1",
    port: 0,
    strictPort: false,
    hmr: false,
    watch: { ignored: ["**/scripts/**"] },
  },
});

let browser;
const savedScreenshots = [];

async function takeShot(page, filename, { keepScroll = false } = {}) {
  if (!keepScroll) {
    await page.evaluate(() => {
      window.scrollTo(0, 0);
      for (const el of document.querySelectorAll("main, [class*='overflow-y-auto']")) {
        el.scrollTop = 0;
      }
    });
  }
  await page.waitForTimeout(180);
  const fullPath = path.join(screenshotDir, filename);
  await page.screenshot({ path: fullPath, fullPage: false });
  savedScreenshots.push(fullPath);
}

try {
  await server.listen();
  const address = server.httpServer.address();
  const port = typeof address === "object" && address ? address.port : 1420;
  const url = `http://127.0.0.1:${port}/`;

  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  async function openPage(mockConfig, viewport = { width: 920, height: 780 }) {
    const context = await browser.newContext({
      viewport,
      deviceScaleFactor: 2,
    });
    const page = await context.newPage();
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    await page.addInitScript(installPage04Mock, mockConfig);
    await page.goto(url, { waitUntil: "networkidle" });
    return { context, page, pageErrors };
  }

  // =========================================================================
  // CASE 1: Light Theme — Uninstalled On-Demand State (takoCli=false, pi-cli & traex uninstalled)
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      theme: "light",
      takoCliInstalled: false,
      uninstalledTools: ["pi-cli", "traex"],
    });

    await page.getByTestId("overview-cli-section").waitFor({ state: "visible" });
    await page.getByTestId("cli-config-pi-cli").click();
    await page.getByTestId("cli-detail-panel-pi-cli").waitFor({ state: "visible" });

    // Verify clean 1-click on-demand state & default-closed raw config preview
    assert.equal(
      await page.getByTestId("cli-detail-source-badge").innerText(),
      "尚未安装",
    );
    await page.getByTestId("cli-detail-install-btn").waitFor({ state: "visible" });
    const hintText = await page.getByTestId("cli-detail-ondemand-hint").innerText();
    assert.ok(
      hintText.includes("按需静默初始化，无需手动粘贴安装脚本"),
      `Expected L3 on-demand copy, got: ${hintText}`,
    );
    assert.equal(
      await page.getByTestId("cli-detail-config-preview-content").count(),
      0,
      "Raw config preview must be closed by default",
    );

    const auditPi = await assertZeroRawInstallNoiseAndCleanLayout(
      page,
      "light-pi-uninstalled",
    );
    assert.equal(auditPi.themeAttr, "light");
    await takeShot(page, "01-light-pi-cli-uninstalled-ondemand.png");

    // Switch to uninstalled traex (whose backend installCommand is curl ... | bash)
    await page.getByTestId("cli-detail-tab-traex").click();
    await page.getByTestId("cli-detail-panel-traex").waitFor({ state: "visible" });
    await page.getByTestId("cli-detail-recheck-btn").waitFor({ state: "visible" });
    await assertZeroRawInstallNoiseAndCleanLayout(page, "light-traex-uninstalled");
    await takeShot(page, "02-light-traex-uninstalled-no-curl.png");

    // Return to pi-cli and trigger 1-click on-demand install
    await page.getByTestId("cli-detail-tab-pi-cli").click();
    await page.getByTestId("cli-detail-install-btn").click();
    await page.getByTestId("cli-detail-launch-btn").waitFor({ state: "visible" });
    await page
      .getByTestId("cli-detail-secondary-launch-btn")
      .waitFor({ state: "visible" });

    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      calls.some(
        (c) =>
          c.command === "install_or_update_cli_tool" && c.args.toolId === "pi-cli",
      ),
      "1-click install must invoke install_or_update_cli_tool(pi-cli)",
    );
    await takeShot(page, "03-light-pi-cli-after-one-click-install.png");

    assert.deepEqual(pageErrors, []);
    await context.close();
  }
  console.log("PASS [1/3]: Uninstalled on-demand state & 1-click install (zero curl|bash / irm|iex)");

  // =========================================================================
  // CASE 2: Light Theme — Navigate all 6 CLI Tools + Installed Interactions
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      theme: "light",
      takoCliInstalled: true,
      uninstalledTools: [],
    });

    await page.getByTestId("overview-cli-section").waitFor({ state: "visible" });
    // Trigger CLI update check so agy-cli also displays update badge
    await page.getByTestId("cli-check-updates-btn").click();
    await page.waitForTimeout(80);

    // 1) cli:claude-cli
    await page.getByTestId("cli-config-claude-cli").click();
    await page.getByTestId("cli-detail-panel-claude-cli").waitFor({ state: "visible" });
    await assertZeroRawInstallNoiseAndCleanLayout(page, "light-claude-cli");

    // Collapsible raw config preview (closed by default -> open -> verify sanitized -> close)
    const previewToggle = page.getByTestId("cli-detail-config-preview-toggle");
    assert.equal(await previewToggle.getAttribute("aria-expanded"), "false");
    assert.equal(
      await page.getByTestId("cli-detail-config-preview-content").count(),
      0,
    );
    await previewToggle.click();
    assert.equal(await previewToggle.getAttribute("aria-expanded"), "true");
    await page
      .getByTestId("cli-detail-config-preview-content")
      .waitFor({ state: "visible" });
    // Even with preview expanded (and a mock note containing irm ... | iex), zero raw scripts appear!
    await assertZeroRawInstallNoiseAndCleanLayout(
      page,
      "light-claude-cli-preview-open",
    );
    await takeShot(page, "04-light-claude-cli-preview-expanded.png", { keepScroll: true });
    await previewToggle.click();
    assert.equal(
      await page.getByTestId("cli-detail-config-preview-content").count(),
      0,
    );

    // Skip-permissions toggle
    const skipSwitch = page.getByTestId("cli-detail-skip-permissions-switch");
    assert.equal(await skipSwitch.getAttribute("aria-checked"), "false");
    await skipSwitch.click();
    await page.waitForFunction(
      () =>
        document
          .querySelector('[data-testid="cli-detail-skip-permissions-switch"]')
          ?.getAttribute("aria-checked") === "true",
    );
    const cmdAfterSkip = await page
      .getByTestId("cli-detail-launch-command")
      .innerText();
    assert.ok(
      cmdAfterSkip.includes("--dangerously-skip-permissions"),
      `Expected skip-permissions flag in launch command, got: ${cmdAfterSkip}`,
    );

    // Default model selection
    await page.getByTestId("cli-model-card-gemini-4-neon").click();
    await page.waitForFunction(() =>
      document
        .querySelector('[data-testid="cli-detail-current-model"]')
        ?.textContent?.includes("gemini-4-neon"),
    );

    // Terminal emulator picker & working directory launch
    await page.getByTestId("cli-detail-terminal-select").selectOption("warp");
    const workdirInput = page.getByTestId("cli-detail-workdir-input");
    await workdirInput.fill("~/projects/tako-demo");
    await workdirInput.press("Enter");
    await page.getByTestId("cli-detail-launch-btn").click();

    // 1-click restore backup -> switches to official, then switch back to tako
    const restoreBtn = page.getByTestId("cli-detail-restore-backup-btn");
    await restoreBtn.waitFor({ state: "visible" });
    await restoreBtn.click();
    await page.waitForFunction(
      () =>
        document
          .querySelector('[data-testid="cli-detail-mode-official"]')
          ?.getAttribute("data-active") === "true",
    );
    await page.getByTestId("cli-detail-mode-tako").click();
    await page.waitForFunction(
      () =>
        document
          .querySelector('[data-testid="cli-detail-mode-tako"]')
          ?.getAttribute("data-active") === "true",
    );
    await takeShot(page, "05-light-claude-cli-configured.png");

    // 2) cli:codex-cli
    await page.getByTestId("cli-detail-tab-codex-cli").click();
    await page.getByTestId("cli-detail-panel-codex-cli").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("cli-detail-config-preview-content").count(),
      0,
    );
    await assertZeroRawInstallNoiseAndCleanLayout(page, "light-codex-cli");
    await takeShot(page, "06-light-codex-cli.png");

    // 3) cli:agy-cli (with update badge visible)
    await page.getByTestId("cli-detail-tab-agy-cli").click();
    await page.getByTestId("cli-detail-panel-agy-cli").waitFor({ state: "visible" });
    await page.getByTestId("cli-detail-update-badge").waitFor({ state: "visible" });
    await page.getByTestId("cli-detail-update-btn").waitFor({ state: "visible" });
    await assertZeroRawInstallNoiseAndCleanLayout(page, "light-agy-cli");
    await takeShot(page, "07-light-agy-cli.png");

    // 4) cli:traex (3 connection modes + reasoning effort selector + backup restore)
    await page.getByTestId("cli-detail-tab-traex").click();
    await page.getByTestId("cli-detail-panel-traex").waitFor({ state: "visible" });
    await page.getByTestId("cli-detail-mode-fusion").waitFor({ state: "visible" });
    await page.getByTestId("cli-detail-mode-tako").waitFor({ state: "visible" });
    await page.getByTestId("cli-detail-mode-official").waitFor({ state: "visible" });
    await page.getByTestId("cli-detail-effort-row").waitFor({ state: "visible" });

    // Switch mode fusion -> tako -> fusion
    await page.getByTestId("cli-detail-mode-tako").click();
    await page.waitForFunction(
      () =>
        document
          .querySelector('[data-testid="cli-detail-launch-command"]')
          ?.textContent?.trim() === "traex",
    );
    await page.getByTestId("cli-detail-mode-fusion").click();
    await page.waitForFunction(
      () =>
        document
          .querySelector('[data-testid="cli-detail-launch-command"]')
          ?.textContent?.trim() === "traex -p tako",
    );

    // Change reasoning effort on traex
    await page.getByTestId("cli-detail-effort-medium").click();
    await page.waitForFunction(
      () =>
        document
          .querySelector('[data-testid="cli-detail-effort-medium"]')
          ?.getAttribute("data-active") === "true",
    );
    await assertZeroRawInstallNoiseAndCleanLayout(page, "light-traex");
    await takeShot(page, "08-light-traex-fusion-effort.png");

    // 5) cli:pi-cli (primary + secondary Pi Web launch)
    await page.getByTestId("cli-detail-tab-pi-cli").click();
    await page.getByTestId("cli-detail-panel-pi-cli").waitFor({ state: "visible" });
    await page
      .getByTestId("cli-detail-secondary-launch-btn")
      .waitFor({ state: "visible" });
    await assertZeroRawInstallNoiseAndCleanLayout(page, "light-pi-cli");
    await takeShot(page, "09-light-pi-cli.png");

    // 6) cli:grok-cli
    await page.getByTestId("cli-detail-tab-grok-cli").click();
    await page.getByTestId("cli-detail-panel-grok-cli").waitFor({ state: "visible" });
    await page
      .getByTestId("cli-detail-skip-permissions-switch")
      .waitFor({ state: "visible" });
    await assertZeroRawInstallNoiseAndCleanLayout(page, "light-grok-cli");
    await takeShot(page, "10-light-grok-cli.png");

    // Verify all key IPC interactions fired accurately
    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      calls.some(
        (c) =>
          c.command === "launch_cli_in_terminal" &&
          c.args.toolId === "claude-cli" &&
          c.args.terminalId === "warp" &&
          c.args.workDir === "~/projects/tako-demo",
      ),
      "Launch in terminal must pass selected terminalId and workDir",
    );
    assert.ok(
      calls.some(
        (c) =>
          c.command === "update_cli_tool_config" &&
          c.args.toolId === "traex" &&
          c.args.effort === "medium",
      ),
      "TraeX effort selector must invoke update_cli_tool_config(traex, effort=medium)",
    );

    assert.deepEqual(pageErrors, []);
    await context.close();
  }
  console.log("PASS [2/3]: All 6 CLI tools navigation & full interactive controls (Light)");

  // =========================================================================
  // CASE 3: Dark Theme — Uninstalled & Installed Verification across CLI Tools
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      theme: "dark",
      takoCliInstalled: false,
      uninstalledTools: ["codex-cli"],
    });

    await page.getByTestId("overview-cli-section").waitFor({ state: "visible" });
    await page.getByTestId("cli-config-codex-cli").click();
    await page.getByTestId("cli-detail-panel-codex-cli").waitFor({ state: "visible" });

    const darkAudit = await assertZeroRawInstallNoiseAndCleanLayout(
      page,
      "dark-codex-uninstalled",
    );
    assert.equal(darkAudit.themeAttr, "dark");
    await takeShot(page, "11-dark-codex-cli-uninstalled.png");

    // Navigate to claude-cli in Dark theme
    await page.getByTestId("cli-detail-tab-claude-cli").click();
    await page.getByTestId("cli-detail-panel-claude-cli").waitFor({ state: "visible" });
    await assertZeroRawInstallNoiseAndCleanLayout(page, "dark-claude-installed");
    await takeShot(page, "12-dark-claude-cli-installed.png");

    // Navigate to traex in Dark theme & expand raw config preview
    await page.getByTestId("cli-detail-tab-traex").click();
    await page.getByTestId("cli-detail-panel-traex").waitFor({ state: "visible" });
    await page.getByTestId("cli-detail-config-preview-toggle").click();
    await page
      .getByTestId("cli-detail-config-preview-content")
      .waitFor({ state: "visible" });
    await assertZeroRawInstallNoiseAndCleanLayout(
      page,
      "dark-traex-preview-expanded",
    );
    await takeShot(page, "13-dark-traex-preview-expanded.png", { keepScroll: true });

    assert.deepEqual(pageErrors, []);
    await context.close();
  }
  console.log("PASS [3/3]: Dark theme uninstalled & installed verification (0 pageerror)");

  console.log(`ALL PAGE 04 E2E CHECKS PASSED (${savedScreenshots.length} screenshots saved)`);
} finally {
  if (browser) await browser.close();
  await server.close();
}
