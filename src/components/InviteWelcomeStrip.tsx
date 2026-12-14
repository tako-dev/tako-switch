import { useEffect, useState } from "react";
import { ClipboardPaste, Gift, Loader2, LogIn, UserPlus, X } from "lucide-react";
import {
  api,
  type DesktopReferral,
  type GrowthSnapshot,
  type InviteHint,
} from "../lib/api";
import { extractReferralCode } from "../lib/growth";

interface InviteWelcomeStripProps {
  loggedIn: boolean;
  loggingIn: boolean;
  referral: DesktopReferral | null;
  onOAuthLogin: () => void;
  onOpenRegister: () => void;
  onBound: (snapshot: GrowthSnapshot) => void;
  onToast: (message: string) => void;
}

export function InviteWelcomeStrip({
  loggedIn,
  loggingIn,
  referral,
  onOAuthLogin,
  onOpenRegister,
  onBound,
  onToast,
}: InviteWelcomeStripProps) {
  const [hint, setHint] = useState<InviteHint | null>(null);
  const [dismissedAnon, setDismissedAnon] = useState(false);
  const [dismissedClaim, setDismissedClaim] = useState(false);
  const [claimInput, setClaimInput] = useState("");
  const [claiming, setClaiming] = useState(false);

  const canClaimNewAccountTrial = Boolean(
    loggedIn &&
      referral &&
      !referral.restricted &&
      !referral.inviterBound &&
      referral.canClaimLateTrial,
  );

  useEffect(() => {
    const shouldProbe = !loggedIn || canClaimNewAccountTrial;
    if (!shouldProbe || typeof api.detectInviteHint !== "function") return;
    let cancelled = false;
    void api
      .detectInviteHint(true)
      .then((res) => {
        if (cancelled || !res?.matched || !res.code) return;
        setHint(res);
        if (res.autoApply) {
          setClaimInput((prev) => (prev.trim() ? prev : res.code));
        }
      })
      .catch(() => {
        // Best-effort invite detection only
      });
    return () => {
      cancelled = true;
    };
  }, [loggedIn, canClaimNewAccountTrial]);

  const handlePaste = async () => {
    try {
      if (typeof api.readClipboardInviteCode === "function") {
        const nativeCode = await api.readClipboardInviteCode().catch(() => null);
        if (nativeCode) {
          setClaimInput(nativeCode);
          onToast(`已识别剪贴板口令：${nativeCode}`);
          return;
        }
      }
      if (navigator.clipboard?.readText) {
        const raw = await navigator.clipboard.readText();
        const extracted = extractReferralCode(raw);
        if (extracted) {
          setClaimInput(extracted);
          onToast(`已识别剪贴板口令：${extracted}`);
          return;
        }
      }
      onToast("剪贴板中未识别到有效邀请口令");
    } catch {
      onToast("请点击输入框后按 ⌘V / Ctrl+V 粘贴口令");
    }
  };

  const handleClaim = async (e: React.FormEvent) => {
    e.preventDefault();
    const extracted = extractReferralCode(claimInput);
    if (!extracted || claiming) return;
    setClaiming(true);
    try {
      const updated = await api.bindReferralInviter(extracted);
      setClaimInput("");
      onBound(updated);
      if (updated.lastBindTrialUsd) {
        onToast(`邀请口令已绑定，$${updated.lastBindTrialUsd} 体验额度已到账！`);
      } else {
        onToast("已绑定邀请口令！");
      }
    } catch (err) {
      onToast(err instanceof Error ? err.message : String(err));
    } finally {
      setClaiming(false);
    }
  };

  if (!loggedIn) {
    if (dismissedAnon || !hint?.matched || !hint.autoApply || !hint.code) {
      return null;
    }
    const sourceBadge =
      hint.source === "installer"
        ? "安装包已带码"
        : hint.source === "clipboard"
          ? "已识别剪贴板口令"
          : "已自动识别邀请来源";
    const trialLabel =
      hint.trialUsd && hint.trialUsd !== "0"
        ? ` $${hint.trialUsd}`
        : "";
    return (
      <div
        data-testid="invite-welcome-anon-strip"
        className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] pt-3"
      >
        <div className="rounded-[10px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/70 px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex items-center gap-2 min-w-0">
            <span className="h-6 w-6 rounded-[7px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
              <Gift className="h-3.5 w-3.5" />
            </span>
            <div className="text-[12px] text-[var(--text-primary)] min-w-0">
              <span className="font-semibold">
                专属邀请福利已就绪（口令 <code className="font-mono">{hint.code}</code>）
              </span>
              <span className="ml-1.5 text-[10.5px] px-1.5 py-0.5 rounded bg-[var(--bg-card)] text-[var(--accent)] font-medium">
                {sourceBadge}
              </span>
              <span className="text-[var(--text-secondary)] ml-1.5">
                点击登录或注册即可自动绑定并领取{trialLabel} 免费体验额度
              </span>
            </div>
          </div>
          <div className="flex items-center gap-1.5 shrink-0">
            <button
              type="button"
              onClick={onOAuthLogin}
              disabled={loggingIn}
              className="h-[28px] px-2.5 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[11.5px] font-medium inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
            >
              <LogIn className="h-3 w-3" />
              <span>浏览器一键登录领取</span>
            </button>
            <button
              type="button"
              onClick={onOpenRegister}
              className="h-[28px] px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-hover)] text-[var(--text-primary)] text-[11.5px] font-medium inline-flex items-center gap-1 cursor-pointer"
            >
              <UserPlus className="h-3 w-3" />
              <span>客户端注册</span>
            </button>
            <button
              type="button"
              onClick={() => setDismissedAnon(true)}
              className="p-1 rounded text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"
              aria-label="关闭邀请提示"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      </div>
    );
  }

  if (canClaimNewAccountTrial && !dismissedClaim) {
    return (
      <div
        data-testid="invite-welcome-claim-strip"
        className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] pt-3"
      >
        <form
          onSubmit={handleClaim}
          className="rounded-[10px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/60 px-3.5 py-2 flex flex-wrap items-center justify-between gap-2.5"
        >
          <div className="flex items-center gap-2 min-w-0">
            <span className="h-6 w-6 rounded-[7px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
              <Gift className="h-3.5 w-3.5" />
            </span>
            <span className="text-[12px] font-medium text-[var(--text-primary)]">
              新账号福利：有博主或好友分享的口令？输入口令立即补领免费体验额度
            </span>
          </div>
          <div className="flex items-center gap-1.5 flex-1 sm:flex-initial justify-end min-w-[260px]">
            <input
              type="text"
              value={claimInput}
              onChange={(e) => setClaimInput(e.target.value)}
              placeholder="输入口令如 TAKO88 或粘贴【Tako口令:...】"
              disabled={claiming}
              className="w-[210px] max-w-full h-[28px] px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] text-[11.5px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none focus:border-[var(--accent)]"
            />
            <button
              type="button"
              onClick={() => void handlePaste()}
              disabled={claiming}
              className="h-[28px] px-2 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-hover)] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 shrink-0 cursor-pointer"
            >
              <ClipboardPaste className="h-3 w-3" />
              <span>粘贴口令</span>
            </button>
            <button
              type="submit"
              disabled={claiming || !claimInput.trim()}
              className="h-[28px] px-2.5 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[11.5px] font-medium inline-flex items-center gap-1 shrink-0 cursor-pointer disabled:opacity-50"
            >
              {claiming && <Loader2 className="h-3 w-3 animate-spin" />}
              <span>立即领取</span>
            </button>
            <button
              type="button"
              onClick={() => setDismissedClaim(true)}
              className="p-1 rounded text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"
              aria-label="关闭口令补领提示"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </form>
      </div>
    );
  }

  return null;
}
