import { useEffect, useRef, useState } from "react";
import {
  ArrowRight,
  BarChart3,
  Building2,
  Check,
  ChevronDown,
  ExternalLink,
  Gift,
  Loader2,
  LogOut,
  Plus,
  Settings,
  Trash2,
  Wallet,
} from "lucide-react";
import {
  api,
  type AccountStatus,
  type GrowthSnapshot,
} from "../../lib/api";
import { LoggedOutHeaderActions } from "./LoggedOutHeaderActions";
import {
  formatRebatePercent,
  formatTokenExpiryLabel,
  formatTrialUsd,
  formatUsd,
  isEnterpriseAccount,
  isTokenUnlimited,
  normalizeOrigin,
  resolveEnterpriseRemainUsd,
  resolveEnterpriseUsedUsd,
} from "../../lib/growth";

export function resolvePrimaryKeyLabel(account?: AccountStatus): string {
  if (!account) return "Tako 用户";
  const direct = account.displayLabel?.trim();
  if (direct) return direct;
  const user = account.userName?.trim();
  const key = account.keyName?.trim();
  if (user && key) return `${user} - ${key}`;
  if (user && account.maskedKey) return `${user} - ${account.maskedKey}`;
  return user || key || account.maskedKey || "Tako 用户";
}

export interface AccountKeyPopoverProps {
  isWindows: boolean;
  account?: AccountStatus;
  growthSummary?: GrowthSnapshot | null;
  loggingIn: boolean;
  switchingKeyId: string | null;
  onOpenGrowth: () => void;
  onOAuthLogin: () => void;
  onOpenRegister?: () => void;
  onOpenKeyModal: () => void;
  onSwitchKey: (keyId: string) => void;
  onRemoveKey: (keyId: string) => void;
  onLogout: () => void;
  onOpenGeneralSettings: () => void;
}

export function AccountKeyPopover({
  isWindows,
  account,
  growthSummary,
  loggingIn,
  switchingKeyId,
  onOpenGrowth,
  onOAuthLogin,
  onOpenRegister,
  onOpenKeyModal,
  onSwitchKey,
  onRemoveKey,
  onLogout,
  onOpenGeneralSettings,
}: AccountKeyPopoverProps) {
  const [accountOpen, setAccountOpen] = useState(false);
  const popoverRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!accountOpen) return;
    const onDown = (e: MouseEvent) => {
      if (popoverRef.current && !popoverRef.current.contains(e.target as Node)) {
        setAccountOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setAccountOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [accountOpen]);

  const takoOrigin = normalizeOrigin(account?.baseUrl);
  const walletUrl = `${takoOrigin}/wallet`;
  const keysManageUrl = `${takoOrigin}/keys`;
  const savedKeys = account?.savedKeys ?? [];
  const primaryKeyLabel = resolvePrimaryKeyLabel(account);
  const isEnterprise = isEnterpriseAccount(account, growthSummary);
  const tokenUnlimited = isEnterprise && isTokenUnlimited(account, growthSummary?.usage);
  const remainUsd = isEnterprise
    ? resolveEnterpriseRemainUsd(account, growthSummary?.usage)
    : account?.walletRemainUsd;
  const usedUsd = isEnterprise
    ? resolveEnterpriseUsedUsd(account, growthSummary?.usage)
    : account?.walletUsedUsd;
  const tokenExpiry = isEnterprise
    ? formatTokenExpiryLabel(
        growthSummary?.usage?.token?.expiredTime ?? account?.tokenQuota?.expiredTime,
      )
    : null;
  const showDistinctAliasChip = Boolean(
    account?.activeKeyAlias && !primaryKeyLabel.includes(account.activeKeyAlias),
  );
  const avatarChar = (account?.userName?.trim()?.[0] ?? "T").toUpperCase();
  const balanceColor =
    remainUsd !== null && remainUsd !== undefined
      ? remainUsd < 0.5
        ? "var(--danger)"
        : remainUsd < 2.0
          ? "var(--warning)"
          : "var(--text-primary)"
      : "var(--text-primary)";

  if (!account?.loggedIn) {
    return (
      <LoggedOutHeaderActions
        savedKeys={savedKeys}
        loggingIn={loggingIn}
        switchingKeyId={switchingKeyId}
        onOAuthLogin={onOAuthLogin}
        onOpenRegister={onOpenRegister}
        onOpenKeyModal={onOpenKeyModal}
        onSwitchKey={onSwitchKey}
        onRemoveKey={onRemoveKey}
      />
    );
  }

  return (
    <>
      {!isEnterprise && (
        <button
          type="button"
          data-testid="topbar-recharge"
          onClick={() => void api.openUrl(walletUrl)}
          title="前往 Tako 钱包充值"
          aria-label="充值"
          className={`h-7 rounded-[8px] border border-[var(--accent)]/30 bg-[var(--accent-soft)] hover:bg-[var(--accent)] hover:text-white text-[var(--accent)] text-[11.5px] font-medium inline-flex items-center transition cursor-pointer shrink-0 whitespace-nowrap ${
            isWindows
              ? "w-7 px-0 justify-center min-[1040px]:w-auto min-[1040px]:px-2.5 min-[1040px]:gap-1.5"
              : "w-7 px-0 justify-center min-[1020px]:w-auto min-[1020px]:px-2.5 min-[1020px]:gap-1.5"
          }`}
        >
          <Wallet className="h-3.5 w-3.5 shrink-0" />
          <span className={isWindows ? "hidden min-[1040px]:inline" : "hidden min-[1020px]:inline"}>
            充值
          </span>
        </button>
      )}

      <div className="relative min-w-0 shrink" ref={popoverRef}>
        <button
          type="button"
          data-testid="topbar-key-switcher"
          onClick={() => setAccountOpen((prev) => !prev)}
          title={`${primaryKeyLabel}${account.maskedKey ? ` · ${account.maskedKey}` : ""}`}
          className="h-7 w-full px-2 min-[860px]:px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] shadow-[var(--shadow-card)] inline-flex items-center gap-1.5 transition cursor-pointer"
        >
          {isEnterprise && (
            <span
              data-testid="topbar-enterprise-badge"
              className="inline-flex items-center gap-1 text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--system-soft)] text-[var(--system)] border border-[var(--system-border)] shrink-0"
            >
              <Building2 className="h-2.5 w-2.5 shrink-0" />
              <span>企业</span>
            </span>
          )}
          <span
            className={`text-[12px] font-medium text-[var(--text-primary)] truncate ${
              isWindows
                ? "max-w-[52px] min-[860px]:max-w-[78px] min-[1060px]:max-w-[128px]"
                : "max-w-[56px] min-[820px]:max-w-[82px] min-[1040px]:max-w-[136px]"
            }`}
          >
            {primaryKeyLabel}
          </span>
          {tokenUnlimited ? (
            <>
              <span className="h-3.5 w-px bg-[var(--border)] shrink-0" />
              <span
                data-testid="topbar-token-unlimited"
                className="text-[11.5px] font-semibold text-[var(--system)] shrink-0 whitespace-nowrap"
              >
                无限额
              </span>
            </>
          ) : (
            remainUsd !== null &&
            remainUsd !== undefined && (
              <>
                <span className="h-3.5 w-px bg-[var(--border)] shrink-0" />
                <span
                  className="tabular-nums text-[12px] font-semibold shrink-0"
                  style={{ color: balanceColor }}
                >
                  ${remainUsd.toFixed(2)}
                </span>
              </>
            )
          )}
          <ChevronDown
            className={`h-3 w-3 text-[var(--text-muted)] shrink-0 transition-transform ${
              accountOpen ? "rotate-180" : ""
            }`}
          />
        </button>

        {accountOpen && (
          <div className="tako-popover-enter absolute right-0 mt-1.5 w-[316px] rounded-[13px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] p-3.5 z-40 flex flex-col gap-3">
            <div className="flex items-start gap-2.5 min-w-0">
              <span className="h-9 w-9 rounded-[10px] bg-gradient-to-br from-[#6a61eb] to-[#4539ca] text-white text-[13px] font-bold inline-flex items-center justify-center shrink-0">
                {avatarChar}
              </span>
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-1.5 flex-wrap">
                  <span className="text-[12.5px] font-semibold text-[var(--text-primary)] break-all leading-snug">
                    {primaryKeyLabel}
                  </span>
                  {isEnterprise && (
                    <span
                      data-testid="popover-enterprise-badge"
                      className="inline-flex items-center gap-1 text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--system-soft)] text-[var(--system)] border border-[var(--system-border)] shrink-0"
                    >
                      <Building2 className="h-2.5 w-2.5" />
                      <span>企业模式</span>
                    </span>
                  )}
                  {showDistinctAliasChip && (
                    <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] shrink-0">
                      {account.activeKeyAlias}
                    </span>
                  )}
                </div>
                {account.maskedKey && (
                  <div className="text-[11px] font-mono text-[var(--text-muted)] truncate mt-0.5">
                    {account.maskedKey}
                  </div>
                )}
              </div>
            </div>

            {isEnterprise ? (
              <div
                data-testid="popover-enterprise-quota"
                className="rounded-[9px] bg-[var(--system-surface)] border border-[var(--system-border)]/60 px-3 py-2 flex flex-col gap-1.5"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                    当前密钥额度
                  </span>
                  <div className="text-right tabular-nums">
                    <div
                      className="text-[13.5px] font-semibold"
                      style={{ color: tokenUnlimited ? "var(--system)" : balanceColor }}
                    >
                      {tokenUnlimited
                        ? "无限额"
                        : remainUsd !== null && remainUsd !== undefined
                          ? `$${remainUsd.toFixed(2)}`
                          : "—"}
                    </div>
                    {usedUsd !== null && usedUsd !== undefined && (
                      <div className="text-[10.5px] text-[var(--text-muted)]">
                        已用 ${usedUsd.toFixed(2)}
                      </div>
                    )}
                  </div>
                </div>
                {tokenExpiry && (
                  <div
                    className={`text-[10.5px] pt-1 border-t border-[var(--border)]/70 ${
                      tokenExpiry.expired
                        ? "text-[var(--danger)] font-medium"
                        : "text-[var(--text-muted)]"
                    }`}
                  >
                    {tokenExpiry.label}
                  </div>
                )}
              </div>
            ) : (
              remainUsd !== null &&
              remainUsd !== undefined && (
                <div className="rounded-[9px] bg-[var(--bg-subtle)] px-3 py-2 flex items-center justify-between">
                  <span className="text-[11.5px] text-[var(--text-secondary)]">钱包余额</span>
                  <div className="text-right tabular-nums">
                    <div className="text-[13.5px] font-semibold" style={{ color: balanceColor }}>
                      ${remainUsd.toFixed(2)}
                    </div>
                    {usedUsd !== null && usedUsd !== undefined && (
                      <div className="text-[10.5px] text-[var(--text-muted)]">
                        已用 ${usedUsd.toFixed(2)}
                      </div>
                    )}
                  </div>
                </div>
              )
            )}

            {isEnterprise && growthSummary?.supported !== false ? (
              <button
                type="button"
                data-testid="popover-enterprise-usage-strip"
                onClick={() => {
                  setAccountOpen(false);
                  onOpenGrowth();
                }}
                className="w-full rounded-[9px] border border-[var(--system-border)] bg-[var(--system-soft)]/70 hover:bg-[var(--system-soft)] px-2.5 py-2 text-left flex items-center justify-between gap-2 transition cursor-pointer"
              >
                <div className="flex items-start gap-2 min-w-0">
                  <BarChart3 className="h-3.5 w-3.5 mt-0.5 shrink-0 text-[var(--system)]" />
                  <div className="min-w-0">
                    <div className="text-[11.5px] font-semibold text-[var(--text-primary)] truncate tabular-nums">
                      当前密钥用量
                      {growthSummary?.usage
                        ? ` · 今日 ${formatUsd(growthSummary.usage.todayConsumeUsd)}`
                        : ""}
                    </div>
                    <div className="text-[10.5px] text-[var(--text-secondary)] truncate mt-0.5 tabular-nums">
                      {growthSummary?.usage
                        ? `近 7 天消耗 ${formatUsd(growthSummary.usage.summary.totalConsumeUsd)}`
                        : "查看本密钥消耗明细"}
                    </div>
                  </div>
                </div>
                <span className="inline-flex items-center gap-0.5 text-[11px] font-medium text-[var(--system)] shrink-0">
                  <span>查看</span>
                  <ArrowRight className="h-3 w-3" />
                </span>
              </button>
            ) : (
              !isEnterprise &&
              growthSummary?.supported &&
              growthSummary.referral &&
              (() => {
                const refData = growthSummary.referral;
                const trialText = formatTrialUsd(refData.program);
                const rebatePct = formatRebatePercent(refData.program.rebateRateBps);
                const lowBalance =
                  remainUsd !== null && remainUsd !== undefined && remainUsd < 2.0;
                const subCopy = lowBalance
                  ? "余额不多了？邀请好友付费，返利直接进钱包"
                  : trialText
                    ? `已邀 ${refData.stats.inviteeTotal} 人 · 新人领 ${trialText}`
                    : refData.program.rebateRateBps > 0
                      ? `已邀 ${refData.stats.inviteeTotal} 人 · 付费返 ${rebatePct}`
                      : `已邀 ${refData.stats.inviteeTotal} 人 · 查看用量与邀请`;
                return (
                  <button
                    type="button"
                    data-testid="popover-growth-strip"
                    onClick={() => {
                      setAccountOpen(false);
                      onOpenGrowth();
                    }}
                    className={`w-full rounded-[9px] border px-2.5 py-2 text-left flex items-center justify-between gap-2 transition cursor-pointer ${
                      lowBalance
                        ? "border-[var(--warning-border)] bg-[var(--warning-soft)]/80 hover:bg-[var(--warning-soft)]"
                        : "border-[var(--accent-border)] bg-[var(--accent-soft)]/60 hover:bg-[var(--accent-soft)]"
                    }`}
                  >
                    <div className="flex items-start gap-2 min-w-0">
                      <Gift
                        className={`h-3.5 w-3.5 mt-0.5 shrink-0 ${
                          lowBalance ? "text-[var(--warning)]" : "text-[var(--accent)]"
                        }`}
                      />
                      <div className="min-w-0">
                        <div className="text-[11.5px] font-semibold text-[var(--text-primary)] truncate tabular-nums">
                          邀请好友 · 本月返利 {formatUsd(refData.stats.currentMonthRebateUsd)}
                        </div>
                        <div className="text-[10.5px] text-[var(--text-secondary)] truncate mt-0.5">
                          {subCopy}
                        </div>
                      </div>
                    </div>
                    <span className="inline-flex items-center gap-0.5 text-[11px] font-medium text-[var(--accent)] shrink-0">
                      <span>查看</span>
                      <ArrowRight className="h-3 w-3" />
                    </span>
                  </button>
                );
              })()
            )}

            <div className="pt-2 border-t border-[var(--border)] flex flex-col gap-1.5">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[11px] font-semibold text-[var(--text-secondary)]">
                  切换密钥 ({savedKeys.length})
                </span>
                <button
                  type="button"
                  data-testid="popover-add-key"
                  onClick={() => {
                    setAccountOpen(false);
                    onOpenKeyModal();
                  }}
                  className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--accent)] hover:underline cursor-pointer"
                >
                  <Plus className="h-3 w-3" />
                  <span>添加密钥</span>
                </button>
              </div>

              <div className="flex flex-col gap-1 max-h-[196px] overflow-y-auto subtle-scroll pr-0.5">
                {savedKeys.map((item) => {
                  const isSwitching = switchingKeyId === item.id;
                  return (
                    <div
                      key={item.id}
                      className={`group rounded-[8px] border px-2 py-1.5 flex items-center gap-2 transition ${
                        item.active
                          ? "border-[var(--accent)]/40 bg-[var(--accent-soft)]/70"
                          : "border-transparent hover:border-[var(--border)] hover:bg-[var(--bg-subtle)]"
                      }`}
                    >
                      <button
                        type="button"
                        disabled={Boolean(switchingKeyId) || item.active}
                        onClick={() => {
                          onSwitchKey(item.id);
                          setAccountOpen(false);
                        }}
                        className={`flex-1 min-w-0 flex items-center gap-2 text-left ${
                          item.active ? "cursor-default" : "cursor-pointer"
                        } disabled:opacity-70`}
                      >
                        <span className="w-3.5 shrink-0 flex items-center justify-center">
                          {isSwitching ? (
                            <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--accent)]" />
                          ) : item.active ? (
                            <Check className="h-3.5 w-3.5 text-[var(--accent)]" />
                          ) : (
                            <span className="h-1.5 w-1.5 rounded-full bg-[var(--border-strong)] group-hover:bg-[var(--accent)]" />
                          )}
                        </span>
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1 min-w-0">
                            <span
                              className={`text-[12px] truncate ${
                                item.active
                                  ? "font-semibold text-[var(--text-primary)]"
                                  : "font-medium text-[var(--text-primary)]"
                              }`}
                            >
                              {item.displayLabel}
                            </span>
                            {item.alias && !item.displayLabel.includes(item.alias) && (
                              <span className="text-[10px] px-1.5 py-0 rounded bg-[var(--bg-card)] border border-[var(--border)] text-[var(--text-secondary)] shrink-0">
                                {item.alias}
                              </span>
                            )}
                          </div>
                          <div className="text-[10.5px] font-mono text-[var(--text-muted)] truncate">
                            {item.maskedKey}
                          </div>
                        </div>
                      </button>
                      <button
                        type="button"
                        disabled={Boolean(switchingKeyId)}
                        onClick={(e) => {
                          e.stopPropagation();
                          setAccountOpen(false);
                          onRemoveKey(item.id);
                        }}
                        title="从本地列表移除此密钥"
                        aria-label={`移除密钥 ${item.displayLabel}`}
                        className="p-1 rounded text-[var(--text-muted)] hover:text-[var(--danger)] hover:bg-[var(--danger-soft)] opacity-0 group-hover:opacity-100 focus:opacity-100 transition cursor-pointer shrink-0 disabled:opacity-40"
                      >
                        <Trash2 className="h-3 w-3" />
                      </button>
                    </div>
                  );
                })}
              </div>
            </div>

            <div className="pt-2 border-t border-[var(--border)] flex items-center justify-between gap-2">
              <div className="flex items-center gap-2.5">
                {!isEnterprise && (
                  <button
                    type="button"
                    onClick={() => {
                      setAccountOpen(false);
                      void api.openUrl(keysManageUrl);
                    }}
                    className="inline-flex items-center gap-1 text-[11.5px] text-[var(--text-secondary)] hover:text-[var(--accent)] cursor-pointer"
                  >
                    <ExternalLink className="h-3 w-3" />
                    <span>平台管理</span>
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => {
                    setAccountOpen(false);
                    onOpenGeneralSettings();
                  }}
                  className="inline-flex items-center gap-1 text-[11.5px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
                >
                  <Settings className="h-3 w-3" />
                  <span>设置</span>
                </button>
              </div>
              <button
                type="button"
                data-testid="popover-logout"
                onClick={() => {
                  setAccountOpen(false);
                  onLogout();
                }}
                className="inline-flex items-center gap-1 text-[11.5px] text-[var(--danger)] hover:opacity-80 cursor-pointer"
              >
                <LogOut className="h-3 w-3" />
                <span>退出</span>
              </button>
            </div>
          </div>
        )}
      </div>
    </>
  );
}
