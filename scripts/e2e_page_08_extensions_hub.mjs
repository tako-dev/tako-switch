import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const defaultScreenshotDir =
  path.join(process.env.PAGE_E2E_SCREENSHOT_ROOT || path.join(root, "src-tauri", "target", "page-e2e"), "page-08-extensions-hub");
const screenshotDir = path.resolve(
  process.env.PAGE_08_SCREENSHOT_DIR ?? defaultScreenshotDir,
);
await mkdir(screenshotDir, { recursive: true });

function installMock({ theme, density }) {
  localStorage.setItem("tako-switch-theme", theme);
  localStorage.setItem("tako-switch-density", density);
  localStorage.setItem("tako-switch-system-skills-open", "1");

  const platforms = ["claude", "codex", "antigravity"];
  const baseSpec = {
    transport: "stdio",
    command: "npx",
    args: ["-y", "@example/mcp-docs"],
    env: { NODE_ENV: "production" },
    url: null,
    headers: {},
    extra: {},
  };

  const mcp = {
    entries: [
      {
        id: "docs-mcp",
        name: "Docs & Knowledge Server",
        spec: structuredClone(baseSpec),
        platforms: ["claude", "codex", "antigravity"],
        variants: Object.fromEntries(
          platforms.map((p) => [p, structuredClone(baseSpec)]),
        ),
        hasDiff: true,
      },
      {
        id: "remote-api",
        name: "Remote HTTP MCP",
        spec: {
          transport: "http",
          command: null,
          args: [],
          env: {},
          url: "https://mcp.example.invalid/sse",
          headers: { Authorization: "Bearer demo" },
          extra: {},
        },
        platforms: ["claude"],
        variants: {},
        hasDiff: false,
      },
    ],
    platformPaths: {
      claude: ["~/.claude.json", "~/.config/claude/claude_desktop_config.json"],
      codex: ["~/.codex/config.toml"],
      antigravity: ["~/.gemini/config/mcp_config.json"],
    },
    warnings: [],
  };

  const makeSkill = (id, name, source, updateAvailable = false) => ({
    skill: {
      id,
      name,
      description: `Automated workflow helper for ${name}.`,
      source,
      repoOwner: source === "github" ? "shiroha" : null,
      repoName: source === "github" ? "tako-skills" : null,
      repoBranch: source === "github" ? "main" : null,
      repoSubdir: `skills/${id}`,
      installedHash: "hash-a",
      remoteHash: updateAvailable ? "hash-b" : "hash-a",
      updateAvailable,
      enabledPlatforms: [...platforms],
    },
    masterPath: `~/.tako/switch/skills/${id}`,
    platforms: {
      claude: {
        enabled: true,
        actualMethod: "symlink",
        hasDiff: false,
        targets: [{ path: `~/.claude/skills/${id}`, actualMethod: "symlink", hasDiff: false }],
      },
      codex: {
        enabled: true,
        actualMethod: "copy",
        hasDiff: false,
        targets: [{ path: `~/.codex/skills/${id}`, actualMethod: "copy", hasDiff: false }],
      },
      antigravity: {
        enabled: false,
        actualMethod: null,
        hasDiff: false,
        targets: [],
      },
    },
    locallyModified: false,
  });

  const skills = {
    syncMethod: "auto",
    defaultTargets: [...platforms],
    masterDir: "~/.tako/switch/skills",
    skills: [
      makeSkill("code-review", "Code Review Guard", "github", true),
      makeSkill("release-checklist", "发布检查清单", "local", false),
    ],
    sharedSkills: [],
    systemSkills: [
      {
        skill: {
          id: "pdf",
          name: "pdf",
          description: "Read and annotate PDF documents",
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
        path: "~/.codex/skills/.system/pdf",
        sourceDir: "~/.codex/skills/.system",
      },
    ],
    repos: [
      {
        owner: "shiroha",
        name: "tako-skills",
        branch: "main",
        enabled: true,
        archiveUrlOverride: null,
      },
    ],
    warnings: [],
  };

  const makePlugin = (name, extra = {}) => ({
    id: `${name}@official`,
    name,
    displayName: name,
    version: "1.4.2",
    description: `Workspace integration plugin for ${name}.`,
    category: "Development",
    marketplace: "official",
    installPath: null,
    dirName: null,
    scope: "user",
    enabled: true,
    manageable: true,
    removable: true,
    needsConfiguration: false,
    ...extra,
  });

  const pluginsInstalled = {
    claude: [
      makePlugin("git-lens", { displayName: "Git Lens Assistant" }),
      makePlugin("project-lint", {
        displayName: "Project Linter",
        scope: "project",
        manageable: false,
        removable: false,
        version: null,
        category: null,
      }),
    ],
    codex: [makePlugin("codex-helper", { displayName: "Codex Helper" })],
    antigravity: [
      makePlugin("agy-sync", {
        id: "agy-sync@antigravity-official",
        displayName: "Antigravity Sync",
        dirName: "-9001",
        marketplace: "antigravity-official",
        enabled: false,
        needsConfiguration: true,
      }),
    ],
  };

  const pluginsAvailable = {
    claude: [
      makePlugin("sql-explorer", {
        displayName: "SQL Explorer",
        category: "Database",
      }),
    ],
    codex: [makePlugin("codex-audit", { displayName: "Codex Audit" })],
    antigravity: [
      makePlugin("agy-theme", {
        id: "agy-theme@antigravity-official",
        displayName: "Antigravity Theme",
        marketplace: "antigravity-official",
      }),
    ],
  };

  const marketplaces = [
    {
      name: "official",
      source: "https://plugins.example.invalid/marketplace.json",
      installLocation: null,
      manageable: true,
    },
  ];

  const prompts = {
    platforms: Object.fromEntries(
      platforms.map((p) => [
        p,
        {
          presets: [
            {
              id: "engineering",
              name: "工程规范预设",
              content:
                "# Engineering Rules\n\nKeep diffs surgical and run typecheck.\n",
            },
            {
              id: "review",
              name: "代码审查模式",
              content: "# Code Review\n\nFocus on correctness and edge cases.\n",
            },
          ],
          activeId: "engineering",
          path: `~/.config/${p}/${p === "claude" ? "CLAUDE.md" : "AGENTS.md"}`,
          liveBytes: 1420,
          hasChineseBlock: true,
        },
      ]),
    ),
  };

  const notes = {
    entries: {
      "skill:code-review": {
        note: "跨端代码审查与兼容性检查",
        category: "研发效率",
        locked: true,
        source: "manual",
        updatedAt: "1",
      },
    },
    canUndo: false,
  };

  const state = {
    baseUrl: "https://example.invalid",
    manifestUrl: "https://example.invalid/manifest.json",
    fallbackManifestUrl: "https://example.invalid/manifest.json",
    autoCheckUpdates: false,
    preferChineseUi: true,
    showTrayBalance: false,
    bypassSystemProxy: true,
    themePref: theme,
    uiDensity: density,
    uiMode: "developer",
    uiModeSelected: true,
    mcp: {
      image: true,
      video: true,
      audio: true,
      search: true,
      consult: true,
      webPage: false,
      outputDir: "~/tako-media",
      consultModel: "example-model",
    },
  };

  const apps = ["claude", "codex", "antigravity", "dsh-tako"].map((id) => ({
    id,
    name: id,
    mode: "official",
    mcpEnabled: false,
    hasBackup: false,
    running: false,
    chineseConfigured: true,
    install: {
      installed: true,
      version: "1.2.3",
      installPath: null,
      installKind: null,
    },
    diagnostic: { ok: true, issues: [], notes: [] },
    uiPatch: {
      status: "patched",
      patchVersion: "test",
      updateAvailable: false,
      hasValidBackup: true,
      targetAsarPath: null,
      note: null,
    },
  }));

  const dashboard = {
    account: {
      loggedIn: true,
      baseUrl: "https://example.invalid",
      maskedKey: "tk-****-e2e",
      userName: "E2E Tester",
      planName: "Pro",
      walletRemain: 25,
      walletUsed: 5,
      walletRemainUsd: 25,
      walletUsedUsd: 5,
      quota: null,
      error: null,
    },
    state,
    apps,
    cachedManifest: null,
    localGatewayHealthy: true,
    localGatewayUrl: "http://127.0.0.1:18419",
    appVersion: "2.4.38",
    os: "macos",
    uiPatchPrompts: [],
  };

  const calls = [];
  window.__E2E_CALLS__ = calls;
  window.__NO_CLI_PLATFORMS__ = [];
  let cbId = 0;

  const clone = (v) => structuredClone(v);

  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
  window.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { label: "main", windowLabel: "main" },
    },
    transformCallback: () => ++cbId,
    unregisterCallback: () => {},
    invoke: async (command, args = {}) => {
      calls.push({ command, args: clone(args) });
      if (command.startsWith("plugin:event|")) return ++cbId;
      switch (command) {
        case "get_dashboard":
          return clone(dashboard);
        case "get_running_states":
          return Object.fromEntries(apps.map((a) => [a.id, false]));
        case "sync_window_theme":
          return null;
        case "save_settings":
          Object.assign(state, args.input);
          return clone(state);
        case "get_extensions_summary":
          return {
            mcpCount: mcp.entries.length,
            skillsCount: skills.skills.length + skills.sharedSkills.length,
            skillsUpdatableCount: skills.skills.filter((s) => s.skill.updateAvailable).length,
            systemSkillsCount: skills.systemSkills.length,
            pluginsCount: pluginsInstalled.claude.length,
            promptsCount: platforms.reduce(
              (acc, p) => acc + prompts.platforms[p].presets.length,
              0,
            ),
          };
        case "get_extension_notes":
          return clone(notes);
        case "save_extension_note":
          notes.entries[args.key] = {
            note: args.note,
            category: args.category,
            locked: args.locked,
            source: args.source,
            updatedAt: String(Date.now()),
          };
          return clone(notes);
        // MCP commands
        case "get_mcp_hub_snapshot":
          return clone(mcp);
        case "toggle_mcp_platform": {
          const item = mcp.entries.find((e) => e.id === args.id);
          item.platforms = args.enabled
            ? [...new Set([...item.platforms, args.platform])]
            : item.platforms.filter((p) => p !== args.platform);
          return clone(mcp);
        }
        case "upsert_mcp_entry":
          mcp.entries = [
            ...mcp.entries.filter((e) => e.id !== args.entry.id),
            clone(args.entry),
          ];
          return clone(mcp);
        case "delete_mcp_entry":
          mcp.entries = mcp.entries.filter((e) => e.id !== args.id);
          return clone(mcp);
        case "align_mcp_entry":
          mcp.entries.find((e) => e.id === args.id).hasDiff = false;
          return clone(mcp);
        case "align_all_mcp_entries":
          mcp.entries.forEach((e) => {
            e.hasDiff = false;
          });
          return clone(mcp);
        case "export_mcp_backup":
          return JSON.stringify({ entries: mcp.entries }, null, 2);
        case "import_mcp_backup": {
          const parsed = JSON.parse(args.backup);
          for (const entry of parsed.entries ?? []) {
            mcp.entries = [
              ...mcp.entries.filter((e) => e.id !== entry.id),
              entry,
            ];
          }
          return clone(mcp);
        }
        case "parse_mcp_snippet": {
          const parsed = JSON.parse(args.snippet);
          return Object.entries(parsed.mcpServers).map(([id, val]) => ({
            id,
            name: id,
            spec: { ...baseSpec, ...val },
            platforms: [],
            variants: {},
            hasDiff: false,
          }));
        }
        // Skills commands
        case "get_skills_hub_snapshot":
        case "scan_adopt_local_skills":
          return clone(skills);
        case "toggle_skill_platform": {
          const item = skills.skills.find((s) => s.skill.id === args.id);
          item.platforms[args.platform].enabled = args.enabled;
          item.platforms[args.platform].actualMethod = args.enabled
            ? "symlink"
            : null;
          return clone(skills);
        }
        case "set_skill_sync_method":
          skills.syncMethod = args.method;
          return clone(skills);
        case "set_skill_default_targets":
          skills.defaultTargets = args.targets;
          return clone(skills);
        case "import_local_skill":
          skills.skills.push(makeSkill("local-imported", "Local Imported Skill", "local"));
          return clone(skills);
        case "uninstall_skill":
          skills.skills = skills.skills.filter((s) => s.skill.id !== args.id);
          return clone(skills);
        case "update_installed_skill":
          skills.skills.find((s) => s.skill.id === args.id).skill.updateAvailable = false;
          return clone(skills);
        case "discover_repo_skills":
          return [
            {
              id: "auto-qa",
              name: "Auto QA Runner",
              description: "End-to-end verification skill.",
              repoOwner: args.owner,
              repoName: args.name,
              repoBranch: "main",
              repoSubdir: "skills/auto-qa",
              remoteHash: "qa-1",
              installedId: null,
              updateAvailable: false,
            },
          ];
        case "install_discovered_skill": {
          const id = args.subdir.split("/").at(-1);
          skills.skills.push(makeSkill(id, "Auto QA Runner", "github"));
          return clone(skills);
        }
        // Plugins commands
        case "get_plugins_hub_snapshot": {
          const cliAvailable = !window.__NO_CLI_PLATFORMS__.includes(args.platform);
          return {
            platform: args.platform,
            cliAvailable,
            cliPath: cliAvailable ? `/usr/local/bin/${args.platform}` : null,
            cliSource: cliAvailable
              ? args.platform === "codex"
                ? "path"
                : "builtin"
              : null,
            marketplacesSupported: args.platform !== "antigravity",
            installed: cliAvailable ? clone(pluginsInstalled[args.platform]) : [],
            available:
              cliAvailable && args.includeAvailable
                ? clone(
                    pluginsAvailable[args.platform].filter(
                      (c) => !pluginsInstalled[args.platform].some((i) => i.id === c.id),
                    ),
                  )
                : [],
            marketplaces:
              cliAvailable && args.includeAvailable && args.platform !== "antigravity"
                ? clone(marketplaces)
                : [],
            catalogFromCache: false,
            warnings: [],
          };
        }
        case "toggle_plugin_enabled": {
          const item = pluginsInstalled[args.platform].find(
            (e) => e.id === args.id || e.dirName === args.id,
          );
          item.enabled = args.enabled;
          return {
            platform: args.platform,
            pluginId: args.id,
            needsConfiguration: false,
            message: "插件状态已更新",
          };
        }
        case "install_plugin_entry": {
          const entry = pluginsAvailable[args.platform].find((e) => e.id === args.id);
          if (entry) {
            pluginsInstalled[args.platform].push({ ...clone(entry), enabled: true });
          }
          return {
            platform: args.platform,
            pluginId: args.id,
            needsConfiguration: false,
            message: "插件已安装",
          };
        }
        case "add_plugin_marketplace":
          marketplaces.push({
            name: "custom-market",
            source: args.source,
            installLocation: null,
            manageable: true,
          });
          return {
            platform: args.platform,
            pluginId: args.source,
            needsConfiguration: false,
            message: "市场已添加",
          };
        case "remove_plugin_marketplace":
          marketplaces.splice(
            marketplaces.findIndex((m) => m.name === args.name),
            1,
          );
          return {
            platform: args.platform,
            pluginId: args.name,
            needsConfiguration: false,
            message: "市场已移除",
          };
        // Prompts commands
        case "get_prompts_hub_snapshot":
          return clone(prompts);
        case "upsert_prompt_preset": {
          const target = prompts.platforms[args.platform];
          target.presets = [
            ...target.presets.filter((p) => p.id !== args.preset.id),
            clone(args.preset),
          ];
          return clone(prompts);
        }
        case "activate_prompt_preset":
          prompts.platforms[args.platform].activeId = args.id;
          return clone(prompts);
        case "delete_prompt_preset": {
          const target = prompts.platforms[args.platform];
          target.presets = target.presets.filter((p) => p.id !== args.id);
          if (target.activeId === args.id) target.activeId = null;
          return clone(prompts);
        }
        case "sync_prompt_to_platforms": {
          const src = prompts.platforms[args.source].presets.find(
            (p) => p.id === args.id,
          );
          for (const targetPlatform of args.targets) {
            const target = prompts.platforms[targetPlatform];
            target.presets = [
              ...target.presets.filter((p) => p.name !== src.name),
              clone(src),
            ];
            if (args.activate) target.activeId = src.id;
          }
          return clone(prompts);
        }
        case "export_prompts_backup":
          return JSON.stringify(prompts, null, 2);
        case "import_prompts_backup":
          Object.assign(prompts, JSON.parse(args.backup));
          return clone(prompts);
        default:
          return null;
      }
    },
  };
}

async function assertCleanLayout(page, label) {
  const result = await page.evaluate(() => {
    const main = document.querySelector("main");
    const clippedButtons = Array.from(
      document.querySelectorAll('[data-testid="extensions-hub-panel"] button'),
    )
      .filter((btn) => btn.offsetParent && btn.scrollWidth > btn.clientWidth + 2)
      .map((btn) => btn.textContent?.trim());
    return {
      width: window.innerWidth,
      scrollWidth: document.documentElement.scrollWidth,
      mainWidth: main ? main.clientWidth : window.innerWidth,
      mainScrollWidth: main ? main.scrollWidth : window.innerWidth,
      clippedButtons,
    };
  });
  assert.ok(
    result.scrollWidth <= result.width,
    `${label}: root overflow ${JSON.stringify(result)}`,
  );
  assert.ok(
    result.mainScrollWidth <= result.mainWidth,
    `${label}: main overflow ${JSON.stringify(result)}`,
  );
  assert.deepEqual(
    result.clippedButtons,
    [],
    `${label}: clipped button labels`,
  );
}

async function launchBrowser() {
  const candidates = [
    ...(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH
      ? [
          {
            headless: true,
            executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH,
          },
        ]
      : []),
    ...(process.env.EXT_HUB_CHROME
      ? [{ headless: true, executablePath: process.env.EXT_HUB_CHROME }]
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

const server = await createServer({
  root,
  server: { host: "127.0.0.1", port: 0, strictPort: false },
});

let browser;
const savedScreenshots = [];

try {
  await server.listen();
  const address = server.httpServer.address();
  assert.ok(address && typeof address !== "string");
  const url = `http://127.0.0.1:${address.port}`;

  browser = await launchBrowser();

  for (const theme of ["light", "dark"]) {
    const context = await browser.newContext({
      viewport: { width: 960, height: 700 },
      reducedMotion: "reduce",
    });
    await context.addInitScript(installMock, { theme, density: "compact" });
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", (err) => errors.push(err.message));

    await page.goto(url);
    await page.getByTestId("open-ext-hub-mcp").waitFor();
    await page.getByTestId("open-ext-hub-mcp").click();
    await page.getByTestId("extensions-hub-panel").waitFor();

    // 1. MCP Tab
    await page.getByTestId("ext-mcp-row-docs-mcp").waitFor();
    await page.getByTestId("ext-mcp-row-remote-api").waitFor();
    await assertCleanLayout(page, `${theme}-mcp`);
    const mcpShot = path.join(screenshotDir, `mcp-${theme}.png`);
    await page.screenshot({ path: mcpShot });
    savedScreenshots.push(mcpShot);

    // Search & filter
    await page.getByTestId("ext-mcp-search").fill("Remote HTTP");
    await page.waitForFunction(
      () => document.querySelectorAll('[data-testid^="ext-mcp-row-"]').length === 1,
    );
    await page.getByTestId("ext-mcp-search").fill("");
    await page.getByRole("button", { name: "有差异", exact: true }).click();
    await page.waitForFunction(
      () => document.querySelectorAll('[data-testid^="ext-mcp-row-"]').length === 1,
    );
    await page.getByRole("button", { name: "全部", exact: true }).click();

    // Toggle & Align & Create via Drawer
    await page.getByTestId("ext-mcp-toggle-docs-mcp-codex").click();
    await page.getByRole("button", { name: "对齐 Docs & Knowledge Server" }).click();
    await page.getByTestId("ext-mcp-add-btn").click();
    await page.getByRole("dialog").waitFor();
    if (theme === "light") {
      const drawerShot = path.join(screenshotDir, "mcp-drawer-light.png");
      await page.screenshot({ path: drawerShot });
      savedScreenshots.push(drawerShot);
    }
    await page.getByLabel("常用模板").selectOption("context7");
    await page.getByRole("button", { name: "保存并同步", exact: true }).click();
    await page.getByTestId("ext-mcp-row-context7").waitFor();

    // Edit existing MCP
    await page.getByRole("button", { name: "编辑 Context7" }).click();
    await page.getByRole("dialog").waitFor();
    await page.getByLabel("MCP 显示名称").fill("Context7 Docs");
    await page.getByRole("button", { name: "保存并同步", exact: true }).click();
    await page.getByText("Context7 Docs").waitFor();

    // Backup export drawer
    await page.getByRole("button", { name: "更多", exact: true }).click();
    await page.getByRole("menuitem", { name: "导出 JSON 备份", exact: true }).click();
    await page.getByRole("dialog", { name: "导出 JSON 备份" }).waitFor();
    await page.keyboard.press("Escape");
    await page.getByRole("dialog").waitFor({ state: "detached" });

    // 2. Skills Tab
    await page.getByTestId("ext-hub-tab-skills").click();
    await page.getByTestId("ext-skill-row-code-review").waitFor();
    await page.getByTestId("ext-system-skill-pdf").waitFor();
    await assertCleanLayout(page, `${theme}-skills`);
    const skillsShot = path.join(screenshotDir, `skills-${theme}.png`);
    await page.screenshot({ path: skillsShot });
    savedScreenshots.push(skillsShot);

    // Search & Toggle & System block collapse
    await page.getByTestId("ext-skills-search").fill("发布检查");
    await page.waitForFunction(
      () => document.querySelectorAll('[data-testid^="ext-skill-row-"]').length === 1,
    );
    await page.getByTestId("ext-skills-search").fill("");
    await page.getByTestId("ext-skill-code-review-codex").click();
    await page.getByTestId("ext-system-skill-toggle").click();
    await page.getByTestId("ext-system-skill-pdf").waitFor({ state: "detached" });
    await page.getByTestId("ext-system-skill-toggle").click();
    await page.getByTestId("ext-system-skill-pdf").waitFor();

    // Import local skill drawer
    await page.getByTestId("ext-skills-import-btn").click();
    await page.getByRole("dialog", { name: "导入技能" }).waitFor();
    await page.getByRole("tab", { name: "本地目录", exact: true }).click();
    await page.getByPlaceholder("包含 SKILL.md 的目录").fill("~/dev/my-skill");
    await page.getByTestId("ext-skills-import-confirm").click();
    await page.getByTestId("ext-skill-row-local-imported").waitFor();

    // Discover subtab & install
    await page.getByTestId("ext-skills-subtab-discover").click();
    await page.getByRole("button", { name: "拉取技能", exact: true }).click();
    await page.getByRole("heading", { name: "Auto QA Runner", exact: true }).waitFor();
    if (theme === "light") {
      const discoverShot = path.join(screenshotDir, "skills-discover-light.png");
      await page.screenshot({ path: discoverShot });
      savedScreenshots.push(discoverShot);
    }
    await page.getByRole("button", { name: "安装", exact: true }).first().click();

    // 3. Plugins Tab
    await page.getByTestId("ext-hub-tab-plugins").click();
    await page.getByText("Git Lens Assistant", { exact: true }).waitFor();
    await assertCleanLayout(page, `${theme}-plugins`);
    const pluginsShot = path.join(screenshotDir, `plugins-${theme}.png`);
    await page.screenshot({ path: pluginsShot });
    savedScreenshots.push(pluginsShot);

    // Search & toggle plugin
    await page.getByTestId("ext-plugins-search").fill("Git Lens");
    assert.equal(await page.getByTestId("ext-plugin-card").count(), 1);
    await page.getByTestId("ext-plugins-search").fill("");
    await page.getByRole("switch", { name: "停用 Git Lens Assistant" }).click();
    await page.getByRole("switch", { name: "启用 Git Lens Assistant" }).waitFor();

    // Discover & install
    await page.getByTestId("ext-plugins-subtab-discover").click();
    await page.getByText("SQL Explorer", { exact: true }).waitFor();
    await page.getByRole("button", { name: "安装", exact: true }).click();
    await page.getByTestId("ext-plugins-notice").waitFor();

    // Marketplaces drawer add & remove
    await page.getByTestId("ext-plugins-subtab-marketplaces").click();
    await page.getByTestId("ext-plugins-market-btn").click();
    await page.getByRole("textbox", { name: "市场来源" }).fill("shiroha/plugins");
    await page.getByRole("dialog").getByRole("button", { name: "添加市场", exact: true }).click();
    await page.getByRole("heading", { name: "custom-market", exact: true }).waitFor();

    // Antigravity platform switch & unsupported CLI on Codex
    await page.getByTestId("ext-plugins-platform-antigravity").click();
    await page.getByText("Antigravity Sync", { exact: true }).waitFor();
    assert.equal(await page.getByTestId("ext-plugins-subtab-marketplaces").isDisabled(), true);

    await page.evaluate(() => window.__NO_CLI_PLATFORMS__.push("codex"));
    await page.getByTestId("ext-plugins-platform-codex").click();
    await page.getByTestId("ext-plugins-empty-unsupported").waitFor();

    // 4. Prompts Tab
    await page.getByTestId("ext-hub-tab-prompts").click();
    await page.getByTestId("ext-prompts-editor").waitFor();
    await assertCleanLayout(page, `${theme}-prompts`);
    const promptsShot = path.join(screenshotDir, `prompts-${theme}.png`);
    await page.screenshot({ path: promptsShot });
    savedScreenshots.push(promptsShot);

    // Edit & dirty guard & save
    await page.getByTestId("ext-prompts-editor").fill("# Updated Rules\n\nZero regressions.");
    await page.getByText("未保存", { exact: true }).waitFor();
    await page.getByTestId("ext-prompts-platform-codex").click();
    await page.getByRole("dialog", { name: "尚有未保存的修改" }).waitFor();
    await page.getByRole("button", { name: "继续编辑", exact: true }).click();
    await page.getByTestId("ext-prompts-save-btn").click();

    // Sync to other platforms
    await page.getByTestId("ext-prompts-sync-other-btn").click();
    await page.getByRole("checkbox", { name: "Codex", exact: true }).check();
    await page.getByRole("button", { name: "同步预设", exact: true }).click();

    // Create new preset drawer
    await page.getByTestId("ext-prompts-new-btn").click();
    await page.getByLabel("新预设名称").fill("E2E Preset");
    await page.getByRole("button", { name: "创建预设", exact: true }).click();
    await page.getByRole("button", { name: "E2E Preset", exact: true }).waitFor();

    // Verify 0 pageerrors
    assert.deepEqual(errors, [], `${theme}: uncaught browser pageerrors`);
    await context.close();
    console.log(
      `PASS [${theme}]: 4 tabs (MCP, Skills, Plugins, Prompts), search/filter, toggles, drawers, backups, 0 pageerror`,
    );
  }

  console.log(`ALL PASS! Screenshots (${savedScreenshots.length}):`);
  for (const shot of savedScreenshots) {
    console.log(`  - ${shot}`);
  }
} finally {
  await browser?.close();
  await server.close();
}
