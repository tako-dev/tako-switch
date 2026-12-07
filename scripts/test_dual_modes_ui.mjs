import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const outputDir = "/tmp/tako-growth-verify/dual-modes-ui";
await mkdir(outputDir, { recursive: true });

import { installDualModesMock, loadChromium, launchBrowser } from "./lib/dual-modes-mock.mjs";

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

  async function openPage(mockConfig, viewport = { width: 920, height: 740 }) {
    const context = await browser.newContext({
      viewport,
      deviceScaleFactor: 2,
    });
    const page = await context.newPage();
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    await page.addInitScript(installDualModesMock, mockConfig);
    await page.goto(url, { waitUntil: "networkidle" });
    return { context, page, pageErrors };
  }

  // 1. First-run Mode Onboarding Modal (Light & Dark)
  {
    const { context, page, pageErrors } = await openPage({
      uiModeSelected: false,
      uiMode: "developer",
      theme: "light",
    });
    const modal = page.getByTestId("mode-onboarding-modal");
    await modal.waitFor({ state: "visible" });
    assert.ok(
      await page.getByText(/本机已检测到 TraeX CLI.*Trae CN IDE/).isVisible(),
      "Onboarding modal should surface detected TraeX CLI and Trae CN IDE",
    );
    await page.screenshot({ path: path.join(outputDir, "01-onboarding-light.png") });

    // Pick Simple Mode from modal
    await page.getByTestId("onboard-pick-simple").click();
    await modal.waitFor({ state: "hidden" });
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });

    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      calls.some(
        (c) =>
          c.command === "save_settings" &&
          c.args?.input?.uiMode === "simple" &&
          c.args?.input?.uiModeSelected === true,
      ),
      "Choosing Simple Mode should persist uiMode=simple and uiModeSelected=true",
    );
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 2. Onboarding Modal (Dark)
  {
    const { context, page, pageErrors } = await openPage({
      uiModeSelected: false,
      uiMode: "developer",
      theme: "dark",
    });
    await page.getByTestId("mode-onboarding-modal").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "02-onboarding-dark.png") });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 3. Simple Mode (Light + WorkBuddy + auto-configure launches + guide modal)
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "simple",
      uiModeSelected: true,
      theme: "light",
      workbuddyInstalled: true,
      dshTakoInstalled: true,
      initialAgyMode: "official",
      initialWorkBuddyMode: "official",
      initialCodexMode: "official",
    });
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-overview-panel").getAttribute("data-layout"),
      "list",
      "Simple Mode should render Developer-inspired vertical client list layout",
    );
    await page.getByTestId("simple-client-list").waitFor({ state: "visible" });
    await page.getByTestId("simple-hero-gemini").waitFor({ state: "visible" });
    await page.getByTestId("simple-workbuddy-bar").waitFor({ state: "visible" });
    await page.getByTestId("simple-client-card-dsh-tako").waitFor({ state: "visible" });
    await page.getByTestId("simple-client-card-dsh-tako").getByText("DeepSeek", { exact: true }).waitFor({ state: "visible" });
    await page.getByTestId("simple-secondary-claude").waitFor({ state: "visible" });
    await page.getByTestId("simple-tertiary-gpt").waitFor({ state: "visible" });
    await page.getByTestId("simple-mcp-card").waitFor({ state: "visible" });
    await page.getByTestId("simple-mcp-toggle").waitFor({ state: "visible" });
    await page.getByTestId("simple-open-mcp-btn").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("simple-bottom-row").count(), 0, "Simple Mode should not clutter with Chinese/WebPage utility cards");
    assert.equal(await page.getByTestId("overview-webpage-card").count(), 0, "Simple Mode should not render WebPage card");
    assert.equal(await page.getByTestId("ext-hub-home-section").count(), 0, "Simple Mode should not render Extensions Hub card");
    await page.getByTestId("simple-growth-strip").waitFor({ state: "visible" });
    const growthStripText = await page.getByTestId("simple-growth-strip").innerText();
    assert.ok(growthStripText.includes("永久返利") && growthStripText.includes("5%"), `Simple growth strip should mention 5% permanent rebate, got: ${growthStripText}`);
    assert.ok(!growthStripText.includes("本月返利"), `Simple growth strip should omit 本月返利, got: ${growthStripText}`);
    assert.ok(growthStripText.includes("查看详情") && !growthStripText.includes("查看海报"), `Simple growth strip should use 查看详情 instead of 查看海报, got: ${growthStripText}`);
    await page.screenshot({ path: path.join(outputDir, "03-simple-light-wb.png") });

    // Open model guide modal & assert backdrop spans full viewport (no transform trap!)
    await page.getByTestId("simple-open-guide").click();
    await page.getByText("怎么选 · 费用说明").waitFor({ state: "visible" });
    await page.waitForTimeout(260);
    const guideBackdropRect = await page.evaluate(() => {
      const el = document.querySelector('[data-testid="simple-guide-modal"]');
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return {
        top: Math.round(r.top),
        left: Math.round(r.left),
        width: Math.round(r.width),
        height: Math.round(r.height),
        vw: window.innerWidth,
        vh: window.innerHeight,
      };
    });
    assert.ok(guideBackdropRect, "simple-guide-modal backdrop must exist");
    assert.equal(guideBackdropRect.top, 0, "guide modal backdrop must start at viewport top=0");
    assert.equal(guideBackdropRect.width, guideBackdropRect.vw, "guide modal backdrop must cover full viewport width");
    assert.equal(guideBackdropRect.height, guideBackdropRect.vh, "guide modal backdrop must cover full viewport height");
    await page.screenshot({ path: path.join(outputDir, "04-simple-guide-modal.png") });
    await page.keyboard.press("Escape");

    // Assert topbar mode switcher sits on the left beside Tako Switch and does NOT shift horizontally when toggling Simple <-> Developer
    const topbarPos = await page.evaluate(() => {
      const header = document.querySelector("header")?.getBoundingClientRect();
      const brand = document.querySelector('[data-testid="topbar-brand-title"]')?.getBoundingClientRect();
      const mode = document.querySelector('[data-testid="topbar-mode-switcher"]')?.getBoundingClientRect();
      const recharge = document.querySelector('[data-testid="topbar-recharge"]')?.getBoundingClientRect();
      return header && brand && mode && recharge
        ? {
            brandLeft: Math.round(brand.left),
            modeX: Math.round(mode.x),
            gapFromBrand: Math.round(mode.left - brand.right),
            centerGap: Math.round(recharge.left - mode.right),
            rightEdgeRatio: mode.right / header.width,
          }
        : null;
    });
    assert.ok(
      topbarPos &&
        topbarPos.brandLeft <= 64 &&
        topbarPos.gapFromBrand >= 4 &&
        topbarPos.centerGap >= 40 &&
        topbarPos.rightEdgeRatio < 0.5,
      `topbar-mode-switcher must sit flush-left beside Tako Switch while Recharge+ stay right-aligned, got ${JSON.stringify(topbarPos)}`,
    );
    const switcherSimpleX = topbarPos.modeX;
    await page.getByTestId("topbar-mode-developer").click();
    await page.waitForTimeout(100);
    const switcherDevX = await page.evaluate(() => {
      const r = document.querySelector('[data-testid="topbar-mode-switcher"]')?.getBoundingClientRect();
      return r ? Math.round(r.x) : -1;
    });
    assert.equal(
      switcherSimpleX,
      switcherDevX,
      `topbar-mode-switcher must NOT shift horizontally between Simple (${switcherSimpleX}) and Developer (${switcherDevX})`,
    );
    await page.getByTestId("topbar-mode-simple").click();
    await page.waitForTimeout(100);

    // Launch Gemini (official -> auto switches to tako -> launches antigravity)
    await page.getByTestId("simple-launch-gemini").click();
    await page.getByTestId("simple-close-antigravity").waitFor({ state: "visible" });

    // Close running Antigravity directly from Simple Mode
    await page.getByTestId("simple-close-antigravity").click();
    await page.getByTestId("simple-launch-gemini").waitFor({ state: "visible" });

    // Launch WorkBuddy (official -> auto switches to tako -> launches workbuddy)
    await page.getByTestId("simple-workbuddy-bar").getByRole("button").click();
    await page.waitForTimeout(120);

    // Launch GPT via Codex (official -> auto switches to fusion -> launches codex)
    await page.getByTestId("simple-launch-gpt").click();
    await page.waitForTimeout(120);

    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      calls.some((c) => c.command === "set_app_mode" && c.args.appId === "antigravity" && c.args.mode === "tako"),
      "Simple Gemini launch should auto-switch Antigravity to tako mode",
    );
    assert.ok(
      calls.some((c) => c.command === "launch_app" && c.args.appId === "antigravity"),
      "Simple Gemini launch should invoke launch_app(antigravity)",
    );
    assert.ok(
      calls.some((c) => c.command === "close_app" && c.args.appId === "antigravity"),
      "Simple Mode close button should invoke close_app(antigravity)",
    );
    assert.ok(
      calls.some((c) => c.command === "set_app_mode" && c.args.appId === "workbuddy" && c.args.mode === "tako"),
      "Simple WorkBuddy click should auto-switch WorkBuddy to tako mode",
    );
    assert.ok(
      calls.some((c) => c.command === "launch_app" && c.args.appId === "workbuddy"),
      "Simple WorkBuddy click should invoke launch_app(workbuddy)",
    );
    assert.ok(
      calls.some((c) => c.command === "set_app_mode" && c.args.appId === "codex" && c.args.mode === "fusion"),
      "Simple GPT click should auto-switch Codex to fusion mode",
    );
    assert.ok(
      calls.some((c) => c.command === "launch_app" && c.args.appId === "codex"),
      "Simple GPT click should invoke launch_app(codex)",
    );

    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 4a. Simple Mode Light (no WorkBuddy installed -> hides WorkBuddy completely, keeps 4-row launcher list)
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "simple",
      uiModeSelected: true,
      theme: "light",
      workbuddyInstalled: false,
    });
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-overview-panel").getAttribute("data-layout"),
      "list",
      "Simple Mode should render vertical client list layout when WorkBuddy is absent",
    );
    await page.getByTestId("simple-client-list").waitFor({ state: "visible" });
    await page.getByTestId("simple-hero-gemini").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-workbuddy-bar").count(),
      0,
      "Uninstalled WorkBuddy must not be shown in Simple Mode",
    );
    await page.getByTestId("simple-client-card-dsh-tako").waitFor({ state: "visible" });
    await page.getByTestId("simple-client-card-dsh-tako").getByText("DeepSeek", { exact: true }).waitFor({ state: "visible" });
    await page.getByTestId("simple-secondary-claude").waitFor({ state: "visible" });
    await page.getByTestId("simple-tertiary-gpt").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "05a-simple-light-nowb.png") });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 4b. Simple Mode Dark (no WorkBuddy installed)
  {
    const { context, page, pageErrors } = await openPage({
      uiMode: "simple",
      uiModeSelected: true,
      theme: "dark",
      workbuddyInstalled: false,
    });
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-overview-panel").getAttribute("data-layout"),
      "list",
    );
    assert.equal(await page.getByTestId("simple-workbuddy-bar").count(), 0);
    await page.getByTestId("simple-client-card-dsh-tako").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "05-simple-dark-nowb.png") });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 4c. Simple Mode Dark & Light (WorkBuddy installed, default 820x650, zero scroll + list pixel alignment check)
  for (const theme of ["dark", "light"]) {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme,
        workbuddyInstalled: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("simple-client-list").waitFor({ state: "visible" });
    const geom = await page.evaluate(() => {
      const m = document.querySelector("main");
      const r = (sel) => document.querySelector(sel)?.getBoundingClientRect() ?? null;
      const list = r('[data-testid="simple-client-list"]');
      const mcp = r('[data-testid="simple-mcp-card"]');
      const growth = r('[data-testid="simple-growth-strip"]');
      const agy = r('[data-testid="simple-hero-gemini"]');
      const wb = r('[data-testid="simple-workbuddy-bar"]');
      const dsh = r('[data-testid="simple-client-card-dsh-tako"]');
      const claude = r('[data-testid="simple-secondary-claude"]');
      const codex = r('[data-testid="simple-tertiary-gpt"]');
      return {
        mainScroll: m ? m.scrollHeight - m.clientHeight : -1,
        listWidth: list ? Math.round(list.width) : 0,
        outerLeftDeltaMcp: list && mcp ? Math.abs(list.left - mcp.left) : 99,
        outerRightDeltaMcp: list && mcp ? Math.abs(list.right - mcp.right) : 99,
        outerLeftDeltaGrowth: list && growth ? Math.abs(list.left - growth.left) : 99,
        outerRightDeltaGrowth: list && growth ? Math.abs(list.right - growth.right) : 99,
        rowLeftAligned:
          agy && wb && dsh && claude && codex
            ? Math.max(
                Math.abs(agy.left - wb.left),
                Math.abs(wb.left - dsh.left),
                Math.abs(dsh.left - claude.left),
                Math.abs(claude.left - codex.left),
              )
            : 99,
        rowRightAligned:
          agy && wb && dsh && claude && codex
            ? Math.max(
                Math.abs(agy.right - wb.right),
                Math.abs(wb.right - dsh.right),
                Math.abs(dsh.right - claude.right),
                Math.abs(claude.right - codex.right),
              )
            : 99,
        verticalOrderOk: Boolean(
          agy &&
            wb &&
            dsh &&
            claude &&
            codex &&
            agy.bottom <= wb.top &&
            wb.bottom <= dsh.top &&
            dsh.bottom <= claude.top &&
            claude.bottom <= codex.top,
        ),
        listToMcpGap: list && mcp ? Math.round(mcp.top - list.bottom) : 999,
        mcpToGrowthGap: mcp && growth ? Math.round(growth.top - mcp.bottom) : 999,
      };
    });
    assert.ok(
      geom.mainScroll >= 0 && geom.mainScroll <= 2,
      `Simple Mode ${theme} 820x650 must fit without vertical scroll (got ${JSON.stringify(geom)})`,
    );
    assert.ok(
      geom.outerLeftDeltaMcp <= 1 && geom.outerRightDeltaMcp <= 1,
      `MCP strip outer edges misaligned with client list: ${JSON.stringify(geom)}`,
    );
    assert.ok(
      geom.outerLeftDeltaGrowth <= 1 && geom.outerRightDeltaGrowth <= 1,
      `Growth strip outer edges misaligned with client list: ${JSON.stringify(geom)}`,
    );
    assert.ok(
      geom.rowLeftAligned <= 1 && geom.rowRightAligned <= 1 && geom.verticalOrderOk,
      `Client list vertical rows misaligned: ${JSON.stringify(geom)}`,
    );
    assert.ok(
      geom.listToMcpGap >= 8 && geom.listToMcpGap <= 24 && geom.mcpToGrowthGap >= 8 && geom.mcpToGrowthGap <= 24,
      `List->MCP->Growth gaps should stay compact: ${JSON.stringify(geom)}`,
    );
    await page.screenshot({
      path: path.join(outputDir, theme === "dark" ? "03b-simple-dark-wb-820.png" : "03c-simple-light-wb-820.png"),
    });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 5. Developer Mode (No "全部" tab, Default Desktop, CLI Tako Engine + Detail Model Picker, Full-Page Model Square, IDE)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "light",
        selectedIdeEditor: "trae-cn",
      },
      { width: 960, height: 780 },
    );

    await page.getByTestId("topbar-mode-switcher").waitFor({ state: "visible" });
    await page.getByTestId("home-entry-view-switcher").waitFor({ state: "visible" });

    // Confirm "全部" tab is gone and Desktop tab is active by default
    assert.equal(await page.getByTestId("home-entry-view-all").count(), 0);
    assert.equal(
      await page.getByTestId("home-entry-view-desktop").getAttribute("data-active"),
      "true",
    );
    await page.getByTestId("overview-desktop-section").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("overview-cli-section").count(), 0);
    assert.equal(await page.getByTestId("overview-ide-section").count(), 0);
    await page.screenshot({ path: path.join(outputDir, "06-dev-light-desktop.png") });

    // Switch to 终端 CLI tab
    await page.getByTestId("home-entry-view-cli").click();
    await page.getByTestId("overview-cli-section").waitFor({ state: "visible" });
    await page.getByTestId("tako-cli-engine-banner").waitFor({ state: "visible" });
    await page.getByTestId("overview-cli-claude-cli").waitFor({ state: "visible" });
    await page.getByTestId("overview-cli-codex-cli").waitFor({ state: "visible" });
    await page.getByTestId("overview-cli-agy-cli").waitFor({ state: "visible" });
    await page.getByTestId("overview-cli-traex").waitFor({ state: "visible" });
    await page.getByTestId("overview-cli-pi-cli").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "07-dev-light-cli-tab.png") });

    // Test one-click install for Pi CLI via Tako CLI
    await page.getByTestId("cli-install-pi-cli").click();
    await page.getByTestId("cli-launch-pi-cli").waitFor({ state: "visible" });

    // Click into Claude Code CLI full-page detail & inline visual model picker (NO drawer!)
    await page.getByTestId("cli-config-claude-cli").click();
    await page.getByTestId("cli-detail-panel-claude-cli").waitFor({ state: "visible" });
    await page.getByTestId("cli-detail-model-picker").waitFor({ state: "visible" });
    await page.getByTestId("cli-model-card-gemini-4-neon").waitFor({ state: "visible" });
    await page.getByTestId("cli-model-card-gemini-4-neon").click();
    await page.waitForTimeout(120);
    await page.screenshot({ path: path.join(outputDir, "08-dev-cli-detail-models.png") });

    // Verify IPC calls for CLI install & model update
    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      calls.some((c) => c.command === "install_or_update_cli_tool" && c.args.toolId === "pi-cli"),
      "Pi CLI install button should invoke install_or_update_cli_tool",
    );
    assert.ok(
      calls.some(
        (c) =>
          c.command === "update_cli_tool_config" &&
          c.args.toolId === "claude-cli" &&
          c.args.model === "gemini-4-neon",
      ),
      "Clicking model card in CLI detail should update CLI model",
    );

    // Go back home and check IDE tab
    await page.keyboard.press("Escape");
    await page.getByTestId("home-entry-view-ide").click();
    await page.getByTestId("overview-ide-editor-tabs").waitFor({ state: "visible" });
    await page.getByTestId("overview-ide-models-claude-code").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "09-dev-light-ide-tab.png") });

    // Open full-page Model Square and test Plaza + CLI tabs
    await page.getByTestId("open-model-square-btn").click();
    await page.getByTestId("model-square-surface").waitFor({ state: "visible" });
    await page.getByTestId("plaza-bucket-plaza").waitFor({ state: "visible" });
    await page.getByTestId("plaza-bucket-desktop").waitFor({ state: "visible" });
    await page.getByTestId("plaza-bucket-cli").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "10-model-square-plaza.png") });

    await page.getByTestId("plaza-bucket-cli").click();
    await page.getByTestId("plaza-target-claude-cli").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "11-model-square-cli.png") });

    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 6. Developer Mode Dark (CLI Tab + Full-Page Model Square)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "dark",
        homeEntryView: "cli",
      },
      { width: 960, height: 780 },
    );
    await page.getByTestId("overview-cli-section").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "12-dev-dark-cli.png") });
    await page.getByTestId("open-model-square-btn").click();
    await page.getByTestId("model-square-surface").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "13-dev-dark-model-square.png") });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  async function assertCleanLayoutAndIcons(page, label) {
    const report = await page.evaluate(() => {
      const vw = window.innerWidth;
      const docOverflow = document.documentElement.scrollWidth - vw;

      // 1. Check all visible images loaded cleanly
      const brokenImgs = [];
      for (const img of document.querySelectorAll("img")) {
        const r = img.getBoundingClientRect();
        if (r.width === 0 && r.height === 0) continue;
        if (!img.complete || img.naturalWidth === 0) {
          brokenImgs.push(img.alt || img.src);
        }
      }

      // 2. Check all visible SVGs have non-zero size
      const zeroSvgs = [];
      for (const svg of document.querySelectorAll("svg")) {
        const style = window.getComputedStyle(svg);
        if (style.display === "none" || style.visibility === "hidden") continue;
        const r = svg.getBoundingClientRect();
        if (r.width < 4 || r.height < 4) {
          zeroSvgs.push(svg.getAttribute("aria-label") || svg.outerHTML.slice(0, 60));
        }
      }

      // 3. Check TopHeaderBar brand title not clipped & no overlap with mode switcher / right actions
      const header = document.querySelector("header");
      const headerOverflow = header ? header.scrollWidth - header.clientWidth : 0;
      const brand = document.querySelector("[data-testid=\"topbar-brand-title\"]");
      const brandClipped = brand ? brand.scrollWidth > brand.clientWidth + 1 : false;
      const modeSeg = document.querySelector("[data-testid=\"topbar-mode-switcher\"]");
      const recharge = document.querySelector("[data-testid=\"topbar-recharge\"]");
      let headerOverlap = false;
      if (brand && modeSeg) {
        if (brand.getBoundingClientRect().right > modeSeg.getBoundingClientRect().left + 1) {
          headerOverlap = true;
        }
      }
      if (modeSeg && recharge) {
        if (modeSeg.getBoundingClientRect().right > recharge.getBoundingClientRect().left + 1) {
          headerOverlap = true;
        }
      }

      // 4. Check footer statusbar fits viewport
      const footer = document.querySelector("footer.tako-statusbar");
      const footerOverflow = footer ? footer.scrollWidth - footer.clientWidth : 0;

      // 5. Check CLI rows have zero horizontal overflow and zero left/right overlap
      const cliIssues = [];
      for (const row of document.querySelectorAll("[data-testid^=\"overview-cli-\"]")) {
        if (row.getAttribute("data-testid") === "overview-cli-section") continue;
        if (row.scrollWidth > row.clientWidth + 1) {
          cliIssues.push(`${row.getAttribute("data-testid")}: scrollOverflow=${row.scrollWidth - row.clientWidth}`);
        }
        const left = row.children[0];
        const right = row.children[1];
        if (left && right) {
          const lr = left.getBoundingClientRect();
          const rr = right.getBoundingClientRect();
          // Only check horizontal overlap when they are on the same horizontal row
          if (Math.abs(lr.top - rr.top) < 20 && lr.right > rr.left + 1) {
            cliIssues.push(`${row.getAttribute("data-testid")}: overlap=${(lr.right - rr.left).toFixed(1)}px`);
          }
          if (rr.right > vw + 1) {
            cliIssues.push(`${row.getAttribute("data-testid")}: rightOutOfViewport=${(rr.right - vw).toFixed(1)}px`);
          }
        }
      }

      // 6. Check all client rows in OverviewPanel do not overflow right edge
      const rowIssues = [];
      for (const row of document.querySelectorAll(".tako-client-row")) {
        const rr = row.getBoundingClientRect();
        if (row.scrollWidth > row.clientWidth + 2 || rr.right > vw + 1) {
          rowIssues.push(`clientRow overflow scroll=${row.scrollWidth - row.clientWidth} right=${(rr.right - vw).toFixed(1)}`);
        }
      }

      // 7. Check CLI terminal corner badges use centered SVG with zero clipping
      const badgeIssues = [];
      for (const badge of document.querySelectorAll("[data-cli-terminal-badge]")) {
        const br = badge.getBoundingClientRect();
        const svg = badge.querySelector("svg");
        if (!svg) {
          badgeIssues.push("badge missing vector svg");
          continue;
        }
        const sr = svg.getBoundingClientRect();
        if (
          sr.top < br.top - 0.5 ||
          sr.bottom > br.bottom + 0.5 ||
          sr.left < br.left - 0.5 ||
          sr.right > br.right + 0.5
        ) {
          badgeIssues.push(
            `badge svg clipped: badge=(${br.left.toFixed(1)},${br.top.toFixed(1)},${br.width.toFixed(1)}x${br.height.toFixed(1)}) svg=(${sr.left.toFixed(1)},${sr.top.toFixed(1)},${sr.width.toFixed(1)}x${sr.height.toFixed(1)})`,
          );
        }
        const dy = Math.abs((sr.top + sr.bottom) / 2 - (br.top + br.bottom) / 2);
        const dx = Math.abs((sr.left + sr.right) / 2 - (br.left + br.right) / 2);
        if (dy > 1 || dx > 1) {
          badgeIssues.push(`badge svg off-center dx=${dx.toFixed(2)} dy=${dy.toFixed(2)}`);
        }
      }

      return {
        vw,
        docOverflow,
        brokenImgs,
        zeroSvgs,
        headerOverflow,
        brandClipped,
        headerOverlap,
        footerOverflow,
        cliIssues,
        rowIssues,
        badgeIssues,
      };
    });

    assert.ok(report.docOverflow <= 1, `[${label}] docOverflow=${report.docOverflow}`);
    assert.deepEqual(report.brokenImgs, [], `[${label}] broken images`);
    assert.deepEqual(report.zeroSvgs, [], `[${label}] zero-size SVGs`);
    assert.ok(report.headerOverflow <= 1, `[${label}] headerOverflow=${report.headerOverflow}`);
    assert.equal(report.brandClipped, false, `[${label}] Tako Switch brand title clipped!`);
    assert.equal(report.headerOverlap, false, `[${label}] TopHeaderBar elements overlap!`);
    assert.ok(report.footerOverflow <= 1, `[${label}] footerOverflow=${report.footerOverflow}`);
    assert.deepEqual(report.cliIssues, [], `[${label}] CLI row layout issues`);
    assert.deepEqual(report.rowIssues, [], `[${label}] Client row overflow issues`);
    assert.deepEqual(report.badgeIssues, [], `[${label}] CLI terminal corner badge issues`);
  }

  // 7. Default Tauri Window (820x650): Simple Mode with Self-Update + Client Updates
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme: "light",
        workbuddyInstalled: true,
        mockSelfUpdate: true,
        mockAppUpdates: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    await page.getByTestId("simple-check-updates-btn").waitFor({ state: "visible" });
    await page.getByTestId("simple-check-updates-btn").click();
    await page.getByTestId("simple-self-update-banner").waitFor({ state: "visible" });
    await page.getByTestId("simple-install-self-update").waitFor({ state: "visible" });
    await page.getByTestId("simple-upgrade-antigravity").waitFor({ state: "visible" });
    await page.getByTestId("simple-upgrade-claude").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "820-simple-updates");
    await page.screenshot({ path: path.join(outputDir, "14-simple-820-updates.png") });

    // Trigger per-app update from Simple Mode -> must open Update Preview Modal first!
    await page.getByTestId("simple-upgrade-antigravity").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "visible" });
    await page.getByText("优化长对话滚动与代码面板渲染帧率").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "25-update-preview-client-820.png") });
    const callsBeforeConfirm = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      !callsBeforeConfirm.some((c) => c.command === "install_or_upgrade_app"),
      "Clicking update must preview changelog BEFORE invoking install_or_upgrade_app",
    );

    // Confirm client update inside preview modal
    await page.getByTestId("update-preview-confirm").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "hidden" });
    await page.waitForTimeout(120);

    // Trigger self-update from banner -> must open Self-Update Preview Modal first!
    await page.getByTestId("simple-install-self-update").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "visible" });
    await page.getByText("简洁模式新增更新入口").waitFor({ state: "visible" });
    await page.screenshot({ path: path.join(outputDir, "26-update-preview-self-820.png") });
    await page.getByTestId("update-preview-confirm").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "hidden" });
    await page.waitForTimeout(120);

    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.ok(
      calls.some((c) => c.command === "check_self_update_smart"),
      "Simple check updates should call check_self_update_smart",
    );
    assert.ok(
      calls.some((c) => c.command === "install_or_upgrade_app" && c.args.appId === "antigravity"),
      "Confirming client update preview should call install_or_upgrade_app(antigravity)",
    );
    assert.ok(
      calls.some((c) => c.command === "install_self_update"),
      "Confirming self-update preview should call install_self_update",
    );
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 8. Default Tauri Window (820x650): Developer Mode Desktop / CLI / IDE (with updates visible)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "light",
        selectedIdeEditor: "trae-cn",
        mockAppUpdates: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("overview-desktop-section").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "820-dev-desktop");
    await page.screenshot({ path: path.join(outputDir, "15-dev-820-desktop.png") });

    await page.getByTestId("home-entry-view-cli").click();
    await page.getByTestId("overview-cli-section").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "820-dev-cli");
    await page.screenshot({ path: path.join(outputDir, "16-dev-820-cli.png") });

    await page.getByTestId("home-entry-view-ide").click();
    await page.getByTestId("overview-ide-section").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "820-dev-ide");
    await page.screenshot({ path: path.join(outputDir, "17-dev-820-ide.png") });

    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 9. Minimum Tauri Window (720x560): Simple + Developer Desktop / CLI / IDE
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme: "light",
        workbuddyInstalled: true,
        mockSelfUpdate: true,
        mockAppUpdates: true,
      },
      { width: 720, height: 560 },
    );
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    await page.getByTestId("simple-check-updates-btn").click();
    await page.getByTestId("simple-self-update-banner").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "720-simple");
    await page.screenshot({ path: path.join(outputDir, "18-simple-720.png") });

    // Switch to Developer mode at 720x560
    await page.getByTestId("topbar-mode-developer").click();
    await page.getByTestId("overview-desktop-section").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "720-dev-desktop");
    await page.screenshot({ path: path.join(outputDir, "19-dev-720-desktop.png") });

    await page.getByTestId("home-entry-view-cli").click();
    await page.getByTestId("overview-cli-section").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "720-dev-cli");
    await page.screenshot({ path: path.join(outputDir, "20-dev-720-cli.png") });

    await page.getByTestId("home-entry-view-ide").click();
    await page.getByTestId("overview-ide-section").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "720-dev-ide");
    await page.screenshot({ path: path.join(outputDir, "21-dev-720-ide.png") });

    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 10. Default Tauri Window (820x650): Redesigned Model Square (Plaza Expanded / Desktop / CLI)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "light",
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("open-model-square-btn").click();
    await page.getByTestId("model-square-surface").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "820-model-square-plaza");

    // Expand first model row accordion detail & verify scroll container is properly height-bounded and scrollable
    await page.getByRole("button", { name: "展开详情" }).first().click();
    await page.getByText("价格明细").waitFor({ state: "visible" });
    const scrollCheck = await page.evaluate(() => {
      const surface = document.querySelector('[data-testid="model-square-surface"]');
      const list = document.querySelector('[data-testid="model-square-scroll-list"]');
      if (!surface || !list) return null;
      const sr = surface.getBoundingClientRect();
      const lr = list.getBoundingClientRect();
      const before = list.scrollTop;
      list.scrollTop = 120;
      const after = list.scrollTop;
      list.scrollTop = 0;
      return {
        vh: window.innerHeight,
        surfaceBottom: Math.round(sr.bottom),
        listBottom: Math.round(lr.bottom),
        clientHeight: list.clientHeight,
        scrollHeight: list.scrollHeight,
        before,
        after,
      };
    });
    assert.ok(scrollCheck, "model-square-scroll-list must exist");
    assert.ok(
      scrollCheck.surfaceBottom <= scrollCheck.vh + 1 &&
        scrollCheck.listBottom <= scrollCheck.vh + 1,
      `Model Square container must stay within viewport height (got ${JSON.stringify(scrollCheck)})`,
    );
    assert.ok(
      scrollCheck.scrollHeight > scrollCheck.clientHeight && scrollCheck.after > scrollCheck.before,
      `Model Square list must actually scroll when overflowing (got ${JSON.stringify(scrollCheck)})`,
    );
    await page.screenshot({ path: path.join(outputDir, "22-model-square-plaza-expanded-820.png") });

    // Switch to Desktop target (Claude)
    await page.getByTestId("plaza-bucket-desktop").click();
    await page.getByTestId("plaza-target-claude").waitFor({ state: "visible" });
    await assertCleanLayoutAndIcons(page, "820-model-square-desktop");
    await page.screenshot({ path: path.join(outputDir, "23-model-square-desktop-820.png") });

    // Switch to CLI target and verify Grok chip is fully visible inside viewport
    await page.getByTestId("plaza-bucket-cli").click();
    const grokChip = page.getByTestId("plaza-target-grok-cli");
    await grokChip.waitFor({ state: "visible" });
    const grokBox = await grokChip.boundingBox();
    assert.ok(grokBox && grokBox.x + grokBox.width <= 820, "Grok CLI chip must not clip outside 820px viewport");
    await assertCleanLayoutAndIcons(page, "820-model-square-cli");
    await page.screenshot({ path: path.join(outputDir, "24-model-square-cli-820.png") });

    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 11. Simple Mode Model Square (820x650): Curated Default Models Only + Switch Back to Developer Mode
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme: "light",
        workbuddyInstalled: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("simple-open-model-square").click();
    await page.getByTestId("model-square-surface").waitFor({ state: "visible" });
    await page.getByTestId("plaza-simple-mode-banner").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("plaza-bucket-cli").count(),
      0,
      "Simple Mode Model Square should hide CLI bucket",
    );
    await page.getByText("Gemini 4 Neon").waitFor({ state: "visible" });
    await page.getByText("Claude Sonnet 5.5").waitFor({ state: "visible" });
    await page.getByText("GPT-6.2 Sol").waitFor({ state: "visible" });
    assert.equal(
      await page.getByText("DeepSeek V4.1 Flash").count(),
      0,
      "Simple Mode Model Square should only display curated default models",
    );
    await assertCleanLayoutAndIcons(page, "820-simple-model-square");
    await page.screenshot({ path: path.join(outputDir, "27-model-square-simple-820.png") });

    // Check Desktop target in Simple Mode: Antigravity shows Gemini 4 (incl. Carbon) + Claude 5.5 duo (no GPT/3.8 Flash), WorkBuddy shows all 3 families
    await page.getByTestId("plaza-bucket-desktop").click();
    await page.getByTestId("plaza-target-antigravity").click();
    await page.getByText("Gemini 4 Neon").waitFor({ state: "visible" });
    await page.getByText("Gemini 4 Carbon").waitFor({ state: "visible" });
    await page.getByText("Claude Sonnet 5.5").waitFor({ state: "visible" });
    assert.equal(
      await page.getByText("GPT-6.2 Sol").count(),
      0,
      "Simple Mode Antigravity should only show Gemini 4 + Claude 5.5 default models (no GPT)",
    );
    assert.equal(
      await page.getByText("Gemini 3.8 Flash").count(),
      0,
      "Simple Mode Antigravity must not recommend Gemini 3.8 Flash",
    );
    await page.getByTestId("plaza-target-workbuddy").click();
    await page.getByText("Gemini 4 Neon").waitFor({ state: "visible" });
    await page.getByText("Gemini 4 Carbon").waitFor({ state: "visible" });
    await page.getByText("Claude Sonnet 5.5").waitFor({ state: "visible" });
    await page.getByText("GPT-6.2 Sol").waitFor({ state: "visible" });
    assert.equal(
      await page.getByText("DeepSeek V4.1 Flash").count(),
      0,
      "Simple Mode WorkBuddy should show Gemini/Claude/GPT flagship models without non-default clutter",
    );

    // Switch back to Developer Mode directly from banner -> full catalog & CLI bucket restore immediately
    await page.getByTestId("plaza-switch-to-dev-btn").click();
    await page.getByTestId("plaza-bucket-cli").waitFor({ state: "visible" });
    await page.getByText("DeepSeek V4.1 Flash").waitFor({ state: "visible" });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 12. Pareto Frontier Ranking Board (820x650 Light + Dark + Simple Mode Direct Entry)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "simple",
        uiModeSelected: true,
        theme: "light",
        workbuddyInstalled: true,
      },
      { width: 820, height: 650 },
    );

    // Open guide modal in Simple Mode -> jump straight to Pareto ranking board
    await page.getByTestId("simple-open-guide").click();
    await page.getByTestId("simple-guide-open-pareto").click();
    await page.getByTestId("pareto-board-view").waitFor({ state: "visible" });
    await page.getByTestId("pareto-picks-strip").waitFor({ state: "visible" });
    await page.getByTestId("pareto-pick-flagship").waitFor({ state: "visible" });
    await page.getByTestId("pareto-pick-sweetspot").waitFor({ state: "visible" });
    await page.getByTestId("pareto-pick-budget").waitFor({ state: "visible" });
    await page.getByTestId("pareto-chart-card").waitFor({ state: "visible" });
    await page.getByTestId("pareto-frontier-line").waitFor({ state: "visible" });
    await page.getByTestId("pareto-ranking-table").waitFor({ state: "visible" });

    // Verify full catalog is plotted on Pareto board even in Simple Mode (7 ranked models, 4 frontier)
    const totalRows = await page.locator('[data-testid^="pareto-row-"]').count();
    assert.equal(totalRows, 7, `Pareto board should plot all 7 ranked models (got ${totalRows})`);

    // Filter to frontier-only -> exactly 4 frontier models remain
    await page.getByTestId("pareto-scope-frontier").click();
    const frontierRows = await page.locator('[data-testid^="pareto-row-"]').count();
    assert.equal(frontierRows, 4, `Pareto frontier-only filter should show 4 frontier models (got ${frontierRows})`);
    await page.getByTestId("pareto-scope-all").click();

    // Verify Pareto board scroll container scrolls cleanly
    const paretoScroll = await page.evaluate(() => {
      const el = document.querySelector('[data-testid="pareto-scroll-container"]');
      if (!el) return null;
      const before = el.scrollTop;
      el.scrollTop = 180;
      const after = el.scrollTop;
      el.scrollTop = 0;
      return {
        clientHeight: el.clientHeight,
        scrollHeight: el.scrollHeight,
        before,
        after,
      };
    });
    assert.ok(
      paretoScroll && paretoScroll.scrollHeight > paretoScroll.clientHeight && paretoScroll.after > paretoScroll.before,
      `Pareto board container must scroll cleanly (got ${JSON.stringify(paretoScroll)})`,
    );

    await assertCleanLayoutAndIcons(page, "820-pareto-board-light");
    await page.screenshot({ path: path.join(outputDir, "28-pareto-board-light-820.png") });

    // Switch back to Plaza list -> verify #rank chips & Pareto quick filter work
    await page.getByTestId("plaza-bucket-plaza").click();
    await page.getByTestId("model-rank-chip-gemini-4-neon").waitFor({ state: "visible" });
    await page.getByTestId("plaza-quick-pareto").click();
    await page.getByText("Gemini 4 Neon").waitFor({ state: "visible" });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 13. Pareto Board Dark Theme (820x650)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "dark",
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("open-model-square-btn").click();
    await page.getByTestId("plaza-bucket-pareto").click();
    await page.getByTestId("pareto-board-view").waitFor({ state: "visible" });
    await page.getByTestId("pareto-row-claude-fable-5-2").click();
    await assertCleanLayoutAndIcons(page, "820-pareto-board-dark");
    await page.screenshot({ path: path.join(outputDir, "29-pareto-board-dark-820.png") });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 14. WebPagePanel Site "..." More Menu Portal Unclipped Check (820x650)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "light",
        workbuddyInstalled: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("open-webpage").click();
    const siteRow = page.getByTestId("webpage-site-row-portfolio");
    await siteRow.waitFor({ state: "visible" });
    await page.getByRole("button", { name: "portfolio 更多操作" }).click();
    const menu = page.getByRole("menu");
    await menu.waitFor({ state: "visible" });

    const menuGeom = await page.evaluate(() => {
      const m = document.querySelector('[role="menu"]');
      const row = document.querySelector('[data-testid="webpage-site-row-portfolio"]');
      if (!m || !row) return null;
      const mr = m.getBoundingClientRect();
      const rr = row.getBoundingClientRect();
      const items = Array.from(m.querySelectorAll('[role="menuitem"], [role="menuitemradio"]'));
      return {
        isPortaledToBody: m.parentElement === document.body,
        menuTop: Math.round(mr.top),
        menuBottom: Math.round(mr.bottom),
        menuHeight: Math.round(mr.height),
        rowBottom: Math.round(rr.bottom),
        vh: window.innerHeight,
        itemCount: items.length,
      };
    });
    assert.ok(menuGeom, "WebPage site more menu must exist");
    assert.equal(menuGeom.isPortaledToBody, true, "ExtMoreDropdown must render via portal in document.body");
    assert.ok(
      menuGeom.menuHeight >= 150 && menuGeom.menuTop >= 0 && menuGeom.menuBottom <= menuGeom.vh,
      `WebPage site more menu must be fully visible and unclipped inside viewport (got ${JSON.stringify(menuGeom)})`,
    );
    await page.screenshot({ path: path.join(outputDir, "30-webpage-more-menu-unclipped-820.png") });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // 15. Concurrent Multi-App Downloads & Independent Per-App Cancel (Developer + Simple Mode)
  {
    const { context, page, pageErrors } = await openPage(
      {
        uiMode: "developer",
        uiModeSelected: true,
        theme: "light",
        autoCheckUpdates: true,
        mockAppUpdates: true,
        deferredInstalls: true,
      },
      { width: 820, height: 650 },
    );
    await page.getByTestId("overview-desktop-section").waitFor({ state: "visible" });
    await page.getByTestId("overview-upgrade-antigravity").waitFor({ state: "visible" });
    await page.getByTestId("overview-upgrade-claude").waitFor({ state: "visible" });

    // Start Antigravity update (remains downloading)
    await page.getByTestId("overview-upgrade-antigravity").click();
    await page.getByTestId("update-preview-confirm").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "hidden" });
    await page.getByText("32%").waitFor({ state: "visible" });

    // Claude update button MUST remain enabled while Antigravity is downloading!
    const claudeBtnDisabled = await page.getByTestId("overview-upgrade-claude").isDisabled();
    assert.equal(
      claudeBtnDisabled,
      false,
      "Claude upgrade button must remain enabled while Antigravity is downloading",
    );

    // Start Claude update concurrently
    await page.getByTestId("overview-upgrade-claude").click();
    await page.getByTestId("update-preview-confirm").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "hidden" });
    await page.getByText("48%").waitFor({ state: "visible" });

    // Both progress bars/percentages must be visible at the same time
    await page.getByText("正在下载 antigravity...").waitFor({ state: "visible" });
    await page.getByText("正在下载 claude...").waitFor({ state: "visible" });

    // Cancel Antigravity only; Claude must stay at 48%
    await page.getByTestId("overview-cancel-antigravity").click();
    await page.getByText("已取消下载").waitFor({ state: "visible" });
    await page.getByText("48%").waitFor({ state: "visible" });

    // Wait for cancelled progress strip to clear (500ms timer in App.tsx)
    await page.waitForTimeout(600);

    // Switch to Simple Mode while Claude is still downloading -> Claude stays at 48% and Antigravity can start concurrently!
    await page.getByTestId("topbar-mode-simple").click();
    await page.getByTestId("simple-overview-panel").waitFor({ state: "visible" });
    await page.getByText("48%").waitFor({ state: "visible" });
    await page.getByTestId("simple-upgrade-antigravity").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("simple-upgrade-antigravity").isDisabled(),
      false,
      "Simple Mode Antigravity upgrade button must remain enabled while Claude is downloading",
    );
    await page.getByTestId("simple-upgrade-antigravity").click();
    await page.getByTestId("update-preview-confirm").click();
    await page.getByTestId("update-preview-modal").waitFor({ state: "hidden" });
    await page.getByText("32%").waitFor({ state: "visible" });
    await page.getByText("48%").waitFor({ state: "visible" });

    // Complete both concurrent downloads
    assert.equal(
      await page.evaluate(() => window.__TAKO_TEST__.resolveInstall("claude")),
      true,
      "Claude deferred install should resolve",
    );
    await page.getByText("Claude Desktop 安装更新完成").waitFor({ state: "visible" });
    assert.equal(
      await page.evaluate(() => window.__TAKO_TEST__.resolveInstall("antigravity")),
      true,
      "Antigravity deferred install should resolve",
    );
    await page.getByText("Antigravity 安装更新完成").waitFor({ state: "visible" });

    const calls = await page.evaluate(() => window.__TAKO_TEST__.calls);
    assert.equal(
      calls.filter((c) => c.command === "install_or_upgrade_app" && c.args.appId === "antigravity").length,
      2,
    );
    assert.equal(
      calls.filter((c) => c.command === "install_or_upgrade_app" && c.args.appId === "claude").length,
      1,
    );
    assert.ok(
      calls.some((c) => c.command === "cancel_app_install" && c.args.appId === "antigravity"),
      "Per-app cancel should invoke cancel_app_install(antigravity)",
    );
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  console.log("PASS: All Dual-Mode + Tako CLI + Full-Page Model Square + Pareto Board + WebPage Menu + Concurrent Download + 820/720 Narrow Layout & Icons E2E checks succeeded!");
} finally {
  if (browser) await browser.close();
  await server.close();
}
