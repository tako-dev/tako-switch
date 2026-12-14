import type {
  AccountStatus,
  DesktopReferral,
  DesktopUsage,
  GrowthSnapshot,
  ReferralProgram,
  UsageDaily,
  UsageRange,
} from "./api";

export function isEnterpriseAccount(
  account?: AccountStatus | null,
  snapshot?: GrowthSnapshot | null,
): boolean {
  if (account?.accountMode === "enterprise") return true;
  if (account?.loggedIn && account?.referralEnabled === false) return true;
  if (snapshot?.accountMode === "enterprise") return true;
  if (snapshot?.usage?.accountMode === "enterprise") return true;
  if (snapshot?.referral?.restricted === true) return true;
  return false;
}

export function isTokenUnlimited(
  account?: AccountStatus | null,
  usage?: DesktopUsage | null,
): boolean {
  if (usage?.token) return Boolean(usage.token.unlimitedQuota);
  if (account?.tokenQuota) return Boolean(account.tokenQuota.unlimitedQuota);
  return false;
}

export function resolveEnterpriseRemainUsd(
  account?: AccountStatus | null,
  usage?: DesktopUsage | null,
): number | null {
  if (isTokenUnlimited(account, usage)) return null;
  if (usage?.token && Number.isFinite(usage.token.remainUsd)) {
    return Math.max(0, usage.token.remainUsd);
  }
  if (
    account?.tokenQuota?.remainUsd !== undefined &&
    account.tokenQuota.remainUsd !== null &&
    Number.isFinite(account.tokenQuota.remainUsd)
  ) {
    return Math.max(0, account.tokenQuota.remainUsd);
  }
  if (
    account?.walletRemainUsd !== undefined &&
    account.walletRemainUsd !== null &&
    Number.isFinite(account.walletRemainUsd)
  ) {
    return Math.max(0, account.walletRemainUsd);
  }
  return null;
}

export function resolveEnterpriseUsedUsd(
  account?: AccountStatus | null,
  usage?: DesktopUsage | null,
): number | null {
  if (usage?.token && Number.isFinite(usage.token.usedUsd)) {
    return Math.max(0, usage.token.usedUsd);
  }
  if (usage?.account && Number.isFinite(usage.account.usedUsd)) {
    return Math.max(0, usage.account.usedUsd);
  }
  if (
    account?.tokenQuota &&
    Number.isFinite(account.tokenQuota.usedUsd)
  ) {
    return Math.max(0, account.tokenQuota.usedUsd);
  }
  if (
    account?.walletUsedUsd !== undefined &&
    account.walletUsedUsd !== null &&
    Number.isFinite(account.walletUsedUsd)
  ) {
    return Math.max(0, account.walletUsedUsd);
  }
  return null;
}

export function formatTokenExpiryLabel(
  expiredTime?: number | null,
  nowSecs = Math.floor(Date.now() / 1000),
): { label: string; expired: boolean } | null {
  if (!expiredTime || expiredTime <= 0) {
    return null;
  }
  const ms = expiredTime * 1000 + 8 * 3600 * 1000;
  const d = new Date(ms);
  const yyyy = d.getUTCFullYear();
  const mm = String(d.getUTCMonth() + 1).padStart(2, "0");
  const dd = String(d.getUTCDate()).padStart(2, "0");
  const expired = expiredTime <= nowSecs;
  return {
    label: expired ? `已过期 (${yyyy}-${mm}-${dd})` : `有效期至 ${yyyy}-${mm}-${dd}`,
    expired,
  };
}

export const DEFAULT_TAKO_ORIGIN = "https://tako.shiroha.tech";
export const MAX_QR_URL_BYTES = 200;

export type ShareCopyStyle = "concise" | "report" | "geek";
export type InviteLinkMedium = "copy" | "qr" | "poster";

export function normalizeOrigin(baseUrl?: string | null): string {
  const trimmed = (baseUrl ?? "").trim().replace(/\/+$/, "");
  if (!trimmed) return DEFAULT_TAKO_ORIGIN;
  return trimmed.endsWith("/v1") ? trimmed.slice(0, -3) : trimmed;
}

const ZERO_WIDTH_RE = /[\u200B-\u200D\uFEFF\u2060]/g;
const TAGGED_COMMAND_RE =
  /(?:【\s*tako\s*口令\s*[:：]\s*|\[\s*tako\s*口令\s*[:：]\s*|\$tako\s*:\s*|#tako\s*:\s*|(?:tako\s*)?(?:专属)?(?:口令|邀请码|推荐码|invite\s*code)\s*[:：]\s*[【[]?\s*)([0-9A-Za-z][0-9A-Za-z_-]{0,31})/i;

export function extractReferralCode(raw: string): string {
  const cleaned = raw.replace(ZERO_WIDTH_RE, "").trim();
  if (!cleaned) return "";

  const taggedMatch = cleaned.match(TAGGED_COMMAND_RE);
  if (taggedMatch && taggedMatch[1]) {
    return taggedMatch[1].trim();
  }

  const affMatch = cleaned.match(/[?&#]aff=([^&#\s]+)/i);
  if (affMatch && affMatch[1]) {
    try {
      return decodeURIComponent(affMatch[1]).replace(ZERO_WIDTH_RE, "").trim();
    } catch {
      return affMatch[1].trim();
    }
  }

  const shortMatch = cleaned.match(
    /(?:^|https?:\/\/[^/?#\s]+)\/i\/([0-9A-Za-z][0-9A-Za-z_-]{0,31})(?:[/?#\s]|$)/,
  );
  if (shortMatch && shortMatch[1]) {
    return shortMatch[1].trim();
  }

  // Strip surrounding quotes or punctuation if pasted from chat
  return cleaned.replace(/^["'`(<[【]+|[>"'`)\],.。！!】]+$/g, "").trim();
}

export function buildInviteCommandCopywriting(
  baseUrl: string | null | undefined,
  code: string,
  trialUsd?: string | null,
): string {
  const cleanCode = extractReferralCode(code);
  if (!cleanCode) return "";
  const shortLink = buildInviteDownloadLink(baseUrl, cleanCode);
  const parsedTrial = Number.parseFloat((trialUsd ?? "").trim());
  const amountPrefix =
    Number.isFinite(parsedTrial) && parsedTrial > 0
      ? `送你 $${(trialUsd ?? "").trim()} Tako AI 免费体验额度！`
      : "送你 Tako AI 免费体验额度！";
  return `${amountPrefix}复制本条口令打开 Tako Switch 客户端或网页注册自动领取：【Tako口令:${cleanCode}】 下载与注册：${shortLink}`;
}

function utf8ByteLength(input: string): number {
  return new TextEncoder().encode(input).length;
}

export function buildInviteLink(
  baseUrl: string | null | undefined,
  code: string,
  medium?: InviteLinkMedium,
  signUpPath?: string | null,
): string {
  const origin = normalizeOrigin(baseUrl);
  const cleanCode = extractReferralCode(code);
  const rawPath = (signUpPath ?? "/sign-up?aff=").trim() || "/sign-up?aff=";
  const normalizedPath = rawPath.startsWith("/") ? rawPath : `/${rawPath}`;

  if (!cleanCode) {
    return `${origin}/sign-up`;
  }

  const baseLink = normalizedPath.includes("=")
    ? `${origin}${normalizedPath}${encodeURIComponent(cleanCode)}`
    : `${origin}${normalizedPath}${normalizedPath.includes("?") ? "&" : "?"}aff=${encodeURIComponent(cleanCode)}`;

  if (!medium) {
    return baseLink;
  }

  const withUtm = `${baseLink}&utm_source=tako-switch&utm_medium=${encodeURIComponent(medium)}`;
  // qrcode.ts supports up to Version 10-L (~270 bytes) and silently truncates overflow;
  // drop UTM parameters when the URL exceeds 200 UTF-8 bytes so QR codes remain complete.
  if (utf8ByteLength(withUtm) > MAX_QR_URL_BYTES) {
    return baseLink;
  }
  return withUtm;
}

// Invite download short link: detects the visitor's OS, seeds invite cookies &
// clipboard, serves the matching installer, and provides 1-click web registration.
export function buildInviteDownloadLink(
  baseUrl: string | null | undefined,
  code: string,
): string {
  const origin = normalizeOrigin(baseUrl);
  const cleanCode = extractReferralCode(code);
  if (!cleanCode) {
    return `${origin}/tako-switch/download`;
  }
  return `${origin}/i/${encodeURIComponent(cleanCode)}`;
}

export function buildSignUpUrl(
  baseUrl?: string | null,
  rawCode?: string | null,
  medium?: InviteLinkMedium,
): string {
  const cleanCode = rawCode ? extractReferralCode(rawCode) : "";
  if (!cleanCode) {
    return `${normalizeOrigin(baseUrl)}/sign-up`;
  }
  return buildInviteLink(baseUrl, cleanCode, medium);
}

export function hasActiveTrial(program?: ReferralProgram | null): boolean {
  if (!program || !program.trialActive) return false;
  const raw = (program.trialUsd ?? "").trim();
  if (!raw || raw === "0") return false;
  const num = Number(raw);
  return Number.isFinite(num) && num > 0;
}

export function formatTrialUsd(program?: ReferralProgram | null): string | null {
  if (!hasActiveTrial(program)) return null;
  const num = Number(program!.trialUsd.trim());
  if (!Number.isFinite(num) || num <= 0) return null;
  if (Number.isInteger(num)) {
    return `$${num}`;
  }
  return `$${Number(num.toFixed(2))}`;
}

export function formatRebatePercent(bps?: number | null): string {
  if (!bps || bps <= 0) return "0%";
  const pct = bps / 100;
  return Number.isInteger(pct) ? `${pct}%` : `${Number(pct.toFixed(2))}%`;
}

export function formatUsd(val?: number | null): string {
  if (val == null || !Number.isFinite(val)) return "$0.00";
  const clamped = val < 0 ? 0 : val;
  return `$${clamped.toFixed(2)}`;
}

export function formatCompactNumber(val?: number | null): string {
  if (val == null || !Number.isFinite(val) || val <= 0) return "0";
  return Math.round(val).toLocaleString("en-US");
}

export function maskInviteCode(code: string): string {
  const trimmed = code.trim();
  if (trimmed.length <= 10) return trimmed;
  return `${trimmed.slice(0, 4)}…${trimmed.slice(-4)}`;
}

export function maskNickname(name?: string | null): string {
  const trimmed = (name ?? "").trim();
  if (!trimmed || trimmed.startsWith("cr_") || trimmed.includes("@")) {
    return "一位 Tako 用户";
  }
  const chars = Array.from(trimmed);
  if (chars.length === 0) return "一位 Tako 用户";
  return `${chars[0]}***`;
}

export interface ModelFamilyMeta {
  family: string;
  vendor: string;
  color: string;
}

export function inferModelFamily(modelName: string): ModelFamilyMeta {
  const lower = modelName.toLowerCase();
  if (lower.includes("opus")) {
    return { family: "Opus", vendor: "Anthropic", color: "#D97757" };
  }
  if (lower.includes("sonnet")) {
    return { family: "Sonnet", vendor: "Anthropic", color: "#D97757" };
  }
  if (lower.includes("haiku")) {
    return { family: "Haiku", vendor: "Anthropic", color: "#10B981" };
  }
  if (lower.includes("claude")) {
    return { family: "Claude", vendor: "Anthropic", color: "#D97757" };
  }
  if (
    lower.includes("gpt") ||
    lower.includes("codex") ||
    /^o[1-9](-|$|\b)/.test(lower) ||
    lower.includes("openai")
  ) {
    return { family: "GPT", vendor: "OpenAI", color: "#10A37F" };
  }
  if (lower.includes("gemini") || lower.includes("imagen") || lower.includes("veo")) {
    return { family: "Gemini", vendor: "Google", color: "#4285F4" };
  }
  if (lower.includes("deepseek")) {
    return { family: "DeepSeek", vendor: "DeepSeek", color: "#4D6BFE" };
  }
  if (lower.includes("glm") || lower.includes("chatglm") || lower.includes("zhipu")) {
    return { family: "GLM", vendor: "Zhipu", color: "#2563EB" };
  }
  if (lower.includes("kimi") || lower.includes("moonshot")) {
    return { family: "Kimi", vendor: "Moonshot", color: "#0EA5E9" };
  }
  if (lower.includes("grok")) {
    return { family: "Grok", vendor: "xAI", color: "#64748B" };
  }
  if (lower.includes("minimax") || lower.includes("abab")) {
    return { family: "MiniMax", vendor: "MiniMax", color: "#EC4899" };
  }
  if (lower.includes("mimo")) {
    return { family: "MiMo", vendor: "Xiaomi", color: "#F97316" };
  }
  if (lower.includes("swe")) {
    return { family: "SWE", vendor: "Tako SWE", color: "#6366F1" };
  }
  return { family: "Other", vendor: "其他模型", color: "#6C64F2" };
}

function formatUtcDateFromMs(ms: number): string {
  const d = new Date(ms);
  const yyyy = d.getUTCFullYear();
  const mm = String(d.getUTCMonth() + 1).padStart(2, "0");
  const dd = String(d.getUTCDate()).padStart(2, "0");
  return `${yyyy}-${mm}-${dd}`;
}

export function fillDailyGaps(
  daily: UsageDaily[],
  range?: UsageRange | null,
  daysFallback = 7,
): UsageDaily[] {
  const days = range?.days === 30 ? 30 : range?.days === 7 ? 7 : daysFallback === 30 ? 30 : 7;
  const isUtc = (range?.dayBucket ?? "").toLowerCase() === "utc";
  const offsetMs = isUtc ? 0 : 8 * 3600 * 1000;

  const endUnix = range?.end && range.end > 0 ? range.end : Math.floor(Date.now() / 1000);
  const byDate = new Map<string, UsageDaily>();
  for (const item of daily) {
    if (!item.date) continue;
    byDate.set(item.date, {
      date: item.date,
      consumeUsd: Math.max(0, Number(item.consumeUsd) || 0),
      creditUsd: Math.max(0, Number(item.creditUsd) || 0),
    });
  }

  // Anchor to the bucket day of endUnix
  const shiftedEndMs = endUnix * 1000 + offsetMs;
  const endDayMidnightUtcMs = Math.floor(shiftedEndMs / 86_400_000) * 86_400_000;

  const filled: UsageDaily[] = [];
  for (let i = days - 1; i >= 0; i -= 1) {
    const dayKey = formatUtcDateFromMs(endDayMidnightUtcMs - i * 86_400_000);
    const existing = byDate.get(dayKey);
    filled.push(
      existing ?? {
        date: dayKey,
        consumeUsd: 0,
        creditUsd: 0,
      },
    );
  }
  return filled;
}

export function formatDayBucketLabel(dayBucket?: string | null): string {
  if (!dayBucket) return "北京时间";
  if (dayBucket.toLowerCase() === "utc") return "UTC 日";
  return "北京时间";
}

export function formatShortDate(yyyyMmDd: string): string {
  const parts = yyyyMmDd.split("-");
  if (parts.length === 3) {
    return `${parts[1]}-${parts[2]}`;
  }
  return yyyyMmDd;
}

export function formatUnixDateShort(unixSecs?: number | null): string {
  if (!unixSecs || unixSecs <= 0) return "—";
  const ms = unixSecs * 1000 + 8 * 3600 * 1000;
  const d = new Date(ms);
  const mm = String(d.getUTCMonth() + 1).padStart(2, "0");
  const dd = String(d.getUTCDate()).padStart(2, "0");
  return `${mm}-${dd}`;
}

export function formatUnixTimeHHMM(unixSecs?: number | null): string {
  if (!unixSecs || unixSecs <= 0) return "—";
  const d = new Date(unixSecs * 1000);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

export function formatResetCountdown(resetTime?: number | null, nowSecs = Math.floor(Date.now() / 1000)): string {
  if (!resetTime || resetTime <= 0) return "";
  const diff = resetTime - nowSecs;
  if (diff <= 60) return "即将重置";
  const hours = Math.floor(diff / 3600);
  const mins = Math.floor((diff % 3600) / 60);
  if (hours >= 48) {
    const days = Math.ceil(hours / 24);
    return `${days} 天后重置`;
  }
  if (hours >= 1) {
    return mins > 0 ? `${hours}h ${mins}m 后重置` : `${hours}h 后重置`;
  }
  return `${mins}m 后重置`;
}

export function hasUsageActivity(usage?: DesktopUsage | null): boolean {
  if (!usage) return false;
  if (usage.summary.requests > 0 || usage.summary.totalConsumeUsd > 0) return true;
  return usage.daily.some((d) => d.consumeUsd > 0);
}

export interface ShareCopyInput {
  link: string;
  program?: ReferralProgram | null;
  usage?: DesktopUsage | null;
  days?: number;
}

export function buildShareCopy(style: ShareCopyStyle, input: ShareCopyInput): string {
  const trialUsdText = formatTrialUsd(input.program);
  const requests = input.usage?.summary.requests ?? 0;
  const topModel = input.usage?.topModels?.[0]?.model?.trim() || null;
  const days = input.days ?? input.usage?.range.days ?? 7;

  if (style === "concise") {
    if (trialUsdText) {
      return `我在用 Tako Switch，一键让 Claude Desktop / Codex / Antigravity 走同一个账号。新人注册送 ${trialUsdText} 体验金 👉 ${input.link}`;
    }
    return `我在用 Tako Switch，一键让 Claude Desktop / Codex / Antigravity 走同一个账号 👉 ${input.link}`;
  }

  if (style === "report") {
    const period = days >= 30 ? "近 30 天" : "本周";
    let lead: string;
    if (requests > 0 && topModel) {
      lead = `${period}用 Tako 跑了 ${formatCompactNumber(requests)} 次请求，主力 ${topModel}。`;
    } else if (requests > 0) {
      lead = `${period}用 Tako 跑了 ${formatCompactNumber(requests)} 次请求。`;
    } else {
      lead = "我在用 Tako Switch 统一管理 Claude / Codex / Antigravity。";
    }
    const cta = trialUsdText
      ? `注册链接送 ${trialUsdText}：${input.link}`
      : `注册链接：${input.link}`;
    return `${lead}${cta}`;
  }

  return `Claude / GPT / Gemini 同一把 Key，本地网关 + 6 合 1 MCP，免折腾。${input.link}`;
}

export function buildInviteRuleSummary(referral?: DesktopReferral | null): string {
  if (!referral) return "邀请好友注册使用 Tako，享付费返利";
  const trialUsdText = formatTrialUsd(referral.program);
  const rebateText = formatRebatePercent(referral.program.rebateRateBps);
  const parts: string[] = [];
  if (trialUsdText) {
    parts.push(`新人注册领 ${trialUsdText}`);
  }
  if (referral.program.rebateRateBps > 0) {
    parts.push(`直邀返 ${rebateText}`);
  }
  if (referral.program.seniorInviter) {
    const seniorText = formatRebatePercent(
      referral.program.seniorRebateRateBps || 300,
    );
    parts.push(`伞下裂变返 ${seniorText}`);
  }
  return parts.length > 0 ? parts.join(" · ") : "邀请好友注册使用 Tako";
}

export async function copyTextWithFallback(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Fall through to execCommand fallback
  }

  try {
    const textarea = document.createElement("textarea");
    textarea.value = text;
    textarea.setAttribute("readonly", "true");
    textarea.style.position = "fixed";
    textarea.style.left = "-9999px";
    textarea.style.top = "-9999px";
    document.body.appendChild(textarea);
    textarea.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(textarea);
    return ok;
  } catch {
    return false;
  }
}
