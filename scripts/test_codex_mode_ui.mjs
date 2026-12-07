// Focused Codex desktop mode-entry UI regression & screenshot harness.
// Reuses the shared dual-modes IPC mock; covers the overview card segmented
// control, the client settings mode picker, the advanced full-managed entry
// and the post-switch guidance, in light/dark and for legacy full-managed
// users. Screenshots go to CODEX_UI_OUTDIR (default /tmp/codex-mode-ui).
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import {
  installDualModesMock,
  loadChromium,
  launchBrowser,
} from "./lib/dual-modes-mock.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const outputDir = process.env.CODEX_UI_OUTDIR ?? "/tmp/codex-mode-ui";
await mkdir(outputDir, { recursive: true });

const server = await createServer({
  root,
  server: { host: "127.0.0.1", port: 0, strictPort: false },
});

let browser;
const failures = [];
try {
  await server.listen();
  const address = server.httpServer.address();
  const port = typeof address === "object" && address ? address.port : 1420;
  const url = `http://127.0.0.1:${port}/`;

  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  async function openPage(mockConfig, viewport = { width: 920, height: 740 }) {
    const context = await browser.newContext({ viewport, deviceScaleFactor: 2 });
    const page = await context.newPage();
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    await page.addInitScript(installDualModesMock, mockConfig);
    await page.goto(url, { waitUntil: "networkidle" });
    return { context, page, pageErrors };
  }

  async function shot(page, name) {
    await page.screenshot({ path: path.join(outputDir, `${name}.png`) });
    console.log(`shot: ${name}.png`);
  }

  async function checkOverflow(page, name) {
    const overflow = await page.evaluate(() => {
      const bad = [];
      const isHiddenTooltip = (el) =>
        el.classList.contains("invisible") ||
        (el.classList.contains("opacity-0") && getComputedStyle(el).position === "absolute");
      document.querySelectorAll("span, p, div, button").forEach((el) => {
        if (el.scrollWidth - el.clientWidth > 4 && el.clientWidth > 0) {
          // Hover tooltips are absolutely positioned, invisible until hover and
          // intentionally wider than their trigger: skip them and any ancestor
          // whose overflow they inflate.
          if (isHiddenTooltip(el)) return;
          let onlyTooltipOverflow = false;
          el.querySelectorAll(".invisible, .opacity-0").forEach((tip) => {
            if (isHiddenTooltip(tip)) onlyTooltipOverflow = true;
          });
          if (onlyTooltipOverflow) return;
          const txt = (el.textContent ?? "").trim().slice(0, 60);
          if (txt && !el.closest('[data-testid="mcp-inline-theater"]')) {
            bad.push(txt);
          }
        }
      });
      return bad.slice(0, 5);
    });
    if (overflow.length) {
      failures.push(`${name}: possible horizontal text overflow: ${overflow.join(" | ")}`);
    }
  }

  async function openCodexSettings(page) {
    await page.getByTestId("open-client-settings-codex").click();
    await page.getByText("连接与模型").waitFor({ state: "visible" });
    await page.waitForTimeout(400);
  }

  // 1. Overview desktop cards — fusion active, official login detected (light)
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "developer",
      theme: "light",
      initialCodexMode: "fusion",
    });
    await page.getByTestId("open-client-settings-codex").waitFor({ state: "visible" });
    await page.waitForTimeout(500);
    await shot(page, "01-overview-codex-fusion-light");
    await checkOverflow(page, "01-overview-codex-fusion-light");
    assert.deepEqual(pageErrors, [], "overview page errors");

    // 2. Codex settings page — mode picker + guidance (fusion active)
    await openCodexSettings(page);
    await shot(page, "02-settings-codex-fusion-light");
    await checkOverflow(page, "02-settings-codex-fusion-light");
    assert.deepEqual(pageErrors, [], "settings page errors");
    await context.close();
  }

  // 3. Codex settings — legacy full-managed user (light)
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "developer",
      theme: "light",
      initialCodexMode: "tako",
    });
    await page.getByTestId("open-client-settings-codex").waitFor({ state: "visible" });
    await page.waitForTimeout(500);
    await shot(page, "03-overview-codex-legacy-fullmanaged-light");
    await openCodexSettings(page);
    await shot(page, "04-settings-codex-legacy-fullmanaged-light");
    await checkOverflow(page, "04-settings-codex-legacy-fullmanaged-light");
    assert.deepEqual(pageErrors, [], "legacy settings page errors");
    await context.close();
  }

  // 4. Codex settings — no official login detected (light)
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "developer",
      theme: "light",
      initialCodexMode: "fusion",
      codexOfficialActive: false,
      codexProbeLiveKind: "missing_or_empty",
    });
    await page.getByTestId("open-client-settings-codex").waitFor({ state: "visible" });
    await openCodexSettings(page);
    await page.waitForTimeout(300);
    await shot(page, "05-settings-codex-no-official-login-light");
    await checkOverflow(page, "05-settings-codex-no-official-login-light");
    assert.deepEqual(pageErrors, [], "no-login settings page errors");
    await context.close();
  }

  // 5. Dark theme overview + settings (fusion)
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "developer",
      theme: "dark",
      initialCodexMode: "fusion",
    });
    await page.getByTestId("open-client-settings-codex").waitFor({ state: "visible" });
    await page.waitForTimeout(500);
    await shot(page, "06-overview-codex-fusion-dark");
    await openCodexSettings(page);
    await shot(page, "07-settings-codex-fusion-dark");
    await checkOverflow(page, "07-settings-codex-fusion-dark");
    assert.deepEqual(pageErrors, [], "dark settings page errors");
    await context.close();
  }

  // 6. Compact comfortable density — settings (fusion, no truncation at wider text)
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "developer",
      theme: "light",
      density: "comfortable",
      initialCodexMode: "fusion",
    });
    await page.getByTestId("open-client-settings-codex").waitFor({ state: "visible" });
    await openCodexSettings(page);
    await shot(page, "08-settings-codex-comfortable-light");
    await checkOverflow(page, "08-settings-codex-comfortable-light");
    assert.deepEqual(pageErrors, [], "comfortable settings page errors");
    await context.close();
  }
} finally {
  if (browser) await browser.close();
  await server.close();
}

if (failures.length) {
  console.error("UI check failures:");
  for (const f of failures) console.error(` - ${f}`);
  process.exit(1);
}
console.log(`codex-mode-ui regression OK — screenshots in ${outputDir}`);
