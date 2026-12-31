import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const screenshotDir =
  path.join(process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"), "page-12-settings-growth");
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

function installPage12Mock(config) {
  const initialTheme = config.theme ?? "light";
  const initialDensity = config.density ?? "compact";
  localStorage.setItem("tako-switch-theme", initialTheme);
  localStorage.setItem("tako-switch-density", initialDensity);

  const clone = (v) => structuredClone(v);
  const calls = [];
  const clipboardWrites = [];
  const openUrls = [];
  window.__P12_CALLS__ = calls;
  window.__P12_CLIPBOARD__ = clipboardWrites;
  window.__P12_OPEN_URLS__ = openUrls;

  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: {
      writeText: async (text) => {
        clipboardWrites.push(String(text));
      },
      write: async (items) => {
        clipboardWrites.push(`[image:${items.length}]`);
      },
    },
  });

  const isEnterprise = Boolean(config.enterprise);
  const baseOrigin = "https://tako.shiroha.tech";
  let activeKeyId = "key-a";

  const savedKeys = [
    {
      id: "key-a",
      maskedKey: "cr_aaaa…1111",
      userName: "ShirohaAlice",
      keyName: isEnterprise ? "研发A-专属Key" : "takoswitch@mac-a1b2",
      alias: null,
      displayLabel: isEnterprise
        ? "ShirohaAlice - 研发A-专属Key"
        : "ShirohaAlice - 主力密钥",
      authSource: isEnterprise ? "manual" : "oauth",
      active: true,
    },
    {
      id: "key-b",
      maskedKey: "cr_bbbb…2222",
      userName: "BetaBob",
      keyName: "takoswitch@win-b3c4",
      alias: "副号",
      displayLabel: "BetaBob - 副号",
      authSource: "manual",
      active: false,
    },
  ];

  const syncSavedKeysActive = () => {
    for (const k of savedKeys) {
      k.active = k.id === activeKeyId;
    }
  };

  const buildAccount = () => {
    syncSavedKeysActive();
    const cur = savedKeys.find((k) => k.id === activeKeyId) ?? savedKeys[0];
    const ent = isEnterprise && cur.id === "key-a";
    return {
      loggedIn: true,
      baseUrl: baseOrigin,
      maskedKey: cur.maskedKey,
      userName: cur.userName,
      keyName: cur.keyName,
      activeKeyId: cur.id,
      activeKeyAlias: cur.alias,
      displayLabel: cur.displayLabel,
      savedKeys: clone(savedKeys),
      planName: ent ? null : cur.id === "key-a" ? "Pro" : "Lite",
      walletRemain: ent ? 5000000 : cur.id === "key-a" ? 6170000 : 20000000,
      walletUsed: ent ? 1250000 : cur.id === "key-a" ? 44050000 : 500000,
      walletRemainUsd: ent ? 10.0 : cur.id === "key-a" ? 12.34 : 40.0,
      walletUsedUsd: ent ? 2.5 : cur.id === "key-a" ? 88.1 : 1.0,
      quota: ent
        ? null
        : {
            windowCostLimit: 10,
            windowUsed: 4.2,
            windowMinutes: 300,
            dailyCostLimit: 0,
            dailyUsed: 0,
            weeklyCostLimit: 50,
            weeklyUsed: 15.5,
          },
      growthSupported: true,
      accountMode: ent ? "enterprise" : "personal",
      usageScope: ent ? "token" : "account",
      referralEnabled: !ent,
      tokenQuota: ent
        ? {
            id: 101,
            name: "研发A-专属Key",
            unlimitedQuota: false,
            remainQuota: 5000000,
            usedQuota: 1250000,
            remainUsd: 10.0,
            usedUsd: 2.5,
            expiredTime: 1893427200,
          }
        : null,
      error: null,
    };
  };

  const state = {
    baseUrl: baseOrigin,
    manifestUrl: `${baseOrigin}/manifest.json`,
    fallbackManifestUrl: `${baseOrigin}/manifest-fallback.json`,
    gatewayDisplayName: "Tako",
    autoCheckUpdates: true,
    preferChineseUi: true,
    agyFeedbackPreset: true,
    showTrayBalance: true,
    proxyMode: "system",
    bypassSystemProxy: false,
    telemetryEnabled: true,
    autoLaunchAtLogin: true,
    themePref: initialTheme,
    uiDensity: initialDensity,
    uiMode: "developer",
    uiModeSelected: true,
    hideGrowthCard: false,
    hiddenApps: [],
    releaseChannel: "stable",
    maxContextWindow: 200000,
    seriesOverrides: {},
    modelOverrides: {},
    mcp: {
      image: true,
      video: true,
      audio: true,
      search: true,
      consult: true,
      webPage: false,
      outputDir: "/tmp/tako-media",
      consultModel: "claude-sonnet-4-5",
    },
  };

  const apps = ["claude", "codex", "antigravity", "workbuddy", "dsh-tako"].map((id) => ({
    id,
    name: id,
    mode: "tako",
    mcpEnabled: true,
    hasBackup: true,
    running: false,
    chineseConfigured: true,
    install: {
      installed: true,
      version: "1.5.0",
      installPath: null,
      installKind: null,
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

  const buildDiagReport = () => ({
    checkedAt: "2026-12-30T11:45:00Z",
    targetUrl: "https://tako.shiroha.tech/api/status",
    currentMode: state.proxyMode,
    activeRoute: state.proxyMode === "system" ? "system" : "direct",
    systemProxy: {
      enabled: true,
      httpProxy: "http://127.0.0.1:7890",
      httpsProxy: "http://127.0.0.1:7890",
      socksProxy: null,
      pacUrl: null,
      bypassList: ["127.0.0.1", "localhost"],
      envProxies: [
        { name: "HTTPS_PROXY", value: "http://127.0.0.1:7890", source: "process" },
      ],
      effectiveProxyUrl: "http://127.0.0.1:7890",
      effectiveProxySource: "os_https",
      targetBypassedByRule: false,
      proxyHostPort: "127.0.0.1:7890",
      portReachable: true,
      portCheckMs: 1,
      isDeadPort: false,
    },
    direct: {
      route: "direct",
      configured: true,
      ok: true,
      httpStatus: 200,
      dnsMs: 11,
      tcpMs: 24,
      ttfbMs: 78,
      totalMs: 92,
      errorCategory: "ok",
      errorDetail: null,
      proxyEndpoint: null,
    },
    systemProxyProbe: {
      route: "system",
      configured: true,
      ok: true,
      httpStatus: 200,
      dnsMs: null,
      tcpMs: 1,
      ttfbMs: 4200,
      totalMs: 4380,
      errorCategory: "ok",
      errorDetail: null,
      proxyEndpoint: "http://127.0.0.1:7890",
    },
    verdict: {
      code: "direct_faster",
      severity: "warning",
      headline: "直连更快且正常，建议绕过代理",
      detail:
        "直连 Tako 耗时 92 ms，而系统代理耗时 4380 ms。建议切换为「智能择优」或将 *.shiroha.tech 加入绕过规则。",
      recommendedMode: "auto",
      bypassRuleDomain: "*.shiroha.tech",
      actions: [
        {
          id: "switch-auto",
          label: "切换为智能择优",
          kind: "set_proxy_mode",
          primary: true,
          targetMode: "auto",
          copyText: null,
        },
        {
          id: "copy-bypass-rule",
          label: "复制 *.shiroha.tech 绕过规则",
          kind: "copy_bypass_rule",
          primary: false,
          targetMode: null,
          copyText: "*.shiroha.tech",
        },
      ],
    },
    sanitizedSummary:
      "Tako Switch 网络诊断摘要（已脱敏）\n覆盖范围：Tako Switch 与内置本地网关（127.0.0.1:18419）\n连接模式: system | 诊断结论: 直连更快且正常 [direct_faster]",
  });

  const buildGrowthSnapshot = (days) => {
    const ent = isEnterprise && activeKeyId === "key-a";
    return {
      supported: true,
      accountKey: ent ? "101:ent" : activeKeyId,
      accountMode: ent ? "enterprise" : "personal",
      usageScope: ent ? "token" : "account",
      fetchedAtUnix: 1796101200,
      stale: false,
      usage: {
        schemaVersion: 1,
        generatedAt: 1796101200,
        quotaPerUnit: 500000,
        accountMode: ent ? "enterprise" : "personal",
        usageScope: ent ? "token" : "account",
        account: {
          remainQuota: ent ? 5000000 : 6170000,
          usedQuota: ent ? 1250000 : 44050000,
          remainUsd: ent ? 10.0 : 12.34,
          usedUsd: ent ? 2.5 : 88.1,
          planName: ent ? "" : "Pro",
        },
        token: ent
          ? {
              id: 101,
              name: "研发A-专属Key",
              unlimitedQuota: false,
              remainQuota: 5000000,
              usedQuota: 1250000,
              remainUsd: 10.0,
              usedUsd: 2.5,
              expiredTime: 1893427200,
            }
          : null,
        windows: ent
          ? []
          : [
              {
                name: "5h 滚动窗口",
                periodUnit: "hour",
                periodValue: 5,
                limitUsd: 10,
                usedUsd: 4.2,
                percent: 42,
                resetTime: Math.floor(Date.now() / 1000) + 5400,
                exceeded: false,
              },
              {
                name: "7 天周期",
                periodUnit: "day",
                periodValue: 7,
                limitUsd: 50,
                usedUsd: 15.5,
                percent: 31,
                resetTime: Math.floor(Date.now() / 1000) + 259200,
                exceeded: false,
              },
            ],
        mainQuota: null,
        range: { days, start: 1795536000, end: 1796101200, dayBucket: "Asia/Shanghai" },
        todayConsumeUsd: ent ? 0.62 : 0.84,
        daily: [
          { date: "2026-11-26", consumeUsd: 0.65, creditUsd: 0 },
          { date: "2026-11-28", consumeUsd: 2.15, creditUsd: 0 },
          { date: "2026-11-30", consumeUsd: 1.48, creditUsd: 0 },
          { date: "2026-12-01", consumeUsd: ent ? 0.62 : 0.84, creditUsd: 0 },
        ],
        summary: { totalConsumeUsd: ent ? 2.5 : 5.12, requests: ent ? 210 : 1284 },
        topModels: [
          {
            model: "claude-sonnet-4-5",
            requests: 812,
            promptTokens: 9120000,
            completionTokens: 410000,
            costUsd: 3.1,
            share: 0.61,
          },
          {
            model: "gpt-5-codex",
            requests: 312,
            promptTokens: 4200000,
            completionTokens: 210000,
            costUsd: 1.28,
            share: 0.25,
          },
          {
            model: "gemini-2.5-pro",
            requests: 160,
            promptTokens: 1800000,
            completionTokens: 95000,
            costUsd: 0.74,
            share: 0.14,
          },
        ],
        topModelsTruncated: false,
      },
      referral: ent
        ? null
        : {
            schemaVersion: 1,
            code: "a1B2c3D4e5F6g7H8i9J0kL",
            signUpPath: "/sign-up?aff=",
            rewardsFrozen: false,
            inviterBound: false,
            program: {
              trialActive: true,
              trialUsd: "5",
              rebateRateBps: 500,
              availableSlots: 2,
              slotExpiringAt: 1765180800,
              rewardedInviteLimit: 0,
              rewardedInvitesUsed: 0,
            },
            stats: {
              inviteeTotal: 3,
              currentMonthRebateQuota: 600000,
              currentMonthRebateUsd: 1.2,
              totalRebateQuota: 2400000,
              totalRebateUsd: 4.8,
            },
            invites: [
              {
                inviteeKey: "inv-001",
                maskedUsername: "c***",
                registeredAt: 1764400000,
                trialUsd: 5.0,
                rewardEligible: true,
                ineligibleReason: "",
                paid: true,
                subscriptionActive: false,
                netRebateUsd: 0.6,
              },
            ],
            hasMore: false,
          },
      error: null,
    };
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
            account: buildAccount(),
            state,
            apps,
            cachedManifest: null,
            localGatewayHealthy: true,
            localGatewayUrl: "http://127.0.0.1:18419",
            appVersion: "2.3.16",
            os: "macos",
            uiPatchPrompts: [],
          });
        case "get_running_states":
          return Object.fromEntries(apps.map((a) => [a.id, false]));
        case "sync_window_theme":
          return null;
        case "save_settings": {
          const patch = args.input ?? {};
          Object.assign(state, patch);
          return clone(state);
        }
        case "switch_saved_key":
          activeKeyId = args.keyId;
          return clone(buildAccount());
        case "rename_saved_key_alias": {
          const target = savedKeys.find((k) => k.id === args.keyId);
          if (target) {
            target.alias = args.alias ?? null;
          }
          return clone(buildAccount());
        }
        case "get_network_runtime_status":
          return {
            proxyMode: state.proxyMode,
            activeRoute: state.proxyMode === "system" ? "system" : "direct",
            autoDecided: state.proxyMode === "auto",
            lastDirectMs: 92,
            lastSystemMs: 4380,
            systemProxyEnabled: true,
            proxyHostPort: "127.0.0.1:7890",
            isDeadPort: false,
          };
        case "run_network_diagnostics":
          return buildDiagReport();
        case "get_sanitized_diagnostics_preview":
          return {
            takoSwitchVersion: "2.3.16",
            os: "macos",
            proxyMode: state.proxyMode,
            localGatewayHealthy: true,
            sanitized: true,
          };
        case "check_app_updates":
          return clone({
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
          });
        case "check_self_update_smart":
          return { available: false, version: null, notes: null, source: "oss" };
        case "get_growth_summary":
          return buildGrowthSnapshot(7);
        case "get_growth_snapshot":
          return buildGrowthSnapshot(args.days === 30 ? 30 : 7);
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
        case "get_extensions_summary":
          return {
            mcpCount: 2,
            skillsCount: 3,
            skillsUpdatableCount: 0,
            pluginsCount: 1,
            promptsCount: 2,
          };
        case "open_url":
          openUrls.push(args.url);
          return null;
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
  server: {
    host: "127.0.0.1",
    port: 0,
    strictPort: false,
    hmr: false,
    watch: null,
  },
});

let browser;
const savedScreenshots = [];

try {
  await server.listen();
  const address = server.httpServer.address();
  const port = typeof address === "object" && address ? address.port : 1420;
  const url = `http://127.0.0.1:${port}/`;

  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  async function openPage(mockConfig, viewport = { width: 1100, height: 780 }) {
    const context = await browser.newContext({
      viewport,
      colorScheme: mockConfig.theme ?? "light",
    });
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    await page.addInitScript(installPage12Mock, mockConfig);
    await page.goto(url, { waitUntil: "networkidle" });
    return { context, page, pageErrors };
  }

  async function assertNoHorizontalOverflow(page, label) {
    const overflowPx = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    assert.ok(overflowPx <= 1, `${label}: horizontal overflow ${overflowPx}px`);
  }

  async function snap(page, filename, fullPage = false) {
    const fullPath = path.join(screenshotDir, filename);
    await page.screenshot({ path: fullPath, fullPage });
    savedScreenshots.push(fullPath);
  }

  // =========================================================================
  // 1. General Settings — Light Theme (Keys, Silent Update, Theme/Density/Autostart,
  //    Diagnostic Export, Collapsible Advanced, Inline Network Diagnostics)
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      theme: "light",
      density: "compact",
      enterprise: false,
    });

    await page.getByTestId("topbar-gear-menu").click();
    await page.getByTestId("topbar-general-settings").click();
    await page.getByTestId("settings-account-keys-card").waitFor({ state: "visible" });

    // Verify account & multi-key card
    const accountCardText = await page.getByTestId("settings-account-keys-card").innerText();
    assert.ok(accountCardText.includes("$12.34"), "Account card must show wallet balance");
    await page.getByTestId("saved-key-row-key-a").waitFor({ state: "visible" });
    await page.getByTestId("saved-key-row-key-b").waitFor({ state: "visible" });
    await page.getByTestId("settings-add-key").waitFor({ state: "visible" });

    // Rename alias on key-b
    await page.getByRole("button", { name: "编辑备注 BetaBob - 副号" }).click();
    const aliasInput = page.getByPlaceholder("输入备注标签（留空清除）");
    await aliasInput.fill("测试别名");
    await aliasInput.press("Enter");
    await page.waitForTimeout(100);
    const renameCalled = await page.evaluate(() =>
      window.__P12_CALLS__.some(
        (c) =>
          c.command === "rename_saved_key_alias" &&
          c.args.keyId === "key-b" &&
          c.args.alias === "测试别名",
      ),
    );
    assert.ok(renameCalled, "Renaming alias must invoke rename_saved_key_alias");

    // Switch key to key-b, then back to key-a
    await page.getByTestId("saved-key-row-key-b").getByRole("button", { name: "切换" }).click();
    await page.waitForTimeout(120);
    assert.ok(
      (await page.getByTestId("saved-key-row-key-b").innerText()).includes("使用中"),
      "Switching key must mark key-b as active",
    );
    await page.getByTestId("saved-key-row-key-a").getByRole("button", { name: "切换" }).click();
    await page.waitForTimeout(120);

    await snap(page, "01-general-settings-light.png");

    // Verify L3 silent auto-update description & toggle
    const silentDesc = await page.getByTestId("settings-silent-update-desc").innerText();
    assert.equal(
      silentDesc.trim(),
      "后台静默预下载并在托盘空闲时无感更新，不弹窗打断工作",
      "Silent update description must match L3 silent hot-swap copy",
    );
    await page.getByTestId("settings-auto-update-toggle").click();
    await page.waitForTimeout(80);
    const autoUpdateSaved = await page.evaluate(() =>
      window.__P12_CALLS__.some(
        (c) => c.command === "save_settings" && c.args?.input?.autoCheckUpdates === false,
      ),
    );
    assert.ok(autoUpdateSaved, "Toggling silent auto-update must persist autoCheckUpdates");
    await page.getByTestId("settings-auto-update-toggle").click();

    // Verify autostart toggle
    await page.getByTestId("settings-auto-launch-at-login-toggle").click();
    await page.waitForTimeout(80);
    const autoLaunchSaved = await page.evaluate(() =>
      window.__P12_CALLS__.some(
        (c) => c.command === "save_settings" && c.args?.input?.autoLaunchAtLogin === false,
      ),
    );
    assert.ok(autoLaunchSaved, "Toggling autostart must persist autoLaunchAtLogin");

    // Verify Theme & Density segmented controls
    await page.getByTestId("settings-theme-pref").getByRole("button", { name: "深色" }).click();
    await page.waitForTimeout(60);
    assert.equal(
      await page.evaluate(() => document.documentElement.dataset.theme),
      "dark",
      "Clicking 深色 must set data-theme=dark",
    );
    await page.getByTestId("settings-theme-pref").getByRole("button", { name: "浅色" }).click();
    await page.waitForTimeout(60);
    assert.equal(
      await page.evaluate(() => document.documentElement.dataset.theme),
      "light",
      "Clicking 浅色 must restore data-theme=light",
    );

    await page.getByTestId("settings-ui-density").getByRole("button", { name: "舒适" }).click();
    await page.waitForTimeout(60);
    assert.equal(
      await page.evaluate(() => document.documentElement.dataset.density),
      "comfortable",
      "Clicking 舒适 must set data-density=comfortable",
    );
    await page.getByTestId("settings-ui-density").getByRole("button", { name: "紧凑" }).click();

    // Verify Diagnostic Export button copies sanitized JSON
    await page.getByTestId("settings-export-diagnostics").click();
    await page.waitForTimeout(100);
    const exportedJson = await page.evaluate(() => window.__P12_CLIPBOARD__.at(-1) ?? "");
    assert.ok(
      exportedJson.includes("takoSwitchVersion") && !exportedJson.includes("cr_"),
      `Exported diagnostics must contain sanitized JSON without secrets, got: ${exportedJson}`,
    );

    // Verify low-frequency Advanced section is collapsed by default, and expands/collapses cleanly
    assert.equal(
      await page.getByTestId("settings-advanced-panel").count(),
      0,
      "Advanced debug endpoints panel must be collapsed by default",
    );
    await page.getByTestId("settings-advanced-toggle").click();
    await page.getByTestId("settings-advanced-panel").waitFor({ state: "visible" });
    const advText = await page.getByTestId("settings-advanced-panel").innerText();
    assert.ok(
      advText.includes("本地统一网关") &&
        advText.includes("网关显示名称") &&
        advText.includes("Tako 服务端地址"),
      "Expanded advanced panel must house gateway & custom endpoint controls",
    );
    await page.getByTestId("settings-advanced-panel").scrollIntoViewIfNeeded();
    await snap(page, "03-general-settings-advanced-light.png");
    await page.getByTestId("settings-advanced-toggle").click();
    assert.equal(await page.getByTestId("settings-advanced-panel").count(), 0);

    // Run inline Network Diagnostics & switch mode to auto
    await page.getByTestId("network-diagnostics-card").scrollIntoViewIfNeeded();
    await page.getByTestId("network-diag-run-btn").click();
    await page.getByTestId("network-diag-report").waitFor({ state: "visible" });
    await page.getByTestId("network-diag-action-switch-auto").click();
    await page.waitForTimeout(80);
    assert.ok(
      (await page.getByTestId("network-diag-active-route-pill").innerText()).includes("当前走直连"),
      "Switching system -> auto must immediately update route pill to 当前走直连",
    );
    await snap(page, "02-general-settings-network-diag-light.png");

    await assertNoHorizontalOverflow(page, "settings-light");
    assert.deepEqual(pageErrors, [], `settings-light pageerrors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  // =========================================================================
  // 2. General Settings + Network Diagnostics Modal — Dark Theme
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      theme: "dark",
      density: "compact",
      enterprise: false,
    });

    await page.getByTestId("topbar-gear-menu").click();
    await page.getByTestId("topbar-general-settings").click();
    await page.getByTestId("settings-account-keys-card").waitFor({ state: "visible" });
    assert.equal(
      await page.evaluate(() => document.documentElement.dataset.theme),
      "dark",
    );
    await snap(page, "04-general-settings-dark.png");

    // Open Network Diagnostics Modal via statusbar shortcut
    await page.getByTestId("statusbar-network-diag").click();
    await page.getByTestId("network-diag-modal").waitFor({ state: "visible" });
    await page.getByTestId("network-diag-modal").getByTestId("network-diag-report").waitFor({
      state: "visible",
    });
    await snap(page, "05-network-diag-modal-dark.png");

    await page.getByTestId("network-diag-modal-close").click();
    await page.getByTestId("network-diag-modal").waitFor({ state: "detached" });

    // Verify lazy-loaded FeedbackModal opens & closes cleanly
    await page.locator("footer").getByRole("button", { name: "问题反馈" }).click();
    await page.getByTestId("feedback-modal").waitFor({ state: "visible" });
    await page.getByRole("button", { name: "关闭反馈弹窗" }).click();
    await page.getByTestId("feedback-modal").waitFor({ state: "detached" });

    await assertNoHorizontalOverflow(page, "settings-dark");
    assert.deepEqual(pageErrors, [], `settings-dark pageerrors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  // =========================================================================
  // 3. Growth Panel — Personal Mode (Light & Dark)
  // =========================================================================
  for (const theme of ["light", "dark"]) {
    const { context, page, pageErrors } = await openPage({
      theme,
      density: "compact",
      enterprise: false,
    });

    await page.getByTestId("overview-growth-detail").click();
    const panel = page.getByTestId("growth-panel");
    await panel.waitFor({ state: "visible" });
    assert.equal(await panel.getAttribute("data-account-mode"), "personal");
    assert.equal(await page.getByTestId("growth-wallet-remain").innerText(), "$12.34");
    await page.getByTestId("growth-usage-trend").waitFor({ state: "visible" });
    await page.getByTestId("growth-top-models").waitFor({ state: "visible" });
    await page.getByTestId("growth-invite-center").waitFor({ state: "visible" });
    await page.getByTestId("growth-share-toolbox").waitFor({ state: "visible" });
    await page.getByTestId("growth-invites-list").waitFor({ state: "visible" });

    // Toggle 30d & copy invite link
    await page.getByTestId("growth-days-30").click();
    await page.waitForTimeout(80);
    await page.getByTestId("growth-copy-link").click();
    const copied = await page.evaluate(() => window.__P12_CLIPBOARD__.at(-1) ?? "");
    assert.ok(copied.includes("aff=a1B2c3D4e5F6g7H8i9J0kL"));

    await assertNoHorizontalOverflow(page, `growth-personal-${theme}`);
    await snap(
      page,
      theme === "light" ? "06-growth-personal-light.png" : "07-growth-personal-dark.png",
    );
    assert.deepEqual(
      pageErrors,
      [],
      `growth-personal-${theme} pageerrors: ${pageErrors.join("; ")}`,
    );
    await context.close();
  }

  // =========================================================================
  // 4. Growth Panel + General Settings — Enterprise Mode (Dark, zero referral/wallet noise)
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      theme: "dark",
      density: "compact",
      enterprise: true,
    });

    await page.getByTestId("overview-growth-detail").click();
    const panel = page.getByTestId("growth-panel");
    await panel.waitFor({ state: "visible" });
    assert.equal(await panel.getAttribute("data-account-mode"), "enterprise");
    await page.getByTestId("growth-enterprise-overview").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("growth-token-remain").innerText(), "$10.00");
    assert.equal(await page.getByTestId("growth-token-used").innerText(), "$2.50");
    await page.getByTestId("growth-usage-trend").waitFor({ state: "visible" });
    await page.getByTestId("growth-top-models").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("growth-invite-center").count(), 0);
    assert.equal(await page.getByTestId("growth-share-toolbox").count(), 0);
    assert.equal(await page.getByTestId("growth-invites-list").count(), 0);

    const entGrowthText = await panel.innerText();
    assert.ok(!entGrowthText.includes("钱包余额") && !entGrowthText.includes("充值钱包"));
    await assertNoHorizontalOverflow(page, "growth-enterprise-dark");
    await snap(page, "08-growth-enterprise-dark.png");

    await page.getByTestId("topbar-gear-menu").click();
    await page.getByTestId("topbar-general-settings").click();
    await page.getByTestId("settings-enterprise-quota").waitFor({ state: "visible" });
    const entSettingsText = await page.getByTestId("settings-account-keys-card").innerText();
    assert.ok(entSettingsText.includes("企业模式") && entSettingsText.includes("$10.00"));
    assert.ok(!entSettingsText.includes("平台密钥管理") && !entSettingsText.includes("钱包余额"));
    await assertNoHorizontalOverflow(page, "settings-enterprise-dark");
    await snap(page, "09-settings-enterprise-dark.png");

    assert.deepEqual(pageErrors, [], `enterprise pageerrors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  console.log(
    `PASS: Page 12 E2E (Settings + Network Diagnostics + Growth Personal/Enterprise, Light/Dark, 0 pageerror) — ${savedScreenshots.length} screenshots saved to ${screenshotDir}`,
  );
} finally {
  if (browser) await browser.close();
  await server.close();
}
