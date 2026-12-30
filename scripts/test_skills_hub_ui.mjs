import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { chromium } from "playwright";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const output = path.join(root, "src-tauri", "target", "phase2-ui");
await mkdir(output, { recursive: true });
const preview = process.argv.includes("--preview");
const server = await createServer({
  root,
  plugins: preview
    ? [
        {
          name: "skills-hub-isolated-preview",
          transformIndexHtml: {
            order: "pre",
            handler: () => [
              {
                tag: "script",
                injectTo: "head-prepend",
                children: `(${installMock.toString()})({theme: "light", density: "compact"});`,
              },
            ],
          },
        },
      ]
    : [],
  server: { host: "127.0.0.1", port: preview ? 18042 : 0, strictPort: false },
});
let browser;

function installMock({ theme, density, native = false, emptyInstalled = false }) {
  localStorage.setItem("tako-switch-theme", theme);
  localStorage.setItem("tako-switch-density", density);
  const platforms = ["claude", "codex", "antigravity"];
  const callbacks = new Map();
  const listeners = new Map();
  let counter = 0;
  window.isTauri = native;
  window.__emitNativeDrop = (paths) => {
    for (const id of listeners.get("tauri://drag-drop") ?? []) {
      callbacks.get(id)?.({
        event: "tauri://drag-drop",
        id,
        payload: { paths, position: { x: 400, y: 200 } },
      });
    }
  };
  const calls = [];
  window.__skillsCalls = calls;
  const record = (id, name, source, updateAvailable = false) => ({
    skill: {
      id,
      name,
      description:
        "Preserve configuration and review changes across all supported desktop clients. ".repeat(
          3,
        ),
      source,
      repoOwner: source === "github" ? "example" : null,
      repoName: source === "github" ? "skills" : null,
      repoBranch: source === "github" ? "main" : null,
      repoSubdir: `skills/${id}`,
      installedHash: "installed",
      remoteHash: updateAvailable ? "remote" : "installed",
      updateAvailable,
      enabledPlatforms: platforms.slice(),
    },
    masterPath: `sandbox/.tako/switch/skills/${id}`,
    platforms: Object.fromEntries(
      platforms.map((platform, index) => [
        platform,
        {
          enabled: true,
          actualMethod: index === 1 ? "copy" : "symlink",
          hasDiff: false,
          targets: [
            {
              path: `sandbox/${platform}/skills/${id}`,
              actualMethod: index === 1 ? "copy" : "symlink",
              hasDiff: false,
            },
          ],
        },
      ]),
    ),
    locallyModified: false,
  });
  const hub = {
    syncMethod: "auto",
    defaultTargets: platforms.slice(),
    masterDir: "sandbox/.tako/switch/skills",
    skills: emptyInstalled
      ? []
      : [
      record(
        "code-review",
        "Code review and compatibility validation with an intentionally long skill title",
        "github",
        true,
      ),
      record("build-plan", "构建计划与跨平台依赖检查", "local"),
      record("release-notes", "Release notes", "zip"),
    ],
    repos: [
      {
        owner: "example-with-a-long-owner",
        name: "a-long-repository-name-for-truncation-checks",
        branch: "main",
        enabled: true,
        archiveUrlOverride: null,
      },
    ],
    warnings: [
      "跳过 Codex 技能 broken-link：目录软链目标不存在或已失效",
    ],
  };
  const state = {
    uiDensity: density,
    themePref: theme,
    uiMode: "developer",
    uiModeSelected: true,
    autoCheckUpdates: false,
    preferChineseUi: true,
    explicitOfficialApps: [],
    mcp: {
      image: true,
      video: false,
      audio: false,
      search: true,
      consult: false,
      webPage: false,
      outputDir: "sandbox/media",
      consultModel: "example-model",
    },
  };
  const account = {
    loggedIn: true,
    baseUrl: "https://example.invalid",
    maskedKey: "masked",
    userName: "Workspace User With Long Name",
    displayLabel: "Workspace User With Long Name - Development Key",
    activeKeyAlias: "Workspace development",
    planName: "Professional Workspace Plan",
    walletRemainUsd: 12.34,
    walletUsedUsd: 1.23,
    quota: null,
    error: null,
  };
  const dashboard = {
    account,
    state,
    apps: [],
    cachedManifest: null,
    localGatewayHealthy: false,
    localGatewayUrl: "http://127.0.0.1:18419",
    appVersion: "2.2.7",
    os: "windows",
    uiPatchPrompts: [],
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener: (_event, id) => callbacks.delete(id),
  };
  window.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { label: "main", windowLabel: "main" },
    },
    transformCallback: (callback) => {
      const id = ++counter;
      callbacks.set(id, callback);
      return id;
    },
    unregisterCallback: (id) => callbacks.delete(id),
    invoke: async (command, payload = {}) => {
      calls.push({ command, payload: structuredClone(payload) });
      if (command === "plugin:event|listen") {
        const entries = listeners.get(payload.event) ?? [];
        entries.push(payload.handler);
        listeners.set(payload.event, entries);
        return payload.handler;
      }
      if (command === "plugin:event|unlisten") return;
      if (command === "get_dashboard") return structuredClone(dashboard);
      if (command === "get_running_states") return {};
      if (command === "get_extensions_summary") {
        return {
          mcpCount: 8,
          skillsCount: hub.skills.length,
          skillsUpdatableCount: hub.skills.filter(
            (item) => item.skill.updateAvailable,
          ).length,
          pluginsCount: 0,
          promptsCount: 4,
        };
      }
      if (command === "save_settings") {
        Object.assign(state, payload.input);
        return structuredClone(state);
      }
      if (command === "get_extension_notes") {
        return {
          entries: {
            "skill:code-review": {
              note: "代码审查：检查跨端兼容",
              category: "开发工具",
              locked: true,
              source: "manual",
              updatedAt: "1",
            },
          },
          canUndo: false,
        };
      }
      if (command === "save_extension_note") {
        return {
          entries: {
            [payload.key]: {
              note: payload.note,
              category: payload.category,
              locked: payload.locked,
              source: payload.source,
              updatedAt: "2",
            },
          },
          canUndo: false,
        };
      }
      if (command === "preview_extension_notes") {
        const targets = payload.request?.targets ?? [];
        return {
          proposals: targets.map((target) => ({
            key: target.key,
            kind: target.kind,
            name: target.name,
            origin: target.origin,
            action: "add",
            currentNote: "",
            suggestedNote: `${target.name} 的中文备注`,
            currentCategory: "",
            suggestedCategory: "开发工具",
            reason: "新增中文备注",
          })),
          added: targets.length,
          rewritten: 0,
          skippedLocked: 0,
          unchanged: 0,
          categories: ["开发工具"],
        };
      }
      if (command === "get_skills_hub_snapshot" || command === "scan_adopt_local_skills") {
        return {
          ...structuredClone(hub),
          systemSkills: [
            {
              skill: {
                id: "pdf",
                name: "pdf",
                description: "Read and fill PDF files",
                source: "adopted",
                origin: "system",
                client: "codex",
                readOnly: true,
                repoOwner: null,
                repoName: null,
                repoBranch: null,
                repoSubdir: null,
                installedHash: "",
                remoteHash: null,
                updateAvailable: false,
                enabledPlatforms: [],
              },
              path: "sandbox/.codex/skills/.system/pdf",
              sourceDir: "sandbox/.codex/skills/.system",
            },
            {
              skill: {
                id: "plugin",
                name: "plugin",
                description: "Manage editor plugins",
                source: "adopted",
                origin: "system",
                client: "antigravity",
                readOnly: true,
                repoOwner: null,
                repoName: null,
                repoBranch: null,
                repoSubdir: null,
                installedHash: "",
                remoteHash: null,
                updateAvailable: false,
                enabledPlatforms: [],
              },
              path: "sandbox/.gemini/builtin/skills/plugin",
              sourceDir: "sandbox/.gemini/builtin/skills",
            },
          ],
          sharedSkills: [],
        };
      }
      if (command === "toggle_skill_platform") {
        const skill = hub.skills.find((item) => item.skill.id === payload.id);
        skill.platforms[payload.platform].enabled = payload.enabled;
        skill.platforms[payload.platform].actualMethod = payload.enabled
          ? "copy"
          : null;
        return structuredClone(hub);
      }
      if (command === "align_skill_platforms") {
        const skill = hub.skills.find((item) => item.skill.id === payload.id);
        for (const platform of platforms)
          skill.platforms[platform].enabled =
            payload.targets.includes(platform);
        return structuredClone(hub);
      }
      if (command === "set_skill_sync_method") {
        hub.syncMethod = payload.method;
        return structuredClone(hub);
      }
      if (command === "set_skill_default_targets") {
        hub.defaultTargets = payload.targets;
        return structuredClone(hub);
      }
      if (command === "uninstall_skill") {
        hub.skills = hub.skills.filter((item) => item.skill.id !== payload.id);
        return structuredClone(hub);
      }
      if (command === "update_installed_skill") {
        hub.skills.find(
          (item) => item.skill.id === payload.id,
        ).skill.updateAvailable = false;
        return structuredClone(hub);
      }
      if (command === "import_local_skill") {
        hub.skills.push(record("imported", "Imported skill", "zip"));
        return structuredClone(hub);
      }
      if (command === "upsert_skill_repo") {
        hub.repos = hub.repos.filter(
          (repo) =>
            repo.owner !== payload.repo.owner ||
            repo.name !== payload.repo.name,
        );
        hub.repos.push(payload.repo);
        return structuredClone(hub);
      }
      if (command === "remove_skill_repo") {
        hub.repos = hub.repos.filter(
          (repo) => repo.owner !== payload.owner || repo.name !== payload.name,
        );
        return structuredClone(hub);
      }
      if (command === "discover_repo_skills")
        return ["archive-skill", "script-skill"].map((id) => ({
          id,
          name:
            id === "archive-skill"
              ? "Repository skill with a very long display name that must not resize columns"
              : "Script skill",
          description: "Archive content with scripts and reference assets.",
          repoOwner: payload.owner,
          repoName: payload.name,
          repoBranch: "main",
          repoSubdir: `skills/${id}`,
          remoteHash: id,
          installedId: null,
          updateAvailable: false,
        }));
      if (command === "install_discovered_skill") {
        const id = payload.subdir.split("/").at(-1);
        const skill = record(id, id, "github");
        skill.skill.repoOwner = payload.owner;
        skill.skill.repoName = payload.name;
        hub.skills.push(skill);
        return structuredClone(hub);
      }
      return null;
    },
  };
}

async function verifyBounds(page, label) {
  const result = await page.evaluate(() => {
    const outside = Array.from(
      document.querySelectorAll(
        "header, header button, [data-testid=ext-hub-home-section], [data-testid=ext-hub-home-section] button, [data-testid=ext-skills-view] button, [data-testid=ext-skills-view] input, [role=dialog], [role=menu], [role=tooltip]",
      ),
    )
      .map((element) => ({
        text:
          element.getAttribute("aria-label") ||
          element.textContent.slice(0, 60),
        rect: element.getBoundingClientRect(),
      }))
      .filter(
        ({ rect }) =>
          rect.width > 0 &&
          (rect.left < -1 || rect.right > window.innerWidth + 1),
      )
      .map(({ text, rect }) => ({ text, left: rect.left, right: rect.right }));
    const headers = Array.from(
      document.querySelector("header")?.children ?? [],
    ).map((element) => element.getBoundingClientRect());
    return {
      scrollWidth: document.documentElement.scrollWidth,
      width: window.innerWidth,
      outside,
      headerOverlap:
        headers.length === 3 && headers[0].right > headers[2].left + 1,
    };
  });
  assert.ok(
    result.scrollWidth <= result.width,
    `${label}: horizontal overflow ${JSON.stringify(result)}`,
  );
  assert.deepEqual(result.outside, [], `${label}: out-of-bounds controls`);
  assert.equal(result.headerOverlap, false, `${label}: overlapping titlebar`);
}

if (preview) {
  await server.listen();
  const address = server.httpServer.address();
  assert.ok(address && typeof address !== "string");
  console.log(`Isolated Skills Hub preview: http://127.0.0.1:${address.port}`);
  console.log(
    "Tauri IPC uses in-memory fixtures. No native client configuration is read or written.",
  );
  for (const signal of ["SIGINT", "SIGTERM"]) {
    process.once(signal, () => {
      void server.close().then(() => process.exit(0));
    });
  }
} else {
  try {
    await server.listen();
    const address = server.httpServer.address();
    assert.ok(address && typeof address !== "string");
    const candidates = [
      ...(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH
        ? [{ headless: true, executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH }]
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
        browser = await chromium.launch(opts);
        break;
      } catch (err) {
        lastErr = err;
      }
    }
    if (!browser) throw lastErr;
    let checks = 0;
    for (const [width, height] of [
      [720, 560],
      [820, 650],
    ]) {
      for (const theme of ["light", "dark"]) {
        for (const density of ["compact", "comfortable"]) {
          const context = await browser.newContext({
            viewport: { width, height },
            deviceScaleFactor: 1,
          });
          await context.addInitScript(installMock, { theme, density });
          const page = await context.newPage();
          const errors = [];
          page.on("pageerror", (error) => errors.push(error.message));
          const label = `${width}x${height}-${theme}-${density}`;
          await page.goto(`http://127.0.0.1:${address.port}`);
          await page.getByTestId("ext-hub-home-section").waitFor();
          await page
            .getByTestId("open-ext-hub-skills")
            .filter({ hasText: "3 项 · 1 可更新" })
            .waitFor();
          await verifyBounds(page, `${label}-overview`);
          const keySwitcher = page.getByTestId("topbar-key-switcher");
          await keySwitcher.click();
          await page.getByTestId("popover-add-key").waitFor();
          await verifyBounds(page, `${label}-key-switcher`);
          await page.keyboard.press("Escape");
          await page.getByTestId("popover-add-key").waitFor({ state: "hidden" });
          const homeGridRows = await page
            .locator('[data-testid^="open-ext-hub-"]')
            .evaluateAll((elements) =>
              new Set(
                elements.map((el) => Math.round(el.getBoundingClientRect().top)),
              ).size,
            );
          assert.equal(homeGridRows, width >= 760 ? 1 : 2);
          await page.screenshot({
            path: path.join(output, `${label}-overview.png`),
          });
          await page.getByTestId("open-ext-hub-skills").click();
          await page.getByTestId("ext-skill-row-code-review").waitFor();
          if (width === 820 && theme === "light" && density === "comfortable") {
            await page.getByTestId("topbar-back-home").click();
            await page.getByTestId("open-ext-hub").click();
            assert.equal(
              await page
                .getByTestId("ext-hub-tab-skills")
                .getAttribute("aria-selected"),
              "true",
            );
            await page.getByTestId("ext-skill-row-code-review").waitFor();
          }
          await page.getByTestId("ext-skills-warnings").waitFor();
          await verifyBounds(page, `${label}-warnings`);
          const warnHelp = page.getByRole("button", {
            name: "查看跳过原因",
            exact: true,
          });
          await warnHelp.click();
          await page.getByRole("tooltip").waitFor();
          await verifyBounds(page, `${label}-warnings-popover`);
          await page.keyboard.press("Escape");
          await page
            .getByTestId("ext-skills-warnings")
            .getByRole("button", { name: "忽略", exact: true })
            .click();
          assert.equal(await page.getByTestId("ext-skills-warnings").count(), 0);
          await verifyBounds(page, `${label}-installed`);
          await page.screenshot({
            path: path.join(output, `${label}-installed.png`),
          });
          const help = page.getByRole("button", {
            name: "主副本与同步策略",
            exact: true,
          });
          await help.click();
          await page.getByRole("tooltip").waitFor();
          const helpBounds = await help.boundingBox();
          assert.equal(helpBounds.width, 26);
          assert.equal(helpBounds.height, 26);
          await verifyBounds(page, `${label}-help`);
          await page.keyboard.press("Escape");
          await page.getByTestId("ext-system-skill-pdf").waitFor();
          await page.getByTestId("ext-system-skill-plugin").waitFor();
          const systemBlock = await page.getByTestId("ext-system-skill-block").innerText();
          assert.match(systemBlock, /系统内置只读 · 2/);
          assert.match(systemBlock, /sandbox\/\.codex\/skills\/\.system/);
          assert.match(systemBlock, /sandbox\/\.gemini\/builtin\/skills/);
          if (width === 820 && theme === "dark" && density === "compact") {
            await page.getByTestId("ext-system-skill-toggle").click();
            await page.getByTestId("ext-system-skill-pdf").waitFor({ state: "detached" });
            await page.reload();
            await page.getByTestId("open-ext-hub-skills").click();
            await page.getByTestId("ext-skill-row-code-review").waitFor();
            assert.equal(await page.getByTestId("ext-system-skill-pdf").count(), 0);
            await page.getByTestId("ext-system-skill-toggle").click();
            await page.getByTestId("ext-system-skill-pdf").waitFor();
            await page.getByTestId("ext-skills-search").fill("pdf");
            assert.equal(await page.getByText("没有匹配的技能").count(), 0);
            assert.equal(await page.getByTestId("ext-system-skill-pdf").count(), 1);
            await page.getByTestId("ext-skills-search").fill("");
            await page.getByTestId("ext-skill-row-code-review").waitFor();
            await page.getByRole("button", { name: "编辑 pdf 的备注", exact: true }).click();
            await page.getByPlaceholder("用一句中文写下它是干嘛的").fill("读取并填写 PDF");
            await page.getByRole("button", { name: "保存 ↵", exact: true }).click();
            await page.getByText("读取并填写 PDF", { exact: true }).waitFor();
            await page.getByTestId("ext-ai-organize").click();
            await page.getByRole("dialog", { name: "AI 自动整理" }).waitFor();
            await page.getByRole("button", { name: /生成预览/ }).click();
            await page.getByRole("dialog").locator("input").filter({ hasNot: page.locator("[type=checkbox]") }).first().waitFor();
            const suggestions = await page.getByRole("dialog").locator("input:not([type=checkbox])").evaluateAll((nodes) => nodes.map((node) => node.value));
            assert.ok(suggestions.includes("pdf 的中文备注"), JSON.stringify(suggestions));
            const organizePayload = await page.evaluate(
              () => window.__skillsCalls.findLast((call) => call.command === "preview_extension_notes").payload,
            );
            const sent = organizePayload.request?.targets ?? organizePayload.targets ?? [];
            assert.ok(sent.length > 0 && sent.every((target) => target.description === ""), "整理请求不得携带前端描述");
            await page.getByRole("dialog").getByRole("button", { name: "关闭", exact: true }).click();
            await page.getByRole("dialog").waitFor({ state: "detached" });
          }
          await page.getByTestId("ext-skills-search").fill("构建");
          await page.waitForFunction(
            () =>
              document.querySelectorAll('[data-testid^="ext-skill-row-"]')
                .length === 1,
          );
          assert.equal(
            await page.locator('[data-testid^="ext-skill-row-"]').count(),
            1,
          );
          await page.getByTestId("ext-skills-search").fill("");
          await page.waitForFunction(
            () =>
              document.querySelectorAll('[data-testid^="ext-skill-row-"]')
                .length === 3,
          );
          await page.getByRole("button", { name: "更多", exact: true }).click();
          await verifyBounds(page, `${label}-menu`);
          await page.getByRole("menuitemradio", { name: "强制复制" }).click();
          await page.getByTestId("ext-skills-import-btn").click();
          await page.getByRole("dialog").waitFor();
          await verifyBounds(page, `${label}-drawer`);
          await page.screenshot({
            path: path.join(output, `${label}-import.png`),
          });
          await page
            .getByRole("tab", { name: "本地目录", exact: true })
            .click();
          await page
            .getByPlaceholder("包含 SKILL.md 的目录")
            .fill("sandbox/imports/local-skill");
          await page.keyboard.press("Escape");
          assert.equal(await page.getByRole("dialog").count(), 0);
          assert.equal(await page.getByTestId("ext-skills-view").count(), 1);
          await page.getByTestId("ext-skills-subtab-discover").click();
          await page
            .getByRole("button", { name: "拉取技能", exact: true })
            .click();
          await page
            .getByRole("heading", { name: "Script skill", exact: true })
            .waitFor();
          await verifyBounds(page, `${label}-discover`);
          await page.screenshot({
            path: path.join(output, `${label}-discover.png`),
          });
          if (width === 720 && theme === "dark" && density === "comfortable") {
            await page
              .getByRole("button", { name: "安装", exact: true })
              .first()
              .click();
            await page.waitForFunction(() =>
              window.__skillsCalls.some(
                (call) => call.command === "install_discovered_skill",
              ),
            );
            await page
              .getByRole("button", { name: "添加仓库", exact: true })
              .click();
            await page
              .getByPlaceholder("owner/repo")
              .fill("another/repository");
            await page
              .getByRole("dialog")
              .getByRole("button", { name: "添加仓库", exact: true })
              .click();
            await page
              .getByRole("dialog")
              .getByText("another/repository", { exact: true })
              .waitFor();
            await page.keyboard.press("Escape");
            await page.getByTestId("ext-skills-import-btn").click();
            await page
              .getByRole("tab", { name: "ZIP 文件", exact: true })
              .click();
            await page.getByLabel("选择 ZIP 文件").setInputFiles({
              name: "skills.zip",
              mimeType: "application/zip",
              buffer: Buffer.from("zip-fixture"),
            });
            await page.getByTestId("ext-skills-import-confirm").click();
            await page.getByTestId("ext-skill-row-imported").waitFor();
            const payload = await page.evaluate(
              () =>
                window.__skillsCalls.findLast(
                  (call) => call.command === "import_local_skill",
                ).payload,
            );
            assert.equal(
              payload.input.zipBase64,
              Buffer.from("zip-fixture").toString("base64"),
            );
            assert.deepEqual(payload.input.targets, [
              "claude",
              "codex",
              "antigravity",
            ]);
            await page.getByTestId("ext-skill-imported-codex").click();
            assert.equal(
              await page
                .getByTestId("ext-skill-imported-codex")
                .getAttribute("aria-checked"),
              "false",
            );
            await page
              .getByRole("button", {
                name: "Imported skill 的操作",
                exact: true,
              })
              .click();
            await page
              .getByRole("menuitem", { name: "彻底卸载", exact: true })
              .click();
            await page
              .getByRole("dialog")
              .getByRole("button", { name: "彻底卸载", exact: true })
              .click();
            await page
              .getByTestId("ext-skill-row-imported")
              .waitFor({ state: "detached" });
          }
          assert.deepEqual(errors, [], `${label}: uncaught browser errors`);
          console.log(
            `PASS ${label}: installed, discovery, drawer, menu, search, bounds`,
          );
          checks += 1;
          await context.close();
        }
      }
    }
    const nativeContext = await browser.newContext({
      viewport: { width: 720, height: 560 },
    });
    await nativeContext.addInitScript(installMock, {
      theme: "dark",
      density: "compact",
      native: true,
    });
    const nativePage = await nativeContext.newPage();
    await nativePage.goto(`http://127.0.0.1:${address.port}`);
    await nativePage.getByTestId("open-ext-hub-skills").click();
    await nativePage.getByTestId("ext-skills-import-btn").click();
    await nativePage.evaluate(() =>
      window.__emitNativeDrop(["sandbox/imports/native-skills.zip"]),
    );
    await nativePage.getByText("native-skills.zip", { exact: true }).waitFor();
    await nativePage.getByTestId("ext-skills-import-confirm").click();
    await nativePage.getByTestId("ext-skill-row-imported").waitFor();
    const nativePayload = await nativePage.evaluate(
      () =>
        window.__skillsCalls.findLast(
          (call) => call.command === "import_local_skill",
        ).payload,
    );
    assert.equal(nativePayload.input.path, "sandbox/imports/native-skills.zip");
    await nativeContext.close();
    console.log("PASS native Tauri drag/drop path submission");
    const emptyContext = await browser.newContext({ viewport: { width: 900, height: 700 } });
    await emptyContext.addInitScript(installMock, {
      theme: "light",
      density: "compact",
      emptyInstalled: true,
    });
    const emptyPage = await emptyContext.newPage();
    await emptyPage.goto(`http://127.0.0.1:${address.port}`);
    await emptyPage.getByTestId("open-ext-hub-skills").click();
    await emptyPage.getByTestId("ext-system-skill-pdf").waitFor();
    assert.equal(await emptyPage.getByText("暂无已安装技能").count(), 0);
    assert.equal(await emptyPage.locator('[data-testid^="ext-skill-row-"]').count(), 0);
    await emptyPage.getByText("尚未安装自定义技能").waitFor();
    await emptyPage.getByRole("button", { name: "🔒 系统内置 2", exact: true }).click();
    assert.equal(await emptyPage.getByText("尚未安装自定义技能").count(), 0);
    assert.equal(await emptyPage.getByText("暂无已安装技能").count(), 0);
    assert.equal(await emptyPage.getByTestId("ext-system-skill-block").count(), 1);
    await emptyPage.getByTestId("ext-skills-search").fill("不存在的技能");
    await emptyPage.getByText("没有匹配的技能").waitFor();
    assert.equal(await emptyPage.getByTestId("ext-system-skill-block").count(), 0);
    await emptyContext.close();
    console.log("PASS empty installed state keeps builtin skills without contradictory empty copy");
    console.log(
      `Skills Hub UI: ${checks}/8 viewport/theme/density combinations passed.`,
    );
    console.log(`Screenshots: ${output}`);
  } finally {
    await browser?.close();
    await server.close();
  }
}
