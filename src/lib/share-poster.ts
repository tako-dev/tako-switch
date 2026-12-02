import type { AccountStatus, DesktopReferral, DesktopUsage } from "./api";
import { encodeQrMatrix } from "./qrcode";
import {
  buildInviteLink,
  fillDailyGaps,
  formatCompactNumber,
  formatShortDate,
  formatTrialUsd,
  formatUsd,
  inferModelFamily,
  maskNickname,
  normalizeOrigin,
} from "./growth";

export const POSTER_WIDTH = 1080;
export const POSTER_HEIGHT = 1350;

export interface PosterPrivacyOptions {
  /** Hidden by default: hides spend amount ($) and Y-axis dollar labels. */
  showCost: boolean;
  /** Shown by default: shows total request count. */
  showRequests: boolean;
  /** Shown by default: shows concrete model names; when off, shows vendor family only. */
  showModelName: boolean;
  /** Hidden by default: shows "一位 Tako 用户"; when on, shows masked first char + "***". */
  showNickname: boolean;
}

export const DEFAULT_POSTER_PRIVACY: PosterPrivacyOptions = {
  showCost: false,
  showRequests: true,
  showModelName: true,
  showNickname: false,
};

export interface PosterTrendBar {
  date: string;
  label: string;
  heightRatio: number;
}

export interface PosterModelSegment {
  label: string;
  percent: number;
  color: string;
}

export interface PosterViewModel {
  title: string;
  periodTag: string;
  dateRange: string;
  authorLabel: string;
  headlineValue: string;
  headlineLabel: string;
  primaryModelLabel: string;
  costBadge: string | null;
  trendCaption: string;
  trendPeakLabel: string | null;
  trendBars: PosterTrendBar[];
  topSegments: PosterModelSegment[];
  qrUrl: string;
  ctaTitle: string;
  ctaSubtitle: string;
  inviteCodeLabel: string;
  /** Usage-section strings only (strictly excludes spend/balance "$" when showCost is false). */
  usageTexts: string[];
  /** All rendered strings across the poster (never includes balance, cr_ key, email, or token name). */
  allVisibleText: string;
}

const SEGMENT_FALLBACK_COLORS = ["#6C64F2", "#10A37F", "#F07666", "#38BDF8"];

export function buildPosterViewModel(params: {
  usage: DesktopUsage;
  referral: DesktopReferral;
  account?: AccountStatus | null;
  privacy: PosterPrivacyOptions;
  baseUrl?: string | null;
}): PosterViewModel {
  const { usage, referral, account, privacy, baseUrl } = params;
  const days = usage.range.days === 30 ? 30 : 7;
  const filledDaily = fillDailyGaps(usage.daily, usage.range, days);
  const firstDate = filledDaily[0]?.date ?? "";
  const lastDate = filledDaily[filledDaily.length - 1]?.date ?? "";
  const dateRange =
    firstDate && lastDate
      ? `${firstDate} ~ ${formatShortDate(lastDate)}`
      : days === 30
        ? "近 30 天"
        : "近 7 天";

  const authorLabel = privacy.showNickname
    ? maskNickname(account?.userName)
    : "一位 Tako 用户";

  const activeDays = filledDaily.filter((d) => d.consumeUsd > 0).length;
  const headlineValue = privacy.showRequests
    ? `${formatCompactNumber(usage.summary.requests)} 次`
    : `${activeDays} 天`;
  const headlineLabel = privacy.showRequests
    ? days === 30
      ? "近 30 天 AI 调用请求"
      : "本周 AI 调用请求"
    : days === 30
      ? "近 30 天 AI 活跃天数"
      : "本周 AI 活跃天数";

  const maxDaily = filledDaily.reduce((acc, d) => Math.max(acc, d.consumeUsd), 0);
  const trendBars: PosterTrendBar[] = filledDaily.map((d) => ({
    date: d.date,
    label: formatShortDate(d.date),
    heightRatio: maxDaily > 0 ? Math.max(0.06, d.consumeUsd / maxDaily) : 0.06,
  }));

  const rawTop = usage.topModels.slice(0, 3);
  const topSegments: PosterModelSegment[] = [];
  if (privacy.showModelName) {
    rawTop.forEach((m, idx) => {
      const meta = inferModelFamily(m.model);
      topSegments.push({
        label: m.model,
        percent: Math.max(1, Math.round((m.share || 0) * 100)),
        color: meta.color || SEGMENT_FALLBACK_COLORS[idx % SEGMENT_FALLBACK_COLORS.length],
      });
    });
  } else {
    // Aggregate by vendor when concrete model names are hidden
    const vendorMap = new Map<string, { share: number; color: string }>();
    for (const m of usage.topModels) {
      const meta = inferModelFamily(m.model);
      const prev = vendorMap.get(meta.vendor);
      vendorMap.set(meta.vendor, {
        share: (prev?.share ?? 0) + (m.share || 0),
        color: prev?.color ?? meta.color,
      });
    }
    Array.from(vendorMap.entries())
      .sort((a, b) => b[1].share - a[1].share)
      .slice(0, 3)
      .forEach(([vendor, info], idx) => {
        topSegments.push({
          label: vendor,
          percent: Math.max(1, Math.round(info.share * 100)),
          color: info.color || SEGMENT_FALLBACK_COLORS[idx % SEGMENT_FALLBACK_COLORS.length],
        });
      });
  }

  // Ensure segments sum <= 100 visually without dropping any non-empty label
  const primaryModelLabel = topSegments[0]
    ? `主力：${topSegments[0].label}`
    : "多模型统一调度";

  const costBadge = privacy.showCost
    ? `周期消耗 ${formatUsd(usage.summary.totalConsumeUsd)}`
    : null;

  const peakItem = filledDaily.reduce<typeof filledDaily[number] | null>(
    (best, cur) => (!best || cur.consumeUsd > best.consumeUsd ? cur : best),
    null,
  );
  const trendPeakLabel =
    privacy.showCost && peakItem && peakItem.consumeUsd > 0
      ? `峰值 ${formatShortDate(peakItem.date)} · ${formatUsd(peakItem.consumeUsd)}`
      : null;

  const qrUrl = buildInviteLink(
    baseUrl ?? account?.baseUrl,
    referral.code,
    "poster",
    referral.signUpPath,
  );

  const trialUsdText = formatTrialUsd(referral.program);
  const ctaTitle = "微信长按 / 扫码注册 Tako";
  const ctaSubtitle = trialUsdText
    ? `好友专属通道 · 新人领 ${trialUsdText} 体验金`
    : "一键接入 Claude / Codex / Antigravity";

  const displayHost = normalizeOrigin(baseUrl ?? account?.baseUrl).replace(/^https?:\/\//i, "");
  const inviteCodeLabel = referral.code
    ? `${displayHost} · 邀请码 ${referral.code}`
    : displayHost;

  const title = days === 30 ? "Tako Switch · 我的 AI 月报" : "Tako Switch · 我的 AI 周报";
  const periodTag = days === 30 ? "30 DAYS" : "7 DAYS";
  const trendCaption = days === 30 ? "近 30 天使用节律" : "近 7 天使用节律";

  const usageTexts = [
    title,
    dateRange,
    authorLabel,
    headlineValue,
    headlineLabel,
    primaryModelLabel,
    trendCaption,
    ...topSegments.map((s) => `${s.label} ${s.percent}%`),
    ...(costBadge ? [costBadge] : []),
    ...(trendPeakLabel ? [trendPeakLabel] : []),
  ];

  const allVisibleText = [
    ...usageTexts,
    ctaTitle,
    ctaSubtitle,
    inviteCodeLabel,
  ].join("\n");

  return {
    title,
    periodTag,
    dateRange,
    authorLabel,
    headlineValue,
    headlineLabel,
    primaryModelLabel,
    costBadge,
    trendCaption,
    trendPeakLabel,
    trendBars,
    topSegments,
    qrUrl,
    ctaTitle,
    ctaSubtitle,
    inviteCodeLabel,
    usageTexts,
    allVisibleText,
  };
}

function drawRoundedRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) {
  const radius = Math.min(r, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + radius, y);
  ctx.arcTo(x + w, y, x + w, y + h, radius);
  ctx.arcTo(x + w, y + h, x, y + h, radius);
  ctx.arcTo(x, y + h, x, y, radius);
  ctx.arcTo(x, y, x + w, y, radius);
  ctx.closePath();
}

function truncateCanvasText(
  ctx: CanvasRenderingContext2D,
  text: string,
  maxWidth: number,
): string {
  if (ctx.measureText(text).width <= maxWidth) return text;
  let out = text;
  while (out.length > 2 && ctx.measureText(`${out}…`).width > maxWidth) {
    out = out.slice(0, -1);
  }
  return `${out}…`;
}

const FONT_STACK =
  '-apple-system, BlinkMacSystemFont, "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", "Segoe UI", sans-serif';

export function renderPosterToCanvas(
  canvas: HTMLCanvasElement,
  vm: PosterViewModel,
): void {
  canvas.width = POSTER_WIDTH;
  canvas.height = POSTER_HEIGHT;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  // 1. Background gradient
  const bg = ctx.createLinearGradient(0, 0, POSTER_WIDTH, POSTER_HEIGHT);
  bg.addColorStop(0, "#0F1326");
  bg.addColorStop(0.52, "#161B36");
  bg.addColorStop(1, "#12172C");
  ctx.fillStyle = bg;
  ctx.fillRect(0, 0, POSTER_WIDTH, POSTER_HEIGHT);

  // Subtle ambient radial glows
  const glow1 = ctx.createRadialGradient(180, 140, 20, 180, 140, 480);
  glow1.addColorStop(0, "rgba(108, 100, 242, 0.34)");
  glow1.addColorStop(1, "rgba(108, 100, 242, 0)");
  ctx.fillStyle = glow1;
  ctx.fillRect(0, 0, POSTER_WIDTH, POSTER_HEIGHT);

  const glow2 = ctx.createRadialGradient(920, 960, 20, 920, 960, 460);
  glow2.addColorStop(0, "rgba(240, 118, 102, 0.22)");
  glow2.addColorStop(1, "rgba(240, 118, 102, 0)");
  ctx.fillStyle = glow2;
  ctx.fillRect(0, 0, POSTER_WIDTH, POSTER_HEIGHT);

  const padX = 72;
  const contentW = POSTER_WIDTH - padX * 2;

  // 2. Header row: Brand badge + Period tag
  drawRoundedRect(ctx, padX, 66, 60, 60, 18);
  const badgeGrad = ctx.createLinearGradient(padX, 66, padX + 60, 126);
  badgeGrad.addColorStop(0, "#6C64F2");
  badgeGrad.addColorStop(1, "#EF6B5A");
  ctx.fillStyle = badgeGrad;
  ctx.fill();

  // Minimal geometric emblem inside brand badge
  ctx.fillStyle = "#FFFFFF";
  ctx.beginPath();
  ctx.arc(padX + 30, 93, 13, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = "#161B36";
  ctx.beginPath();
  ctx.arc(padX + 25.5, 92, 2.5, 0, Math.PI * 2);
  ctx.arc(padX + 34.5, 92, 2.5, 0, Math.PI * 2);
  ctx.fill();
  ctx.strokeStyle = "#FFFFFF";
  ctx.lineWidth = 3.2;
  ctx.lineCap = "round";
  for (const dx of [-10, -3.5, 3.5, 10]) {
    ctx.beginPath();
    ctx.moveTo(padX + 30 + dx * 0.7, 104);
    ctx.lineTo(padX + 30 + dx, 113);
    ctx.stroke();
  }

  ctx.fillStyle = "#F8FAFC";
  ctx.font = `700 34px ${FONT_STACK}`;
  ctx.fillText(vm.title, padX + 78, 100);

  ctx.fillStyle = "#94A3B8";
  ctx.font = `500 22px ${FONT_STACK}`;
  ctx.fillText(`${vm.dateRange}  ·  ${vm.authorLabel}`, padX + 78, 134);

  // Period pill top-right
  ctx.font = `700 18px ${FONT_STACK}`;
  const pillTextW = ctx.measureText(vm.periodTag).width;
  const pillW = pillTextW + 34;
  drawRoundedRect(ctx, POSTER_WIDTH - padX - pillW, 74, pillW, 38, 19);
  ctx.fillStyle = "rgba(108, 100, 242, 0.24)";
  ctx.fill();
  ctx.strokeStyle = "rgba(165, 180, 252, 0.35)";
  ctx.lineWidth = 1.5;
  ctx.stroke();
  ctx.fillStyle = "#C7D2FE";
  ctx.fillText(vm.periodTag, POSTER_WIDTH - padX - pillW + 17, 99);

  // 3. Hero metric card
  const heroY = 186;
  const heroH = 224;
  drawRoundedRect(ctx, padX, heroY, contentW, heroH, 28);
  ctx.fillStyle = "rgba(255, 255, 255, 0.055)";
  ctx.fill();
  ctx.strokeStyle = "rgba(255, 255, 255, 0.11)";
  ctx.lineWidth = 1.5;
  ctx.stroke();

  ctx.fillStyle = "#A5B4FC";
  ctx.font = `600 23px ${FONT_STACK}`;
  ctx.fillText(vm.headlineLabel, padX + 40, heroY + 54);

  ctx.fillStyle = "#FFFFFF";
  ctx.font = `800 76px ${FONT_STACK}`;
  ctx.fillText(vm.headlineValue, padX + 40, heroY + 144);

  ctx.fillStyle = "#CBD5E1";
  ctx.font = `500 25px ${FONT_STACK}`;
  const maxPrimaryW = vm.costBadge ? contentW - 340 : contentW - 80;
  ctx.fillText(
    truncateCanvasText(ctx, vm.primaryModelLabel, maxPrimaryW),
    padX + 40,
    heroY + 192,
  );

  // Optional cost badge (only rendered when showCost === true)
  if (vm.costBadge) {
    ctx.font = `600 22px ${FONT_STACK}`;
    const badgeW = Math.min(320, ctx.measureText(vm.costBadge).width + 44);
    const badgeX = padX + contentW - badgeW - 36;
    const badgeY = heroY + 42;
    drawRoundedRect(ctx, badgeX, badgeY, badgeW, 48, 24);
    ctx.fillStyle = "rgba(52, 211, 153, 0.18)";
    ctx.fill();
    ctx.strokeStyle = "rgba(52, 211, 153, 0.42)";
    ctx.lineWidth = 1.5;
    ctx.stroke();
    ctx.fillStyle = "#6EE7B7";
    ctx.fillText(vm.costBadge, badgeX + 22, badgeY + 32);
  }

  // 4. Trend bar chart card
  const trendY = 438;
  const trendH = 260;
  drawRoundedRect(ctx, padX, trendY, contentW, trendH, 28);
  ctx.fillStyle = "rgba(255, 255, 255, 0.045)";
  ctx.fill();
  ctx.strokeStyle = "rgba(255, 255, 255, 0.09)";
  ctx.lineWidth = 1.5;
  ctx.stroke();

  ctx.fillStyle = "#E2E8F0";
  ctx.font = `600 24px ${FONT_STACK}`;
  ctx.fillText(vm.trendCaption, padX + 36, trendY + 48);

  if (vm.trendPeakLabel) {
    ctx.fillStyle = "#94A3B8";
    ctx.font = `500 20px ${FONT_STACK}`;
    const peakW = ctx.measureText(vm.trendPeakLabel).width;
    ctx.fillText(vm.trendPeakLabel, padX + contentW - 36 - peakW, trendY + 48);
  }

  const bars = vm.trendBars;
  const chartX = padX + 36;
  const chartW = contentW - 72;
  const chartTop = trendY + 76;
  const chartH = 132;
  const barCount = Math.max(1, bars.length);
  const gap = barCount > 14 ? 6 : 16;
  const barW = Math.max(6, (chartW - gap * (barCount - 1)) / barCount);

  bars.forEach((b, i) => {
    const h = Math.max(10, Math.round(b.heightRatio * chartH));
    const x = chartX + i * (barW + gap);
    const y = chartTop + (chartH - h);
    const barGrad = ctx.createLinearGradient(x, y, x, chartTop + chartH);
    barGrad.addColorStop(0, "#818CF8");
    barGrad.addColorStop(1, "#4F46E5");
    drawRoundedRect(ctx, x, y, barW, h, Math.min(8, barW / 2));
    ctx.fillStyle = barGrad;
    ctx.fill();

    // Draw X-axis date ticks (all for 7d, sparse for 30d)
    const showTick =
      barCount <= 7 || i === 0 || i === barCount - 1 || i % 6 === 0;
    if (showTick) {
      ctx.fillStyle = "#94A3B8";
      ctx.font = `500 17px ${FONT_STACK}`;
      const lw = ctx.measureText(b.label).width;
      const lx = Math.max(chartX, Math.min(chartX + chartW - lw, x + barW / 2 - lw / 2));
      ctx.fillText(b.label, lx, trendY + trendH - 20);
    }
  });

  // 5. Top models donut + legend card
  const modelY = 726;
  const modelH = 272;
  drawRoundedRect(ctx, padX, modelY, contentW, modelH, 28);
  ctx.fillStyle = "rgba(255, 255, 255, 0.045)";
  ctx.fill();
  ctx.strokeStyle = "rgba(255, 255, 255, 0.09)";
  ctx.lineWidth = 1.5;
  ctx.stroke();

  ctx.fillStyle = "#E2E8F0";
  ctx.font = `600 24px ${FONT_STACK}`;
  ctx.fillText(
    vm.topSegments.length > 0 ? "Top 模型占比" : "模型分布",
    padX + 36,
    modelY + 48,
  );

  // Donut ring on left
  const ringCx = padX + 148;
  const ringCy = modelY + 158;
  const ringR = 72;
  const ringLine = 22;

  ctx.beginPath();
  ctx.arc(ringCx, ringCy, ringR, 0, Math.PI * 2);
  ctx.strokeStyle = "rgba(255, 255, 255, 0.09)";
  ctx.lineWidth = ringLine;
  ctx.stroke();

  const totalPct = vm.topSegments.reduce((s, item) => s + item.percent, 0);
  if (totalPct > 0) {
    let angle = -Math.PI / 2;
    const denom = Math.max(100, totalPct);
    for (const seg of vm.topSegments) {
      const sweep = (seg.percent / denom) * Math.PI * 2;
      ctx.beginPath();
      ctx.arc(ringCx, ringCy, ringR, angle, angle + sweep);
      ctx.strokeStyle = seg.color;
      ctx.lineWidth = ringLine;
      ctx.lineCap = "butt";
      ctx.stroke();
      angle += sweep;
    }
  }

  ctx.fillStyle = "#F8FAFC";
  ctx.font = `700 28px ${FONT_STACK}`;
  const centerLabel = vm.topSegments[0] ? `${vm.topSegments[0].percent}%` : "TAKO";
  const centerW = ctx.measureText(centerLabel).width;
  ctx.fillText(centerLabel, ringCx - centerW / 2, ringCy + 10);

  // Legend on right
  const legX = padX + 278;
  const legMaxW = contentW - 318;
  if (vm.topSegments.length === 0) {
    ctx.fillStyle = "#94A3B8";
    ctx.font = `500 22px ${FONT_STACK}`;
    ctx.fillText("暂无模型调用记录", legX, modelY + 162);
  } else {
    vm.topSegments.forEach((seg, idx) => {
      const rowY = modelY + 102 + idx * 54;
      drawRoundedRect(ctx, legX, rowY - 16, 16, 16, 5);
      ctx.fillStyle = seg.color;
      ctx.fill();

      ctx.fillStyle = "#F1F5F9";
      ctx.font = `600 24px ${FONT_STACK}`;
      ctx.fillText(
        truncateCanvasText(ctx, seg.label, legMaxW - 92),
        legX + 28,
        rowY,
      );

      ctx.fillStyle = "#CBD5E1";
      ctx.font = `700 24px ${FONT_STACK}`;
      const pctStr = `${seg.percent}%`;
      const pw = ctx.measureText(pctStr).width;
      ctx.fillText(pctStr, padX + contentW - 36 - pw, rowY);
    });
  }

  // 6. Referral Footer Card with Crisp Local QR Code
  const footY = 1028;
  const footH = 250;
  drawRoundedRect(ctx, padX, footY, contentW, footH, 30);
  const footGrad = ctx.createLinearGradient(padX, footY, padX + contentW, footY + footH);
  footGrad.addColorStop(0, "rgba(108, 100, 242, 0.24)");
  footGrad.addColorStop(1, "rgba(239, 107, 90, 0.16)");
  ctx.fillStyle = footGrad;
  ctx.fill();
  ctx.strokeStyle = "rgba(165, 180, 252, 0.3)";
  ctx.lineWidth = 1.5;
  ctx.stroke();

  // White QR Box
  const qrBoxSize = 194;
  const qrBoxX = padX + 28;
  const qrBoxY = footY + (footH - qrBoxSize) / 2;
  drawRoundedRect(ctx, qrBoxX, qrBoxY, qrBoxSize, qrBoxSize, 20);
  ctx.fillStyle = "#FFFFFF";
  ctx.fill();

  const matrix = encodeQrMatrix(vm.qrUrl);
  const quiet = 2;
  const totalMods = matrix.size + quiet * 2;
  const cell = Math.floor((qrBoxSize - 20) / totalMods);
  const actualQrPx = cell * totalMods;
  const qrOriginX = qrBoxX + Math.floor((qrBoxSize - actualQrPx) / 2);
  const qrOriginY = qrBoxY + Math.floor((qrBoxSize - actualQrPx) / 2);

  ctx.fillStyle = "#0F172A";
  for (let r = 0; r < matrix.size; r += 1) {
    for (let c = 0; c < matrix.size; c += 1) {
      if (matrix.modules[r][c]) {
        ctx.fillRect(
          qrOriginX + (c + quiet) * cell,
          qrOriginY + (r + quiet) * cell,
          cell,
          cell,
        );
      }
    }
  }

  // Footer text on right of QR
  const textX = qrBoxX + qrBoxSize + 36;
  const textMaxW = padX + contentW - textX - 28;

  ctx.fillStyle = "#FFFFFF";
  ctx.font = `700 32px ${FONT_STACK}`;
  ctx.fillText(truncateCanvasText(ctx, vm.ctaTitle, textMaxW), textX, footY + 82);

  ctx.fillStyle = "#E0E7FF";
  ctx.font = `600 24px ${FONT_STACK}`;
  ctx.fillText(truncateCanvasText(ctx, vm.ctaSubtitle, textMaxW), textX, footY + 128);

  ctx.fillStyle = "#CBD5E1";
  ctx.font = `600 20px ${FONT_STACK}`;
  ctx.fillText(truncateCanvasText(ctx, vm.inviteCodeLabel, textMaxW), textX, footY + 174);

  ctx.fillStyle = "#64748B";
  ctx.font = `500 18px ${FONT_STACK}`;
  ctx.fillText("由 Tako Switch 本地生成 · 无敏感密钥", textX, footY + 214);
}

export function canvasToPngBlob(canvas: HTMLCanvasElement): Promise<Blob> {
  return new Promise((resolve, reject) => {
    canvas.toBlob((blob) => {
      if (!blob) {
        reject(new Error("无法导出 PNG 图片"));
        return;
      }
      resolve(blob);
    }, "image/png");
  });
}

export function blobToBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onloadend = () => {
      const res = typeof reader.result === "string" ? reader.result : "";
      if (!res) {
        reject(new Error("读取图片数据失败"));
        return;
      }
      resolve(res);
    };
    reader.onerror = () => reject(new Error("读取图片数据失败"));
    reader.readAsDataURL(blob);
  });
}

export async function tryCopyPngBlobToClipboard(blob: Blob): Promise<boolean> {
  try {
    if (
      typeof ClipboardItem === "undefined" ||
      !navigator.clipboard ||
      typeof navigator.clipboard.write !== "function"
    ) {
      return false;
    }
    await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
    return true;
  } catch {
    return false;
  }
}
