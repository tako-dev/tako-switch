import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const outputDir = path.join(root, "src-tauri", "target", "network-diag-ui");
await mkdir(outputDir, { recursive: true });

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

// Fixtures strictly mirror Rust `run_network_diagnostics_against` (`activeRoute` matches `currentMode`).
const SCENARIOS = {
  direct_faster: {
    checkedAt: "2026-12-23T08:00:00Z",
    targetUrl: "https://tako.shiroha.tech/api/status",
    currentMode: "system",
    activeRoute: "system",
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
      dnsMs: 12,
      tcpMs: 26,
      ttfbMs: 82,
      totalMs: 96,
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
      ttfbMs: 5200,
      totalMs: 5420,
      errorCategory: "ok",
      errorDetail: null,
      proxyEndpoint: "http://127.0.0.1:7890",
    },
    verdict: {
      code: "direct_faster",
      severity: "warning",
      headline: "直连更快且正常，建议绕过代理",
      detail:
        "直连 Tako 耗时 96 ms，而代理耗时 5420 ms 明显偏慢。建议启用「智能择优」或「强制直连」，并在 Clash / FlClash / 蜂窝等代理软件中将 *.shiroha.tech 加入绕过/直连规则。",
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
          id: "switch-direct",
          label: "强制直连（绕过代理）",
          kind: "set_proxy_mode",
          primary: false,
          targetMode: "direct",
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
      "Tako Switch 网络诊断摘要（已脱敏）\n覆盖范围：Tako Switch 与内置本地网关（127.0.0.1:18419）\n连接模式: system | 当前通路: system | 目标: https://tako.shiroha.tech/api/status\n诊断结论: 直连更快且正常，建议绕过代理 [direct_faster]",
  },
  proxy_only: {
    checkedAt: "2026-12-23T08:01:00Z",
    targetUrl: "https://tako.shiroha.tech/api/status",
    currentMode: "direct",
    activeRoute: "direct",
    systemProxy: {
      enabled: true,
      httpProxy: "http://127.0.0.1:7890",
      httpsProxy: "http://127.0.0.1:7890",
      socksProxy: null,
      pacUrl: null,
      bypassList: [],
      envProxies: [],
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
      ok: false,
      httpStatus: null,
      dnsMs: 18,
      tcpMs: null,
      ttfbMs: null,
      totalMs: 4002,
      errorCategory: "timeout",
      errorDetail: "直连请求超时（可能是运营商链路抖动或代理 TUN 虚拟网卡接管）",
      proxyEndpoint: null,
    },
    systemProxyProbe: {
      route: "system",
      configured: true,
      ok: true,
      httpStatus: 200,
      dnsMs: null,
      tcpMs: 1,
      ttfbMs: 165,
      totalMs: 188,
      errorCategory: "ok",
      errorDetail: null,
      proxyEndpoint: "http://127.0.0.1:7890",
    },
    verdict: {
      code: "proxy_only",
      severity: "warning",
      headline: "直连失败，当前系统代理通路正常",
      detail:
        "直连 Tako 失败（连接超时），经当前系统代理连通正常（188 ms）。建议保持走系统代理，或启用「智能择优」在直连受阻时自动回退代理。",
      recommendedMode: "system",
      bypassRuleDomain: null,
      actions: [
        {
          id: "switch-system",
          label: "切回跟随系统代理",
          kind: "set_proxy_mode",
          primary: true,
          targetMode: "system",
          copyText: null,
        },
        {
          id: "switch-auto",
          label: "启用智能择优（自动回退）",
          kind: "set_proxy_mode",
          primary: false,
          targetMode: "auto",
          copyText: null,
        },
      ],
    },
    sanitizedSummary:
      "Tako Switch 网络诊断摘要（已脱敏）\n连接模式: direct | 当前通路: direct | 目标: https://tako.shiroha.tech/api/status\n诊断结论: 直连失败，当前系统代理通路正常 [proxy_only]",
  },
  dead_proxy_port: {
    checkedAt: "2026-12-23T08:02:00Z",
    targetUrl: "https://tako.shiroha.tech/api/status",
    currentMode: "system",
    activeRoute: "system",
    systemProxy: {
      enabled: true,
      httpProxy: "http://127.0.0.1:7897",
      httpsProxy: "http://127.0.0.1:7897",
      socksProxy: null,
      pacUrl: null,
      bypassList: [],
      envProxies: [
        { name: "ALL_PROXY", value: "socks5://127.0.0.1:7897", source: "user_env" },
      ],
      effectiveProxyUrl: "http://127.0.0.1:7897",
      effectiveProxySource: "os_https",
      targetBypassedByRule: false,
      proxyHostPort: "127.0.0.1:7897",
      portReachable: false,
      portCheckMs: null,
      isDeadPort: true,
    },
    direct: {
      route: "direct",
      configured: true,
      ok: true,
      httpStatus: 200,
      dnsMs: 10,
      tcpMs: 22,
      ttfbMs: 74,
      totalMs: 88,
      errorCategory: "ok",
      errorDetail: null,
      proxyEndpoint: null,
    },
    systemProxyProbe: {
      route: "system",
      configured: true,
      ok: false,
      httpStatus: null,
      dnsMs: null,
      tcpMs: null,
      ttfbMs: null,
      totalMs: 0,
      errorCategory: "dead_proxy_port",
      errorDetail: "代理端口 127.0.0.1:7897 未监听（连接被拒绝或无响应）",
      proxyEndpoint: "http://127.0.0.1:7897",
    },
    verdict: {
      code: "dead_proxy_port",
      severity: "error",
      headline: "检测到残留系统代理端口未监听",
      detail:
        "检测到残留系统代理端口（127.0.0.1:7897）未监听，请清理系统代理或重启代理软件。当前直连 Tako 正常（88 ms），可一键切换连接模式立即恢复。",
      recommendedMode: "auto",
      bypassRuleDomain: "*.shiroha.tech",
      actions: [
        {
          id: "switch-auto",
          label: "切换为智能择优（推荐）",
          kind: "set_proxy_mode",
          primary: true,
          targetMode: "auto",
          copyText: null,
        },
        {
          id: "switch-direct",
          label: "强制直连（绕过代理）",
          kind: "set_proxy_mode",
          primary: false,
          targetMode: "direct",
          copyText: null,
        },
      ],
    },
    sanitizedSummary:
      "Tako Switch 网络诊断摘要（已脱敏）\n系统代理: 异常（端口未监听: 127.0.0.1:7897）\n诊断结论: 检测到残留系统代理端口未监听 [dead_proxy_port]",
  },
  direct_slow_possible_tun: {
    checkedAt: "2026-12-23T08:03:00Z",
    targetUrl: "https://tako.shiroha.tech/api/status",
    currentMode: "auto",
    activeRoute: "direct",
    systemProxy: {
      enabled: false,
      httpProxy: null,
      httpsProxy: null,
      socksProxy: null,
      pacUrl: null,
      bypassList: [],
      envProxies: [],
      effectiveProxyUrl: null,
      effectiveProxySource: "none",
      targetBypassedByRule: false,
      proxyHostPort: null,
      portReachable: null,
      portCheckMs: null,
      isDeadPort: false,
    },
    direct: {
      route: "direct",
      configured: true,
      ok: true,
      httpStatus: 200,
      dnsMs: 15,
      tcpMs: 35,
      ttfbMs: 3100,
      totalMs: 3250,
      errorCategory: "ok",
      errorDetail: null,
      proxyEndpoint: null,
    },
    systemProxyProbe: {
      route: "system",
      configured: false,
      ok: false,
      httpStatus: null,
      dnsMs: null,
      tcpMs: null,
      ttfbMs: null,
      totalMs: null,
      errorCategory: "no_proxy_configured",
      errorDetail: "当前未检测到开启的系统代理或代理环境变量",
      proxyEndpoint: null,
    },
    verdict: {
      code: "direct_slow_possible_tun",
      severity: "warning",
      headline: "直连偏慢，可能被 TUN 虚拟网卡代理接管",
      detail:
        "当前未开启系统 HTTP 代理，但直连 Tako 耗时达 3250 ms。若正在使用 Clash / FlClash / 加速器 TUN 模式（虚拟网卡会接管所有直连流量），请将 *.shiroha.tech 加入代理软件的直连/绕过规则。",
      recommendedMode: "auto",
      bypassRuleDomain: "*.shiroha.tech",
      actions: [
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
      "Tako Switch 网络诊断摘要（已脱敏）\n诊断结论: 直连偏慢，可能被 TUN 虚拟网卡代理接管 [direct_slow_possible_tun]",
  },
};

const fixture = `
  import { useState } from 'react';
  import { createRoot } from 'react-dom/client';
  import './index.css';
  import { NetworkDiagnosticsCard } from './components/NetworkDiagnosticsCard';
  import { NetworkDiagnosticsModal } from './components/NetworkDiagnosticsModal';
  import {
    resolveEffectiveProxyMode,
    buildModePatch,
    formatLatencyMs,
    formatStageTimings,
  } from './lib/network-diagnostics';

  window.__helperChecks = {
    compatFalse: resolveEffectiveProxyMode({ bypassSystemProxy: false }),
    compatTrue: resolveEffectiveProxyMode({ bypassSystemProxy: true }),
    compatEmpty: resolveEffectiveProxyMode({}),
    explicitAuto: resolveEffectiveProxyMode({ proxyMode: "auto", bypassSystemProxy: false }),
    patchAuto: buildModePatch("auto"),
    patchDirect: buildModePatch("direct"),
    patchSystem: buildModePatch("system"),
    fmtMs: formatLatencyMs(95),
    fmtSec: formatLatencyMs(2450),
    fmtStages: formatStageTimings({
      route: "direct",
      configured: true,
      ok: true,
      dnsMs: 12,
      tcpMs: 25,
      ttfbMs: 80,
      errorCategory: "ok",
    }),
  };

  function Fixture() {
    const scenario = window.__scenario;
    const [proxyMode, setProxyMode] = useState(window.__initialProxyMode);
    const [bypass, setBypass] = useState(window.__initialBypass);
    const [modalOpen, setModalOpen] = useState(Boolean(window.__openModal));
    if (!window.__saves) window.__saves = [];

    const runDiag = async () => scenario;
    const loadRuntime = async () => ({
      proxyMode: proxyMode ?? (bypass === false ? "system" : "direct"),
      activeRoute: proxyMode === "direct" ? "direct" : proxyMode === "system" ? "system" : "direct",
      autoDecided: proxyMode === "auto",
      lastDirectMs: scenario.direct.totalMs,
      lastSystemMs: scenario.systemProxyProbe.totalMs,
      systemProxyEnabled: scenario.systemProxy.enabled,
      proxyHostPort: scenario.systemProxy.proxyHostPort,
      isDeadPort: scenario.systemProxy.isDeadPort,
    });
    const savePatch = async (patch) => {
      window.__saves.push(patch);
      if (patch.proxyMode) setProxyMode(patch.proxyMode);
      if (typeof patch.bypassSystemProxy === "boolean") setBypass(patch.bypassSystemProxy);
    };

    return (
      <main style={{ padding: 16, height: '100vh', overflow: 'auto', background: 'var(--bg-canvas)' }}>
        {!window.__openModal && (
          <NetworkDiagnosticsCard
            proxyMode={proxyMode}
            bypassSystemProxy={bypass}
            savingSettings={false}
            onRunDiagnostics={runDiag}
            onLoadRuntimeStatus={loadRuntime}
            onSavePatch={savePatch}
          />
        )}
        <NetworkDiagnosticsModal
          open={modalOpen}
          onClose={() => setModalOpen(false)}
          proxyMode={proxyMode}
          bypassSystemProxy={bypass}
          savingSettings={false}
          onRunDiagnostics={runDiag}
          onLoadRuntimeStatus={loadRuntime}
          onSavePatch={savePatch}
        />
      </main>
    );
  }
  createRoot(document.getElementById('root')).render(<Fixture />);
`;

const server = await createServer({
  server: { port: 0, strictPort: false, hmr: false },
  plugins: [
    {
      name: "network-diagnostics-fixture",
      enforce: "pre",
      load(id) {
        if (id.endsWith("/src/main.tsx")) return fixture;
      },
    },
  ],
});

let browser;
try {
  await server.listen();
  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  for (const [width, height] of [
    [820, 650],
    [720, 560],
  ]) {
    for (const theme of ["light", "dark"]) {
      for (const [scenarioName, scenario] of Object.entries(SCENARIOS)) {
        const page = await browser.newPage({
          viewport: { width, height },
          colorScheme: theme,
        });
        page.setDefaultTimeout(6500);
        const errors = [];
        page.on("pageerror", (error) => errors.push(error.message));

        await page.addInitScript(
          ({ sc, initMode, initBypass }) => {
            window.__scenario = sc;
            window.__initialProxyMode = initMode;
            window.__initialBypass = initBypass;
            window.__openModal = false;
            window.__copiedTexts = [];
            Object.defineProperty(navigator, "clipboard", {
              configurable: true,
              value: {
                writeText: async (text) => {
                  window.__copiedTexts.push(text);
                },
              },
            });
          },
          {
            sc: scenario,
            initMode: scenario.currentMode,
            initBypass: scenario.currentMode !== "system",
          },
        );

        await page.goto(server.resolvedUrls.local[0]);
        await page.evaluate((value) => {
          document.documentElement.dataset.theme = value;
        }, theme);

        if (width === 820 && theme === "light" && scenarioName === "direct_faster") {
          const checks = await page.evaluate(() => window.__helperChecks);
          assert.equal(checks.compatFalse, "system");
          assert.equal(checks.compatTrue, "direct");
          assert.equal(checks.compatEmpty, "auto");
          assert.equal(checks.explicitAuto, "auto");
          assert.deepEqual(checks.patchAuto, { proxyMode: "auto", bypassSystemProxy: true });
          assert.deepEqual(checks.patchDirect, { proxyMode: "direct", bypassSystemProxy: true });
          assert.deepEqual(checks.patchSystem, { proxyMode: "system", bypassSystemProxy: false });
          assert.equal(checks.fmtMs, "95 ms");
          assert.equal(checks.fmtSec, "2.45 s");
          assert.equal(checks.fmtStages, "DNS 12ms · TCP 25ms · 首字节 80ms");
        }

        // Scope note must always be visible.
        const scopeText = await page.getByTestId("network-diag-scope-note").innerText();
        assert.ok(
          scopeText.includes("127.0.0.1:18419") && scopeText.includes("*.shiroha.tech"),
          "scope note must clarify local gateway vs browser/external CLI bypass rule",
        );

        await page.getByTestId("network-diag-run-btn").click();
        await page.getByTestId("network-diag-report").waitFor({ state: "visible" });

        if (width === 820) {
          await page.screenshot({
            path: path.join(outputDir, `${scenarioName}-${theme}-820x650.png`),
            fullPage: false,
          });
        }

        const verdictText = await page.getByTestId("network-diag-verdict").innerText();
        assert.ok(verdictText.includes(scenario.verdict.headline));

        if (scenarioName === "direct_faster") {
          // Starts in system mode -> pill & proxy card must show active route = system BEFORE switch.
          assert.ok(
            (await page.getByTestId("network-diag-active-route-pill").innerText()).includes(
              "当前走系统代理",
            ),
            "before switching from system -> auto, pill must reflect system route",
          );
          await page.getByTestId("network-diag-proxy-card-active-badge").waitFor({ state: "visible" });

          await page.getByTestId("network-diag-action-copy-bypass-rule").click();
          await page.getByTestId("network-diag-action-switch-auto").click();

          // Immediately after switching system -> auto, displayed active route MUST flip to direct!
          assert.ok(
            (await page.getByTestId("network-diag-active-route-pill").innerText()).includes(
              "当前走直连",
            ),
            "switching system -> auto must immediately update active route badge to direct",
          );
          await page.getByTestId("network-diag-direct-card-active-badge").waitFor({ state: "visible" });

          const saves = await page.evaluate(() => window.__saves);
          assert.deepEqual(saves[saves.length - 1], {
            proxyMode: "auto",
            bypassSystemProxy: true,
          });
          const copied = await page.evaluate(() => window.__copiedTexts);
          assert.ok(copied.includes("*.shiroha.tech"));
        } else if (scenarioName === "proxy_only") {
          await page.getByTestId("network-diag-action-switch-system").click();
          const saves = await page.evaluate(() => window.__saves);
          assert.deepEqual(saves[saves.length - 1], {
            proxyMode: "system",
            bypassSystemProxy: false,
          });
        } else if (scenarioName === "dead_proxy_port") {
          assert.ok(verdictText.includes("请清理系统代理或重启代理软件"));
          await page.getByTestId("network-diag-action-switch-auto").click();
          assert.ok(
            (await page.getByTestId("network-diag-active-route-pill").innerText()).includes(
              "当前走直连",
            ),
            "switching dead-port system -> auto must immediately update badge to direct",
          );
        } else if (scenarioName === "direct_slow_possible_tun") {
          assert.ok(verdictText.includes("TUN"));
          await page.getByTestId("network-diag-action-copy-bypass-rule").click();
          const copied = await page.evaluate(() => window.__copiedTexts);
          assert.ok(copied.includes("*.shiroha.tech"));
        }

        await page.getByTestId("network-diag-copy-summary").click();
        const copiedAfterSummary = await page.evaluate(() => window.__copiedTexts);
        const lastCopied = copiedAfterSummary[copiedAfterSummary.length - 1] ?? "";
        assert.ok(lastCopied.includes("已脱敏"));
        assert.ok(!lastCopied.includes("cr_"));

        await page.evaluate(
          () =>
            new Promise((resolve) =>
              requestAnimationFrame(() => requestAnimationFrame(resolve)),
            ),
        );
        const overflow = await page.evaluate(() => {
          const card = document.querySelector('[data-testid="network-diagnostics-card"]');
          if (!card) return ["missing card"];
          const offenders = [];
          if (card.scrollWidth > card.clientWidth + 1) {
            offenders.push(`card:${card.scrollWidth}>${card.clientWidth}`);
          }
          if (document.documentElement.scrollWidth > window.innerWidth + 1) {
            offenders.push(
              `doc:${document.documentElement.scrollWidth}>${window.innerWidth}`,
            );
          }
          return offenders;
        });
        assert.deepEqual(overflow, [], `${theme} ${width} ${scenarioName}: overflow ${overflow.join(", ")}`);
        assert.deepEqual(errors, [], `${theme} ${width} ${scenarioName}: page errors ${errors.join(", ")}`);
        await page.close();
      }

      // Also verify NetworkDiagnosticsModal auto-runs on open and closes cleanly at 820x650 & 720x560.
      const modalPage = await browser.newPage({
        viewport: { width, height },
        colorScheme: theme,
      });
      modalPage.setDefaultTimeout(6500);
      const modalErrors = [];
      modalPage.on("pageerror", (error) => modalErrors.push(error.message));
      await modalPage.addInitScript((sc) => {
        window.__scenario = sc;
        window.__initialProxyMode = "system";
        window.__initialBypass = false;
        window.__openModal = true;
        window.__copiedTexts = [];
      }, SCENARIOS.direct_faster);
      await modalPage.goto(server.resolvedUrls.local[0]);
      await modalPage.evaluate((value) => {
        document.documentElement.dataset.theme = value;
      }, theme);
      await modalPage.getByTestId("network-diag-modal").waitFor({ state: "visible" });
      await modalPage.getByTestId("network-diag-report").waitFor({ state: "visible" });
      if (width === 820) {
        await modalPage.screenshot({
          path: path.join(outputDir, `modal-${theme}-820x650.png`),
          fullPage: false,
        });
      }
      await modalPage.getByTestId("network-diag-modal-close").click();
      await modalPage.getByTestId("network-diag-modal").waitFor({ state: "detached" });
      assert.deepEqual(modalErrors, [], `modal ${theme} ${width}: errors ${modalErrors.join(", ")}`);
      await modalPage.close();
    }
  }
  console.log("network diagnostics & modal UI regression (820x650 + 720x560, light + dark): PASS");
} finally {
  await browser?.close();
  await server.close();
}
