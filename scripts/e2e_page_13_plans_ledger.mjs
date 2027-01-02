import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const screenshotDir = path.join(
  process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"),
  "page-13-plans-ledger",
);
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
      ? [{ headless: true, executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH }]
      : []),
    { headless: true },
    { headless: true, channel: "chrome" },
    { headless: true, executablePath: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" },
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

function installPlansLedgerTauriMock(config) {
  const calls = [];
  const clone = (v) => JSON.parse(JSON.stringify(v));
  const now = Date.now();

  let registry = {
    schemaVersion: 1,
    defaultPlanId: "tako-payg",
    clientBindings: {},
    cliBindings: {},
    plans: [
      {
        id: "official",
        name: "官方直连",
        kind: "official",
        protocol: "open_ai_chat",
        baseUrl: "",
        secretHandle: "",
        maskedKey: "官方登录态",
        modelMappings: {},
        defaultUpstreamModel: null,
        extraHeaders: {},
        quotaTracker: { mode: "none" },
        enabled: true,
        updatedAtMs: now - 3600_000,
      },
      {
        id: "tako-payg",
        name: "Tako 按量算力",
        kind: "tako_payg",
        protocol: "open_ai_chat",
        baseUrl: "https://tako.shiroha.tech",
        secretHandle: "vault://tako-default",
        maskedKey: "cr_tako…9f2a",
        modelMappings: {},
        defaultUpstreamModel: null,
        extraHeaders: {},
        quotaTracker: { mode: "none" },
        enabled: true,
        updatedAtMs: now - 1800_000,
      },
      {
        id: "cloud-seats",
        name: "Antigravity 云端坐席",
        kind: "cloud_seats",
        protocol: "gemini_native",
        baseUrl: "https://seat.shiroha.tech",
        secretHandle: "vault://cloud-seats",
        maskedKey: "U20-••FC8D",
        modelMappings: {},
        defaultUpstreamModel: null,
        extraHeaders: {},
        quotaTracker: { mode: "none" },
        enabled: true,
        updatedAtMs: now - 900_000,
      },
    ],
  };

  let ledgerEvents = [
    {
      tsMs: now - 120_000,
      clientId: "claude",
      planId: "tako-payg",
      planName: "Tako 按量算力",
      model: "claude-sonnet-5-5",
      inputTokens: 14200,
      outputTokens: 2180,
      cacheReadTokens: 8400,
      cacheWriteTokens: 0,
      ttftMs: 412,
      durationMs: 2840,
      statusCode: 200,
    },
    {
      tsMs: now - 480_000,
      clientId: "codex-cli",
      planId: "tako-payg",
      planName: "Tako 按量算力",
      model: "gpt-6.2-sol",
      inputTokens: 9600,
      outputTokens: 1540,
      cacheReadTokens: 3200,
      cacheWriteTokens: 0,
      ttftMs: 365,
      durationMs: 2110,
      statusCode: 200,
    },
    {
      tsMs: now - 960_000,
      clientId: "antigravity",
      planId: "cloud-seats",
      planName: "Antigravity 云端坐席",
      model: "gemini-4-neon",
      inputTokens: 22400,
      outputTokens: 3890,
      cacheReadTokens: 11200,
      cacheWriteTokens: 0,
      ttftMs: 298,
      durationMs: 3120,
      statusCode: 200,
    },
  ];

  const state = {
    baseUrl: "https://tako.shiroha.tech",
    manifestUrl: "https://tako.shiroha.tech/manifest.json",
    fallbackManifestUrl: "https://tako.shiroha.tech/manifest.json",
    autoCheckUpdates: false,
    preferChineseUi: true,
    themePref: config.theme ?? "light",
    uiDensity: "compact",
    uiMode: config.uiMode ?? "developer",
    uiModeSelected: true,
    homeEntryView: "desktop",
    homeEntryOrder: ["desktop", "cli", "ide"],
    desktopAppOrder: [],
    idePluginOrder: [],
    hiddenApps: [],
    explicitOfficialApps: [],
    mcp: {
      image: true,
      video: true,
      audio: true,
      search: true,
      consult: true,
      webPage: false,
      outputDir: "",
      consultModel: "gemini-4-neon",
    },
  };

  const dashboard = {
    account: {
      loggedIn: true,
      baseUrl: "https://tako.shiroha.tech",
      maskedKey: "cr_tako…9f2a",
      userName: "Shiroha",
      keyName: "主力密钥",
      activeKeyId: "key-1",
      displayLabel: "Shiroha - 主力密钥",
      savedKeys: [
        {
          id: "key-1",
          maskedKey: "cr_tako…9f2a",
          userName: "Shiroha",
          keyName: "主力密钥",
          displayLabel: "Shiroha - 主力密钥",
          active: true,
        },
      ],
      planName: "Pro",
      walletRemainUsd: 88.5,
      walletUsedUsd: 12.3,
      quota: null,
      error: null,
    },
    state,
    apps: [
      {
        id: "antigravity",
        name: "Antigravity",
        mode: "tako",
        mcpEnabled: true,
        hasBackup: true,
        running: false,
        chineseConfigured: true,
        install: { installed: true, version: "1.10.0", installPath: "/Applications/Antigravity.app", installKind: "app" },
        diagnostic: { ok: true, issues: [], notes: [] },
        uiPatch: { status: "patched", patchVersion: "2.1.0", hasValidBackup: true, targetAsarPath: null, note: null },
      },
      {
        id: "claude",
        name: "Claude Desktop",
        mode: "tako",
        mcpEnabled: true,
        hasBackup: true,
        running: false,
        chineseConfigured: true,
        install: { installed: true, version: "0.14.0", installPath: "/Applications/Claude.app", installKind: "app" },
        diagnostic: { ok: true, issues: [], notes: [] },
        uiPatch: { status: "patched", patchVersion: "2.1.0", hasValidBackup: true, targetAsarPath: null, note: null },
      },
    ],
    cachedManifest: null,
    localGatewayHealthy: true,
    localGatewayUrl: "http://127.0.0.1:18419",
    appVersion: "2.4.38",
    os: "macos",
  };

  function buildSummary(windowHours, planFilter, clientFilter) {
    const filtered = ledgerEvents.filter((ev) => {
      if (planFilter && ev.planId !== planFilter) return false;
      if (clientFilter && ev.clientId !== clientFilter) return false;
      return true;
    });
    const inputTokens = filtered.reduce((s, e) => s + e.inputTokens, 0);
    const outputTokens = filtered.reduce((s, e) => s + e.outputTokens, 0);
    const cacheReadTokens = filtered.reduce((s, e) => s + e.cacheReadTokens, 0);
    const avgTtftMs =
      filtered.length > 0
        ? Math.round(filtered.reduce((s, e) => s + (e.ttftMs ?? 0), 0) / filtered.length)
        : null;
    const byPlanMap = new Map();
    const byClientMap = new Map();
    for (const ev of filtered) {
      const p = byPlanMap.get(ev.planId) ?? {
        planId: ev.planId,
        planName: ev.planName,
        requests: 0,
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
      };
      p.requests += 1;
      p.inputTokens += ev.inputTokens;
      p.outputTokens += ev.outputTokens;
      p.cacheReadTokens += ev.cacheReadTokens;
      byPlanMap.set(ev.planId, p);

      const c = byClientMap.get(ev.clientId) ?? {
        clientId: ev.clientId,
        requests: 0,
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
      };
      c.requests += 1;
      c.inputTokens += ev.inputTokens;
      c.outputTokens += ev.outputTokens;
      c.cacheReadTokens += ev.cacheReadTokens;
      byClientMap.set(ev.clientId, c);
    }

    const bucketLabels =
      windowHours <= 5
        ? ["10:00", "11:00", "12:00", "13:00", "14:00"]
        : windowHours <= 24
          ? ["00:00", "04:00", "08:00", "12:00", "16:00", "20:00"]
          : ["12月10日", "12月14日", "12月18日", "12月22日", "12月26日", "12月29日", "今天"];

    const series =
      filtered.length === 0
        ? []
        : bucketLabels.map((label, idx) => ({
            bucketTsMs: now - (bucketLabels.length - idx) * 3600_000,
            label,
            requests: Math.max(1, Math.round((filtered.length * (idx + 1)) / bucketLabels.length)),
            inputTokens: Math.round((inputTokens * (idx + 1)) / (bucketLabels.length * 2)),
            outputTokens: Math.round((outputTokens * (idx + 1)) / (bucketLabels.length * 2)),
            cacheReadTokens: Math.round((cacheReadTokens * (idx + 1)) / (bucketLabels.length * 2)),
          }));

    return {
      windowHours,
      totalRequests: filtered.length,
      successRequests: filtered.filter((e) => e.statusCode >= 200 && e.statusCode < 300).length,
      inputTokens,
      outputTokens,
      cacheReadTokens,
      cacheWriteTokens: 0,
      avgTtftMs,
      byPlan: Array.from(byPlanMap.values()),
      byClient: Array.from(byClientMap.values()),
      series,
    };
  }

  window.__PLANS_E2E__ = { calls };
  let cbId = 0;
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
  window.__TAURI_INTERNALS__ = {
    transformCallback: () => ++cbId,
    invoke: async (command, args = {}) => {
      calls.push({ command, args: clone(args) });
      switch (command) {
        case "plugin:event|listen":
        case "plugin:event|unlisten":
          return 1;
        case "get_dashboard":
          return clone({ ...dashboard, state });
        case "get_running_states":
          return {};
        case "save_settings":
          Object.assign(state, args.input ?? {});
          return clone(state);
        case "sync_window_theme":
          return null;
        case "fetch_tako_announcements":
          return [];
        case "get_extensions_summary":
          return { mcpCount: 1, skillsCount: 2, skillsUpdatableCount: 0, pluginsCount: 0, promptsCount: 1 };
        case "get_edgeone_status":
          return { nodeAvailable: true, cliInstalled: false, authenticated: false, workspaces: [], error: null };
        case "list_edgeone_sites":
          return [];
        case "get_ide_plugins_snapshot":
          return { editors: [], localGatewayHealthy: true, localGatewayUrl: "http://127.0.0.1:18419" };
        case "get_cli_tools_snapshot":
          return { takoCli: { installed: true, version: "0.3.84" }, tools: [], terminals: [] };
        case "get_growth_summary":
          return { supported: false, accountKey: null, fetchedAtUnix: 0, stale: false, usage: null, referral: null, error: null };
        case "get_cloud_seats_snapshot":
          return {
            allowed: true,
            gatewayUrl: "https://seat.shiroha.tech",
            seatsWebUrl: "https://tako.shiroha.tech/seats",
            takoCliInstalled: true,
            seatRuntimeReady: true,
            activeLeases: [],
            vehicles: [],
            activeSubscriptions: [],
            mySummary: {
              totalSeats: 35,
              usable7dPct: 48,
              combinedQuota: { geminiUsable7dPct: 48, claudeUsable7dPct: 29 },
            },
          };
        case "get_plan_registry":
          return clone(registry);
        case "upsert_compute_plan": {
          const inp = args.input;
          const id = inp.id || "plan-deepseek-token";
          const plan = {
            id,
            name: inp.name,
            kind: inp.kind || "third_party_token_plan",
            protocol: inp.protocol || "open_ai_chat",
            baseUrl: inp.baseUrl,
            secretHandle: inp.existingSecretHandle || `vault://${id}`,
            maskedKey: inp.rawApiKey ? `${inp.rawApiKey.slice(0, 6)}…${inp.rawApiKey.slice(-4)}` : "sk-***",
            modelMappings: inp.modelMappings ?? {},
            defaultUpstreamModel: inp.defaultUpstreamModel ?? null,
            extraHeaders: inp.extraHeaders ?? {},
            quotaTracker: inp.quotaTracker ?? { mode: "none" },
            enabled: inp.enabled ?? true,
            updatedAtMs: Date.now(),
          };
          const idx = registry.plans.findIndex((p) => p.id === id);
          if (idx >= 0) registry.plans[idx] = plan;
          else registry.plans.push(plan);
          return clone(plan);
        }
        case "set_default_compute_plan":
          registry.defaultPlanId = args.planId;
          return clone(registry);
        case "remove_compute_plan":
          registry.plans = registry.plans.filter((p) => p.id !== args.planId);
          return clone(registry);
        case "bind_client_compute_plan": {
          const target = args.isCli ? registry.cliBindings : registry.clientBindings;
          if (!args.planId) delete target[args.clientKey];
          else target[args.clientKey] = args.planId;
          return clone(registry);
        }
        case "probe_plan_quota":
          return {
            planId: args.planId,
            mode: "http_probe",
            remaining: 42.75,
            total: 100,
            used: 57.25,
            remainingPct: 42.75,
            currencyLabel: "USD",
            checkedAtMs: Date.now(),
            error: null,
          };
        case "get_usage_ledger_summary":
          return clone(buildSummary(args.windowHours ?? 24, args.planFilter, args.clientFilter));
        case "get_usage_recent_events": {
          const filtered = ledgerEvents.filter((ev) => {
            if (args.planFilter && ev.planId !== args.planFilter) return false;
            if (args.clientFilter && ev.clientId !== args.clientFilter) return false;
            return true;
          });
          return clone(filtered.slice(args.offset ?? 0, (args.offset ?? 0) + (args.limit ?? 12)));
        }
        case "clear_usage_ledger":
          ledgerEvents = [];
          return null;
        default:
          return null;
      }
    },
  };
}

async function assertZeroJargonAndCleanLayout(page, label) {
  const report = await page.evaluate(() => {
    const vw = window.innerWidth;
    const docOverflow = document.documentElement.scrollWidth - vw;
    const nav = document.querySelector('[data-testid="primary-nav-tabs"]');
    const navOverflow = nav ? nav.scrollWidth - nav.clientWidth : 0;
    const bodyText = document.body.innerText || "";
    const hasForbidden = [
      "白名单",
      "内测",
      "车舱",
      "零正文环形账本",
      "算力卡包",
      "独立分流矩阵",
      "TTFT",
    ].some((w) => bodyText.includes(w));
    return { docOverflow, navOverflow, hasForbidden };
  });
  assert.ok(report.docOverflow <= 1, `[${label}] horizontal overflow=${report.docOverflow}`);
  assert.ok(report.navOverflow <= 1, `[${label}] primary-nav-tabs overflow=${report.navOverflow}`);
  assert.equal(report.hasForbidden, false, `[${label}] forbidden internal wording leaked`);
}

const server = await createServer({
  root,
  server: { host: "127.0.0.1", port: 0, strictPort: false, hmr: false, watch: null },
  logLevel: "error",
});

let browser;
try {
  await server.listen();
  const address = server.httpServer.address();
  const url = `http://127.0.0.1:${address.port}/`;
  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  async function runScenario(theme, viewport, shotPrefix) {
    const context = await browser.newContext({
      viewport,
      deviceScaleFactor: 2,
      reducedMotion: "reduce",
    });
    const page = await context.newPage();
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    await page.addInitScript(installPlansLedgerTauriMock, { theme, uiMode: "developer" });
    await page.goto(url, { waitUntil: "networkidle" });

    // 1. Unified 4-Tab Header Nav: 启动台 -> 供应商
    await page.getByTestId("primary-nav-tabs").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("primary-tab-clients").getAttribute("data-active"), "true");
    await page.getByTestId("primary-tab-plans").click();
    await page.getByTestId("plans-and-ledger-panel").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("primary-tab-plans").getAttribute("data-active"), "true");

    // 2. Verify Single Tako Master Hero Stage + Compact Cloud Seats List Row below
    await page.getByTestId("tako-crown-hero-stage").waitFor({ state: "visible" });
    await page.getByTestId("plan-card-tako-payg").waitFor({ state: "visible" });
    await page.getByTestId("plan-card-cloud-seats").waitFor({ state: "visible" });
    await page.getByTestId("plan-card-official").waitFor({ state: "visible" });
    const heroText = await page.getByTestId("tako-crown-hero-stage").innerText();
    assert.ok(
      heroText.includes("Tako 账户") && !heroText.includes("云端包月坐席"),
      "Top hero stage must contain ONLY the single Tako Account card",
    );
    const walletListText = await page.getByTestId("plans-wallet-section").innerText();
    assert.ok(
      walletListText.includes("Antigravity 云端包月坐席") &&
        walletListText.includes("窗口冷却时自动由 Tako 接力"),
      "Purchased Cloud Seats must render as a compact subordinate list row",
    );
    const iconAudit = await page.evaluate(() =>
      ["official", "tako-payg", "cloud-seats"].every((id) =>
        Boolean(
          document.querySelector(
            `[data-testid="plan-card-${id}"] svg, [data-testid="plan-card-${id}"] img`,
          ),
        ),
      ),
    );
    assert.equal(iconAudit, true, "All provider list rows must render crisp vector brand icons");

    // 3. Click "+ 添加供应商" -> Vendor Preset Wall -> click DeepSeek preset -> 1-step Key + 给谁用 app chips!
    await page.getByTestId("open-add-plan-modal").click();
    await page.getByTestId("provider-preset-wall").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(screenshotDir, `${shotPrefix}-01-preset-wall.png`) });

    await page.getByTestId("preset-vendor-deepseek").click();
    await page.getByTestId("plan-editor-modal").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("plan-input-name").inputValue(), "DeepSeek");
    assert.equal(await page.getByTestId("plan-tier-opus").inputValue(), "deepseek-reasoner");
    assert.equal(await page.getByTestId("plan-tier-sonnet").inputValue(), "deepseek-chat");
    assert.equal(await page.getByTestId("plan-tier-haiku").inputValue(), "deepseek-chat");
    assert.ok(
      (await page.getByTestId("plan-strategy-append").innerText()).includes("Tako 保持主力"),
    );
    await page.getByTestId("plan-input-apikey").fill("sk-ds-9988776655443322");

    // Assign directly to Claude & Codex CLI via clickable icon chips, then capture the high-icon mapping modal!
    await page.getByTestId("plan-assign-chip-claude").click();
    await page.getByTestId("plan-assign-chip-codex-cli").click();
    await page.screenshot({ path: path.join(screenshotDir, `${shotPrefix}-02-plan-editor.png`) });

    // Optional advanced mapping & quota probe
    await page.getByTestId("plan-toggle-advanced").click();
    await page.getByTestId("plan-select-protocol").selectOption("anthropic_messages");
    await page.getByTestId("plan-model-mappings").getByRole("button", { name: "添加映射" }).click();
    await page.locator('input[placeholder="入站匹配 (如 claude-*)"]').fill("claude-*");
    await page.locator('input[placeholder="上游真实模型 ID"]').fill("deepseek-reasoner");
    await page.getByTestId("plan-quota-mode").selectOption("http_probe");

    await page.getByTestId("plan-save-submit").click();
    await page.getByTestId("plan-editor-modal").waitFor({ state: "hidden" });

    const newRow = page.getByTestId("plan-card-plan-deepseek-token");
    await newRow.waitFor({ state: "visible" });

    // 4. Probe quota directly on the DeepSeek row
    await page.getByTestId("probe-plan-quota-plan-deepseek-token").click();
    await newRow.getByText("余额 $42.75").waitFor({ state: "visible" });
    await assertZeroJargonAndCleanLayout(page, `${shotPrefix}-providers-list`);
    await page.screenshot({ path: path.join(screenshotDir, `${shotPrefix}-03-providers-list.png`) });

    // 4b. On >= 900px desktop width, verify Launchpad Tako-First Crown Route Popover & Appended Merge Banner
    if (viewport.width >= 900) {
      await page.getByTestId("primary-tab-clients").click();
      const routeBtn = page.getByTestId("launcher-plan-select-antigravity");
      await routeBtn.waitFor({ state: "visible" });
      await routeBtn.click();
      const pop = page.getByTestId("launcher-plan-popover-antigravity");
      await pop.waitFor({ state: "visible" });
      const popText = await pop.innerText();
      assert.ok(popText.includes("Tako") && !popText.includes("最优先推荐"));
      assert.ok(popText.includes("DeepSeek") && popText.includes("无需切走 Tako"));
      await page.screenshot({
        path: path.join(screenshotDir, `${shotPrefix}-05-launchpad-popover.png`),
      });
      await page.keyboard.press("Escape");
    }

    // 5. Switch to dedicated "用量" tab -> 3 balance cards + 4-cell KPI strip + stacked bar chart + collapsible call table
    await page.getByTestId("primary-tab-usage").click();
    const ledgerSection = page.getByTestId("usage-ledger-section");
    await ledgerSection.waitFor({ state: "visible" });
    assert.ok(
      (await ledgerSection.innerText()).includes("仅在本机统计次数与字数，不记录任何聊天内容"),
      "Usage page must show human-readable local privacy guarantee",
    );
    await page.getByTestId("ledger-trend-svg").waitFor({ state: "visible" });
    for (const h of [24, 168, 5, 720]) {
      await page.getByTestId(`ledger-window-${h}`).click();
    }
    await assertZeroJargonAndCleanLayout(page, `${shotPrefix}-usage-page`);
    await page.screenshot({ path: path.join(screenshotDir, `${shotPrefix}-04-usage-page.png`) });

    // Expand collapsible call events table & test two-click clear
    await page.getByTestId("toggle-ledger-events-btn").click();
    await page.getByTestId("ledger-events-table").getByText("claude-sonnet-5-5").waitFor({ state: "visible" });

    const clearBtn = page.getByTestId("ledger-clear-btn");
    await clearBtn.click();
    assert.ok((await clearBtn.innerText()).includes("再次点击确认清空"));
    await clearBtn.click();
    await page.getByTestId("ledger-events-table").getByText("暂无调用明细记录").waitFor({ state: "visible" });

    const calls = await page.evaluate(() => window.__PLANS_E2E__.calls);
    assert.ok(calls.some((c) => c.command === "upsert_compute_plan" && c.args.input.name === "DeepSeek"));
    assert.ok(
      calls.some(
        (c) =>
          c.command === "bind_client_compute_plan" &&
          c.args.clientKey === "claude" &&
          c.args.isCli === false &&
          c.args.planId === "plan-deepseek-token",
      ),
    );
    assert.ok(
      calls.some(
        (c) =>
          c.command === "bind_client_compute_plan" &&
          c.args.clientKey === "codex-cli" &&
          c.args.isCli === true &&
          c.args.planId === "plan-deepseek-token",
      ),
    );
    assert.ok(calls.some((c) => c.command === "probe_plan_quota" && c.args.planId === "plan-deepseek-token"));
    assert.ok(calls.some((c) => c.command === "clear_usage_ledger"));
    assert.deepEqual(pageErrors, [], `[${shotPrefix}] pageErrors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  await runScenario("light", { width: 960, height: 760 }, "01-light-960");
  await runScenario("dark", { width: 960, height: 760 }, "02-dark-960");
  await runScenario("light", { width: 720, height: 560 }, "03-light-720-min");

  console.log(`PASS: Page 13 Providers & Usage E2E suite passed (3 viewports/themes, screenshots in ${screenshotDir})`);
} finally {
  if (browser) await browser.close();
  await server.close();
}
