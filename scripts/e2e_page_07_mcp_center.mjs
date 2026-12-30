import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const screenshotDir =
  path.join(process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"), "page-07-mcp-center");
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

function installMcpCenterMock(config) {
  localStorage.setItem("tako-switch-theme", config.theme ?? "light");
  localStorage.setItem("tako-switch-density", config.density ?? "compact");

  const clone = (v) => structuredClone(v);
  const calls = [];
  window.__IPC_CALLS__ = calls;

  const baseOrigin = "https://tako.shiroha.tech";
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
    uiMode: "developer",
    uiModeSelected: true,
    hideGrowthCard: false,
    mcp: {
      image: true,
      video: true,
      audio: true,
      search: true,
      consult: true,
      webPage: false,
      outputDir: "/Users/shiroha/Downloads/Tako",
      consultModel: "gpt-6.2-sol",
    },
  };

  const apps = [
    { id: "claude", name: "Claude Desktop", mode: "tako", mcpEnabled: true, installed: true },
    { id: "codex", name: "Codex", mode: "fusion", mcpEnabled: true, installed: true },
    { id: "antigravity", name: "Antigravity", mode: "tako", mcpEnabled: true, installed: true },
    { id: "workbuddy", name: "WorkBuddy", mode: "official", mcpEnabled: false, installed: true },
    { id: "dsh-tako", name: "DeepSeek", mode: "official", mcpEnabled: false, installed: false },
  ].map((item) => ({
    id: item.id,
    name: item.name,
    mode: item.mode,
    mcpEnabled: item.mcpEnabled,
    hasBackup: true,
    running: false,
    chineseConfigured: true,
    install: {
      installed: item.installed,
      version: item.installed ? "1.6.0" : null,
      installPath: item.installed ? `/Applications/${item.name}.app` : null,
      installKind: item.installed ? "app" : null,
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
  }));

  const account = {
    loggedIn: true,
    baseUrl: baseOrigin,
    maskedKey: "cr_aaaa…1111",
    userName: "ShirohaAlice",
    keyName: "takoswitch@mac",
    activeKeyId: "key-a",
    activeKeyAlias: "主力密钥",
    displayLabel: "ShirohaAlice - 主力密钥",
    savedKeys: [
      {
        id: "key-a",
        maskedKey: "cr_aaaa…1111",
        userName: "ShirohaAlice",
        keyName: "takoswitch@mac",
        alias: "主力密钥",
        displayLabel: "ShirohaAlice - 主力密钥",
        authSource: "oauth",
        active: true,
      },
    ],
    planName: "Pro",
    walletRemain: 6170000,
    walletUsed: 44050000,
    walletRemainUsd: 12.34,
    walletUsedUsd: 88.1,
    quota: null,
    growthSupported: false,
    accountMode: "personal",
    usageScope: "account",
    referralEnabled: true,
    tokenQuota: null,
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
            appVersion: "2.3.20",
            os: "macos",
            uiPatchPrompts: [],
          });
        case "get_running_states":
          return Object.fromEntries(apps.map((a) => [a.id, false]));
        case "sync_window_theme":
          return null;
        case "get_edgeone_status":
          return {
            nodeAvailable: true,
            nodeVersion: "v20.11.0",
            nodeManaged: false,
            cliInstalled: true,
            cliVersion: "1.2.0",
            cliPath: "/usr/local/bin/edgeone",
            ready: true,
            authenticated: true,
            authMode: "login",
            accountName: "shiroha",
            accountId: "eo-1001",
            workspaceId: "ws-1",
            workspaceName: "Default",
            plan: "Free",
            workspaceStatus: "active",
            workspaces: [],
            error: null,
          };
        case "list_edgeone_sites":
          return [
            {
              id: "site-1",
              projectName: "tako-landing",
              url: "https://tako-landing.edgeone.app",
              environment: "production",
              area: "global",
              source: "mcp",
              localSourceExists: true,
              pinned: false,
              deployedAt: 1764500000,
              deployCount: 2,
              history: [],
            },
          ];
        case "get_extensions_summary":
          return {
            mcpCount: 2,
            skillsCount: 3,
            skillsUpdatableCount: 0,
            pluginsCount: 1,
            promptsCount: 2,
          };
        case "save_settings": {
          const patch = args.input ?? {};
          if (patch.mcp) {
            state.mcp = { ...state.mcp, ...patch.mcp };
          }
          Object.assign(state, { ...patch, mcp: state.mcp });
          return clone(state);
        }
        case "get_growth_summary":
          return {
            supported: false,
            accountKey: "101",
            fetchedAtUnix: 0,
            stale: false,
            usage: null,
            referral: null,
            error: null,
          };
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
try {
  await server.listen();
  const address = server.httpServer.address();
  const port = typeof address === "object" && address ? address.port : 1420;
  const url = `http://127.0.0.1:${port}/`;

  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  async function openMcpCenter(theme) {
    const context = await browser.newContext({
      viewport: { width: 960, height: 780 },
    });
    const page = await context.newPage();
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.addInitScript(installMcpCenterMock, {
      theme,
      density: "compact",
    });
    await page.goto(url, { waitUntil: "networkidle" });

    // Navigate from Overview -> MCP Center
    await page.getByTestId("open-mcp-center").waitFor({ state: "visible" });
    await page.getByTestId("open-mcp-center").click();
    await page.getByTestId("mcp-master-bar").waitFor({ state: "visible" });
    await page.getByTestId("mcp-client-sync-card").waitFor({ state: "visible" });
    await page.getByTestId("mcp-output-dir-card").waitFor({ state: "visible" });

    return { context, page, pageErrors };
  }

  // =========================================================================
  // 1. Light Theme: Full Functional + Subtraction Verification
  // =========================================================================
  {
    const { context, page, pageErrors } = await openMcpCenter("light");

    // 1a. Verify all 6 core capability cards & toggles are visible
    const coreKeys = [
      { key: "search", attr: "tako_web_search" },
      { key: "image", attr: "tako_generate_image" },
      { key: "video", attr: "tako_generate_video" },
      { key: "audio", attr: "tako_generate_audio" },
      { key: "consult", attr: "tako_consult" },
    ];
    for (const { key, attr } of coreKeys) {
      const card = page.getByTestId(`mcp-card-${key}`);
      await card.waitFor({ state: "visible" });
      assert.equal(
        await card.getAttribute("data-mcp-tool"),
        attr,
        `Card ${key} must bind data-mcp-tool=${attr}`,
      );
      await page.getByTestId(`toggle-mcp-${key}`).waitFor({ state: "visible" });
    }
    await page.getByTestId("mcp-webpage-bridge").waitFor({ state: "visible" });
    await page.getByTestId("mcp-toggle-webpage").waitFor({ state: "visible" });

    // 1b. Verify bloated live demo theater noise is NOT rendered on main page
    assert.equal(
      await page.getByTestId("mcp-inline-theater").count(),
      0,
      "McpInlineTheater must not mount on main MCP Center page by default",
    );
    assert.equal(
      await page.getByText("体验能力 →").count(),
      0,
      "Per-card '体验能力 →' theater noise links must be removed",
    );
    assert.equal(
      await page.getByTestId("mcp-replay-stream").count(),
      0,
      "Bloated replay animation trigger must be removed",
    );

    // Screenshot Light clean default state
    await page.screenshot({
      path: path.join(screenshotDir, "mcp-center-light.png"),
      fullPage: true,
    });

    // 1c. Toggle each core capability + webPage and verify save_settings IPC
    const getSaveSettingsCalls = async () =>
      page.evaluate(() =>
        window.__IPC_CALLS__.filter((c) => c.command === "save_settings"),
      );

    for (const { key } of coreKeys) {
      const beforeCount = (await getSaveSettingsCalls()).length;
      await page.getByTestId(`toggle-mcp-${key}`).click();
      await page.waitForFunction(
        (prev) =>
          window.__IPC_CALLS__.filter((c) => c.command === "save_settings")
            .length > prev,
        beforeCount,
      );
      const latest = (await getSaveSettingsCalls()).at(-1);
      assert.equal(
        latest.args.input.mcp[key],
        false,
        `Toggling ${key} off must send save_settings with mcp.${key}=false`,
      );
    }

    // Verify count dropped to 0/5 and master switch turned off
    const masterBarAfterOff = await page.getByTestId("mcp-master-bar").innerText();
    assert.ok(
      masterBarAfterOff.includes("0/5"),
      `Expected master bar to display 0/5, got: ${masterBarAfterOff}`,
    );

    // Toggle Master switch back ON -> all 5 core capabilities true in one save_settings call
    const beforeMasterOn = (await getSaveSettingsCalls()).length;
    await page.getByTestId("mcp-master-toggle").click();
    await page.waitForFunction(
      (prev) =>
        window.__IPC_CALLS__.filter((c) => c.command === "save_settings")
          .length > prev,
      beforeMasterOn,
    );
    const masterOnCall = (await getSaveSettingsCalls()).at(-1);
    for (const { key } of coreKeys) {
      assert.equal(
        masterOnCall.args.input.mcp[key],
        true,
        `Master toggle ON must enable mcp.${key}`,
      );
    }

    // Toggle webPage ON -> save_settings with webPage=true
    const beforeWebPage = (await getSaveSettingsCalls()).length;
    await page.getByTestId("mcp-toggle-webpage").click();
    await page.waitForFunction(
      (prev) =>
        window.__IPC_CALLS__.filter((c) => c.command === "save_settings")
          .length > prev,
      beforeWebPage,
    );
    const webPageCall = (await getSaveSettingsCalls()).at(-1);
    assert.equal(
      webPageCall.args.input.mcp.webPage,
      true,
      "Toggling webPage must send save_settings with mcp.webPage=true",
    );

    // Switch consult default model inline
    const beforeConsult = (await getSaveSettingsCalls()).length;
    await page
      .getByTestId("mcp-consult-model-select")
      .selectOption("claude-opus-5-5");
    await page.waitForFunction(
      (prev) =>
        window.__IPC_CALLS__.filter((c) => c.command === "save_settings")
          .length > prev,
      beforeConsult,
    );
    const consultCall = (await getSaveSettingsCalls()).at(-1);
    assert.equal(
      consultCall.args.input.mcp.consultModel,
      "claude-opus-5-5",
      "Selecting consult model must send save_settings with mcp.consultModel",
    );

    // Regression check: toggling webPage/consultModel after Master ON must NOT clobber core 5/5 state
    const masterBarStillOn = await page.getByTestId("mcp-master-bar").innerText();
    assert.ok(
      masterBarStillOn.includes("5/5"),
      `Master toggle 5/5 must remain preserved after webPage & consultModel updates, got: ${masterBarStillOn}`,
    );

    // 1d. Verify Client Sync Status Card & Refresh
    const syncCardText = await page.getByTestId("mcp-client-sync-card").innerText();
    assert.ok(
      syncCardText.includes("已挂载 3 / 5 个客户端") &&
        syncCardText.includes("本地网关在线"),
      `Unexpected client sync summary: ${syncCardText}`,
    );
    assert.ok(
      (await page.getByTestId("mcp-client-sync-claude").innerText()).includes(
        "已同步挂载",
      ),
      "Claude should display 已同步挂载",
    );
    assert.ok(
      (await page.getByTestId("mcp-client-sync-workbuddy").innerText()).includes(
        "未挂载",
      ),
      "WorkBuddy should display 未挂载",
    );
    assert.ok(
      (await page.getByTestId("mcp-client-sync-dsh-tako").innerText()).includes(
        "未安装",
      ),
      "DeepSeek should display 未安装",
    );

    const dashCountBefore = await page.evaluate(
      () => window.__IPC_CALLS__.filter((c) => c.command === "get_dashboard").length,
    );
    await page.getByTestId("mcp-client-sync-refresh").click();
    await page.waitForFunction(
      (prev) =>
        window.__IPC_CALLS__.filter((c) => c.command === "get_dashboard").length >
        prev,
      dashCountBefore,
    );

    // 1e. Verify Output Directory Save & Reset
    const dirInput = page.getByTestId("mcp-output-dir-input");
    assert.equal(
      await dirInput.inputValue(),
      "/Users/shiroha/Downloads/Tako",
      "Output directory input must hydrate initial mcp.outputDir",
    );
    await dirInput.fill("/Users/shiroha/Media/TakoOut");
    const beforeDirSave = (await getSaveSettingsCalls()).length;
    await page.getByTestId("mcp-output-dir-save").click();
    await page.waitForFunction(
      (prev) =>
        window.__IPC_CALLS__.filter((c) => c.command === "save_settings")
          .length > prev,
      beforeDirSave,
    );
    const dirSaveCall = (await getSaveSettingsCalls()).at(-1);
    assert.equal(
      dirSaveCall.args.input.mcp.outputDir,
      "/Users/shiroha/Media/TakoOut",
      "Saving output dir must persist via save_settings",
    );

    const beforeDirReset = (await getSaveSettingsCalls()).length;
    await page.getByTestId("mcp-output-dir-reset").click();
    await page.waitForFunction(
      (prev) =>
        window.__IPC_CALLS__.filter((c) => c.command === "save_settings")
          .length > prev,
      beforeDirReset,
    );
    const dirResetCall = (await getSaveSettingsCalls()).at(-1);
    assert.equal(
      dirResetCall.args.input.mcp.outputDir,
      "",
      "Resetting output dir must clear mcp.outputDir",
    );

    // 1f. Verify Slim On-Demand Drawer still opens cleanly and closes
    await page.getByTestId("open-mcp-demo").click();
    await page.getByTestId("mcp-inline-theater").waitFor({ state: "visible" });
    await page.waitForTimeout(300);
    await page.screenshot({
      path: path.join(screenshotDir, "mcp-center-drawer-light.png"),
      fullPage: false,
    });
    await page.getByRole("button", { name: "关闭能力体验抽屉", exact: true }).click();
    assert.equal(await page.getByTestId("mcp-inline-theater").count(), 0);

    // Check horizontal overflow
    const overflowLight = await page.evaluate(
      () => document.documentElement.scrollWidth > document.documentElement.clientWidth,
    );
    assert.equal(overflowLight, false, "Light theme must have no horizontal overflow");
    assert.deepEqual(pageErrors, [], `Light theme pageerrors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  // =========================================================================
  // 2. Dark Theme: Render, Contrast & Layout Check
  // =========================================================================
  {
    const { context, page, pageErrors } = await openMcpCenter("dark");
    const themeAttr = await page.evaluate(() =>
      document.documentElement.getAttribute("data-theme"),
    );
    assert.equal(themeAttr, "dark", "Dark theme must set data-theme='dark' on <html>");

    // Verify all 6 toggles + sync card + output dir card render cleanly in dark mode
    await page.getByTestId("mcp-master-toggle").waitFor({ state: "visible" });
    await page.getByTestId("toggle-mcp-search").waitFor({ state: "visible" });
    await page.getByTestId("mcp-toggle-webpage").waitFor({ state: "visible" });
    await page.getByTestId("mcp-client-sync-card").waitFor({ state: "visible" });
    await page.getByTestId("mcp-output-dir-card").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("mcp-inline-theater").count(), 0);

    await page.screenshot({
      path: path.join(screenshotDir, "mcp-center-dark.png"),
      fullPage: true,
    });

    const overflowDark = await page.evaluate(
      () => document.documentElement.scrollWidth > document.documentElement.clientWidth,
    );
    assert.equal(overflowDark, false, "Dark theme must have no horizontal overflow");
    assert.deepEqual(pageErrors, [], `Dark theme pageerrors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  console.log(
    `PASS: Page 07 MCP Center E2E succeeded (Light & Dark, 0 pageerror). Screenshots: ${screenshotDir}`,
  );
} finally {
  if (browser) await browser.close();
  await server.close();
}
