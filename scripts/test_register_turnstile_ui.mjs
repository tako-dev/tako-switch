import assert from "node:assert/strict";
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

function postTurnstileMessage(page, origin, event, token = "") {
  return page.evaluate(
    ({ origin: o, event: e, token: t }) => {
      window.dispatchEvent(
        new MessageEvent("message", {
          data: { source: "tako-desktop-turnstile", event: e, token: t },
          origin: o,
        }),
      );
    },
    { origin, event, token },
  );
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

  async function openRegisterModal({ frameMode }) {
    const context = await browser.newContext({
      viewport: { width: 820, height: 720 },
    });
    const page = await context.newPage();
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    await page.addInitScript(installRegisterMock);
    let frameRequests = 0;
    if (frameMode === "hang") {
      await page.route("**/desktop/turnstile**", async (route) => {
        frameRequests += 1;
        await route.abort();
      });
    } else if (frameMode === "posting") {
      await page.route("**/desktop/turnstile**", async (route) => {
        frameRequests += 1;
        await route.fulfill({
          status: 200,
          contentType: "text/html; charset=utf-8",
          body: `<!doctype html><html><body>turnstile posting fixture frame<script>
            // 刻意延迟 2s 再首发：E 场景要求诱骗 iframe 的消息先到、
            // 真实验证 iframe 的消息后到，保证断言窗口确定无竞态。
            const post = () => {
              try {
                parent.postMessage(
                  { source: "tako-desktop-turnstile", event: "verify", token: "real-frame-token" },
                  "*",
                );
              } catch (err) { /* ignore */ }
            };
            setTimeout(post, 2000);
            setTimeout(post, 2600);
            setTimeout(post, 3300);
          </script></body></html>`,
        });
      });
    } else {
      await page.route("**/desktop/turnstile**", async (route) => {
        frameRequests += 1;
        await route.fulfill({
          status: 200,
          contentType: "text/html; charset=utf-8",
          body: "<!doctype html><html><body>turnstile fixture frame</body></html>",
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
  // A. 加载态 -> 10s 超时失败 -> 显式重试刷新 iframe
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
  // C. 校验 origin / verify 解锁 / 发码消耗并刷新 / 再次 verify 后注册成功
  // =========================================================================
  {
    const { context, page, pageErrors } = await openRegisterModal({
      frameMode: "fixture",
    });
    await page.locator('input[placeholder="you@example.com"]').fill("new@example.com");

    const sendCode = page.getByTestId("send-register-code");
    assert.equal(await sendCode.isDisabled(), true, "C1: 初始未验证不得发送验证码");

    await postTurnstileMessage(page, "https://evil.example.com", "verify", "evil-token");
    assert.equal(
      await sendCode.isDisabled(),
      true,
      "C2: 非生产后端 origin 的伪造消息必须被忽略",
    );

    await postTurnstileMessage(page, BASE_ORIGIN, "verify", "token-one");
    await page.getByTestId("turnstile-verified").waitFor({ state: "visible" });
    assert.equal(await sendCode.isDisabled(), false, "C3: 正确 origin 的 verify 必须解锁发送验证码");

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
    await page.getByTestId("turnstile-loading").waitFor({ state: "visible" });
    assert.equal(
      await sendCode.isDisabled(),
      true,
      "C4: Turnstile token 单次消耗后必须重新加载并再次置灰",
    );

    await postTurnstileMessage(page, BASE_ORIGIN, "verify", "token-one");
    assert.equal(
      await sendCode.isDisabled(),
      true,
      "C4b: 旧 iframe 迟到重放的已消费 token 必须被忽略",
    );

    await postTurnstileMessage(page, BASE_ORIGIN, "verify", "token-two");
    await page.getByTestId("turnstile-verified").waitFor({ state: "visible" });
    await postTurnstileMessage(page, BASE_ORIGIN, "expire");
    assert.equal(
      await sendCode.isDisabled(),
      true,
      "C5: token 过期后必须立即重新锁定按钮",
    );

    await postTurnstileMessage(page, BASE_ORIGIN, "verify", "token-three");
    await page.getByTestId("turnstile-verified").waitFor({ state: "visible" });
    await page.locator('input[placeholder="用于登录 Tako"]').fill("newuser");
    await page.locator('input[placeholder="至少 8 位"]').fill("passw0rd123");
    await page.locator('input[placeholder="6 位验证码"]').fill("123456");
    await page.getByTestId("register-submit").click();
    await page.waitForFunction(
      () =>
        window.__REGISTER_CALLS__.some(
          (c) =>
            c.command === "register_account" &&
            c.args.username === "newuser" &&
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
  // D. 生产 WebView 自报 origin 必须放行（macOS tauri://localhost /
  //    Windows http(s)://tauri.localhost / Linux app://localhost），
  //    伪造/前缀蹲守/opaque origin 一律拒绝
  // =========================================================================
  {
    const { context, page, pageErrors } = await openRegisterModal({
      frameMode: "fixture",
    });
    const sendCode = page.getByTestId("send-register-code");
    // 发送验证码按钮同时要求邮箱非空，先填好以隔离出纯验证解锁语义
    await page.locator('input[placeholder="you@example.com"]').fill("d@example.com");
    for (const webviewOrigin of [
      "tauri://localhost",
      "http://tauri.localhost",
      "app://localhost",
    ]) {
      await postTurnstileMessage(page, webviewOrigin, "verify", `wv-${webviewOrigin}`);
      await page.getByTestId("turnstile-verified").waitFor({ state: "visible" });
      assert.equal(
        await sendCode.isDisabled(),
        false,
        `D1: 生产 WebView 自报 origin ${webviewOrigin} 的 verify 必须被放行`,
      );
      await postTurnstileMessage(page, webviewOrigin, "expire");
      await page.getByTestId("turnstile-required-hint").waitFor({ state: "visible" });
    }

    for (const evilOrigin of [
      "https://evil.example.com",
      "https://tako.example.com.evil.com",
      "https://tauri.localhost.evil.com",
      "null",
      "",
    ]) {
      await postTurnstileMessage(page, evilOrigin, "verify", `evil-${evilOrigin}`);
      await page.waitForTimeout(200);
      assert.equal(
        await sendCode.isDisabled(),
        true,
        `D2: 伪造 origin ${JSON.stringify(evilOrigin)} 的 verify 必须被拒绝`,
      );
      assert.equal(
        await page.getByTestId("turnstile-verified").count(),
        0,
        `D2b: 伪造 origin ${JSON.stringify(evilOrigin)} 不得显示已通过`,
      );
    }
    assert.deepEqual(pageErrors, [], "D3: origin 放行/拒绝流程不得产生页面异常");
    await context.close();
  }

  // =========================================================================
  // E. 真实 iframe postMessage 放行 + 同源不同窗口的诱骗 iframe 拒绝
  //    （验证 ev.source 身份校验，而不只看 origin 字符串）
  //    注入顺序刻意倒置：先让诱骗 iframe 持续发消息并证明其无法解锁，
  //    再由真实验证 iframe 的消息解锁，规避任何发信时序竞态。
  // =========================================================================
  {
    const { context, page, pageErrors } = await openRegisterModal({
      frameMode: "posting",
    });
    // 发送验证码按钮同时要求邮箱非空，先填好以隔离出纯验证解锁语义
    await page.locator('input[placeholder="you@example.com"]').fill("e@example.com");
    await page.route("**/desktop/decoy**", async (route) => {
      await route.fulfill({
        status: 200,
        contentType: "text/html; charset=utf-8",
        body: `<!doctype html><html><body>decoy<script>
          const post = () => {
            try {
              parent.postMessage(
                { source: "tako-desktop-turnstile", event: "verify", token: "decoy-token" },
                "*",
              );
            } catch (err) { /* ignore */ }
          };
          post();
          setTimeout(post, 150);
          setTimeout(post, 350);
          setTimeout(post, 700);
        </script></body></html>`,
      });
    });
    // 诱骗 iframe 与真实验证 iframe 同源（ev.origin 与真实验证消息完全相同），
    // 唯一区别是发送窗口不是我们的验证 iframe。
    await page.evaluate((base) => {
      const decoy = document.createElement("iframe");
      decoy.src = `${base}/desktop/decoy`;
      decoy.style.width = "1px";
      decoy.style.height = "1px";
      document.body.appendChild(decoy);
    }, BASE_ORIGIN);
    await page.waitForTimeout(1000);
    const sendCode = page.getByTestId("send-register-code");
    assert.equal(
      await sendCode.isDisabled(),
      true,
      "E1: 同源但非验证 iframe 的诱骗消息必须被 ev.source 身份校验拒绝",
    );
    assert.equal(
      await page.getByTestId("turnstile-verified").count(),
      0,
      "E1b: 诱骗 iframe 不得把界面带入已通过状态",
    );

    // 真实验证 iframe 自己 postMessage 出来的消息（ev.source 指向验证 iframe）
    await page.getByTestId("turnstile-verified").waitFor({
      state: "visible",
      timeout: 8000,
    });
    assert.equal(
      await sendCode.isDisabled(),
      false,
      "E2: 真实验证 iframe 跨源 postMessage 必须解锁发送验证码",
    );
    assert.deepEqual(pageErrors, [], "E3: 真实/诱骗 iframe 流程不得产生页面异常");
    await context.close();
  }

  console.log("register-turnstile-ui browser regression: PASS");
} finally {
  if (browser) await browser.close();
  await server.close();
}
