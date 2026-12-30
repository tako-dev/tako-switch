import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const SCREENSHOT_DIR =
  process.env.WEBPAGE_E2E_SHOTS ??
  path.join(process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"), "page-10-webpage");

fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });

function installMock(init) {
  const { theme, density, authenticated, runtimeReady, initialSites } = init;
  localStorage.setItem("tako-switch-theme", theme);
  localStorage.setItem("tako-switch-density", density);

  const listeners = new Map();
  let listenerSeq = 1;
  const emitEvent = (event, payload) => {
    for (const fn of listeners.get(event) ?? []) {
      fn({ event, id: 1, payload });
    }
  };

  let edgeOneStatus = authenticated
    ? {
        nodeAvailable: true,
        nodeVersion: "v22.14.0",
        nodeManaged: true,
        cliInstalled: true,
        cliVersion: "1.7.7",
        cliPath: "~/.tako/switch/edgeone/cli/node_modules/edgeone/edgeone-bin/edgeone.js",
        ready: true,
        hasLocalCredentials: true,
        authenticated: true,
        authMode: "login",
        accountName: "tako-dev@edgeone.cn",
        accountId: "1196768261",
        workspaceId: "zone-personal",
        workspaceName: "个人空间",
        plan: "Pro",
        workspaceStatus: "Active",
        workspaces: [
          { id: "zone-personal", name: "个人空间", plan: "Pro", status: "Active", available: true, current: true, cached: true },
          { id: "zone-team", name: "Tako 团队空间", plan: "Enterprise", status: "Active", available: true, current: false, cached: true },
        ],
        error: null,
        cached: true,
        checkedAt: Date.now() - 8000,
      }
    : {
        nodeAvailable: Boolean(runtimeReady),
        nodeVersion: runtimeReady ? "v22.14.0" : null,
        nodeManaged: Boolean(runtimeReady),
        cliInstalled: Boolean(runtimeReady),
        cliVersion: runtimeReady ? "1.7.7" : null,
        cliPath: runtimeReady ? "~/.tako/switch/edgeone/cli/edgeone.js" : null,
        ready: Boolean(runtimeReady),
        hasLocalCredentials: false,
        authenticated: false,
        authMode: null,
        accountName: null,
        accountId: null,
        workspaceId: null,
        workspaceName: null,
        plan: null,
        workspaceStatus: null,
        workspaces: [],
        error: null,
        cached: true,
        checkedAt: Date.now(),
      };

  let sites = structuredClone(initialSites ?? []);

  const envStore = {
    production: [{ key: "API_BASE_URL", value: "https://api.example.com", environment: "production" }],
    preview: [{ key: "DEBUG_MODE", value: "true", environment: "preview" }],
  };

  let mcpState = {
    image: true,
    video: true,
    audio: true,
    search: true,
    consult: false,
    webPage: true,
    edgeoneApiToken: null,
    edgeoneProjectName: null,
    outputDir: "~/TakoOutputs",
    consultModel: "gpt-5.4",
  };

  const dashboard = {
    account: {
      loggedIn: true,
      baseUrl: "https://api.tako.example",
      maskedKey: "sk-tako...9999",
      userName: "TakoDev",
      keyName: "Pro Key",
      activeKeyId: "k1",
      displayLabel: "TakoDev - Pro Key",
      savedKeys: [],
      planName: "Pro",
      walletRemain: 50,
      walletUsed: 12,
      walletRemainUsd: 50,
      walletUsedUsd: 12,
      quota: null,
      error: null,
    },
    state: {
      baseUrl: "https://api.tako.example",
      manifestUrl: "",
      fallbackManifestUrl: "",
      autoCheckUpdates: false,
      preferChineseUi: true,
      uiDensity: density,
      themePref: theme,
      uiMode: "developer",
      uiModeSelected: true,
      mcp: mcpState,
      hiddenApps: [],
    },
    apps: [
      { id: "claude", name: "Claude Desktop", mode: "tako", mcpEnabled: true, hasBackup: true, running: true, install: { installed: true, version: "2.1.78", installPath: "/Applications/Claude.app", installKind: "app" }, diagnostic: { ok: true, issues: [], notes: [] }, chineseConfigured: true, uiPatch: { status: "patched", patchVersion: "1", hasValidBackup: true, targetAsarPath: null, note: null } },
      { id: "codex", name: "Codex", mode: "tako", mcpEnabled: true, hasBackup: true, running: false, install: { installed: true, version: "0.114.0", installPath: "/Applications/Codex.app", installKind: "app" }, diagnostic: { ok: true, issues: [], notes: [] }, chineseConfigured: true, uiPatch: { status: "not_applicable", patchVersion: null, hasValidBackup: false, targetAsarPath: null, note: null } },
      { id: "antigravity", name: "Antigravity", mode: "official", mcpEnabled: false, hasBackup: false, running: false, install: { installed: true, version: "1.18.4", installPath: "/Applications/Antigravity.app", installKind: "app" }, diagnostic: { ok: true, issues: [], notes: [] }, chineseConfigured: true, uiPatch: { status: "patched", patchVersion: "1", hasValidBackup: true, targetAsarPath: null, note: null } },
      { id: "workbuddy", name: "WorkBuddy", mode: "official", mcpEnabled: false, hasBackup: false, running: false, install: { installed: false, version: null, installPath: null, installKind: null }, diagnostic: { ok: true, issues: [], notes: [] }, chineseConfigured: false, uiPatch: { status: "not_applicable", patchVersion: null, hasValidBackup: false, targetAsarPath: null, note: null } },
      { id: "dsh-tako", name: "DSH Tako", mode: "tako", mcpEnabled: true, hasBackup: false, running: true, install: { installed: true, version: "1.5.2", installPath: "/Applications/DSH.app", installKind: "app" }, diagnostic: { ok: true, issues: [], notes: [] }, chineseConfigured: false, uiPatch: { status: "not_applicable", patchVersion: null, hasValidBackup: false, targetAsarPath: null, note: null } },
    ],
    cachedManifest: null,
    localGatewayHealthy: true,
    localGatewayUrl: "http://127.0.0.1:18419",
    appVersion: "2.4.38",
    os: "macos",
  };

  window.__TAKO_E2E_LOG__ = { savedMcp: [], switchedWorkspaces: [] };

  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener: () => {},
  };

  window.__TAURI_INTERNALS__ = {
    transformCallback: (cb) => {
      const id = listenerSeq++;
      window[`__cb_${id}`] = cb;
      return id;
    },
    invoke: async (cmd, args = {}) => {
      if (cmd === "plugin:event|listen") {
        const fn = window[`__cb_${args.handler}`];
        if (!listeners.has(args.event)) listeners.set(args.event, []);
        listeners.get(args.event).push(fn);
        return args.handler;
      }
      if (cmd === "plugin:event|unlisten") return null;
      if (cmd === "get_dashboard") {
        return { ...dashboard, state: { ...dashboard.state, mcp: { ...mcpState } } };
      }
      if (cmd === "get_running_states") {
        return { claude: true, codex: false, antigravity: false, workbuddy: false, "dsh-tako": true };
      }
      if (cmd === "get_extensions_summary") {
        return { mcpCount: 6, skillsCount: 12, skillsUpdatableCount: 2, pluginsCount: 4, promptsCount: 3 };
      }
      if (
        cmd === "sync_window_theme" ||
        cmd === "open_url" ||
        cmd === "open_local_path" ||
        cmd === "report_frontend_error"
      ) {
        return null;
      }
      if (cmd === "save_settings") {
        if (args.input?.mcp) {
          mcpState = { ...mcpState, ...args.input.mcp };
          window.__TAKO_E2E_LOG__.savedMcp.push({ ...mcpState });
        }
        dashboard.state = { ...dashboard.state, ...args.input, mcp: { ...mcpState } };
        return dashboard.state;
      }
      if (cmd === "get_edgeone_status") {
        return { ...edgeOneStatus, cached: Boolean(args.cacheOnly) };
      }
      if (cmd === "list_edgeone_sites") return [...sites];
      if (cmd === "create_edgeone_sample_site") {
        return {
          path: "/Users/dev/.tako/switch/edgeone/samples/tako-demo-abc12",
          exists: true,
          kind: "folder",
          name: "tako-demo-abc12",
          fileCount: 1,
          totalBytes: 1842,
          hasIndexHtml: true,
          hasPackageJson: false,
          linkedProjectName: null,
          suggestedProjectName: "tako-demo-abc12",
          valid: true,
          warning: null,
        };
      }
      if (cmd === "deploy_edgeone_website") {
        const req = args.req;
        const proj = req.projectName || "tako-demo-abc12";
        emitEvent("edgeone-deploy-progress", {
          stage: "uploading",
          percent: 68,
          message: "正在上传静态资源至腾讯云 EdgeOne...",
          projectName: proj,
          logLine: `[cli] Uploading ${proj}...`,
          elapsedMs: 360,
        });
        await new Promise((r) => setTimeout(r, 60));
        const res = {
          url: `https://${proj}.edgeone.app`,
          projectName: proj,
          projectId: `pages-${proj}`,
          deploymentId: `dep-${Date.now()}`,
          consoleUrl: `https://console.cloud.tencent.com/edgeone/pages/project/pages-${proj}`,
          environment: req.environment || "production",
          area: req.area || "global",
          durationMs: 1180,
        };
        const existing = sites.find((s) => s.projectName === res.projectName);
        sites = [
          {
            id: existing?.id ?? res.projectId,
            projectName: res.projectName,
            projectId: res.projectId,
            url: res.url,
            consoleUrl: res.consoleUrl,
            environment: res.environment,
            area: res.area,
            source: "ui",
            workspaceId: edgeOneStatus.workspaceId,
            workspaceName: edgeOneStatus.workspaceName,
            localSourcePath: req.path,
            localSourceExists: true,
            pinned: existing?.pinned ?? false,
            note: existing?.note ?? null,
            deployedAt: Date.now(),
            deployCount: (existing?.deployCount ?? 0) + 1,
            history: [
              {
                id: res.deploymentId,
                url: res.url,
                deploymentId: res.deploymentId,
                environment: res.environment,
                area: res.area,
                source: "ui",
                deployedAt: Date.now(),
                durationMs: 1180,
              },
              ...(existing?.history ?? []),
            ],
          },
          ...sites.filter((s) => s.projectName !== res.projectName),
        ];
        return res;
      }
      if (cmd === "check_edgeone_sites_health") {
        return (args.urls ?? []).map((url, idx) => ({
          url,
          reachable: true,
          statusCode: 200,
          latencyMs: 64 + idx * 19,
          checkedAt: Date.now(),
          error: null,
        }));
      }
      if (cmd === "update_edgeone_site_meta") {
        const patch = args.patch;
        sites = sites.map((s) =>
          s.id === patch.id
            ? {
                ...s,
                pinned: patch.pinned !== undefined ? patch.pinned : s.pinned,
                note: patch.note !== undefined ? patch.note.trim() || null : s.note,
              }
            : s,
        );
        return [...sites];
      }
      if (cmd === "remove_edgeone_site_record") {
        sites = sites.filter((s) => s.id !== args.id);
        return [...sites];
      }
      if (cmd === "edgeone_env_list") {
        return [...(envStore[args.environment || "production"] ?? [])];
      }
      if (cmd === "edgeone_env_set") {
        const env = args.environment || "production";
        envStore[env] = [
          ...(envStore[env] ?? []).filter((v) => v.key !== args.key),
          { key: args.key, value: args.value, environment: env },
        ];
        return [...envStore[env]];
      }
      if (cmd === "edgeone_env_remove") {
        const env = args.environment || "production";
        envStore[env] = (envStore[env] ?? []).filter((v) => v.key !== args.key);
        return [...envStore[env]];
      }
      if (cmd === "switch_edgeone_workspace") {
        const target = edgeOneStatus.workspaces.find((w) => w.id === args.workspace);
        if (target) {
          edgeOneStatus = {
            ...edgeOneStatus,
            workspaceId: target.id,
            workspaceName: target.name,
            plan: target.plan,
          };
          window.__TAKO_E2E_LOG__.switchedWorkspaces.push(target.id);
        }
        return { ...edgeOneStatus };
      }
      return null;
    },
  };
}

function makeInitialSites() {
  const now = Date.now();
  return [
    {
      id: "pages-portfolio",
      projectName: "portfolio",
      projectId: "pages-portfolio",
      url: "https://portfolio.edgeone.app",
      consoleUrl: "https://console.cloud.tencent.com/edgeone/pages/project/pages-portfolio",
      environment: "production",
      area: "global",
      source: "mcp",
      workspaceId: "zone-personal",
      workspaceName: "个人空间",
      localSourcePath: "/Users/dev/Sites/portfolio",
      localSourceExists: true,
      pinned: true,
      note: "个人主页 V2",
      deployedAt: now - 180_000,
      deployCount: 3,
      history: [
        {
          id: "dep-3",
          url: "https://portfolio.edgeone.app",
          deploymentId: "dep-3",
          environment: "production",
          area: "global",
          source: "mcp",
          deployedAt: now - 180_000,
          durationMs: 2400,
        },
        {
          id: "dep-2",
          url: "https://preview-2.portfolio.edgeone.app",
          deploymentId: "dep-2",
          environment: "preview",
          area: "global",
          source: "ui",
          deployedAt: now - 86_400_000,
          durationMs: 2900,
        },
      ],
    },
    {
      id: "pages-campaign",
      projectName: "campaign-preview",
      projectId: "pages-campaign",
      url: "https://campaign-preview.edgeone.app",
      consoleUrl: "https://console.cloud.tencent.com/edgeone/pages/project/pages-campaign",
      environment: "preview",
      area: "overseas",
      source: "ui",
      workspaceId: "zone-personal",
      workspaceName: "个人空间",
      localSourcePath: "/Users/dev/Sites/campaign",
      localSourceExists: true,
      pinned: false,
      note: null,
      deployedAt: now - 7_200_000,
      deployCount: 1,
      history: [
        {
          id: "dep-c1",
          url: "https://campaign-preview.edgeone.app",
          deploymentId: "dep-c1",
          environment: "preview",
          area: "overseas",
          source: "ui",
          deployedAt: now - 7_200_000,
          durationMs: 3100,
        },
      ],
    },
  ];
}

async function launchBrowser() {
  try {
    return await chromium.launch({
      headless: true,
      executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH || undefined,
    });
  } catch {
    return await chromium.launch({
      channel: process.env.PLAYWRIGHT_CHANNEL ?? "chrome",
      headless: true,
    });
  }
}

async function assertNoHorizontalOverflow(page, label) {
  const ov = await page.evaluate(() => ({
    doc: document.documentElement.scrollWidth,
    main: document.querySelector("main")?.scrollWidth ?? 0,
    w: window.innerWidth,
  }));
  assert.ok(
    ov.doc <= ov.w && ov.main <= ov.w,
    `Horizontal overflow in ${label}: ${JSON.stringify(ov)}`,
  );
}

const server = await createServer({
  root,
  server: { host: "127.0.0.1", port: 0, strictPort: false, hmr: false },
  logLevel: "error",
});

let browser;
const savedShots = [];

try {
  await server.listen();
  const baseUrl = server.resolvedUrls.local[0];
  browser = await launchBrowser();

  // =========================================================================
  // Scenario A: Unauthenticated & Runtime Not Installed (Light & Dark)
  // =========================================================================
  for (const theme of ["light", "dark"]) {
    const ctx = await browser.newContext({
      viewport: { width: 820, height: 650 },
      colorScheme: theme,
    });
    const page = await ctx.newPage();
    page.setDefaultTimeout(8000);
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.addInitScript(installMock, {
      theme,
      density: "compact",
      authenticated: false,
      runtimeReady: false,
      initialSites: [],
    });

    await page.goto(baseUrl, { waitUntil: "networkidle" });
    await page.getByTestId("overview-webpage-card").waitFor();
    await page.getByTestId("open-webpage").click();
    await page.getByTestId("webpage-panel").waitFor();

    // Verify clean on-demand onboarding bar
    await page.getByTestId("webpage-account-bar").waitFor();
    const badgeText = await page.getByTestId("webpage-ondemand-badge").innerText();
    assert.match(badgeText, /按需启用 · 未启用时零后台占用/);
    await page.getByText(/未安装内置部署组件，首次登录时按需下载/).waitFor();
    await page.getByTestId("webpage-login-btn").waitFor();
    await page.getByRole("button", { name: "Token" }).waitFor();

    // Toggle China / Global workspace region selector
    await page.getByRole("button", { name: "国际站" }).click();
    await page.getByRole("button", { name: "中国站" }).click();

    // Verify UI subtraction: no premature Quick Deploy card or duplicate empty-sites CTA
    assert.equal(
      await page.getByTestId("webpage-quick-deploy").count(),
      0,
      "Unauthenticated state should not render Quick Deploy box",
    );
    assert.equal(
      await page.getByTestId("webpage-sites-section").count(),
      0,
      "Unauthenticated zero-site state should not render duplicate empty-sites CTA",
    );

    await assertNoHorizontalOverflow(page, `unauth-${theme}`);

    const shot = path.join(SCREENSHOT_DIR, `unauth-${theme}.png`);
    await page.screenshot({ path: shot });
    savedShots.push(shot);

    // Open & close Help modal
    await page.getByTestId("webpage-help-btn").click();
    await page.getByText("按需启用，零后台占用").waitFor();
    await page.getByRole("button", { name: "知道了" }).click();

    assert.deepEqual(pageErrors, [], `Unauth ${theme} pageerrors: ${pageErrors.join("; ")}`);
    console.log(`PASS Scenario A (Unauthenticated / Runtime Not Installed) [${theme}]`);
    await ctx.close();
  }

  // =========================================================================
  // Scenario B: Authenticated State (Full Features, Light & Dark, 820 & 720)
  // =========================================================================
  for (const theme of ["light", "dark"]) {
    const ctx = await browser.newContext({
      viewport: { width: 820, height: 650 },
      colorScheme: theme,
    });
    const page = await ctx.newPage();
    page.setDefaultTimeout(8000);
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.addInitScript(installMock, {
      theme,
      density: "compact",
      authenticated: true,
      runtimeReady: true,
      initialSites: makeInitialSites(),
    });

    await page.goto(baseUrl, { waitUntil: "networkidle" });
    await page.getByTestId("overview-webpage-card").waitFor();
    await page.getByTestId("open-webpage").click();
    await page.getByTestId("webpage-panel").waitFor();
    await page.getByTestId("webpage-site-row-portfolio").waitFor();
    await page.getByTestId("webpage-site-row-campaign-preview").waitFor();

    // Workspace switch
    const wsSelect = page.getByLabel("切换 EdgeOne 工作空间");
    await wsSelect.selectOption("zone-team");
    await wsSelect.selectOption("zone-personal");

    // MCP allow-AI-deploy toggle off & back on
    const mcpToggle = page.getByTestId("webpage-mcp-toggle");
    assert.equal(await mcpToggle.getAttribute("aria-checked"), "true");
    await mcpToggle.click();
    await page.waitForFunction(
      () => window.__TAKO_E2E_LOG__.savedMcp.at(-1)?.webPage === false,
    );
    await mcpToggle.click();
    await page.waitForFunction(
      () => window.__TAKO_E2E_LOG__.savedMcp.at(-1)?.webPage === true,
    );

    // Batch health probe
    await page.getByTestId("webpage-batch-health-btn").click();
    await page.getByText("200 · 64ms").waitFor();

    // Search & env filter (wait for React useDeferredValue flush before synchronous count assertions)
    await page.getByTestId("webpage-sites-search").fill("campaign");
    await page.getByTestId("webpage-site-row-portfolio").waitFor({ state: "detached" });
    await page.getByTestId("webpage-site-row-campaign-preview").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("webpage-site-row-campaign-preview").count(), 1);
    assert.equal(await page.getByTestId("webpage-site-row-portfolio").count(), 0);
    await page.getByTestId("webpage-sites-search").fill("");
    await page.getByTestId("webpage-site-row-portfolio").waitFor({ state: "visible" });

    await page.getByTestId("webpage-sites-section").getByRole("button", { name: "正式", exact: true }).click();
    await page.getByTestId("webpage-site-row-campaign-preview").waitFor({ state: "detached" });
    assert.equal(await page.getByTestId("webpage-site-row-portfolio").count(), 1);
    assert.equal(await page.getByTestId("webpage-site-row-campaign-preview").count(), 0);
    await page.getByTestId("webpage-sites-section").getByRole("button", { name: "全部", exact: true }).click();
    await page.getByTestId("webpage-site-row-campaign-preview").waitFor({ state: "visible" });

    await assertNoHorizontalOverflow(page, `auth-${theme}`);
    const mainShot = path.join(SCREENSHOT_DIR, `auth-${theme}.png`);
    await page.screenshot({ path: mainShot });
    savedShots.push(mainShot);

    // QR Preview modal
    await page.getByTestId("webpage-site-qr-portfolio").click();
    const qrModal = page.getByTestId("webpage-qr-modal");
    await qrModal.waitFor();
    assert.ok((await qrModal.locator("svg").count()) >= 1, "QR modal must render local SVG");
    if (theme === "light") {
      const qrShot = path.join(SCREENSHOT_DIR, "auth-qr-modal-light.png");
      await page.screenshot({ path: qrShot });
      savedShots.push(qrShot);
    }
    await page.getByLabel("关闭二维码预览").click();
    assert.equal(await qrModal.count(), 0);

    // Env Vars Drawer via site more menu
    await page.getByRole("button", { name: "portfolio 更多操作" }).click();
    await page.getByRole("menuitem", { name: "环境变量管理 (env)" }).click();
    await page.getByText("API_BASE_URL").waitFor();
    await page.getByPlaceholder("KEY（如 API_BASE_URL）").fill("SITE_TAG");
    await page.getByPlaceholder("VALUE").fill("wave1");
    await page.getByRole("button", { name: "写入变量" }).click();
    await page.getByText("SITE_TAG", { exact: true }).waitFor();
    if (theme === "light") {
      const envShot = path.join(SCREENSHOT_DIR, "auth-env-drawer-light.png");
      await page.screenshot({ path: envShot });
      savedShots.push(envShot);
    }
    await page.keyboard.press("Escape");
    await page.waitForTimeout(150);

    // Generate sample site & deploy
    await page.getByRole("button", { name: "生成演示页" }).click();
    await page.getByTestId("webpage-deploy-submit-btn").waitFor();
    await page.getByTestId("webpage-deploy-submit-btn").click();
    await page.getByTestId("webpage-deploy-success").waitFor();
    await page.getByTestId("webpage-site-row-tako-demo-abc12").waitFor();

    // Narrow viewport (720x560) overflow & layout verification
    await page.setViewportSize({ width: 720, height: 560 });
    await page.waitForTimeout(100);
    await assertNoHorizontalOverflow(page, `auth-720-${theme}`);
    const narrowShot = path.join(SCREENSHOT_DIR, `auth-720-${theme}.png`);
    await page.screenshot({ path: narrowShot });
    savedShots.push(narrowShot);

    // Back home -> MCP Center bridge check -> jump back to WebPage (matching test_webpage_ui.mjs)
    await page.getByTestId("topbar-back-home").click();
    await page.getByTestId("open-mcp-center").click();
    await page.getByTestId("mcp-webpage-bridge").waitFor();
    await page.getByTestId("mcp-toggle-webpage").waitFor();
    await page.getByTestId("mcp-goto-webpage").click();
    await page.getByTestId("webpage-panel").waitFor();

    assert.deepEqual(pageErrors, [], `Auth ${theme} pageerrors: ${pageErrors.join("; ")}`);
    console.log(`PASS Scenario B (Authenticated Full Flow) [${theme}]`);
    await ctx.close();
  }

  console.log(`ALL PASS! Saved ${savedShots.length} screenshots to ${SCREENSHOT_DIR}`);
} finally {
  if (browser) await browser.close();
  await server.close();
}
