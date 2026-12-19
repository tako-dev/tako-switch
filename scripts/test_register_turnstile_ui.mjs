import assert from "node:assert/strict";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));

async function loadChromium() {
  const customModule = process.env.PLAYWRIGHT_MODULE;
  const mod = customModule
    ? await import(pathToFileURL(path.resolve(customModule)).href)
    : await import("playwright");
  return mod.chromium;
}

async function launchBrowser(chromium) {
  const candidates = [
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

const BASE_ORIGIN = "https://tako.example.com";
const EVIL_ORIGIN = "https://evil.example.com";

function installRegisterMock() {
  const BASE_ORIGIN = "https://tako.example.com";
  const calls = [];
  const openUrls = [];
  window.__REGISTER_CALLS__ = calls;
  window.__OPEN_URLS__ = openUrls;
  const clone = (v) => JSON.parse(JSON.stringify(v));

  const account = {
    loggedIn: false,
    baseUrl: BASE_ORIGIN,
    maskedKey: null,
    userName: null,
    planName: null,
    walletRemain: null,
    walletUsed: null,
    walletRemainUsd: null,
    walletUsedUsd: null,
    quota: null,
    growthSupported: true,
    error: null,
  };
  const registeredAccount = {
    ...account,
    loggedIn: true,
    maskedKey: "cr_test…9999",
    userName: "NewUser",
  };

  const state = {
    baseUrl: BASE_ORIGIN,
    manifestUrl: `${BASE_ORIGIN}/manifest.json`,
    fallbackManifestUrl: `${BASE_ORIGIN}/manifest.json`,
    autoCheckUpdates: false,
    preferChineseUi: true,
    showTrayBalance: true,
    bypassSystemProxy: true,
    telemetryEnabled: false,
    autoLaunchAtLogin: false,
    themePref: "light",
    uiDensity: "compact",
    homeEntryView: "desktop",
    homeEntryOrder: ["desktop", "cli", "ide"],
    desktopAppOrder: [],
    idePluginOrder: [],
    selectedIdeEditor: null,
    uiMode: "developer",
    uiModeSelected: true,
    explicitOfficialApps: [],
    mcp: {
      image: true,
      video: true,
      audio: true,
      search: true,
      consult: true,
      webPage: false,
      outputDir: "/tmp/tako-media",
      consultModel: "gemini-4-neon",
    },
  };

  const registerRequirements = {
    registerEnabled: true,
    passwordRegisterEnabled: true,
    emailVerification: true,
    turnstileCheck: true,
    turnstileSiteKey: "0x4AAAAAAAtestsitekey",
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
            account,
            state,
            apps: [],
            cachedManifest: null,
            localGatewayHealthy: true,
            localGatewayUrl: "http://127.0.0.1:18419",
            appVersion: "9.9.9-test",
            os: "macos",
            uiPatchPrompts: [],
          });
        case "get_running_states":
          return {};
        case "get_register_requirements":
          return clone(registerRequirements);
        case "get_install_invite_code":
          return null;
        case "detect_invite_hint":
          return {
            matched: true,
            autoApply: true,
            code: "FRIEND42",
            source: "ip_hint",
            trialUsd: "5",
          };
        case "read_clipboard_invite_code":
          return null;
        case "send_register_verification_code":
          if (!args.turnstileToken) {
            throw "missing turnstile token";
          }
          return null;
        case "register_account":
          return clone(registeredAccount);
        case "open_url":
          openUrls.push(String(args.url));
          return null;
        case "sync_window_theme":
          return null;
        default:
          return null;
      }
    },
  };
}

// 与生产后端 /desktop/turnstile 相同的静默骨架：页面本身不主动发任何消息，
// 所有 verify/expire/error/disabled 事件都由测试通过 frame.evaluate 在
// iframe 内部真实执行 parent.postMessage —— 与生产路径完全一致：
// ev.source 指向验证 iframe 的 contentWindow，ev.origin 是 iframe 的 https 源。
const SILENT_FRAME_BODY =
  "<!doctype html><html><body>turnstile silent fixture frame</body></html>";

// 在指定 iframe 内真实执行跨源 postMessage（与后端模板 notify() 完全同构）。
function emitFromFrame(frame, event, token = "") {
  return frame.evaluate(
    ([evt, tok]) => {
      window.parent.postMessage(
        { source: "tako-desktop-turnstile", event: evt, token: tok },
        "*",
      );
    },
    [event, token],
  );
}

// 验证 iframe 的 URL 带 ?k=<generation>，按代数精确定位当前这一帧，
// 规避 key 重挂载后旧 frame 对象短暂的歧义窗口；同时等到 iframe 的
// JS 执行上下文真正可用，规避 evaluate 撞上导航中瞬时上下文的竞态。
async function waitForTurnstileFrame(page, generation, timeoutMs = 8000) {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const frame = page
      .frames()
      .find((f) => f.url().includes(`/desktop/turnstile?k=${generation}`));
    if (frame) {
      try {
        await frame.evaluate(() => true);
        return frame;
      } catch {
        // execution context not ready yet — keep polling
      }
    }
    if (Date.now() > deadline) {
      throw new Error(
        `turnstile frame generation ${generation} did not appear within ${timeoutMs}ms`,
      );
    }
    await page.waitForTimeout(50);
  }
}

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

  async function openRegisterModal({ frameMode, viewport }) {
    const context = await browser.newContext({
      viewport: viewport ?? { width: 820, height: 720 },
    });
    const page = await context.newPage();
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    await page.addInitScript(installRegisterMock);
    let frameRequests = 0;
    if (frameMode === "hang") {
      // 黑洞路由：永不响应也不失败，模拟受限网络下的静默挂起——
      // iframe 的 load 事件永不触发，超时检测必须在 pre-load 状态成立。
      await page.route("**/desktop/turnstile**", async (route) => {
        frameRequests += 1;
        await new Promise(() => {});
      });
    } else {
      await page.route("**/desktop/turnstile**", async (route) => {
        frameRequests += 1;
        await route.fulfill({
          status: 200,
          contentType: "text/html; charset=utf-8",
          body: SILENT_FRAME_BODY,
        });
      });
    }
    await page.goto(url, { waitUntil: "domcontentloaded" });
    await page.getByTestId("header-register").click();
    await page.locator('[role="dialog"]').waitFor({ state: "visible", timeout: 10000 });
    await page.getByTestId("turnstile-frame-shell").waitFor({
      state: "visible",
      timeout: 10000,
    });
    const getFrameRequests = () => frameRequests;
    return { context, page, pageErrors, getFrameRequests };
  }

  // =========================================================================
  // A. 加载态 -> 10s 超时失败 -> 显式重试刷新 iframe（iframe 从未 load 的场景）
  // =========================================================================
  {
    const { context, page, pageErrors, getFrameRequests } =
      await openRegisterModal({ frameMode: "hang" });
    assert.equal(
      await page.getByTestId("turnstile-loading").isVisible(),
      true,
      "A1: 初次打开必须显示明确加载态而不是死灰空白",
    );
    assert.equal(getFrameRequests(), 1, "A2: 初次只应加载一次验证 iframe");
    assert.equal(
      await page.getByTestId("turnstile-reload").isVisible(),
      true,
      "A2b: 重新加载验证按钮必须常显，给足用户逃生通道",
    );

    const sendCode = page.getByTestId("send-register-code");
    assert.equal(await sendCode.isDisabled(), true, "A3: 未验证时发送验证码必须置灰");
    assert.equal(
      await sendCode.getAttribute("title"),
      "请先完成下方人机验证",
      "A4: 置灰的发送验证码按钮必须给出清晰短提示",
    );
    assert.equal(
      await page.getByTestId("turnstile-required-hint").isVisible(),
      true,
      "A5: 未验证时必须展示文字提示，避免用户干点没反应",
    );

    await page.getByTestId("turnstile-error").waitFor({
      state: "visible",
      timeout: 14000,
    });
    assert.match(
      (await page.getByTestId("turnstile-error").textContent()) ?? "",
      /人机验证加载失败，可能是网络无法访问验证服务/,
      "A6: 超时后必须解释可能是网络无法访问验证服务",
    );

    await page.getByTestId("turnstile-reload").click();
    assert.equal(
      await page.getByTestId("turnstile-loading").isVisible(),
      true,
      "A7: 点击重新加载后必须恢复明确加载态",
    );
    assert.equal(
      await page.getByTestId("turnstile-error").count(),
      0,
      "A8: 重试时必须立即清掉旧错误遮罩",
    );
    assert.equal(getFrameRequests(), 2, "A9: 重试必须刷新 iframe 重新发起加载");
    assert.deepEqual(pageErrors, [], "A10: 超时/重试流程不得产生页面异常");
    await context.close();
  }

  // =========================================================================
  // B. 兜底按钮自动携带已识别邀请码跳官网注册
  // =========================================================================
  {
    const { context, page, pageErrors } = await openRegisterModal({
      frameMode: "fixture",
    });
    const fallback = page.getByTestId("turnstile-browser-fallback");
    await fallback.waitFor({ state: "visible" });
    assert.match(
      (await fallback.textContent()) ?? "",
      /自动携带邀请码/,
      "B1: 已识别邀请码时兜底按钮必须明示自动携带邀请码",
    );
    await fallback.click();
    const opened = await page.evaluate(() => window.__OPEN_URLS__.at(-1));
    assert.equal(
      opened,
      `${BASE_ORIGIN}/sign-up?aff=FRIEND42`,
      "B2: 浏览器注册兜底必须自动携带已识别邀请码",
    );
    assert.deepEqual(pageErrors, [], "B3: 兜底跳转不得产生页面异常");
    await context.close();
  }

  // =========================================================================
  // C. 真实 iframe postMessage 全流程：verify 解锁 / 发码消耗并刷新 /
  //    已消费 token 重放拒绝 / expire 重锁 / 再次 verify 后注册成功
  // =========================================================================
  {
    const { context, page, pageErrors } = await openRegisterModal({
      frameMode: "fixture",
    });
    await page.locator('input[placeholder="you@example.com"]').fill("new@example.com");

    const sendCode = page.getByTestId("send-register-code");
    assert.equal(await sendCode.isDisabled(), true, "C1: 初始未验证不得发送验证码");

    const frame0 = await waitForTurnstileFrame(page, 0);
    assert.ok(
      frame0.url().startsWith(BASE_ORIGIN),
      "C1b: 验证 iframe 必须承载在配置的后端源上（真实跨源路径）",
    );
    await emitFromFrame(frame0, "verify", "token-one");
    await page.getByTestId("turnstile-verified").waitFor({ state: "visible" });
    assert.equal(
      await sendCode.isDisabled(),
      false,
      "C2: 真实验证 iframe 跨源 postMessage 必须解锁发送验证码",
    );

    await sendCode.click();
    await page.waitForFunction(
      () =>
        window.__REGISTER_CALLS__.some(
          (c) =>
            c.command === "send_register_verification_code" &&
            c.args.email === "new@example.com" &&
            c.args.turnstileToken === "token-one",
        ),
      undefined,
      { timeout: 5000 },
    );
    assert.equal(
      await sendCode.isDisabled(),
      true,
      "C3: Turnstile token 单次消耗后必须重新加载并再次置灰",
    );

    // 消耗触发了重新加载（k=1 新一代 iframe）；在新一代合法 iframe 上重放
    // 已消费的 token-one —— 即使来源窗口完全合法也必须被一次性语义拒绝。
    const frame1 = await waitForTurnstileFrame(page, 1);
    await emitFromFrame(frame1, "verify", "token-one");
    await page.waitForTimeout(400);
    assert.equal(
      await sendCode.isDisabled(),
      true,
      "C4: 已消费 token 的重放必须被忽略，即便来自新一代合法 iframe",
    );
    assert.equal(
      await page.getByTestId("turnstile-verified").count(),
      0,
      "C4b: 重放的已消费 token 不得把界面带入已通过状态",
    );

    await emitFromFrame(frame1, "verify", "token-two");
    await page.getByTestId("turnstile-verified").waitFor({ state: "visible" });
    await emitFromFrame(frame1, "expire");
    assert.equal(
      await sendCode.isDisabled(),
      true,
      "C5: token 过期后必须立即重新锁定按钮",
    );

    await emitFromFrame(frame1, "verify", "token-three");
    await page.getByTestId("turnstile-verified").waitFor({ state: "visible" });
    assert.equal(
      await page.locator('input[placeholder="用于登录 Tako"]').count(),
      0,
      "C5b: 注册弹窗不应再展示用户名输入框",
    );
    await page.locator('input[placeholder="至少 8 位"]').fill("passw0rd123");
    await page.locator('input[placeholder="6 位验证码"]').fill("123456");
    await page.getByTestId("register-submit").click();
    await page.waitForFunction(
      () =>
        window.__REGISTER_CALLS__.some(
          (c) =>
            c.command === "register_account" &&
            !("username" in c.args) &&
            c.args.email === "new@example.com" &&
            c.args.verificationCode === "123456" &&
            c.args.affCode === "FRIEND42" &&
            c.args.turnstileToken === "token-three",
        ),
      undefined,
      { timeout: 5000 },
    );
    await page.getByTestId("turnstile-frame-shell").waitFor({
      state: "detached",
      timeout: 5000,
    });
    assert.deepEqual(pageErrors, [], "C6: 验证与注册流程不得产生页面异常");
    await context.close();
  }

  // =========================================================================
  // D. ev.source 身份校验：同源诱骗 iframe / 异源诱骗 iframe /
  //    synthetic dispatchEvent（伪造 origin 字符串）一律拒绝；
  //    真实验证 iframe 的消息作为阳性对照必须放行。
  // =========================================================================
  {
    const { context, page, pageErrors } = await openRegisterModal({
      frameMode: "fixture",
    });
    await page.locator('input[placeholder="you@example.com"]').fill("d@example.com");
    const sendCode = page.getByTestId("send-register-code");

    // 阳性对照先行：真实验证 iframe 的跨源消息必须解锁。
    const frame0 = await waitForTurnstileFrame(page, 0);
    await emitFromFrame(frame0, "verify", "d-valid-token");
    await page.getByTestId("turnstile-verified").waitFor({ state: "visible" });
    assert.equal(
      await sendCode.isDisabled(),
      false,
      "D1: 真实验证 iframe 的消息必须放行（阳性对照）",
    );
    await emitFromFrame(frame0, "expire");
    await page.getByTestId("turnstile-required-hint").waitFor({ state: "visible" });

    // 诱骗页面：与后端同路径但位于 /desktop/decoy，持续向外 postMessage。
    const decoyBody = `<!doctype html><html><body>decoy<script>
      const post = () => {
        try {
          parent.postMessage(
            { source: "tako-desktop-turnstile", event: "verify", token: "decoy-token" },
            "*",
          );
        } catch (err) { /* ignore */ }
      };
      post();
      for (const t of [150, 400, 800, 1300]) setTimeout(post, t);
    </script></body></html>`;
    await page.route("**/desktop/decoy**", async (route) => {
      await route.fulfill({
        status: 200,
        contentType: "text/html; charset=utf-8",
        body: decoyBody,
      });
    });

    // D2: 同源诱骗 iframe —— ev.origin 与真实验证消息完全相同（都是后端源），
    // 唯一区别是发送窗口不是验证 iframe，必须被 ev.source 身份校验拒绝。
    await page.evaluate((base) => {
      const decoy = document.createElement("iframe");
      decoy.src = `${base}/desktop/decoy`;
      decoy.style.width = "1px";
      decoy.style.height = "1px";
      document.body.appendChild(decoy);
    }, BASE_ORIGIN);
    await page.waitForTimeout(1600);
    assert.equal(
      await sendCode.isDisabled(),
      true,
      "D2: 同源但非验证 iframe 的诱骗消息必须被 ev.source 身份校验拒绝",
    );
    assert.equal(
      await page.getByTestId("turnstile-verified").count(),
      0,
      "D2b: 同源诱骗 iframe 不得把界面带入已通过状态",
    );

    // D3: 异源诱骗 iframe —— origin 是外部域，双重校验都必须拒绝。
    await page.evaluate((evil) => {
      const decoy = document.createElement("iframe");
      decoy.src = `${evil}/desktop/decoy`;
      decoy.style.width = "1px";
      decoy.style.height = "1px";
      document.body.appendChild(decoy);
    }, EVIL_ORIGIN);
    await page.waitForTimeout(1600);
    assert.equal(
      await sendCode.isDisabled(),
      true,
      "D3: 异源诱骗 iframe 的消息必须被拒绝",
    );

    // D4: synthetic dispatchEvent 伪造 origin 字符串（含精确后端源与
    // 前缀蹲守域名）。真实 postMessage 的 WindowProxy 无法伪造，合成事件
    // ev.source 恒为 null，无论 origin 字符串写什么都必须被拒绝。
    for (const forgedOrigin of [
      BASE_ORIGIN,
      `${BASE_ORIGIN}.evil.com`,
      "null",
      "",
    ]) {
      await page.evaluate((originValue) => {
        window.dispatchEvent(
          new MessageEvent("message", {
            data: {
              source: "tako-desktop-turnstile",
              event: "verify",
              token: `forged-${originValue}`,
            },
            origin: originValue,
          }),
        );
      }, forgedOrigin);
      await page.waitForTimeout(150);
      assert.equal(
        await sendCode.isDisabled(),
        true,
        `D4: synthetic 伪造 origin ${JSON.stringify(forgedOrigin)} 的消息必须被拒绝`,
      );
      assert.equal(
        await page.getByTestId("turnstile-verified").count(),
        0,
        `D4b: synthetic 伪造 origin ${JSON.stringify(forgedOrigin)} 不得显示已通过`,
      );
    }

    // D5: 全部伪造攻击被拒绝后，真实验证 iframe 的消息仍然必须放行，
    // 证明拒绝逻辑没有误伤生产路径。
    await emitFromFrame(frame0, "verify", "d-final-token");
    await page.getByTestId("turnstile-verified").waitFor({ state: "visible" });
    assert.equal(
      await sendCode.isDisabled(),
      false,
      "D5: 伪造攻击拦截后真实验证 iframe 的消息仍必须放行",
    );
    assert.deepEqual(pageErrors, [], "D6: 身份校验流程不得产生页面异常");
    await context.close();
  }

  // =========================================================================
  // E. iframe 已 load 但迟迟未验证（如交互式挑战）—— 10s 超时不得用失败
  //    遮罩盖住已画出的验证框，迟到/晚完成的 verify 仍必须放行。
  // =========================================================================
  {
    const { context, page, pageErrors } = await openRegisterModal({
      frameMode: "fixture",
    });
    await page.locator('input[placeholder="you@example.com"]').fill("e@example.com");
    const sendCode = page.getByTestId("send-register-code");
    const frame0 = await waitForTurnstileFrame(page, 0);

    // iframe 已 load：加载骨架必须让位，不能在已画出的验证框上继续转圈。
    await page.waitForFunction(
      () => !document.querySelector('[data-testid="turnstile-loading"]'),
      undefined,
      { timeout: 5000 },
    );

    // 静默等待超过 10s 超时窗口：验证框绝不能被失败提示干扰，
    // 且不得出现任何 error 提示（iframe 已 load，用户可能正在做交互验证）。
    await page.waitForTimeout(11000);
    assert.equal(
      await page.getByTestId("turnstile-error").count(),
      0,
      "E1: iframe 已 load 后 10s 超时不得显示失败提示",
    );
    assert.equal(
      await page.getByTestId("turnstile-reload").isVisible(),
      true,
      "E2: 等待期间重新加载验证按钮必须常显可用",
    );

    // 用户在第 11 秒才完成验证 —— 迟到的 verify 必须正常解锁。
    await emitFromFrame(frame0, "verify", "late-token");
    await page.getByTestId("turnstile-verified").waitFor({ state: "visible" });
    assert.equal(
      await sendCode.isDisabled(),
      false,
      "E3: iframe 加载完成后迟到的 verify 必须正常解锁发送验证码",
    );
    assert.deepEqual(pageErrors, [], "E4: 静默等待与迟到验证不得产生页面异常");
    await context.close();
  }

  // =========================================================================
  // F. 备用滑块降级时 iframe 必须按后端 resize 握手长高：
  //    滑块拼图需要远大于紧凑验证框的纵向空间，iframe 固定 70px 会把滑块
  //    整体裁掉，用户根本看不到也拖不到。resize 消息必须来自合法验证
  //    iframe，且高度需收敛在安全区间。
  // =========================================================================
  {
    const { context, page, pageErrors } = await openRegisterModal({
      frameMode: "fixture",
    });
    const frame0 = await waitForTurnstileFrame(page, 0);
    const shell = page.getByTestId("turnstile-frame-shell");
    const iframeBox = async () =>
      page
        .locator('iframe[title="Cloudflare Turnstile"]')
        .evaluate((el) => el.getBoundingClientRect().height);

    assert.equal(
      await iframeBox(),
      70,
      "F1: 紧凑验证框初始高度必须保持 70px",
    );

    // 合法 iframe 通知降级滑块所需高度 —— 宿主必须长高。
    await frame0.evaluate(() => {
      window.parent.postMessage(
        { source: "tako-desktop-turnstile", event: "resize", height: 236 },
        "*",
      );
    });
    await page.waitForFunction(
      () =>
        document
          .querySelector('iframe[title="Cloudflare Turnstile"]')
          ?.getBoundingClientRect().height === 236,
      undefined,
      { timeout: 5000 },
    );
    assert.ok(
      await shell.isVisible(),
      "F2: 降级 resize 后验证外壳仍必须可见",
    );

    // 恶意/异常高度必须收敛在安全区间，不允许撑爆弹窗。
    await frame0.evaluate(() => {
      window.parent.postMessage(
        { source: "tako-desktop-turnstile", event: "resize", height: 2000 },
        "*",
      );
    });
    await page.waitForFunction(
      () =>
        document
          .querySelector('iframe[title="Cloudflare Turnstile"]')
          ?.getBoundingClientRect().height === 320,
      undefined,
      { timeout: 5000 },
    );
    assert.equal(
      await iframeBox(),
      320,
      "F3: 超大 resize 高度必须被钳制到 320px 上限",
    );

    // 下界钳制：低于滑块拼图最小可用高度的一律抬到 48px。
    await frame0.evaluate(() => {
      window.parent.postMessage(
        { source: "tako-desktop-turnstile", event: "resize", height: 10 },
        "*",
      );
    });
    await page.waitForFunction(
      () =>
        document
          .querySelector('iframe[title="Cloudflare Turnstile"]')
          ?.getBoundingClientRect().height === 48,
      undefined,
      { timeout: 5000 },
    );
    assert.equal(
      await iframeBox(),
      48,
      "F4: 过小 resize 高度必须被钳制到 48px 下限",
    );

    // 非数值 height（含布尔 true —— Number(true) 会强转 1 的陷阱）必须被忽略。
    for (const bogus of [true, "abc", null, undefined, NaN, Infinity, 0, -10]) {
      await frame0.evaluate((value) => {
        window.parent.postMessage(
          { source: "tako-desktop-turnstile", event: "resize", height: value },
          "*",
        );
      }, bogus);
    }
    await page.waitForTimeout(300);
    assert.equal(
      await iframeBox(),
      48,
      "F5: 布尔/字符串/null/NaN/Infinity/非正数 resize 高度必须全部被忽略",
    );

    // synthetic dispatchEvent 伪造的 resize（ev.source === null）必须被拒绝。
    await frame0.evaluate(() => {
      window.parent.postMessage(
        { source: "tako-desktop-turnstile", event: "resize", height: 236 },
        "*",
      );
    });
    await page.waitForFunction(
      () =>
        document
          .querySelector('iframe[title="Cloudflare Turnstile"]')
          ?.getBoundingClientRect().height === 236,
      undefined,
      { timeout: 5000 },
    );
    await page.evaluate(() => {
      window.dispatchEvent(
        new MessageEvent("message", {
          data: { source: "tako-desktop-turnstile", event: "resize", height: 320 },
        }),
      );
    });
    await page.waitForTimeout(200);
    assert.equal(
      await iframeBox(),
      236,
      "F6: synthetic dispatchEvent 伪造的 resize 必须被拒绝",
    );

    // 重新加载验证必须把高度复位回紧凑的 70px，并挂载新一代 iframe。
    await page.getByTestId("turnstile-reload").click();
    await page.waitForFunction(
      () =>
        document
          .querySelector('iframe[title="Cloudflare Turnstile"]')
          ?.getBoundingClientRect().height === 70,
      undefined,
      { timeout: 5000 },
    );
    await waitForTurnstileFrame(page, 1);
    assert.equal(
      await iframeBox(),
      70,
      "F7: 重新加载验证后高度必须复位到 70px 且不被旧 resize 残留污染",
    );
    assert.deepEqual(pageErrors, [], "F8: resize 握手不得产生页面异常");
    await context.close();
  }

  // =========================================================================
  // G. 真实桌面窗口尺寸（默认 820x650 / 最小 720x560）下弹窗必须自适应滚动：
  //    降级滑块把验证框撑到 236px（或恶意上限 320px）后，弹窗本身不得溢出
  //    视口，关闭按钮、滑块区域与注册提交按钮必须能通过滚动触达。
  // =========================================================================
  for (const [label, viewport] of [
    ["默认窗口 820x650", { width: 820, height: 650 }],
    ["最小窗口 720x560", { width: 720, height: 560 }],
  ]) {
    const { context, page, pageErrors } = await openRegisterModal({
      frameMode: "fixture",
      viewport,
    });
    const frame0 = await waitForTurnstileFrame(page, 0);
    const dialog = page.locator('[role="dialog"]');
    const closeBtn = page.getByRole("button", { name: "关闭弹窗" });
    const submitBtn = page.getByTestId("register-submit");
    const shell = page.getByTestId("turnstile-frame-shell");

    const expectReachable = async (locator, what, tag) => {
      await locator.scrollIntoViewIfNeeded();
      const box = await locator.boundingBox();
      assert.ok(box, `${tag}: ${what} 必须存在于布局中`);
      assert.ok(
        box.y >= -1 && box.y + box.height <= viewport.height + 1,
        `${tag}: ${what} 滚动后必须完全落在 ${viewport.height}px 视口内（实测 y=${box.y?.toFixed(1)}..${(box.y + box.height).toFixed(1)}）`,
      );
    };
    const expectDialogBounded = async (tag) => {
      const box = await dialog.boundingBox();
      assert.ok(box, `${tag}: 注册弹窗必须存在于布局中`);
      assert.ok(
        box.height <= viewport.height + 1,
        `${tag}: 弹窗高度不得超过视口（实测 ${box.height.toFixed(1)} > ${viewport.height}）`,
      );
      assert.ok(
        box.y >= -1,
        `${tag}: 弹窗顶部不得溢出视口（实测 top=${box.y.toFixed(1)}）`,
      );
    };

    // 紧凑初始态就必须可用 —— 无滑块时也不能溢出。
    await expectDialogBounded(`G-${label}-初始`);
    await expectReachable(closeBtn, "关闭按钮", `G1-${label}-初始`);
    await expectReachable(submitBtn, "注册提交按钮", `G2-${label}-初始`);

    // 降级滑块长高到 236px：弹窗靠内部滚动吸收增量，不得撑破窗口。
    await frame0.evaluate(() => {
      window.parent.postMessage(
        { source: "tako-desktop-turnstile", event: "resize", height: 236 },
        "*",
      );
    });
    await page.waitForFunction(
      () =>
        document
          .querySelector('iframe[title="Cloudflare Turnstile"]')
          ?.getBoundingClientRect().height === 236,
      undefined,
      { timeout: 5000 },
    );
    await expectDialogBounded(`G-${label}-resize236`);
    await expectReachable(closeBtn, "关闭按钮", `G3-${label}-resize236`);
    await expectReachable(shell, "验证框外壳", `G4-${label}-resize236`);
    await expectReachable(submitBtn, "注册提交按钮", `G5-${label}-resize236`);
    // 滚动触达后必须真的能点击到：提交按钮中心点不得被遮罩外元素拦截。
    await expectReachable(submitBtn, "注册提交按钮", `G6-${label}-resize236`);
    const hitTest = await submitBtn.evaluate((el) => {
      const rect = el.getBoundingClientRect();
      const hit = document.elementFromPoint(
        rect.left + rect.width / 2,
        rect.top + rect.height / 2,
      );
      return hit === el || el.contains(hit);
    });
    assert.ok(
      hitTest,
      `G7-${label}-resize236: 注册提交按钮滚动入视口后必须可被真实点击命中`,
    );

    // 恶意上限 320px 叠加错误提示（弹窗最大内容量）也必须可滚动触达。
    await frame0.evaluate(() => {
      window.parent.postMessage(
        { source: "tako-desktop-turnstile", event: "resize", height: 320 },
        "*",
      );
    });
    await page.waitForFunction(
      () =>
        document
          .querySelector('iframe[title="Cloudflare Turnstile"]')
          ?.getBoundingClientRect().height === 320,
      undefined,
      { timeout: 5000 },
    );
    await emitFromFrame(frame0, "error");
    await page.getByTestId("turnstile-error").waitFor({ state: "visible" });
    await expectDialogBounded(`G-${label}-resize320+error`);
    await expectReachable(closeBtn, "关闭按钮", `G8-${label}-resize320+error`);
    await expectReachable(submitBtn, "注册提交按钮", `G9-${label}-resize320+error`);
    assert.deepEqual(pageErrors, [], `G10-${label}: 视口回归不得产生页面异常`);
    await context.close();
  }

  console.log("register-turnstile-ui browser regression: PASS");
} finally {
  if (browser) await browser.close();
  await server.close();
}
