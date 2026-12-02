import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import {
  ArrowUpCircle,
  ChevronDown,
  ChevronRight,
  Download,
  ExternalLink,
  FileText,
  Gift,
  Info,
  LayoutGrid,
  Loader2,
  Power,
  RefreshCw,
  RotateCw,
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
  normalizeOrigin,
} from "../lib/growth";
import { AppBrandIcon } from "./BrandIcons";
import type { McpToolKey } from "./McpInlineTheater";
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
  togglingChineseUi?: boolean;
  savingMcp?: boolean;
  mcpEnabledCount?: number;
  edgeOneSites?: EdgeOneSiteRecord[];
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
  onToggleSimpleMcp?: () => void;
  onOpenMcpDetail?: (tab?: McpToolKey) => void;
  onToggleMainChineseUi?: () => void;
  onOpenWebPage?: () => void;
  onOpenGrowth: (openPoster?: boolean) => void;
  onHideGrowthCard: () => void;
  onOpenModelSquare: () => void;
  onOpenParetoBoard?: () => void;
  onOAuthLogin: () => void;
  onNotify: (message: string) => void;
}

interface SimpleClientCardMeta {
  appId: AppId;
  badge?: { text: string; tone: "accent" | "muted" };
  subtitle: string;
  modelChips: string[];
  tier?: SimpleModelTier;
  cardTestId: string;
  launchTestId: string;
  shortcut?: string;
  isPrimary?: boolean;
}

const ANTIGRAVITY_CARD: SimpleClientCardMeta = {
  appId: "antigravity",
  badge: { text: "主力推荐", tone: "accent" },
  subtitle: "日常对话、长文档与编程主力",
  modelChips: ["默认 Gemini 4 Neon", "Claude 5.5"],
  tier: "gemini",
  cardTestId: "simple-hero-gemini",
  launchTestId: "simple-launch-gemini",
  shortcut: "1",
  isPrimary: true,
};

const WORKBUDDY_CARD: SimpleClientCardMeta = {
  appId: "workbuddy",
  badge: { text: "全能办公", tone: "muted" },
  subtitle: "三家顶尖模型一站切换",
  modelChips: ["默认 Gemini 4 Neon", "Claude 5.5", "GPT 6.2"],
  cardTestId: "simple-workbuddy-bar",
  launchTestId: "simple-launch-workbuddy",
};

const DEEPSEEK_CARD: SimpleClientCardMeta = {
  appId: "dsh-tako",
  badge: { text: "原生客户端", tone: "muted" },
  subtitle: "原 DSH Tako · 原生多模型对话工作台",
  modelChips: ["DeepSeek / 全量模型", "内置联网"],
  cardTestId: "simple-client-card-dsh-tako",
  launchTestId: "simple-launch-dsh-tako",
};

const CLAUDE_CARD: SimpleClientCardMeta = {
  appId: "claude",
  subtitle: "Anthropic 原生桌面端",
  modelChips: ["默认 Claude Opus 5.5", "Sonnet 5.5"],
  tier: "claude",
  cardTestId: "simple-secondary-claude",
  launchTestId: "simple-launch-claude",
  shortcut: "2",
};

const CODEX_CARD: SimpleClientCardMeta = {
  appId: "codex",
  badge: { text: "仅科研", tone: "muted" },
  subtitle: "硬核推理与论文复现",
  modelChips: ["默认 GPT 6.2 Sol", "GPT 6 / 5.6"],
  tier: "gpt",
  cardTestId: "simple-tertiary-gpt",
  launchTestId: "simple-launch-gpt",
  shortcut: "3",
};

const EXTRA_APP_SUBTITLES: Partial<Record<AppId, string>> = {
  "dsh-tako": "原 DSH Tako · 原生多模型对话客户端",
};

const MODEL_GUIDE_ITEMS: {
  id: SimpleModelTier | "workbuddy" | "deepseek";
  appId: AppId;
  title: string;
  models: string[];
  desc: string;
  price: string;
  recommended?: boolean;
}[] = [
  {
    id: "gemini",
    appId: "antigravity",
    title: "主力首选 · Google Antigravity",
    models: [
      "Gemini 4 Neon（默认）",
      "4 Hydrogen",
      "4 Carbon",
      "Claude Opus 5.5",
      "Sonnet 5.5",
      "3.1 Flash Image",
    ],
    desc: "已同时内置 Gemini 4 全系与 Claude 5.5 主力模型；日常办公、读 PDF 长文档、看图与常规编程直接用它就够了。",
    price: "约 ¥0.02 / 次",
    recommended: true,
  },
  {
    id: "workbuddy",
    appId: "workbuddy",
    title: "三家全能 · WorkBuddy",
    models: [
      "Gemini 4 Neon（默认）",
      "Claude Opus 5.5",
      "Sonnet 5.5",
      "GPT 6.2 Sol",
    ],
    desc: "同一工作台无缝切换 Gemini / Claude / GPT 主力模型，适合文档处理、多任务办公与对比模型效果。",
    price: "按所选模型计费",
  },
  {
    id: "deepseek",
    appId: "dsh-tako",
    title: "轻量原生 · DeepSeek（原 DSH Tako）",
    models: ["DeepSeek V4.1", "全量 Tako 模型", "内置联网"],
    desc: "原生集成 Tako 账号与多模型对话能力，无需本地代理网关，安装后自动同步账号即可使用。",
    price: "按所选模型计费",
  },
  {
    id: "claude",
    appId: "claude",
    title: "独立桌面端 · Claude Desktop",
    models: ["Claude Opus 5.5（默认）", "Sonnet 5.5", "Fable 5.2"],
    desc: "Antigravity 已可直接调用 Claude 5.5；仅在习惯 Anthropic 原生桌面端或独立工作流时按需开启。",
    price: "约 ¥0.08 / 次",
  },
  {
    id: "gpt",
    appId: "codex",
    title: "仅科研考虑 · Codex（GPT）",
    models: ["GPT 6.2 Sol（默认）", "GPT 6.2 Astra", "GPT 6 / 5.6 全系"],
    desc: "硬核数学推导、理论验证与论文复现等特定科研场景；其余日常与开发场景不推荐。",
    price: "约 ¥0.10 / 次",
  },
];

function RunningStatusDot() {
  return (
    <span className="relative inline-flex h-1.5 w-1.5 shrink-0">
      <span
        aria-hidden="true"
        className="tako-status-ping-once absolute inset-0 rounded-full bg-[var(--success)]"
      />
      <span className="relative inline-flex h-1.5 w-1.5 rounded-full bg-[var(--success)]" />
    </span>
  );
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
  onOpenGrowth,
  onHideGrowthCard,
  onOpenModelSquare,
  onOpenParetoBoard,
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
  const wbInstalled = Boolean(appsById.get("workbuddy")?.install.installed);

  const activeCoreCards: SimpleClientCardMeta[] = [
    ANTIGRAVITY_CARD,
    wbInstalled ? WORKBUDDY_CARD : DEEPSEEK_CARD,
    CLAUDE_CARD,
    CODEX_CARD,
  ];
  const coreIds = new Set<AppId>(activeCoreCards.map((c) => c.appId));
  const coreEntries = activeCoreCards.map((meta) => ({
    meta,
    app: appsById.get(meta.appId),
  })).filter((entry): entry is { meta: SimpleClientCardMeta; app: AppSnapshot } =>
    Boolean(entry.app),
  );
  const moreApps = allApps.filter(
    (a) => !coreIds.has(a.id) && (a.id !== "workbuddy" || wbInstalled),
  );
  const visibleGuideItems = MODEL_GUIDE_ITEMS.filter((item) =>
    wbInstalled ? item.id !== "deepseek" : item.id !== "workbuddy",
  );
  const moreAppsUpdatableCount = moreApps.filter(
    (a) => a.install.installed && Boolean(updatesMap[a.id]?.hasUpdate),
  ).length;
  const moreAppsRunningCount = moreApps.filter((a) => a.running).length;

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
  const growthUnsupported = Boolean(
    growthSummary?.supported === false ||
      (growthSummary === null && dashboard?.account.growthSupported === false),
  );
  const canPoster = Boolean(
    !growthUnsupported && usage && referral && hasUsageActivity(usage),
  );
  const showGrowthStrip = Boolean(
    loggedIn &&
      (growthSummary || growthUnsupported) &&
      !dashboard?.state.hideGrowthCard,
  );
  const takoOrigin = normalizeOrigin(
    dashboard?.account.baseUrl ?? dashboard?.state.baseUrl,
  );

  const handleCopyInvite = async () => {
    if (growthUnsupported) {
      void api.openUrl(`${takoOrigin}/referral-program`);
      return;
    }
    if (!referral?.code) {
      onOpenGrowth(false);
      return;
    }
    const link = buildInviteLink(
      dashboard?.account.baseUrl ?? dashboard?.state.baseUrl,
      referral.code,
      "copy",
      referral.signUpPath,
    );
    const ok = await copyTextWithFallback(link);
    if (ok) {
      void api.trackGrowthShare("copy_link");
      onNotify("邀请链接已复制，发给好友即可享双倍返利");
    } else {
      onOpenGrowth(false);
    }
  };

  const renderProgressInline = (app: AppSnapshot) => {
    const progress = installProgress[app.id];
    if (!progress) return null;
    return (
      <div className="mt-2.5 flex flex-col gap-1.5">
        <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--simple-ink-2)]">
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
        <div className="h-1 rounded-full bg-[var(--simple-inset)] overflow-hidden">
          <div
            className="h-full rounded-full bg-[var(--accent)] transition-all duration-200"
            style={{
              width: `${Math.max(4, Math.min(100, progress.percent))}%`,
            }}
          />
        </div>
      </div>
    );
  };

  // L1 Stage — Balanced 2x2 Client Cell
  const renderGridClientCell = (
    meta: SimpleClientCardMeta,
    app: AppSnapshot,
    index: number,
  ) => {
    const isBusy = busyApp === app.id;
    const restartRequired = Boolean(needsRestart[app.id]);
    const update = updatesMap[app.id];
    const progress = installProgress[app.id];
    const hasUpdate = Boolean(app.install.installed && update?.hasUpdate);
    const displayName = APP_DISPLAY_NAMES[app.id] ?? app.name;
    const versionText =
      app.install.installed && app.install.version
        ? formatVersion(app.install.version)
        : null;

    const handleLaunchClick = () => {
      if (meta.tier) {
        onLaunchModelClient(meta.tier);
      } else {
        onLaunchApp(app.id);
      }
    };

    const actionLabel = isBusy
      ? progress
        ? "安装中..."
        : app.running
          ? "关闭中..."
          : "打开中..."
      : !loggedIn
        ? "登录并打开"
        : !app.install.installed
          ? "一键安装"
          : meta.isPrimary
            ? "打开 Antigravity"
            : "打开";

    const dividerClass =
      index === 1
        ? "tako-simple-grid-tr"
        : index === 2
          ? "tako-simple-grid-bl"
          : index === 3
            ? "tako-simple-grid-br"
            : "";

    return (
      <div
        key={app.id}
        data-testid={meta.cardTestId}
        className={`relative px-5 min-[780px]:px-6 py-4.5 min-[780px]:py-5 flex flex-col justify-between gap-3.5 min-w-0 ${dividerClass}`}
      >
        <div className="flex flex-col gap-3 min-w-0">
          <div className="flex items-start justify-between gap-2 min-w-0">
            <div
              className="flex items-start gap-3 min-w-0 flex-1"
              title={versionText ? `${displayName} ${versionText}` : displayName}
            >
              <AppBrandIcon
                appId={app.id}
                className="h-10 w-10 rounded-[10px] shrink-0 mt-0.5"
              />
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2 min-w-0">
                  <h2 className="text-[15px] font-semibold tracking-[-0.015em] text-[var(--simple-ink-1)] leading-snug truncate">
                    {displayName}
                  </h2>
                  {meta.badge && (
                    <span
                      className={`inline-flex items-center h-[19px] px-1.5 rounded-[5px] text-[10.5px] font-medium leading-none whitespace-nowrap shrink-0 ${
                        meta.badge.tone === "accent"
                          ? "bg-[var(--simple-accent-soft)] text-[var(--simple-accent-text)]"
                          : "bg-[var(--simple-inset)] text-[var(--simple-ink-3)]"
                      }`}
                    >
                      {meta.badge.text}
                    </span>
                  )}
                  {app.running && <RunningStatusDot />}
                </div>

                <div className="mt-0.5 text-[12px] text-[var(--simple-ink-2)] truncate">
                  {app.running ? (
                    <span className="font-medium text-[var(--success)]">
                      运行中
                    </span>
                  ) : !app.install.installed ? (
                    <span className="text-[var(--simple-ink-3)]">
                      未安装 · {meta.subtitle}
                    </span>
                  ) : (
                    <span>{meta.subtitle}</span>
                  )}
                </div>
              </div>
            </div>

            {hasUpdate && !progress && (
              <button
                type="button"
                data-testid={`simple-upgrade-${app.id}`}
                disabled={isBusy}
                onClick={() => onInstallApp(app.id)}
                aria-label={`更新 ${displayName}`}
                title={`升级 ${displayName}${
                  update?.remoteVersion
                    ? ` 至 ${formatVersion(update.remoteVersion)}`
                    : ""
                }`}
                className="tako-btn-press h-6 px-2 -mr-1 rounded-[6px] text-[var(--simple-accent-text)] hover:bg-[var(--simple-accent-soft)] text-[11.5px] font-medium inline-flex items-center gap-1 cursor-pointer disabled:opacity-60 whitespace-nowrap shrink-0"
              >
                <span className="h-1.5 w-1.5 rounded-full bg-[var(--accent)] shrink-0" />
                <span>更新</span>
              </button>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            {meta.modelChips.map((chip, chipIdx) => (
              <span
                key={chip}
                className={`inline-flex items-center h-[23px] px-2 rounded-[6px] text-[11.5px] whitespace-nowrap ${
                  chipIdx === 0
                    ? "bg-[var(--simple-inset)] font-medium text-[var(--simple-ink-1)]"
                    : "bg-[var(--simple-inset)]/70 font-normal text-[var(--simple-ink-2)]"
                }`}
              >
                {chip}
              </span>
            ))}
          </div>
        </div>

        <div className="flex flex-col">
          <div className="flex items-center gap-2">
            {app.install.installed && restartRequired && onRestartApp ? (
              <button
                type="button"
                data-testid={`simple-restart-${app.id}`}
                disabled={isBusy}
                onClick={() => onRestartApp(app.id)}
                title={`重启 ${displayName} 使最新配置生效`}
                className="tako-btn-press h-8.5 px-3.5 rounded-[8px] text-[12.5px] font-medium inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-60 whitespace-nowrap shrink-0"
                style={{
                  backgroundColor: "var(--warning-soft)",
                  color: "var(--warning)",
                }}
              >
                <RotateCw
                  className={`h-3.5 w-3.5 shrink-0 ${isBusy ? "animate-spin" : ""}`}
                />
                <span>重启生效</span>
              </button>
            ) : app.install.installed && app.running && onCloseApp ? (
              <button
                type="button"
                data-testid={`simple-close-${app.id}`}
                disabled={isBusy}
                onClick={() => onCloseApp(app.id)}
                title={`关闭 ${displayName}`}
                className="tako-btn-press h-8.5 px-3.5 rounded-[8px] bg-[var(--simple-inset)] hover:bg-[var(--simple-inset-hover)] text-[var(--simple-ink-1)] text-[12.5px] font-medium inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-60 whitespace-nowrap shrink-0"
              >
                {isBusy ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin shrink-0" />
                ) : (
                  <Power className="h-3.5 w-3.5 text-[var(--simple-ink-2)] shrink-0" />
                )}
                <span>{isBusy ? "关闭中" : "关闭"}</span>
              </button>
            ) : (
              <button
                type="button"
                data-testid={meta.launchTestId}
                disabled={isBusy}
                onClick={handleLaunchClick}
                title={
                  meta.shortcut
                    ? `${actionLabel} ${displayName}（快捷键 ${shortcutPrefix}${meta.shortcut}）`
                    : `${actionLabel} ${displayName}`
                }
                className={
                  meta.isPrimary
                    ? "tako-simple-primary-btn h-8.5 px-4 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12.5px] font-semibold inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-60 whitespace-nowrap shrink-0"
                    : !app.install.installed && loggedIn
                      ? "tako-btn-press h-8.5 px-3.5 rounded-[8px] bg-[var(--simple-accent-soft)] text-[var(--simple-accent-text)] hover:bg-[var(--accent)] hover:text-white text-[12.5px] font-medium inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-60 whitespace-nowrap shrink-0"
                      : "tako-btn-press h-8.5 px-3.5 rounded-[8px] bg-[var(--simple-inset)] hover:bg-[var(--simple-inset-hover)] text-[var(--simple-ink-1)] text-[12.5px] font-medium inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-60 whitespace-nowrap shrink-0"
                }
              >
                {isBusy ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin shrink-0" />
                ) : !app.install.installed && loggedIn ? (
                  <Download className="h-3.5 w-3.5 shrink-0" />
                ) : (
                  <ExternalLink
                    className={`h-3.5 w-3.5 shrink-0 ${
                      meta.isPrimary ? "" : "text-[var(--simple-ink-2)]"
                    }`}
                  />
                )}
                <span>{actionLabel}</span>
              </button>
            )}
          </div>

          {renderProgressInline(app)}
        </div>
      </div>
    );
  };

  // Collapsed Optional Client Row (DeepSeek / 原 DSH Tako)
  const renderExtraClientRow = (app: AppSnapshot) => {
    const isBusy = busyApp === app.id;
    const restartRequired = Boolean(needsRestart[app.id]);
    const update = updatesMap[app.id];
    const progress = installProgress[app.id];
    const hasUpdate = Boolean(app.install.installed && update?.hasUpdate);
    const displayName = APP_DISPLAY_NAMES[app.id] ?? app.name;
    const subtitle = EXTRA_APP_SUBTITLES[app.id] ?? "其他可选客户端";

    const actionLabel = isBusy
      ? progress
        ? "安装中"
        : app.running
          ? "关闭中"
          : "打开中"
      : !loggedIn
        ? "登录"
        : !app.install.installed
          ? "一键安装"
          : "打开";

    return (
      <div
        key={app.id}
        data-testid={`simple-client-row-${app.id}`}
        className="tako-simple-row rounded-[9px] px-2.5 -mx-2.5 py-2 flex flex-col justify-center min-w-0"
      >
        <div className="flex items-center justify-between gap-2 min-w-0">
          <div className="flex items-center gap-2.5 min-w-0 flex-1">
            <AppBrandIcon
              appId={app.id}
              className="h-6 w-6 rounded-[6px] shrink-0"
            />
            <div className="flex items-center gap-2 min-w-0 flex-wrap">
              <span className="text-[13px] font-medium text-[var(--simple-ink-1)] truncate">
                {displayName}
              </span>
              {app.running && <RunningStatusDot />}
              <span className="text-[11.5px] text-[var(--simple-ink-3)] truncate">
                {app.running
                  ? "运行中"
                  : !app.install.installed
                    ? `未安装 · ${subtitle}`
                    : subtitle}
              </span>
            </div>
          </div>

          <div className="flex items-center gap-1.5 shrink-0">
            {hasUpdate && !progress && (
              <button
                type="button"
                data-testid={`simple-upgrade-${app.id}`}
                disabled={isBusy}
                onClick={() => onInstallApp(app.id)}
                aria-label={`更新 ${displayName}`}
                title={`升级 ${displayName}${
                  update?.remoteVersion
                    ? ` 至 ${formatVersion(update.remoteVersion)}`
                    : ""
                }`}
                className="tako-btn-press h-7 px-2 rounded-[7px] text-[var(--simple-accent-text)] hover:bg-[var(--simple-accent-soft)] text-[11.5px] font-medium inline-flex items-center gap-1 cursor-pointer disabled:opacity-60 shrink-0"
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
                title={`重启 ${displayName}`}
                className="tako-btn-press h-7 px-2.5 rounded-[7px] text-[12px] font-medium inline-flex items-center justify-center gap-1 cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap"
                style={{
                  backgroundColor: "var(--warning-soft)",
                  color: "var(--warning)",
                }}
              >
                <RotateCw
                  className={`h-3 w-3 shrink-0 ${isBusy ? "animate-spin" : ""}`}
                />
                <span>重启</span>
              </button>
            ) : app.install.installed && app.running && onCloseApp ? (
              <button
                type="button"
                data-testid={`simple-close-${app.id}`}
                disabled={isBusy}
                onClick={() => onCloseApp(app.id)}
                title={`关闭 ${displayName}`}
                className="tako-btn-press h-7 px-2.5 rounded-[7px] bg-[var(--simple-inset)] hover:bg-[var(--simple-inset-hover)] text-[var(--simple-ink-1)] text-[12px] font-medium inline-flex items-center justify-center gap-1 cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap"
              >
                {isBusy && <Loader2 className="h-3 w-3 animate-spin shrink-0" />}
                <span>{isBusy ? "关闭中" : "关闭"}</span>
              </button>
            ) : (
              <button
                type="button"
                data-testid={`simple-launch-${app.id}`}
                disabled={isBusy}
                onClick={() => onLaunchApp(app.id)}
                title={`${actionLabel} ${displayName}`}
                className={`tako-btn-press h-7 px-2.5 rounded-[7px] text-[12px] font-medium inline-flex items-center justify-center gap-1 cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap ${
                  !app.install.installed && loggedIn
                    ? "bg-[var(--simple-accent-soft)] text-[var(--simple-accent-text)] hover:bg-[var(--accent)] hover:text-white"
                    : "bg-[var(--simple-inset)] hover:bg-[var(--simple-inset-hover)] text-[var(--simple-ink-1)]"
                }`}
              >
                {isBusy && <Loader2 className="h-3 w-3 animate-spin shrink-0" />}
                <span>{actionLabel}</span>
              </button>
            )}
          </div>
        </div>

        {renderProgressInline(app)}
      </div>
    );
  };

  if (loading && !dashboard) {
    return (
      <div
        data-testid="simple-overview-panel"
        data-layout="loading"
        className="w-full max-w-[880px] mx-auto px-[var(--density-page-px)] pt-4 pb-3.5 flex-1 flex flex-col"
      >
        <div className="tako-simple-stage rounded-[14px] p-6 text-center text-[13px] text-[var(--simple-ink-2)]">
          正在读取本机客户端与配置...
        </div>
      </div>
    );
  }

  return (
    <div
      data-testid="simple-overview-panel"
      data-layout="grid-2x2"
      className="w-full max-w-[880px] mx-auto px-[var(--density-page-px)] pt-4 pb-4 min-[780px]:pt-5 flex-1 flex flex-col"
    >
      {/* Optional Quiet Top Notification Strip: Self-Update or Guest Login */}
      {selfUpdateActive && selfUpdateSummary && (
        <div
          data-testid="simple-self-update-banner"
          className="mb-3 min-h-[36px] rounded-[10px] bg-[var(--simple-accent-soft)] px-3.5 py-1.5 flex flex-wrap items-center justify-between gap-2"
        >
          <div className="flex items-center gap-2 min-w-0 flex-1 text-[12px]">
            <ArrowUpCircle className="h-3.5 w-3.5 text-[var(--simple-accent-text)] shrink-0" />
            <span className="font-medium text-[var(--simple-ink-1)] truncate">
              Tako Switch 新版本{" "}
              {selfUpdateSummary.version
                ? formatVersion(selfUpdateSummary.version)
                : "可用"}
            </span>
            <span className="hidden min-[560px]:inline text-[var(--simple-ink-2)] truncate">
              {selfUpdateSummary.status === "downloading"
                ? `· 正在下载 ${
                    selfUpdateSummary.percent !== undefined
                      ? `${Math.round(selfUpdateSummary.percent)}%`
                      : "..."
                  }`
                : selfUpdateSummary.status === "installing"
                  ? "· 正在安装并准备重启..."
                  : "· 包含最新体验优化与稳定性修复"}
            </span>
          </div>

          <div className="flex items-center gap-1 shrink-0 -mr-1.5">
            {onOpenChangelog && (
              <button
                type="button"
                onClick={onOpenChangelog}
                className="tako-btn-press h-6 px-2 rounded-[6px] text-[11.5px] font-medium text-[var(--simple-ink-2)] hover:text-[var(--simple-ink-1)] hover:bg-[var(--simple-hover)] inline-flex items-center gap-1 cursor-pointer whitespace-nowrap"
              >
                <FileText className="h-3 w-3 shrink-0" />
                <span>日志</span>
              </button>
            )}
            {onInstallSelfUpdate && selfUpdateSummary.status === "available" && (
              <button
                type="button"
                data-testid="simple-install-self-update"
                onClick={onInstallSelfUpdate}
                className="tako-btn-press h-6 px-2.5 rounded-[6px] text-[12px] font-semibold text-[var(--simple-accent-text)] hover:bg-[var(--simple-accent-soft)] cursor-pointer whitespace-nowrap"
              >
                立即更新
              </button>
            )}
          </div>
        </div>
      )}

      {!loggedIn && (
        <div
          data-testid="simple-login-banner"
          className="mb-3 min-h-[36px] rounded-[10px] bg-[var(--simple-well)] px-3.5 py-1.5 flex items-center justify-between gap-3"
        >
          <span className="text-[12px] text-[var(--simple-ink-2)] truncate">
            登录 Tako 账号后，点击任意客户端自动完成配置并直达使用
          </span>
          <button
            type="button"
            onClick={onOAuthLogin}
            className="tako-btn-press h-6 px-2.5 rounded-[6px] text-[12px] font-semibold text-[var(--simple-accent-text)] hover:bg-[var(--simple-accent-soft)] cursor-pointer whitespace-nowrap shrink-0 -mr-1.5"
          >
            立即登录
          </button>
        </div>
      )}

      {/* 1. Minimal Frameless Page Header Row */}
      <div className="flex items-center justify-between gap-2 min-h-[28px]">
        <div className="flex items-center gap-1.5 min-w-0">
          <h1 className="text-[15.5px] font-semibold tracking-[-0.015em] text-[var(--simple-ink-1)] whitespace-nowrap">
            主力工作台
          </h1>
          <button
            type="button"
            data-testid="simple-open-guide"
            onClick={() => setShowGuide(true)}
            className="tako-btn-press h-6 px-2 rounded-[7px] text-[12px] font-normal text-[var(--simple-ink-3)] hover:text-[var(--simple-ink-2)] hover:bg-[var(--simple-hover)] inline-flex items-center gap-1 cursor-pointer whitespace-nowrap shrink-0"
          >
            <Info className="h-3.5 w-3.5 shrink-0" />
            <span>怎么选模型</span>
          </button>
        </div>

        <div className="flex items-center gap-0.5 shrink-0 -mr-2.5">
          <button
            type="button"
            data-testid="simple-open-model-square"
            onClick={onOpenModelSquare}
            className="tako-btn-press h-7 px-2.5 rounded-[8px] text-[12.5px] font-medium text-[var(--simple-ink-2)] hover:text-[var(--simple-ink-1)] hover:bg-[var(--simple-hover)] inline-flex items-center gap-1.5 cursor-pointer whitespace-nowrap shrink-0"
          >
            <LayoutGrid className="h-3.5 w-3.5 text-[var(--simple-ink-3)] shrink-0" />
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
              className="tako-btn-press h-7 px-2.5 rounded-[8px] text-[12.5px] font-medium text-[var(--simple-ink-2)] hover:text-[var(--simple-ink-1)] hover:bg-[var(--simple-hover)] inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-60 whitespace-nowrap shrink-0"
            >
              {checkingUpdates ? (
                <RefreshCw className="h-3.5 w-3.5 animate-spin text-[var(--simple-ink-3)] shrink-0" />
              ) : totalUpdateCount > 0 ? (
                <span className="h-1.5 w-1.5 rounded-full bg-[var(--accent)] shrink-0" />
              ) : (
                <RefreshCw className="h-3.5 w-3.5 text-[var(--simple-ink-3)] shrink-0" />
              )}
              <span className="tabular-nums">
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

      {/* 2. Sole Elevated Stage — Minimal 2x2 Client Matrix + Collapsed DeepSeek */}
      <section
        data-testid="simple-client-grid"
        aria-label="主力桌面客户端"
        className="tako-simple-stage mt-3 rounded-[16px]"
      >
        {/* Subtle ambient glow strictly limited to Antigravity top-left corner */}
        <div
          aria-hidden="true"
          className="pointer-events-none absolute -top-20 -left-16 h-64 w-64 rounded-full"
          style={{
            background:
              "radial-gradient(closest-side, var(--simple-accent-glow), transparent)",
          }}
        />

        <div className="relative grid grid-cols-1 min-[580px]:grid-cols-2">
          {coreEntries.map(({ meta, app }, index) =>
            renderGridClientCell(meta, app, index),
          )}
        </div>

        {/* Quiet Collapsed Optional Clients Strip (DeepSeek / 原 DSH Tako) */}
        {moreApps.length > 0 && (
          <div className="relative tako-simple-split-t">
            <button
              type="button"
              data-testid="simple-toggle-more-apps"
              aria-expanded={showMoreApps}
              onClick={() => setShowMoreApps((prev) => !prev)}
              className="w-full h-9.5 px-5 min-[780px]:px-6 flex items-center justify-between gap-2 text-[12px] text-[var(--simple-ink-3)] hover:text-[var(--simple-ink-2)] hover:bg-[var(--simple-hover)] transition-colors cursor-pointer"
            >
              <span className="inline-flex items-center gap-1.5 min-w-0 truncate">
                {showMoreApps ? (
                  <ChevronDown className="h-3.5 w-3.5 shrink-0" />
                ) : (
                  <ChevronRight className="h-3.5 w-3.5 shrink-0" />
                )}
                <span className="truncate">
                  {showMoreApps
                    ? "收起更多客户端"
                    : `更多客户端：${moreApps
                        .map((a) => APP_DISPLAY_NAMES[a.id] ?? a.name)
                        .join(" · ")}`}
                </span>
                {!showMoreApps && moreAppsRunningCount > 0 && (
                  <RunningStatusDot />
                )}
                {!showMoreApps && moreAppsUpdatableCount > 0 && (
                  <span className="h-1.5 w-1.5 rounded-full bg-[var(--accent)] shrink-0" />
                )}
              </span>

              <span className="text-[11px] text-[var(--simple-ink-3)] shrink-0 whitespace-nowrap">
                {showMoreApps ? "折叠" : "展开"}
              </span>
            </button>

            {showMoreApps && (
              <div className="tako-view-enter px-5 min-[780px]:px-6 pb-3 flex flex-col gap-0.5">
                {moreApps.map((app) => renderExtraClientRow(app))}
              </div>
            )}
          </div>
        )}
      </section>

      {/* 3. Slim Full-Width Usage & Referral Strip */}
      {showGrowthStrip && (
        <section
          data-testid="simple-growth-strip"
          aria-label="今日用量与邀请好友"
          className="tako-simple-well relative overflow-hidden mt-3.5 rounded-[14px] px-5 min-[780px]:px-6 py-3 flex flex-wrap items-center justify-between gap-3 min-w-0"
        >
          <div
            aria-hidden="true"
            className="pointer-events-none absolute -top-10 -right-8 h-28 w-28 rounded-full opacity-60"
            style={{
              background:
                "radial-gradient(closest-side, var(--simple-accent-glow), transparent)",
            }}
          />

          <div className="relative flex items-baseline gap-2 min-w-0 flex-1 tabular-nums">
            {growthUnsupported ? (
              <>
                <span className="text-[12.5px] font-medium text-[var(--simple-ink-1)] shrink-0 whitespace-nowrap">
                  用量与邀请
                </span>
                <span className="text-[12px] text-[var(--simple-ink-3)] truncate">
                  前往 Web 查看实时消耗与好友返利
                </span>
              </>
            ) : (
              <>
                <span className="text-[12px] font-medium text-[var(--simple-ink-3)] shrink-0 whitespace-nowrap">
                  今日用量
                </span>
                <strong className="text-[16px] font-semibold tracking-[-0.015em] text-[var(--simple-ink-1)] shrink-0">
                  {usage ? formatUsd(usage.todayConsumeUsd) : "$0.00"}
                </strong>
                {referral && referral.stats.currentMonthRebateUsd > 0 ? (
                  <span className="text-[12px] font-medium text-[var(--success)] truncate">
                    · 本月返利 +{formatUsd(referral.stats.currentMonthRebateUsd)}
                  </span>
                ) : (
                  <span className="hidden min-[560px]:inline text-[12px] text-[var(--simple-ink-3)] truncate">
                    · 邀请好友注册双方均可享返利
                  </span>
                )}
              </>
            )}
          </div>

          <div className="relative flex items-center gap-2 shrink-0">
            <button
              type="button"
              onClick={() => void handleCopyInvite()}
              className="tako-btn-press h-7.5 px-3 rounded-[7px] bg-[var(--simple-accent-soft)] hover:bg-[var(--accent)] text-[var(--simple-accent-text)] hover:text-white text-[12px] font-medium inline-flex items-center gap-1.5 transition-colors cursor-pointer whitespace-nowrap shrink-0"
            >
              <Gift className="h-3.5 w-3.5 shrink-0" strokeWidth={1.9} />
              <span>{growthUnsupported ? "Web 返利页" : "邀请好友"}</span>
            </button>

            <button
              type="button"
              data-testid="simple-growth-detail-btn"
              onClick={() =>
                growthUnsupported
                  ? void api.openUrl(`${takoOrigin}/wallet`)
                  : onOpenGrowth(canPoster)
              }
              className="tako-btn-press h-7.5 px-2 rounded-[7px] text-[12px] font-medium text-[var(--simple-ink-2)] hover:text-[var(--simple-ink-1)] hover:bg-[var(--simple-hover)] inline-flex items-center gap-0.5 transition-colors cursor-pointer whitespace-nowrap shrink-0"
            >
              <span>
                {growthUnsupported
                  ? "Web 钱包"
                  : canPoster
                    ? "查看海报"
                    : "用量详情"}
              </span>
              <ChevronRight className="h-3.5 w-3.5 text-[var(--simple-ink-3)]" />
            </button>

            <button
              type="button"
              onClick={onHideGrowthCard}
              title="暂时收起"
              aria-label="暂时收起邀请条"
              className="h-7 w-7 -mr-1.5 rounded-[6px] text-[var(--simple-ink-3)] hover:text-[var(--simple-ink-1)] hover:bg-[var(--simple-hover)] inline-flex items-center justify-center cursor-pointer transition-colors shrink-0"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </section>
      )}

      {/* 4. Model Selection Guide Modal (Portaled to body so backdrop always covers full viewport) */}
      {showGuide &&
        createPortal(
          <div
            role="dialog"
            aria-modal="true"
            aria-label="怎么选 · 费用说明"
            data-testid="simple-guide-modal"
            className="tako-backdrop-enter fixed inset-0 z-50 modal-backdrop backdrop-blur-[4px] flex items-center justify-center p-4"
            onClick={() => setShowGuide(false)}
          >
            <div
              className="tako-modal-enter w-full max-w-[500px] rounded-[16px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden"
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
                  className="h-7 w-7 rounded-[7px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center justify-center cursor-pointer transition"
                >
                  <X className="h-4 w-4" />
                </button>
              </div>

              <div className="p-4 flex flex-col gap-2.5 max-h-[68vh] overflow-y-auto">
                {visibleGuideItems.map((item) => (
                  <div
                    key={item.id}
                    className={`rounded-[11px] border px-3.5 py-3 ${
                      item.recommended
                        ? "border-[var(--accent-border)] bg-[var(--accent-soft)]/45"
                        : "border-[var(--border)] bg-[var(--bg-subtle)]/50"
                    }`}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-2 min-w-0">
                        <AppBrandIcon
                          appId={item.appId}
                          className="h-5 w-5 rounded-[5px] shrink-0"
                        />
                        <span className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
                          {item.title}
                        </span>
                      </div>
                      <span className="text-[11px] font-medium text-[var(--text-secondary)] tabular-nums shrink-0">
                        {item.price}
                      </span>
                    </div>
                    <p className="text-[12px] text-[var(--text-secondary)] leading-[18px] mt-1.5">
                      {item.desc}
                    </p>
                    <div className="flex flex-wrap gap-1 mt-2">
                      {item.models.map((m) => (
                        <span
                          key={m}
                          className="text-[10.5px] font-medium px-1.5 py-0.5 rounded-[5px] bg-[var(--bg-card)] border border-[var(--border)] text-[var(--text-secondary)]"
                        >
                          {m}
                        </span>
                      ))}
                    </div>
                  </div>
                ))}

                <div className="pt-1 flex items-center justify-between gap-2 text-[11.5px] text-[var(--text-muted)]">
                  <span>需管理 CLI、IDE 插件或自定义全量模型？切顶部「开发者」</span>
                  <div className="flex items-center gap-3 shrink-0 ml-auto">
                    {onOpenParetoBoard && (
                      <button
                        type="button"
                        data-testid="simple-guide-open-pareto"
                        onClick={() => {
                          setShowGuide(false);
                          onOpenParetoBoard();
                        }}
                        className="text-[var(--accent)] font-semibold hover:underline cursor-pointer shrink-0"
                      >
                        帕累托能力榜 →
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={() => {
                        setShowGuide(false);
                        onOpenModelSquare();
                      }}
                      className="text-[var(--text-secondary)] hover:text-[var(--text-primary)] font-medium hover:underline cursor-pointer shrink-0"
                    >
                      全部模型 →
                    </button>
                  </div>
                </div>
              </div>
            </div>
          </div>,
          document.body,
        )}
    </div>
  );
}
