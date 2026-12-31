import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const screenshotDir = path.join(
  process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"),
  "page-14-modules-doctor",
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

function installModulesDoctorTauriMock(config) {
  const calls = [];
  const clone = (v) => JSON.parse(JSON.stringify(v));
  const now = Date.now();

  let packs = [
    {
      id: "cloud-seats",
      title: "Antigravity 云端坐席",
      subtitle: "Gemini + Claude 双轨独立额度与多设备租约面板",
      installed: true,
      enabled: true,
      activeVersion: "1.4.2",
      sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
      diskBytes: 1_845_000,
      circuitBrokenReason: null,
    },
    {
      id: "tako-cli",
      title: "终端 CLI 引擎",
      subtitle: "管理 Claude CLI / Codex CLI / Agy CLI / TraeX / Pi CLI",
      installed: true,
      enabled: true,
      activeVersion: "0.3.84",
      sha256: "7f83b1657ff1fc53b92dc18148a1d65dfc2d4b1fa3d677284addd200126d9069",
      diskBytes: 6_240_000,
      circuitBrokenReason: null,
    },
    {
      id: "client-harness",
      title: "桌面与 IDE 适配层",
      subtitle: "按需同步 VS Code / Cursor / Trae CN 插件与上下文覆盖",
      installed: true,
      enabled: false,
      activeVersion: "1.2.0",
      sha256: "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9",
      diskBytes: 912_000,
      circuitBrokenReason: "连续 2 次自检超时，已自动回落到安全只读态",
    },
    {
      id: "doctor-harness",
      title: "智能配号与配置医生",
      subtitle: "粘贴文档自动配号 + 客户端配置文件快照自检修复",
      installed: true,
      enabled: true,
      activeVersion: "1.0.5",
      sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
      diskBytes: 428_000,
      circuitBrokenReason: null,
    },
    {
      id: "web-deploy",
      title: "网站托管 · Web Page",
      subtitle: "EdgeOne 静态站点一键部署与域名管理（未装零占用）",
      installed: false,
      enabled: false,
      activeVersion: null,
      sha256: null,
      diskBytes: 0,
      circuitBrokenReason: null,
    },
    {
      id: "remote-and-hub",
      title: "远程协同与扩展中心",
      subtitle: "手机远程会话协同 + 通用 MCP / Skills / 插件管理",
      installed: true,
      enabled: true,
      activeVersion: "1.1.3",
      sha256: "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae",
      diskBytes: 1_120_000,
      circuitBrokenReason: null,
    },
  ];

  let findings = [
    {
      clientId: "claude",
      severity: "error",
      issueCode: "MALFORMED_JSON_TRAIL",
      summary: "检测到 claude_desktop_config.json 存在多余逗号导致客户端启动白屏",
      targetPath: "~/.config/Claude/claude_desktop_config.json",
      canAutoRepair: true,
    },
    {
      clientId: "codex",
      severity: "warn",
      issueCode: "STALE_GATEWAY_PORT",
      summary: "config.toml 仍指向旧端口 18418，建议更新至本地统一网关 18419",
      targetPath: "~/.codex/config.toml",
      canAutoRepair: true,
    },
  ];

  let snapshots = [];

  const registry = {
    schemaVersion: 1,
    defaultPlanId: "tako-payg",
    clientBindings: {},
    cliBindings: {},
    plans: [
      {
        id: "tako-payg",
        name: "Tako 按量算力",
        kind: "tako_payg",
        protocol: "open_ai_chat",
        baseUrl: "https://tako.shiroha.tech",
        secretHandle: "vault://tako",
        maskedKey: "cr_tako…9f2a",
        modelMappings: {},
        defaultUpstreamModel: null,
        extraHeaders: {},
        quotaTracker: { mode: "none" },
        enabled: true,
        updatedAtMs: now - 1000,
      },
    ],
  };

  const state = {
    baseUrl: "https://tako.shiroha.tech",
    manifestUrl: "",
    fallbackManifestUrl: "",
    autoCheckUpdates: false,
    preferChineseUi: true,
    themePref: config.theme ?? "light",
    uiDensity: "compact",
    uiMode: "developer",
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
      walletRemainUsd: 64.2,
      walletUsedUsd: 18.0,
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
    ],
    cachedManifest: null,
    localGatewayHealthy: true,
    localGatewayUrl: "http://127.0.0.1:18419",
    appVersion: "2.4.38",
    os: "macos",
  };

  window.__MODULES_E2E__ = { calls };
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
          return { allowed: false, gatewayUrl: "", seatsWebUrl: "", takoCliInstalled: true, seatRuntimeReady: true, activeLeases: [], vehicles: [], activeSubscriptions: [] };
        case "get_kernel_hotswap_status":
          return {
            activeVersion: "2.4.38",
            stage: "verified",
            stagedVersion: null,
            lastVerifiedVersion: "2.4.38",
            rollbackCount: 0,
            totalSwapCount: 3,
          };
        case "list_dynamic_packs":
          return clone(packs);
        case "enable_dynamic_pack": {
          packs = packs.map((p) =>
            p.id === args.packId
              ? {
                  ...p,
                  installed: true,
                  enabled: true,
                  activeVersion: p.activeVersion || "1.0.0",
                  sha256: p.sha256 || "abcd1234abcd1234abcd1234abcd1234abcd1234abcd1234abcd1234abcd1234",
                  diskBytes: p.diskBytes || 540_000,
                  circuitBrokenReason: null,
                }
              : p,
          );
          return clone(packs.find((p) => p.id === args.packId));
        }
        case "uninstall_dynamic_pack": {
          packs = packs.map((p) =>
            p.id === args.packId
              ? {
                  ...p,
                  installed: false,
                  enabled: false,
                  activeVersion: null,
                  sha256: null,
                  diskBytes: 0,
                  circuitBrokenReason: null,
                }
              : p,
          );
          return clone(packs.find((p) => p.id === args.packId));
        }
        case "doctor_chat_turn": {
          const rawMsg = String(args.input?.userMessage ?? "");
          const masked = rawMsg.replace(/\bsk-[A-Za-z0-9_-]+/g, (m) => `${m.slice(0, 6)}•••${m.slice(-4)}`);
          const hadSecretRedacted = masked !== rawMsg;
          if (rawMsg.includes("https://") || rawMsg.includes("http://")) {
            const createdPlan = {
              id: "plan-moonshot-kimi",
              name: "Moonshot Kimi Token Plan",
              kind: "third_party_token_plan",
              protocol: "open_ai_chat",
              baseUrl: "https://api.moonshot.cn",
              secretHandle: "vault://draft-moonshot-01",
              maskedKey: "sk-ms-•••4321",
              modelMappings: { "claude-*": "kimi-k2-thinking" },
              defaultUpstreamModel: "kimi-k2-thinking",
              extraHeaders: {},
              quotaTracker: { mode: "none" },
              enabled: true,
              updatedAtMs: Date.now(),
            };
            registry.plans = [...registry.plans.filter((p) => p.id !== createdPlan.id), createdPlan];
            registry.clientBindings.claude = createdPlan.id;
            return {
              maskedUserText: masked,
              hadSecretRedacted,
              replyText: "搞定！已经帮你把 Moonshot Kimi Token Plan 测通保存，并直接绑定给 Claude Desktop 使用啦。",
              actions: [
                {
                  kind: "created_plan",
                  title: "已配好「Moonshot Kimi Token Plan」",
                  detail: "接口已测通，自动发现 3 个可用模型。",
                  clientId: null,
                  planId: createdPlan.id,
                  planKind: "third_party_token_plan",
                  protocol: "open_ai_chat",
                  baseUrl: "https://api.moonshot.cn",
                  undoSnapshotId: null,
                  ok: true,
                },
                {
                  kind: "bound_client",
                  title: "已将 Claude Desktop 切换到「Moonshot Kimi Token Plan」",
                  detail: "现在打开该软件即可直接使用这套算力。",
                  clientId: "claude",
                  planId: createdPlan.id,
                  planKind: "third_party_token_plan",
                  protocol: "open_ai_chat",
                  baseUrl: null,
                  undoSnapshotId: null,
                  ok: true,
                },
              ],
              createdPlan,
              pendingPlanDraft: {
                existingPlanId: createdPlan.id,
                name: "Moonshot Kimi Token Plan",
                baseUrl: "https://api.moonshot.cn",
                protocol: "open_ai_chat",
                secretHandle: "vault://draft-moonshot-01",
                maskedKey: "sk-ms-•••4321",
                discoveredModels: ["kimi-k2-thinking", "kimi-k2-turbo", "moonshot-v1-128k"],
                recommendedMappings: { "claude-*": "kimi-k2-thinking" },
                quotaTracker: { mode: "none" },
                probeVerified: true,
                probeLatencyMs: 184,
                warnings: [],
                toolTrace: [],
              },
              suggestedReplies: ["看看我现在还剩多少额度"],
            };
          }
          const snap = {
            snapshotId: "snap-claude-001",
            createdAtMs: Date.now(),
            summary: "自动备份 Claude Desktop 配置",
            filesBackedUp: ["settings.json"],
          };
          snapshots = [snap, ...snapshots];
          findings = [];
          return {
            maskedUserText: masked,
            hadSecretRedacted: false,
            replyText: "查到原因并帮你修好啦（共修复 1 处配置问题），修改前已经自动存好了备份。",
            actions: [
              {
                kind: "repaired_config",
                title: "已自动修复 Claude Desktop 配置",
                detail: "检测到 Claude Desktop 的本地设置文件格式异常，已自动修复并留好原文件备份。",
                clientId: "claude",
                planId: null,
                planKind: null,
                protocol: null,
                baseUrl: null,
                undoSnapshotId: "snap-claude-001",
                ok: true,
              },
            ],
            createdPlan: null,
            pendingPlanDraft: null,
            suggestedReplies: ["撤销刚才的修改", "看看我现在还剩多少额度"],
          };
        }
        case "doctor_analyze_plan_doc":
          return {
            name: "Moonshot Kimi Token Plan",
            baseUrl: "https://api.moonshot.cn",
            protocol: "open_ai_chat",
            secretHandle: "vault://draft-moonshot-01",
            maskedKey: "sk-ms-…4321",
            discoveredModels: ["kimi-k2-thinking", "kimi-k2-turbo", "moonshot-v1-128k"],
            recommendedMappings: { "claude-*": "kimi-k2-thinking" },
            quotaTracker: {
              mode: "http_probe",
              endpoint_path: "/v1/users/me/balance",
              remain_json_path: "data.available_balance",
              total_json_path: null,
              currency_label: "CNY",
            },
            probeVerified: true,
            probeLatencyMs: 184,
            warnings: ["已自动移除末尾 /v1 避免路径重复拼接"],
            toolTrace: [
              { tool: "extract_endpoints", summary: "提取根地址 https://api.moonshot.cn", ok: true },
              { tool: "detect_protocol_dialect", summary: "识别协议为 OpenAI Chat", ok: true },
              { tool: "vault_seal_secret", summary: "密钥已封装为本地 Rust 句柄 vault://draft-moonshot-01", ok: true },
              { tool: "probe_models_readonly", summary: "GET /v1/models 成功，发现 3 个上游模型", ok: true },
              { tool: "suggest_model_mappings", summary: "生成 claude-* -> kimi-k2-thinking 映射建议", ok: true },
              { tool: "detect_quota_endpoint", summary: "匹配同源余量探针 /v1/users/me/balance", ok: true },
            ],
          };
        case "doctor_diagnose_clients":
          return clone(findings);
        case "doctor_repair_client_config": {
          const snap = {
            snapshotId: "snap-claude-001",
            createdAtMs: Date.now(),
            summary: `修复 ${args.targetPath}`,
            filesBackedUp: [args.targetPath],
          };
          snapshots = [snap, ...snapshots];
          findings = findings.filter((f) => f.targetPath !== args.targetPath);
          return clone(snap);
        }
        case "doctor_list_undo_snapshots":
          return clone(snapshots);
        case "doctor_undo_repair": {
          const targetSnap = snapshots.find((s) => s.snapshotId === args.snapshotId);
          snapshots = snapshots.filter((s) => s.snapshotId !== args.snapshotId);
          if (targetSnap) {
            findings = [
              {
                clientId: "claude",
                severity: "error",
                issueCode: "MALFORMED_JSON_TRAIL",
                summary: "检测到 claude_desktop_config.json 存在多余逗号导致客户端启动白屏",
                targetPath: "~/.config/Claude/claude_desktop_config.json",
                canAutoRepair: true,
              },
              ...findings,
            ];
          }
          return null;
        }
        case "get_plan_registry":
          return clone(registry);
        case "get_usage_ledger_summary":
          return {
            windowHours: args.windowHours ?? 24,
            totalRequests: 0,
            successRequests: 0,
            inputTokens: 0,
            outputTokens: 0,
            cacheReadTokens: 0,
            cacheWriteTokens: 0,
            avgTtftMs: null,
            byPlan: [],
            byClient: [],
            series: [],
          };
        case "get_usage_recent_events":
          return [];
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
    const bodyText = document.body.innerText || "";
    const hasForbidden = [
      "白名单",
      "内测",
      "车舱",
      "InspectDocSnippet",
      "Rust 句柄",
      "同源只读",
      "MALFORMED_JSON_TRAIL",
      "corrupted_json",
      "vault_seal_secret",
      "微内核状态",
      "A/B 守护",
      "按需能力模块箱",
      "零内存常驻",
    ].some((w) => bodyText.includes(w));
    return { docOverflow, hasForbidden };
  });
  assert.ok(report.docOverflow <= 1, `[${label}] horizontal overflow=${report.docOverflow}`);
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
    const context = await browser.newContext({ viewport, deviceScaleFactor: 2 });
    const page = await context.newPage();
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    await page.addInitScript(installModulesDoctorTauriMock, { theme });
    await page.goto(url, { waitUntil: "networkidle" });

    // 1. Navigate to 模块箱 via 3-tab PrimaryNavBar
    await page.getByTestId("primary-tab-modules").click();
    await page.getByTestId("modules-box-panel").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("primary-tab-modules").getAttribute("data-active"), "true");

    // 2. Subtle human-friendly version footer (zero microkernel jargon)
    const strip = page.getByTestId("kernel-hotswap-strip");
    await strip.waitFor({ state: "visible" });
    const stripText = await strip.innerText();
    assert.ok(stripText.includes("v2.4.38") && stripText.includes("后台自动无感更新已开启"));

    // 3. All 6 external dynamic packs + circuit-breaker banner on client-harness
    for (const packId of [
      "cloud-seats",
      "tako-cli",
      "client-harness",
      "doctor-harness",
      "web-deploy",
      "remote-and-hub",
    ]) {
      await page.getByTestId(`pack-card-${packId}`).waitFor({ state: "visible" });
      const hasPackIcon = await page
        .getByTestId(`pack-card-${packId}`)
        .evaluate((el) => Boolean(el.querySelector("svg, img")));
      assert.equal(hasPackIcon, true, `pack-card-${packId} must render visual icon tile`);
    }
    const harnessText = await page.getByTestId("pack-card-client-harness").innerText();
    assert.ok(
      harnessText.includes("因版本更新已自动暂停保护") && harnessText.includes("连续 2 次自检超时"),
      `client-harness should show friendly protection banner, got: ${harnessText}`,
    );

    await assertZeroJargonAndCleanLayout(page, `${shotPrefix}-modules-box`);
    await page.screenshot({ path: path.join(screenshotDir, `${shotPrefix}-01-modules-box.png`), fullPage: true });

    // 4. Turn OFF cloud-seats sliding switch -> invokes uninstall_dynamic_pack & becomes 未启用
    await page.getByTestId("pack-toggle-cloud-seats").click();
    await page.waitForFunction(() => {
      const text = document.querySelector('[data-testid="pack-card-cloud-seats"]')?.innerText ?? "";
      return text.includes("未启用");
    });

    // 5. Turn ON uninstalled web-deploy pack & open -> invokes enable_dynamic_pack & navigates to webpage
    await page.getByTestId("pack-open-or-enable-web-deploy").click();
    await page.getByTestId("topbar-back-home").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("topbar-subpage-title").innerText(), "网站托管");
    await page.getByTestId("topbar-back-home").click();
    await page.getByTestId("primary-tab-modules").waitFor({ state: "visible" });

    // 6. Open conversational DoctorHarnessDrawer -> 1-click plain-language check & auto-repair -> 1-click inline undo!
    await page.getByTestId("open-doctor-drawer-btn").click();
    await page.getByTestId("doctor-harness-drawer").waitFor({ state: "visible" });
    await page.getByTestId("doctor-quick-check").click();
    await page.getByTestId("doctor-undo-btn-snap-claude-001").waitFor({ state: "visible" });
    await assertZeroJargonAndCleanLayout(page, `${shotPrefix}-doctor-chat-repaired`);
    await page.screenshot({ path: path.join(screenshotDir, `${shotPrefix}-02-doctor-chat-repaired.png`) });

    await page.getByTestId("doctor-undo-btn-snap-claude-001").click();
    await page.getByText("已经帮你撤销刚才的修改，恢复到修改前的原样啦。").waitFor({ state: "visible" });

    // 7. Conversational 1-sentence 3rd-party URL + API key setup -> masks key immediately -> fine-tune draft in PlanEditorModal!
    const rawSecret = "sk-ms-1122334455664321";
    await page
      .getByTestId("doctor-chat-input")
      .fill(`帮我把这个配给 Claude 用 https://api.moonshot.cn/v1 ${rawSecret}`);
    await page.getByTestId("doctor-chat-send").click();
    await page.getByText("sk-ms-•••4321").first().waitFor({ state: "visible" });
    await page.getByTestId("doctor-apply-draft-btn").waitFor({ state: "visible" });

    const bodySnapshot = await page.evaluate(() => document.body.innerText || "");
    assert.equal(bodySnapshot.includes(rawSecret), false, "Raw API key must NEVER appear in chat DOM");
    await assertZeroJargonAndCleanLayout(page, `${shotPrefix}-doctor-chat-thirdparty`);
    await page.screenshot({ path: path.join(screenshotDir, `${shotPrefix}-03-doctor-chat-thirdparty.png`) });

    await page.getByTestId("doctor-apply-draft-btn").click();
    await page.getByTestId("doctor-harness-drawer").waitFor({ state: "hidden" });
    await page.getByTestId("plans-and-ledger-panel").waitFor({ state: "visible" });
    await page.getByTestId("plan-editor-modal").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("plan-input-name").inputValue(), "Moonshot Kimi Token Plan");
    await page.getByTestId("plan-edit-baseurl-btn").click();
    assert.equal(await page.getByTestId("plan-input-baseurl").inputValue(), "https://api.moonshot.cn");
    await page.getByRole("button", { name: "取消", exact: true }).click();
    await page.getByTestId("plan-editor-modal").waitFor({ state: "hidden" });

    const calls = await page.evaluate(() => window.__MODULES_E2E__.calls);
    assert.ok(calls.some((c) => c.command === "get_kernel_hotswap_status"));
    assert.ok(calls.some((c) => c.command === "list_dynamic_packs"));
    assert.ok(calls.some((c) => c.command === "uninstall_dynamic_pack" && c.args.packId === "cloud-seats"));
    assert.ok(calls.some((c) => c.command === "enable_dynamic_pack" && c.args.packId === "web-deploy"));
    assert.ok(calls.some((c) => c.command === "doctor_chat_turn"));
    assert.ok(calls.some((c) => c.command === "doctor_undo_repair" && c.args.snapshotId === "snap-claude-001"));
    assert.deepEqual(pageErrors, [], `[${shotPrefix}] pageErrors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  await runScenario("light", { width: 960, height: 760 }, "01-light-960");
  await runScenario("dark", { width: 960, height: 760 }, "02-dark-960");
  await runScenario("light", { width: 720, height: 560 }, "03-light-720-min");

  console.log(`PASS: Page 14 Modules & Doctor E2E suite passed (3 viewports/themes, screenshots in ${screenshotDir})`);
} finally {
  if (browser) await browser.close();
  await server.close();
}
