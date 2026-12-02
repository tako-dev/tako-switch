import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import {
  ArrowUpCircle,
  Brain,
  ChevronRight,
  Download,
  ExternalLink,
  FileText,
  Film,
  Gift,
  Globe,
  Globe2,
  Headphones,
  Image as ImageIcon,
  Info,
  Languages,
  LayoutGrid,
  Loader2,
  Minus,
  Plus,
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
  onOpenMcpDetail?: (tab?: McpToolKey) => void;
  onToggleMainChineseUi: () => void;
  onOpenWebPage: () => void;
  onOpenGrowth: (openPoster?: boolean) => void;
  onHideGrowthCard: () => void;
  onOpenModelSquare: () => void;
  onOpenParetoBoard?: () => void;
  onOAuthLogin: () => void;
  onNotify: (message: string) => void;
}

interface CompactAppMeta {
  subtitle: string;
  tier?: SimpleModelTier;
  rowTestId?: string;
  launchTestId?: string;
  shortcut?: string;
}

const COMPACT_APP_META: Partial<Record<AppId, CompactAppMeta>> = {
  claude: {
    subtitle: "Claude 5.5",
    tier: "claude",
    rowTestId: "simple-secondary-claude",
    launchTestId: "simple-launch-claude",
    shortcut: "2",
  },
  codex: {
    subtitle: "仅科研 · GPT 6.2",
    tier: "gpt",
    rowTestId: "simple-tertiary-gpt",
    launchTestId: "simple-launch-gpt",
    shortcut: "3",
  },
  workbuddy: {
    subtitle: "三家模型一站切",
    rowTestId: "simple-client-row-workbuddy",
    launchTestId: "simple-launch-workbuddy",
  },
  "dsh-tako": {
    subtitle: "其他可选客户端",
    rowTestId: "simple-client-row-dsh-tako",
    launchTestId: "simple-launch-dsh-tako",
  },
};

const MODEL_GUIDE_ITEMS: {
  id: SimpleModelTier;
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
      "Gemini 4 Neon",
      "4 Hydrogen",
      "4 Carbon",
      "Claude Sonnet 5.5",
      "Opus 5.5",
      "3.1 Flash Image",
    ],
    desc: "已同时内置 Gemini 4 全系与 Claude 5.5 主力模型；日常办公、读 PDF 长文档、看图与常规编程直接用它就够了。",
    price: "约 ¥0.02 / 次",
    recommended: true,
  },
  {
    id: "claude",
    appId: "claude",
    title: "独立桌面端 · Claude Desktop",
    models: ["Claude Sonnet 5.5", "Opus 5.5"],
    desc: "Antigravity 已可直接调用 Claude 5.5；仅在习惯 Anthropic 原生桌面端或独立 MCP 工作流时按需开启。",
    price: "约 ¥0.08 / 次",
  },
  {
    id: "gpt",
    appId: "codex",
    title: "仅科研考虑 · Codex（GPT）",
    models: ["GPT 6.2 Sol", "GPT 6.2 Astra"],
    desc: "硬核数学推导、理论验证与论文复现等特定科研场景；其余日常与开发场景不推荐。",
    price: "约 ¥0.10 / 次",
  },
];

const SIMPLE_MCP_CAPABILITIES: {
  key: McpToolKey;
  title: string;
  hint: string;
  detail: string;
  Icon: typeof ImageIcon;
}[] = [
  {
    key: "image",
    title: "AI 画图",
    hint: "生图改图",
    detail: "对话里直接文字生图、局部修改或多图融合",
    Icon: ImageIcon,
  },
  {
    key: "video",
    title: "视频生成",
    hint: "动态短片",
    detail: "首尾帧控制与高质感动态视频成片",
    Icon: Film,
  },
  {
    key: "audio",
    title: "声音配音",
    hint: "语音旁白",
    detail: "自然多角色、多情绪语音合成与旁白配音",
    Icon: Headphones,
  },
  {
    key: "search",
    title: "联网搜索",
    hint: "实时信源",
    detail: "实时检索权威网页与最新资料并附引用溯源",
    Icon: Globe,
  },
  {
    key: "consult",
    title: "专家会诊",
    hint: "第二外脑",
    detail: "自动呼叫另一款顶尖模型独立复核与交叉把关",
    Icon: Brain,
  },
];

const AGY_MODEL_CHIPS = [
  "Gemini 4 Neon",
  "4 Hydrogen",
  "4 Carbon",
  "Claude 5.5",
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
  onOpenMcpDetail,
  onToggleMainChineseUi,
  onOpenWebPage,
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
  const chineseEnabled = Boolean(dashboard?.state.preferChineseUi);
  const mcpConfig = dashboard?.state.mcp ?? null;
  const superMcpOn = mcpEnabledCount > 0;
  const siteCount = Array.isArray(edgeOneSites) ? edgeOneSites.length : 0;

  const agyApp = appsById.get("antigravity");
  const wbApp = appsById.get("workbuddy");
  const wbInstalled = Boolean(wbApp?.install.installed);

  const specialtyApps: AppSnapshot[] = [
    appsById.get("claude"),
    appsById.get("codex"),
  ].filter((a): a is AppSnapshot => Boolean(a));

  const featuredIds = new Set<AppId>([
    "antigravity",
    "claude",
    "codex",
    ...(wbInstalled ? (["workbuddy"] as AppId[]) : []),
  ]);
  const moreApps = allApps.filter((a) => !featuredIds.has(a.id));
  const moreAppsUpdatableCount = moreApps.filter(
    (a) => a.install.installed && Boolean(updatesMap[a.id]?.hasUpdate),
  ).length;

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
  const showGrowthStrip = Boolean(
    loggedIn && growthSummary && !dashboard?.state.hideGrowthCard,
  );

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

  // L1 Stage — Primary Pane (Antigravity, sole visual protagonist & sole solid accent button)
  const renderAntigravityPane = (app: AppSnapshot, singleMode: boolean) => {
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

    const ctaLabel = isBusy
      ? progress
        ? "安装中..."
        : app.running
          ? "关闭中..."
          : "打开中..."
      : !loggedIn
        ? "登录并打开"
        : !app.install.installed
          ? "一键安装"
          : "打开 Antigravity";

    const actionButtons = (
      <div className="flex items-center gap-2 flex-wrap">
        {app.install.installed && restartRequired && onRestartApp ? (
          <button
            type="button"
            data-testid="simple-restart-antigravity"
            disabled={isBusy}
            onClick={() => onRestartApp(app.id)}
            title={`重启 ${displayName} 使最新配置生效`}
            className="tako-simple-primary-btn h-9 px-4 rounded-[8px] text-[13px] font-medium inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-60 whitespace-nowrap"
            style={{
              backgroundColor: "var(--warning-soft)",
              color: "var(--warning)",
              boxShadow: "none",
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
            data-testid="simple-close-antigravity"
            disabled={isBusy}
            onClick={() => onCloseApp(app.id)}
            title={`关闭 ${displayName}`}
            className="tako-btn-press h-9 px-4 rounded-[8px] bg-[var(--simple-inset)] hover:bg-[var(--simple-inset-hover)] text-[var(--simple-ink-1)] text-[13px] font-medium inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-60 whitespace-nowrap"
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
            data-testid="simple-launch-gemini"
            disabled={isBusy}
            onClick={() => onLaunchModelClient("gemini")}
            title={`${ctaLabel}（快捷键 ${shortcutPrefix}1）`}
            className="tako-simple-primary-btn h-9 px-4 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[13px] font-semibold inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-60 whitespace-nowrap"
          >
            {isBusy ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin shrink-0" />
            ) : !app.install.installed && loggedIn ? (
              <Download className="h-3.5 w-3.5 shrink-0" />
            ) : (
              <ExternalLink className="h-3.5 w-3.5 shrink-0" />
            )}
            <span>{ctaLabel}</span>
          </button>
        )}

        {hasUpdate && !progress && (
          <button
            type="button"
            data-testid="simple-upgrade-antigravity"
            disabled={isBusy}
            onClick={() => onInstallApp(app.id)}
            title={`升级 ${displayName}${
              update?.remoteVersion
                ? ` 至 ${formatVersion(update.remoteVersion)}`
                : ""
            }`}
            className="tako-btn-press h-8 px-2.5 rounded-[8px] text-[var(--simple-ink-2)] hover:text-[var(--simple-accent-text)] hover:bg-[var(--simple-hover)] text-[12.5px] font-medium inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-60 whitespace-nowrap"
          >
            <span className="h-1.5 w-1.5 rounded-full bg-[var(--accent)] shrink-0" />
            <span>更新</span>
          </button>
        )}
      </div>
    );

    if (singleMode) {
      return (
        <section
          data-testid="simple-hero-gemini"
          className="tako-simple-stage mt-2.5 rounded-[14px] px-4 min-[780px]:px-5 py-4 min-[780px]:py-5"
        >
          {/* Ambient glow strictly limited to top-left corner */}
          <div
            aria-hidden="true"
            className="pointer-events-none absolute -top-20 -left-16 h-64 w-64 rounded-full"
            style={{
              background:
                "radial-gradient(closest-side, var(--simple-accent-glow), transparent)",
            }}
          />

          <div className="relative flex flex-col min-[580px]:flex-row min-[580px]:items-end justify-between gap-4">
            <div className="flex items-start gap-3.5 min-w-0 flex-1">
              <AppBrandIcon
                appId={app.id}
                className="h-11 w-11 rounded-[10px] shrink-0 mt-0.5"
              />
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2 flex-wrap">
                  <h2 className="text-[17px] font-semibold tracking-[-0.015em] text-[var(--simple-ink-1)] leading-snug">
                    {displayName}
                  </h2>
                  <span className="inline-flex items-center h-5 px-1.5 rounded-[6px] bg-[var(--simple-accent-soft)] text-[var(--simple-accent-text)] text-[11px] font-medium leading-none whitespace-nowrap">
                    主力推荐
                  </span>
                </div>

                <div className="mt-1 flex items-center gap-1.5 text-[12px] text-[var(--simple-ink-2)] flex-wrap">
                  {app.running ? (
                    <span className="inline-flex items-center gap-1.5 font-medium text-[var(--success)]">
                      <RunningStatusDot />
                      <span>运行中</span>
                    </span>
                  ) : !app.install.installed ? (
                    <span className="text-[var(--simple-ink-3)]">尚未安装</span>
                  ) : (
                    <span>日常对话、长文档与代码主力</span>
                  )}
                  {versionText && (
                    <>
                      <span className="text-[var(--simple-ink-3)]">·</span>
                      <span className="text-[var(--simple-ink-3)] tabular-nums">
                        {versionText}
                      </span>
                    </>
                  )}
                </div>

                <div className="mt-3 flex flex-wrap items-center gap-1.5">
                  {AGY_MODEL_CHIPS.map((chip) => (
                    <span
                      key={chip}
                      className="inline-flex items-center h-[22px] px-2 rounded-[6px] bg-[var(--simple-inset)] text-[11.5px] font-normal text-[var(--simple-ink-2)] whitespace-nowrap"
                    >
                      {chip}
                    </span>
                  ))}
                </div>
              </div>
            </div>

            <div className="shrink-0">{actionButtons}</div>
          </div>

          {renderProgressInline(app)}
        </section>
      );
    }

    return (
      <div
        data-testid="simple-hero-gemini"
        className="relative px-4 min-[780px]:px-5 py-4 min-[780px]:py-5 flex flex-col justify-between gap-4 min-w-0"
      >
        <div className="flex flex-col gap-3 min-w-0">
          <div className="flex items-start gap-3 min-w-0">
            <AppBrandIcon
              appId={app.id}
              className="h-10 w-10 rounded-[10px] shrink-0"
            />
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2 min-w-0">
                <h2 className="text-[17px] font-semibold tracking-[-0.015em] text-[var(--simple-ink-1)] leading-snug truncate">
                  {displayName}
                </h2>
                <span className="inline-flex items-center h-5 px-1.5 rounded-[6px] bg-[var(--simple-accent-soft)] text-[var(--simple-accent-text)] text-[11px] font-medium leading-none whitespace-nowrap shrink-0">
                  主力推荐
                </span>
              </div>

              <div className="mt-0.5 flex items-center gap-1.5 text-[12px] text-[var(--simple-ink-2)] min-w-0">
                {app.running ? (
                  <span className="inline-flex items-center gap-1.5 font-medium text-[var(--success)] shrink-0">
                    <RunningStatusDot />
                    <span>运行中</span>
                  </span>
                ) : !app.install.installed ? (
                  <span className="text-[var(--simple-ink-3)] shrink-0">
                    未安装
                  </span>
                ) : (
                  <span className="truncate">日常对话、文档与代码主力</span>
                )}
                {versionText && (
                  <>
                    <span className="text-[var(--simple-ink-3)] shrink-0">
                      ·
                    </span>
                    <span className="text-[var(--simple-ink-3)] tabular-nums shrink-0">
                      {versionText}
                    </span>
                  </>
                )}
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            {AGY_MODEL_CHIPS.map((chip) => (
              <span
                key={chip}
                className="inline-flex items-center h-[22px] px-2 rounded-[6px] bg-[var(--simple-inset)] text-[11.5px] font-normal text-[var(--simple-ink-2)] whitespace-nowrap"
              >
                {chip}
              </span>
            ))}
          </div>
        </div>

        <div className="flex flex-col">
          {actionButtons}
          {renderProgressInline(app)}
        </div>
      </div>
    );
  };

  // L1 Stage — Secondary Pane (WorkBuddy, restrained neutral secondary control)
  const renderWorkBuddyPane = (app: AppSnapshot) => {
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

    const ctaLabel = isBusy
      ? progress
        ? "安装中..."
        : app.running
          ? "关闭中..."
          : "打开中..."
      : !loggedIn
        ? "登录并打开"
        : "打开";

    return (
      <div
        data-testid="simple-workbuddy-bar"
        className="relative px-4 min-[780px]:px-5 py-4 min-[780px]:py-5 tako-simple-split-l flex flex-col justify-between gap-4 min-w-0"
      >
        <div className="flex flex-col gap-3 min-w-0">
          <div className="flex items-start gap-2.5 min-w-0">
            <AppBrandIcon
              appId={app.id}
              className="h-7 w-7 rounded-[8px] shrink-0 mt-0.5"
            />
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-1.5 min-w-0">
                <h2 className="text-[14px] font-semibold tracking-[-0.01em] text-[var(--simple-ink-1)] truncate">
                  {displayName}
                </h2>
                {app.running && <RunningStatusDot />}
              </div>
              <div className="mt-0.5 flex items-center gap-1.5 text-[12px] text-[var(--simple-ink-3)] min-w-0">
                <span className="truncate">三家全能办公</span>
                {versionText && (
                  <>
                    <span className="shrink-0">·</span>
                    <span className="tabular-nums shrink-0">{versionText}</span>
                  </>
                )}
              </div>
            </div>
          </div>

          <p className="text-[12px] text-[var(--simple-ink-3)] truncate">
            Gemini 4 · Claude 5.5 · GPT 6.2
          </p>
        </div>

        <div className="flex flex-col">
          <div className="flex items-center gap-2">
            {app.install.installed && restartRequired && onRestartApp ? (
              <button
                type="button"
                data-testid="simple-restart-workbuddy"
                disabled={isBusy}
                onClick={() => onRestartApp(app.id)}
                title={`重启 ${displayName} 使最新配置生效`}
                className="tako-btn-press h-8 px-3.5 rounded-[8px] text-[12.5px] font-medium inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-60 whitespace-nowrap"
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
                data-testid="simple-close-workbuddy"
                disabled={isBusy}
                onClick={() => onCloseApp(app.id)}
                title={`关闭 ${displayName}`}
                className="tako-btn-press h-8 px-3.5 rounded-[8px] bg-[var(--simple-inset)] hover:bg-[var(--simple-inset-hover)] text-[var(--simple-ink-1)] text-[12.5px] font-medium inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-60 whitespace-nowrap"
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
                data-testid="simple-launch-workbuddy"
                disabled={isBusy}
                onClick={() => onLaunchApp(app.id)}
                title={`打开 ${displayName}`}
                className="tako-btn-press h-8 px-3.5 rounded-[8px] bg-[var(--simple-inset)] hover:bg-[var(--simple-inset-hover)] text-[var(--simple-ink-1)] text-[12.5px] font-medium inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-60 whitespace-nowrap"
              >
                {isBusy ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin shrink-0" />
                ) : (
                  <ExternalLink className="h-3.5 w-3.5 text-[var(--simple-ink-2)] shrink-0" />
                )}
                <span>{ctaLabel}</span>
              </button>
            )}

            {hasUpdate && !progress && (
              <button
                type="button"
                data-testid="simple-upgrade-workbuddy"
                disabled={isBusy}
                onClick={() => onInstallApp(app.id)}
                title={`升级 ${displayName}${
                  update?.remoteVersion
                    ? ` 至 ${formatVersion(update.remoteVersion)}`
                    : ""
                }`}
                className="tako-btn-press h-8 px-2 rounded-[8px] text-[var(--simple-ink-2)] hover:text-[var(--simple-accent-text)] hover:bg-[var(--simple-hover)] text-[12px] font-medium inline-flex items-center gap-1 cursor-pointer disabled:opacity-60 whitespace-nowrap"
              >
                <span className="h-1.5 w-1.5 rounded-full bg-[var(--accent)] shrink-0" />
                <span>更新</span>
              </button>
            )}
          </div>

          {renderProgressInline(app)}
        </div>
      </div>
    );
  };

  // L2 Right Column — Quiet Frameless Client Row (right edge flush with grid track)
  const renderQuietClientRow = (app: AppSnapshot) => {
    const meta = COMPACT_APP_META[app.id] ?? {
      subtitle: "其他客户端",
    };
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
        ? "登录"
        : !app.install.installed
          ? "安装"
          : "打开";

    return (
      <div
        key={app.id}
        data-testid={meta.rowTestId ?? `simple-client-row-${app.id}`}
        className="tako-simple-row rounded-[9px] px-2 -mx-2 py-1.5 flex flex-col justify-center min-w-0"
      >
        <div className="flex items-center justify-between gap-1.5 min-[780px]:gap-2 min-w-0">
          <div className="flex items-center gap-2 min-[780px]:gap-2.5 min-w-0 flex-1">
            <AppBrandIcon
              appId={app.id}
              className="h-6 w-6 rounded-[6px] shrink-0"
            />
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-1.5 min-w-0">
                <span className="text-[13px] font-medium text-[var(--simple-ink-1)] truncate leading-tight">
                  {displayName}
                </span>
                {app.running && <RunningStatusDot />}
              </div>
              <div className="text-[11px] text-[var(--simple-ink-3)] truncate leading-tight mt-0.5">
                {app.running
                  ? "运行中"
                  : !app.install.installed
                    ? "未安装"
                    : meta.subtitle}
              </div>
            </div>
          </div>

          <div className="flex items-center gap-1 min-[780px]:gap-1.5 shrink-0">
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
                className="tako-btn-press h-6 w-6 min-[780px]:h-[26px] min-[780px]:w-[26px] rounded-[7px] text-[var(--simple-accent-text)] hover:bg-[var(--simple-accent-soft)] inline-flex items-center justify-center cursor-pointer disabled:opacity-60 shrink-0"
              >
                <ArrowUpCircle className="h-[15px] w-[15px] shrink-0" />
              </button>
            )}

            {app.install.installed && restartRequired && onRestartApp ? (
              <button
                type="button"
                data-testid={`simple-restart-${app.id}`}
                disabled={isBusy}
                onClick={() => onRestartApp(app.id)}
                title={`重启 ${displayName}`}
                className="tako-btn-press h-[26px] px-2 min-[780px]:px-2.5 rounded-[7px] text-[12px] font-medium inline-flex items-center justify-center gap-1 cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap"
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
                className="tako-btn-press h-[26px] px-2 min-[780px]:px-2.5 rounded-[7px] bg-[var(--simple-inset)] hover:bg-[var(--simple-inset-hover)] text-[var(--simple-ink-1)] text-[12px] font-medium inline-flex items-center justify-center gap-1 cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap"
              >
                {isBusy && <Loader2 className="h-3 w-3 animate-spin shrink-0" />}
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
                className={`tako-btn-press h-[26px] px-2 min-[780px]:px-2.5 rounded-[7px] text-[12px] font-medium inline-flex items-center justify-center gap-1 cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap ${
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
      data-layout={wbInstalled ? "dual-hero" : "single-hero"}
      className="w-full max-w-[880px] mx-auto px-[var(--density-page-px)] py-3.5 min-[780px]:py-4 flex-1 flex flex-col"
    >
      {/* Optional Quiet Top Notification Strip: Self-Update or Guest Login */}
      {selfUpdateActive && selfUpdateSummary && (
        <div
          data-testid="simple-self-update-banner"
          className="mb-2.5 min-h-[36px] rounded-[10px] bg-[var(--simple-accent-soft)] px-3.5 py-1.5 flex flex-wrap items-center justify-between gap-2"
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
        <div className="mb-2.5 min-h-[36px] rounded-[10px] bg-[var(--simple-accent-soft)] px-3.5 py-1.5 flex items-center justify-between gap-3">
          <p className="text-[12px] text-[var(--simple-ink-2)] truncate">
            登录 Tako 账号后即可自动接入客户端，按量计费、不绑月度订阅。
          </p>
          <button
            type="button"
            onClick={onOAuthLogin}
            className="tako-btn-press h-6 px-2.5 -mr-1.5 rounded-[6px] text-[12px] font-semibold text-[var(--simple-accent-text)] hover:bg-[var(--simple-hover)] cursor-pointer shrink-0 whitespace-nowrap"
          >
            立即登录
          </button>
        </div>
      )}

      {/* 1. Minimal Frameless Page Header Row (flush left & right with Stage edges) */}
      <div className="flex items-center justify-between gap-2 min-h-[28px]">
        <div className="flex items-center gap-1.5 min-w-0">
          <h1 className="text-[15px] font-semibold tracking-[-0.015em] text-[var(--simple-ink-1)] whitespace-nowrap">
            {wbInstalled ? "主力工作台" : "快速开始"}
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

      {/* 2. L1 Stage — Sole Elevated Surface (Shared 248px / 288px Right Axis) */}
      {wbInstalled && agyApp && wbApp ? (
        <section
          data-testid="simple-dual-hero-grid"
          className="tako-simple-stage mt-2.5 rounded-[14px] grid grid-cols-1 min-[640px]:grid-cols-[1fr_248px] min-[780px]:grid-cols-[1fr_288px]"
        >
          {/* Ambient glow strictly limited to primary Antigravity corner */}
          <div
            aria-hidden="true"
            className="pointer-events-none absolute -top-20 -left-16 h-64 w-64 rounded-full"
            style={{
              background:
                "radial-gradient(closest-side, var(--simple-accent-glow), transparent)",
            }}
          />
          {renderAntigravityPane(agyApp, false)}
          {renderWorkBuddyPane(wbApp)}
        </section>
      ) : (
        agyApp && renderAntigravityPane(agyApp, true)
      )}

      {/* 3. L2 Coaxial Soft Well — Tako Super MCP & Specialty Clients (0px-aligned 5 vertical axes with L1) */}
      <div
        data-testid="simple-middle-well"
        className="tako-simple-well mt-3.5 rounded-[14px] overflow-hidden grid grid-cols-1 min-[640px]:grid-cols-[1fr_248px] min-[780px]:grid-cols-[1fr_288px]"
      >
        {/* L2 Left Pane: Tako Super MCP (5 centered soft tiles flush with title left & switch right) */}
        <section
          data-testid="simple-mcp-card"
          aria-label="Tako 超级 MCP"
          className="px-4 min-[780px]:px-5 py-4 flex flex-col justify-between min-w-0"
        >
          <div>
            <div className="flex items-center justify-between gap-2 min-h-[24px]">
              <div className="flex items-center gap-1.5 min-w-0">
                <Sparkles
                  className="h-3.5 w-3.5 text-[var(--simple-accent-text)] shrink-0"
                  strokeWidth={2}
                />
                <h2 className="text-[14px] font-semibold tracking-[-0.01em] text-[var(--simple-ink-1)] truncate">
                  Tako 超级 MCP
                </h2>
                <span className="text-[12px] text-[var(--simple-ink-3)] tabular-nums shrink-0 whitespace-nowrap ml-0.5">
                  {superMcpOn ? `${mcpEnabledCount}/5 已开启` : "已关闭"}
                </span>
              </div>

              <div className="flex items-center gap-2.5 shrink-0">
                {onOpenMcpDetail && (
                  <button
                    type="button"
                    data-testid="simple-open-mcp-center"
                    onClick={() => onOpenMcpDetail()}
                    className="text-[12px] font-medium text-[var(--simple-ink-3)] hover:text-[var(--simple-accent-text)] inline-flex items-center gap-0.5 transition-colors cursor-pointer whitespace-nowrap"
                  >
                    <span>体验与配置</span>
                    <ChevronRight className="h-3.5 w-3.5" />
                  </button>
                )}

                <button
                  type="button"
                  role="switch"
                  aria-label="画图与联网开关"
                  aria-checked={superMcpOn}
                  disabled={savingMcp}
                  onClick={onToggleSimpleMcp}
                  title={
                    superMcpOn
                      ? "一键关闭全部 5 项 Tako 超级 MCP 能力"
                      : "一键开启全部 5 项 Tako 超级 MCP 能力"
                  }
                  className={`relative w-7 h-4 rounded-full transition-colors cursor-pointer disabled:opacity-50 shrink-0 ${
                    superMcpOn
                      ? "bg-[var(--accent)]"
                      : "bg-[var(--border-strong)]"
                  }`}
                >
                  <span
                    className={`absolute top-[2px] left-[2px] h-3 w-3 rounded-full bg-white shadow-xs transition-transform duration-150 ${
                      superMcpOn ? "translate-x-3" : "translate-x-0"
                    }`}
                  />
                </button>
              </div>
            </div>

            <p className="mt-1 text-[12px] text-[var(--simple-ink-2)] truncate">
              让客户端直接画图、做视频、配音、联网搜索和专家会诊
            </p>
          </div>

          <div className="mt-3.5 grid grid-cols-5 gap-1.5 min-[780px]:gap-2">
            {SIMPLE_MCP_CAPABILITIES.map(
              ({ key, title, hint, detail, Icon }, idx) => {
                const enabled = Boolean(mcpConfig?.[key]);
                const individuallyOff = superMcpOn && !enabled;
                return (
                  <button
                    key={key}
                    type="button"
                    data-testid={`simple-mcp-cap-${key}`}
                    data-off={!superMcpOn ? "true" : undefined}
                    onClick={() => onOpenMcpDetail?.(key)}
                    title={`${title}：${detail}（点击查看效果演示与单独开关）`}
                    style={{ transitionDelay: `${idx * 20}ms` }}
                    className={`group tako-simple-cap-tile rounded-[10px] px-1 py-2.5 flex flex-col items-center text-center min-w-0 cursor-pointer ${
                      !superMcpOn
                        ? "opacity-45 grayscale hover:opacity-80 hover:grayscale-0"
                        : individuallyOff
                          ? "opacity-65 hover:opacity-100"
                          : ""
                    }`}
                  >
                    <span className="relative grid h-7 w-7 place-items-center rounded-[8px] bg-[var(--simple-inset)] text-[var(--simple-ink-2)] transition-colors duration-150 group-hover:bg-[var(--simple-accent-soft)] group-hover:text-[var(--simple-accent-text)] shrink-0">
                      <Icon className="h-[15px] w-[15px]" strokeWidth={1.85} />
                      {individuallyOff && (
                        <span
                          aria-label="单项未开启"
                          className="absolute -top-0.5 -right-0.5 h-1.5 w-1.5 rounded-full border border-[var(--simple-ink-3)] bg-[var(--simple-stage)]"
                        />
                      )}
                    </span>
                    <span className="mt-2 w-full text-[12px] font-medium text-[var(--simple-ink-1)] truncate leading-snug">
                      {title}
                    </span>
                    <span className="w-full text-[10.5px] text-[var(--simple-ink-3)] truncate leading-snug">
                      {individuallyOff ? "未开启" : hint}
                    </span>
                  </button>
                );
              },
            )}
          </div>
        </section>

        {/* L2 Right Pane: Specialty Clients List (0px-aligned with WorkBuddy above & Usage card below) */}
        {specialtyApps.length > 0 && (
          <section
            data-testid="simple-specialty-dock"
            aria-label="其他客户端"
            className="px-4 min-[780px]:px-5 py-4 tako-simple-split-l flex flex-col justify-between min-w-0"
          >
            <div>
              <div className="flex items-center justify-between gap-2 min-h-[24px]">
                <div className="flex items-center gap-1.5 min-w-0">
                  <h2 className="text-[12.5px] font-medium text-[var(--simple-ink-2)] truncate">
                    其他客户端
                  </h2>
                  <span
                    title="Antigravity 已内置 Claude 5.5，以下专用客户端按需单独开启"
                    className="text-[var(--simple-ink-3)] hover:text-[var(--simple-ink-2)] inline-flex items-center cursor-help shrink-0"
                  >
                    <Info className="h-3.5 w-3.5" />
                  </span>
                </div>
              </div>

              <div className="mt-2 flex flex-col gap-0.5">
                {specialtyApps.map((app) => renderQuietClientRow(app))}

                {showMoreApps && moreApps.length > 0 && (
                  <div className="tako-view-enter flex flex-col gap-0.5">
                    {moreApps.map((app) => renderQuietClientRow(app))}
                  </div>
                )}
              </div>
            </div>

            {moreApps.length > 0 && (
              <button
                type="button"
                data-testid="simple-toggle-more-apps"
                onClick={() => setShowMoreApps((prev) => !prev)}
                className="tako-simple-row mt-1.5 h-7 px-2 -mx-2 rounded-[8px] text-[12px] font-normal text-[var(--simple-ink-3)] hover:text-[var(--simple-ink-2)] inline-flex items-center gap-1.5 cursor-pointer whitespace-nowrap self-start"
              >
                {showMoreApps ? (
                  <Minus className="h-3.5 w-3.5 shrink-0" />
                ) : (
                  <Plus className="h-3.5 w-3.5 shrink-0" />
                )}
                <span>
                  {showMoreApps
                    ? "收起更多客户端"
                    : `更多客户端 (${moreApps.length})`}
                </span>
                {!showMoreApps && moreAppsUpdatableCount > 0 && (
                  <span className="h-1.5 w-1.5 rounded-full bg-[var(--accent)] shrink-0" />
                )}
              </button>
            )}
          </section>
        )}
      </div>

      {/* 4. L3 Coaxial Utility & Usage Cards (No mt-auto chasm — grounded, structured 3-card row) */}
      <section
        data-testid="simple-bottom-row"
        aria-label="常用辅助与用量"
        className={`mt-3.5 grid grid-cols-1 gap-3 ${
          showGrowthStrip
            ? "min-[640px]:grid-cols-[1fr_248px] min-[780px]:grid-cols-[1fr_288px]"
            : ""
        }`}
      >
        {/* Left Pair (Coaxial with Antigravity & MCP): Chinese UI + Website Hosting */}
        <div className="grid grid-cols-1 min-[460px]:grid-cols-2 gap-3 min-w-0">
          {/* Card 1: Chinese UI */}
          <div
            data-testid="simple-util-chinese"
            className="tako-simple-well rounded-[14px] px-4 min-[780px]:px-5 py-3.5 flex flex-col justify-between gap-2.5 min-w-0"
          >
            <div className="flex items-center justify-between gap-2 min-w-0">
              <div className="flex items-center gap-2.5 min-w-0">
                <span className="grid h-7 w-7 place-items-center rounded-[8px] bg-[var(--simple-accent-soft)] text-[var(--simple-accent-text)] shrink-0">
                  <Languages className="h-[15px] w-[15px]" strokeWidth={1.9} />
                </span>
                <span className="text-[13.5px] font-semibold tracking-[-0.01em] text-[var(--simple-ink-1)] truncate">
                  中文界面
                </span>
              </div>

              <button
                type="button"
                role="switch"
                aria-label="中文界面开关"
                aria-checked={chineseEnabled}
                disabled={togglingChineseUi}
                onClick={onToggleMainChineseUi}
                title="自动汉化客户端菜单与系统提示"
                className={`relative w-7 h-4 rounded-full transition-colors cursor-pointer disabled:opacity-50 shrink-0 ${
                  chineseEnabled
                    ? "bg-[var(--accent)]"
                    : "bg-[var(--border-strong)]"
                }`}
              >
                <span
                  className={`absolute top-[2px] left-[2px] h-3 w-3 rounded-full bg-white shadow-xs transition-transform duration-150 ${
                    chineseEnabled ? "translate-x-3" : "translate-x-0"
                  }`}
                />
              </button>
            </div>

            <div className="flex items-center justify-between gap-2 min-w-0">
              <span className="text-[11.5px] text-[var(--simple-ink-3)] truncate">
                自动汉化菜单与提示
              </span>
              <span
                className={`inline-flex items-center gap-1 text-[11px] font-medium shrink-0 whitespace-nowrap ${
                  chineseEnabled
                    ? "text-[var(--success)]"
                    : "text-[var(--simple-ink-3)]"
                }`}
              >
                <span
                  className={`h-1.5 w-1.5 rounded-full ${
                    chineseEnabled
                      ? "bg-[var(--success)]"
                      : "bg-[var(--simple-ink-3)]/50"
                  }`}
                />
                <span>{chineseEnabled ? "已开启" : "已关闭"}</span>
              </span>
            </div>
          </div>

          {/* Card 2: Website Hosting */}
          <button
            type="button"
            data-testid="simple-util-webpage"
            onClick={onOpenWebPage}
            title="把对话生成的网页作品一键发布成在线链接"
            className="group tako-simple-well tako-simple-well-interactive rounded-[14px] px-4 min-[780px]:px-5 py-3.5 flex flex-col justify-between gap-2.5 min-w-0 cursor-pointer text-left"
          >
            <div className="flex items-center justify-between gap-2 min-w-0 w-full">
              <div className="flex items-center gap-2.5 min-w-0">
                <span className="grid h-7 w-7 place-items-center rounded-[8px] bg-[var(--success-soft)] text-[var(--success)] shrink-0">
                  <Globe2 className="h-[15px] w-[15px]" strokeWidth={1.9} />
                </span>
                <span className="text-[13.5px] font-semibold tracking-[-0.01em] text-[var(--simple-ink-1)] truncate">
                  网页托管
                </span>
              </div>

              <span className="inline-flex items-center gap-0.5 text-[11.5px] font-medium text-[var(--simple-ink-2)] group-hover:text-[var(--simple-accent-text)] transition-colors shrink-0 whitespace-nowrap tabular-nums">
                <span>{siteCount > 0 ? `${siteCount} 站点` : "去发布"}</span>
                <ChevronRight className="h-3.5 w-3.5 text-[var(--simple-ink-3)] group-hover:text-[var(--simple-accent-text)] transition-transform duration-150 group-hover:translate-x-0.5 shrink-0" />
              </span>
            </div>

            <div className="text-[11.5px] text-[var(--simple-ink-3)] truncate w-full">
              对话网页一键发布上线
            </div>
          </button>
        </div>

        {/* Card 3 (Right Axis — 0px aligned with WorkBuddy & Other Clients): Today Usage & Referral */}
        {showGrowthStrip && (
          <div
            data-testid="simple-growth-strip"
            className="tako-simple-well relative overflow-hidden rounded-[14px] px-4 min-[780px]:px-5 py-3.5 flex flex-col justify-between gap-2.5 min-w-0"
          >
            <div
              aria-hidden="true"
              className="pointer-events-none absolute -top-12 -right-10 h-32 w-32 rounded-full opacity-70"
              style={{
                background:
                  "radial-gradient(closest-side, var(--simple-accent-glow), transparent)",
              }}
            />

            <div className="relative flex items-center justify-between gap-2 min-w-0">
              <div className="flex items-baseline gap-2 min-w-0 tabular-nums">
                <span className="text-[11.5px] font-medium text-[var(--simple-ink-3)] shrink-0 whitespace-nowrap">
                  今日用量
                </span>
                <strong className="text-[15px] font-semibold tracking-[-0.01em] text-[var(--simple-ink-1)] truncate">
                  {usage ? formatUsd(usage.todayConsumeUsd) : "$0.00"}
                </strong>
                {referral && referral.stats.currentMonthRebateUsd > 0 && (
                  <span className="text-[11px] font-medium text-[var(--success)] shrink-0">
                    +{formatUsd(referral.stats.currentMonthRebateUsd)}
                  </span>
                )}
              </div>

              <button
                type="button"
                onClick={onHideGrowthCard}
                title="暂时收起"
                aria-label="暂时收起邀请条"
                className="h-6 w-6 -mr-1 rounded-[6px] text-[var(--simple-ink-3)] hover:text-[var(--simple-ink-1)] hover:bg-[var(--simple-hover)] inline-flex items-center justify-center cursor-pointer transition-colors shrink-0"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>

            <div className="relative flex items-center justify-between gap-2 min-w-0">
              <button
                type="button"
                onClick={() => void handleCopyInvite()}
                className="tako-btn-press h-7 px-2.5 rounded-[7px] bg-[var(--simple-accent-soft)] hover:bg-[var(--accent)] text-[var(--simple-accent-text)] hover:text-white text-[12px] font-medium inline-flex items-center gap-1.5 transition-colors cursor-pointer whitespace-nowrap shrink-0"
              >
                <Gift className="h-3.5 w-3.5 shrink-0" strokeWidth={1.9} />
                <span>邀请好友</span>
              </button>

              <button
                type="button"
                data-testid="simple-growth-detail-btn"
                onClick={() => onOpenGrowth(canPoster)}
                className="text-[12px] font-medium text-[var(--simple-ink-2)] hover:text-[var(--simple-ink-1)] inline-flex items-center gap-0.5 transition-colors cursor-pointer whitespace-nowrap shrink-0"
              >
                <span>{canPoster ? "查看海报" : "用量详情"}</span>
                <ChevronRight className="h-3.5 w-3.5 text-[var(--simple-ink-3)]" />
              </button>
            </div>
          </div>
        )}
      </section>

      {/* 5. Model Selection Guide Modal (Portaled to body so backdrop always covers full viewport) */}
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
              className="tako-modal-enter w-full max-w-[492px] rounded-[16px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden"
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
                      className="h-[30px] w-[30px] rounded-[7px] mt-0.5 shrink-0"
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
                          {item.title}
                        </span>
                        <span className="text-[11px] font-mono text-[var(--text-muted)] tabular-nums shrink-0 whitespace-nowrap">
                          {item.price}
                        </span>
                      </div>
                      <div className="mt-1.5 flex flex-wrap items-center gap-1">
                        {item.models.map((m) => (
                          <span
                            key={m}
                            className="inline-flex items-center rounded-[5px] border border-[var(--accent-border)]/70 bg-[var(--bg-card)]/90 px-1.5 py-[2px] text-[10.5px] font-medium leading-none text-[var(--accent)] whitespace-nowrap"
                          >
                            {m}
                          </span>
                        ))}
                      </div>
                      <p className="mt-1.5 text-[12px] leading-[18px] text-[var(--text-secondary)]">
                        {item.desc}
                      </p>
                    </div>
                  </div>
                ))}

                <div className="pt-1 flex flex-wrap items-center justify-between gap-2 text-[11.5px] text-[var(--text-muted)]">
                  <span>以上费用为单次常规对话参考估算，实际按量计费。</span>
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
