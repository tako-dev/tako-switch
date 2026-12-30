import { useEffect, useState } from "react";
import packageJson from "../../package.json";
import {
  AlertTriangle,
  ArrowUpCircle,
  Building2,
  Check,
  ChevronDown,
  Copy,
  ExternalLink,
  FileText,
  KeyRound,
  Loader2,
  LogOut,
  MessageSquare,
  Pencil,
  Plus,
  RefreshCw,
  Trash2,
  X,
} from "lucide-react";
import {
  api,
  DEFAULT_FALLBACK_MANIFEST_URL,
  DEFAULT_MANIFEST_URL,
  TAKO_FEEDBACK_URL,
  TAKO_RELEASES_URL,
  type AppId,
  type AppSnapshot,
  type AppUpdateStatus,
  type ContextSync,
  type DashboardPayload,
  type InstallProgressEvent,
  type SettingsPatch,
} from "../lib/api";
import {
  formatTokenExpiryLabel,
  isEnterpriseAccount,
  isTokenUnlimited,
  resolveEnterpriseRemainUsd,
  resolveEnterpriseUsedUsd,
} from "../lib/growth";
import { AppBrandIcon } from "./BrandIcons";
import { MaxContextLengthCard } from "./MaxContextLengthCard";
import { NetworkDiagnosticsCard } from "./NetworkDiagnosticsCard";
import {
  APP_DISPLAY_NAMES,
  CLIENT_ORDER,
  SegmentedControl,
  StatusPill,
  ToggleSwitch,
  calcPercent,
  formatVersion,
  installStageLabel,
  type NavRoute,
  type ThemePref,
  type UiDensity,
} from "./UiPrimitives";

interface SelfUpdateViewState {
  status: "idle" | "checking" | "latest" | "available" | "downloading" | "installing" | "error";
  version?: string;
  source?: string;
  percent?: number;
  error?: string | null;
}

interface GeneralSettingsPanelProps {
  dashboard: DashboardPayload | null;
  themePref: ThemePref;
  onChangeTheme: (pref: ThemePref) => void;
  uiDensity: UiDensity;
  onChangeDensity: (density: UiDensity) => void;
  anyTakoMode: boolean;
  fixingGateway: boolean;
  loggingIn: boolean;
  switchingKeyId: string | null;
  savingSettings: boolean;
  checkingUpdates: boolean;
  lastCheckedAt: string | null;
  updatableApps: AppSnapshot[];
  updatesMap: Partial<Record<AppId, AppUpdateStatus>>;
  installProgress: Partial<Record<AppId, InstallProgressEvent>>;
  cancellingApps: Partial<Record<AppId, boolean>>;
  busyApps: Partial<Record<AppId, boolean>>;
  selfUpdateView: SelfUpdateViewState;
  mcpEnabledCount: number;
  mcpTotalCount: number;
  remoteHubAllowed?: boolean;
  onEnsureGateway: () => void;
  onOAuthLogin: () => void;
  onOpenKeyModal: () => void;
  onSwitchKey: (keyId: string) => void;
  onRemoveKey: (keyId: string) => void;
  onRenameKeyAlias: (keyId: string, alias: string | null) => Promise<void>;
  onLogout: () => void;
  onRefreshAccount: () => void;
  onSavePatch: (patch: SettingsPatch, note?: string) => Promise<ContextSync | undefined>;
  onCheckUpdates: () => void;
  onInstallSelfUpdate: () => void;
  onInstallOrUpgrade: (appId: AppId) => void;
  onCancelInstall: (appId: AppId) => void;
  onOpenChangelog: () => void;
  onOpenFeedback: () => void;
  onNavigate: (route: NavRoute) => void;
}

const THEME_OPTIONS: { id: ThemePref; label: string }[] = [
  { id: "system", label: "跟随系统" },
  { id: "light", label: "浅色" },
  { id: "dark", label: "深色" },
];

const DENSITY_OPTIONS: { id: UiDensity; label: string }[] = [
  { id: "compact", label: "紧凑" },
  { id: "comfortable", label: "舒适" },
];

const DEFAULT_TAKO_ORIGIN = "https://tako.shiroha.tech";

function normalizeTakoOrigin(baseUrl?: string | null): string {
  const trimmed = (baseUrl ?? "").trim().replace(/\/+$/, "");
  if (!trimmed) return DEFAULT_TAKO_ORIGIN;
  return trimmed.endsWith("/v1") ? trimmed.slice(0, -3) : trimmed;
}

function resolveAccountKeyLabel(account?: DashboardPayload["account"]): string {
  if (!account) return "Tako 用户";
  const direct = account.displayLabel?.trim();
  if (direct) return direct;
  const user = account.userName?.trim();
  const key = account.keyName?.trim();
  if (user && key) return `${user} - ${key}`;
  if (user && account.maskedKey) return `${user} - ${account.maskedKey}`;
  return user || key || account.maskedKey || "Tako 用户";
}

export function GeneralSettingsPanel({
  dashboard,
  themePref,
  onChangeTheme,
  uiDensity,
  onChangeDensity,
  anyTakoMode,
  fixingGateway,
  loggingIn,
  switchingKeyId,
  savingSettings,
  checkingUpdates,
  lastCheckedAt,
  updatableApps,
  updatesMap,
  installProgress,
  cancellingApps,
  busyApps,
  selfUpdateView,
  mcpEnabledCount,
  mcpTotalCount,
  remoteHubAllowed = false,
  onEnsureGateway,
  onOAuthLogin,
  onOpenKeyModal,
  onSwitchKey,
  onRemoveKey,
  onRenameKeyAlias,
  onLogout,
  onRefreshAccount,
  onSavePatch,
  onCheckUpdates,
  onInstallSelfUpdate,
  onInstallOrUpgrade,
  onCancelInstall,
  onOpenChangelog,
  onOpenFeedback,
  onNavigate,
}: GeneralSettingsPanelProps) {
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [editingAliasId, setEditingAliasId] = useState<string | null>(null);
  const [editingAliasDraft, setEditingAliasDraft] = useState("");
  const [savingAlias, setSavingAlias] = useState(false);
  const [exportingDiag, setExportingDiag] = useState(false);
  const [exportedDiag, setExportedDiag] = useState(false);

  const [gatewayDisplayName, setGatewayDisplayName] = useState("Tako");
  const [outputDir, setOutputDir] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [manifestUrl, setManifestUrl] = useState("");
  const [fallbackManifestUrl, setFallbackManifestUrl] = useState("");

  useEffect(() => {
    if (!dashboard) return;
    setGatewayDisplayName(dashboard.state.gatewayDisplayName ?? "Tako");
    setOutputDir(dashboard.state.mcp.outputDir ?? "");
    setBaseUrl(dashboard.state.baseUrl ?? "");
    setManifestUrl(dashboard.state.manifestUrl ?? "");
    setFallbackManifestUrl(dashboard.state.fallbackManifestUrl ?? "");
  }, [dashboard]);

  const account = dashboard?.account;
  const savedKeys = account?.savedKeys ?? [];
  const takoOrigin = normalizeTakoOrigin(account?.baseUrl ?? dashboard?.state.baseUrl);
  const keysManageUrl = `${takoOrigin}/keys`;
  const primaryKeyLabel = resolveAccountKeyLabel(account);
  const isEnterprise = isEnterpriseAccount(account);
  const tokenUnlimited = isEnterprise && isTokenUnlimited(account);
  const remainUsd = isEnterprise
    ? resolveEnterpriseRemainUsd(account)
    : account?.walletRemainUsd;
  const usedUsd = isEnterprise
    ? resolveEnterpriseUsedUsd(account)
    : account?.walletUsedUsd;
  const tokenExpiry = isEnterprise
    ? formatTokenExpiryLabel(account?.tokenQuota?.expiredTime)
    : null;
  const pct5h = calcPercent(account?.quota?.windowUsed, account?.quota?.windowCostLimit);
  const pct7d = calcPercent(account?.quota?.weeklyUsed, account?.quota?.weeklyCostLimit);
  const hasSubQuota = Boolean(
    !isEnterprise &&
      account?.quota &&
      (account.quota.windowCostLimit > 0 || account.quota.weeklyCostLimit > 0),
  );
  const avatarChar = (account?.userName?.trim()?.[0] ?? "T").toUpperCase();

  const submitAliasEdit = async (keyId: string) => {
    if (savingAlias) return;
    setSavingAlias(true);
    try {
      await onRenameKeyAlias(keyId, editingAliasDraft.trim() || null);
      setEditingAliasId(null);
      setEditingAliasDraft("");
    } finally {
      setSavingAlias(false);
    }
  };

  const nameDirty =
    dashboard != null &&
    gatewayDisplayName.trim() !== (dashboard.state.gatewayDisplayName ?? "Tako").trim();
  const outputDirDirty =
    dashboard != null && outputDir.trim() !== (dashboard.state.mcp.outputDir ?? "").trim();
  const advancedDirty =
    dashboard != null &&
    (baseUrl.trim() !== dashboard.state.baseUrl.trim() ||
      manifestUrl.trim() !== dashboard.state.manifestUrl.trim() ||
      fallbackManifestUrl.trim() !== dashboard.state.fallbackManifestUrl.trim());

  const appsById = new Map((dashboard?.apps ?? []).map((app) => [app.id, app]));
  const rawHiddenApps = dashboard?.state.hiddenApps ?? [];
  const hiddenAppsSet = new Set<AppId>(
    CLIENT_ORDER.every((id) => rawHiddenApps.includes(id)) ? [] : rawHiddenApps,
  );
  const visibleAppsCount = CLIENT_ORDER.filter((id) => !hiddenAppsSet.has(id)).length;

  const handleToggleVisibleApp = (appId: AppId, nextVisible: boolean) => {
    if (!dashboard) return;
    const nextHidden = new Set<AppId>(hiddenAppsSet);
    if (nextVisible) {
      nextHidden.delete(appId);
    } else {
      if (visibleAppsCount <= 1) return;
      nextHidden.add(appId);
    }
    const orderedHidden = CLIENT_ORDER.filter((id) => nextHidden.has(id));
    void onSavePatch(
      { hiddenApps: orderedHidden },
      nextVisible
        ? `已在首页显示 ${APP_DISPLAY_NAMES[appId]}`
        : `已隐藏 ${APP_DISPLAY_NAMES[appId]}`,
    );
  };

  const handleExportDiagnostics = async () => {
    if (exportingDiag) return;
    setExportingDiag(true);
    try {
      const preview = await api.getSanitizedDiagnosticsPreview();
      const serialized = JSON.stringify(preview ?? {}, null, 2);
      if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
        await navigator.clipboard.writeText(serialized);
      } else {
        const textarea = document.createElement("textarea");
        textarea.value = serialized;
        textarea.style.position = "fixed";
        textarea.style.opacity = "0";
        document.body.appendChild(textarea);
        textarea.select();
        document.execCommand("copy");
        document.body.removeChild(textarea);
      }
      setExportedDiag(true);
      window.setTimeout(() => setExportedDiag(false), 2000);
    } catch {
      // Fallback: open in-app feedback modal which carries full sanitized diagnostics
      onOpenFeedback();
    } finally {
      setExportingDiag(false);
    }
  };

  return (
    <div className="tako-page-sub flex flex-col">
      {/* Page Head */}
      <div>
        <div className="text-[11px] font-bold tracking-[0.08em] uppercase text-[var(--accent)] mb-1">
          全局配置
        </div>
        <h1 className="text-[20px] font-semibold tracking-[-0.025em] text-[var(--text-primary)] leading-tight">
          通用设置
        </h1>
        <p className="text-[12.5px] text-[var(--text-secondary)] mt-1">
          管理账号密钥、外观偏好、网络诊断与后台静默更新。
        </p>
      </div>

      {/* Unhealthy Local Gateway Warning Banner (only shown when action is needed) */}
      {anyTakoMode && dashboard && !dashboard.localGatewayHealthy && (
        <div
          data-testid="settings-gateway-warning"
          className="rounded-[10px] border border-[var(--warning-border)] bg-[var(--warning-soft)] px-3.5 py-2.5 flex items-center justify-between gap-3 flex-wrap"
        >
          <div className="flex items-center gap-2 text-[12px] text-[var(--warning)] min-w-0">
            <AlertTriangle className="h-4 w-4 shrink-0" />
            <span className="truncate">
              本地统一网关未运行（{dashboard.localGatewayUrl ?? "http://127.0.0.1:18419"}）
            </span>
          </div>
          <button
            type="button"
            disabled={fixingGateway}
            onClick={onEnsureGateway}
            className="h-7 px-2.5 rounded-[7px] bg-[var(--bg-card)] border border-[var(--warning-border)] text-[var(--warning)] text-[11.5px] font-semibold cursor-pointer disabled:opacity-50 shrink-0"
          >
            {fixingGateway ? "修复中..." : "立即启动"}
          </button>
        </div>
      )}

      {/* Max Context Length Card (top card) */}
      <MaxContextLengthCard
        savedMaxContextWindow={dashboard?.state.maxContextWindow}
        seriesOverrides={dashboard?.state.seriesOverrides}
        modelOverrides={dashboard?.state.modelOverrides}
        disabled={savingSettings || !dashboard}
        onSavePatch={onSavePatch}
      />

      {/* Account, Active Key & Local Keys Switcher Card */}
      <section
        data-testid="settings-account-keys-card"
        className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] tako-panel-pad flex flex-col gap-3.5"
      >
        {account?.loggedIn ? (
          <div className="flex flex-col gap-3.5">
            <div className="flex flex-wrap items-center justify-between gap-4">
              <div className="flex items-center gap-3 min-w-0 flex-1">
                <span className="h-[42px] w-[42px] rounded-[12px] bg-gradient-to-br from-[#6a61eb] to-[#4539ca] text-white text-[15px] font-bold inline-flex items-center justify-center shrink-0">
                  {avatarChar}
                </span>
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2 flex-wrap">
                    <span className="text-[14px] font-semibold text-[var(--text-primary)] break-all">
                      {primaryKeyLabel}
                    </span>
                    {isEnterprise && (
                      <StatusPill tone="system">
                        <Building2 className="h-3 w-3" />
                        <span>企业模式</span>
                      </StatusPill>
                    )}
                    {account.activeKeyAlias && (
                      <StatusPill tone="accent">{account.activeKeyAlias}</StatusPill>
                    )}
                    {!isEnterprise && account.planName && (
                      <StatusPill tone="neutral">{account.planName}</StatusPill>
                    )}
                  </div>
                  <div className="text-[11.5px] text-[var(--text-muted)] font-mono truncate mt-0.5">
                    {account.maskedKey ?? "已通过 OAuth 授权登录"}
                  </div>
                </div>
              </div>

              {isEnterprise ? (
                <div
                  data-testid="settings-enterprise-quota"
                  className="pl-4 border-l border-[var(--border)] tabular-nums shrink-0"
                >
                  <div className="text-[10.5px] text-[var(--text-muted)]">当前密钥额度</div>
                  <div className="text-[16px] font-semibold text-[var(--text-primary)] mt-0.5">
                    {tokenUnlimited
                      ? "无限额"
                      : remainUsd !== null && remainUsd !== undefined
                        ? `$${remainUsd.toFixed(2)}`
                        : "—"}
                  </div>
                  {usedUsd !== null && usedUsd !== undefined && (
                    <div className="text-[10.5px] text-[var(--text-muted)]">
                      本 Key 累计已用 ${usedUsd.toFixed(2)}
                    </div>
                  )}
                  {tokenExpiry && (
                    <div
                      className={`text-[10.5px] mt-0.5 ${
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
                  <div className="pl-4 border-l border-[var(--border)] tabular-nums shrink-0">
                    <div className="text-[10.5px] text-[var(--text-muted)]">钱包余额</div>
                    <div className="text-[16px] font-semibold text-[var(--text-primary)] mt-0.5">
                      ${remainUsd.toFixed(2)}
                    </div>
                    {usedUsd !== null && usedUsd !== undefined && (
                      <div className="text-[10.5px] text-[var(--text-muted)]">
                        累计已用 ${usedUsd.toFixed(2)}
                      </div>
                    )}
                  </div>
                )
              )}

              <div className="flex items-center gap-2 shrink-0">
                <button
                  type="button"
                  onClick={onRefreshAccount}
                  className="h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1.5 cursor-pointer"
                >
                  <RefreshCw className="h-3.5 w-3.5" />
                  <span>刷新</span>
                </button>
                <button
                  type="button"
                  onClick={onLogout}
                  className="h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--danger-soft)] text-[12px] text-[var(--danger)] inline-flex items-center gap-1.5 cursor-pointer"
                >
                  <LogOut className="h-3.5 w-3.5" />
                  <span>退出当前</span>
                </button>
              </div>
            </div>

            {hasSubQuota && (
              <div className="pt-3 border-t border-[var(--border)] grid grid-cols-2 gap-4 text-[11.5px]">
                <div>
                  <div className="flex items-center justify-between text-[var(--text-secondary)] tabular-nums mb-1">
                    <span>5 小时窗口配额</span>
                    <span className="font-semibold text-[var(--text-primary)]">{pct5h}%</span>
                  </div>
                  <div className="h-1.5 rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                    <div
                      className="h-full rounded-full bg-[var(--accent)]"
                      style={{ width: `${Math.max(2, pct5h)}%` }}
                    />
                  </div>
                </div>
                <div>
                  <div className="flex items-center justify-between text-[var(--text-secondary)] tabular-nums mb-1">
                    <span>7 天周期配额</span>
                    <span className="font-semibold text-[var(--text-primary)]">{pct7d}%</span>
                  </div>
                  <div className="h-1.5 rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                    <div
                      className="h-full rounded-full bg-[var(--accent)]"
                      style={{ width: `${Math.max(2, pct7d)}%` }}
                    />
                  </div>
                </div>
              </div>
            )}
          </div>
        ) : (
          <div className="flex flex-wrap items-center justify-between gap-4">
            <div className="min-w-0 flex-1">
              <div className="text-[14px] font-semibold text-[var(--text-primary)]">
                {savedKeys.length > 0 ? "当前未启用任何密钥" : "尚未登录 Tako 账号"}
              </div>
              <p className="text-[12px] text-[var(--text-muted)] mt-0.5">
                {savedKeys.length > 0
                  ? "重新启用本地已保存密钥，或添加新 Key / OAuth 登录。"
                  : "登录后自动同步全部客户端与 MCP 能力。"}
              </p>
            </div>
            <div className="flex items-center gap-2 shrink-0">
              <button
                type="button"
                onClick={onOpenKeyModal}
                className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] inline-flex items-center gap-1.5 cursor-pointer"
              >
                <KeyRound className="h-3.5 w-3.5" />
                <span>手动填入 Key</span>
              </button>
              <button
                type="button"
                disabled={loggingIn}
                onClick={onOAuthLogin}
                className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold cursor-pointer disabled:opacity-60"
              >
                {loggingIn ? "登录中..." : "OAuth 一键登录"}
              </button>
            </div>
          </div>
        )}

        {/* Local Saved Keys List (key-centric switching, supports multiple keys under the same account) */}
        {(account?.loggedIn || savedKeys.length > 0) && (
          <div className="pt-3 border-t border-[var(--border)] flex flex-col gap-2.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="min-w-0">
                <div className="text-[12.5px] font-semibold text-[var(--text-primary)]">
                  本地密钥列表 ({savedKeys.length})
                </div>
                <p className="text-[11px] text-[var(--text-muted)] mt-0.5">
                  支持同账号保存多把 Key，切换后本地网关即时生效。
                </p>
              </div>
              <div className="flex items-center gap-1.5 shrink-0">
                {!isEnterprise && (
                  <button
                    type="button"
                    onClick={() => void api.openUrl(keysManageUrl)}
                    className="h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer"
                  >
                    <ExternalLink className="h-3 w-3" />
                    <span>平台密钥管理</span>
                  </button>
                )}
                <button
                  type="button"
                  data-testid="settings-add-key"
                  onClick={onOpenKeyModal}
                  className="h-7 px-2.5 rounded-[7px] bg-[var(--accent-soft)] hover:bg-[var(--accent)] text-[var(--accent)] hover:text-white border border-[var(--accent)]/30 text-[11.5px] font-medium inline-flex items-center gap-1 transition cursor-pointer"
                >
                  <Plus className="h-3 w-3" />
                  <span>添加密钥</span>
                </button>
              </div>
            </div>

            <div className="flex flex-col gap-1.5">
              {savedKeys.map((item) => {
                const isSwitching = switchingKeyId === item.id;
                const isEditing = editingAliasId === item.id;
                return (
                  <div
                    key={item.id}
                    data-testid={`saved-key-row-${item.id}`}
                    className={`rounded-[10px] border px-3 py-2 flex flex-wrap items-center justify-between gap-2.5 transition-colors ${
                      item.active
                        ? "border-[var(--accent)]/40 bg-[var(--accent-soft)]/50"
                        : "border-[var(--border)] bg-[var(--bg-canvas)]/45 hover:bg-[var(--bg-subtle)]/60"
                    }`}
                  >
                    <div className="flex items-center gap-2.5 min-w-0 flex-1">
                      <span
                        className={`h-5 w-5 rounded-full inline-flex items-center justify-center shrink-0 ${
                          item.active
                            ? "bg-[var(--accent)] text-white"
                            : "border border-[var(--border-strong)] text-transparent"
                        }`}
                      >
                        <Check className="h-3 w-3" />
                      </span>
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-1.5 flex-wrap">
                          <span className="text-[12.5px] font-semibold text-[var(--text-primary)] break-all">
                            {item.displayLabel}
                          </span>
                          {item.alias && !isEditing && (
                            <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded bg-[var(--bg-card)] border border-[var(--border)] text-[var(--accent)] shrink-0">
                              {item.alias}
                            </span>
                          )}
                          {item.authSource === "oauth" && (
                            <span className="text-[10px] px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-muted)] shrink-0">
                              OAuth
                            </span>
                          )}
                        </div>
                        <div className="text-[11px] font-mono text-[var(--text-muted)] truncate mt-0.5">
                          {item.maskedKey}
                        </div>
                        {isEditing && (
                          <form
                            onSubmit={(e) => {
                              e.preventDefault();
                              void submitAliasEdit(item.id);
                            }}
                            className="mt-1.5 flex items-center gap-1.5 max-w-[300px]"
                          >
                            <input
                              type="text"
                              autoFocus
                              maxLength={40}
                              value={editingAliasDraft}
                              onChange={(e) => setEditingAliasDraft(e.target.value)}
                              onKeyDown={(e) => {
                                if (e.key === "Escape") {
                                  setEditingAliasId(null);
                                  setEditingAliasDraft("");
                                }
                              }}
                              placeholder="输入备注标签（留空清除）"
                              className="h-7 flex-1 min-w-0 px-2 rounded-[6px] border border-[var(--accent)] bg-[var(--bg-card)] text-[11.5px] text-[var(--text-primary)] focus:outline-none"
                            />
                            <button
                              type="submit"
                              disabled={savingAlias}
                              className="h-7 px-2 rounded-[6px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11px] font-medium cursor-pointer disabled:opacity-50"
                            >
                              保存
                            </button>
                            <button
                              type="button"
                              onClick={() => {
                                setEditingAliasId(null);
                                setEditingAliasDraft("");
                              }}
                              aria-label="取消编辑备注"
                              className="h-7 w-7 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-muted)] inline-flex items-center justify-center cursor-pointer"
                            >
                              <X className="h-3 w-3" />
                            </button>
                          </form>
                        )}
                      </div>
                    </div>

                    <div className="flex items-center gap-1.5 shrink-0">
                      {item.active ? (
                        <StatusPill tone="accent">使用中</StatusPill>
                      ) : (
                        <button
                          type="button"
                          disabled={Boolean(switchingKeyId)}
                          onClick={() => onSwitchKey(item.id)}
                          className="h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--accent)] hover:text-[var(--accent)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
                        >
                          {isSwitching && <Loader2 className="h-3 w-3 animate-spin" />}
                          <span>{isSwitching ? "切换中..." : "切换"}</span>
                        </button>
                      )}
                      <button
                        type="button"
                        disabled={Boolean(switchingKeyId)}
                        onClick={() => {
                          if (isEditing) {
                            setEditingAliasId(null);
                            setEditingAliasDraft("");
                          } else {
                            setEditingAliasId(item.id);
                            setEditingAliasDraft(item.alias ?? "");
                          }
                        }}
                        title="设置本地备注标签"
                        aria-label={`编辑备注 ${item.displayLabel}`}
                        className="h-7 w-7 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center cursor-pointer disabled:opacity-40"
                      >
                        <Pencil className="h-3 w-3" />
                      </button>
                      <button
                        type="button"
                        disabled={Boolean(switchingKeyId)}
                        onClick={() => onRemoveKey(item.id)}
                        title="仅从本地列表移除（不会删除平台密钥）"
                        aria-label={`移除密钥 ${item.displayLabel}`}
                        className="h-7 w-7 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--danger-soft)] hover:border-[var(--danger)]/30 text-[var(--text-muted)] hover:text-[var(--danger)] inline-flex items-center justify-center cursor-pointer disabled:opacity-40"
                      >
                        <Trash2 className="h-3 w-3" />
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        )}
      </section>

      {/* Desktop Tools Visibility Card */}
      <section
        data-testid="settings-visible-tools-card"
        className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] overflow-hidden flex flex-col"
      >
        <div className="tako-panel-head border-b border-[var(--border)] flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
              首页与托盘显示的工具
            </h2>
            <p className="text-[11px] text-[var(--text-muted)] mt-0.5">
              隐藏暂不使用的客户端（至少保留 1 项）。
            </p>
          </div>
          {hiddenAppsSet.size > 0 && (
            <button
              type="button"
              data-testid="settings-show-all-apps"
              disabled={savingSettings || !dashboard}
              onClick={() =>
                void onSavePatch({ hiddenApps: [] }, "已恢复显示全部桌面工具")
              }
              className="h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--accent)] cursor-pointer disabled:opacity-50 shrink-0"
            >
              恢复全部显示
            </button>
          )}
        </div>
        <div className="tako-panel-body py-3 grid grid-cols-1 sm:grid-cols-2 gap-2.5">
          {CLIENT_ORDER.map((appId) => {
            const app = appsById.get(appId);
            const visible = !hiddenAppsSet.has(appId);
            const isLastVisible = visible && visibleAppsCount <= 1;
            const statusText = app?.install.installed
              ? app.install.version
                ? `已安装 ${formatVersion(app.install.version)}`
                : "已安装"
              : "未安装";
            return (
              <div
                key={appId}
                className={`rounded-[10px] border px-3 py-2.5 flex items-center justify-between gap-3 transition-colors ${
                  visible
                    ? "border-[var(--border)] bg-[var(--bg-canvas)]/45"
                    : "border-[var(--border)] bg-[var(--bg-subtle)]/40 opacity-75"
                }`}
              >
                <div className="flex items-center gap-2.5 min-w-0">
                  <AppBrandIcon appId={appId} className="h-7 w-7 shrink-0" />
                  <div className="min-w-0">
                    <div className="text-[12.5px] font-medium text-[var(--text-primary)] truncate">
                      {APP_DISPLAY_NAMES[appId]}
                    </div>
                    <div className="text-[11px] text-[var(--text-muted)] truncate mt-0.5">
                      {statusText}
                      {!visible ? " · 已隐藏" : isLastVisible ? " · 至少保留 1 项" : ""}
                    </div>
                  </div>
                </div>
                <ToggleSwitch
                  checked={visible}
                  disabled={savingSettings || !dashboard || isLastVisible}
                  ariaLabel={`显示 ${APP_DISPLAY_NAMES[appId]}`}
                  data-testid={`settings-visible-app-${appId}`}
                  onChange={(next) => handleToggleVisibleApp(appId, next)}
                />
              </div>
            );
          })}
        </div>
      </section>

      {/* Full-width Network Connection Mode & One-Click Diagnostics Card */}
      <NetworkDiagnosticsCard
        proxyMode={dashboard?.state.proxyMode}
        bypassSystemProxy={dashboard?.state.bypassSystemProxy}
        savingSettings={savingSettings || !dashboard}
        onSavePatch={onSavePatch}
      />

      {/* Two-Column Global Cards: Appearance & Behavior + Silent Update & Diagnostics */}
      <div className="grid grid-cols-1 min-[700px]:grid-cols-2 gap-[var(--density-section-gap)]">
        {/* Card 1: Appearance & Behavior */}
        <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] overflow-hidden flex flex-col">
          <div className="tako-panel-head border-b border-[var(--border)]">
            <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
              外观与行为
            </h2>
          </div>
          <div className="divide-y divide-[var(--border)] tako-panel-body flex-1">
            <div className="tako-setting-row flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
                  开机自动启动
                </div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5 leading-snug">
                  登录后保持网关与托盘常驻。
                </div>
              </div>
              <ToggleSwitch
                checked={dashboard?.state.autoLaunchAtLogin ?? true}
                disabled={savingSettings || !dashboard}
                ariaLabel="开机自动启动"
                data-testid="settings-auto-launch-at-login-toggle"
                onChange={(next) =>
                  void onSavePatch(
                    { autoLaunchAtLogin: next },
                    next ? "已开启开机自动启动" : "已关闭开机自动启动",
                  )
                }
              />
            </div>

            <div className="tako-setting-row flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
                  工作台模式
                </div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5 leading-snug">
                  简洁直达主力工具，开发者管理全量桌面端与 CLI。
                </div>
              </div>
              <SegmentedControl
                testId="settings-ui-mode"
                options={[
                  { id: "simple", label: "简洁" },
                  { id: "developer", label: "开发者" },
                ]}
                value={dashboard?.state.uiMode ?? "simple"}
                onChange={(next) =>
                  void onSavePatch(
                    { uiMode: next, uiModeSelected: true },
                    next === "simple" ? "已切换为简洁模式" : "已切换为开发者模式",
                  )
                }
              />
            </div>

            <div className="tako-setting-row flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1 text-[12.5px] font-medium text-[var(--text-primary)]">
                界面主题
              </div>
              <SegmentedControl
                testId="settings-theme-pref"
                options={THEME_OPTIONS}
                value={themePref}
                onChange={onChangeTheme}
              />
            </div>

            <div className="tako-setting-row flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1 text-[12.5px] font-medium text-[var(--text-primary)]">
                界面密度
              </div>
              <SegmentedControl
                testId="settings-ui-density"
                options={DENSITY_OPTIONS}
                value={uiDensity}
                onChange={onChangeDensity}
              />
            </div>

            <div className="tako-setting-row flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
                  {isEnterprise ? "菜单栏显示密钥剩余额度" : "菜单栏显示实时余额"}
                </div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5 leading-snug">
                  {isEnterprise
                    ? "状态栏展示当前密钥剩余额度（无限额自动隐藏）。"
                    : "在系统状态栏展示当前余额。"}
                </div>
              </div>
              <ToggleSwitch
                checked={dashboard?.state.showTrayBalance ?? true}
                disabled={savingSettings || !dashboard}
                ariaLabel={isEnterprise ? "菜单栏显示密钥剩余额度" : "菜单栏显示实时余额"}
                onChange={(next) =>
                  void onSavePatch(
                    { showTrayBalance: next },
                    next
                      ? isEnterprise
                        ? "已开启菜单栏密钥剩余额度"
                        : "已开启菜单栏实时余额"
                      : isEnterprise
                        ? "已关闭菜单栏密钥剩余额度"
                        : "已关闭菜单栏实时余额",
                  )
                }
              />
            </div>

            <div className="tako-setting-row flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
                  {isEnterprise
                    ? "首页显示「当前密钥用量」卡片"
                    : "首页显示「用量与邀请」卡片"}
                </div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5 leading-snug">
                  关闭后仍可从顶栏账号下拉菜单进入。
                </div>
              </div>
              <ToggleSwitch
                checked={!(dashboard?.state.hideGrowthCard ?? false)}
                disabled={savingSettings || !dashboard}
                ariaLabel={
                  isEnterprise
                    ? "首页显示当前密钥用量卡片"
                    : "首页显示用量与邀请卡片"
                }
                testId="setting-show-growth-card"
                onChange={(next) =>
                  void onSavePatch(
                    { hideGrowthCard: !next },
                    next
                      ? isEnterprise
                        ? "已恢复首页「当前密钥用量」卡片"
                        : "已恢复首页「用量与邀请」卡片"
                      : isEnterprise
                        ? "已隐藏首页「当前密钥用量」卡片"
                        : "已隐藏首页「用量与邀请」卡片",
                  )
                }
              />
            </div>

            <div className="tako-setting-row flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
                  客户端优先简体中文
                </div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5 leading-snug">
                  Codex / Claude / 反重力界面与中文交互偏好。
                </div>
              </div>
              <ToggleSwitch
                checked={dashboard?.state.preferChineseUi ?? true}
                disabled={savingSettings || !dashboard}
                ariaLabel="客户端优先简体中文"
                onChange={(next) =>
                  void onSavePatch(
                    { preferChineseUi: next },
                    next ? "已开启客户端简体中文偏好" : "已关闭客户端简体中文偏好",
                  )
                }
              />
            </div>

            <div className="tako-setting-row flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
                  反重力进展反馈
                </div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5 leading-snug">
                  行动前说明计划、关键节点简短同步，不覆盖已有规则。
                </div>
              </div>
              <ToggleSwitch
                checked={dashboard?.state.agyFeedbackPreset ?? true}
                disabled={savingSettings || !dashboard}
                ariaLabel="反重力进展反馈 Antigravity progress updates"
                onChange={(next) =>
                  void onSavePatch(
                    { agyFeedbackPreset: next },
                    next ? "已开启反重力进展反馈预设" : "已关闭反重力进展反馈预设",
                  )
                }
              />
            </div>
          </div>
        </section>

        {/* Card 2: Silent Auto-Update, Diagnostics & Shortcuts */}
        <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] overflow-hidden flex flex-col">
          <div className="tako-panel-head border-b border-[var(--border)] flex items-center justify-between gap-2">
            <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
              静默更新与诊断
            </h2>
            {lastCheckedAt && (
              <span className="text-[11px] text-[var(--text-muted)] tabular-nums">
                上次检查 {lastCheckedAt}
              </span>
            )}
          </div>
          <div className="divide-y divide-[var(--border)] tako-panel-body flex-1">
            <div className="tako-setting-row flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
                  后台静默自动更新
                </div>
                <div
                  data-testid="settings-silent-update-desc"
                  className="text-[11px] text-[var(--text-muted)] mt-0.5 leading-snug"
                >
                  后台静默预下载并在托盘空闲时无感更新，不弹窗打断工作
                </div>
              </div>
              <ToggleSwitch
                checked={dashboard?.state.autoCheckUpdates ?? true}
                disabled={savingSettings || !dashboard}
                ariaLabel="后台静默自动更新"
                data-testid="settings-auto-update-toggle"
                onChange={(next) =>
                  void onSavePatch(
                    { autoCheckUpdates: next },
                    next ? "已开启后台静默自动更新" : "已关闭后台静默自动更新",
                  )
                }
              />
            </div>

            <div className="tako-setting-row flex flex-col gap-2">
              <div className="flex items-center justify-between gap-2">
                <div className="min-w-0">
                  <div className="flex items-center gap-1.5 flex-wrap">
                    <span className="text-[12.5px] font-medium text-[var(--text-primary)]">
                      Tako Switch v{dashboard?.appVersion ?? packageJson.version}
                    </span>
                    <button
                      type="button"
                      onClick={onOpenChangelog}
                      className="inline-flex items-center gap-0.5 text-[11px] text-[var(--accent)] hover:underline cursor-pointer"
                    >
                      <FileText className="h-3 w-3" />
                      <span>更新日志</span>
                    </button>
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)] mt-0.5">
                    {selfUpdateView.status === "available" && selfUpdateView.version
                      ? `发现新版 v${selfUpdateView.version}`
                      : selfUpdateView.status === "latest"
                        ? "当前已是最新版本"
                        : selfUpdateView.error
                          ? selfUpdateView.error
                          : "自动优选国内加速源与 GitHub 回退"}
                  </div>
                </div>

                {selfUpdateView.status === "downloading" ||
                selfUpdateView.status === "installing" ? (
                  <span className="text-[11.5px] font-semibold text-[var(--accent)] tabular-nums shrink-0">
                    {selfUpdateView.status === "installing"
                      ? "安装中..."
                      : `${selfUpdateView.percent ?? 0}%`}
                  </span>
                ) : selfUpdateView.status === "available" ||
                  selfUpdateView.status === "error" ? (
                  <button
                    type="button"
                    onClick={onInstallSelfUpdate}
                    className="h-7 px-2.5 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium cursor-pointer shrink-0"
                  >
                    {selfUpdateView.status === "error" ? "重试" : "立即更新"}
                  </button>
                ) : (
                  <button
                    type="button"
                    disabled={checkingUpdates}
                    onClick={onCheckUpdates}
                    className="h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-primary)] cursor-pointer disabled:opacity-50 shrink-0"
                  >
                    {checkingUpdates ? "检查中..." : "检查更新"}
                  </button>
                )}
              </div>

              {(selfUpdateView.status === "downloading" ||
                selfUpdateView.status === "installing") && (
                <div className="h-1 w-full rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                  <div
                    className="h-full rounded-full bg-[var(--accent)] transition-all duration-150"
                    style={{ width: `${Math.max(4, selfUpdateView.percent ?? 4)}%` }}
                  />
                </div>
              )}
            </div>

            <div className="tako-setting-row flex flex-col gap-2">
              <div className="flex items-center justify-between gap-2">
                <div className="min-w-0">
                  <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
                    桌面客户端按需更新
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)] mt-0.5">
                    {updatableApps.length > 0
                      ? `发现 ${updatableApps.length} 个客户端可更新`
                      : "已显示的客户端均为受控最新版本"}
                  </div>
                </div>
                {updatableApps.length === 0 && <StatusPill tone="ok">最新</StatusPill>}
              </div>

              {updatableApps.length > 0 && (
                <div className="flex flex-col gap-1.5 pt-0.5">
                  {updatableApps.map((app) => {
                    const upd = updatesMap[app.id];
                    const prog = installProgress[app.id];
                    return (
                      <div
                        key={app.id}
                        className="rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)]/55 px-2.5 py-1.5 flex items-center justify-between gap-2"
                      >
                        <div className="min-w-0">
                          <div className="text-[12px] font-medium text-[var(--text-primary)] truncate">
                            {APP_DISPLAY_NAMES[app.id]}
                          </div>
                          <div className="text-[10.5px] text-[var(--text-muted)] tabular-nums truncate">
                            {app.install.version ? formatVersion(app.install.version) : "当前版本"} →{" "}
                            {upd?.remoteVersion ? formatVersion(upd.remoteVersion) : "新版"}
                          </div>
                        </div>
                        {prog ? (
                          prog.stage === "downloading" ? (
                            <div className="flex items-center gap-1.5 shrink-0">
                              <span className="text-[11px] font-medium text-[var(--accent)] tabular-nums">
                                {Math.round(prog.percent)}%
                              </span>
                              <button
                                type="button"
                                disabled={Boolean(cancellingApps[app.id])}
                                onClick={() => onCancelInstall(app.id)}
                                className="h-6 px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] text-[10.5px] text-[var(--text-secondary)] hover:text-[var(--danger)] cursor-pointer disabled:opacity-50"
                              >
                                {cancellingApps[app.id] ? "..." : "取消"}
                              </button>
                            </div>
                          ) : (
                            <span className="text-[11px] font-medium text-[var(--accent)] tabular-nums shrink-0">
                              {installStageLabel(prog.stage)} {Math.round(prog.percent)}%
                            </span>
                          )
                        ) : (
                          <button
                            type="button"
                            data-testid={`settings-upgrade-${app.id}`}
                            disabled={Boolean(busyApps[app.id])}
                            onClick={() => onInstallOrUpgrade(app.id)}
                            className="h-7 px-2.5 rounded-[7px] bg-[var(--accent-soft)] hover:bg-[var(--accent-border)] text-[var(--accent)] border border-[var(--accent-border)] text-[11.5px] font-medium inline-flex items-center gap-1 cursor-pointer disabled:opacity-50 shrink-0"
                          >
                            <ArrowUpCircle className="h-3 w-3 shrink-0" />
                            <span>更新</span>
                          </button>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
            </div>

            <div className="tako-setting-row flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
                  脱敏诊断报告与反馈
                </div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5 leading-snug">
                  不含对话与 API Key 原文，便于快速排障。
                </div>
              </div>
              <div className="flex items-center gap-1.5 shrink-0">
                <button
                  type="button"
                  data-testid="settings-export-diagnostics"
                  disabled={exportingDiag}
                  onClick={() => void handleExportDiagnostics()}
                  className="h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
                >
                  {exportingDiag ? (
                    <Loader2 className="h-3 w-3 animate-spin" />
                  ) : exportedDiag ? (
                    <Check className="h-3 w-3 text-[var(--success)]" />
                  ) : (
                    <Copy className="h-3 w-3 text-[var(--text-secondary)]" />
                  )}
                  <span>{exportedDiag ? "已复制" : "导出诊断"}</span>
                </button>
                <button
                  type="button"
                  data-testid="settings-open-feedback"
                  onClick={onOpenFeedback}
                  className="h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--accent)] inline-flex items-center gap-1 cursor-pointer"
                >
                  <MessageSquare className="h-3 w-3" />
                  <span>反馈</span>
                </button>
              </div>
            </div>

            <div className="tako-setting-row flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
                  匿名使用诊断与故障上报
                </div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5 leading-snug">
                  仅上报安装成功率、下载线路与脱敏崩溃日志。
                </div>
              </div>
              <ToggleSwitch
                checked={dashboard?.state.telemetryEnabled ?? true}
                disabled={savingSettings || !dashboard}
                ariaLabel="匿名使用诊断与故障上报"
                onChange={(next) =>
                  void onSavePatch(
                    { telemetryEnabled: next },
                    next ? "已开启匿名诊断与故障上报" : "已关闭匿名诊断与故障上报",
                  )
                }
              />
            </div>

            <div className="tako-setting-row flex items-center justify-between gap-3">
              <div className="min-w-0">
                <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
                  全局 MCP 能力
                </div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5">
                  已开启 {mcpEnabledCount} / {mcpTotalCount} 项，同步至 Tako 模式客户端。
                </div>
              </div>
              <button
                type="button"
                onClick={() => onNavigate("mcp")}
                className="text-[12px] font-semibold text-[var(--accent)] hover:underline cursor-pointer shrink-0"
              >
                管理能力 →
              </button>
            </div>

            {remoteHubAllowed === true && (
              <div className="tako-setting-row flex items-center justify-between gap-3">
                <div className="min-w-0">
                  <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
                    手机远程协同
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)] mt-0.5">
                    管理手机端远程唤起与受控文档同步。
                  </div>
                </div>
                <button
                  type="button"
                  data-testid="general-open-remote-btn"
                  onClick={() => onNavigate("remote")}
                  className="text-[12px] font-semibold text-[var(--accent)] hover:underline cursor-pointer shrink-0"
                >
                  管理协同 →
                </button>
              </div>
            )}
          </div>
        </section>
      </div>

      {/* Collapsible Advanced Configuration (low-frequency gateway, custom endpoints, output dir & release channel) */}
      <div>
        <button
          type="button"
          data-testid="settings-advanced-toggle"
          onClick={() => setAdvancedOpen((prev) => !prev)}
          className="w-full h-10 rounded-[10px] border border-dashed border-[var(--border-strong)] hover:border-[var(--accent)]/60 text-[12px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center gap-1.5 transition cursor-pointer"
        >
          <ChevronDown
            className={`h-3.5 w-3.5 transition-transform ${advancedOpen ? "rotate-180" : ""}`}
          />
          <span>
            {advancedOpen
              ? "收起高级配置"
              : "展开高级配置（本地网关、输出目录、自定义端点与更新频道）"}
          </span>
        </button>

        {advancedOpen && (
          <div
            data-testid="settings-advanced-panel"
            className="mt-3 rounded-[13px] border border-[var(--border)] bg-[var(--bg-card)] p-4 flex flex-col gap-3.5"
          >
            {/* Local Gateway Status & Display Name */}
            <div className="flex flex-wrap items-center justify-between gap-3 pb-3 border-b border-[var(--border)]">
              <div className="min-w-0">
                <div className="text-[12px] font-medium text-[var(--text-primary)]">
                  本地统一网关
                </div>
                <div className="text-[11px] font-mono text-[var(--text-muted)] mt-0.5 truncate">
                  {dashboard?.localGatewayUrl ?? "http://127.0.0.1:18419"}
                </div>
              </div>
              {!anyTakoMode ? (
                <StatusPill tone="neutral">待机</StatusPill>
              ) : dashboard?.localGatewayHealthy ? (
                <StatusPill tone="ok">运行中</StatusPill>
              ) : (
                <button
                  type="button"
                  disabled={fixingGateway}
                  onClick={onEnsureGateway}
                  className="h-7 px-2.5 rounded-[7px] bg-[var(--warning-soft)] text-[var(--warning)] text-[11.5px] font-semibold cursor-pointer disabled:opacity-50 shrink-0"
                >
                  {fixingGateway ? "修复中..." : "立即启动"}
                </button>
              )}
            </div>

            <div className="grid grid-cols-1 min-[640px]:grid-cols-2 gap-3">
              <div className="flex flex-col gap-1.5">
                <label className="text-[12px] font-medium text-[var(--text-primary)]">
                  网关显示名称
                </label>
                <div className="flex items-center gap-2">
                  <input
                    type="text"
                    maxLength={60}
                    value={gatewayDisplayName}
                    placeholder="Tako"
                    onChange={(e) => setGatewayDisplayName(e.target.value)}
                    className="flex-1 min-w-0 h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12px] text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
                  />
                  <button
                    type="button"
                    disabled={!nameDirty || savingSettings}
                    onClick={() =>
                      void onSavePatch(
                        { gatewayDisplayName: gatewayDisplayName.trim() || "Tako" },
                        "网关显示名称已保存",
                      )
                    }
                    className="h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-primary)] cursor-pointer disabled:opacity-45 shrink-0"
                  >
                    保存
                  </button>
                </div>
              </div>

              <div className="flex flex-col gap-1.5">
                <label className="text-[12px] font-medium text-[var(--text-primary)]">
                  媒体文件输出目录
                </label>
                <div className="flex items-center gap-2">
                  <input
                    type="text"
                    value={outputDir}
                    placeholder="~/Downloads/Tako"
                    onChange={(e) => setOutputDir(e.target.value)}
                    className="flex-1 min-w-0 h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12px] font-mono text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
                  />
                  <button
                    type="button"
                    disabled={!outputDirDirty || savingSettings || !dashboard}
                    onClick={() => {
                      if (!dashboard) return;
                      void onSavePatch(
                        { mcp: { ...dashboard.state.mcp, outputDir: outputDir.trim() } },
                        "媒体输出目录已保存",
                      );
                    }}
                    className="h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-primary)] cursor-pointer disabled:opacity-45 shrink-0"
                  >
                    保存
                  </button>
                </div>
              </div>
            </div>

            <div className="flex flex-col gap-1.5">
              <label className="text-[12px] font-medium text-[var(--text-primary)]">
                Tako 服务端地址 (baseUrl)
              </label>
              <input
                type="url"
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
                placeholder="https://api.tako.example"
                className="h-[34px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12px] font-mono text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
              />
            </div>

            <div className="flex items-center justify-between gap-3 py-1">
              <div className="min-w-0 flex-1">
                <div className="text-[12px] font-medium text-[var(--text-primary)]">
                  客户端更新频道
                </div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5 leading-snug">
                  稳定版面向全量用户；灰度尝鲜可提前体验候选客户端。
                </div>
              </div>
              <SegmentedControl
                testId="settings-release-channel"
                options={[
                  { id: "stable", label: "稳定版" },
                  { id: "canary", label: "灰度尝鲜" },
                ]}
                value={dashboard?.state.releaseChannel ?? "stable"}
                onChange={(next) =>
                  void onSavePatch(
                    { releaseChannel: next },
                    next === "canary"
                      ? "已切换至 Canary 灰度更新频道"
                      : "已切回稳定版更新频道",
                  )
                }
              />
            </div>

            <div className="flex flex-col gap-1.5">
              <div className="flex items-center justify-between">
                <label className="text-[12px] font-medium text-[var(--text-primary)]">
                  客户端 Manifest 更新源
                </label>
                <button
                  type="button"
                  onClick={() => {
                    setManifestUrl(DEFAULT_MANIFEST_URL);
                    setFallbackManifestUrl(DEFAULT_FALLBACK_MANIFEST_URL);
                  }}
                  className="text-[11px] text-[var(--accent)] hover:underline cursor-pointer"
                >
                  恢复默认源
                </button>
              </div>
              <input
                type="url"
                value={manifestUrl}
                onChange={(e) => setManifestUrl(e.target.value)}
                placeholder="主更新源 URL"
                className="h-[34px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[11.5px] font-mono text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
              />
              <input
                type="url"
                value={fallbackManifestUrl}
                onChange={(e) => setFallbackManifestUrl(e.target.value)}
                placeholder="备用更新源 URL"
                className="h-[34px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[11.5px] font-mono text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
              />
            </div>

            <div className="pt-2 border-t border-[var(--border)] flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-4 text-[12px]">
                <button
                  type="button"
                  onClick={() => void api.openUrl(TAKO_FEEDBACK_URL)}
                  className="inline-flex items-center gap-1.5 text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
                >
                  <ExternalLink className="h-3.5 w-3.5" />
                  <span>GitHub Issues</span>
                </button>
                <button
                  type="button"
                  onClick={() => void api.openUrl(TAKO_RELEASES_URL)}
                  className="inline-flex items-center gap-1.5 text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
                >
                  <ExternalLink className="h-3.5 w-3.5" />
                  <span>下载页 Releases</span>
                </button>
              </div>

              <button
                type="button"
                disabled={!advancedDirty || savingSettings}
                onClick={() =>
                  void onSavePatch(
                    {
                      baseUrl: baseUrl.trim(),
                      manifestUrl: manifestUrl.trim(),
                      fallbackManifestUrl: fallbackManifestUrl.trim(),
                    },
                    "高级连接配置已保存",
                  )
                }
                className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold cursor-pointer disabled:opacity-45"
              >
                {savingSettings ? "保存中..." : "保存高级配置"}
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
