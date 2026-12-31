import type { FeedbackReceipt } from "./api";

export const MAX_FEEDBACK_SCREENSHOTS = 4;
export const MAX_SCREENSHOT_BYTES = 5 * 1024 * 1024; // 5 MiB
export const MAX_SCREENSHOT_DIMENSION = 4096;
export const MAX_TOTAL_SCREENSHOTS_BYTES = 14 * 1024 * 1024; // Headroom for log + multipart under 16 MiB

export type AllowedScreenshotMime = "image/png" | "image/jpeg" | "image/webp";

export interface FeedbackScreenshotDraft {
  id: string;
  filename: string;
  mimeType: AllowedScreenshotMime;
  sizeBytes: number;
  width: number;
  height: number;
  /** CSP-safe `data:image/...;base64,...` URI (`img-src 'self' data:`). */
  dataUrl: string;
  contentBase64: string;
}

export function normalizeScreenshotMimeType(
  rawMime: string,
  filename: string,
): AllowedScreenshotMime | null {
  const mime = rawMime.trim().toLowerCase();
  if (mime === "image/png") return "image/png";
  if (mime === "image/jpeg" || mime === "image/jpg") return "image/jpeg";
  if (mime === "image/webp") return "image/webp";
  // When MIME is empty (e.g. certain OS drag sources), infer strictly from allowed extensions.
  if (!mime) {
    const low = filename.trim().toLowerCase();
    if (low.endsWith(".png")) return "image/png";
    if (low.endsWith(".jpg") || low.endsWith(".jpeg")) return "image/jpeg";
    if (low.endsWith(".webp")) return "image/webp";
  }
  return null;
}

export function extensionForMime(mime: AllowedScreenshotMime): string {
  switch (mime) {
    case "image/png":
      return "png";
    case "image/jpeg":
      return "jpg";
    case "image/webp":
      return "webp";
  }
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export function isSafeExternalHttpUrl(raw: string | null | undefined): boolean {
  if (!raw) return false;
  const trimmed = raw.trim();
  if (!trimmed || trimmed !== raw) return false;
  if (/[\s\u0000-\u001f\u007f]/.test(trimmed)) return false;
  try {
    const parsed = new URL(trimmed);
    return parsed.protocol === "https:" || parsed.protocol === "http:";
  } catch {
    return false;
  }
}

export function extractDataUrlBase64(dataUrl: string): string {
  const commaIdx = dataUrl.indexOf(",");
  if (commaIdx < 0) return dataUrl.trim();
  return dataUrl.slice(commaIdx + 1).trim();
}

export interface ScreenshotMetaValidationInput {
  filename: string;
  mimeType: string;
  sizeBytes: number;
  width: number;
  height: number;
}

export function validateScreenshotMetadata(
  meta: ScreenshotMetaValidationInput,
  currentTotalBytes: number,
): { ok: true; mimeType: AllowedScreenshotMime } | { ok: false; reason: string } {
  const displayName = meta.filename.trim() || "图片";
  const mime = normalizeScreenshotMimeType(meta.mimeType, displayName);
  if (!mime) {
    return {
      ok: false,
      reason: `「${displayName}」格式不支持，仅允许 PNG、JPEG 或 WebP 图片`,
    };
  }
  if (!Number.isFinite(meta.sizeBytes) || meta.sizeBytes <= 0) {
    return { ok: false, reason: `「${displayName}」内容为空，请重新选择` };
  }
  if (meta.sizeBytes > MAX_SCREENSHOT_BYTES) {
    return {
      ok: false,
      reason: `「${displayName}」大小为 ${formatBytes(meta.sizeBytes)}，超过单张 5 MB 限制`,
    };
  }
  if (currentTotalBytes + meta.sizeBytes > MAX_TOTAL_SCREENSHOTS_BYTES) {
    return {
      ok: false,
      reason: `加入「${displayName}」后截图总大小超过 14 MB 限制，请压缩或删减截图`,
    };
  }
  if (
    !Number.isFinite(meta.width) ||
    !Number.isFinite(meta.height) ||
    meta.width <= 0 ||
    meta.height <= 0
  ) {
    return { ok: false, reason: `「${displayName}」无法解析图片尺寸，请确认图片未损坏` };
  }
  if (meta.width > MAX_SCREENSHOT_DIMENSION || meta.height > MAX_SCREENSHOT_DIMENSION) {
    return {
      ok: false,
      reason: `「${displayName}」分辨率为 ${meta.width}×${meta.height}，超过 4096×4096 限制`,
    };
  }
  return { ok: true, mimeType: mime };
}

export function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string" && reader.result.startsWith("data:")) {
        resolve(reader.result);
      } else {
        reject(new Error("无法读取图片内容"));
      }
    };
    reader.onerror = () => reject(new Error("读取图片文件失败"));
    reader.readAsDataURL(file);
  });
}

export function probeImageDimensions(
  dataUrl: string,
): Promise<{ width: number; height: number }> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => {
      resolve({ width: img.naturalWidth, height: img.naturalHeight });
    };
    img.onerror = () => reject(new Error("图片已损坏或格式不受浏览器支持"));
    img.src = dataUrl;
  });
}

export async function processScreenshotFile(
  file: File,
  currentTotalBytes: number,
  fallbackIndex: number,
  source: "select" | "drop" | "paste",
): Promise<{ ok: true; draft: FeedbackScreenshotDraft } | { ok: false; reason: string }> {
  const preMime = normalizeScreenshotMimeType(file.type, file.name);
  const rawName = file.name.trim();
  const displayName =
    rawName ||
    `${source === "paste" ? "pasted-screenshot" : "screenshot"}-${fallbackIndex}.${
      preMime ? extensionForMime(preMime) : "png"
    }`;

  if (!preMime) {
    return {
      ok: false,
      reason: `「${displayName}」格式不支持，仅允许 PNG、JPEG 或 WebP 图片`,
    };
  }
  if (file.size <= 0) {
    return { ok: false, reason: `「${displayName}」内容为空，请重新选择` };
  }
  if (file.size > MAX_SCREENSHOT_BYTES) {
    return {
      ok: false,
      reason: `「${displayName}」大小为 ${formatBytes(file.size)}，超过单张 5 MB 限制`,
    };
  }
  if (currentTotalBytes + file.size > MAX_TOTAL_SCREENSHOTS_BYTES) {
    return {
      ok: false,
      reason: `加入「${displayName}」后截图总大小超过 14 MB 限制，请压缩或删减截图`,
    };
  }

  let dataUrl: string;
  try {
    dataUrl = await readFileAsDataUrl(file);
  } catch (err) {
    return {
      ok: false,
      reason: `读取「${displayName}」失败：${err instanceof Error ? err.message : String(err)}`,
    };
  }

  let dims: { width: number; height: number };
  try {
    dims = await probeImageDimensions(dataUrl);
  } catch (err) {
    return {
      ok: false,
      reason: `「${displayName}」${err instanceof Error ? err.message : "图片无法解码"}`,
    };
  }

  const check = validateScreenshotMetadata(
    {
      filename: displayName,
      mimeType: preMime,
      sizeBytes: file.size,
      width: dims.width,
      height: dims.height,
    },
    currentTotalBytes,
  );
  if (!check.ok) {
    return check;
  }

  const contentBase64 = extractDataUrlBase64(dataUrl);
  if (!contentBase64) {
    return { ok: false, reason: `「${displayName}」编码为空，请重新选择` };
  }

  const ext = extensionForMime(check.mimeType);
  const low = displayName.toLowerCase();
  const safeName =
    low.endsWith(".png") || low.endsWith(".jpg") || low.endsWith(".jpeg") || low.endsWith(".webp")
      ? displayName
      : `${displayName}.${ext}`;

  return {
    ok: true,
    draft: {
      id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
      filename: safeName,
      mimeType: check.mimeType,
      sizeBytes: file.size,
      width: dims.width,
      height: dims.height,
      dataUrl,
      contentBase64,
    },
  };
}

export function extractClipboardImageFiles(
  clipboardData: DataTransfer | null | undefined,
): File[] {
  if (!clipboardData) return [];
  const files: File[] = [];
  if (clipboardData.items && clipboardData.items.length > 0) {
    for (let i = 0; i < clipboardData.items.length; i += 1) {
      const item = clipboardData.items[i];
      if (item && item.kind === "file" && item.type.toLowerCase().startsWith("image/")) {
        const file = item.getAsFile();
        if (file) files.push(file);
      }
    }
  }
  if (files.length === 0 && clipboardData.files && clipboardData.files.length > 0) {
    for (let i = 0; i < clipboardData.files.length; i += 1) {
      const file = clipboardData.files[i];
      if (file && file.type.toLowerCase().startsWith("image/")) {
        files.push(file);
      }
    }
  }
  return files;
}

export type ReceiptDisplayMode = "synced" | "pending" | "fallback";

export function classifyReceiptDisplayMode(receipt: FeedbackReceipt): ReceiptDisplayMode {
  const status = (receipt.ticketSyncStatus ?? "").trim().toLowerCase();
  const hasTicketNo = Boolean(receipt.ticketNo && receipt.ticketNo.trim().length > 0);
  if (status === "synced" && hasTicketNo) return "synced";
  if (hasTicketNo) return "synced";
  if (status === "pending") return "pending";
  return "fallback";
}
