import { useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import {
  ArrowUpCircle,
  Building2,
  ChevronRight,
  Download,
  ExternalLink,
  FileText,
  Gift,
  HelpCircle,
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
  formatRebatePercent,
  formatUsd,
  isEnterpriseAccount,
  isTokenUnlimited,
  normalizeOrigin,
  resolveEnterpriseRemainUsd,
} from "../lib/growth";
import { AppBrandIcon } from "./BrandIcons";
import type { McpToolKey } from "./McpInlineTheater";
import {
  APP_DISPLAY_NAMES,
  ToggleSwitch,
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
  busyApps: Partial<Record<AppId, boolean>>;
  cancellingApps?: Partial<Record<AppId, boolean>>;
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
  onUpdateAllClients?: () => void;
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

interface SimpleClientRowMeta {
  appId: AppId;
  badge?: { text: string; tone: "accent" | "muted" };
  subtitle: string;
  tier?: SimpleModelTier;
  cardTestId: string;
  launchTestId: string;
  shortcut?: string;
  isPrimary?: boolean;
}

const SIMPLE_CLIENT_ROWS: SimpleClientRowMeta[] = [
  {
    appId: "antigravity",
    badge: { text: "主力推荐", tone: "accent" },
    subtitle: "日常聊天、读长文档与写代码首选 · 内置 Gemini / Claude 最新主力",
    tier: "gemini",
    cardTestId: "simple-hero-gemini",
    launchTestId: "simple-launch-gemini",
    shortcut: "1",
    isPrimary: true,
  },
  {
    appId: "workbuddy",
    badge: { text: "全能办公", tone: "muted" },
    subtitle: "三家顶尖模型一站切换 · 默认 Gemini / Claude / GPT 最新主力",
    cardTestId: "simple-workbuddy-bar",
    launchTestId: "simple-launch-workbuddy",
  },
  {
    appId: "dsh-tako",
    badge: { text: "轻量原生", tone: "muted" },
    subtitle: "国产轻量对话客户端 · 内置联网与 DeepSeek 全系模型",
    cardTestId: "simple-client-card-dsh-tako",
    launchTestId: "simple-launch-dsh-tako",
  },
  {
    appId: "claude",
    subtitle: "Anthropic 原生桌面端 · 细腻写作与长文分析 · 默认 Claude 最新主力",
    tier: "claude",
    cardTestId: "simple-secondary-claude",
    launchTestId: "simple-launch-claude",
    shortcut: "2",
  },
  {
    appId: "codex",
    badge: { text: "仅科研", tone: "muted" },
    subtitle: "硬核数学推导与论文复现 · 默认 GPT 最新主力",
    tier: "gpt",
    cardTestId: "simple-tertiary-gpt",
    launchTestId: "simple-launch-gpt",
    shortcut: "3",
  },
];

type ModelLabelMap = Partial<Record<AppId, string[]>>;

const PREVIEW_MODEL_LABELS: ModelLabelMap = {
  antigravity: [
    "Gemini 4 Neon",
    "Gemini 4 Carbon",
    "Gemini 4 Hydrogen",
    "Claude Opus 5.5",
    "Claude Sonnet 5.5",
    "Claude Haiku 5.5",
  ],
  claude: [
    "Claude Opus 5.5",
    "Claude Sonnet 5.5",
    "Claude Haiku 5.5",
    "GPT-6.3 Astra",
    "GPT-6.2 Sol",
    "GPT-6.1 Terra",
    "GPT-6 Luna",
    "Gemini 4 Neon",
    "Gemini 4 Carbon",
    "Gemini 4 Hydrogen",
  ],
  codex: [
    "GPT-6.3 Astra",
    "GPT-6.2 Sol",
    "GPT-6.1 Terra",
    "GPT-6 Luna",
    "Claude Opus 5.5",
    "Claude Sonnet 5.5",
    "Claude Haiku 5.5",
    "Gemini 4 Neon",
    "Gemini 4 Carbon",
    "Gemini 4 Hydrogen",
  ],
  workbuddy: [
    "Gemini 4 Neon",
    "Gemini 4 Carbon",
    "Gemini 4 Hydrogen",
    "GPT-6.3 Astra",
    "GPT-6.2 Sol",
    "GPT-6.1 Terra",
    "GPT-6 Luna",
    "Claude Opus 5.5",
    "Claude Sonnet 5.5",
    "Claude Haiku 5.5",
  ],
};

function isPreviewMode(): boolean {
  return (
    typeof window !== "undefined" &&
    !("__TAURI_INTERNALS__" in window) &&
    new URLSearchParams(window.location.search).has("preview")
  );
}

function familyLabels(
  labels: string[] | undefined,
  family: SimpleModelTier,
): string[] {
  if (!labels) return [];
  const pattern =
    family === "gpt"
      ? /^gpt[\s-]/i
      : family === "claude"
        ? /^claude[\s-]/i
        : /^gemini[\s-]/i;
  return labels.filter((label) => pattern.test(label.trim()));
}

function buildDynamicSubtitles(
  labels: ModelLabelMap,
): Partial<Record<AppId, string>> {
  const first = (appId: AppId, family: SimpleModelTier) =>
    familyLabels(labels[appId], family)[0];
  const gemini =
    first("antigravity", "gemini") ?? first("workbuddy", "gemini");
  const claude =
    first("claude", "claude") ?? first("antigravity", "claude");
  const gpt = first("codex", "gpt") ?? first("claude", "gpt");

  const out: Partial<Record<AppId, string>> = {};
  if (gemini && claude) {
    out.antigravity = `日常聊天、读长文档与写代码首选 · 内置 ${gemini} / ${claude}`;
  }
  if (gemini && claude && gpt) {
    out.workbuddy = `三家顶尖模型一站切换 · 默认 ${gemini} / ${claude} / ${gpt}`;
  }
  if (claude) {
    out.claude = `Anthropic 原生桌面端 · 细腻写作与长文分析 · 默认 ${claude}`;
  }
  if (gpt) {
    out.codex = `硬核数学推导与论文复现 · 默认 ${gpt}`;
  }
  return out;
}

function buildModelGuideItems(labels: ModelLabelMap): {
  id: SimpleModelTier | "workbuddy" | "deepseek";
  appId: AppId;
  title: string;
  models: string[];
  desc: string;
  price: string;
  recommended?: boolean;
}[] {
  const fallback = (list: string[], defaults: string[]) =>
    list.length > 0 ? list : defaults;
  const agyGemini = fallback(familyLabels(labels.antigravity, "gemini"), [
    "Gemini 最新主力",
  ]);
  const agyClaude = fallback(familyLabels(labels.antigravity, "claude"), [
    "Claude 最新主力",
  ]);
  const wbGemini = fallback(familyLabels(labels.workbuddy, "gemini"), [
    "Gemini 最新主力",
  ]);
  const wbClaude = fallback(familyLabels(labels.workbuddy, "claude"), [
    "Claude 最新主力",
  ]);
  const wbGpt = fallback(familyLabels(labels.workbuddy, "gpt"), [
    "GPT 最新主力",
  ]);
  const claudeOwn = fallback(familyLabels(labels.claude, "claude"), [
    "Claude 最新主力",
  ]);
  const gptOwn = fallback(
    familyLabels(labels.codex, "gpt").length > 0
      ? familyLabels(labels.codex, "gpt")
      : familyLabels(labels.claude, "gpt"),
    ["GPT 最新主力"],
  );

  return [
    {
      id: "gemini",
      appId: "antigravity",
      title: "主力首选 · Google Antigravity",
      models: [
        `${agyGemini[0]}（默认）`,
        ...agyGemini.slice(1),
        ...agyClaude.slice(0, 2),
        "3.1 Flash Image",
      ],
      desc: "已同时内置 Gemini 全系与 Claude 主力模型；日常办公、读 PDF 长文档、看图与常规编程直接用它就够了。",
      price: "约 ¥0.02 / 次",
      recommended: true,
    },
    {
      id: "workbuddy",
      appId: "workbuddy",
      title: "三家全能 · WorkBuddy",
      models: [
        `${wbGemini[0]}（默认）`,
        ...wbClaude.slice(0, 2),
        ...wbGpt.slice(0, 2),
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
      models: [`${claudeOwn[0]}（默认）`, ...claudeOwn.slice(1, 3)],
      desc: "Antigravity 已可直接调用 Claude 主力模型；仅在习惯 Anthropic 原生桌面端或独立工作流时按需开启。",
      price: "约 ¥0.08 / 次",
    },
    {
      id: "gpt",
      appId: "codex",
      title: "仅科研考虑 · Codex（GPT）",
      models: [`${gptOwn[0]}（默认）`, ...gptOwn.slice(1, 4)],
      desc: "硬核数学推导、理论验证与论文复现等特定科研场景；其余日常与开发场景不推荐。",
      price: "约 ¥0.10 / 次",
    },
  ];
}

export function SimpleOverviewPanel({
  dashboard,
  loading,
  busyApps,
  cancellingApps = {},
  needsRestart = {},
  updatesMap = {},
  installProgress = {},
  checkingUpdates = false,
  selfUpdateSummary,
  savingMcp = false,
  mcpEnabledCount = 0,
  growthSummary,
  onLaunchModelClient,
  onLaunchApp,
  onCloseApp,
  onRestartApp,
  onInstallApp,
  onUpdateAllClients,
  onCancelInstall,
  onCheckUpdates,
  onInstallSelfUpdate,
  onOpenChangelog,
  onToggleSimpleMcp,
  onOpenMcpDetail,
  onOpenGrowth,
  onHideGrowthCard,
  onOpenModelSquare,
  onOpenParetoBoard,
  onOAuthLogin,
  onNotify,
}: SimpleOverviewPanelProps) {
  const [showGuide, setShowGuide] = useState(false);
  const [modelLabels, setModelLabels] = useState<ModelLabelMap>({});

  // Subtitles and the model guide follow the live cloud catalog so Simple Mode
  // never advertises a stale version after the server ships a new flagship.
  useEffect(() => {
    if (!dashboard?.account.loggedIn) {
      setModelLabels(isPreviewMode() ? PREVIEW_MODEL_LABELS : {});
      return;
    }
    let cancelled = false;
    const targets: AppId[] = ["antigravity", "workbuddy", "claude", "codex"];
    void Promise.all(
      targets.map(async (appId) => {
        try {
          const response = await api.listClientModels(appId);
          const labels = response.models
            .filter((model) => model.visible)
            .map((model) => model.displayName)
            .filter(Boolean);
          return [appId, labels] as const;
        } catch {
          return [appId, [] as string[]] as const;
        }
      }),
    ).then((entries) => {
      if (cancelled) return;
      const next: ModelLabelMap = {};
      for (const [appId, labels] of entries) {
        next[appId] = labels;
      }
      const allEmpty = entries.every(([, labels]) => labels.length === 0);
      setModelLabels(allEmpty && isPreviewMode() ? PREVIEW_MODEL_LABELS : next);
    });
    return () => {
      cancelled = true;
    };
  }, [
    dashboard?.account.loggedIn,
    dashboard?.account.activeKeyId,
    dashboard?.state.uiMode,
  ]);

  const dynamicSubtitles = useMemo(
    () => buildDynamicSubtitles(modelLabels),
    [modelLabels],
  );
  const guideItems = useMemo(
    () => buildModelGuideItems(modelLabels),
    [modelLabels],
  );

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

  const visibleEntries = SIMPLE_CLIENT_ROWS.filter(
    (meta) => meta.appId !== "workbuddy" || wbInstalled,
  )
    .map((meta) => ({
      meta,
      app: appsById.get(meta.appId),
    }))
    .filter((entry): entry is { meta: SimpleClientRowMeta; app: AppSnapshot } =>
      Boolean(entry.app),
    );

  const visibleGuideItems = guideItems.filter(
    (item) => item.id !== "workbuddy" || wbInstalled,
  );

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
  const updatingAppsCount = allApps.filter(
    (a) => Boolean(busyApps[a.id]) || Boolean(installProgress[a.id]),
  ).length;
  const batchUpdateBusy = updatingAppsCount > 0;

  const usage = growthSummary?.usage ?? null;
  const referral = growthSummary?.referral ?? null;
  const isEnterprise = isEnterpriseAccount(dashboard?.account, growthSummary);
  const enterpriseUnlimited = isEnterprise && isTokenUnlimited(dashboard?.account, usage);
  const enterpriseRemainUsd = isEnterprise
    ? resolveEnterpriseRemainUsd(dashboard?.account, usage)
    : null;
  const growthUnsupported = Boolean(
    growthSummary?.supported === false ||
      (growthSummary === null && dashboard?.account.growthSupported === false),
  );
  const rebateRateText =
    referral && referral.program.rebateRateBps > 0
      ? formatRebatePercent(referral.program.rebateRateBps)
      : "5%";
  const mcpState = dashboard?.state.mcp;
  const activeMcpLabels = mcpState
    ? [
        mcpState.image ? "画图" : null,
        mcpState.video ? "视频" : null,
        mcpState.audio ? "语音音乐" : null,
        mcpState.search ? "联网搜索" : null,
        mcpState.consult ? "多模型会诊" : null,
      ].filter((label): label is string => Boolean(label))
    : [];
  const mcpSummaryText =
    mcpEnabledCount === 0
      ? "画图 · 视频 · 语音音乐 · 联网搜索 · 多模型会诊（开启即自动同步）"
      : mcpEnabledCount >= 5
        ? "画图 · 视频 · 语音音乐 · 联网搜索 · 多模型会诊 · 已同步至客户端"
        : `已开启 ${activeMcpLabels.join(" · ")} · 点右侧查看全部 5 项能力`;
  const showGrowthStrip = Boolean(
    loggedIn &&
      !(isEnterprise && growthUnsupported) &&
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
      onNotify(`邀请链接已复制，被邀请人充值即可享 ${rebateRateText} 永久返利`);
    } else {
      onOpenGrowth(false);
    }
  };

  if (loading && !dashboard) {
    return (
      <div
        data-testid="simple-overview-panel"
        data-layout="loading"
        className="tako-page-overview flex flex-col"
      >
        <div className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] p-6 text-center text-[13px] text-[var(--text-secondary)]">
          正在读取本机客户端与配置...
        </div>
      </div>
    );
  }

  return (
    <div
      data-testid="simple-overview-panel"
      data-layout="list"
      className="tako-page-overview flex flex-col"
    >
      {/* Quiet Top Notification Strips (Self-Update / Guest Login) */}
      {selfUpdateActive && selfUpdateSummary && (
        <div
          data-testid="simple-self-update-banner"
          className="rounded-[12px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/80 px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2.5"
        >
          <div className="flex items-center gap-2 min-w-0">
            <ArrowUpCircle className="h-4 w-4 text-[var(--accent)] shrink-0" />
            <div className="text-[12.5px] font-medium text-[var(--text-primary)] truncate">
              {selfUpdateSummary.status === "downloading"
                ? `正在下载 Tako Switch v${selfUpdateSummary.version ?? ""}（${Math.round(selfUpdateSummary.percent ?? 0)}%）`
                : selfUpdateSummary.status === "installing"
                  ? "正在安装新版本，完成后将自动重启..."
                  : `Tako Switch ${selfUpdateSummary.version ? formatVersion(selfUpdateSummary.version) : "新版本"} 可更新`}
            </div>
          </div>
          {selfUpdateSummary.status === "available" && (
            <div className="flex items-center gap-1.5 shrink-0">
              {onOpenChangelog && (
                <button
                  type="button"
                  onClick={onOpenChangelog}
                  className="h-7 px-2.5 rounded-[7px] border border-[var(--accent-border)] bg-[var(--bg-card)]/90 hover:bg-[var(--bg-card)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer"
                >
                  <FileText className="h-3 w-3 shrink-0" />
                  <span>更新日志</span>
                </button>
              )}
              {onInstallSelfUpdate && (
                <button
                  type="button"
                  data-testid="simple-install-self-update"
                  onClick={onInstallSelfUpdate}
                  className="h-7 px-2.5 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium cursor-pointer"
                >
                  立即更新
                </button>
              )}
            </div>
          )}
        </div>
      )}

      {!loggedIn && (
        <div
          data-testid="simple-login-banner"
          className="rounded-[12px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/65 px-3.5 py-2.5 flex items-center justify-between gap-3"
        >
          <span className="text-[12.5px] text-[var(--text-primary)] truncate">
            登录 Tako 账号后，点右侧「打开」即可自动完成配置并开始使用
          </span>
          <button
            type="button"
            onClick={onOAuthLogin}
            className="tako-btn-press h-7 px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium cursor-pointer whitespace-nowrap shrink-0"
          >
            立即登录
          </button>
        </div>
      )}

      {/* Primary Section: Desktop Client Launcher List (Developer-page inspired, beginner-focused) */}
      <section
        data-testid="simple-client-list"
        aria-label="桌面客户端"
        className="flex flex-col gap-2 min-w-0"
      >
        <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5 px-0.5 min-w-0">
          <div className="flex items-center flex-wrap gap-1.5 min-w-0">
            <h1 className="text-[13px] font-semibold text-[var(--text-primary)] shrink-0">
              桌面客户端
            </h1>
            <button
              type="button"
              data-testid="simple-open-guide"
              onClick={() => setShowGuide(true)}
              className="h-6 px-2.5 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0"
            >
              <HelpCircle className="h-3 w-3 text-[var(--accent)] shrink-0" />
              <span>怎么选</span>
            </button>
          </div>

          <div className="flex items-center gap-1.5 shrink-0">
            <button
              type="button"
              data-testid="simple-open-model-square"
              onClick={onOpenModelSquare}
              title="查看推荐模型与单价"
              className="h-6 px-2.5 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0"
            >
              <LayoutGrid className="h-3 w-3 text-[var(--accent)] shrink-0" />
              <span>模型广场</span>
            </button>

            {onUpdateAllClients && updatableAppsCount > 0 && (
              <button
                type="button"
                data-testid="simple-update-all-clients"
                disabled={batchUpdateBusy || checkingUpdates}
                onClick={onUpdateAllClients}
                title={
                  batchUpdateBusy
                    ? `正在更新 ${updatingAppsCount} 个客户端`
                    : `更新 ${updatableAppsCount} 个可升级的桌面客户端`
                }
                className="h-6 px-2.5 rounded-full border border-[var(--accent-border)] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60 shrink-0"
              >
                {batchUpdateBusy ? (
                  <Loader2 className="h-3 w-3 animate-spin shrink-0" />
                ) : (
                  <ArrowUpCircle className="h-3 w-3 shrink-0" />
                )}
                <span className="tabular-nums">
                  {batchUpdateBusy
                    ? `更新中 ${updatingAppsCount}`
                    : "一键更新所有客户端"}
                </span>
              </button>
            )}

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
                className={`h-6 px-2.5 rounded-full border text-[11px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60 shrink-0 ${
                  totalUpdateCount > 0
                    ? "border-[var(--accent-border)] bg-[var(--accent-soft)] text-[var(--accent)] hover:bg-[var(--accent-border)]"
                    : "border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
              >
                {checkingUpdates ? (
                  <RefreshCw className="h-3 w-3 animate-spin shrink-0" />
                ) : totalUpdateCount > 0 ? (
                  <span className="h-1.5 w-1.5 rounded-full bg-[var(--accent)] shrink-0" />
                ) : (
                  <RefreshCw className="h-3 w-3 shrink-0" />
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

        <div className="flex flex-col tako-list-stack">
          {visibleEntries.map(({ meta, app }) => {
            const isBusy = Boolean(busyApps[app.id]);
            const isCancelling = Boolean(cancellingApps[app.id]);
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
                ? "安装中"
                : app.running
                  ? "关闭中"
                  : "打开中"
              : !loggedIn
                ? "登录打开"
                : !app.install.installed
                  ? "一键安装"
                  : meta.isPrimary
                    ? "立即打开"
                    : "打开";

            return (
              <div
                key={app.id}
                data-testid={meta.cardTestId}
                className={`relative tako-card-surface tako-card-lift border shadow-[var(--shadow-card)] ${
                  app.running
                    ? "border-[var(--success-border)] bg-[var(--bg-card)]"
                    : meta.isPrimary
                      ? "border-[var(--accent-border)] bg-[var(--bg-card)]"
                      : "border-[var(--border)] hover:border-[var(--border-strong)] bg-[var(--bg-card)]"
                }`}
                style={
                  meta.isPrimary && !app.running
                    ? { background: "var(--hero-grad)" }
                    : undefined
                }
              >
                <div className="tako-client-row flex items-center justify-between gap-3 min-w-0">
                  {/* Left: Brand Icon + Plain-Language Title & Guidance */}
                  <div
                    className="flex items-center gap-3 min-w-0 flex-1"
                    title={versionText ? `${displayName} ${versionText}` : displayName}
                  >
                    <AppBrandIcon
                      appId={app.id}
                      className="tako-brand-size shrink-0"
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5 flex-wrap min-w-0">
                        <h2 className="text-[14px] font-semibold tracking-[-0.01em] text-[var(--text-primary)] truncate">
                          {displayName}
                        </h2>
                        {meta.badge && (
                          <span
                            className={`inline-flex items-center gap-0.5 text-[10.5px] font-semibold px-1.5 py-0.5 rounded shrink-0 ${
                              meta.badge.tone === "accent"
                                ? "bg-[var(--accent-soft)] text-[var(--accent)]"
                                : "bg-[var(--bg-subtle)] text-[var(--text-secondary)]"
                            }`}
                          >
                            {meta.badge.tone === "accent" && (
                              <Sparkles className="h-2.5 w-2.5 shrink-0" />
                            )}
                            <span>{meta.badge.text}</span>
                          </span>
                        )}
                        {!app.install.installed && (
                          <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-muted)] shrink-0">
                            未安装
                          </span>
                        )}
                        {app.running && (
                          <span
                            className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--success)] shrink-0"
                            title="正在运行"
                          >
                            <span className="tako-live-dot" />
                            <span>运行中</span>
                          </span>
                        )}
                        {hasUpdate && (
                          <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] shrink-0">
                            有更新
                          </span>
                        )}
                      </div>
                      <p className="text-[11.5px] text-[var(--text-secondary)] truncate mt-0.5">
                        {dynamicSubtitles[app.id] ?? meta.subtitle}
                      </p>
                    </div>
                  </div>

                  {/* Right: Optional Per-App Update + Primary Launch CTA */}
                  <div className="flex items-center gap-2 shrink-0">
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
                        className="tako-ctrl-h px-2.5 rounded-[9px] bg-[var(--accent-soft)] hover:bg-[var(--accent-border)] text-[var(--accent)] border border-[var(--accent-border)] text-[12px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap"
                      >
                        <ArrowUpCircle className="h-3.5 w-3.5 shrink-0" />
                        <span>更新</span>
                      </button>
                    )}

                    <div className="w-[98px] min-[820px]:w-[108px] shrink-0 flex items-center justify-end">
                      {progress ? (
                        progress.stage === "downloading" ? (
                          <div className="w-full tako-ctrl-h px-2 rounded-[9px] bg-[var(--accent-soft)] border border-[var(--accent-border)] flex items-center justify-between gap-1 text-[11px] font-medium text-[var(--accent)] tabular-nums">
                            <span className="truncate">
                              {Math.round(progress.percent)}%
                            </span>
                            {onCancelInstall && (
                              <button
                                type="button"
                                data-testid={`simple-cancel-${app.id}`}
                                disabled={isCancelling}
                                onClick={() => onCancelInstall(app.id)}
                                className="px-1 py-0.5 rounded bg-[var(--bg-card)]/80 hover:bg-[var(--bg-card)] text-[var(--text-secondary)] hover:text-[var(--danger)] text-[10.5px] shrink-0 cursor-pointer disabled:opacity-50"
                              >
                                {isCancelling ? "..." : "取消"}
                              </button>
                            )}
                          </div>
                        ) : (
                          <div className="w-full tako-ctrl-h px-2 rounded-[9px] bg-[var(--accent-soft)] border border-[var(--accent-border)] flex items-center justify-center text-[11px] font-medium text-[var(--accent)] tabular-nums truncate">
                            {installStageLabel(progress.stage)}{" "}
                            {Math.round(progress.percent)}%
                          </div>
                        )
                      ) : app.install.installed &&
                        restartRequired &&
                        onRestartApp ? (
                        <button
                          type="button"
                          data-testid={`simple-restart-${app.id}`}
                          disabled={isBusy}
                          onClick={() => onRestartApp(app.id)}
                          title={`重启 ${displayName} 使最新配置生效`}
                          className="w-full tako-ctrl-h rounded-[9px] text-[12px] font-medium inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60 whitespace-nowrap"
                          style={{
                            backgroundColor: "var(--warning-soft)",
                            color: "var(--warning)",
                          }}
                        >
                          <RotateCw
                            className={`h-3.5 w-3.5 shrink-0 ${
                              isBusy ? "animate-spin" : ""
                            }`}
                          />
                          <span>重启生效</span>
                        </button>
                      ) : app.install.installed &&
                        app.running &&
                        onCloseApp ? (
                        <button
                          type="button"
                          data-testid={`simple-close-${app.id}`}
                          disabled={isBusy}
                          onClick={() => onCloseApp(app.id)}
                          title={`关闭 ${displayName}`}
                          className="w-full tako-ctrl-h rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] text-[12px] font-medium inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60 whitespace-nowrap"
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
                          data-testid={meta.launchTestId}
                          disabled={isBusy}
                          onClick={handleLaunchClick}
                          title={
                            meta.shortcut
                              ? `${actionLabel} ${displayName}（快捷键 ${shortcutPrefix}${meta.shortcut}）`
                              : `${actionLabel} ${displayName}`
                          }
                          className={`tako-btn-press w-full tako-ctrl-h rounded-[9px] text-[12.5px] font-medium inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60 whitespace-nowrap ${
                            meta.isPrimary
                              ? "bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white font-semibold shadow-xs"
                              : !app.install.installed && loggedIn
                                ? "bg-[var(--accent-soft)] hover:bg-[var(--accent)] text-[var(--accent)] hover:text-white border border-[var(--accent-border)]"
                                : "border border-[var(--border-strong)] bg-[var(--bg-card)] hover:bg-[var(--accent)] hover:text-white hover:border-[var(--accent)] text-[var(--text-primary)]"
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
                </div>

                {/* Inline Download Progress Strip */}
                {progress && (
                  <div className="px-3.5 pb-2.5 flex flex-col gap-1">
                    <div className="h-1 w-full rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                      <div
                        className="h-full rounded-full transition-all duration-200"
                        style={{
                          width: `${Math.max(4, Math.min(100, progress.percent))}%`,
                          backgroundColor:
                            progress.stage === "error"
                              ? "var(--danger)"
                              : "var(--accent)",
                        }}
                      />
                    </div>
                    <span className="tabular-nums text-[11px] text-[var(--text-secondary)] truncate">
                      {progress.message}
                    </span>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </section>

      {/* Subordinate Auxiliary Capability Strip: Tako Super MCP (visually below client cards) */}
      <section
        data-testid="simple-mcp-card"
        aria-label="Tako 超级 MCP"
        className="rounded-[10px] border border-[var(--border)]/80 bg-[var(--bg-subtle)]/75 hover:border-[var(--border-strong)] px-3 py-2 flex flex-wrap items-center justify-between gap-2 min-w-0 transition-colors"
      >
        <div className="flex items-center gap-2 min-w-0 flex-1">
          <Sparkles
            className="h-3.5 w-3.5 text-[var(--accent)] shrink-0"
            strokeWidth={1.9}
          />
          <span className="text-[12px] font-medium text-[var(--text-primary)] shrink-0">
            Tako 超级 MCP
          </span>
          <span
            className={`text-[10.5px] font-semibold px-1.5 py-0.5 rounded tabular-nums shrink-0 ${
              mcpEnabledCount > 0
                ? "bg-[var(--success-soft)] text-[var(--success)]"
                : "bg-[var(--bg-card)] text-[var(--text-muted)]"
            }`}
          >
            {mcpEnabledCount > 0 ? `已开启 ${mcpEnabledCount}/5` : "未开启"}
          </span>
          <span
            className="hidden min-[560px]:inline text-[11.5px] text-[var(--text-muted)] truncate"
            title={mcpSummaryText}
          >
            ·{" "}
            {activeMcpLabels.length > 0 && mcpEnabledCount < 5
              ? `已启用 ${activeMcpLabels.join(" / ")}`
              : "画图 / 视频 / 语音音乐 / 联网搜索 / 多模型会诊"}
          </span>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {onToggleSimpleMcp && (
            <ToggleSwitch
              checked={mcpEnabledCount > 0}
              disabled={savingMcp || !dashboard}
              onChange={() => onToggleSimpleMcp()}
              ariaLabel="一键开关 Tako 超级 MCP 能力"
              data-testid="simple-mcp-toggle"
            />
          )}
          {onOpenMcpDetail && (
            <button
              type="button"
              data-testid="simple-open-mcp-btn"
              onClick={() => onOpenMcpDetail()}
              className="tako-btn-press h-6 px-2 rounded-[6px] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-card)] inline-flex items-center gap-0.5 transition-colors cursor-pointer whitespace-nowrap shrink-0"
            >
              <span>配置与演示</span>
              <ChevronRight className="h-3.5 w-3.5 text-[var(--text-muted)]" />
            </button>
          )}
        </div>
      </section>

      {/* Slim Bottom Usage & Referral Strip (Enterprise: Token Usage Only) */}
      {showGrowthStrip && (
        <section
          data-testid="simple-growth-strip"
          data-account-mode={isEnterprise ? "enterprise" : "personal"}
          aria-label={isEnterprise ? "当前密钥今日用量" : "今日用量与邀请好友"}
          className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-2.5 flex flex-wrap items-center justify-between gap-2.5 min-w-0 transition-colors"
        >
          <div className="flex items-baseline gap-2 min-w-0 flex-1 tabular-nums">
            {isEnterprise ? (
              <>
                <span
                  data-testid="simple-enterprise-badge"
                  className="inline-flex items-center gap-1 self-center text-[10.5px] font-semibold px-1.5 py-0.5 rounded bg-[var(--system-soft)] text-[var(--system)] border border-[var(--system-border)] shrink-0"
                >
                  <Building2 className="h-2.5 w-2.5 shrink-0" />
                  <span>企业密钥</span>
                </span>
                <span className="text-[12px] font-medium text-[var(--text-secondary)] shrink-0 whitespace-nowrap">
                  今日用量
                </span>
                <strong className="text-[15px] font-semibold tracking-[-0.015em] text-[var(--text-primary)] shrink-0">
                  {usage ? formatUsd(usage.todayConsumeUsd) : "$0.00"}
                </strong>
                <span className="hidden min-[560px]:inline text-[12px] text-[var(--text-secondary)] truncate">
                  {enterpriseUnlimited
                    ? "· 无限额 · 当前密钥独立统计"
                    : enterpriseRemainUsd !== null
                      ? `· 剩余额度 ${formatUsd(enterpriseRemainUsd)}`
                      : "· 当前密钥独立统计"}
                </span>
              </>
            ) : growthUnsupported ? (
              <>
                <span className="text-[12.5px] font-medium text-[var(--text-primary)] shrink-0 whitespace-nowrap">
                  用量与邀请
                </span>
                <span className="text-[12px] text-[var(--text-muted)] truncate">
                  前往 Web 查看实时消耗与好友返利
                </span>
              </>
            ) : (
              <>
                <span className="text-[12px] font-medium text-[var(--text-secondary)] shrink-0 whitespace-nowrap">
                  今日用量
                </span>
                <strong className="text-[15px] font-semibold tracking-[-0.015em] text-[var(--text-primary)] shrink-0">
                  {usage ? formatUsd(usage.todayConsumeUsd) : "$0.00"}
                </strong>
                <span className="text-[12px] text-[var(--text-secondary)] truncate">
                  · 邀好友注册，被邀请人充值永久返利{" "}
                  <strong className="font-semibold text-[var(--accent)]">
                    {rebateRateText}
                  </strong>
                </span>
              </>
            )}
          </div>

          <div className="flex items-center gap-1.5 shrink-0">
            {!isEnterprise && (
              <button
                type="button"
                onClick={() => void handleCopyInvite()}
                title={
                  growthUnsupported
                    ? "打开 Web 返利页"
                    : `复制专属邀请链接 · 被邀请人充值永久返利 ${rebateRateText}`
                }
                className="tako-btn-press h-7 px-2.5 rounded-[7px] bg-[var(--accent-soft)] hover:bg-[var(--accent)] text-[var(--accent)] hover:text-white text-[12px] font-medium inline-flex items-center gap-1.5 transition-colors cursor-pointer whitespace-nowrap shrink-0"
              >
                <Gift className="h-3.5 w-3.5 shrink-0" strokeWidth={1.9} />
                <span>{growthUnsupported ? "Web 返利页" : "邀请好友"}</span>
              </button>
            )}

            <button
              type="button"
              data-testid="simple-growth-detail-btn"
              onClick={() =>
                !isEnterprise && growthUnsupported
                  ? void api.openUrl(`${takoOrigin}/wallet`)
                  : onOpenGrowth(false)
              }
              title={
                !isEnterprise && growthUnsupported
                  ? "打开 Web 钱包"
                  : isEnterprise
                    ? "前往当前密钥用量查看详情"
                    : "前往用量与邀请查看详情"
              }
              className="tako-btn-press h-7 px-2 rounded-[7px] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center gap-0.5 transition-colors cursor-pointer whitespace-nowrap shrink-0"
            >
              <span>
                {!isEnterprise && growthUnsupported
                  ? "Web 钱包"
                  : isEnterprise
                    ? "用量详情"
                    : "查看详情"}
              </span>
              <ChevronRight className="h-3.5 w-3.5 text-[var(--text-muted)]" />
            </button>

            <button
              type="button"
              onClick={onHideGrowthCard}
              title="暂时收起"
              aria-label={isEnterprise ? "暂时收起用量条" : "暂时收起邀请条"}
              className="h-7 w-7 -mr-1 rounded-[6px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center justify-center cursor-pointer transition-colors shrink-0"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </section>
      )}

      {/* Model Selection Guide Modal */}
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
                      className="text-[var(--accent)] font-medium hover:underline cursor-pointer shrink-0"
                    >
                      去模型广场 →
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
