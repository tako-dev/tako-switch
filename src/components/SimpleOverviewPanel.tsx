import { useEffect, useState } from "react";
import {
  ArrowUpCircle,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Download,
  ExternalLink,
  FileText,
  Gift,
  Globe2,
  HelpCircle,
  Languages,
  LayoutGrid,
  Loader2,
  Power,
  RefreshCw,
  RotateCw,
  Sparkles,
  X,
} from "lucide-react";
import {
  api,
  type AppId,
  type AppSnapshot,
  type AppUpdateStatus,
  type DashboardPayload,
  type EdgeOneSiteRecord,
  type GrowthSnapshot,
  type InstallProgressEvent,
} from "../lib/api";
import {
  buildInviteLink,
  copyTextWithFallback,
  formatUsd,
  hasUsageActivity,
} from "../lib/growth";
import { AppBrandIcon } from "./BrandIcons";
import {
  APP_DISPLAY_NAMES,
  formatVersion,
  installStageLabel,
} from "./UiPrimitives";

export type SimpleModelTier = "gemini" | "claude" | "gpt";

interface SelfUpdateSummary {
  status:
    | "idle"
    | "checking"
    | "latest"
    | "available"
    | "downloading"
    | "installing"
    | "error";
  version?: string;
  source?: string;
  percent?: number;
}

interface SimpleOverviewPanelProps {
  dashboard: DashboardPayload | null;
  loading: boolean;
  busyApp: AppId | null;
  cancellingApp?: AppId | null;
  needsRestart?: Partial<Record<AppId, boolean>>;
  updatesMap?: Partial<Record<AppId, AppUpdateStatus>>;
  installProgress?: Partial<Record<AppId, InstallProgressEvent>>;
  checkingUpdates?: boolean;
  selfUpdateSummary?: SelfUpdateSummary;
  togglingChineseUi: boolean;
  savingMcp: boolean;
  mcpEnabledCount: number;
  edgeOneSites: EdgeOneSiteRecord[];
  growthSummary: GrowthSnapshot | null;
  onLaunchModelClient: (tier: SimpleModelTier) => void;
  onLaunchApp: (id: AppId) => void;
  onCloseApp?: (id: AppId) => void;
  onRestartApp?: (id: AppId) => void;
  onInstallApp: (id: AppId) => void;
  onCancelInstall?: (id: AppId) => void;
  onCheckUpdates?: () => void;
  onInstallSelfUpdate?: () => void;
  onOpenChangelog?: () => void;
  onToggleSimpleMcp: () => void;
  onToggleMainChineseUi: () => void;
  onOpenWebPage: () => void;
  onOpenGrowth: (openPoster?: boolean) => void;
  onHideGrowthCard: () => void;
  onOpenModelSquare: () => void;
  onOAuthLogin: () => void;
  onNotify: (message: string) => void;
}

interface ClientGuideMeta {
  badge: string;
  badgeTone: "accent" | "neutral" | "muted" | "soft";
  desc: string;
  tier?: SimpleModelTier;
  rowTestId?: string;
  launchTestId?: string;
  shortcut?: string;
}

const CLIENT_GUIDE_META: Partial<Record<AppId, ClientGuideMeta>> = {
  antigravity: {
    badge: "首选 · Gemini 4",
    badgeTone: "accent",
    desc: "默认展示 Gemini 4 主力（4 Neon / 4 Hydrogen）+ Claude 5.5 双模型，日常 90% 场景首选",
    tier: "gemini",
    rowTestId: "simple-hero-gemini",
    launchTestId: "simple-launch-gemini",
    shortcut: "1",
  },
  claude: {
    badge: "难题进阶",
    badgeTone: "neutral",
    desc: "默认仅展示 Claude 主力（Sonnet 5.5 / Opus 5.5），预算充足或难题再考虑",
    tier: "claude",
    rowTestId: "simple-secondary-claude",
    launchTestId: "simple-launch-claude",
    shortcut: "2",
  },
  workbuddy: {
    badge: "三家全能 · 办公助手",
    badgeTone: "soft",
    desc: "默认内置 Gemini / Claude / GPT 三家主力模型，文档与办公协作一站切换",
    rowTestId: "simple-workbuddy-bar",
    launchTestId: "simple-launch-workbuddy",
  },
  codex: {
    badge: "仅科研考虑 · GPT",
    badgeTone: "muted",
    desc: "默认仅展示 GPT 主力（6.2 Sol / Astra），仅学术科研考虑，非科研不推荐",
    tier: "gpt",
    rowTestId: "simple-tertiary-gpt",
    launchTestId: "simple-launch-gpt",
    shortcut: "3",
  },
  "dsh-tako": {
    badge: "独立客户端",
    badgeTone: "muted",
    desc: "其他可选桌面客户端",
  },
};

const MODEL_GUIDE_ITEMS: {
  id: SimpleModelTier;
  appId: AppId;
  title: string;
  modelsHint: string;
  desc: string;
  price: string;
  recommended?: boolean;
}[] = [
  {
    id: "gemini",
    appId: "antigravity",
    title: "首选 · Google Antigravity（Gemini 4 + Claude 5.5）",
    modelsHint: "默认模型：Gemini 4 Neon · 4 Hydrogen · Claude Sonnet 5.5 · Opus 5.5 · 3.1 Flash Image",
    desc: "日常办公、读 PDF 长文档、看图与常规编程，响应快且成本最低，90% 场景直接用它。",
    price: "约 ¥0.02 / 次",
    recommended: true,
  },
  {
    id: "claude",
    appId: "claude",
    title: "难题进阶 · Claude",
    modelsHint: "默认模型：Claude Sonnet 5.5 · Opus 5.5 · Fable 5.2",
    desc: "预算充足，或遇到大型重构、疑难 Bug、高要求长文精修时再考虑。",
    price: "约 ¥0.08 / 次",
  },
  {
    id: "gpt",
    appId: "codex",
    title: "仅科研考虑 · Codex（GPT）",
    modelsHint: "默认模型：GPT 6.2 Sol · GPT 6.2 Astra",
    desc: "硬核数学推导、理论验证与论文复现等特定科研场景；其余日常与开发场景不推荐。",
    price: "约 ¥0.10 / 次",
  },
];

function badgeClassByTone(tone: ClientGuideMeta["badgeTone"]): string {
  switch (tone) {
    case "accent":
      return "border border-[var(--accent-border)] bg-[var(--accent-soft)] text-[var(--accent)] font-semibold";
    case "neutral":
      return "border border-[var(--border)] bg-[var(--bg-subtle)] text-[var(--text-secondary)] font-medium";
    case "soft":
      return "border border-[var(--success-border)] bg-[var(--success-soft)] text-[var(--success)] font-medium";
    default:
      return "border border-[var(--border)] bg-[var(--bg-subtle)]/70 text-[var(--text-muted)] font-medium";
  }
}

export function SimpleOverviewPanel({
  dashboard,
  loading,
  busyApp,
  cancellingApp = null,
  needsRestart = {},
  updatesMap = {},
  installProgress = {},
  checkingUpdates = false,
  selfUpdateSummary,
  togglingChineseUi,
  savingMcp,
  mcpEnabledCount,
  edgeOneSites,
  growthSummary,
  onLaunchModelClient,
  onLaunchApp,
  onCloseApp,
  onRestartApp,
  onInstallApp,
  onCancelInstall,
  onCheckUpdates,
  onInstallSelfUpdate,
  onOpenChangelog,
  onToggleSimpleMcp,
  onToggleMainChineseUi,
  onOpenWebPage,
  onOpenGrowth,
  onHideGrowthCard,
  onOpenModelSquare,
  onOAuthLogin,
  onNotify,
}: SimpleOverviewPanelProps) {
  const [showGuide, setShowGuide] = useState(false);
  const [showMoreApps, setShowMoreApps] = useState(false);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && showGuide) {
        setShowGuide(false);
        return;
      }
      if (showGuide || !(e.metaKey || e.ctrlKey)) return;
      if (e.key === "1") {
        e.preventDefault();
        onLaunchModelClient("gemini");
      } else if (e.key === "2") {
        e.preventDefault();
        onLaunchModelClient("claude");
      } else if (e.key === "3") {
        e.preventDefault();
        onLaunchModelClient("gpt");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [showGuide, onLaunchModelClient]);

  const isMacPlatform =
    typeof navigator !== "undefined" &&
    /mac/i.test(navigator.platform || navigator.userAgent);
  const shortcutPrefix = isMacPlatform ? "⌘" : "Ctrl+";

  const allApps = dashboard?.apps ?? [];
  const appsById = new Map<AppId, AppSnapshot>(allApps.map((a) => [a.id, a]));
  const loggedIn = Boolean(dashboard?.account.loggedIn);
  const chineseEnabled = Boolean(dashboard?.state.preferChineseUi);
  const superMcpOn = mcpEnabledCount > 0;
  const siteCount = Array.isArray(edgeOneSites) ? edgeOneSites.length : 0;

  // Primary client order in Simple Mode:
  // Antigravity (primary) -> Claude -> WorkBuddy (only when installed) -> Codex (research-only)
  // DSH Tako is never promoted in the main Simple Mode list (always folded into "更多客户端").
  const wbApp = appsById.get("workbuddy");
  const primaryApps: AppSnapshot[] = [
    appsById.get("antigravity"),
    appsById.get("claude"),
    wbApp?.install.installed ? wbApp : undefined,
    appsById.get("codex"),
  ].filter((a): a is AppSnapshot => Boolean(a));

  const primaryIdSet = new Set(primaryApps.map((a) => a.id));
  const moreApps = allApps.filter((a) => !primaryIdSet.has(a.id));
  const moreAppsUpdatableCount = moreApps.filter(
    (a) => a.install.installed && Boolean(updatesMap[a.id]?.hasUpdate),
  ).length;

  // Update states (app self-update + per-client updates)
  const selfUpdateActive = Boolean(
    selfUpdateSummary &&
      (selfUpdateSummary.status === "available" ||
        selfUpdateSummary.status === "downloading" ||
        selfUpdateSummary.status === "installing"),
  );
  const updatableAppsCount = allApps.filter(
    (a) => a.install.installed && Boolean(updatesMap[a.id]?.hasUpdate),
  ).length;
  const totalUpdateCount =
    updatableAppsCount + (selfUpdateSummary?.status === "available" ? 1 : 0);

  const usage = growthSummary?.usage ?? null;
  const referral = growthSummary?.referral ?? null;
  const canPoster = Boolean(usage && referral && hasUsageActivity(usage));

  const handleCopyInvite = async () => {
    if (!referral?.code) {
      onOpenGrowth(false);
      return;
    }
    const link = buildInviteLink(
      dashboard?.state.baseUrl ?? "https://tako.cc",
      referral.code,
    );
    const ok = await copyTextWithFallback(link);
    if (ok) {
      void api.trackGrowthShare("copy_link");
      onNotify("邀请链接已复制，发给好友即可享双倍返利");
    } else {
      onOpenGrowth(false);
    }
  };

  const renderClientRow = (app: AppSnapshot) => {
    const meta = CLIENT_GUIDE_META[app.id] ?? {
      badge: "客户端",
      badgeTone: "neutral" as const,
      desc: "点击打开并自动完成 Tako 接入配置",
    };
    const isPrimary = app.id === "antigravity";
    const isMuted = app.id === "codex";
    const isBusy = busyApp === app.id;
    const restartRequired = Boolean(needsRestart[app.id]);
    const update = updatesMap[app.id];
    const progress = installProgress[app.id];
    const hasUpdate = Boolean(app.install.installed && update?.hasUpdate);
    const displayName = APP_DISPLAY_NAMES[app.id] ?? app.name;

    const handleLaunchClick = () => {
      if (meta.tier) {
        onLaunchModelClient(meta.tier);
      } else {
        onLaunchApp(app.id);
      }
    };

    const actionLabel = isBusy
      ? progress
        ? "安装中"
        : app.running
          ? "关闭中"
          : "打开中"
      : !loggedIn
        ? "登录并打开"
        : !app.install.installed
          ? "安装"
          : "打开";

    return (
      <div
        key={app.id}
        data-testid={meta.rowTestId ?? `simple-client-row-${app.id}`}
        className={`group tako-card-surface tako-card-lift border ${
          isPrimary
            ? "border-[var(--accent-border)] shadow-[var(--shadow-card)]"
            : "border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] shadow-[var(--shadow-card)]"
        }`}
        style={isPrimary ? { background: "var(--hero-grad)" } : undefined}
      >
        <div className="tako-client-row flex items-center justify-between gap-3">
          {/* Left: Icon + Title + Recommendation Badge + Plain Description */}
          <div className="flex items-center gap-3 min-w-0 flex-1">
            <div className="shrink-0 transition-transform duration-200 group-hover:scale-[1.06]">
              <AppBrandIcon
                appId={app.id}
                className="tako-brand-size rounded-[8px]"
              />
            </div>

            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-1.5 min-w-0 flex-wrap">
                <span
                  className={`text-[13.5px] font-semibold tracking-[-0.01em] truncate ${
                    isMuted
                      ? "text-[var(--text-secondary)]"
                      : "text-[var(--text-primary)]"
                  }`}
                >
                  {displayName}
                </span>

                <span
                  className={`text-[10.5px] leading-none px-1.5 py-[3px] rounded-full shrink-0 whitespace-nowrap ${badgeClassByTone(
                    meta.badgeTone,
                  )}`}
                >
                  {meta.badge}
                </span>

                {app.install.installed && app.install.version && (
                  <span className="text-[11px] text-[var(--text-muted)] tabular-nums shrink-0">
                    {formatVersion(app.install.version)}
                  </span>
                )}

                {app.running ? (
                  <span className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--success)] shrink-0 whitespace-nowrap">
                    <span className="tako-live-dot" />
                    <span>运行中</span>
                  </span>
                ) : !app.install.installed ? (
                  <span className="text-[11px] text-[var(--text-muted)] shrink-0 whitespace-nowrap">
                    未安装
                  </span>
                ) : null}
              </div>

              <p
                className={`text-[11.5px] truncate mt-0.5 ${
                  isMuted
                    ? "text-[var(--text-muted)]"
                    : "text-[var(--text-secondary)]"
                }`}
              >
                {meta.desc}
              </p>
            </div>
          </div>

          {/* Right: Optional Update Button + Direct Open / Close / Restart / Install Button */}
          <div className="flex items-center gap-1.5 shrink-0">
            {hasUpdate && !progress && (
              <button
                type="button"
                data-testid={`simple-upgrade-${app.id}`}
                disabled={isBusy}
                onClick={() => onInstallApp(app.id)}
                title={`升级 ${displayName}${
                  update?.remoteVersion ? ` 至 ${formatVersion(update.remoteVersion)}` : ""
                }`}
                className="tako-ctrl-h px-2.5 rounded-[9px] bg-[var(--accent-soft)] hover:bg-[var(--accent-border)] text-[var(--accent)] border border-[var(--accent-border)] text-[12px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap"
              >
                <ArrowUpCircle className="h-3.5 w-3.5 shrink-0" />
                <span>更新</span>
              </button>
            )}

            {app.install.installed && restartRequired && onRestartApp ? (
              <button
                type="button"
                data-testid={`simple-restart-${app.id}`}
                disabled={isBusy}
                onClick={() => onRestartApp(app.id)}
                title={`重启 ${displayName} 使最新配置生效`}
                className="tako-ctrl-h min-w-[82px] px-3 rounded-[9px] text-[12px] font-medium inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap"
                style={{
                  backgroundColor: "var(--warning-soft)",
                  color: "var(--warning)",
                }}
              >
                <RotateCw className={`h-3.5 w-3.5 shrink-0 ${isBusy ? "animate-spin" : ""}`} />
                <span>重启生效</span>
              </button>
            ) : app.install.installed && app.running && onCloseApp ? (
              <button
                type="button"
                data-testid={`simple-close-${app.id}`}
                disabled={isBusy}
                onClick={() => onCloseApp(app.id)}
                title={`关闭 ${displayName}`}
                className="tako-ctrl-h min-w-[82px] px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[var(--text-primary)] text-[12px] font-medium inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap"
              >
                {isBusy ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin shrink-0" />
                ) : (
                  <Power className="h-3.5 w-3.5 text-[var(--text-secondary)] shrink-0" />
                )}
                <span>{isBusy ? "关闭中" : "关闭"}</span>
              </button>
            ) : (
              <button
                type="button"
                data-testid={meta.launchTestId ?? `simple-launch-${app.id}`}
                disabled={isBusy}
                onClick={handleLaunchClick}
                title={
                  meta.shortcut
                    ? `${actionLabel} ${displayName}（快捷键 ${shortcutPrefix}${meta.shortcut}）`
                    : `${actionLabel} ${displayName}`
                }
                className={`tako-ctrl-h min-w-[82px] px-3 rounded-[9px] text-[12px] font-medium inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap ${
                  isPrimary
                    ? "bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white shadow-[0_1px_2px_rgba(81,71,229,0.22)]"
                    : !app.install.installed && loggedIn
                      ? "border border-[var(--accent-border)] bg-[var(--accent-soft)]/70 hover:bg-[var(--accent-soft)] text-[var(--accent)]"
                      : "border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[var(--text-primary)]"
                }`}
              >
                {isBusy ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin shrink-0" />
                ) : !app.install.installed && loggedIn ? (
                  <Download className="h-3.5 w-3.5 shrink-0" />
                ) : (
                  <ExternalLink className="h-3.5 w-3.5 shrink-0" />
                )}
                <span>{actionLabel}</span>
              </button>
            )}
          </div>
        </div>

        {/* Inline Download / Install Progress */}
        {progress && (
          <div className="px-[var(--density-card-px)] pb-2.5 pt-0.5 flex flex-col gap-1.5">
            <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--text-secondary)]">
              <span className="truncate">
                {installStageLabel(progress.stage)} · {progress.message}
              </span>
              <div className="flex items-center gap-2 shrink-0">
                <span className="tabular-nums font-medium">
                  {Math.round(progress.percent)}%
                </span>
                {onCancelInstall &&
                  progress.stage !== "done" &&
                  progress.stage !== "error" && (
                    <button
                      type="button"
                      disabled={cancellingApp === app.id}
                      onClick={() => onCancelInstall(app.id)}
                      className="text-[11px] text-[var(--danger)] hover:underline cursor-pointer disabled:opacity-50"
                    >
                      {cancellingApp === app.id ? "取消中..." : "取消"}
                    </button>
                  )}
              </div>
            </div>
            <div className="h-1.5 rounded-full bg-[var(--bg-subtle)] overflow-hidden">
              <div
                className="h-full rounded-full bg-[var(--accent)] transition-all duration-200"
                style={{
                  width: `${Math.max(4, Math.min(100, progress.percent))}%`,
                }}
              />
            </div>
          </div>
        )}
      </div>
    );
  };

  if (loading && !dashboard) {
    return (
      <div
        data-testid="simple-overview-panel"
        className="tako-page-overview flex flex-col"
      >
        <div className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] p-6 text-center text-[13px] text-[var(--text-secondary)]">
          正在读取本机客户端与配置...
        </div>
      </div>
    );
  }

  return (
    <div
      data-testid="simple-overview-panel"
      className="tako-page-overview flex flex-col"
    >
      {/* 1. Compact Header Bar (Visual parity with Developer Mode) */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2 min-w-0">
          <h1 className="text-[14px] font-semibold tracking-[-0.01em] text-[var(--text-primary)] whitespace-nowrap">
            AI 客户端
          </h1>
          <button
            type="button"
            data-testid="simple-open-guide"
            onClick={() => setShowGuide(true)}
            className="h-6 px-2 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer whitespace-nowrap shrink-0"
          >
            <HelpCircle className="h-3 w-3 text-[var(--accent)] shrink-0" />
            <span>怎么选模型？</span>
          </button>
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          <button
            type="button"
            data-testid="simple-open-model-square"
            onClick={onOpenModelSquare}
            className="h-7 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer whitespace-nowrap shrink-0"
          >
            <LayoutGrid className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
            <span>模型广场</span>
          </button>

          {onCheckUpdates && (
            <button
              type="button"
              data-testid="simple-check-updates-btn"
              disabled={checkingUpdates}
              onClick={onCheckUpdates}
              title={
                totalUpdateCount > 0
                  ? `检测到 ${totalUpdateCount} 项可用更新，点击重新检查`
                  : "检查 Tako Switch 与客户端新版本"
              }
              className={`h-7 px-2.5 rounded-[8px] border text-[11.5px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-60 whitespace-nowrap shrink-0 ${
                totalUpdateCount > 0
                  ? "border-[var(--accent-border)] bg-[var(--accent-soft)] text-[var(--accent)] hover:bg-[var(--accent-border)]/70"
                  : "border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]"
              }`}
            >
              <RefreshCw
                className={`h-3 w-3 shrink-0 ${checkingUpdates ? "animate-spin" : ""}`}
              />
              <span>
                {checkingUpdates
                  ? "检查中..."
                  : totalUpdateCount > 0
                    ? `${totalUpdateCount} 项更新`
                    : "检查更新"}
              </span>
            </button>
          )}
        </div>
      </div>

      {/* Guest Hint Banner */}
      {!loggedIn && (
        <div className="rounded-[11px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/70 px-3.5 py-2 flex items-center justify-between gap-3">
          <p className="text-[12px] text-[var(--text-primary)] truncate">
            登录 Tako 账号后，点击下方任意「打开」即可自动完成接入，按量计费、不绑月度订阅。
          </p>
          <button
            type="button"
            onClick={onOAuthLogin}
            className="h-7 px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium transition cursor-pointer shrink-0 whitespace-nowrap"
          >
            立即登录
          </button>
        </div>
      )}

      {/* Tako Switch Self-Update Banner */}
      {selfUpdateActive && selfUpdateSummary && (
        <div
          data-testid="simple-self-update-banner"
          className="rounded-[11px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/80 px-3.5 py-2 flex flex-wrap items-center justify-between gap-2"
        >
          <div className="flex items-center gap-2 min-w-0 flex-1">
            <ArrowUpCircle className="h-4 w-4 text-[var(--accent)] shrink-0" />
            <div className="min-w-0 flex-1">
              <div className="text-[12px] font-semibold text-[var(--text-primary)] truncate">
                Tako Switch 新版本{" "}
                {selfUpdateSummary.version
                  ? formatVersion(selfUpdateSummary.version)
                  : "可用"}
              </div>
              {selfUpdateSummary.status === "downloading" ? (
                <div className="text-[11px] text-[var(--text-secondary)] tabular-nums">
                  正在下载更新包{" "}
                  {selfUpdateSummary.percent !== undefined
                    ? `${Math.round(selfUpdateSummary.percent)}%`
                    : "..."}
                </div>
              ) : selfUpdateSummary.status === "installing" ? (
                <div className="text-[11px] text-[var(--text-secondary)]">
                  正在安装并准备重启应用...
                </div>
              ) : (
                <div className="text-[11px] text-[var(--text-secondary)] truncate">
                  包含最新体验优化与稳定性修复，建议及时升级。
                </div>
              )}
            </div>
          </div>

          <div className="flex items-center gap-1.5 shrink-0">
            {onOpenChangelog && (
              <button
                type="button"
                onClick={onOpenChangelog}
                className="h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer whitespace-nowrap"
              >
                <FileText className="h-3 w-3" />
                <span>更新日志</span>
              </button>
            )}
            {onInstallSelfUpdate && selfUpdateSummary.status === "available" && (
              <button
                type="button"
                data-testid="simple-install-self-update"
                onClick={onInstallSelfUpdate}
                className="h-7 px-3 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium transition cursor-pointer whitespace-nowrap"
              >
                立即更新
              </button>
            )}
          </div>
        </div>
      )}

      {/* 2. Unified Client List (Same crisp row grammar across all clients) */}
      <section className="flex flex-col tako-list-stack tako-stagger-list">
        {primaryApps.map((app) => renderClientRow(app))}

        {/* Extra / non-featured clients neatly collapsed */}
        {moreApps.length > 0 && (
          <div className="flex flex-col tako-list-stack">
            <div className="flex items-center justify-between px-1">
              <button
                type="button"
                data-testid="simple-toggle-more-apps"
                onClick={() => setShowMoreApps((prev) => !prev)}
                className="text-[11.5px] font-medium text-[var(--text-muted)] hover:text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer"
              >
                <span>
                  {showMoreApps
                    ? "收起更多客户端"
                    : `展开更多客户端（${moreApps.length}）`}
                </span>
                {!showMoreApps && moreAppsUpdatableCount > 0 && (
                  <span className="px-1.5 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] text-[10px] font-semibold leading-none">
                    {moreAppsUpdatableCount} 可更新
                  </span>
                )}
                {showMoreApps ? (
                  <ChevronUp className="h-3.5 w-3.5" />
                ) : (
                  <ChevronDown className="h-3.5 w-3.5" />
                )}
              </button>
            </div>

            {showMoreApps && (
              <div className="flex flex-col tako-list-stack tako-stagger-list">
                {moreApps.map((app) => renderClientRow(app))}
              </div>
            )}
          </div>
        )}
      </section>

      {/* 3. Unified Daily Capabilities Grid (3 equal cards matching native style) */}
      <section className="grid grid-cols-1 min-[640px]:grid-cols-3 gap-[var(--density-section-gap)] min-w-0 tako-stagger-list">
        {/* Capability 1: Super MCP (Image / Video / Search) */}
        <article className="tako-card-surface tako-card-lift border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-1.5 min-w-0">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 min-w-0">
              <span className="h-7 w-7 rounded-[8px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
                <Sparkles className="h-3.5 w-3.5" strokeWidth={1.9} />
              </span>
              <h2 className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
                画图与联网
              </h2>
            </div>

            <button
              type="button"
              role="switch"
              aria-label="画图与联网开关"
              aria-checked={superMcpOn}
              disabled={savingMcp}
              onClick={onToggleSimpleMcp}
              className={`relative w-8 h-[18px] rounded-full transition-colors cursor-pointer disabled:opacity-50 shrink-0 ${
                superMcpOn ? "bg-[var(--accent)]" : "bg-[var(--border-strong)]"
              }`}
            >
              <span
                className={`absolute top-[2px] left-[2px] h-[14px] w-[14px] rounded-full bg-white shadow-xs transition-transform ${
                  superMcpOn ? "translate-x-[14px]" : "translate-x-0"
                }`}
              />
            </button>
          </div>

          <p className="text-[11.5px] text-[var(--text-secondary)] truncate">
            对话里直接画图、做视频、搜网页
          </p>
        </article>

        {/* Capability 2: Chinese UI */}
        <article className="tako-card-surface tako-card-lift border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-1.5 min-w-0">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 min-w-0">
              <span className="h-7 w-7 rounded-[8px] bg-[var(--system-soft)] text-[var(--system)] inline-flex items-center justify-center shrink-0">
                <Languages className="h-3.5 w-3.5" strokeWidth={1.9} />
              </span>
              <h2 className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
                中文界面
              </h2>
            </div>

            <button
              type="button"
              role="switch"
              aria-label="中文界面开关"
              aria-checked={chineseEnabled}
              disabled={togglingChineseUi}
              onClick={onToggleMainChineseUi}
              className={`relative w-8 h-[18px] rounded-full transition-colors cursor-pointer disabled:opacity-50 shrink-0 ${
                chineseEnabled
                  ? "bg-[var(--accent)]"
                  : "bg-[var(--border-strong)]"
              }`}
            >
              <span
                className={`absolute top-[2px] left-[2px] h-[14px] w-[14px] rounded-full bg-white shadow-xs transition-transform ${
                  chineseEnabled ? "translate-x-[14px]" : "translate-x-0"
                }`}
              />
            </button>
          </div>

          <p className="text-[11.5px] text-[var(--text-secondary)] truncate">
            自动汉化客户端菜单与系统提示
          </p>
        </article>

        {/* Capability 3: Website Hosting */}
        <button
          type="button"
          onClick={onOpenWebPage}
          className="text-left tako-card-surface tako-card-lift tako-btn-press border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-1.5 min-w-0 cursor-pointer group"
        >
          <div className="flex items-center justify-between gap-2 w-full">
            <div className="flex items-center gap-2 min-w-0">
              <span className="h-7 w-7 rounded-[8px] bg-[var(--success-soft)] text-[var(--success)] inline-flex items-center justify-center shrink-0">
                <Globe2 className="h-3.5 w-3.5" strokeWidth={1.9} />
              </span>
              <h2 className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
                网页托管
              </h2>
            </div>

            <span className="text-[11.5px] font-medium text-[var(--text-muted)] group-hover:text-[var(--accent)] inline-flex items-center gap-0.5 shrink-0 transition-colors">
              <span>{siteCount > 0 ? `${siteCount} 站点` : "打开"}</span>
              <ChevronRight className="h-3.5 w-3.5 transition-transform duration-150 group-hover:translate-x-0.5" />
            </span>
          </div>

          <p className="text-[11.5px] text-[var(--text-secondary)] truncate w-full">
            一键把网页作品发布成在线链接
          </p>
        </button>
      </section>

      {/* 4. Subtle Growth / Referral Strip */}
      {loggedIn && growthSummary && !dashboard?.state.hideGrowthCard && (
        <div
          data-testid="simple-growth-strip"
          className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] px-3.5 py-2 flex items-center justify-between gap-3"
        >
          <div className="flex items-center gap-2 min-w-0 text-[12px] text-[var(--text-secondary)]">
            <Gift className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
            <span className="truncate tabular-nums">
              今日{" "}
              <strong className="font-semibold text-[var(--text-primary)]">
                {usage ? formatUsd(usage.todayConsumeUsd) : "$0.00"}
              </strong>
              {referral && (
                <>
                  <span className="mx-1.5 text-[var(--border-strong)]">·</span>
                  已邀{" "}
                  <strong className="font-semibold text-[var(--text-primary)]">
                    {referral.stats.inviteeTotal} 人
                  </strong>{" "}
                  <span className="text-[var(--success)] font-semibold">
                    +{formatUsd(referral.stats.currentMonthRebateUsd)}
                  </span>
                </>
              )}
            </span>
          </div>
          <div className="flex items-center gap-2.5 shrink-0">
            <button
              type="button"
              onClick={() => void handleCopyInvite()}
              className="text-[12px] font-semibold text-[var(--accent)] hover:underline underline-offset-3 cursor-pointer whitespace-nowrap"
            >
              邀请好友
            </button>
            <button
              type="button"
              onClick={() => onOpenGrowth(canPoster)}
              className="text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer whitespace-nowrap"
            >
              {canPoster ? "海报" : "详情"}
            </button>
            <button
              type="button"
              onClick={onHideGrowthCard}
              title="暂时收起"
              aria-label="暂时收起邀请条"
              className="h-5 w-5 rounded text-[var(--text-muted)] hover:text-[var(--text-primary)] inline-flex items-center justify-center cursor-pointer"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      )}

      {/* 5. Model Selection Guide Modal */}
      {showGuide && (
        <div
          className="fixed inset-0 z-50 modal-backdrop backdrop-blur-[3px] flex items-center justify-center p-4"
          onClick={() => setShowGuide(false)}
        >
          <div
            className="w-full max-w-[460px] rounded-[16px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="px-5 py-4 border-b border-[var(--border)] flex items-center justify-between gap-3">
              <div>
                <h2 className="text-[15px] font-semibold text-[var(--text-primary)]">
                  怎么选 · 费用说明
                </h2>
                <p className="text-[12px] text-[var(--text-secondary)] mt-0.5">
                  按需选用，点「打开」自动完成配置
                </p>
              </div>
              <button
                type="button"
                onClick={() => setShowGuide(false)}
                aria-label="关闭"
                className="h-7 w-7 rounded-[7px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center justify-center cursor-pointer"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="p-4 flex flex-col gap-2.5">
              {MODEL_GUIDE_ITEMS.map((item) => (
                <div
                  key={item.id}
                  className={`rounded-[11px] border px-3.5 py-3 flex items-start gap-3 ${
                    item.recommended
                      ? "border-[var(--accent-border)] bg-[var(--accent-soft)]/55"
                      : "border-[var(--border)] bg-[var(--bg-subtle)]/55"
                  }`}
                >
                  <AppBrandIcon
                    appId={item.appId}
                    className="h-[30px] w-[30px] rounded-[7px] mt-0.5"
                  />
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[13px] font-semibold text-[var(--text-primary)]">
                        {item.title}
                      </span>
                      <span className="text-[11px] font-mono text-[var(--text-muted)] tabular-nums shrink-0">
                        {item.price}
                      </span>
                    </div>
                    <div className="mt-0.5 text-[11px] font-medium text-[var(--accent)]">
                      {item.modelsHint}
                    </div>
                    <p className="mt-0.5 text-[12px] leading-[18px] text-[var(--text-secondary)]">
                      {item.desc}
                    </p>
                  </div>
                </div>
              ))}

              <div className="pt-1 flex items-center justify-between gap-3 text-[11.5px] text-[var(--text-muted)]">
                <span>以上费用为单次常规对话参考估算，实际按量计费。</span>
                <button
                  type="button"
                  onClick={() => {
                    setShowGuide(false);
                    onOpenModelSquare();
                  }}
                  className="text-[var(--accent)] font-medium hover:underline cursor-pointer shrink-0"
                >
                  看全部模型 →
                </button>
              </div>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
