import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  Building2,
  Check,
  CheckCircle2,
  Clock,
  Copy,
  ExternalLink,
  Gift,
  KeyRound,
  Loader2,
  LogIn,
  RefreshCw,
  ShieldCheck,
  UserPlus,
  Users,
  Wallet,
  WifiOff,
} from "lucide-react";
import {
  api,
  type AccountStatus,
  type GrowthSnapshot,
} from "../lib/api";
import {
  buildInviteLink,
  buildSignUpUrl,
  copyTextWithFallback,
  formatResetCountdown,
  formatTokenExpiryLabel,
  formatUnixDateShort,
  formatUnixTimeHHMM,
  formatUsd,
  isEnterpriseAccount,
  isTokenUnlimited,
  normalizeOrigin,
  resolveEnterpriseRemainUsd,
  resolveEnterpriseUsedUsd,
} from "../lib/growth";
import { calcPercent } from "./UiPrimitives";
import { InviteCenter } from "./growth/InviteCenter";
import { ShareToolbox } from "./growth/ShareToolbox";
import { TopModels } from "./growth/TopModels";
import { UsageTrend } from "./growth/UsageTrend";

interface GrowthPanelProps {
  account?: AccountStatus;
  baseUrl?: string | null;
  refreshNonce: number;
  autoOpenPoster?: boolean;
  onAutoOpenPosterHandled?: () => void;
  loggingIn: boolean;
  switchingKeyId: string | null;
  onOAuthLogin: () => void;
  onOpenKeyModal: () => void;
  onSwitchKey: (keyId: string) => void;
  onGoHome: () => void;
  onSummaryUpdated?: (snap: GrowthSnapshot) => void;
  onToast: (message: string) => void;
}

const FOCUS_REFRESH_THRESHOLD_SECS = 300;

function renderWindowBars(
  snapshot: GrowthSnapshot | null,
  account?: AccountStatus,
) {
  const usageWindows = snapshot?.usage?.windows ?? [];
  if (usageWindows.length > 0) {
    return usageWindows.map((win) => {
      const pct = Math.min(100, Math.max(0, Math.round(win.percent)));
      const resetText = formatResetCountdown(win.resetTime);
      return {
        key: `${win.name}-${win.periodUnit}-${win.periodValue}`,
        label: win.name || `${win.periodValue}${win.periodUnit}`,
        percent: pct,
        detail: `${formatUsd(win.usedUsd)} / ${formatUsd(win.limitUsd)}`,
        resetText,
        exceeded: win.exceeded || pct >= 100,
      };
    });
  }

  // Fallback to legacy AccountStatus.quota (5h / daily / 7d)
  const q = account?.quota;
  if (!q) return [];
  const items: {
    key: string;
    label: string;
    percent: number;
    detail: string;
    resetText: string;
    exceeded: boolean;
  }[] = [];

  if (q.windowCostLimit > 0) {
    const pct = calcPercent(q.windowUsed, q.windowCostLimit);
    const hours = Math.round(q.windowMinutes / 60) || 5;
    items.push({
      key: "legacy-window",
      label: `${hours}h 窗口`,
      percent: pct,
      detail: `${formatUsd(q.windowUsed)} / ${formatUsd(q.windowCostLimit)}`,
      resetText: "",
      exceeded: pct >= 100,
    });
  }
  if (q.dailyCostLimit > 0) {
    const pct = calcPercent(q.dailyUsed, q.dailyCostLimit);
    items.push({
      key: "legacy-daily",
      label: "今日额度",
      percent: pct,
      detail: `${formatUsd(q.dailyUsed)} / ${formatUsd(q.dailyCostLimit)}`,
      resetText: "",
      exceeded: pct >= 100,
    });
  }
  if (q.weeklyCostLimit > 0) {
    const pct = calcPercent(q.weeklyUsed, q.weeklyCostLimit);
    items.push({
      key: "legacy-weekly",
      label: "7 天周期",
      percent: pct,
      detail: `${formatUsd(q.weeklyUsed)} / ${formatUsd(q.weeklyCostLimit)}`,
      resetText: "",
      exceeded: pct >= 100,
    });
  }
  return items;
}

export function GrowthPanel({
  account,
  baseUrl,
  refreshNonce,
  autoOpenPoster = false,
  onAutoOpenPosterHandled,
  loggingIn,
  switchingKeyId,
  onOAuthLogin,
  onOpenKeyModal,
  onSwitchKey,
  onGoHome,
  onSummaryUpdated,
  onToast,
}: GrowthPanelProps) {
  const [days, setDays] = useState<7 | 30>(7);
  const [snapshot, setSnapshot] = useState<GrowthSnapshot | null>(null);
  const [loading, setLoading] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [guestAffCode, setGuestAffCode] = useState("");
  const [copiedEmptyLink, setCopiedEmptyLink] = useState(false);

  const isLoggedIn = Boolean(account?.loggedIn);
  const effectiveBaseUrl = account?.baseUrl || baseUrl;
  const origin = normalizeOrigin(effectiveBaseUrl);

  const accountIdentity = isLoggedIn
    ? `${account?.activeKeyId ?? ""}|${account?.maskedKey ?? ""}|${account?.accountMode ?? ""}`
    : "logged_out";

  const activeIdentityRef = useRef(accountIdentity);
  activeIdentityRef.current = accountIdentity;
  const onSummaryUpdatedRef = useRef(onSummaryUpdated);
  onSummaryUpdatedRef.current = onSummaryUpdated;
  const requestSeqRef = useRef(0);
  const lastFetchedUnixRef = useRef(0);
  const prevIdentityRef = useRef(accountIdentity);

  const fetchTwoStep = useCallback(
    async (targetDays: 7 | 30, skipCacheRead = false) => {
      if (!isLoggedIn) {
        setSnapshot(null);
        setLoading(false);
        setRefreshing(false);
        return;
      }

      const seq = ++requestSeqRef.current;
      const capturedIdentity = activeIdentityRef.current;

      if (!skipCacheRead) {
        setLoading(true);
        try {
          const cached = await api.getGrowthSnapshot(false, targetDays);
          if (
            requestSeqRef.current !== seq ||
            activeIdentityRef.current !== capturedIdentity
          ) {
            return;
          }
          if (cached.usage || cached.referral || !cached.supported) {
            setSnapshot(cached);
          }
        } catch {
          // Ignore cache-read errors; network fetch follows immediately
        }
      }

      setRefreshing(true);
      try {
        const fresh = await api.getGrowthSnapshot(true, targetDays);
        if (
          requestSeqRef.current !== seq ||
          activeIdentityRef.current !== capturedIdentity
        ) {
          return;
        }
        setSnapshot(fresh);
        if (fresh.fetchedAtUnix > 0) {
          lastFetchedUnixRef.current = fresh.fetchedAtUnix;
        }
        if (targetDays === 7) {
          onSummaryUpdatedRef.current?.(fresh);
        }
      } catch (err) {
        if (
          requestSeqRef.current !== seq ||
          activeIdentityRef.current !== capturedIdentity
        ) {
          return;
        }
        setSnapshot((prev) =>
          prev
            ? {
                ...prev,
                stale: true,
                error: err instanceof Error ? err.message : String(err),
              }
            : {
                supported: true,
                accountKey: null,
                fetchedAtUnix: 0,
                stale: true,
                usage: null,
                referral: null,
                error: err instanceof Error ? err.message : String(err),
              },
        );
      } finally {
        if (
          requestSeqRef.current === seq &&
          activeIdentityRef.current === capturedIdentity
        ) {
          setLoading(false);
          setRefreshing(false);
        }
      }
    },
    [isLoggedIn],
  );

  // Immediately wipe snapshot when switching account/key to guarantee zero cross-account flash
  useEffect(() => {
    if (prevIdentityRef.current !== accountIdentity) {
      prevIdentityRef.current = accountIdentity;
      lastFetchedUnixRef.current = 0;
      setSnapshot(null);
    }
    void fetchTwoStep(days, false);
  }, [accountIdentity, days, fetchTwoStep]);

  // Topbar manual refresh trigger
  const prevNonceRef = useRef(refreshNonce);
  useEffect(() => {
    if (refreshNonce !== prevNonceRef.current) {
      prevNonceRef.current = refreshNonce;
      if (isLoggedIn) {
        void fetchTwoStep(days, true);
      }
    }
  }, [refreshNonce, isLoggedIn, days, fetchTwoStep]);

  // Window focus auto-refresh when data is older than 5 minutes
  useEffect(() => {
    if (!isLoggedIn) return;
    const onFocus = () => {
      const nowSecs = Math.floor(Date.now() / 1000);
      if (
        lastFetchedUnixRef.current > 0 &&
        nowSecs - lastFetchedUnixRef.current > FOCUS_REFRESH_THRESHOLD_SECS
      ) {
        void fetchTwoStep(days, true);
      }
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [isLoggedIn, days, fetchTwoStep]);

  const handleBindInviter = useCallback(
    async (code: string): Promise<string | void> => {
      const capturedIdentity = activeIdentityRef.current;
      const updated = await api.bindReferralInviter(code);
      if (activeIdentityRef.current !== capturedIdentity) return;
      setSnapshot((prev) => {
        if (days === 7 || !prev?.usage) {
          return updated;
        }
        return {
          ...prev,
          referral: updated.referral,
          lastBindTrialUsd: updated.lastBindTrialUsd,
          fetchedAtUnix: updated.fetchedAtUnix || prev.fetchedAtUnix,
          stale: false,
          error: null,
        };
      });
      onSummaryUpdatedRef.current?.(updated);
      return updated.lastBindTrialUsd ?? undefined;
    },
    [days],
  );

  const handleCopyEmptyInviteLink = async () => {
    if (!snapshot?.referral?.code) return;
    const link = buildInviteLink(
      effectiveBaseUrl,
      snapshot.referral.code,
      "copy",
      snapshot.referral.signUpPath,
    );
    const ok = await copyTextWithFallback(link);
    if (ok) {
      setCopiedEmptyLink(true);
      window.setTimeout(() => setCopiedEmptyLink(false), 1800);
      onToast("邀请链接已复制");
      void api.trackGrowthShare("copy_link");
    } else {
      onToast("自动复制受限，请在上方邀请中心复制链接");
    }
  };

  const isEnterprise = isEnterpriseAccount(account, snapshot);

  useEffect(() => {
    if (autoOpenPoster && isEnterprise) {
      onAutoOpenPosterHandled?.();
    }
  }, [autoOpenPoster, isEnterprise, onAutoOpenPosterHandled]);

  const windowBars = useMemo(
    () => (isEnterprise ? [] : renderWindowBars(snapshot, account)),
    [isEnterprise, snapshot, account],
  );

  // --- Unauthenticated views (State C & State D) ---
  if (!isLoggedIn) {
    const savedKeys = account?.savedKeys ?? [];
    if (savedKeys.length > 0) {
      // State C: Logged out, but has saved local keys
      return (
        <div
          data-testid="growth-saved-keys-prompt"
          className="tako-page-sub flex flex-col"
        >
          <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] p-5 flex flex-col gap-4 max-w-[780px] mx-auto w-full">
            <div className="flex items-start gap-3">
              <span className="h-10 w-10 rounded-[11px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
                <KeyRound className="h-5 w-5" />
              </span>
              <div className="min-w-0">
                <h2 className="text-[15px] font-semibold text-[var(--text-primary)]">
                  重新激活密钥查看用量与邀请
                </h2>
                <p className="text-[12.5px] text-[var(--text-secondary)] mt-1 leading-relaxed">
                  你已退出当前会话，本地仍保留 {savedKeys.length} 把密钥。重新启用后即可查看消耗趋势、Top 模型与专属邀请返利。
                </p>
              </div>
            </div>

            <div className="flex flex-col gap-1.5">
              {savedKeys.map((item) => {
                const isBusy = switchingKeyId === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    disabled={Boolean(switchingKeyId)}
                    onClick={() => onSwitchKey(item.id)}
                    className="w-full rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)]/50 hover:bg-[var(--bg-hover)] hover:border-[var(--accent-border)] px-3 py-2 flex items-center justify-between gap-2 text-left transition cursor-pointer disabled:opacity-55"
                  >
                    <div className="min-w-0">
                      <div className="text-[12.5px] font-medium text-[var(--text-primary)] truncate">
                        {item.displayLabel || item.maskedKey}
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)] font-mono">
                        {item.maskedKey}
                      </div>
                    </div>
                    <span className="text-[12px] font-medium text-[var(--accent)] inline-flex items-center gap-1 shrink-0">
                      {isBusy && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                      <span>重新激活</span>
                    </span>
                  </button>
                );
              })}
            </div>

            <div className="flex items-center flex-wrap gap-2 pt-1">
              <button
                type="button"
                disabled={loggingIn}
                onClick={onOAuthLogin}
                className="h-[32px] px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50"
              >
                {loggingIn ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <LogIn className="h-3.5 w-3.5" />
                )}
                <span>登录其他账号</span>
              </button>
              <button
                type="button"
                onClick={() => void api.openUrl(buildSignUpUrl(effectiveBaseUrl))}
                className="h-[32px] px-3.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer"
              >
                <ExternalLink className="h-3.5 w-3.5" />
                <span>去网页注册新账号</span>
              </button>
            </div>
          </section>
        </div>
      );
    }

    // State D: Fresh install / never logged in
    const handleOpenWithAff = (e: React.FormEvent) => {
      e.preventDefault();
      const targetUrl = buildSignUpUrl(effectiveBaseUrl, guestAffCode);
      void api.openUrl(targetUrl);
    };

    return (
      <div
        data-testid="growth-guest-onboarding"
        className="tako-page-sub flex flex-col"
      >
        <section className="tako-card-surface border border-[var(--accent-border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] p-5 flex flex-col gap-4 max-w-[780px] mx-auto w-full">
          <div className="flex items-start gap-3">
            <span className="h-10 w-10 rounded-[11px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
              <Gift className="h-5 w-5" />
            </span>
            <div className="min-w-0">
              <h2 className="text-[15px] font-semibold text-[var(--text-primary)]">
                注册 Tako，领取新人体验金并解锁用量与邀请中心
              </h2>
              <p className="text-[12.5px] text-[var(--text-secondary)] mt-1 leading-relaxed">
                一个账号畅用 Claude Desktop、Codex、Antigravity 与 WorkBuddy，实时追踪消耗趋势，邀请好友还可获得钱包返利。
              </p>
            </div>
          </div>

          <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 px-3.5 py-2.5 text-[12px] text-[var(--text-secondary)] flex flex-col sm:flex-row sm:items-center gap-1.5 sm:gap-4">
            <span>
              <strong className="text-[var(--text-primary)]">①</strong>{" "}
              在浏览器完成账号注册
            </span>
            <span className="hidden sm:inline text-[var(--text-muted)]">→</span>
            <span>
              <strong className="text-[var(--text-primary)]">②</strong>{" "}
              回到 Tako Switch 点「登录 Tako」自动授权
            </span>
          </div>

          <div className="flex items-center flex-wrap gap-2">
            <button
              type="button"
              data-testid="growth-guest-signup"
              onClick={() => void api.openUrl(buildSignUpUrl(effectiveBaseUrl))}
              className="h-[34px] px-4 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[12.5px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer"
            >
              <ExternalLink className="h-3.5 w-3.5" />
              <span>还没有账号？去注册</span>
            </button>
            <button
              type="button"
              data-testid="growth-guest-login"
              disabled={loggingIn}
              onClick={onOAuthLogin}
              className="h-[34px] px-4 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50"
            >
              {loggingIn ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <LogIn className="h-3.5 w-3.5" />
              )}
              <span>已有账号，登录 Tako</span>
            </button>
          </div>

          <form
            onSubmit={handleOpenWithAff}
            className="pt-3 border-t border-[var(--border)] flex flex-col gap-2"
          >
            <label
              htmlFor="growth-guest-aff-input"
              className="text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5"
            >
              <UserPlus className="h-3.5 w-3.5 text-[var(--accent)]" />
              <span>朋友给了邀请码或邀请链接？</span>
            </label>
            <div className="flex items-center gap-2">
              <input
                id="growth-guest-aff-input"
                type="text"
                data-testid="growth-guest-aff-input"
                value={guestAffCode}
                onChange={(e) => setGuestAffCode(e.target.value)}
                placeholder="输入好友的邀请码，或直接粘贴整条邀请链接"
                className="flex-1 min-w-0 h-[33px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/40 text-[12px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none focus:border-[var(--accent)]"
              />
              <button
                type="submit"
                data-testid="growth-guest-aff-submit"
                disabled={!guestAffCode.trim()}
                className="h-[33px] px-3.5 rounded-[8px] bg-[var(--btn-dark-bg)] hover:bg-[var(--btn-dark-hover)] text-[var(--btn-dark-fg)] text-[12px] font-medium shrink-0 transition cursor-pointer disabled:opacity-45"
              >
                带邀请码去注册
              </button>
            </div>
          </form>
        </section>
      </div>
    );
  }

  // --- Logged-in views ---
  const isUnsupported =
    snapshot?.supported === false ||
    (snapshot === null && account?.growthSupported === false);

  const tokenUnlimited = isEnterprise && isTokenUnlimited(account, snapshot?.usage);
  const remainUsd = isEnterprise
    ? resolveEnterpriseRemainUsd(account, snapshot?.usage)
    : (snapshot?.usage?.account.remainUsd ?? account?.walletRemainUsd ?? null);
  const usedUsd = isEnterprise
    ? resolveEnterpriseUsedUsd(account, snapshot?.usage)
    : (snapshot?.usage?.account.usedUsd ?? account?.walletUsedUsd ?? null);
  const planName = isEnterprise
    ? null
    : snapshot?.usage?.account.planName || account?.planName || null;
  const tokenExpiry = isEnterprise
    ? formatTokenExpiryLabel(
        snapshot?.usage?.token?.expiredTime ?? account?.tokenQuota?.expiredTime,
      )
    : null;
  const enterpriseTotalUsd =
    isEnterprise && !tokenUnlimited && remainUsd !== null && usedUsd !== null
      ? remainUsd + usedUsd
      : 0;
  const enterpriseUsedPct =
    enterpriseTotalUsd > 0
      ? Math.min(100, Math.round(((usedUsd ?? 0) / enterpriseTotalUsd) * 100))
      : 0;
  const todayConsumeUsd = snapshot?.usage?.todayConsumeUsd ?? null;
  const keyLabel =
    account?.keyName || account?.displayLabel || account?.maskedKey || "";

  const authErrorText =
    account?.error ||
    (snapshot?.error && snapshot.error.includes("密钥不可用")
      ? snapshot.error
      : null);

  return (
    <div
      data-testid="growth-panel"
      data-account-mode={isEnterprise ? "enterprise" : "personal"}
      className="tako-page-sub flex flex-col min-w-0"
    >
      {/* Key / Auth Error Banner */}
      {authErrorText && (
        <div
          data-testid="growth-auth-error"
          className="rounded-[10px] border border-[var(--danger)]/35 bg-[var(--danger-soft)] px-3.5 py-2.5 flex items-center justify-between gap-3 flex-wrap"
        >
          <div className="flex items-center gap-2 text-[12px] text-[var(--danger)] min-w-0">
            <AlertCircle className="h-4 w-4 shrink-0" />
            <span className="truncate">{authErrorText}</span>
          </div>
          <button
            type="button"
            data-testid="growth-switch-key-btn"
            onClick={onOpenKeyModal}
            className="h-[27px] px-2.5 rounded-[7px] border border-[var(--danger)]/40 bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-primary)] shrink-0 transition cursor-pointer"
          >
            切换或添加密钥
          </button>
        </div>
      )}

      {/* Offline / Stale Data Bar */}
      {snapshot?.stale && !isUnsupported && (
        <div
          data-testid="growth-stale-banner"
          className="rounded-[10px] border border-[var(--border-strong)] bg-[var(--bg-subtle)] px-3.5 py-2 flex items-center justify-between gap-3 flex-wrap text-[12px] text-[var(--text-secondary)]"
        >
          <div className="flex items-center gap-2 min-w-0">
            <WifiOff className="h-3.5 w-3.5 text-[var(--warning)] shrink-0" />
            <span className="truncate">
              {snapshot.fetchedAtUnix > 0
                ? `离线数据 · 更新于 ${formatUnixTimeHHMM(snapshot.fetchedAtUnix)}`
                : "暂无法连接线上服务"}
              {snapshot.error ? `（${snapshot.error}）` : ""}
            </span>
          </div>
          <button
            type="button"
            data-testid="growth-retry-btn"
            disabled={refreshing}
            onClick={() => void fetchTwoStep(days, true)}
            className="h-[25px] px-2.5 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-hover)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 shrink-0 transition cursor-pointer disabled:opacity-50"
          >
            <RefreshCw
              className={`h-3 w-3 ${refreshing ? "animate-spin" : ""}`}
            />
            <span>重试</span>
          </button>
        </div>
      )}

      {/* Module A: Account / Enterprise Key Overview */}
      <section
        data-testid={isEnterprise ? "growth-enterprise-overview" : "growth-account-overview"}
        className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-3 min-w-0"
      >
        {isEnterprise ? (
          <>
            <div className="flex items-center justify-between gap-2 flex-wrap">
              <div className="flex items-center gap-2 flex-wrap min-w-0">
                <span
                  data-testid="growth-enterprise-badge"
                  className="inline-flex items-center gap-1.5 h-6 px-2.5 rounded-full bg-[var(--system-soft)] text-[var(--system)] border border-[var(--system-border)] text-[11.5px] font-semibold shrink-0"
                >
                  <Building2 className="h-3.5 w-3.5" />
                  <span>企业模式 · 当前密钥独立统计</span>
                </span>
                {tokenExpiry ? (
                  <span
                    className={`inline-flex items-center h-6 px-2 rounded-full text-[11px] font-medium ${
                      tokenExpiry.expired
                        ? "bg-[var(--danger-soft)] text-[var(--danger)]"
                        : "bg-[var(--bg-subtle)] text-[var(--text-secondary)]"
                    }`}
                  >
                    {tokenExpiry.label}
                  </span>
                ) : (
                  <span className="inline-flex items-center h-6 px-2 rounded-full bg-[var(--bg-subtle)] text-[var(--text-muted)] text-[11px]">
                    永不过期
                  </span>
                )}
              </div>
              <span className="inline-flex items-center gap-1 text-[11px] text-[var(--text-muted)] shrink-0">
                <ShieldCheck className="h-3.5 w-3.5 text-[var(--system)]" />
                <span>已隔离主账号钱包与邀请数据</span>
              </span>
            </div>

            <div className="flex items-center flex-wrap gap-x-6 gap-y-2 min-w-0">
              <div className="flex flex-col">
                <span className="text-[11px] text-[var(--text-muted)]">
                  当前密钥剩余额度
                </span>
                <span
                  data-testid="growth-token-remain"
                  className={`text-[20px] font-bold tabular-nums leading-tight ${
                    tokenUnlimited
                      ? "text-[var(--system)]"
                      : "text-[var(--text-primary)]"
                  }`}
                >
                  {tokenUnlimited
                    ? "无限额"
                    : remainUsd !== null
                      ? formatUsd(remainUsd)
                      : "—"}
                </span>
              </div>

              <div className="flex flex-col">
                <span className="text-[11px] text-[var(--text-muted)]">
                  本密钥累计已用
                </span>
                <span
                  data-testid="growth-token-used"
                  className="text-[15px] font-semibold text-[var(--text-secondary)] tabular-nums leading-tight mt-0.5"
                >
                  {usedUsd !== null ? formatUsd(usedUsd) : "—"}
                </span>
              </div>

              {todayConsumeUsd !== null && (
                <div className="flex flex-col">
                  <span className="text-[11px] text-[var(--text-muted)]">
                    本密钥今日消耗
                  </span>
                  <span className="text-[15px] font-semibold text-[var(--text-primary)] tabular-nums leading-tight mt-0.5">
                    {formatUsd(todayConsumeUsd)}
                  </span>
                </div>
              )}
            </div>

            {!tokenUnlimited && enterpriseTotalUsd > 0 && (
              <div className="flex flex-col gap-1 pt-1.5 border-t border-[var(--border)]">
                <div className="flex items-center justify-between gap-2 text-[11.5px] tabular-nums">
                  <span className="font-medium text-[var(--text-secondary)]">
                    密钥额度使用进度
                  </span>
                  <span className="text-[var(--text-primary)] font-medium shrink-0">
                    {enterpriseUsedPct}%
                    <span className="text-[var(--text-muted)] font-normal ml-1.5">
                      {formatUsd(usedUsd)} / {formatUsd(enterpriseTotalUsd)}
                    </span>
                  </span>
                </div>
                <div className="h-1.5 rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                  <div
                    className={`h-full rounded-full transition-all ${
                      enterpriseUsedPct >= 95
                        ? "bg-[var(--danger)]"
                        : enterpriseUsedPct >= 80
                          ? "bg-[var(--warning)]"
                          : "bg-[var(--system)]"
                    }`}
                    style={{ width: `${Math.max(2, enterpriseUsedPct)}%` }}
                  />
                </div>
              </div>
            )}
          </>
        ) : (
          <>
            <div className="flex items-start justify-between gap-3 flex-wrap">
              <div className="flex items-center flex-wrap gap-x-5 gap-y-2 min-w-0">
                <div className="flex flex-col">
                  <span className="text-[11px] text-[var(--text-muted)]">
                    钱包余额
                  </span>
                  <span
                    data-testid="growth-wallet-remain"
                    className="text-[20px] font-bold text-[var(--text-primary)] tabular-nums leading-tight"
                  >
                    {remainUsd !== null ? formatUsd(remainUsd) : "—"}
                  </span>
                </div>

                <div className="flex flex-col">
                  <span className="text-[11px] text-[var(--text-muted)]">
                    累计已用
                  </span>
                  <span className="text-[15px] font-semibold text-[var(--text-secondary)] tabular-nums leading-tight mt-0.5">
                    {usedUsd !== null ? formatUsd(usedUsd) : "—"}
                  </span>
                </div>

                {todayConsumeUsd !== null && (
                  <div className="flex flex-col">
                    <span className="text-[11px] text-[var(--text-muted)]">
                      今日消耗
                    </span>
                    <span className="text-[15px] font-semibold text-[var(--text-primary)] tabular-nums leading-tight mt-0.5">
                      {formatUsd(todayConsumeUsd)}
                    </span>
                  </div>
                )}

                {planName && (
                  <span className="inline-flex items-center h-6 px-2.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] text-[11.5px] font-semibold">
                    套餐 · {planName}
                  </span>
                )}
              </div>

              <div className="flex items-center gap-2 shrink-0">
                <button
                  type="button"
                  onClick={() => void api.openUrl(`${origin}/wallet`)}
                  className="h-[29px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer"
                >
                  <Wallet className="h-3.5 w-3.5 text-[var(--accent)]" />
                  <span>充值钱包</span>
                </button>
              </div>
            </div>

            {/* Subscription / Quota Window Bars */}
            {(windowBars.length > 0 || snapshot?.usage?.mainQuota) && (
              <div className="grid grid-cols-1 min-[640px]:grid-cols-2 gap-2.5 pt-1 border-t border-[var(--border)]">
                {windowBars.map((bar) => (
                  <div key={bar.key} className="flex flex-col gap-1 min-w-0">
                    <div className="flex items-center justify-between gap-2 text-[11.5px] tabular-nums">
                      <span className="font-medium text-[var(--text-secondary)] truncate">
                        {bar.label}
                      </span>
                      <span className="text-[var(--text-primary)] font-medium shrink-0">
                        {bar.percent}%
                        <span className="text-[var(--text-muted)] font-normal ml-1.5">
                          {bar.detail}
                        </span>
                      </span>
                    </div>
                    <div className="h-1.5 rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                      <div
                        className={`h-full rounded-full transition-all ${
                          bar.exceeded
                            ? "bg-[var(--danger)]"
                            : bar.percent >= 80
                              ? "bg-[var(--warning)]"
                              : "bg-[var(--accent)]"
                        }`}
                        style={{ width: `${Math.max(2, bar.percent)}%` }}
                      />
                    </div>
                    {bar.resetText && (
                      <span className="text-[10.5px] text-[var(--text-muted)]">
                        {bar.resetText}
                      </span>
                    )}
                  </div>
                ))}

                {snapshot?.usage?.mainQuota &&
                  snapshot.usage.mainQuota.limitUsd > 0 && (
                    <div className="flex flex-col gap-1 min-w-0">
                      <div className="flex items-center justify-between gap-2 text-[11.5px] tabular-nums">
                        <span className="font-medium text-[var(--text-secondary)]">
                          主套餐周期额度
                        </span>
                        <span className="text-[var(--text-primary)] font-medium shrink-0">
                          {Math.min(
                            100,
                            Math.round(snapshot.usage.mainQuota.percent),
                          )}
                          %
                          <span className="text-[var(--text-muted)] font-normal ml-1.5">
                            {formatUsd(snapshot.usage.mainQuota.usedUsd)} /{" "}
                            {formatUsd(snapshot.usage.mainQuota.limitUsd)}
                          </span>
                        </span>
                      </div>
                      <div className="h-1.5 rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                        <div
                          className="h-full rounded-full bg-[var(--accent)]"
                          style={{
                            width: `${Math.max(
                              2,
                              Math.min(100, snapshot.usage.mainQuota.percent),
                            )}%`,
                          }}
                        />
                      </div>
                    </div>
                  )}
              </div>
            )}
          </>
        )}

        <div className="flex items-center justify-between gap-2 flex-wrap text-[11px] text-[var(--text-muted)] pt-0.5">
          <span className="inline-flex items-center gap-1">
            <Clock className="h-3 w-3" />
            {refreshing
              ? "正在同步线上数据…"
              : snapshot?.fetchedAtUnix
                ? `数据更新于 ${formatUnixTimeHHMM(snapshot.fetchedAtUnix)}`
                : "等待同步"}
          </span>
          {keyLabel && (
            <span className="truncate max-w-[320px]" title={keyLabel}>
              当前 Key：{keyLabel}
            </span>
          )}
        </div>
      </section>

      {/* Legacy Backend Fallback */}
      {isUnsupported ? (
        <section
          data-testid="growth-legacy-fallback"
          className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] p-5 flex flex-col sm:flex-row items-start sm:items-center justify-between gap-4"
        >
          <div className="min-w-0">
            <h3 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
              {isEnterprise
                ? "当前服务端暂未启用桌面端「密钥用量」聚合接口"
                : "当前服务端暂未启用桌面端「用量与邀请」聚合接口"}
            </h3>
            <p className="text-[12px] text-[var(--text-secondary)] mt-1">
              {isEnterprise
                ? "请联系企业管理员升级服务端版本以启用当前密钥的趋势与模型统计。"
                : "你仍可在 Web 控制台查看完整消耗明细与邀请返利记录。"}
            </p>
          </div>
          {!isEnterprise && (
            <div className="flex items-center gap-2 shrink-0">
              <button
                type="button"
                data-testid="growth-legacy-open-referral"
                onClick={() => void api.openUrl(`${origin}/referral-program`)}
                className="h-[31px] px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer"
              >
                <ExternalLink className="h-3.5 w-3.5" />
                <span>打开 Web 返利页</span>
              </button>
              <button
                type="button"
                onClick={() => void api.openUrl(`${origin}/wallet`)}
                className="h-[31px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer"
              >
                <span>打开钱包</span>
              </button>
            </div>
          )}
        </section>
      ) : (
        <>
          {/* Module B: Daily Spend Trend */}
          <UsageTrend
            usage={snapshot?.usage ?? null}
            days={days}
            loading={loading}
            scopeLabel={isEnterprise ? "当前密钥" : undefined}
            onChangeDays={(nextDays) => setDays(nextDays)}
            onGoHome={onGoHome}
          />

          {isEnterprise ? (
            /* Enterprise Mode: Full-width Top Models (strictly hides referral/share/invitees) */
            <TopModels
              usage={snapshot?.usage ?? null}
              days={days}
              loading={loading}
              scopeLabel="当前密钥"
            />
          ) : (
            <>
              {/* Module C + D: Top Models & Invite Center */}
              <div className="grid grid-cols-1 min-[640px]:grid-cols-2 gap-[var(--density-section-gap)] min-w-0">
                <TopModels
                  usage={snapshot?.usage ?? null}
                  days={days}
                  loading={loading}
                />
                <InviteCenter
                  referral={snapshot?.referral ?? null}
                  baseUrl={effectiveBaseUrl}
                  loading={loading}
                  onBindInviter={handleBindInviter}
                  onToast={onToast}
                />
              </div>

              {/* Module E: Share Toolbox & Poster Modal */}
              <ShareToolbox
                usage={snapshot?.usage ?? null}
                referral={snapshot?.referral ?? null}
                account={account}
                baseUrl={effectiveBaseUrl}
                days={days}
                autoOpenPoster={autoOpenPoster}
                onAutoOpenPosterHandled={onAutoOpenPosterHandled}
                onToast={onToast}
              />

              {/* Module F: Recent Invites */}
              <section
                data-testid="growth-invites-list"
                className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-3 min-w-0"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2 min-w-0">
                    <span className="h-6 w-6 rounded-[7px] bg-[var(--success-soft)] text-[var(--success)] inline-flex items-center justify-center shrink-0">
                      <Users className="h-3.5 w-3.5" strokeWidth={1.9} />
                    </span>
                    <h2 className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
                      近期邀请
                    </h2>
                    {snapshot?.referral && (
                      <span className="text-[11px] text-[var(--text-muted)] tabular-nums">
                        共 {snapshot.referral.stats.inviteeTotal} 人
                      </span>
                    )}
                  </div>

                  <button
                    type="button"
                    onClick={() => void api.openUrl(`${origin}/referral-program`)}
                    className="text-[11.5px] font-medium text-[var(--accent)] hover:underline inline-flex items-center gap-1 shrink-0 cursor-pointer"
                  >
                    <span>在网页查看全部 →</span>
                  </button>
                </div>

                {loading && !snapshot?.referral ? (
                  <div className="h-[72px] rounded-[9px] bg-[var(--bg-subtle)] animate-pulse" />
                ) : !snapshot?.referral || snapshot.referral.invites.length === 0 ? (
                  <div
                    data-testid="growth-invites-empty"
                    className="rounded-[9px] border border-dashed border-[var(--border)] bg-[var(--bg-subtle)]/50 px-4 py-4 flex flex-col sm:flex-row items-start sm:items-center justify-between gap-3"
                  >
                    <p className="text-[12px] text-[var(--text-secondary)]">
                      还没有好友通过你注册。第一位好友注册后会出现在这里。
                    </p>
                    {snapshot?.referral?.code && (
                      <button
                        type="button"
                        data-testid="growth-invites-empty-copy"
                        onClick={() => void handleCopyEmptyInviteLink()}
                        className="h-[28px] px-3 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-hover)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 shrink-0 transition cursor-pointer"
                      >
                        {copiedEmptyLink ? (
                          <>
                            <Check className="h-3.5 w-3.5 text-[var(--success)]" />
                            <span>已复制链接</span>
                          </>
                        ) : (
                          <>
                            <Copy className="h-3.5 w-3.5" />
                            <span>复制邀请链接</span>
                          </>
                        )}
                      </button>
                    )}
                  </div>
                ) : (
                  <div className="divide-y divide-[var(--border)]">
                    {snapshot.referral.invites.map((inv) => (
                      <div
                        key={inv.inviteeKey || `${inv.maskedUsername}-${inv.registeredAt}`}
                        className="py-2 flex items-center justify-between gap-3 flex-wrap text-[12px] tabular-nums"
                      >
                        <div className="flex items-center gap-3 min-w-0">
                          <span className="font-mono font-semibold text-[var(--text-primary)] w-[68px] truncate">
                            {inv.maskedUsername || "***"}
                          </span>
                          <span className="text-[11.5px] text-[var(--text-muted)]">
                            {formatUnixDateShort(inv.registeredAt)} 注册
                          </span>
                          {inv.trialUsd > 0 && (
                            <span className="text-[11px] px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-secondary)]">
                              体验金 {formatUsd(inv.trialUsd)}
                            </span>
                          )}
                        </div>

                        <div className="flex items-center gap-3 shrink-0">
                          {inv.paid || inv.subscriptionActive ? (
                            <span className="inline-flex items-center gap-1 text-[11.5px] font-medium text-[var(--success)]">
                              <CheckCircle2 className="h-3.5 w-3.5" />
                              <span>
                                {inv.subscriptionActive ? "订阅中" : "已付费"}
                              </span>
                            </span>
                          ) : (
                            <span className="text-[11.5px] text-[var(--text-muted)]">
                              未付费
                            </span>
                          )}
                          <span
                            className={`text-[12px] font-semibold w-[84px] text-right ${
                              inv.netRebateUsd > 0
                                ? "text-[var(--success)]"
                                : "text-[var(--text-muted)]"
                            }`}
                          >
                            {inv.netRebateUsd > 0
                              ? `返利 ${formatUsd(inv.netRebateUsd)}`
                              : "—"}
                          </span>
                        </div>
                      </div>
                    ))}
                  </div>
                )}
              </section>
            </>
          )}
        </>
      )}
    </div>
  );
}
