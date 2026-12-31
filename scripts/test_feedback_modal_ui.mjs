import assert from "node:assert/strict";
import { mkdir, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { deflateSync } from "node:zlib";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const outputDir = path.join(root, "src-tauri", "target", "feedback-modal-ui");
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
  if (process.env.PLAYWRIGHT_CHROME_PATH) {
    candidates.push({ headless: true, executablePath: process.env.PLAYWRIGHT_CHROME_PATH });
  }
  candidates.push(
    { headless: true },
    { headless: true, channel: "chrome" },
    {
      headless: true,
      executablePath: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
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

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) {
    c ^= buf[i];
    for (let k = 0; k < 8; k += 1) {
      c = (c >>> 1) ^ (0xedb88320 & -(c & 1));
    }
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const tag = Buffer.from(type, "ascii");
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([tag, data])), 0);
  return Buffer.concat([len, tag, data, crcBuf]);
}

function makeSolidPng(width, height, r, g, b) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 2; // RGB
  const rowSize = 1 + width * 3;
  const raw = Buffer.alloc(rowSize * height);
  for (let y = 0; y < height; y += 1) {
    const base = y * rowSize;
    raw[base] = 0;
    for (let x = 0; x < width; x += 1) {
      raw[base + 1 + x * 3] = r;
      raw[base + 1 + x * 3 + 1] = g;
      raw[base + 1 + x * 3 + 2] = b;
    }
  }
  const idat = deflateSync(raw);
  return Buffer.concat([
    sig,
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", idat),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

const samplePng1 = makeSolidPng(160, 100, 81, 71, 229);
const samplePng2 = makeSolidPng(160, 100, 20, 133, 99);
const samplePng3 = makeSolidPng(160, 100, 239, 107, 90);
const samplePng4 = makeSolidPng(160, 100, 181, 106, 18);
const oversizeDimPng = makeSolidPng(4100, 12, 120, 120, 120);

const shot1Path = path.join(outputDir, "fixture-shot-1.png");
const shot2Path = path.join(outputDir, "fixture-shot-2.png");
const oversizePath = path.join(outputDir, "fixture-oversize.png");
const invalidTxtPath = path.join(outputDir, "fixture-invalid.gif");
await writeFile(shot1Path, samplePng1);
await writeFile(shot2Path, samplePng2);
await writeFile(oversizePath, oversizeDimPng);
await writeFile(invalidTxtPath, Buffer.from("GIF89a", "ascii"));

const fixture = `
  import { useState } from 'react';
  import { createRoot } from 'react-dom/client';
  import './index.css';
  import { FeedbackModal } from './components/FeedbackModal';

  function Fixture() {
    const [open, setOpen] = useState(true);
    const [account, setAccount] = useState(window.__fixtureAccount ?? null);
    window.__setFixtureAccount = (next) => setAccount(next);
    window.__reopenFeedbackModal = () => {
      setOpen(false);
      setTimeout(() => setOpen(true), 20);
    };
    return (
      <main className="h-screen w-screen bg-[var(--bg-canvas)] text-[var(--text-primary)] p-4">
        <div className="text-[12px] text-[var(--text-muted)]">Tako Switch Feedback E2E Harness</div>
        <FeedbackModal
          open={open}
          onClose={() => setOpen(false)}
          account={account}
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
      name: "feedback-modal-fixture",
      enforce: "pre",
      load(id) {
        if (id.endsWith("/src/main.tsx")) return fixture;
      },
    },
  ],
});

const LOGGED_IN_ACCOUNT = {
  loggedIn: true,
  baseUrl: "https://tako.shiroha.tech",
  maskedKey: "cr_1234…9999",
  userName: "shiroha",
  displayLabel: "shiroha - 主力密钥",
  savedKeys: [],
  planName: "Pro",
  walletRemain: 1000000,
  walletUsed: 250000,
  quota: null,
  error: null,
};

function installMockIpc(page, initialAccount) {
  return page.addInitScript((acct) => {
    window.__fixtureAccount = acct;
    window.__ipcCalls = [];
    window.__openedUrls = [];
    window.__copiedTexts = [];
    window.__submitMode = "synced";
    window.__submitDelayMs = 0;
    window.__logFetchCount = 0;

    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async (text) => {
          window.__copiedTexts.push(text);
        },
      },
    });

    window.__TAURI_INTERNALS__ = {
      invoke: async (cmd, args) => {
        window.__ipcCalls.push({ cmd, args });
        if (cmd === "open_url") {
          window.__openedUrls.push(args?.url);
          return null;
        }
        if (cmd === "get_sanitized_diagnostics_preview") {
          return {
            appVersion: "2.4.40",
            os: "macos",
            arch: "aarch64",
            localGatewayHealthy: true,
            proxyMode: "auto",
            loggedIn: Boolean(window.__fixtureAccount?.loggedIn),
          };
        }
        if (cmd === "get_sanitized_runtime_log_preview") {
          window.__logFetchCount += 1;
          return {
            filename: "tako-switch-runtime.log",
            byteSize: 412,
            lineCount: 9,
            sourceCount: 3,
            sources: ["runtime-summary", "gateway:tako-switch-gateway.err.log", "claude:main.log"],
            truncated: false,
            content: [
              "=== [tako-switch] runtime summary ===",
              "tako_switch_version=2.4.40 os=macos arch=aarch64",
              "gateway_port=18419 gateway_healthy=true proxy_mode=Auto cached_route=direct",
              "",
              "=== [gateway] tako-switch-gateway.err.log ===",
              "[ERROR] upstream 502 Authorization: <redacted> path=/Users/<redacted>/app",
              "",
              "=== [client:claude] main.log ===",
              "[ERROR] mcp stdio reconnect timeout key=<redacted-key> (#" + window.__logFetchCount + ")",
            ].join("\n"),
          };
        }
        if (cmd === "submit_user_feedback") {
          if (window.__submitDelayMs > 0) {
            await new Promise((r) => setTimeout(r, window.__submitDelayMs));
          }
          if (window.__submitMode === "error") {
            throw "提交过于频繁，请稍后再试 (HTTP 429)";
          }
          const attCount =
            (args?.input?.screenshots?.length ?? 0) + (args?.input?.includeRuntimeLogs ? 1 : 0);
          if (window.__submitMode === "pending") {
            return {
              ok: true,
              id: 99,
              ticketSyncStatus: "pending",
              ticketNo: null,
              ticketUrl: null,
              attachmentsCount: attCount,
            };
          }
          return {
            ok: true,
            id: 123,
            ticketSyncStatus: "synced",
            ticketNo: "TK-20270101-SWITCH",
            ticketUrl: "https://tako.shiroha.tech/support/TK-20270101-SWITCH",
            attachmentsCount: attCount,
          };
        }
        return null;
      },
    };
  }, initialAccount);
}

async function dispatchDropFile(page, selector, base64, filename, mimeType) {
  await page.evaluate(
    async ({ sel, b64, name, mime }) => {
      const bin = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const file = new File([bin], name, { type: mime });
      const dt = new DataTransfer();
      dt.items.add(file);
      const target = document.querySelector(sel);
      if (!target) throw new Error("Drop target missing: " + sel);
      target.dispatchEvent(new DragEvent("dragenter", { bubbles: true, cancelable: true, dataTransfer: dt }));
      target.dispatchEvent(new DragEvent("dragover", { bubbles: true, cancelable: true, dataTransfer: dt }));
      target.dispatchEvent(new DragEvent("drop", { bubbles: true, cancelable: true, dataTransfer: dt }));
    },
    { sel: selector, b64: base64, name: filename, mime: mimeType },
  );
}

async function dispatchClipboardPasteImage(page, base64, filename, mimeType) {
  await page.evaluate(
    async ({ b64, name, mime }) => {
      const bin = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const file = new File([bin], name, { type: mime });
      const dt = new DataTransfer();
      dt.items.add(file);
      const ev = new ClipboardEvent("paste", {
        bubbles: true,
        cancelable: true,
        clipboardData: dt,
      });
      window.dispatchEvent(ev);
    },
    { b64: base64, name: filename, mime: mimeType },
  );
}

async function assertModalFitsWithoutOverflow(page, label) {
  await page.evaluate(
    () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
  );
  const metrics = await page.evaluate(() => {
    const modal = document.querySelector('[data-testid="feedback-modal"]');
    if (!modal) return null;
    const rect = modal.getBoundingClientRect();
    const scrollContainers = [...modal.querySelectorAll(".overflow-y-auto, form")];
    const horizOverflow = scrollContainers.some((el) => el.scrollWidth > el.clientWidth + 2);
    return {
      top: rect.top,
      bottom: rect.bottom,
      left: rect.left,
      right: rect.right,
      vw: window.innerWidth,
      vh: window.innerHeight,
      horizOverflow,
    };
  });
  assert.ok(metrics, `${label}: modal not rendered`);
  assert.ok(
    metrics.top >= -1 && metrics.bottom <= metrics.vh + 1 && metrics.left >= -1 && metrics.right <= metrics.vw + 1,
    `${label}: modal clipped outside viewport: ${JSON.stringify(metrics)}`,
  );
  assert.equal(metrics.horizOverflow, false, `${label}: unexpected horizontal overflow`);
}

let browser;
try {
  await server.listen();
  const baseUrl = server.resolvedUrls.local[0];
  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  // 1. Full interactive E2E across Light & Dark themes and Standard (820x650) & Narrow (720x560) viewports
  const matrix = [
    { theme: "light", width: 820, height: 650, tag: "light-820x650" },
    { theme: "dark", width: 820, height: 650, tag: "dark-820x650" },
    { theme: "light", width: 720, height: 560, tag: "light-720x560-narrow" },
    { theme: "dark", width: 720, height: 560, tag: "dark-720x560-narrow" },
  ];

  for (const cfg of matrix) {
    const page = await browser.newPage({
      viewport: { width: cfg.width, height: cfg.height },
      colorScheme: cfg.theme,
    });
    page.setDefaultTimeout(8000);
    const consoleErrors = [];
    const pageErrors = [];
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push(msg.text());
    });
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await installMockIpc(page, LOGGED_IN_ACCOUNT);
    await page.goto(baseUrl);
    await page.evaluate((t) => {
      document.documentElement.dataset.theme = t;
    }, cfg.theme);

    const modal = page.getByTestId("feedback-modal");
    await modal.waitFor({ state: "visible" });

    // Logged-in account banner visible
    const bannerText = await page.getByTestId("feedback-account-banner").innerText();
    assert.ok(bannerText.includes("shiroha"), `${cfg.tag}: expected logged-in username in banner`);

    // Empty description disables submit button
    assert.equal(await page.getByTestId("feedback-submit-btn").isDisabled(), true);

    // Fill title + description
    await page.getByTestId("feedback-title-input").fill("本地网关切换后偶发 502");
    await page.getByTestId("feedback-description-input").fill("复现步骤：切到 Tako 模式后请求失败，已附截图和脱敏日志。");

    // Screenshot method 1: File input picker (2 images)
    await page.getByTestId("feedback-screenshot-input").setInputFiles([shot1Path, shot2Path]);
    await page.waitForFunction(() => document.querySelectorAll('[data-testid="feedback-screenshot-item"]').length === 2);

    // Screenshot method 2: Drag & Drop (3rd image)
    await dispatchDropFile(page, '[data-testid="feedback-dropzone"]', samplePng3.toString("base64"), "dropped-3.png", "image/png");
    await page.waitForFunction(() => document.querySelectorAll('[data-testid="feedback-screenshot-item"]').length === 3);

    // Screenshot method 3: Cmd/Ctrl + V clipboard paste (4th image)
    await dispatchClipboardPasteImage(page, samplePng4.toString("base64"), "pasted-4.png", "image/png");
    await page.waitForFunction(() => document.querySelectorAll('[data-testid="feedback-screenshot-item"]').length === 4);
    assert.equal(await page.getByTestId("feedback-screenshot-count").innerText(), "4 / 4");

    // Verify all 4 thumbnails use CSP-safe data: URLs and actually loaded
    const thumbsOk = await page.evaluate(() => {
      const imgs = [...document.querySelectorAll('[data-testid="feedback-screenshot-item"] img')];
      return imgs.length === 4 && imgs.every((img) => img.src.startsWith("data:image/") && img.complete && img.naturalWidth === 160);
    });
    assert.equal(thumbsOk, true, `${cfg.tag}: thumbnails must load via data: URLs`);

    // 5th image triggers clear max-4 limit warning
    await dispatchClipboardPasteImage(page, samplePng1.toString("base64"), "extra-5.png", "image/png");
    await page.getByTestId("feedback-attachment-error").waitFor({ state: "visible" });
    const limitErr = await page.getByTestId("feedback-attachment-error").innerText();
    assert.ok(limitErr.includes("4"), `${cfg.tag}: expected max-4 error, got: ${limitErr}`);
    await page.getByLabel("关闭附件提示").click();
    await page.getByTestId("feedback-attachment-error").waitFor({ state: "hidden" });

    // Click thumbnail opens lightbox; pressing Escape closes ONLY lightbox (not modal!)
    await page.locator('[data-testid="feedback-screenshot-item"] button').first().click();
    await page.getByTestId("feedback-screenshot-lightbox").waitFor({ state: "visible" });
    await page.keyboard.press("Escape");
    await page.getByTestId("feedback-screenshot-lightbox").waitFor({ state: "hidden" });
    assert.equal(
      await page.getByTestId("feedback-modal").isVisible(),
      true,
      `${cfg.tag}: Escape on lightbox must NOT close FeedbackModal`,
    );

    // Plain-text paste into textarea must not be intercepted or produce attachment warnings
    await page.evaluate(() => {
      const dt = new DataTransfer();
      dt.setData("text/plain", "plain pasted error text");
      const ev = new ClipboardEvent("paste", {
        bubbles: true,
        cancelable: true,
        clipboardData: dt,
      });
      const textarea = document.querySelector('[data-testid="feedback-description-input"]');
      const notCancelled = textarea.dispatchEvent(ev);
      if (!notCancelled) {
        throw new Error("plain-text paste event was unexpectedly prevented");
      }
    });
    assert.equal(
      await page.getByTestId("feedback-attachment-error").count(),
      0,
      `${cfg.tag}: plain-text paste must not trigger attachment errors`,
    );

    // Remove 1 image -> count drops to 3 / 4
    await page.getByTestId("feedback-screenshot-remove").first().click();
    await page.waitForFunction(() => document.querySelectorAll('[data-testid="feedback-screenshot-item"]').length === 3);
    assert.equal(await page.getByTestId("feedback-screenshot-count").innerText(), "3 / 4");

    // Reject unsupported format (.gif) and oversized dimensions (>4096)
    await page.getByTestId("feedback-screenshot-input").setInputFiles([invalidTxtPath]);
    await page.getByTestId("feedback-attachment-error").waitFor({ state: "visible" });
    const fmtErr = await page.getByTestId("feedback-attachment-error").innerText();
    assert.ok(fmtErr.includes("PNG"), `${cfg.tag}: expected format rejection, got: ${fmtErr}`);

    await page.getByTestId("feedback-screenshot-input").setInputFiles([oversizePath]);
    await page.getByTestId("feedback-attachment-error").waitFor({ state: "visible" });
    const dimErr = await page.getByTestId("feedback-attachment-error").innerText();
    assert.ok(dimErr.includes("4096"), `${cfg.tag}: expected dimension rejection, got: ${dimErr}`);
    await page.getByLabel("关闭附件提示").click();

    // Expand sanitized diagnostics preview & verify content loads without getting stuck
    await page.getByTestId("feedback-diag-preview-btn").click();
    await page.locator('[data-testid="feedback-diag-preview"] pre').waitFor({ state: "visible" });
    const diagText = await page.locator('[data-testid="feedback-diag-preview"] pre').innerText();
    assert.ok(diagText.includes('"appVersion"'), `${cfg.tag}: diagnostics preview must render JSON`);
    await page.getByTestId("feedback-diag-preview-btn").click();

    // Expand sanitized runtime log preview & verify content + refresh
    await page.getByTestId("feedback-runtime-log-preview-btn").click();
    const logPreviewBox = page.getByTestId("feedback-runtime-log-preview");
    await logPreviewBox.locator("pre").waitFor({ state: "visible" });
    const logText = await logPreviewBox.innerText();
    assert.ok(logText.includes("tako-switch-runtime.log"), `${cfg.tag}: missing filename in log preview`);
    assert.ok(logText.includes("<redacted-key>"), `${cfg.tag}: missing redacted log marker`);
    await page.getByTestId("feedback-runtime-log-refresh-btn").click();
    await page.waitForFunction(() => window.__logFetchCount === 2);
    await logPreviewBox.locator("pre").waitFor({ state: "visible" });
    const refreshedLogText = await logPreviewBox.locator("pre").innerText();
    assert.ok(refreshedLogText.includes("(#2)"), `${cfg.tag}: refreshed log must show updated content`);

    // Scroll to show multi-screenshots + expanded log and capture visual screenshot
    await page.getByTestId("feedback-runtime-log-card").scrollIntoViewIfNeeded();
    await assertModalFitsWithoutOverflow(page, `${cfg.tag}-form-log-open`);
    await page.screenshot({ path: path.join(outputDir, `feedback-form-log-${cfg.tag}.png`) });

    await page.getByTestId("feedback-screenshots-section").scrollIntoViewIfNeeded();
    await page.screenshot({ path: path.join(outputDir, `feedback-form-shots-${cfg.tag}.png`) });

    // Negative submit error path preserves form inputs & screenshots
    await page.evaluate(() => {
      window.__submitMode = "error";
    });
    await page.getByTestId("feedback-submit-btn").click();
    await page.getByTestId("feedback-submit-error").waitFor({ state: "visible" });
    assert.ok((await page.getByTestId("feedback-submit-error").innerText()).includes("429"));
    assert.equal(await page.getByTestId("feedback-screenshot-item").count(), 3, "failed submit must keep screenshots");

    // Double-submit guard & synced ticket submission
    await page.evaluate(() => {
      window.__submitMode = "synced";
      window.__submitDelayMs = 150;
      window.__ipcCalls = [];
    });
    const submitBtn = page.getByTestId("feedback-submit-btn");
    await submitBtn.click();
    // Attempt immediate second click while disabled/in-flight
    await submitBtn.click({ force: true }).catch(() => {});
    await page.getByTestId("feedback-receipt-view").waitFor({ state: "visible" });

    const submitCalls = await page.evaluate(() =>
      window.__ipcCalls.filter((c) => c.cmd === "submit_user_feedback"),
    );
    assert.equal(submitCalls.length, 1, `${cfg.tag}: double-submit guard must allow only 1 call`);
    const payload = submitCalls[0].args.input;
    assert.equal(payload.screenshots.length, 3);
    assert.equal(payload.includeRuntimeLogs, true);
    assert.equal(payload.includeDiagnostics, true);

    // Verify synced ticket receipt UI + copy + open URL
    assert.equal(await page.getByTestId("feedback-receipt-ticket-no").innerText(), "TK-20270101-SWITCH");
    assert.ok((await page.getByTestId("feedback-receipt-attachments-count").innerText()).includes("4"));
    await page.getByTestId("feedback-copy-ticket-btn").click();
    const copied = await page.evaluate(() => window.__copiedTexts);
    assert.ok(copied.includes("TK-20270101-SWITCH"), `${cfg.tag}: copy button must copy ticket_no`);
    await page.getByTestId("feedback-open-ticket-btn").click();
    const opened = await page.evaluate(() => window.__openedUrls);
    assert.ok(
      opened.includes("https://tako.shiroha.tech/support/TK-20270101-SWITCH"),
      `${cfg.tag}: open ticket button must invoke open_url`,
    );

    await assertModalFitsWithoutOverflow(page, `${cfg.tag}-receipt-synced`);
    await page.screenshot({ path: path.join(outputDir, `feedback-receipt-synced-${cfg.tag}.png`) });

    // Logged-out + pending receipt state
    await page.getByTestId("feedback-submit-another-btn").click();
    await page.evaluate(() => {
      window.__setFixtureAccount({ loggedIn: false, baseUrl: "https://tako.shiroha.tech" });
      window.__submitMode = "pending";
      window.__submitDelayMs = 0;
    });
    await page.waitForFunction(() =>
      document.querySelector('[data-testid="feedback-account-banner"]')?.textContent?.includes("未登录"),
    );
    await page.getByTestId("feedback-description-input").fill("未登录状态下提交反馈，测试 pending 回执态。");
    await page.getByTestId("feedback-contact-input").fill("wechat:tako_tester");
    await page.getByTestId("feedback-submit-btn").click();
    await page.getByTestId("feedback-receipt-view").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("feedback-receipt-view").getAttribute("data-receipt-mode"),
      "pending",
    );
    assert.ok(
      (await page.getByTestId("feedback-receipt-view").innerText()).includes("工单正在自动生成中"),
    );
    await assertModalFitsWithoutOverflow(page, `${cfg.tag}-receipt-pending`);
    if (cfg.tag === "light-820x650" || cfg.tag === "dark-820x650") {
      await page.screenshot({ path: path.join(outputDir, `feedback-receipt-pending-${cfg.tag}.png`) });
    }

    // Pressing Escape on receipt view closes and resets modal so reopening shows a fresh form
    await page.keyboard.press("Escape");
    await page.getByTestId("feedback-modal").waitFor({ state: "hidden" });
    await page.evaluate(() => window.__reopenFeedbackModal());
    await page.getByTestId("feedback-modal").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("feedback-receipt-view").count(),
      0,
      `${cfg.tag}: reopening after Escape on receipt must show fresh form, not stale receipt`,
    );
    await page.getByTestId("feedback-description-input").waitFor({ state: "visible" });

    assert.deepEqual(consoleErrors, [], `${cfg.tag}: console errors: ${consoleErrors.join("; ")}`);
    assert.deepEqual(pageErrors, [], `${cfg.tag}: page errors: ${pageErrors.join("; ")}`);
    await page.close();
  }

  console.log("feedback modal dual-theme interactive E2E: PASS");
} finally {
  await browser?.close();
  await server.close();
}
