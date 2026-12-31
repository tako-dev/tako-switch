import assert from "node:assert/strict";
import test from "node:test";
import {
  MAX_FEEDBACK_SCREENSHOTS,
  MAX_SCREENSHOT_BYTES,
  MAX_SCREENSHOT_DIMENSION,
  MAX_TOTAL_SCREENSHOTS_BYTES,
  classifyReceiptDisplayMode,
  extractClipboardImageFiles,
  extractDataUrlBase64,
  formatBytes,
  isSafeExternalHttpUrl,
  normalizeScreenshotMimeType,
  validateScreenshotMetadata,
} from "../src/lib/feedback-attachments.ts";

test("normalizeScreenshotMimeType strictly allows PNG, JPEG, and WebP", () => {
  assert.equal(normalizeScreenshotMimeType("image/png", "a.png"), "image/png");
  assert.equal(normalizeScreenshotMimeType("IMAGE/JPEG", "a.jpg"), "image/jpeg");
  assert.equal(normalizeScreenshotMimeType("image/jpg", "a.jpg"), "image/jpeg");
  assert.equal(normalizeScreenshotMimeType("image/webp", "a.webp"), "image/webp");
  assert.equal(normalizeScreenshotMimeType("", "capture.webp"), "image/webp");
  assert.equal(normalizeScreenshotMimeType("image/gif", "anim.gif"), null);
  assert.equal(normalizeScreenshotMimeType("image/svg+xml", "icon.svg"), null);
  assert.equal(normalizeScreenshotMimeType("application/pdf", "doc.pdf"), null);
  assert.equal(normalizeScreenshotMimeType("", "notes.txt"), null);
});

test("validateScreenshotMetadata enforces format, 5 MiB, 4096x4096, and total budget", () => {
  assert.equal(MAX_FEEDBACK_SCREENSHOTS, 4);

  const ok = validateScreenshotMetadata(
    {
      filename: "bug.png",
      mimeType: "image/png",
      sizeBytes: 512 * 1024,
      width: 1920,
      height: 1080,
    },
    0,
  );
  assert.deepEqual(ok, { ok: true, mimeType: "image/png" });

  const exactMax = validateScreenshotMetadata(
    {
      filename: "max.webp",
      mimeType: "image/webp",
      sizeBytes: MAX_SCREENSHOT_BYTES,
      width: MAX_SCREENSHOT_DIMENSION,
      height: MAX_SCREENSHOT_DIMENSION,
    },
    0,
  );
  assert.deepEqual(exactMax, { ok: true, mimeType: "image/webp" });

  const badFormat = validateScreenshotMetadata(
    { filename: "a.gif", mimeType: "image/gif", sizeBytes: 1024, width: 100, height: 100 },
    0,
  );
  assert.equal(badFormat.ok, false);

  const tooBig = validateScreenshotMetadata(
    {
      filename: "huge.png",
      mimeType: "image/png",
      sizeBytes: MAX_SCREENSHOT_BYTES + 1,
      width: 1000,
      height: 1000,
    },
    0,
  );
  assert.equal(tooBig.ok, false);

  const tooWide = validateScreenshotMetadata(
    {
      filename: "wide.png",
      mimeType: "image/png",
      sizeBytes: 2048,
      width: MAX_SCREENSHOT_DIMENSION + 1,
      height: 100,
    },
    0,
  );
  assert.equal(tooWide.ok, false);

  const overTotal = validateScreenshotMetadata(
    {
      filename: "fourth.jpg",
      mimeType: "image/jpeg",
      sizeBytes: 4 * 1024 * 1024,
      width: 1000,
      height: 1000,
    },
    MAX_TOTAL_SCREENSHOTS_BYTES - 1024,
  );
  assert.equal(overTotal.ok, false);
});

test("isSafeExternalHttpUrl only permits clean http/https URLs", () => {
  assert.equal(isSafeExternalHttpUrl("https://tako.shiroha.tech/support/TK-123"), true);
  assert.equal(isSafeExternalHttpUrl("http://127.0.0.1:8080/support/TK-123"), true);
  assert.equal(isSafeExternalHttpUrl("javascript:alert(1)"), false);
  assert.equal(isSafeExternalHttpUrl("data:text/html,<h1>x</h1>"), false);
  assert.equal(isSafeExternalHttpUrl("file:///etc/passwd"), false);
  assert.equal(isSafeExternalHttpUrl(" https://tako.shiroha.tech/support/TK-123 "), false);
  assert.equal(isSafeExternalHttpUrl(""), false);
  assert.equal(isSafeExternalHttpUrl(null), false);
});

test("classifyReceiptDisplayMode handles synced, pending, and legacy fallback receipts", () => {
  assert.equal(
    classifyReceiptDisplayMode({
      ok: true,
      id: 10,
      ticketSyncStatus: "synced",
      ticketNo: "TK-20270101-AAA",
      ticketUrl: "https://tako.shiroha.tech/support/TK-20270101-AAA",
      attachmentsCount: 2,
    }),
    "synced",
  );
  assert.equal(
    classifyReceiptDisplayMode({
      ok: true,
      id: 11,
      ticketSyncStatus: "pending",
      ticketNo: null,
      ticketUrl: null,
    }),
    "pending",
  );
  assert.equal(classifyReceiptDisplayMode({ ok: true, id: 12 }), "fallback");
  assert.equal(
    classifyReceiptDisplayMode({ ok: true, id: 13, ticketSyncStatus: "failed" }),
    "fallback",
  );
});

test("helpers format bytes, extract data URL base64, and extract clipboard images", () => {
  assert.equal(formatBytes(0), "0 B");
  assert.equal(formatBytes(512), "512 B");
  assert.equal(formatBytes(2048), "2.0 KB");
  assert.equal(formatBytes(2 * 1024 * 1024), "2.00 MB");
  assert.equal(extractDataUrlBase64("data:image/png;base64,iVBORw0KGgo="), "iVBORw0KGgo=");

  const fakeImgFile = { name: "clip.png", type: "image/png" };
  const fakeClipboard = {
    items: [
      { kind: "string", type: "text/plain", getAsFile: () => null },
      { kind: "file", type: "image/png", getAsFile: () => fakeImgFile },
    ],
    files: [],
  };
  assert.deepEqual(extractClipboardImageFiles(fakeClipboard), [fakeImgFile]);
  assert.deepEqual(extractClipboardImageFiles(null), []);
});
