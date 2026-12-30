import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { chromium } from "playwright";
import { createServer } from "vite";

const fixture = `
  import { useState } from 'react';
  import { createRoot } from 'react-dom/client';
  import './index.css';
  import { api } from './lib/api';
  import { MaxContextLengthCard } from './components/MaxContextLengthCard';
  const catalog = [
    ['gpt-5.5', 'GPT', 'codex', 272000],
    ['claude-haiku-4-5', 'Haiku', 'claude', 200000],
    ['claude-sonnet-5', 'Claude', 'claude', 1000000],
    ['gemini-4-pro', 'Gemini', 'other', 400000],
    ['deepseek-v4.1-flash', 'DeepSeek', 'other', 1000000],
    ['model-' + 'long-name-'.repeat(12), 'Other', 'other', 262144],
  ].map(([id, family, series, maxWindow]) => ({ id, family, displayName: id, series, maxWindow, defaultWindow: Math.min(maxWindow, 400000) }));
  window.loads = 0;
  window.saves = [];
  api.listContextModels = async () => {
    window.loads++;
    if (window.offline) throw new Error('offline');
    return catalog;
  };
  function Fixture() {
    const [state, setState] = useState({});
    return <main style={{ padding: 18, height: '100vh', overflow: 'auto' }}>
      <MaxContextLengthCard savedMaxContextWindow={state.maxContextWindow}
        seriesOverrides={state.seriesOverrides} modelOverrides={state.modelOverrides}
        disabled={false} onSavePatch={async patch => {
          if (window.failSave) throw new Error('save failed');
          window.saves.push(patch);
          window.saved = { ...state, ...patch };
          setState(window.saved);
          return { failures: window.failures ?? {}, codexUpdated: !window.failures?.codex };
        }} />
    </main>;
  }
  createRoot(document.getElementById('root')).render(<Fixture />);
`;

const output = "src-tauri/target/context-ui";
await mkdir(output, { recursive: true });
const server = await createServer({
  server: { port: 0, strictPort: false, hmr: false },
  plugins: [{
    name: "context-settings-fixture",
    enforce: "pre",
    load(id) { if (id.endsWith("/src/main.tsx")) return fixture; },
  }],
});
let browser;
try {
  await server.listen();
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
  for (const [width, height] of [[820, 650], [720, 560]]) {
    for (const theme of ["light", "dark"]) {
      const page = await browser.newPage({ viewport: { width, height }, colorScheme: theme });
      page.setDefaultTimeout(6500);
      const errors = [];
      page.on("pageerror", error => errors.push(error.message));
      await page.goto(server.resolvedUrls.local[0]);
      await page.evaluate(value => { document.documentElement.dataset.theme = value; }, theme);
      const card = page.getByTestId("settings-max-context-card");
      const button = name => page.getByRole("button", { name, exact: true });
      const choose = (group, name) => page.getByRole("radiogroup", { name: group })
        .getByRole("radio", { name, exact: true }).click();
      const toggle = page.getByRole("button", { name: /按模型单独配置/ });
      const dialog = page.getByRole("dialog");
      const checkLayout = async scene => {
        await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
        const overflow = await card.evaluate(root => [...root.querySelectorAll("div, button, span, dialog")]
          .filter(node => node.clientWidth > 0 && node.scrollWidth > node.clientWidth + 1)
          .map(node => node.className));
        assert.deepEqual(overflow, [], `${theme} ${width} ${scene}: ${overflow.join(", ")}`);
        if (await dialog.isVisible()) {
          const box = await dialog.boundingBox();
          assert(box.x >= 0 && box.y >= 0 && box.x + box.width <= width && box.y + box.height <= height);
        }
        await page.screenshot({ path: `${output}/${theme}-${width}-${scene}.png` });
      };
      await toggle.waitFor();
      assert.equal(await toggle.getAttribute("aria-expanded"), "false");
      assert.match(await toggle.innerText(), /未覆盖/);
      assert.equal(await page.evaluate(() => window.loads), 0);
      await checkLayout("collapsed");
      await toggle.click();
      await choose("Codex 系列上下文上限", "400K");
      await choose("Claude 系列上下文上限", "600K");
      await button("添加模型覆盖").click();
      await dialog.getByRole("textbox", { name: "搜索模型" }).fill("SONNET");
      await dialog.getByText("claude-sonnet-5").click();
      await choose("单模型上下文上限", "1M");
      assert.match(await dialog.innerText(), /高消耗/);
      await checkLayout("add");
      await button("添加覆盖").click();
      await dialog.waitFor({ state: "hidden" });
      assert.equal(await page.evaluate(() => window.saved.modelOverrides["claude-sonnet-5"]), 1000000);
      assert.match(await toggle.innerText(), /已覆盖 2 个系列、1 个模型/);
      await toggle.click();
      await toggle.getByTestId("ctx-model-high").waitFor();
      await checkLayout("high-collapsed");
      await toggle.click();
      await checkLayout("expanded");
      await choose("其他模型上下文上限", "自定义");
      await page.getByLabel("自定义数值", { exact: true }).fill("1200");
      assert(await button("应用").isDisabled());
      await checkLayout("invalid");
      await button("设为 1M").click();
      await button("应用").click();
      await choose("其他模型上下文上限", "跟随全局");
      assert.equal(await page.evaluate(() => window.saved.seriesOverrides.other), undefined);
      await button("添加模型覆盖").click();
      assert(await dialog.getByRole("button", { name: /claude-sonnet-5/ }).isDisabled());
      await dialog.getByText("gpt-5.5").click();
      assert(await dialog.getByRole("radio", { name: "400K" }).isDisabled());
      await choose("单模型上下文上限", "自定义");
      await dialog.getByLabel("自定义数值").fill("500");
      assert(await button("添加覆盖").isDisabled());
      await checkLayout("model-limit");
      await button("设为 272K").click();
      await button("添加覆盖").click();
      await button("编辑 gpt-5.5").click();
      await choose("单模型上下文上限", "128K");
      await page.evaluate(() => { window.failSave = true; });
      await button("保存修改").click();
      await dialog.getByRole("alert").waitFor();
      assert.equal(await page.evaluate(() => window.saved.modelOverrides["gpt-5.5"]), 272000);
      await page.evaluate(() => { window.failSave = false; });
      await button("保存修改").click();
      await dialog.waitFor({ state: "hidden" });
      assert.equal(await page.evaluate(() => window.saved.modelOverrides["gpt-5.5"]), 128000);
      await button("编辑 gpt-5.5").click();
      await choose("单模型上下文上限", "自定义");
      await dialog.getByLabel("自定义数值").fill("64");
      assert.match(await dialog.innerText(), /模型目录 64K.*autoCompactWindow.*100K/);
      await page.evaluate(() => { window.failures = { codex: '缺少当前账号的模型目录', workbuddy: '目录不可写' }; });
      await button("保存修改").click();
      await dialog.waitFor({ state: "hidden" });
      const alert = card.getByRole("alert");
      await alert.waitFor();
      assert.match(await alert.innerText(), /设置已保存，部分客户端未同步/);
      assert.match(await alert.innerText(), /WorkBuddy：目录不可写/);
      assert.match(await alert.innerText(), /Codex：缺少当前账号的模型目录/);
      assert.equal(await page.evaluate(() => window.saved.modelOverrides["gpt-5.5"]), 64000);
      assert.equal(await card.getByTestId("ctx-inline-saved").count(), 0);
      assert.doesNotMatch(await card.innerText(), /已生效|重启 Codex/);
      await checkLayout("partial");
      await page.evaluate(() => { window.failures = { claude: '60 个键位不足' }; });
      await button("重试同步").click();
      await alert.getByText(/Claude：60 个键位不足/).waitFor();
      assert.match(await card.innerText(), /重启 Codex 后生效/);
      assert.equal(await card.getByTestId("ctx-inline-saved").count(), 0);
      await page.evaluate(() => { window.failures = {}; });
      await button("重试同步").click();
      await alert.waitFor({ state: "hidden" });
      await card.getByTestId("ctx-inline-saved").waitFor();
      const attempts = await page.evaluate(() => window.saves.slice(-3));
      assert.deepEqual(attempts, Array(3).fill(attempts[0]));
      assert.match(await card.innerText(), /模型目录 64K.*autoCompactWindow.*100K/);
      await button("移除 gpt-5.5").click();
      await button("移除 claude-sonnet-5").click();
      await toggle.click();
      assert.equal(await toggle.getByTestId("ctx-model-high").count(), 0);
      await toggle.click();
      assert.deepEqual(await page.evaluate(() => window.saved.modelOverrides), {});
      await choose("最大上下文长度档位", "600K");
      assert.equal(await card.getByText("高消耗提醒：").count(), 1);
      await toggle.click();
      await page.evaluate(() => { window.offline = true; });
      await toggle.click();
      await button("目录不可用，重试").waitFor();
      await page.evaluate(() => { window.offline = false; });
      await button("目录不可用，重试").click();
      await button("添加模型覆盖").click();
      await page.keyboard.press("Escape");
      await dialog.waitFor({ state: "hidden" });
      assert.deepEqual(errors, []);
      console.log(`Context settings: ${theme} ${width}x${height} passed`);
      await page.close();
    }
  }
} finally {
  await browser?.close();
  await server.close();
}
