import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const outputDir = path.join(root, "src-tauri", "target", "claude-permission-ui");
await mkdir(outputDir, { recursive: true });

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

const fixture = `
  import { useState } from 'react';
  import { createRoot } from 'react-dom/client';
  import './index.css';
  import { ClientSettingsPanel } from './components/ClientSettingsPanel';

  function makeApp() {
    return {
      id: "claude",
      name: "Claude Desktop",
      mode: "tako",
      mcpEnabled: true,
      hasBackup: true,
      running: true,
      install: { installed: true, version: "1.0.0", installPath: null, installKind: null },
      diagnostic: { ok: true, issues: [], notes: [] },
      chineseConfigured: false,
      uiPatch: { status: "unpatched", updateAvailable: false, note: null },
    };
  }

  function makeDashboard(permissionMode) {
    return {
      account: { loggedIn: true },
      state: {
        baseUrl: "https://example.com",
        manifestUrl: "https://example.com/manifest.json",
        fallbackManifestUrl: "https://example.com/manifest.json",
        mcp: {},
        claudeWorkspaceMode: "agent_only",
        claudePermissionMode: permissionMode,
      },
      apps: [],
      cachedManifest: null,
      localGatewayHealthy: true,
      localGatewayUrl: "http://127.0.0.1:18419",
      appVersion: "0.0.0-test",
      os: "macos",
    };
  }

  function Fixture() {
    const [mode, setMode] = useState(window.initialPermissionMode);
    if (!window.saves) window.saves = [];
    return <main style={{ padding: 12, height: '100vh', overflow: 'auto' }}>
      <ClientSettingsPanel
        app={makeApp()}
        dashboard={makeDashboard(mode)}
        isBusy={false}
        cancelling={false}
        needsRestart={false}
        savingInlineSetting={false}
        onSetMode={() => {}}
        onLaunchApp={() => {}}
        onRestartApp={() => {}}
        onCloseApp={() => {}}
        onInstallOrUpgrade={() => {}}
        onCancelInstall={() => {}}
        onRediagnose={() => {}}
        onPatchAppUi={() => {}}
        onRestoreAppUi={() => {}}
        onOpenModelPicker={() => {}}
        onSaveInlineSettings={async (patch) => {
          window.saves.push(patch);
          if (patch.claudePermissionMode) setMode(patch.claudePermissionMode);
        }}
      />
    </main>;
  }
  createRoot(document.getElementById('root')).render(<Fixture />);
`;

const server = await createServer({
  server: { port: 0, strictPort: false, hmr: false },
  plugins: [{
    name: "claude-permission-fixture",
    enforce: "pre",
    load(id) { if (id.endsWith("/src/main.tsx")) return fixture; },
  }],
});

const EXPECTED_OPTIONS = [
  ["bypassPermissions", "跳过全部确认（默认）"],
  ["acceptEdits", "自动放行编辑"],
  ["default", "逐项确认（官方默认）"],
  ["plan", "计划模式（先审后做）"],
  ["follow_local", "跟随本地配置"],
];

let browser;
try {
  await server.listen();
  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);
  for (const [width, height] of [[820, 650], [720, 560]]) {
    for (const theme of ["light", "dark"]) {
      for (const initialMode of ["bypassPermissions", "acceptEdits", "follow_local"]) {
        const page = await browser.newPage({ viewport: { width, height }, colorScheme: theme });
        page.setDefaultTimeout(6500);
        const errors = [];
        page.on("pageerror", (error) => errors.push(error.message));
        await page.addInitScript((mode) => { window.initialPermissionMode = mode; }, initialMode);
        await page.goto(server.resolvedUrls.local[0]);
        await page.evaluate((value) => { document.documentElement.dataset.theme = value; }, theme);

        const select = page.getByTestId("claude-permission-mode-select");
        await select.waitFor({ state: "visible" });

        // Selected value mirrors the injected state.
        assert.equal(await select.inputValue(), initialMode,
          `${theme} ${width} ${initialMode}: select must reflect state value`);

        // All five official modes plus follow_local are offered in stable order.
        const options = await select.locator("option").evaluateAll((nodes) =>
          nodes.map((n) => [n.value, n.textContent]));
        assert.deepEqual(options, EXPECTED_OPTIONS,
          `${theme} ${width}: permission mode options mismatch`);

        // follow_local copy explains local-settings preservation instead of hard enforcement.
        const bodyText = await page.evaluate(() => document.body.innerText);
        if (initialMode === "follow_local") {
          assert.ok(bodyText.includes("跟随本地配置"),
            `${theme} ${width}: follow_local must surface the follow-local explanation`);
        }

        // Selecting bypassPermissions surfaces the safety warning copy.
        await select.selectOption("bypassPermissions");
        const warnText = await page.evaluate(() => document.body.innerText);
        assert.ok(warnText.includes("仅在你信任的工作目录"),
          `${theme} ${width}: bypassPermissions must surface the safety warning`);

        // Changing the select emits exactly the claudePermissionMode patch.
        await select.selectOption("plan");
        const saves = await page.evaluate(() => window.saves);
        assert.equal(saves.length, 2, `${theme} ${width}: expected exactly two saves`);
        assert.deepEqual(saves[1], { claudePermissionMode: "plan" },
          `${theme} ${width}: patch payload mismatch`);
        assert.equal(await select.inputValue(), "plan",
          `${theme} ${width}: select must follow the updated state`);

        // No horizontal overflow in the settings surface.
        await page.evaluate(() => new Promise((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(resolve))));
        const overflow = await page.evaluate(() => {
          const rows = [...document.querySelectorAll(".tako-setting-row")];
          return rows
            .filter((node) => node.scrollWidth > node.clientWidth + 1)
            .map((node) => node.className);
        });
        assert.deepEqual(overflow, [], `${theme} ${width} ${initialMode}: overflow ${overflow.join(", ")}`);

        assert.deepEqual(errors, [], `${theme} ${width}: page errors ${errors.join(", ")}`);
        await page.close();
      }
    }
  }
  console.log("claude permission mode UI regression: PASS");
} finally {
  await browser?.close();
  await server.close();
}
