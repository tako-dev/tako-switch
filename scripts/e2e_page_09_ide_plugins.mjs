import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const screenshotDir =
  path.join(process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"), "page-09-ide-plugins");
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

function installPage09Mock(config = {}) {
  const theme = config.theme ?? "light";
  localStorage.setItem("tako-switch-theme", theme);
  localStorage.setItem("tako-switch-density", config.density ?? "compact");

  const calls = [];
  window.__PAGE09_TEST__ = { calls };
  const clone = (v) => JSON.parse(JSON.stringify(v));

  let localGatewayHealthy = config.localGatewayHealthy !== false;
  const baseOrigin = "https://tako.example.com";

  const account = {
    loggedIn: config.loggedIn !== false,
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
        authSource: "oauth",
        active: true,
      },
    ],
    planName: "Pro",
    walletRemain: 24500000,
    walletUsed: 48200000,
    walletRemainUsd: 48.2,
    walletUsedUsd: 96.4,
    quota: null,
    growthSupported: true,
    accountMode: "personal",
    usageScope: "account",
    referralEnabled: true,
    tokenQuota: null,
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
    themePref: theme,
    uiDensity: config.density ?? "compact",
    hideGrowthCard: false,
    homeEntryView: "ide",
    homeEntryOrder: ["desktop", "cli", "ide"],
    desktopAppOrder: [],
    idePluginOrder: [],
    hiddenApps: [],
    selectedIdeEditor: config.selectedIdeEditor ?? "trae-cn",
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

  const makePlugins = (editorId, settingsPath, specs) => [
    {
      id: "claude-code",
      editorId,
      extensionId: "anthropic.claude-code",
      name: "Claude Code",
      installed: specs.claude.installed,
      version: specs.claude.version ?? null,
      installPath: specs.claude.installed
        ? `~/.extensions/${editorId}/anthropic.claude-code`
        : null,
      mode: specs.claude.mode,
      supportedModes: ["official", "tako"],
      mcpEnabled: specs.claude.mode !== "official",
      sharesDesktopConfig: false,
      sharedWithAppId: null,
      requiresEditorRestart: true,
      restartHint: "切换后新建会话或重载窗口即可生效；与 Claude Desktop 完全独立。",
      configPaths: [settingsPath],
      diagnostic: {
        issues: specs.claude.issues ?? [],
        notes: ["使用本地网关 /claude-code 动态鉴权，不写入明文 Key"],
      },
    },
    {
      id: "codex",
      editorId,
      extensionId: "openai.chatgpt",
      name: "Codex",
      installed: specs.codex.installed,
      version: specs.codex.version ?? null,
      installPath: specs.codex.installed
        ? `~/.extensions/${editorId}/openai.chatgpt`
        : null,
      mode: specs.codex.mode,
      supportedModes: ["official", "fusion", "tako"],
      mcpEnabled: specs.codex.mode !== "official",
      sharesDesktopConfig: true,
      sharedWithAppId: "codex",
      requiresEditorRestart: true,
      restartHint: "切换融合/全托管模式后建议重启编辑器以刷新模型目录。",
      configPaths: ["~/.codex/config.toml"],
      diagnostic: {
        issues: specs.codex.issues ?? [],
        notes: ["与 Codex 桌面端共用 ~/.codex/config.toml"],
      },
    },
    {
      id: "antigravity",
      editorId,
      extensionId: "google.antigravity",
      name: "Antigravity",
      installed: specs.agy.installed,
      version: specs.agy.version ?? null,
      installPath: specs.agy.installed
        ? `~/.extensions/${editorId}/google.antigravity`
        : null,
      mode: specs.agy.mode,
      supportedModes: ["official", "tako"],
      mcpEnabled: specs.agy.mode !== "official",
      sharesDesktopConfig: true,
      sharedWithAppId: "antigravity",
      requiresEditorRestart: true,
      restartHint: "仅 Reload Window 不会刷新系统环境变量，切换后请重启编辑器。",
      configPaths: ["~/.gemini/config.json"],
      diagnostic: {
        issues: specs.agy.issues ?? [],
        notes: ["复用本地 AGY 网关环境变量"],
      },
    },
  ];

  const ideSnapshot = {
    editors: [
      {
        id: "trae-cn",
        name: "Trae CN",
        installed: true,
        running: true,
        version: "1.12.4",
        appPath: "/Applications/Trae CN.app",
        cliPath: "/usr/local/bin/trae-cn",
        cliAvailable: true,
        settingsPath: "~/Library/Application Support/Trae CN/User/settings.json",
        extensionsDir: "~/.trae-cn/extensions",
        hasSettingsBackup: true,
        downloadUrl: "https://www.trae.cn/",
        plugins: makePlugins(
          "trae-cn",
          "~/Library/Application Support/Trae CN/User/settings.json",
          {
            claude: { installed: true, version: "2.1.48", mode: "tako" },
            codex: { installed: true, version: "0.9.12", mode: "fusion" },
            agy: { installed: false, version: null, mode: "official" },
          },
        ),
      },
      {
        id: "vscode",
        name: "VS Code",
        installed: true,
        running: false,
        version: "1.101.2",
        appPath: "/Applications/Visual Studio Code.app",
        cliPath: "/usr/local/bin/code",
        cliAvailable: true,
        settingsPath: "~/Library/Application Support/Code/User/settings.json",
        extensionsDir: "~/.vscode/extensions",
        hasSettingsBackup: true,
        downloadUrl: "https://code.visualstudio.com/",
        plugins: makePlugins(
          "vscode",
          "~/Library/Application Support/Code/User/settings.json",
          {
            claude: { installed: true, version: "2.1.48", mode: "official" },
            codex: { installed: true, version: "0.9.10", mode: "official" },
            agy: { installed: true, version: "1.4.2", mode: "tako" },
          },
        ),
      },
      {
        id: "cursor",
        name: "Cursor",
        installed: true,
        running: true,
        version: "0.50.3",
        appPath: "/Applications/Cursor.app",
        cliPath: "/usr/local/bin/cursor",
        cliAvailable: true,
        settingsPath: "~/Library/Application Support/Cursor/User/settings.json",
        extensionsDir: "~/.cursor/extensions",
        hasSettingsBackup: false,
        downloadUrl: "https://www.cursor.com/",
        plugins: makePlugins(
          "cursor",
          "~/Library/Application Support/Cursor/User/settings.json",
          {
            claude: { installed: false, version: null, mode: "official" },
            codex: { installed: true, version: "0.9.11", mode: "tako" },
            agy: { installed: false, version: null, mode: "official" },
          },
        ),
      },
      {
        id: "windsurf",
        name: "Windsurf",
        installed: false,
        running: false,
        version: null,
        appPath: null,
        cliPath: null,
        cliAvailable: false,
        settingsPath: "~/Library/Application Support/Windsurf/User/settings.json",
        extensionsDir: "~/.windsurf/extensions",
        hasSettingsBackup: false,
        downloadUrl: "https://windsurf.com/",
        plugins: makePlugins(
          "windsurf",
          "~/Library/Application Support/Windsurf/User/settings.json",
          {
            claude: { installed: false, version: null, mode: "official" },
            codex: { installed: false, version: null, mode: "official" },
            agy: { installed: false, version: null, mode: "official" },
          },
        ),
      },
      {
        id: "vscode-insiders",
        name: "VS Code Insiders",
        installed: false,
        running: false,
        version: null,
        appPath: null,
        cliPath: null,
        cliAvailable: false,
        settingsPath: "~/Library/Application Support/Code - Insiders/User/settings.json",
        extensionsDir: "~/.vscode-insiders/extensions",
        hasSettingsBackup: false,
        downloadUrl: "https://code.visualstudio.com/insiders/",
        plugins: makePlugins(
          "vscode-insiders",
          "~/Library/Application Support/Code - Insiders/User/settings.json",
          {
            claude: { installed: false, version: null, mode: "official" },
            codex: { installed: false, version: null, mode: "official" },
            agy: { installed: false, version: null, mode: "official" },
          },
        ),
      },
    ],
    recommendedEditor: "trae-cn",
    installedEditorCount: 3,
    activeTakoPluginCount: 4,
    localGatewayHealthy,
    localGatewayUrl: "http://127.0.0.1:18419",
    claudeCodeGatewayUrl: "http://127.0.0.1:18419/claude-code",
  };

  const recomputeIdeStats = () => {
    ideSnapshot.localGatewayHealthy = localGatewayHealthy;
    ideSnapshot.installedEditorCount = ideSnapshot.editors.filter((e) => e.installed).length;
    ideSnapshot.activeTakoPluginCount = ideSnapshot.editors.reduce(
      (sum, ed) => sum + ed.plugins.filter((p) => p.mode !== "official").length,
      0,
    );
  };

  const apps = [
    {
      id: "claude",
      name: "Claude Desktop",
      mode: "tako",
      mcpEnabled: true,
      hasBackup: true,
      running: false,
      chineseConfigured: true,
      install: { installed: true, version: "1.0.12", installPath: "/Applications/Claude.app", installKind: "app" },
      diagnostic: { ok: true, issues: [], notes: [] },
      uiPatch: { status: "patched", updateAvailable: false, note: null },
    },
    {
      id: "codex",
      name: "Codex",
      mode: "fusion",
      mcpEnabled: true,
      hasBackup: true,
      running: false,
      chineseConfigured: true,
      install: { installed: true, version: "0.9.12", installPath: "/Applications/Codex.app", installKind: "app" },
      diagnostic: { ok: true, issues: [], notes: [] },
      uiPatch: { status: "patched", updateAvailable: false, note: null },
    },
    {
      id: "antigravity",
      name: "Antigravity",
      mode: "tako",
      mcpEnabled: true,
      hasBackup: true,
      running: false,
      chineseConfigured: true,
      install: { installed: true, version: "1.9.2", installPath: "/Applications/Antigravity.app", installKind: "app" },
      diagnostic: { ok: true, issues: [], notes: [] },
      uiPatch: { status: "patched", updateAvailable: false, note: null },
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
    tools: [],
    terminals: [],
    recommendedTerminalId: "iterm2",
    defaultWorkDir: "~/workspace",
    localGatewayHealthy,
    localGatewayUrl: "http://127.0.0.1:18419",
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
            localGatewayHealthy,
            localGatewayUrl: "http://127.0.0.1:18419",
            appVersion: "2.4.38",
            os: "macos",
            uiPatchPrompts: [],
          });
        case "get_running_states":
          return Object.fromEntries(apps.map((a) => [a.id, a.running]));
        case "sync_window_theme":
          return null;
        case "fetch_tako_announcements":
          return [];
        case "get_cloud_seats_snapshot":
          return { allowed: false, seats: [], checkedAtUnix: 0 };
        case "get_extensions_summary":
          return {
            mcpCount: 5,
            skillsCount: 4,
            skillsUpdatableCount: 0,
            pluginsCount: 2,
            promptsCount: 3,
          };
        case "get_cli_tools_snapshot":
          return clone(cliSnapshot);
        case "get_growth_summary":
        case "get_growth_snapshot":
          return {
            supported: true,
            accountKey: "101",
            fetchedAtUnix: 1764565200,
            stale: false,
            usage: null,
            referral: null,
            error: null,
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
          recomputeIdeStats();
          return clone(ideSnapshot);
        case "set_ide_plugin_mode": {
          const ed = ideSnapshot.editors.find((e) => e.id === args.editorId);
          const plugin = ed?.plugins.find((p) => p.id === args.pluginId);
          if (plugin) {
            plugin.mode = args.mode;
            plugin.mcpEnabled = args.mode !== "official";
          }
          if (ed) ed.hasSettingsBackup = true;
          recomputeIdeStats();
          return clone({
            editorId: args.editorId,
            pluginId: args.pluginId,
            message: `${ed?.name ?? args.editorId} · ${plugin?.name ?? args.pluginId} 已切换至 ${args.mode}`,
            needsEditorRestart: true,
            snapshot: ideSnapshot,
          });
        }
        case "apply_ide_claude_code_all_editors": {
          const appliedEditors = [];
          for (const ed of ideSnapshot.editors) {
            if (!ed.installed) continue;
            const cc = ed.plugins.find((p) => p.id === "claude-code");
            if (cc) {
              cc.mode = args.mode;
              cc.mcpEnabled = args.mode !== "official";
              appliedEditors.push(ed.id);
            }
          }
          recomputeIdeStats();
          return clone({
            appliedEditors,
            failedEditors: [],
            message: `已批量同步 ${appliedEditors.length} 个编辑器的 Claude Code 至 ${args.mode}`,
            snapshot: ideSnapshot,
          });
        }
        case "install_ide_plugin": {
          const ed = ideSnapshot.editors.find((e) => e.id === args.editorId);
          const plugin = ed?.plugins.find((p) => p.id === args.pluginId);
          if (plugin) {
            plugin.installed = true;
            plugin.version = "1.5.0";
          }
          recomputeIdeStats();
          return clone({
            editorId: args.editorId,
            pluginId: args.pluginId,
            message: `已安装 ${plugin?.name ?? args.pluginId}`,
            needsEditorRestart: true,
            snapshot: ideSnapshot,
          });
        }
        case "uninstall_ide_plugin": {
          const ed = ideSnapshot.editors.find((e) => e.id === args.editorId);
          const plugin = ed?.plugins.find((p) => p.id === args.pluginId);
          if (plugin) {
            plugin.installed = false;
            plugin.version = null;
          }
          recomputeIdeStats();
          return clone({
            editorId: args.editorId,
            pluginId: args.pluginId,
            message: `已卸载 ${plugin?.name ?? args.pluginId}`,
            needsEditorRestart: true,
            snapshot: ideSnapshot,
          });
        }
        case "launch_ide_editor": {
          const ed = ideSnapshot.editors.find((e) => e.id === args.editorId);
          if (ed) ed.running = true;
          recomputeIdeStats();
          return clone({
            editorId: args.editorId,
            pluginId: null,
            message: `已打开 ${ed?.name ?? args.editorId}`,
            needsEditorRestart: false,
            snapshot: ideSnapshot,
          });
        }
        case "restart_ide_editor": {
          const ed = ideSnapshot.editors.find((e) => e.id === args.editorId);
          if (ed) ed.running = true;
          recomputeIdeStats();
          return clone({
            editorId: args.editorId,
            pluginId: null,
            message: `已重启 ${ed?.name ?? args.editorId}`,
            needsEditorRestart: false,
            snapshot: ideSnapshot,
          });
        }
        case "restore_ide_editor_backup": {
          const ed = ideSnapshot.editors.find((e) => e.id === args.editorId);
          const cc = ed?.plugins.find((p) => p.id === "claude-code");
          if (cc) {
            cc.mode = "official";
            cc.mcpEnabled = false;
          }
          recomputeIdeStats();
          return clone({
            editorId: args.editorId,
            pluginId: null,
            message: `已恢复 ${ed?.name ?? args.editorId} 原始 settings.json 备份`,
            needsEditorRestart: true,
            snapshot: ideSnapshot,
          });
        }
        case "ensure_local_gateway":
          localGatewayHealthy = true;
          recomputeIdeStats();
          return true;
        case "save_settings":
          Object.assign(state, args.input);
          return clone(state);
        case "open_url":
        case "open_local_path":
          return null;
        default:
          return null;
      }
    },
  };
}

async function assertCleanLayout(page, label) {
  const audit = await page.evaluate(() => {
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
    return { docOverflow, brokenImgs };
  });
  assert.ok(
    audit.docOverflow <= 1,
    `[${label}] Horizontal overflow ${audit.docOverflow}px`,
  );
  assert.deepEqual(audit.brokenImgs, [], `[${label}] Broken images detected`);
}

async function navigateToIdePlugins(page) {
  const openBtn = page.getByTestId("open-ide-plugins-page");
  await openBtn.waitFor({ state: "visible", timeout: 10000 });
  await openBtn.click();
  await page.getByTestId("ide-plugins-panel").waitFor({ state: "visible", timeout: 10000 });
}

async function getCalls(page) {
  return page.evaluate(() => window.__PAGE09_TEST__.calls);
}

const server = await createServer({
  root,
  server: { host: "127.0.0.1", port: 0, strictPort: false, hmr: false },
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

  // =========================================================================
  // Scenario A: Light Theme — Full Interactive IDE Plugin Flow
  // =========================================================================
  {
    const page = await browser.newPage({
      viewport: { width: 1040, height: 780 },
      colorScheme: "light",
    });
    page.setDefaultTimeout(8000);
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.addInitScript(installPage09Mock, {
      theme: "light",
      selectedIdeEditor: "trae-cn",
      localGatewayHealthy: true,
    });
    await page.goto(url, { waitUntil: "domcontentloaded" });

    // 1. Navigate to ide-plugins route
    await navigateToIdePlugins(page);
    assert.equal(
      await page.evaluate(() => document.documentElement.dataset.theme),
      "light",
      "Light theme must be active",
    );

    // 2. Gateway health indicator visible when active
    const gwIndicator = page.getByTestId("ide-gateway-indicator");
    await gwIndicator.waitFor({ state: "visible" });
    assert.match(await gwIndicator.innerText(), /本地网关正常/);

    // 3. Installed vs Uninstalled editors: installed cards visible, uninstalled collapsed by default
    for (const id of ["trae-cn", "vscode", "cursor"]) {
      await page.getByTestId(`ide-panel-editor-${id}`).waitFor({ state: "visible" });
    }
    const uninstalledSummary = page.getByTestId("ide-uninstalled-editors-summary");
    await uninstalledSummary.waitFor({ state: "visible" });
    assert.match(await uninstalledSummary.innerText(), /Windsurf/);
    assert.match(await uninstalledSummary.innerText(), /VS Code Insiders/);
    assert.equal(
      await page.getByTestId("ide-panel-editor-windsurf").count(),
      0,
      "Uninstalled editors must be collapsed by default",
    );

    await assertCleanLayout(page, "light-default");
    const shot1 = path.join(screenshotDir, "01-light-installed-default.png");
    await page.screenshot({ path: shot1, fullPage: true });
    savedScreenshots.push(shot1);

    // 4. Expand uninstalled summary and select Windsurf (uninstalled editor)
    await page.getByTestId("ide-uninstalled-editors-toggle").click();
    await page.getByTestId("ide-panel-editor-windsurf").waitFor({ state: "visible" });
    await page.getByTestId("ide-panel-editor-vscode-insiders").waitFor({ state: "visible" });
    await page.getByTestId("ide-panel-editor-windsurf").click();

    // Uninstalled editor renders compact card without giant disabled plugin cards by default
    await page.getByTestId("ide-editor-uninstalled-card").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("ide-detail-card-claude-code").count(),
      0,
      "Uninstalled editor plugin cards must stay collapsed by default",
    );
    await page.waitForTimeout(220);
    await assertCleanLayout(page, "light-uninstalled-windsurf");
    const shot2 = path.join(screenshotDir, "02-light-uninstalled-windsurf.png");
    await page.screenshot({ path: shot2, fullPage: true });
    savedScreenshots.push(shot2);

    // Verify optional preconfig disclosure still works
    await page.getByTestId("ide-uninstalled-preconfig-toggle").click();
    await page.getByTestId("ide-detail-card-claude-code").waitFor({ state: "visible" });

    // 5. Switch to VS Code — test mode switching (Official / Fusion / Tako) + restart prompt
    await page.getByTestId("ide-panel-editor-vscode").click();
    await page.getByTestId("ide-detail-card-codex").waitFor({ state: "visible" });

    // Switch Codex: official -> fusion -> tako -> official
    await page.getByTestId("ide-detail-mode-codex-fusion").click();
    await page.getByTestId("ide-editor-restart-banner").waitFor({ state: "visible" });
    assert.match(
      await page.getByTestId("ide-editor-restart-btn").innerText(),
      /重启生效/,
    );

    await page.getByTestId("ide-detail-mode-codex-tako").click();
    await page.getByTestId("ide-detail-mode-claude-code-tako").click();

    await page.waitForTimeout(220);
    await assertCleanLayout(page, "light-vscode-restart-prompt");
    const shot3 = path.join(screenshotDir, "03-light-mode-switch-restart-prompt.png");
    await page.screenshot({ path: shot3, fullPage: true });
    savedScreenshots.push(shot3);

    await page.getByTestId("ide-detail-mode-claude-code-official").click();

    // Restart VS Code and confirm restart prompt clears
    await page.getByTestId("ide-editor-restart-btn").click();
    await page.getByTestId("ide-editor-restart-banner").waitFor({ state: "hidden" });

    // 6. Switch to Trae CN — test install / uninstall plugin IPC calls
    await page.getByTestId("ide-panel-editor-trae-cn").click();
    await page.getByTestId("ide-detail-install-antigravity").waitFor({ state: "visible" });
    await page.getByTestId("ide-detail-install-antigravity").click();
    await page.getByTestId("ide-detail-uninstall-antigravity").waitFor({ state: "visible" });

    await page.getByTestId("ide-detail-uninstall-antigravity").click();
    await page.getByTestId("ide-detail-install-antigravity").waitFor({ state: "visible" });

    // 7. Batch Claude Code mode switch across installed editors
    await page.getByTestId("ide-batch-claude-tako").click();
    await page.getByTestId("ide-batch-claude-official").click();

    // 8. Backup restore confirm flow + collapsible diagnostics drawer
    await page.getByTestId("ide-editor-restore-btn").click();
    await page.getByTestId("ide-editor-restore-confirm").waitFor({ state: "visible" });
    await page.getByTestId("ide-editor-restore-confirm").click();

    await page.getByTestId("ide-detail-diag-toggle-claude-code").click();
    assert.match(
      await page.getByTestId("ide-detail-card-claude-code").innerText(),
      /anthropic\.claude-code/,
    );
    await page.getByTestId("ide-detail-diag-toggle-claude-code").click();

    // Assert all expected IPC calls were fired accurately
    const calls = await getCalls(page);
    const hasCall = (cmd, pred) =>
      calls.some((c) => c.command === cmd && (!pred || pred(c.args)));

    assert.ok(
      hasCall("set_ide_plugin_mode", (a) => a.editorId === "vscode" && a.pluginId === "codex" && a.mode === "fusion"),
      "Missing set_ide_plugin_mode(vscode, codex, fusion)",
    );
    assert.ok(
      hasCall("set_ide_plugin_mode", (a) => a.editorId === "vscode" && a.pluginId === "codex" && a.mode === "tako"),
      "Missing set_ide_plugin_mode(vscode, codex, tako)",
    );
    assert.ok(
      hasCall("set_ide_plugin_mode", (a) => a.editorId === "vscode" && a.pluginId === "claude-code" && a.mode === "tako"),
      "Missing set_ide_plugin_mode(vscode, claude-code, tako)",
    );
    assert.ok(
      hasCall("set_ide_plugin_mode", (a) => a.editorId === "vscode" && a.pluginId === "claude-code" && a.mode === "official"),
      "Missing set_ide_plugin_mode(vscode, claude-code, official)",
    );
    assert.ok(
      hasCall("restart_ide_editor", (a) => a.editorId === "vscode"),
      "Missing restart_ide_editor(vscode)",
    );
    assert.ok(
      hasCall("install_ide_plugin", (a) => a.editorId === "trae-cn" && a.pluginId === "antigravity"),
      "Missing install_ide_plugin(trae-cn, antigravity)",
    );
    assert.ok(
      hasCall("uninstall_ide_plugin", (a) => a.editorId === "trae-cn" && a.pluginId === "antigravity"),
      "Missing uninstall_ide_plugin(trae-cn, antigravity)",
    );
    assert.ok(
      hasCall("apply_ide_claude_code_all_editors", (a) => a.mode === "tako"),
      "Missing batch apply_ide_claude_code_all_editors(tako)",
    );
    assert.ok(
      hasCall("apply_ide_claude_code_all_editors", (a) => a.mode === "official"),
      "Missing batch apply_ide_claude_code_all_editors(official)",
    );
    assert.ok(
      hasCall("restore_ide_editor_backup", (a) => a.editorId === "trae-cn"),
      "Missing restore_ide_editor_backup(trae-cn)",
    );

    assert.deepEqual(pageErrors, [], `Light scenario pageerror: ${pageErrors.join("; ")}`);
    await page.close();
  }

  // =========================================================================
  // Scenario B: Dark Theme — Cursor + Unhealthy Gateway Fix + Restart Prompt
  // =========================================================================
  {
    const page = await browser.newPage({
      viewport: { width: 1040, height: 780 },
      colorScheme: "dark",
    });
    page.setDefaultTimeout(8000);
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.addInitScript(installPage09Mock, {
      theme: "dark",
      selectedIdeEditor: "cursor",
      localGatewayHealthy: false,
    });
    await page.goto(url, { waitUntil: "domcontentloaded" });

    await navigateToIdePlugins(page);
    assert.equal(
      await page.evaluate(() => document.documentElement.dataset.theme),
      "dark",
      "Dark theme must be active",
    );

    // Gateway unhealthy state + fix button visible
    await page.getByTestId("ide-gateway-indicator").waitFor({ state: "visible" });
    assert.match(await page.getByTestId("ide-gateway-indicator").innerText(), /本地网关未运行/);
    await page.getByTestId("ide-gateway-fix-btn").waitFor({ state: "visible" });

    await assertCleanLayout(page, "dark-cursor-gateway-down");
    const shot4 = path.join(screenshotDir, "04-dark-cursor-gateway-warning.png");
    await page.screenshot({ path: shot4, fullPage: true });
    savedScreenshots.push(shot4);

    // Start local gateway via IPC and verify recovery
    await page.getByTestId("ide-gateway-fix-btn").click();
    await page.getByTestId("ide-gateway-fix-btn").waitFor({ state: "hidden" });
    assert.match(await page.getByTestId("ide-gateway-indicator").innerText(), /本地网关正常/);

    // Switch to Trae CN & trigger restart prompt in dark mode
    await page.getByTestId("ide-panel-editor-trae-cn").click();
    await page.getByTestId("ide-detail-mode-codex-tako").click();
    await page.getByTestId("ide-editor-restart-banner").waitFor({ state: "visible" });

    await page.waitForTimeout(220);
    await assertCleanLayout(page, "dark-trae-active");
    const shot5 = path.join(screenshotDir, "05-dark-trae-active.png");
    await page.screenshot({ path: shot5, fullPage: true });
    savedScreenshots.push(shot5);

    const calls = await getCalls(page);
    assert.ok(
      calls.some((c) => c.command === "ensure_local_gateway"),
      "Missing ensure_local_gateway call",
    );
    assert.deepEqual(pageErrors, [], `Dark scenario pageerror: ${pageErrors.join("; ")}`);
    await page.close();
  }

  // =========================================================================
  // Scenario C: Narrow Viewport Responsive Check (760x680, Light)
  // =========================================================================
  {
    const page = await browser.newPage({
      viewport: { width: 760, height: 680 },
      colorScheme: "light",
    });
    page.setDefaultTimeout(8000);
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.addInitScript(installPage09Mock, {
      theme: "light",
      selectedIdeEditor: "vscode",
      localGatewayHealthy: true,
    });
    await page.goto(url, { waitUntil: "domcontentloaded" });
    await navigateToIdePlugins(page);

    await assertCleanLayout(page, "light-narrow-760");
    const shot6 = path.join(screenshotDir, "06-light-narrow-responsive.png");
    await page.screenshot({ path: shot6, fullPage: true });
    savedScreenshots.push(shot6);

    assert.deepEqual(pageErrors, [], `Narrow scenario pageerror: ${pageErrors.join("; ")}`);
    await page.close();
  }

  console.log("PASS: Page 09 (IdePluginsPanel) E2E suite passed all checks with 0 pageerror.");
  console.log("Screenshots saved:");
  for (const s of savedScreenshots) console.log(`  - ${s}`);
} finally {
  if (browser) await browser.close();
  await server.close();
}
