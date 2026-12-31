import { useState } from "react";
import {
  BarChart3,
  Building2,
  Check,
  Copy,
  ExternalLink,
  Gift,
  Image as ImageIcon,
  UserPlus,
} from "lucide-react";
import { api, type DashboardPayload, type GrowthSnapshot } from "../../lib/api";
import {
  buildInviteLink,
  buildSignUpUrl,
  copyTextWithFallback,
  fillDailyGaps,
  formatRebatePercent,
  formatTrialUsd,
  formatUsd,
  hasUsageActivity,
  isEnterpriseAccount,
  isTokenUnlimited,
  resolveEnterpriseRemainUsd,
  resolveEnterpriseUsedUsd,
} from "../../lib/growth";

interface LauncherGrowthStripProps {
  dashboard: DashboardPayload | null;
  growthSummary: GrowthSnapshot | null;
  onOpenGrowth: (openPoster?: boolean) => void;
  onNotify?: (message: string) => void;
}

export function LauncherGrowthStrip({
  dashboard,
  growthSummary,
  onOpenGrowth,
  onNotify,
}: LauncherGrowthStripProps) {
  const [copiedOverviewInvite, setCopiedOverviewInvite] = useState(false);

  if (dashboard?.state.hideGrowthCard) return null;

  const loggedIn = Boolean(dashboard?.account.loggedIn);
  const effectiveBaseUrl = dashboard?.account.baseUrl ?? dashboard?.state.baseUrl;

  const handleCopyOverviewInvite = async () => {
    const code = growthSummary?.referral?.code;
    if (!code) return;
    const link = buildInviteLink(
      effectiveBaseUrl,
      code,
      "copy",
      growthSummary?.referral?.signUpPath,
    );
    const ok = await copyTextWithFallback(link);
    if (ok) {
      setCopiedOverviewInvite(true);
      window.setTimeout(() => setCopiedOverviewInvite(false), 1800);
      onNotify?.("邀请链接已复制");
      void api.trackGrowthShare("copy_link");
    } else {
      onNotify?.("自动复制受限，请进入「用量与邀请」页面手动复制");
    }
  };

  if (!loggedIn) {
    const savedCount = dashboard?.account.savedKeys?.length ?? 0;
    return (
      <section
        data-testid="overview-growth-card"
        className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-2.5 flex flex-col min-[640px]:flex-row min-[640px]:items-center justify-between gap-2.5 min-w-0 transition-colors"
      >
        <div className="flex items-center gap-2.5 min-w-0 flex-1">
          <span className="h-7 w-7 rounded-[8px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
            <Gift className="h-3.5 w-3.5" strokeWidth={1.9} />
          </span>
          <div className="min-w-0 flex-1">
            <div className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
              用量与邀请
            </div>
            <p className="text-[11.5px] text-[var(--text-secondary)] truncate mt-0.5">
              {savedCount > 0
                ? "启用已存密钥后查看消耗趋势与模型分布"
                : "登录或注册后同步客户端配置并查看实时用量"}
            </p>
          </div>
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          <button
            type="button"
            data-testid="overview-growth-guest-signup"
            onClick={() => void api.openUrl(buildSignUpUrl(effectiveBaseUrl))}
            className="h-[28px] px-2.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[11.5px] font-medium inline-flex items-center gap-1 transition cursor-pointer"
          >
            <span>去注册</span>
            <ExternalLink className="h-3 w-3" />
          </button>
          <button
            type="button"
            data-testid="overview-growth-detail"
            onClick={() => onOpenGrowth(false)}
            className="h-[28px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer"
          >
            <UserPlus className="h-3 w-3 text-[var(--accent)]" />
            <span>{savedCount > 0 ? "详情" : "我有邀请码"}</span>
          </button>
        </div>
      </section>
    );
  }

  if (
    growthSummary?.supported === false ||
    (growthSummary === null && dashboard?.account.growthSupported === false)
  ) {
    return null;
  }

  const usage = growthSummary?.usage ?? null;
  const referral = growthSummary?.referral ?? null;
  const isEnterprise = isEnterpriseAccount(dashboard?.account, growthSummary);
  const tokenUnlimited = isEnterprise && isTokenUnlimited(dashboard?.account, usage);
  const tokenRemainUsd = isEnterprise
    ? resolveEnterpriseRemainUsd(dashboard?.account, usage)
    : null;
  const tokenUsedUsd = isEnterprise
    ? resolveEnterpriseUsedUsd(dashboard?.account, usage)
    : null;
  const trialText = !isEnterprise ? formatTrialUsd(referral?.program) : null;
  const rebatePct = !isEnterprise ? formatRebatePercent(referral?.program.rebateRateBps) : "";
  const canPoster = Boolean(!isEnterprise && usage && referral && hasUsageActivity(usage));
  const sparkline = usage ? fillDailyGaps(usage.daily, usage.range, 7) : [];
  const sparkMax = sparkline.reduce((m, d) => Math.max(m, d.consumeUsd), 0);

  const promoParts: string[] = [];
  if (isEnterprise) {
    promoParts.push("仅统计当前密钥消耗");
    if (tokenUnlimited) {
      promoParts.push("无限额");
    } else if (tokenRemainUsd !== null) {
      promoParts.push(`剩余额度 ${formatUsd(tokenRemainUsd)}`);
    }
    if (tokenUsedUsd !== null) {
      promoParts.push(`累计已用 ${formatUsd(tokenUsedUsd)}`);
    }
  } else {
    if (trialText) {
      promoParts.push(`新人注册领 ${trialText}`);
    } else if (referral && referral.program.rebateRateBps > 0) {
      promoParts.push(`好友付费返 ${rebatePct}`);
    }
    if (referral) {
      promoParts.push(`已邀请 ${referral.stats.inviteeTotal} 人`);
      promoParts.push(`本月返利 ${formatUsd(referral.stats.currentMonthRebateUsd)}`);
    }
  }

  return (
    <section
      data-testid="overview-growth-card"
      data-account-mode={isEnterprise ? "enterprise" : "personal"}
      className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-2.5 flex flex-col min-[680px]:flex-row min-[680px]:items-center justify-between gap-2.5 min-w-0 transition-colors"
    >
      <div className="flex items-center gap-2.5 min-w-0 flex-1">
        <span
          className={`h-7 w-7 rounded-[8px] inline-flex items-center justify-center shrink-0 ${
            isEnterprise
              ? "bg-[var(--system-soft)] text-[var(--system)]"
              : "bg-[var(--accent-soft)] text-[var(--accent)]"
          }`}
        >
          <BarChart3 className="h-3.5 w-3.5" strokeWidth={1.9} />
        </span>

        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2 flex-wrap min-w-0">
            <h2 className="text-[13px] font-semibold text-[var(--text-primary)] shrink-0">
              {isEnterprise ? "当前密钥用量" : "用量与邀请"}
            </h2>
            {isEnterprise && (
              <span
                data-testid="overview-enterprise-badge"
                className="inline-flex items-center gap-1 text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--system-soft)] text-[var(--system)] border border-[var(--system-border)] shrink-0"
              >
                <Building2 className="h-2.5 w-2.5" />
                <span>企业模式</span>
              </span>
            )}
            {usage && (
              <div className="flex items-center gap-2 text-[11.5px] text-[var(--text-secondary)] tabular-nums min-w-0">
                <span>
                  今日{" "}
                  <strong className="font-semibold text-[var(--text-primary)]">
                    {formatUsd(usage.todayConsumeUsd)}
                  </strong>
                </span>
                <span className="text-[var(--border-strong)]">·</span>
                <span>
                  7 天{" "}
                  <strong className="font-semibold text-[var(--text-primary)]">
                    {formatUsd(usage.summary.totalConsumeUsd)}
                  </strong>
                </span>
                {sparkline.length > 0 && (
                  <svg
                    width="44"
                    height="14"
                    viewBox="0 0 44 14"
                    aria-hidden="true"
                    className="shrink-0 ml-0.5"
                  >
                    {sparkline.map((pt, idx) => {
                      const h =
                        sparkMax > 0 && pt.consumeUsd > 0
                          ? Math.max(2.5, Math.round((pt.consumeUsd / sparkMax) * 12))
                          : 2;
                      return (
                        <rect
                          key={pt.date}
                          x={idx * 6.5}
                          y={14 - h}
                          width="4.2"
                          height={h}
                          rx="1.2"
                          fill={pt.consumeUsd > 0 ? "var(--accent)" : "var(--border-strong)"}
                          opacity={pt.consumeUsd > 0 ? 0.85 : 0.4}
                        />
                      );
                    })}
                  </svg>
                )}
              </div>
            )}
            {growthSummary?.stale && (
              <span className="text-[10px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-muted)] shrink-0">
                离线缓存
              </span>
            )}
          </div>

          <p className="text-[11.5px] text-[var(--text-secondary)] truncate mt-0.5 tabular-nums">
            {promoParts.length > 0
              ? promoParts.join(" · ")
              : isEnterprise
                ? "当前密钥每日消耗趋势与模型分布"
                : "每日消耗趋势与模型分布"}
          </p>
        </div>
      </div>

      <div className="flex items-center gap-1.5 shrink-0">
        {!isEnterprise && referral?.code && (
          <button
            type="button"
            data-testid="overview-growth-copy-link"
            onClick={() => void handleCopyOverviewInvite()}
            className="h-[28px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer"
          >
            {copiedOverviewInvite ? (
              <>
                <Check className="h-3 w-3 text-[var(--success)]" />
                <span>已复制</span>
              </>
            ) : (
              <>
                <Copy className="h-3 w-3" />
                <span>复制链接</span>
              </>
            )}
          </button>
        )}
        {!isEnterprise && (
          <button
            type="button"
            data-testid="overview-growth-poster"
            disabled={!canPoster}
            title={canPoster ? "生成可脱敏的用量战报海报" : "有用量后可生成"}
            onClick={() => onOpenGrowth(true)}
            className="h-[28px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed"
          >
            <ImageIcon className="h-3 w-3 text-[var(--accent)]" />
            <span>战报</span>
          </button>
        )}
        <button
          type="button"
          data-testid="overview-growth-detail"
          onClick={() => onOpenGrowth(false)}
          className="h-[28px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer"
        >
          <span>{isEnterprise ? "用量详情 →" : "详情 →"}</span>
        </button>
      </div>
    </section>
  );
}
