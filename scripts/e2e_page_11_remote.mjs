import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const screenshotDir =
  process.env.REMOTE_E2E_SCREENSHOT_DIR ||
  path.join(process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"), "page-11-remote");
await mkdir(screenshotDir, { recursive: true });

async function loadChromium() {
  const customModule = process.env.PLAYWRIGHT_MODULE;
  const mod = customModule
    ? await import(pathToFileURL(path.resolve(customModule)).href)
    : await import("playwright");
  return mod.chromium;
}

async function launchBrowser(chromium) {
  const candidates = [];
  if (process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH) {
    candidates.push({
      headless: true,
      executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH,
    });
  }
  if (process.env.PLAYWRIGHT_CHROME_PATH) {
    candidates.push({
      headless: true,
      executablePath: process.env.PLAYWRIGHT_CHROME_PATH,
    });
  }
  candidates.push(
    { headless: true },
    { headless: true, channel: "chrome" },
    {
      headless: true,
      executablePath:
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    },
  );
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

function installTauriMock({ theme, uiMode, initialRemoteEnabled }) {
  localStorage.setItem("tako-switch-theme", theme);
  localStorage.setItem("tako-switch-density", "comfortable");
  localStorage.setItem("tako-switch-ui-mode", uiMode);

  const copiedTexts = [];
  window.__COPIED_TEXTS__ = copiedTexts;
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: {
      writeText: async (text) => {
        copiedTexts.push(text);
      },
    },
  });

  const ipcCalls = [];
  window.__REMOTE_E2E_CALLS__ = ipcCalls;

  const now = Date.now();
  const remoteState = {
    deviceId: "dev-macbook-pro-11",
    deviceName: "Shiroha MacBook Pro",
    platform: "macos",
    switchVersion: "2.4.30",
    hubAllowed: true,
    bindStatus: "active",
    online: Boolean(initialRemoteEnabled),
    remoteEnabled: Boolean(initialRemoteEnabled),
    requireConfirm: true,
    syncing: false,
    lastSeenAt: now - 15_000,
    lastSyncAt: now - 180_000,
    syncDirs: ["/Users/shiroha/TakoVault", "/Users/shiroha/workspace/docs"],
    syncSources: [
      {
        id: "docs",
        name: "本机文档",
        last_sync_at: now - 180_000,
        count_text: "64 篇笔记",
        local_info: "仅留本机目录",
        item_count: 64,
      },
    ],
    meshSessions: [
      {
        session_id: "sess-claude-01",
        client: "claude",
        status: "running",
        title: "重构远控面板与按需减法验收",
        cwd: "/Users/shiroha/workspace/tako-switch",
        git_branch: "feat/remote-subtraction",
        updated_at: now - 20_000,
      },
      {
        session_id: "sess-agy-02",
        client: "agy",
        status: "idle_online",
        title: "移动端审批卡片样式复核",
        cwd: "/Users/shiroha/workspace/tako-hub",
        git_branch: "main",
        updated_at: now - 90_000,
      },
      {
        session_id: "sess-codex-03",
        client: "codex",
        status: "offline_resumable",
        title: "历史会话：网关重连退避排查",
        cwd: "/Users/shiroha/workspace/tako-gateway",
        updated_at: now - 3_600_000,
      },
    ],
    activeTasks: [
      {
        id: "task-01",
        device_id: "dev-macbook-pro-11",
        origin: "mobile_text",
        action: "launch",
        target_client: "claude",
        cwd: "/Users/shiroha/workspace/tako-switch",
        instruction: "运行远程控制面板 E2E 检查并汇报结果",
        status: "awaiting_approval",
        approval_payload: {
          branch_name: "tako/remote-check",
          changed_files: [
            "src/components/RemoteSyncPanel.tsx",
            "src/components/RemoteControlCard.tsx",
          ],
        },
        created_at: now - 120_000,
        updated_at: now - 25_000,
      },
    ],
    lastError: null,
    baseUrl: "https://tako.shiroha.tech/hub",
    defaultWorkspace: "/Users/shiroha/workspace/tako-switch",
    vectorEngineSummary: "SQL 精确 + WeMM-Omni 512d · pgvector HNSW",
  };

  const controlStatus = {
    keepAwake: true,
    keepAwakeActive: Boolean(initialRemoteEnabled),
    keepAwakeBackend: "macos-caffeinate",
    remoteControlEnabled: false,
    remoteControlRequireConfirm: true,
    remoteControlHasPin: false,
    activeRemoteOps: 0,
    auditLog: [
      {
        id: "audit-1",
        tsMs: now - 300_000,
        method: "device.health",
        summary: "手机端触发本机健康检查",
        ok: true,
        riskLevel: "readonly",
      },
    ],
  };

  const dashboard = {
    account: {
      loggedIn: true,
      baseUrl: "https://api.tako.example",
      maskedKey: "sk-tako...9999",
      userName: "Shiroha",
      keyName: "Personal Pro",
      activeKeyId: "key-personal-1",
      displayLabel: "Shiroha - Personal Pro",
      savedKeys: [],
      planName: "Pro",
      walletRemain: 68.5,
      walletUsed: 11.5,
      walletRemainUsd: 68.5,
      walletUsedUsd: 11.5,
      quota: null,
      error: null,
    },
    state: {
      baseUrl: "https://api.tako.example",
      manifestUrl: "",
      fallbackManifestUrl: "",
      autoCheckUpdates: false,
      preferChineseUi: true,
      uiDensity: "comfortable",
      themePref: theme,
      uiMode,
      uiModeSelected: true,
      mcp: {
        image: true,
        video: false,
        audio: false,
        search: true,
        consult: false,
        webPage: false,
        edgeoneApiToken: null,
        edgeoneProjectName: null,
        outputDir: "~/TakoOutputs",
        consultModel: "gpt-5.4",
      },
      hiddenApps: [],
    },
    apps: [
      {
        id: "claude",
        name: "Claude Code",
        mode: "tako",
        mcpEnabled: true,
        hasBackup: true,
        running: true,
        install: {
          installed: true,
          version: "2.1.78",
          installPath: "/usr/local/bin/claude",
          installKind: "cli",
        },
        diagnostic: { ok: true, issues: [], notes: [] },
        chineseConfigured: true,
        uiPatch: {
          status: "not_applicable",
          patchVersion: null,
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
        hasBackup: false,
        running: true,
        install: {
          installed: true,
          version: "1.18.4",
          installPath: "/Applications/Antigravity.app",
          installKind: "app",
        },
        diagnostic: { ok: true, issues: [], notes: [] },
        chineseConfigured: true,
        uiPatch: {
          status: "not_applicable",
          patchVersion: null,
          hasValidBackup: false,
          targetAsarPath: null,
          note: null,
        },
      },
    ],
    cachedManifest: null,
    localGatewayHealthy: true,
    localGatewayUrl: "http://127.0.0.1:18419",
    appVersion: "2.4.30",
    os: "macos",
    uiPatchPrompts: [],
  };

  const clone = (v) => JSON.parse(JSON.stringify(v));
  const listeners = new Map();
  let cbSeq = 1;

  window.isTauri = true;
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener: () => {},
  };

  window.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { label: "main", windowLabel: "main" },
    },
    transformCallback: (cb) => {
      const id = cbSeq++;
      window[`__tauri_cb_${id}`] = cb;
      return id;
    },
    unregisterCallback: (id) => {
      delete window[`__tauri_cb_${id}`];
    },
    invoke: async (cmd, args = {}) => {
      ipcCalls.push({ cmd, args: clone(args) });
      if (cmd === "plugin:event|listen") {
        const fn = window[`__tauri_cb_${args.handler}`];
        if (!listeners.has(args.event)) listeners.set(args.event, []);
        listeners.get(args.event).push(fn);
        return args.handler;
      }
      if (cmd === "plugin:event|unlisten") return null;

      switch (cmd) {
        case "get_dashboard":
          return clone(dashboard);
        case "get_running_states":
          return { claude: true, antigravity: true };
        case "get_extensions_summary":
          return { mcpCount: 2, skillsCount: 4, skillsUpdatableCount: 0, pluginsCount: 1, promptsCount: 2 };
        case "fetch_tako_announcements":
          return [];
        case "get_cloud_seats_status":
        case "get_cloud_seats_snapshot":
          return { allowed: false, seats: [], summary: null };
        case "get_growth_summary":
          return null;
        case "get_ide_plugins_snapshot":
          return { editors: [], plugins: [] };
        case "get_cli_tools_snapshot":
          return { tools: [] };
        case "list_client_models":
          return [];
        case "list_edgeone_sites":
          return [];
        case "get_edgeone_status":
          return { ready: false, authenticated: false };
        case "get_network_runtime_status":
          return {
            proxyMode: "auto",
            activeRoute: "direct",
            autoDecided: true,
            lastDirectMs: 42,
            lastSystemMs: null,
            systemProxyEnabled: false,
            proxyHostPort: null,
            isDeadPort: false,
          };
        case "check_updates":
          return { selfUpdate: null, appUpdates: [] };
        case "save_settings":
          Object.assign(dashboard.state, args.input || {});
          return clone(dashboard.state);
        case "sync_window_theme":
        case "open_url":
        case "open_local_path":
        case "report_frontend_error":
          return null;

        case "get_remote_state":
        case "refresh_remote_access":
          return clone(remoteState);
        case "set_remote_prefs":
          remoteState.remoteEnabled = Boolean(args.remoteEnabled);
          remoteState.requireConfirm = Boolean(args.requireConfirm);
          remoteState.online = remoteState.remoteEnabled;
          remoteState.lastSeenAt = Date.now();
          controlStatus.keepAwakeActive =
            controlStatus.keepAwake && remoteState.remoteEnabled;
          return clone(remoteState);
        case "pick_and_add_sync_dir": {
          const nextDir = `/Users/shiroha/Documents/Notes-${remoteState.syncDirs.length + 1}`;
          remoteState.syncDirs = [...remoteState.syncDirs, nextDir];
          return clone(remoteState);
        }
        case "remove_sync_dir":
          remoteState.syncDirs = remoteState.syncDirs.filter((d) => d !== args.path);
          return clone(remoteState);
        case "trigger_local_sync":
          remoteState.lastSyncAt = Date.now();
          return clone(remoteState);
        case "cancel_remote_task":
          remoteState.activeTasks = remoteState.activeTasks.map((t) =>
            t.id === args.taskId
              ? { ...t, status: "cancelled", updated_at: Date.now() }
              : t,
          );
          return clone(remoteState);

        case "remote_get_control_status":
          controlStatus.keepAwakeActive =
            controlStatus.keepAwake && remoteState.remoteEnabled;
          return clone(controlStatus);
        case "remote_set_control_prefs":
          if (typeof args.keepAwake === "boolean") {
            controlStatus.keepAwake = args.keepAwake;
            controlStatus.keepAwakeActive =
              controlStatus.keepAwake && remoteState.remoteEnabled;
          }
          if (typeof args.remoteControlEnabled === "boolean") {
            controlStatus.remoteControlEnabled = args.remoteControlEnabled;
          }
          if (typeof args.remoteControlRequireConfirm === "boolean") {
            controlStatus.remoteControlRequireConfirm =
              args.remoteControlRequireConfirm;
          }
          if (args.clearPin) {
            controlStatus.remoteControlHasPin = false;
          } else if (typeof args.newPin === "string" && args.newPin.trim().length > 0) {
            controlStatus.remoteControlHasPin = true;
          }
          return clone(controlStatus);
        case "remote_emergency_disconnect":
          controlStatus.remoteControlEnabled = false;
          controlStatus.activeRemoteOps = 0;
          controlStatus.auditLog = [
            {
              id: `audit-emergency-${Date.now()}`,
              tsMs: Date.now(),
              method: "remote.emergency_disconnect",
              summary: "已紧急断开远程操控",
              ok: true,
              riskLevel: "high",
            },
            ...controlStatus.auditLog,
          ];
          return clone(controlStatus);

        default:
          return null;
      }
    },
  };
}

async function runThemeSuite(browser, baseUrl, theme) {
  const page = await browser.newPage({
    viewport: { width: 1024, height: 820 },
    colorScheme: theme,
  });
  page.setDefaultTimeout(8000);

  const pageErrors = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));

  await page.addInitScript(installTauriMock, {
    theme,
    uiMode: "simple",
    initialRemoteEnabled: false,
  });

  await page.goto(baseUrl, { waitUntil: "domcontentloaded" });

  // Navigate to Remote route via the real SimpleOverviewPanel entrypoint
  const openRemoteBtn = page.locator('[data-testid="simple-open-remote-btn"]');
  await openRemoteBtn.waitFor({ state: "visible" });
  await openRemoteBtn.click();

  const panel = page.locator('[data-testid="remote-sync-panel"]');
  await panel.waitFor({ state: "visible" });

  // === (a) Remote OFF state: clean subtracted single card, zero clutter ===
  const masterToggle = page.locator('[data-testid="remote-enabled-toggle"]');
  await masterToggle.waitFor({ state: "visible" });
  assert.equal(
    await masterToggle.getAttribute("aria-checked"),
    "false",
    `[${theme}] master toggle should start OFF`,
  );

  const zeroOverheadHint = page.locator('[data-testid="remote-zero-overhead-hint"]');
  await zeroOverheadHint.waitFor({ state: "visible" });
  assert.equal(
    (await zeroOverheadHint.textContent())?.trim(),
    "关闭时零后台连接、零内存占用",
    `[${theme}] OFF state must explicitly show zero-overhead guarantee`,
  );

  // Verify secondary sections & disabled settings wall are completely collapsed
  assert.equal(await panel.locator("section").count(), 1, `[${theme}] OFF state should render a single clean card section`);
  assert.equal(await page.locator('[data-testid="remote-open-hub-btn"]').count(), 0, `[${theme}] hub button hidden when OFF`);
  assert.equal(await page.locator('[data-testid="remote-qr-toggle-btn"]').count(), 0, `[${theme}] QR button hidden when OFF`);
  assert.equal(await page.locator('[data-testid="remote-copy-hub-btn"]').count(), 0, `[${theme}] copy button hidden when OFF`);
  assert.equal(await page.locator('[data-testid="remote-confirm-toggle"]').count(), 0, `[${theme}] approval toggle hidden when OFF`);
  assert.equal(await page.locator('[data-testid="remote-control-card"]').count(), 0, `[${theme}] RemoteControlCard hidden when OFF`);
  assert.equal(await page.locator('[data-testid="remote-active-tasks-card"]').count(), 0, `[${theme}] tasks card hidden when OFF`);
  assert.equal(await page.locator('[data-testid="remote-refresh-btn"]').count(), 0, `[${theme}] sessions card hidden when OFF`);
  assert.equal(await page.locator('[data-testid="remote-add-dir-btn"]').count(), 0, `[${theme}] sync docs card hidden when OFF`);

  const offShot = path.join(screenshotDir, `01-remote-off-${theme}.png`);
  await page.screenshot({ path: offShot, fullPage: true });

  // === (b) Toggle Remote ON -> verify full controls ===
  await masterToggle.click();
  await page.locator('[data-testid="remote-open-hub-btn"]').waitFor({ state: "visible" });

  assert.equal(
    await masterToggle.getAttribute("aria-checked"),
    "true",
    `[${theme}] master toggle should be ON`,
  );
  assert.equal(
    await page.locator('[data-testid="remote-zero-overhead-hint"]').count(),
    0,
    `[${theme}] zero-overhead hint replaced when ON`,
  );
  assert.ok(
    (await panel.textContent())?.includes("在线直连"),
    `[${theme}] connection health should show 在线直连`,
  );

  // Verify approval policy selector, RemoteControlCard, active tasks, active sessions, workspace sync
  const confirmToggle = page.locator('[data-testid="remote-confirm-toggle"]');
  await confirmToggle.waitFor({ state: "visible" });
  assert.equal(await confirmToggle.getAttribute("aria-checked"), "true");

  await page.locator('[data-testid="remote-control-card"]').waitFor({ state: "visible" });
  await page.locator('[data-testid="remote-active-tasks-card"]').waitFor({ state: "visible" });
  await page.locator('[data-testid="remote-session-open-sess-claude-01"]').waitFor({ state: "visible" });
  await page.locator('[data-testid="remote-session-open-sess-agy-02"]').waitFor({ state: "visible" });
  await page.locator('[data-testid="remote-sync-now-btn"]').waitFor({ state: "visible" });

  // Wait for ToggleSwitch CSS transition to settle before capturing ON screenshot
  await page.waitForTimeout(260);
  const onShot = path.join(screenshotDir, `02-remote-on-${theme}.png`);
  await page.screenshot({ path: onShot, fullPage: true });

  // Toggle approval policy OFF -> verify -> toggle back ON
  await confirmToggle.click();
  await page.waitForFunction(
    () =>
      document
        .querySelector('[data-testid="remote-confirm-toggle"]')
        ?.getAttribute("aria-checked") === "false",
  );
  await confirmToggle.click();
  await page.waitForFunction(
    () =>
      document
        .querySelector('[data-testid="remote-confirm-toggle"]')
        ?.getAttribute("aria-checked") === "true",
  );

  // Open QR pairing card & verify SVG + copy link
  await page.locator('[data-testid="remote-qr-toggle-btn"]').click();
  await page.locator('[data-testid="remote-qr-panel"]').waitFor({ state: "visible" });
  await page.locator('[data-testid="remote-qr-svg"]').waitFor({ state: "visible" });

  await page.locator('[data-testid="remote-copy-hub-btn"]').click();
  const copied = await page.evaluate(() => window.__COPIED_TEXTS__);
  assert.ok(
    copied.some((text) => text.includes("tako.shiroha.tech/hub")),
    `[${theme}] copy link should copy Hub URL`,
  );

  const qrShot = path.join(screenshotDir, `03-remote-on-qr-${theme}.png`);
  await page.screenshot({ path: qrShot, fullPage: true });

  // Expand RemoteControlCard -> set PIN -> inspect audit log
  const rcToggle = page.locator('[data-testid="remote-control-enabled-toggle"]');
  await rcToggle.click();
  await page.locator('[data-testid="remote-control-expanded"]').waitFor({ state: "visible" });
  await page.locator('[data-testid="remote-control-pin-input"]').fill("8421");
  await page.locator('[data-testid="remote-control-set-pin-btn"]').click();
  await page.waitForFunction(() =>
    document
      .querySelector('[data-testid="remote-control-card"]')
      ?.textContent?.includes("已设本地口令"),
  );
  await page.locator('[data-testid="remote-control-audit-toggle"]').click();
  await page.locator('[data-testid="remote-control-audit-list"]').waitFor({ state: "visible" });
  await page.waitForTimeout(260);

  const expandedShot = path.join(screenshotDir, `04-remote-on-control-${theme}.png`);
  await page.screenshot({ path: expandedShot, fullPage: true });

  // Emergency disconnect -> collapses remote-control-expanded
  await page.locator('[data-testid="remote-control-emergency-btn"]').click();
  await page.waitForFunction(
    () => !document.querySelector('[data-testid="remote-control-expanded"]'),
  );

  // Expand resumable sessions & cancel active task & trigger sync
  await page.locator('[data-testid="remote-resumable-toggle-btn"]').click();
  await page.locator('[data-testid="remote-session-open-sess-codex-03"]').waitFor({ state: "visible" });
  await page.locator('[data-testid="remote-task-stop-task-01"]').click();
  await page.waitForFunction(() =>
    document
      .querySelector('[data-testid="remote-task-task-01"]')
      ?.textContent?.includes("已停止"),
  );
  await page.locator('[data-testid="remote-sync-now-btn"]').click();

  // Toggle master switch back OFF -> verify clean collapse back to single card
  await masterToggle.click();
  await page.locator('[data-testid="remote-zero-overhead-hint"]').waitFor({ state: "visible" });
  assert.equal(await page.locator('[data-testid="remote-control-card"]').count(), 0);
  assert.equal(await page.locator('[data-testid="remote-qr-panel"]').count(), 0);

  assert.equal(
    pageErrors.length,
    0,
    `[${theme}] expected 0 pageerror, got: ${pageErrors.join("; ")}`,
  );

  await page.close();
  return [offShot, onShot, qrShot, expandedShot];
}

async function runDeveloperModeCollapseCheck(browser, baseUrl) {
  const page = await browser.newPage({
    viewport: { width: 1024, height: 820 },
    colorScheme: "light",
  });
  page.setDefaultTimeout(8000);
  const pageErrors = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));

  await page.addInitScript(installTauriMock, {
    theme: "light",
    uiMode: "developer",
    initialRemoteEnabled: true,
  });

  await page.goto(baseUrl, { waitUntil: "domcontentloaded" });

  // Strict 简洁 ⊂ 专业 superset parity: RemoteSyncStrip must also be accessible directly on Developer Overview
  await page.getByTestId("simple-open-remote-btn").waitFor({ state: "visible" });

  // Also explicitly verify navigation via Gear Menu -> General Settings -> general-open-remote-btn -> remote-dev-meta-toggle (never skipped!)
  await page.getByTestId("topbar-gear-menu").click();
  const settingsBtn = page.getByTestId("topbar-general-settings");
  await settingsBtn.waitFor({ state: "visible" });
  await settingsBtn.click();

  const openRemoteFromSettings = page.getByTestId("general-open-remote-btn");
  await openRemoteFromSettings.waitFor({ state: "visible" });
  await openRemoteFromSettings.click();

  await page.locator('[data-testid="remote-sync-panel"]').waitFor({ state: "visible" });
  // Dev debug meta is collapsed by default and opens on demand
  assert.equal(await page.locator('[data-testid="remote-dev-meta"]').count(), 0);
  const devMetaToggle = page.locator('[data-testid="remote-dev-meta-toggle"]');
  await devMetaToggle.waitFor({ state: "visible" });
  await devMetaToggle.click();
  await page.locator('[data-testid="remote-dev-meta"]').waitFor({ state: "visible" });

  assert.equal(pageErrors.length, 0, `[developer] expected 0 pageerror, got: ${pageErrors.join("; ")}`);
  await page.close();
}

const server = await createServer({
  root,
  server: { port: 0, strictPort: false, hmr: false },
  logLevel: "error",
});

let browser;
try {
  await server.listen();
  const address = server.httpServer.address();
  assert.ok(address && typeof address === "object", "Failed to bind Vite server port");
  const baseUrl = `http://127.0.0.1:${address.port}/`;

  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  const shots = [];
  for (const theme of ["light", "dark"]) {
    const themeShots = await runThemeSuite(browser, baseUrl, theme);
    shots.push(...themeShots);
  }
  await runDeveloperModeCollapseCheck(browser, baseUrl);

  console.log(
    JSON.stringify(
      {
        ok: true,
        themes: ["light", "dark"],
        pageErrors: 0,
        screenshots: shots,
      },
      null,
      2,
    ),
  );
} finally {
  if (browser) await browser.close();
  await server.close();
}
