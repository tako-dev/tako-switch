import { useMemo, useState } from "react";
import {
  AlertTriangle,
  Check,
  ClipboardPaste,
  Copy,
  Download,
  Gift,
  Link2,
  Loader2,
  MessageSquareQuote,
  UserPlus,
} from "lucide-react";
import { api, type DesktopReferral } from "../../lib/api";
import {
  buildInviteCommandCopywriting,
  buildInviteDownloadLink,
  buildInviteLink,
  buildInviteRuleSummary,
  copyTextWithFallback,
  extractReferralCode,
  formatCompactNumber,
  formatUnixDateShort,
  formatUsd,
} from "../../lib/growth";

interface InviteCenterProps {
  referral: DesktopReferral | null;
  baseUrl?: string | null;
  loading: boolean;
  onBindInviter: (code: string) => Promise<string | void>;
  onToast: (message: string) => void;
}

export function InviteCenter({
  referral,
  baseUrl,
  loading,
  onBindInviter,
  onToast,
}: InviteCenterProps) {
  const [copiedKind, setCopiedKind] = useState<
    "code" | "link" | "download" | "command" | null
  >(null);
  const [inviterCode, setInviterCode] = useState("");
  const [binding, setBinding] = useState(false);
  const [bindError, setBindError] = useState<string | null>(null);
  const [manualCopyText, setManualCopyText] = useState<string | null>(null);

  const copyLink = useMemo(() => {
    if (!referral?.code) return "";
    return buildInviteLink(baseUrl, referral.code, "copy", referral.signUpPath);
  }, [baseUrl, referral?.code, referral?.signUpPath]);

  const downloadLink = useMemo(() => {
    if (!referral?.code) return "";
    return buildInviteDownloadLink(baseUrl, referral.code);
  }, [baseUrl, referral?.code]);

  const commandCopywriting = useMemo(() => {
    if (!referral?.code) return "";
    return buildInviteCommandCopywriting(
      baseUrl,
      referral.code,
      referral.program.trialActive ? referral.program.trialUsd : null,
    );
  }, [
    baseUrl,
    referral?.code,
    referral?.program.trialActive,
    referral?.program.trialUsd,
  ]);

  const ruleSummary = useMemo(() => buildInviteRuleSummary(referral), [referral]);

  const handleCopy = async (
    kind: "code" | "link" | "download" | "command",
    value: string,
  ) => {
    if (!value) return;
    const ok = await copyTextWithFallback(value);
    if (ok) {
      setManualCopyText(null);
      setCopiedKind(kind);
      window.setTimeout(() => setCopiedKind((prev) => (prev === kind ? null : prev)), 1800);
      onToast(
        kind === "code"
          ? "邀请码已复制"
          : kind === "download"
            ? "下载链接已复制"
            : kind === "command"
              ? "推广口令文案已复制，发给好友复制后打开客户端即可自动识别"
              : "邀请链接已复制",
      );
      void api.trackGrowthShare(kind === "command" ? "copy_text" : "copy_link");
    } else {
      setManualCopyText(value);
      onToast("自动复制受限，请选中下方文本按 ⌘C / Ctrl+C 复制");
    }
  };

  const handlePasteClipboardToken = async () => {
    try {
      if (typeof api.readClipboardInviteCode === "function") {
        const nativeCode = await api.readClipboardInviteCode().catch(() => null);
        if (nativeCode) {
          setInviterCode(nativeCode);
          if (bindError) setBindError(null);
          onToast(`已识别剪贴板口令：${nativeCode}`);
          return;
        }
      }
      if (navigator.clipboard?.readText) {
        const text = await navigator.clipboard.readText();
        const extracted = extractReferralCode(text);
        if (extracted) {
          setInviterCode(extracted);
          if (bindError) setBindError(null);
          onToast(`已识别剪贴板口令：${extracted}`);
          return;
        }
      }
      onToast("剪贴板中未识别到有效邀请口令");
    } catch {
      onToast("请点击输入框后按 ⌘V / Ctrl+V 粘贴口令");
    }
  };

  const handleSubmitInviter = async (e: React.FormEvent) => {
    e.preventDefault();
    const extracted = extractReferralCode(inviterCode);
    if (!extracted || binding) return;
    setBinding(true);
    setBindError(null);
    try {
      const grantedUsd = await onBindInviter(extracted);
      setInviterCode("");
      if (grantedUsd) {
        onToast(`邀请口令已绑定，$${grantedUsd} 体验额度已到账！`);
      } else {
        onToast("已绑定好友邀请人，对方后续可获得返利");
      }
    } catch (err) {
      setBindError(err instanceof Error ? err.message : String(err));
    } finally {
      setBinding(false);
    }
  };

  return (
    <section
      data-testid="growth-invite-center"
      className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-3 min-w-0"
    >
      <div className="flex items-center justify-between gap-2 flex-wrap">
        <div className="flex items-center gap-2 min-w-0">
          <span className="h-6 w-6 rounded-[7px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
            <Gift className="h-3.5 w-3.5" strokeWidth={1.9} />
          </span>
          <h2 className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
            邀请中心
          </h2>
          {referral?.program.seniorInviter && (
            <span
              data-testid="growth-senior-sharer-badge"
              className="text-[10.5px] font-semibold px-1.5 py-0.5 rounded-[5px] bg-[var(--coral-soft)] text-[var(--coral)] shrink-0"
            >
              高级分享者
            </span>
          )}
        </div>
        <span
          data-testid="growth-invite-rule"
          className="text-[11px] font-medium px-2 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] truncate max-w-full"
        >
          {ruleSummary}
        </span>
      </div>

      {loading && !referral ? (
        <div className="h-[180px] rounded-[9px] bg-[var(--bg-subtle)] animate-pulse" />
      ) : !referral ? (
        <div className="rounded-[9px] border border-dashed border-[var(--border)] bg-[var(--bg-subtle)]/50 px-3 py-5 text-center text-[12px] text-[var(--text-secondary)]">
          暂时无法加载邀请信息，请稍后点击顶部刷新按钮重试。
        </div>
      ) : (
        <>
          {/* State B: Late-bind inviter banner (72h new accounts claim welcome trial directly) */}
          {!referral.inviterBound && (
            <form
              data-testid="growth-bind-inviter-banner"
              onSubmit={handleSubmitInviter}
              className="rounded-[9px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/55 px-2.5 py-2 flex flex-col gap-1.5"
            >
              <div className="flex items-center justify-between gap-1.5 text-[11.5px] font-medium text-[var(--text-primary)]">
                <div className="flex items-center gap-1.5 min-w-0">
                  <UserPlus className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
                  <span>
                    {referral.canClaimLateTrial
                      ? "新账号专享：输入博主/好友口令，立即补领新客免费体验额度"
                      : "有朋友推荐你来的吗？补填邀请码，帮 TA 拿返利"}
                  </span>
                </div>
                <button
                  type="button"
                  onClick={() => void handlePasteClipboardToken()}
                  disabled={binding}
                  className="text-[11px] font-medium text-[var(--accent)] hover:underline inline-flex items-center gap-1 shrink-0 cursor-pointer"
                >
                  <ClipboardPaste className="h-3 w-3" />
                  <span>粘贴口令</span>
                </button>
              </div>
              <div className="flex items-center gap-1.5">
                <input
                  type="text"
                  data-testid="growth-bind-inviter-input"
                  value={inviterCode}
                  onChange={(e) => {
                    setInviterCode(e.target.value);
                    if (bindError) setBindError(null);
                  }}
                  placeholder="输入口令如 TAKO88 或粘贴【Tako口令:...】"
                  disabled={binding}
                  className="flex-1 min-w-0 h-[28px] px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] text-[11.5px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none focus:border-[var(--accent)]"
                />
                <button
                  type="submit"
                  data-testid="growth-bind-inviter-submit"
                  disabled={binding || !inviterCode.trim()}
                  className="h-[28px] px-2.5 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[11.5px] font-medium inline-flex items-center gap-1 shrink-0 transition cursor-pointer disabled:opacity-50"
                >
                  {binding && <Loader2 className="h-3 w-3 animate-spin" />}
                  <span>{referral.canClaimLateTrial ? "立即领取" : "补填"}</span>
                </button>
              </div>
              {bindError && (
                <p
                  data-testid="growth-bind-inviter-error"
                  className="text-[11px] text-[var(--danger)]"
                >
                  {bindError}
                </p>
              )}
            </form>
          )}

          {/* Rewards frozen alert */}
          {referral.rewardsFrozen && (
            <div
              data-testid="growth-rewards-frozen"
              className="rounded-[9px] border border-[var(--warning-border)] bg-[var(--warning-soft)] px-2.5 py-2 flex items-center gap-2 text-[11.5px] text-[var(--warning)]"
            >
              <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
              <span>返利已暂停，请联系客服处理；分享与注册链接仍可正常使用。</span>
            </div>
          )}

          {/* Invite code + link copy rows */}
          <div className="flex flex-col gap-1.5">
            <div className="flex items-center justify-between gap-2 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/60 px-2.5 py-1.5 min-w-0">
              <div className="flex items-center gap-2 min-w-0">
                <span className="text-[11px] text-[var(--text-muted)] shrink-0">
                  邀请码
                </span>
                <code
                  data-testid="growth-invite-code"
                  className="text-[12px] font-mono font-semibold text-[var(--text-primary)] truncate"
                  title={referral.code}
                >
                  {referral.code}
                </code>
              </div>
              <button
                type="button"
                data-testid="growth-copy-code"
                onClick={() => void handleCopy("code", referral.code)}
                className="h-[24px] px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-hover)] text-[11px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 shrink-0 transition cursor-pointer"
              >
                {copiedKind === "code" ? (
                  <>
                    <Check className="h-3 w-3 text-[var(--success)]" />
                    <span>已复制</span>
                  </>
                ) : (
                  <>
                    <Copy className="h-3 w-3" />
                    <span>复制</span>
                  </>
                )}
              </button>
            </div>

            <div className="flex items-center justify-between gap-2 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/60 px-2.5 py-1.5 min-w-0">
              <div className="flex items-center gap-1.5 min-w-0">
                <Link2 className="h-3.5 w-3.5 text-[var(--text-muted)] shrink-0" />
                <span
                  data-testid="growth-invite-link-preview"
                  className="text-[11.5px] text-[var(--text-secondary)] truncate"
                  title={copyLink}
                >
                  {copyLink}
                </span>
              </div>
              <button
                type="button"
                data-testid="growth-copy-link"
                onClick={() => void handleCopy("link", copyLink)}
                className="h-[24px] px-2 rounded-[6px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[11px] font-medium inline-flex items-center gap-1 shrink-0 transition cursor-pointer"
              >
                {copiedKind === "link" ? (
                  <>
                    <Check className="h-3 w-3" />
                    <span>已复制</span>
                  </>
                ) : (
                  <>
                    <Copy className="h-3 w-3" />
                    <span>复制链接</span>
                  </>
                )}
              </button>
            </div>

            <div className="flex items-center justify-between gap-2 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/60 px-2.5 py-1.5 min-w-0">
              <div className="flex items-center gap-1.5 min-w-0">
                <Download
                  className="h-3.5 w-3.5 text-[var(--text-muted)] shrink-0"
                  strokeWidth={1.9}
                />
                <span
                  data-testid="growth-invite-download-link-preview"
                  className="text-[11.5px] text-[var(--text-secondary)] truncate"
                  title={downloadLink}
                >
                  {downloadLink}
                </span>
              </div>
              <button
                type="button"
                data-testid="growth-copy-download-link"
                onClick={() => void handleCopy("download", downloadLink)}
                className="h-[24px] px-2 rounded-[6px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[11px] font-medium inline-flex items-center gap-1 shrink-0 transition cursor-pointer"
              >
                {copiedKind === "download" ? (
                  <>
                    <Check className="h-3 w-3" />
                    <span>已复制</span>
                  </>
                ) : (
                  <>
                    <Copy className="h-3 w-3" />
                    <span>复制下载链接</span>
                  </>
                )}
              </button>
            </div>

            <div className="flex items-center justify-between gap-2 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/60 px-2.5 py-1.5 min-w-0">
              <div className="flex items-center gap-1.5 min-w-0">
                <MessageSquareQuote
                  className="h-3.5 w-3.5 text-[var(--text-muted)] shrink-0"
                  strokeWidth={1.9}
                />
                <span
                  data-testid="growth-invite-command-preview"
                  className="text-[11.5px] text-[var(--text-secondary)] truncate"
                  title={commandCopywriting}
                >
                  【Tako口令:{referral.code}】（发微信/评论区自动识别）
                </span>
              </div>
              <button
                type="button"
                data-testid="growth-copy-command-token"
                onClick={() => void handleCopy("command", commandCopywriting)}
                className="h-[24px] px-2 rounded-[6px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/75 hover:bg-[var(--accent-soft)] text-[var(--accent)] text-[11px] font-medium inline-flex items-center gap-1 shrink-0 transition cursor-pointer"
              >
                {copiedKind === "command" ? (
                  <>
                    <Check className="h-3 w-3" />
                    <span>已复制</span>
                  </>
                ) : (
                  <>
                    <Copy className="h-3 w-3" />
                    <span>复制推广口令</span>
                  </>
                )}
              </button>
            </div>
          </div>

          {manualCopyText && (
            <div className="rounded-[8px] border border-[var(--warning-border)] bg-[var(--warning-soft)]/70 p-2 flex flex-col gap-1">
              <span className="text-[11px] text-[var(--warning)]">
                请手动全选复制：
              </span>
              <input
                type="text"
                readOnly
                value={manualCopyText}
                onFocus={(e) => e.currentTarget.select()}
                className="w-full h-[26px] px-2 rounded border border-[var(--border)] bg-[var(--bg-card)] text-[11px] font-mono text-[var(--text-primary)]"
              />
            </div>
          )}

          {/* Referral Stats Grid (PC-first layout without permanent QR clutter) */}
          <div className="grid grid-cols-3 gap-2 pt-0.5 tabular-nums min-w-0">
            <div className="rounded-[9px] bg-[var(--bg-subtle)]/70 px-2.5 py-2 flex flex-col gap-0.5 min-w-0">
              <span className="text-[11px] text-[var(--text-secondary)] truncate">
                已邀请好友
              </span>
              <strong
                data-testid="growth-stat-invitees"
                className="text-[14px] font-semibold text-[var(--text-primary)] truncate"
              >
                {formatCompactNumber(referral.stats.inviteeTotal)} 人
              </strong>
              {referral.program.seniorInviter && (
                <span className="text-[10.5px] text-[var(--text-muted)] truncate">
                  伞下裂变 +
                  {formatCompactNumber(
                    referral.stats.indirectInviteeTotal ?? 0,
                  )}{" "}
                  人
                </span>
              )}
            </div>

            <div className="rounded-[9px] bg-[var(--bg-subtle)]/70 px-2.5 py-2 flex flex-col gap-0.5 min-w-0">
              <span className="text-[11px] text-[var(--text-secondary)] truncate">
                本月返利
              </span>
              <strong
                data-testid="growth-stat-month-rebate"
                className="text-[14px] font-semibold text-[var(--success)] truncate"
              >
                {formatUsd(referral.stats.currentMonthRebateUsd)}
              </strong>
            </div>

            <div className="rounded-[9px] bg-[var(--bg-subtle)]/70 px-2.5 py-2 flex flex-col gap-0.5 min-w-0">
              <span className="text-[11px] text-[var(--text-secondary)] truncate">
                累计返利
              </span>
              <strong className="text-[14px] font-semibold text-[var(--text-primary)] truncate">
                {formatUsd(referral.stats.totalRebateUsd)}
              </strong>
            </div>
          </div>

          {(referral.program.availableSlots > 0 ||
            referral.program.rewardedInviteLimit > 0) && (
            <div className="flex items-center justify-between gap-2 flex-wrap text-[11px] tabular-nums">
              {referral.program.availableSlots > 0 && (
                <span className="text-[var(--accent)] bg-[var(--accent-soft)]/70 rounded-[6px] px-2 py-0.5 truncate max-w-full">
                  高额体验金名额 {referral.program.availableSlots} 个
                  {referral.program.slotExpiringAt > 0
                    ? `（${formatUnixDateShort(referral.program.slotExpiringAt)} 到期）`
                    : ""}
                </span>
              )}
              {referral.program.rewardedInviteLimit > 0 && (
                <span className="text-[var(--text-muted)]">
                  周期奖励进度 {referral.program.rewardedInvitesUsed} /{" "}
                  {referral.program.rewardedInviteLimit}
                </span>
              )}
            </div>
          )}
        </>
      )}
    </section>
  );
}
