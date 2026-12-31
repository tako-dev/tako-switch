import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const screenshotDir =
  path.join(process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"), "page-05-cloud-seats");
await mkdir(screenshotDir, { recursive: true });

const FORBIDDEN_TERMS = [
  "ultra-own-",
  "ultra-own-s1",
  "ultra-own-s2",
  "可用车舱池",
  "白名单",
  "内测",
  "选车",
  "车舱",
  "绿色保底",
];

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

function installCloudSeatsTauriMock(config) {
  const calls = [];
  let cloudSeatsSnapshot = JSON.parse(JSON.stringify(config.cloudSeats));
  window.__TAKO_TEST__ = {
    calls,
    getCloudSeats: () => JSON.parse(JSON.stringify(cloudSeatsSnapshot)),
    setCloudSeats: (next) => {
      cloudSeatsSnapshot = JSON.parse(JSON.stringify(next));
    },
  };
  const clone = (v) => JSON.parse(JSON.stringify(v));

  const baseOrigin = "https://tako.shiroha.tech";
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
    walletRemain: 412500000,
    walletUsed: 48200000,
    walletRemainUsd: 165.0,
    walletUsedUsd: 96.4,
    quota: null,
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
    uiDensity: config.density ?? "compact",
    hideGrowthCard: true,
    homeEntryView: "desktop",
    homeEntryOrder: ["desktop", "cli", "ide"],
    desktopAppOrder: [],
    idePluginOrder: [],
    hiddenApps: [],
    selectedIdeEditor: "vscode",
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
        version: "1.10.0",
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

  const ideSnapshot = {
    editors: [],
    localGatewayHealthy: true,
    localGatewayUrl: "http://127.0.0.1:18419",
  };

  const cliSnapshot = {
    takoCli: {
      installed: Boolean(cloudSeatsSnapshot.takoCliInstalled),
      version: cloudSeatsSnapshot.takoCliVersion ?? null,
      binaryPath: cloudSeatsSnapshot.takoCliInstalled
        ? "/Users/demo/.tako/bin/tako"
        : null,
      keySynced: Boolean(cloudSeatsSnapshot.takoCliInstalled),
      installCommand:
        "curl -fsSL https://cdn.jsdelivr.net/npm/tako-cli/install.sh | bash",
    },
    tools: [],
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
          return clone(ideSnapshot);
        case "get_cli_tools_snapshot":
          return clone(cliSnapshot);
        case "get_growth_summary":
        case "get_growth_snapshot":
          return clone(growthSummary);
        case "get_cloud_seats_snapshot":
          return clone(cloudSeatsSnapshot);
        case "launch_cloud_seat_session":
          if (config.launchErrorByTarget?.[args.target]) {
            throw config.launchErrorByTarget[args.target];
          }
          return `已以云端坐席模式启动 ${args.target === "ide" ? "Antigravity IDE" : args.target === "hub" ? "Antigravity 桌面版" : args.target}`;
        case "run_cloud_seat_action":
          if (args.action === "release" && config.clearLeaseOnRelease) {
            cloudSeatsSnapshot.activeLeases = [];
            if (cloudSeatsSnapshot.mySummary) {
              cloudSeatsSnapshot.mySummary.hasActiveLease = false;
              cloudSeatsSnapshot.mySummary.assignedAccounts =
                cloudSeatsSnapshot.mySummary.assignedAccounts.map((a) => ({
                  ...a,
                  inUse: false,
                }));
            }
            return "已归还云端坐席并还原个人账号";
          }
          return "已零重启热切至高额度云端节点";
        case "check_app_updates":
          return {
            sourceUrl: `${baseOrigin}/manifest.json`,
            manifest: {
              schemaVersion: 1,
              generatedAt: "2026-12-30T00:00:00Z",
              apps: {},
            },
            updates: [],
          };
        case "check_self_update_smart":
          return { available: false, version: null, notes: null, source: "oss" };
        case "fetch_tako_announcements":
          return [];
        case "get_remote_state":
          return { hubAllowed: false };
        case "get_running_states":
          return { antigravity: false };
        case "get_extensions_summary":
          return {
            mcpCount: 5,
            skillsCount: 3,
            skillsUpdatableCount: 0,
            pluginsCount: 1,
            promptsCount: 2,
          };
        case "save_settings":
          Object.assign(state, args.input);
          return clone(state);
        case "sync_window_theme":
        case "open_url":
        case "track_frontend_ui_event":
        case "report_frontend_error":
          return null;
        default:
          return null;
      }
    },
  };
}

function makeRawVehicleLeakTrap() {
  return [
    {
      accountCode: "ultra-own-s1",
      provider: "antigravity",
      tier: "ultra",
      tierLabel: "可用车舱池 · 绿色保底",
      status: "active",
      visibility: "public",
      isExclusiveLocked: false,
      isPinnedByMe: false,
      isCurrentLease: false,
      totalUnits: 20,
      soldUnits: 10,
      availableUnits: 10,
      minPurchaseUnits: 5,
      unitSeatPriceCny: 75,
      packagePriceCny: 375,
      maxCarpoolers: 4,
      activeCarpoolers: 2,
      myPurchasedUnits: 0,
      maxDevices: 2,
      quotaKnown: true,
      window5hPct: 90,
      window5hResetAt: "2026-12-30T15:00:00Z",
      window7dPct: 80,
      window7dResetAt: "2027-01-04T00:00:00Z",
      slots: [],
    },
  ];
}

function buildActive35xSnapshot({
  activeDevicesUsed = 1,
  unbindsRemaining = 1,
  boundDevices = [
    {
      deviceTag: "DEV-M4MAX-8A1F",
      deviceName: "MacBook Pro M4 Max",
      deviceOs: "macOS",
      deviceOsVersion: "macOS 15.2",
      isOnline: true,
      locked: false,
    },
  ],
  deviceCycleUnlockAt = "2027-01-24T00:00:00Z",
} = {}) {
  const now = Date.now();
  const in3h = new Date(now + 3 * 3600 * 1000 + 10 * 60 * 1000).toISOString();
  const in5d = new Date(now + 5 * 24 * 3600 * 1000 + 4 * 3600 * 1000).toISOString();
  const expiresIso = "2027-01-23T12:00:00Z";

  return {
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
      maxPurchasableSeats: 60,
    },
    user: {
      userId: 101,
      username: "shiroha",
      group: "vip",
      remainCny: 825.0,
    },
    activeLeases: [
      {
        id: 501,
        provider: "antigravity",
        accountCode: "U20-7CB9",
        slotNo: 2,
        autoSwitch: true,
        clientKind: "hub",
        status: "active",
        expiresAt: in3h,
      },
    ],
    vehicles: makeRawVehicleLeakTrap(),
    activeSubscriptions: [
      {
        id: 301,
        orderNo: "SEAT-20261224-0001",
        provider: "antigravity",
        planCode: "seat_20x",
        seatsPurchased: 20,
        proUnitsEquiv: 20,
        pinnedAccountCode: "ultra-own-s1",
        exclusiveLock: true,
        priceCny: 1500,
        expiresAt: expiresIso,
      },
      {
        id: 302,
        orderNo: "SEAT-20261224-0002",
        provider: "antigravity",
        planCode: "seat_15x",
        seatsPurchased: 15,
        proUnitsEquiv: 15,
        pinnedAccountCode: "ultra-own-s2",
        exclusiveLock: false,
        priceCny: 1125,
        expiresAt: expiresIso,
      },
    ],
    mySummary: {
      totalSeats: 35,
      equivalentProCount: 35,
      monthlyDevicesUsed: activeDevicesUsed,
      monthlyDevicesLimit: 2,
      activeDevicesUsed,
      activeDevicesLimit: 2,
      unbindsRemaining,
      deviceCycleUnlockAt,
      usable5hPct: 89,
      usable7dPct: 76,
      hasActiveLease: true,
      autoSwitchEnabled: true,
      cycleExpiresAt: expiresIso,
      cycleDaysLeft: 24,
      cycleUsedCny: 412.8,
      combinedQuota: {
        accountCount: 2,
        quotaKnown: true,
        myUsable5hPct: 89,
        myUsable7dPct: 76,
        geminiUsable5hPct: 89,
        geminiUsable7dPct: 76,
        claudeUsable5hPct: 94,
        claudeUsable7dPct: 82,
        next5hResetAt: in3h,
        next7dResetAt: in5d,
        claude5hResetAt: in3h,
        claude7dResetAt: in5d,
        activeSeats: 35,
        totalAssignedSeats: 35,
      },
      assignedAccounts: [
        {
          index: 1,
          accountTag: "U20-••FC8D",
          provider: "antigravity",
          tierLabel: "Ultra 20",
          assignedSeats: 20,
          totalSeats: 20,
          reservedPct: 100,
          exclusive: true,
          status: "active",
          inUse: false,
          quotaKnown: true,
          myUsable5hPct: 92,
          myUsable7dPct: 81,
          geminiUsable5hPct: 92,
          geminiUsable7dPct: 81,
          claudeUsable5hPct: 96,
          claudeUsable7dPct: 85,
          window5hResetAt: in3h,
          window7dResetAt: in5d,
          claude5hResetAt: in3h,
          claude7dResetAt: in5d,
        },
        {
          index: 2,
          accountTag: "U20-7CB9",
          provider: "antigravity",
          tierLabel: "Ultra 20",
          assignedSeats: 15,
          totalSeats: 20,
          reservedPct: 75,
          exclusive: false,
          status: "active",
          inUse: true,
          quotaKnown: true,
          myUsable5hPct: 85,
          myUsable7dPct: 70,
          geminiUsable5hPct: 85,
          geminiUsable7dPct: 70,
          claudeUsable5hPct: 91,
          claudeUsable7dPct: 78,
          window5hResetAt: in3h,
          window7dResetAt: in5d,
          claude5hResetAt: in3h,
          claude7dResetAt: in5d,
        },
      ],
      boundDevices,
    },
    usageTelemetry: {
      cycleCostCny: 412.8,
      window5hCny: 26.4,
      todayCostCny: 58.2,
      last7dCostCny: 284.5,
      todayRequests: 196,
    },
  };
}

function buildZeroSeatSnapshot() {
  return {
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
      userId: 102,
      username: "new_creator",
      group: "default",
      remainCny: 50.0,
    },
    activeLeases: [],
    vehicles: makeRawVehicleLeakTrap(),
    activeSubscriptions: [],
    mySummary: {
      totalSeats: 0,
      equivalentProCount: 0,
      monthlyDevicesUsed: 0,
      monthlyDevicesLimit: 2,
      activeDevicesUsed: 0,
      activeDevicesLimit: 2,
      unbindsRemaining: 1,
      usable5hPct: 0,
      usable7dPct: 0,
      hasActiveLease: false,
      autoSwitchEnabled: true,
      cycleDaysLeft: 0,
      cycleUsedCny: 0,
      combinedQuota: null,
      assignedAccounts: [],
      boundDevices: [],
    },
  };
}

function assertNoForbiddenTerms(text, label) {
  for (const term of FORBIDDEN_TERMS) {
    assert.equal(
      text.includes(term),
      false,
      `[${label}] forbidden internal term or raw account_code leaked: "${term}"`,
    );
  }
}

async function assertCleanLayout(page, label) {
  await page.evaluate(
    () =>
      new Promise((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(resolve)),
      ),
  );
  const panel = page.getByTestId("cloud-seats-panel");
  const overflow = await panel.evaluate((el) => {
    const offenders = [];
    if (el.scrollWidth > el.clientWidth + 1) {
      offenders.push(`panel(${el.scrollWidth}>${el.clientWidth})`);
    }
    for (const section of el.querySelectorAll("section")) {
      if (section.clientWidth > 0 && section.scrollWidth > section.clientWidth + 1) {
        offenders.push(
          `section[${section.dataset.testid || section.className.slice(0, 24)}](${section.scrollWidth}>${section.clientWidth})`,
        );
      }
    }
    return offenders;
  });
  assert.deepEqual(overflow, [], `[${label}] horizontal overflow: ${overflow.join(", ")}`);
}

const server = await createServer({
  root,
  server: { host: "127.0.0.1", port: 0, strictPort: false, hmr: false },
});

let browser;
const savedScreenshots = [];

try {
  await server.listen();
  const address = server.httpServer.address();
  const port = typeof address === "object" && address ? address.port : 1420;
  const baseUrl = `http://127.0.0.1:${port}/`;

  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  async function openCloudSeatsPage(mockConfig, viewport = { width: 1080, height: 760 }) {
    const context = await browser.newContext({
      viewport,
      deviceScaleFactor: 2,
      colorScheme: mockConfig.theme ?? "light",
    });
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.addInitScript(installCloudSeatsTauriMock, mockConfig);
    await page.goto(baseUrl, { waitUntil: "networkidle" });
    await page.evaluate((theme) => {
      document.documentElement.dataset.theme = theme;
    }, mockConfig.theme ?? "light");

    const openBtn = page.getByTestId("open-cloud-seats-panel");
    await openBtn.waitFor({ state: "visible" });
    await openBtn.click();

    const panel = page.getByTestId("cloud-seats-panel");
    await panel.waitFor({ state: "visible" });

    return { context, page, panel, pageErrors };
  }

  async function capture(page, filename) {
    const fullPath = path.join(screenshotDir, filename);
    await page.screenshot({ path: fullPath });
    savedScreenshots.push(fullPath);
    return fullPath;
  }

  // =========================================================================
  // SCENARIO A: Active multi-node subscriber (35x, 20x 独享 + 15x 使用中,
  //             takoCliInstalled: false, seatRuntimeReady: true) — Light & Dark
  // =========================================================================
  for (const [idx, theme] of [
    ["01", "light"],
    ["02", "dark"],
  ]) {
    const { context, page, panel, pageErrors } = await openCloudSeatsPage({
      theme,
      cloudSeats: buildActive35xSnapshot(),
      clearLeaseOnRelease: theme === "light",
    });

    const panelText = await panel.innerText();
    assertNoForbiddenTerms(panelText, `Scenario A (${theme})`);

    // Hero summary assertions
    assert.ok(panelText.includes("35x"), `Scenario A (${theme}): missing 35x protagonist`);
    assert.ok(
      panelText.includes("7 份 · Gemini + Claude 双轨独立额度"),
      `Scenario A (${theme}): missing 7-share dual-track label`,
    );
    assert.ok(
      panelText.includes("月费包干 · 不扣钱包"),
      `Scenario A (${theme}): missing flat-rate badge`,
    );
    assert.ok(
      panelText.includes("2027-01-23 到期"),
      `Scenario A (${theme}): missing expiry date`,
    );
    assert.ok(
      panelText.includes("本机在线 · U20-••7CB9"),
      `Scenario A (${theme}): missing masked active online seat tag`,
    );
    assert.ok(
      panelText.includes("¥412.80"),
      `Scenario A (${theme}): missing cycle reference usage`,
    );
    assert.equal(
      panelText.includes("钱包 ¥"),
      false,
      `Scenario A (${theme}): redundant wallet badge must be cut from CloudSeatsPanel`,
    );
    assert.equal(
      await panel.getByTestId("cloud-seats-open-web").count(),
      1,
      `Scenario A (${theme}): must have exactly 1 web seats button (zero duplication)`,
    );

    // Dual-track independent quota bars
    const geminiCard = panel.getByTestId("cloud-seats-track-gemini");
    const claudeCard = panel.getByTestId("cloud-seats-track-claude");
    await geminiCard.waitFor({ state: "visible" });
    await claudeCard.waitFor({ state: "visible" });

    const geminiText = await geminiCard.innerText();
    assert.ok(geminiText.includes("Gemini 轨"), "Gemini track title missing");
    assert.ok(geminiText.includes("89%"), "Gemini 5h 89% missing");
    assert.ok(geminiText.includes("76%"), "Gemini 7d 76% missing");
    assert.ok(geminiText.includes("后刷新"), "Gemini reset countdown missing");
    assert.equal(
      await geminiCard.locator('[data-quota-bar="gemini"][data-quota-pct="89"]').count(),
      1,
    );
    assert.equal(
      await geminiCard.locator('[data-quota-bar="gemini"][data-quota-pct="76"]').count(),
      1,
    );

    const claudeText = await claudeCard.innerText();
    assert.ok(claudeText.includes("Claude 独立轨 (3P)"), "Claude 3P track title missing");
    assert.ok(claudeText.includes("94%"), "Claude 5h 94% missing");
    assert.ok(claudeText.includes("82%"), "Claude 7d 82% missing");
    assert.ok(claudeText.includes("后刷新"), "Claude reset countdown missing");
    const claudeBarColor = await claudeCard
      .locator('[data-quota-bar="claude"][data-quota-pct="94"]')
      .evaluate((el) => getComputedStyle(el).backgroundColor);
    assert.equal(claudeBarColor, "rgb(139, 92, 246)", "Claude 3P bar must be purple #8B5CF6");

    // Assigned nodes real-time status (masked U20-••FC8D & U20-••7CB9)
    const nodesText = await panel.getByTestId("cloud-seats-assigned-nodes").innerText();
    assert.ok(nodesText.includes("U20-••FC8D"), "Masked node U20-••FC8D missing");
    assert.ok(nodesText.includes("20 席 · 独享"), "20 席 · 独享 badge missing");
    assert.ok(nodesText.includes("U20-••7CB9"), "Masked node U20-••7CB9 missing");
    assert.equal(nodesText.includes("U20-7CB9"), false, "Unmasked U20-7CB9 must not appear");
    assert.ok(nodesText.includes("15 席"), "15 席 badge missing");
    assert.ok(nodesText.includes("★ 使用中"), "★ 使用中 badge missing");
    assert.ok(nodesText.includes("92% / 81%"), "Node 1 Gemini pct missing");
    assert.ok(nodesText.includes("96% / 85%"), "Node 1 Claude pct missing");
    assert.ok(nodesText.includes("85% / 70%"), "Node 2 Gemini pct missing");
    assert.ok(nodesText.includes("91% / 78%"), "Node 2 Claude pct missing");

    await assertCleanLayout(page, `Scenario A (${theme})`);
    await capture(page, `${idx}-active-35x-${theme}.png`);

    // Verify narrow responsive viewport (780x660) has zero overflow too
    await page.setViewportSize({ width: 780, height: 660 });
    await assertCleanLayout(page, `Scenario A narrow (${theme})`);
    await page.setViewportSize({ width: 1080, height: 760 });

    // Verify ALL launch/hot-switch/release buttons are enabled & fire exact IPC payloads
    // even when takoCliInstalled === false!
    const btnIde = panel.getByTestId("cloud-seats-launch-ide");
    const btnHub = panel.getByTestId("cloud-seats-launch-hub");
    const btnCli = panel.getByTestId("cloud-seats-launch-cli");
    const btnTui = panel.getByTestId("cloud-seats-launch-tui");
    const btnSwitch = panel.getByTestId("cloud-seats-hot-switch");
    const btnRelease = panel.getByTestId("cloud-seats-release");
    const btnOpenWeb = panel.getByTestId("cloud-seats-open-web");
    const btnRefresh = panel.getByTestId("cloud-seats-refresh");

    for (const [name, locator] of [
      ["launch-ide", btnIde],
      ["launch-hub", btnHub],
      ["launch-cli", btnCli],
      ["launch-tui", btnTui],
      ["hot-switch", btnSwitch],
      ["release", btnRelease],
      ["open-web", btnOpenWeb],
      ["refresh", btnRefresh],
    ]) {
      assert.equal(
        await locator.isEnabled(),
        true,
        `Scenario A (${theme}): ${name} must be enabled even when takoCliInstalled === false`,
      );
    }

    if (theme === "light") {
      await btnIde.click();
      await btnHub.click();
      await btnCli.click();
      await btnTui.click();
      await btnSwitch.click();
      await btnOpenWeb.click();
      await btnRefresh.click();
      await btnRelease.click();

      // After release, clearLeaseOnRelease turns off active lease -> release button hides
      await btnRelease.waitFor({ state: "hidden" });

      const ipcCalls = await page.evaluate(() => window.__TAKO_TEST__.calls);
      const launchCalls = ipcCalls
        .filter((c) => c.command === "launch_cloud_seat_session")
        .map((c) => c.args);
      assert.deepEqual(launchCalls, [
        { target: "ide", accountCode: null },
        { target: "hub", accountCode: null },
        { target: "cli", accountCode: null },
        { target: "tui", accountCode: null },
      ]);

      const actionCalls = ipcCalls
        .filter((c) => c.command === "run_cloud_seat_action")
        .map((c) => c.args);
      assert.deepEqual(actionCalls, [
        { action: "switch", accountCode: null },
        { action: "release", accountCode: null },
      ]);

      const openUrlCalls = ipcCalls
        .filter((c) => c.command === "open_url")
        .map((c) => c.args);
      assert.deepEqual(openUrlCalls, [{ url: "https://tako.shiroha.tech/seats" }]);
    }

    assert.deepEqual(pageErrors, [], `Scenario A (${theme}) pageerror: ${pageErrors.join("; ")}`);
    await context.close();
  }
  console.log("PASS Scenario A: Active 35x multi-node subscriber (Light & Dark + full IPC)");

  // =========================================================================
  // SCENARIO B: 0-Seat New User (totalSeats: 0, activeSubscriptions: [],
  //             raw vehicles: [{ accountCode: "ultra-own-s1" }] in payload)
  // =========================================================================
  for (const [idx, theme] of [
    ["03", "light"],
    ["04", "dark"],
  ]) {
    const { context, page, panel, pageErrors } = await openCloudSeatsPage({
      theme,
      cloudSeats: buildZeroSeatSnapshot(),
    });

    const fullBodyText = await page.evaluate(() => document.body.innerText);
    assertNoForbiddenTerms(fullBodyText, `Scenario B (${theme})`);
    assert.equal(fullBodyText.includes("ultra-own-s1"), false);
    assert.equal(fullBodyText.includes("可用车舱池"), false);

    const panelText = await panel.innerText();
    assert.ok(
      panelText.includes("5x 起购 · ¥375 / 份"),
      `Scenario B (${theme}): missing 5x 起购 · ¥375 / 份 headline`,
    );
    assert.ok(
      panelText.includes("前往开通云端坐席 →"),
      `Scenario B (${theme}): missing onboarding CTA copy`,
    );
    assert.ok(
      panelText.includes("Gemini + Claude 双轨独立额度"),
      `Scenario B (${theme}): missing dual-track term`,
    );
    assert.ok(
      panelText.includes("月费包干 · 不扣钱包"),
      `Scenario B (${theme}): missing flat-rate term`,
    );
    assert.ok(
      panelText.includes("同机多开算 1 台"),
      `Scenario B (${theme}): missing multi-instance device rule`,
    );
    assert.equal(
      await panel.getByTestId("cloud-seats-bound-devices").count(),
      0,
      `Scenario B (${theme}): empty bound devices card should not clutter 0-seat view`,
    );
    assert.equal(
      await panel.getByTestId("cloud-seats-launch-ide").count(),
      0,
      `Scenario B (${theme}): launch ide bar must be hidden when 0 seats & no active lease`,
    );
    assert.equal(
      await panel.getByTestId("cloud-seats-launch-hub").count(),
      0,
      `Scenario B (${theme}): launch hub bar must be hidden when 0 seats & no active lease`,
    );
    assert.equal(
      await panel.getByTestId("cloud-seats-hot-switch").count(),
      0,
      `Scenario B (${theme}): hot-switch button must be hidden when 0 seats & no active lease`,
    );

    const cta = panel.getByTestId("cloud-seats-open-web");
    await cta.click();
    const openUrlCalls = await page.evaluate(() =>
      window.__TAKO_TEST__.calls
        .filter((c) => c.command === "open_url")
        .map((c) => c.args),
    );
    assert.deepEqual(openUrlCalls, [{ url: "https://tako.shiroha.tech/seats" }]);

    await assertCleanLayout(page, `Scenario B (${theme})`);
    await capture(page, `${idx}-zero-seat-onboarding-${theme}.png`);
    assert.deepEqual(pageErrors, [], `Scenario B (${theme}) pageerror: ${pageErrors.join("; ")}`);
    await context.close();
  }
  console.log("PASS Scenario B: 0-Seat New User onboarding & zero internal account_code leak");

  // =========================================================================
  // SCENARIO C: Bound Devices at 2/2 limit (unbindsRemaining: 1 vs 0 locked)
  // =========================================================================
  const twoDevices = [
    {
      deviceTag: "DEV-M4MAX-8A1F",
      deviceName: "MacBook Pro M4 Max",
      deviceOs: "macOS",
      deviceOsVersion: "macOS 15.2",
      isOnline: true,
      locked: false,
      lockedUntil: "2027-01-24T00:00:00Z",
    },
    {
      deviceTag: "DEV-STUDIO-3C9E",
      deviceName: "Mac Studio M2 Ultra",
      deviceOs: "macOS",
      deviceOsVersion: "macOS 15.1",
      isOnline: false,
      locked: true,
      lockedUntil: "2027-01-24T00:00:00Z",
    },
  ];

  // C1: 2/2 limit with unbindsRemaining = 1 (swappable)
  {
    const { context, page, panel, pageErrors } = await openCloudSeatsPage({
      theme: "light",
      cloudSeats: buildActive35xSnapshot({
        activeDevicesUsed: 2,
        unbindsRemaining: 1,
        boundDevices: twoDevices,
      }),
    });

    const devicesCard = panel.getByTestId("cloud-seats-bound-devices");
    const devText = await devicesCard.innerText();
    assert.ok(devText.includes("2 / 2 台"), "C1: missing 2 / 2 台 count");
    assert.ok(devText.includes("● 在线"), "C1: missing ● 在线 badge");
    assert.ok(devText.includes("离线"), "C1: missing 离线 status");
    assert.ok(devText.includes("本月剩余 1/1 次换绑"), "C1: missing 1/1 swap quota");
    assert.ok(devText.includes("同机多开算 1 台"), "C1: missing multi-window rule");
    assert.ok(devText.includes("支持主站换绑"), "C1: missing swap guidance");

    const swapBtn = devicesCard.getByRole("button", { name: "前往主站换绑 →" });
    await swapBtn.waitFor({ state: "visible" });
    await swapBtn.click();
    const openUrlCalls = await page.evaluate(() =>
      window.__TAKO_TEST__.calls
        .filter((c) => c.command === "open_url")
        .map((c) => c.args),
    );
    assert.deepEqual(openUrlCalls, [{ url: "https://tako.shiroha.tech/seats" }]);

    await assertCleanLayout(page, "Scenario C1 (2/2 swappable)");
    await capture(page, "05-devices-2of2-swappable-light.png");
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // C2: 2/2 limit with unbindsRemaining = 0 (locked until 2027-01-24) — Light & Dark
  for (const [idx, theme] of [
    ["06", "light"],
    ["07", "dark"],
  ]) {
    const { context, page, panel, pageErrors } = await openCloudSeatsPage({
      theme,
      cloudSeats: buildActive35xSnapshot({
        activeDevicesUsed: 2,
        unbindsRemaining: 0,
        boundDevices: twoDevices,
        deviceCycleUnlockAt: "2027-01-24T00:00:00Z",
      }),
    });

    const devicesCard = panel.getByTestId("cloud-seats-bound-devices");
    const devText = await devicesCard.innerText();
    assert.ok(devText.includes("2 / 2 台"), `C2 (${theme}): missing 2 / 2 台`);
    assert.ok(devText.includes("● 在线"), `C2 (${theme}): missing ● 在线 badge`);
    assert.ok(
      devText.includes("本月剩余 0/1 次换绑（2027-01-24 恢复）"),
      `C2 (${theme}): missing 0/1 locked cycle unlock date in header`,
    );
    assert.ok(
      devText.includes("2027-01-24 后开放换绑"),
      `C2 (${theme}): missing per-device lock guidance`,
    );
    assert.equal(
      await devicesCard.getByRole("button", { name: "前往主站换绑 →" }).count(),
      0,
      `C2 (${theme}): swap link must not render when unbindsRemaining === 0`,
    );

    await assertCleanLayout(page, `Scenario C2 (${theme})`);
    await capture(page, `${idx}-devices-2of2-locked-${theme}.png`);
    assert.deepEqual(pageErrors, []);
    await context.close();
  }
  console.log("PASS Scenario C: Bound Devices 2/2 limit (unbindsRemaining=1 vs 0 locked)");

  // =========================================================================
  // SCENARIO D: Desktop Launch Error Surfacing (IDE & Hub IPC rejection)
  // =========================================================================
  {
    const ideErrMsg = "当前账号已在另一终端占用活跃坐席（SEAT_IN_USE）";
    const hubErrMsg = "设备数量已达本月上限（MONTHLY_DEVICE_LIMIT_REACHED）";
    const { context, page, panel, pageErrors } = await openCloudSeatsPage({
      theme: "light",
      cloudSeats: buildActive35xSnapshot(),
      launchErrorByTarget: {
        ide: ideErrMsg,
        hub: hubErrMsg,
      },
    });

    await panel.getByTestId("cloud-seats-launch-ide").click();
    await page.getByText(ideErrMsg).waitFor({ state: "visible" });
    const bodyAfterIde = await page.evaluate(() => document.body.innerText);
    assert.ok(
      bodyAfterIde.includes(ideErrMsg),
      "Scenario D: IDE launch rejection must surface error text in UI",
    );
    assert.equal(
      bodyAfterIde.includes("已以云端坐席模式启动"),
      false,
      "Scenario D: IDE launch failure must not show success toast",
    );

    await panel.getByTestId("cloud-seats-launch-hub").click();
    await page.getByText(hubErrMsg).waitFor({ state: "visible" });
    const bodyAfterHub = await page.evaluate(() => document.body.innerText);
    assert.ok(
      bodyAfterHub.includes(hubErrMsg),
      "Scenario D: Hub launch rejection must surface error text in UI",
    );

    assert.deepEqual(pageErrors, [], `Scenario D pageerror: ${pageErrors.join("; ")}`);
    await context.close();
  }
  console.log("PASS Scenario D: Desktop Launch Error Surfacing (IDE & Hub IPC rejection)");

  console.log(
    `ALL PAGE 05 CLOUD SEATS E2E SCENARIOS PASSED (${savedScreenshots.length} high-res screenshots saved)`,
  );
} finally {
  await browser?.close();
  await server.close();
}
