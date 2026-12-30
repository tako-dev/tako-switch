import { useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  ArrowUpCircle,
  ArrowUpDown,
  BarChart3,
  Building2,
  Check,
  CheckCircle2,
  Copy,
  Download,
  ExternalLink,
  FileText,
  Gift,
  Globe,
  Globe2,
  GripVertical,
  Image as ImageIcon,
  Laptop,
  LayoutGrid,
  Loader2,
  Power,
  Rocket,
  RotateCcw,
  RotateCw,
  SlidersHorizontal,
  ShieldCheck,
  Sparkles,
  Terminal,
  UserPlus,
} from "lucide-react";
import { formatUnsupportedPlatformMessage } from "../lib/install-progress";
import {
  api,
  type AppId,
  type AppMode,
  type AppSnapshot,
  type AppUpdateStatus,
  type CliToolId,
  type CliToolsSnapshot,
  type CliToolUpdateEntry,
  type CliUpdateInfo,
  type CloudSeatLaunchTarget,
  type CloudSeatsSnapshot,
  type DashboardPayload,
  type EdgeOneSiteRecord,
  type EdgeOneStatus,
  type ExtensionsSummary,
  type GrowthSnapshot,
  type HomeEntryGroup,
  type HomeEntryView,
  type IdeEditorId,
  type IdeEditorSnapshot,
  type IdePluginId,
  type IdePluginSnapshot,
  type IdePluginsSnapshot,
  type InstallProgressEvent,
  type SettingsPatch,
  type UiPatchProgressEvent,
} from "../lib/api";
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
} from "../lib/growth";
import { AppBrandIcon, IdeEditorIcon, IdePluginIcon } from "./BrandIcons";
import { CliToolsSection } from "./CliToolsSection";
import { CloudSeatBrandMark } from "./CloudSeatBrandMark";
import { resolveActiveSeatTag, resolvePurchasedSeats } from "./cloud-seat-format";
import { RemoteSyncStrip } from "./RemoteSyncStrip";
import type { McpToolKey } from "./McpInlineTheater";
import {
  APP_DISPLAY_NAMES,
  CLIENT_ORDER,
  IDE_EDITOR_DISPLAY_NAMES,
  IDE_EDITOR_ORDER,
  IDE_EDITOR_SHORT_NAMES,
  IDE_PLUGIN_DISPLAY_NAMES,
  IDE_PLUGIN_ORDER,
  formatVersion,
  installStageLabel,
  type ExtensionTab,
  type NavRoute,
} from "./UiPrimitives";

interface SelfUpdateSummary {
  status: "idle" | "checking" | "latest" | "available" | "downloading" | "installing" | "error";
  version?: string;
  source?: string;
  percent?: number;
}

interface OverviewPanelProps {
  dashboard: DashboardPayload | null;
  loading: boolean;
  updatesMap: Partial<Record<AppId, AppUpdateStatus>>;
  installProgress: Partial<Record<AppId, InstallProgressEvent>>;
  needsRestart: Partial<Record<AppId, boolean>>;
  busyApps: Partial<Record<AppId, boolean>>;
  cancellingApps: Partial<Record<AppId, boolean>>;
  togglingChineseUi: boolean;
  uiPatchProgress: UiPatchProgressEvent | null;
  savingMcp: boolean;
  mcpEnabledCount: number;
  mcpTotalCount: number;
  selfUpdateSummary: SelfUpdateSummary;
  onNavigate: (route: NavRoute) => void;
  onOpenMcpDetail: (tab?: McpToolKey) => void;
  edgeOneStatus?: EdgeOneStatus | null;
  edgeOneSites?: EdgeOneSiteRecord[];
  onOpenWebPage: (autoDeploy?: boolean) => void;
  extensionsSummary: ExtensionsSummary | null;
  onOpenExtensions: (tab?: ExtensionTab) => void;
  growthSummary?: GrowthSnapshot | null;
  onOpenGrowth: (openPoster?: boolean) => void;
  onNotify?: (message: string) => void;
  onSetMode: (app: AppSnapshot, mode: AppMode) => void;
  onLaunchApp: (appId: AppId) => void;
  onRestartApp: (appId: AppId) => void;
  onCloseApp: (appId: AppId) => void;
  onInstallOrUpgrade: (appId: AppId) => void;
  onCancelInstall: (appId: AppId) => void;
  onToggleMainChineseUi: () => void;
  onToggleCoreMcp: (key: McpToolKey) => void;
  onToggleWebPageMcp: (next: boolean) => void;
  onOpenModelSquare: (target?: AppId) => void;
  onInstallSelfUpdate: () => void;
  onOpenChangelog: () => void;
  ideSnapshot?: IdePluginsSnapshot | null;
  ideLoading?: boolean;
  busyIdeKey?: string | null;
  needsIdeRestart?: Partial<Record<IdeEditorId, boolean>>;
  onSaveLayoutPatch: (patch: SettingsPatch, note?: string) => void;
  onSetIdePluginMode: (editorId: IdeEditorId, pluginId: IdePluginId, mode: AppMode) => void;
  onInstallIdePlugin: (editorId: IdeEditorId, pluginId: IdePluginId) => void;
  onLaunchIdeEditor: (editorId: IdeEditorId) => void;
  onRestartIdeEditor: (editorId: IdeEditorId) => void;
  onOpenIdePlugins: (editorId?: IdeEditorId, pluginId?: IdePluginId) => void;
  cliSnapshot?: CliToolsSnapshot | null;
  cliLoading?: boolean;
  busyCliKey?: string | null;
  cliUpdates?: Record<string, CliUpdateInfo> | null;
  cliUpdatesCheckedAt?: number | null;
  updateAllEntries?: CliToolUpdateEntry[] | null;
  onCheckCliUpdates?: () => void;
  onUpdateAllCliTools?: () => void;
  onOpenCliDetail?: (toolId: CliToolId) => void;
  onSetCliToolMode?: (toolId: CliToolId, mode: AppMode) => void;
  onInstallTakoCli?: () => void;
  onInstallCliTool?: (toolId: CliToolId) => void;
  onSyncTakoCliAuth?: () => void;
  onLaunchCliInTerminal?: (toolId: CliToolId, terminalId?: string | null, workDir?: string | null) => void;
  onRefreshCliTools?: () => void;
  cloudSeats?: CloudSeatsSnapshot | null;
  busyCloudSeatKey?: string | null;
  onOpenCloudSeats?: () => void;
  onLaunchCloudSeat?: (target: CloudSeatLaunchTarget, accountCode?: string | null) => void;
  remoteHubAllowed?: boolean;
  remoteAccountIdentity?: string;
  onOpenRemote?: () => void;
  onRemoteAccessRevoked?: () => void;
}

const MODE_OPTIONS: { id: "official" | "tako"; label: string }[] = [
  { id: "official", label: "官方" },
  { id: "tako", label: "Tako" },
];

const IDE_CODEX_MODE_OPTIONS: { id: AppMode; label: string }[] = [
  { id: "official", label: "官方" },
  { id: "fusion", label: "融合" },
  { id: "tako", label: "全托管" },
];

const DEFAULT_HOME_GROUPS: HomeEntryGroup[] = ["desktop", "cli", "ide"];

const HOME_VIEW_OPTIONS: { id: HomeEntryView; label: string }[] = [
  { id: "desktop", label: "桌面客户端" },
  { id: "cli", label: "终端 CLI" },
  { id: "ide", label: "IDE 插件" },
];

function normalizeOrder<T>(saved: readonly T[] | undefined, canonical: readonly T[]): T[] {
  const out: T[] = [];
  if (Array.isArray(saved)) {
    for (const item of saved) {
      if (canonical.includes(item) && !out.includes(item)) {
        out.push(item);
      }
    }
  }
  for (const item of canonical) {
    if (!out.includes(item)) {
      out.push(item);
    }
  }
  return out;
}

function reorderArray<T>(items: readonly T[], fromIndex: number, toIndex: number): T[] {
  if (
    fromIndex === toIndex ||
    fromIndex < 0 ||
    toIndex < 0 ||
    fromIndex >= items.length ||
    toIndex >= items.length
  ) {
    return [...items];
  }
  const next = [...items];
  const [moved] = next.splice(fromIndex, 1);
  next.splice(toIndex, 0, moved);
  return next;
}

function sameOrder<T>(a: readonly T[], b: readonly T[]): boolean {
  return a.length === b.length && a.every((item, idx) => item === b[idx]);
}

function briefIdePluginSummary(
  plugin: IdePluginSnapshot,
  editor: IdeEditorSnapshot | null,
): string {
  const parts: string[] = [];
  if (!editor?.installed) {
    if (plugin.id !== "claude-code" && plugin.mode !== "official") {
      parts.push(plugin.mode === "fusion" ? "融合配置已就绪 · 待安装编辑器" : "Tako 配置已就绪 · 待安装编辑器");
    } else {
      parts.push("待安装编辑器");
    }
  } else {
    if (plugin.id === "claude-code") {
      parts.push(plugin.mode === "tako" ? "直连本地网关" : "官方原版直连");
    } else if (plugin.id === "codex") {
      parts.push(
        plugin.mode === "fusion"
          ? "融合 · 官方与 Tako 同列表"
          : plugin.mode === "tako"
            ? "Tako 全托管"
            : "官方原版直连",
      );
    } else {
      parts.push(plugin.mode === "tako" ? "本地网关环境变量已配置" : "官方原版直连");
    }
    if (!plugin.installed) {
      parts.push(editor.cliAvailable ? "点击安装插件" : "插件未安装");
    } else if (plugin.mode !== "official" && plugin.mcpEnabled) {
      parts.push("MCP 已注入");
    }
  }
  return parts.join(" · ");
}

function idePluginModeTooltip(pluginId: IdePluginId, mode: AppMode): string {
  if (pluginId === "claude-code") {
    return mode === "tako"
      ? "仅写入编辑器 settings.json 的 claudeCode.environmentVariables 指向本地网关（不含明文 Key），与 Claude Desktop 完全独立。"
      : "清除编辑器中的 Tako 代理环境变量，保留你原有的其他自定义配置。";
  }
  if (pluginId === "codex") {
    if (mode === "fusion") {
      return "保留 OpenAI 官方账号与原版模型，同时在列表挂载 [Tako] 模型；与 Codex 桌面端共用 ~/.codex/config.toml。";
    }
    return mode === "tako"
      ? "免官方登录全托管走 Tako 通道，无需安装 Codex 桌面端也能直接使用。"
      : "还原 ~/.codex/config.toml 官方直连配置。";
  }
  return mode === "tako"
    ? "配置系统级 AGY 本地网关环境变量与 MCP，无需安装独立 Antigravity 客户端；切换后请重启编辑器。"
    : "清除 AGY 本地网关环境变量并恢复官方直连。";
}

function modeOptionTooltip(appId: AppId, mode: AppMode): string {
  if (appId === "codex") {
    return mode === "fusion"
      ? "保留官方账号，官方模型与 [Tako] 模型在 Codex 列表同屏可用（如需在 Work 中使用 Tako 模型，可随时切至「Tako 全托管」）。"
      : "无需官方账号，所有模型与本机 Work 全部走 Tako；原官方登录自动备份收起，切回融合无损还原。";
  }
  if (appId === "dsh-tako") {
    return mode === "tako"
      ? "自动同步当前 Tako 账号凭证与网关配置到客户端。"
      : "保持独立账号登录，不自动同步 Tako Switch 凭证。";
  }
  if (appId === "workbuddy") {
    return mode === "tako"
      ? "接入 Tako 网关，自动配置全部 Tako 模型并默认选中主力模型。"
      : "还原为客户端官方原版配置，使用你自己的官方账号与额度。";
  }
  return mode === "tako"
    ? "免官方登录直连 Tako 网关，自动配置全部 Tako 模型与超级 MCP。"
    : "还原为客户端官方原版配置，使用你自己的官方账号与额度。";
}

export function OverviewPanel({
  dashboard,
  loading,
  updatesMap,
  installProgress,
  needsRestart,
  busyApps,
  cancellingApps,
  togglingChineseUi,
  uiPatchProgress,
  savingMcp: _savingMcp,
  mcpEnabledCount,
  mcpTotalCount,
  selfUpdateSummary,
  onNavigate,
  onOpenMcpDetail,
  edgeOneStatus = null,
  edgeOneSites = [],
  onOpenWebPage,
  extensionsSummary,
  onOpenExtensions,
  growthSummary = null,
  onOpenGrowth,
  onNotify,
  onSetMode,
  onLaunchApp,
  onRestartApp,
  onCloseApp,
  onInstallOrUpgrade,
  onCancelInstall,
  onToggleMainChineseUi,
  onToggleCoreMcp: _onToggleCoreMcp,
  onToggleWebPageMcp: _onToggleWebPageMcp,
  onOpenModelSquare,
  onInstallSelfUpdate,
  onOpenChangelog,
  ideSnapshot = null,
  ideLoading = false,
  busyIdeKey = null,
  needsIdeRestart = {},
  onSaveLayoutPatch,
  onSetIdePluginMode,
  onInstallIdePlugin,
  onLaunchIdeEditor,
  onRestartIdeEditor,
  onOpenIdePlugins,
  cliSnapshot = null,
  cliLoading = false,
  busyCliKey = null,
  cliUpdates = null,
  cliUpdatesCheckedAt = null,
  updateAllEntries = null,
  onCheckCliUpdates,
  onUpdateAllCliTools,
  onOpenCliDetail,
  onSetCliToolMode,
  onInstallTakoCli,
  onInstallCliTool,
  onSyncTakoCliAuth,
  onLaunchCliInTerminal,
  onRefreshCliTools,
  cloudSeats = null,
  busyCloudSeatKey = null,
  onOpenCloudSeats,
  onLaunchCloudSeat,
  remoteHubAllowed = false,
  remoteAccountIdentity,
  onOpenRemote,
  onRemoteAccessRevoked,
}: OverviewPanelProps) {
  const appsById = new Map((dashboard?.apps ?? []).map((app) => [app.id, app]));
  const desktopOrder = normalizeOrder(dashboard?.state.desktopAppOrder, CLIENT_ORDER);
  const allOrderedApps = desktopOrder
    .map((id) => appsById.get(id))
    .filter((app): app is AppSnapshot => Boolean(app));
  const hiddenAppsSet = new Set<AppId>(dashboard?.state.hiddenApps ?? []);
  const visibleOrderedApps = allOrderedApps.filter((app) => !hiddenAppsSet.has(app.id));
  const orderedApps = visibleOrderedApps.length > 0 ? visibleOrderedApps : allOrderedApps;
  const hiddenCount = allOrderedApps.length - orderedApps.length;
  const anyAppBusy = Object.values(busyApps).some(Boolean);

  const rawView = dashboard?.state.homeEntryView as string | undefined;
  const homeEntryView: HomeEntryView =
    rawView === "cli" || rawView === "ide" ? rawView : "desktop";
  const idePluginOrder = normalizeOrder<IdePluginId>(
    dashboard?.state.idePluginOrder,
    IDE_PLUGIN_ORDER,
  );
  const hasCustomOrder =
    !sameOrder(desktopOrder, CLIENT_ORDER) ||
    !sameOrder(idePluginOrder, IDE_PLUGIN_ORDER);

  const ideEditors = ideSnapshot?.editors ?? [];
  const editorsById = new Map(ideEditors.map((e) => [e.id, e]));
  const preferredEditorId: IdeEditorId =
    dashboard?.state.selectedIdeEditor ?? ideSnapshot?.recommendedEditor ?? "trae-cn";
  const activeEditor: IdeEditorSnapshot | null =
    editorsById.get(preferredEditorId) ?? ideEditors[0] ?? null;
  const activePluginsById = new Map((activeEditor?.plugins ?? []).map((p) => [p.id, p]));
  const orderedIdePlugins = idePluginOrder
    .map((id) => activePluginsById.get(id))
    .filter((p): p is IdePluginSnapshot => Boolean(p));
  const activeIdeTakoCount = orderedIdePlugins.filter((p) => p.mode !== "official").length;

  const [editingOrder, setEditingOrder] = useState(false);
  const [draggingDesktopId, setDraggingDesktopId] = useState<AppId | null>(null);
  const [dragOverDesktopId, setDragOverDesktopId] = useState<AppId | null>(null);
  const [draggingIdePluginId, setDraggingIdePluginId] = useState<IdePluginId | null>(null);
  const [dragOverIdePluginId, setDragOverIdePluginId] = useState<IdePluginId | null>(null);

  const handleSetView = (nextView: HomeEntryView) => {
    if (nextView === homeEntryView) return;
    if (nextView === "cli" && editingOrder) setEditingOrder(false);
    onSaveLayoutPatch({ homeEntryView: nextView });
  };

  const handleReorderVisibleDesktop = (fromIndex: number, toIndex: number) => {
    const visibleIds = orderedApps.map((a) => a.id);
    const reorderedVisible = reorderArray(visibleIds, fromIndex, toIndex);
    if (sameOrder(visibleIds, reorderedVisible)) return;
    const visibleSet = new Set<AppId>(visibleIds);
    let cursor = 0;
    const mergedOrder = desktopOrder.map((id) =>
      visibleSet.has(id) ? reorderedVisible[cursor++] : id,
    );
    onSaveLayoutPatch({ desktopAppOrder: mergedOrder });
  };

  const handleReorderIdePlugins = (fromIndex: number, toIndex: number) => {
    const next = reorderArray(idePluginOrder, fromIndex, toIndex);
    if (sameOrder(idePluginOrder, next)) return;
    onSaveLayoutPatch({ idePluginOrder: next });
  };

  const handleResetAllOrder = () => {
    onSaveLayoutPatch(
      {
        homeEntryOrder: [...DEFAULT_HOME_GROUPS],
        desktopAppOrder: [...CLIENT_ORDER],
        idePluginOrder: [...IDE_PLUGIN_ORDER],
      },
      "已恢复默认排序",
    );
  };

  const handleSelectEditor = (editorId: IdeEditorId) => {
    if (editorId === activeEditor?.id && dashboard?.state.selectedIdeEditor === editorId) {
      return;
    }
    onSaveLayoutPatch({ selectedIdeEditor: editorId });
  };

  const visibleGroups: HomeEntryGroup[] = [homeEntryView];
  const installedCliCount = (cliSnapshot?.tools ?? []).filter((t) => t.installed).length;

  const preferZh = dashboard?.state.preferChineseUi ?? true;
  const anyUpdatableUiPatch = orderedApps.some(
    (a) =>
      (a.id === "antigravity" || a.id === "claude") &&
      a.install.installed &&
      (a.uiPatch.status === "outdated_after_upgrade" || Boolean(a.uiPatch.updateAvailable)),
  );
  const anyMissingUiPatch = orderedApps.some(
    (a) =>
      (a.id === "antigravity" || a.id === "claude") &&
      a.install.installed &&
      (a.uiPatch.status === "unpatched" ||
        a.uiPatch.status === "outdated_after_upgrade" ||
        Boolean(a.uiPatch.updateAvailable)),
  );
  const anyMissingZhConfig = orderedApps.some(
    (a) => a.id !== "dsh-tako" && a.install.installed && !a.chineseConfigured,
  );
  const chineseFullyActive = preferZh && !anyMissingUiPatch && !anyMissingZhConfig;

  const mcp = dashboard?.state.mcp ?? null;
  const [copiedOverviewInvite, setCopiedOverviewInvite] = useState(false);

  const handleCopyOverviewInvite = async () => {
    const code = growthSummary?.referral?.code;
    if (!code) return;
    const link = buildInviteLink(
      dashboard?.account.baseUrl ?? dashboard?.state.baseUrl,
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

  return (
    <div className="tako-page-overview flex flex-col">
      {/* Compact Self-Update Banner */}
      {(selfUpdateSummary.status === "available" ||
        selfUpdateSummary.status === "downloading" ||
        selfUpdateSummary.status === "installing") && (
        <div className="rounded-[12px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/80 px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex items-center gap-2 min-w-0">
            <ArrowUpCircle className="h-4 w-4 text-[var(--accent)] shrink-0" />
            <div className="text-[12.5px] font-medium text-[var(--text-primary)] truncate">
              {selfUpdateSummary.status === "downloading"
                ? `正在下载 Tako Switch v${selfUpdateSummary.version ?? ""}（${Math.round(selfUpdateSummary.percent ?? 0)}%）`
                : selfUpdateSummary.status === "installing"
                  ? "正在安装新版本，完成后将自动重启..."
                  : `Tako Switch v${selfUpdateSummary.version ?? ""} 可更新`}
            </div>
          </div>
          {selfUpdateSummary.status === "available" && (
            <div className="flex items-center gap-1.5 shrink-0">
              <button
                type="button"
                onClick={onOpenChangelog}
                className="h-7 px-2.5 rounded-[7px] border border-[var(--accent-border)] bg-[var(--bg-card)]/90 hover:bg-[var(--bg-card)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer"
              >
                <FileText className="h-3 w-3" />
                <span>更新日志</span>
              </button>
              <button
                type="button"
                onClick={onInstallSelfUpdate}
                className="h-7 px-2.5 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium cursor-pointer"
              >
                立即更新
              </button>
            </div>
          )}
        </div>
      )}

      {/* Workbench Toolbar: Multi-Entry View Switcher + Model Square + Order Editor */}
      <div className="flex flex-wrap items-center justify-between gap-2 px-0.5 min-w-0">
        <div
          data-testid="home-entry-view-switcher"
          role="tablist"
          aria-label="开发者工作台视图筛选"
          className="tako-tab-seg"
        >
          {HOME_VIEW_OPTIONS.map((opt) => {
            const active = homeEntryView === opt.id;
            const badgeText =
              opt.id === "desktop"
                ? `${orderedApps.length}`
                : opt.id === "cli"
                  ? cliSnapshot
                    ? `${installedCliCount}/${cliSnapshot.tools.length}`
                    : "6"
                  : activeIdeTakoCount > 0
                    ? `${activeIdeTakoCount}/${orderedIdePlugins.length || IDE_PLUGIN_ORDER.length}`
                    : `${orderedIdePlugins.length || IDE_PLUGIN_ORDER.length}`;
            return (
              <button
                key={opt.id}
                type="button"
                role="tab"
                aria-selected={active}
                data-testid={`home-entry-view-${opt.id}`}
                data-active={active ? "true" : "false"}
                onClick={() => handleSetView(opt.id)}
                className="tako-tab-seg-btn"
              >
                <span>{opt.label}</span>
                {badgeText && <span className="tako-tab-cnt">{badgeText}</span>}
              </button>
            );
          })}
        </div>

        <div className="flex items-center flex-wrap gap-1.5 shrink-0">
          <button
            type="button"
            data-testid="open-model-square-btn"
            onClick={() => onOpenModelSquare()}
            title="免登录浏览全量模型单价、折扣倍率与吞吐速度"
            className="h-6 px-2.5 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0"
          >
            <LayoutGrid className="h-3 w-3 text-[var(--accent)] shrink-0" />
            <span>模型广场</span>
          </button>

          {homeEntryView !== "cli" && editingOrder && hasCustomOrder && (
            <button
              type="button"
              data-testid="home-order-reset-btn"
              onClick={handleResetAllOrder}
              className="h-6 px-2.5 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0"
            >
              <RotateCcw className="h-3 w-3 shrink-0" />
              <span>恢复默认</span>
            </button>
          )}

          {homeEntryView !== "cli" && (
            <button
              type="button"
              data-testid="home-order-edit-toggle"
              onClick={() => setEditingOrder((prev) => !prev)}
              title="拖拽调整工具卡片顺序（自动保存）"
              className={`h-6 px-2.5 rounded-full border text-[11px] font-medium inline-flex items-center gap-1 transition cursor-pointer shrink-0 ${
                editingOrder
                  ? "bg-[var(--accent)] border-[var(--accent)] text-white"
                  : "border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
            >
              <ArrowUpDown className="h-3 w-3 shrink-0" />
              <span>{editingOrder ? "完成排序" : "调整排序"}</span>
            </button>
          )}
        </div>
      </div>

      {/* Section 1: Focused Entry Group (Desktop Clients | Terminal CLI | IDE Plugins) */}
      {visibleGroups.map((group) => {
        if (group === "desktop") {
          return (
            <section
              key="desktop"
              data-testid="overview-desktop-section"
              className="flex flex-col gap-2 min-w-0"
            >
              <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5 px-0.5 min-w-0">
                <div className="flex items-center flex-wrap gap-1.5 min-w-0">
                  <h2 className="text-[12.5px] font-semibold text-[var(--text-secondary)] shrink-0">
                    桌面客户端
                  </h2>

                  <button
                    type="button"
                    data-testid="main-chinese-ui-toggle"
                    disabled={!dashboard || togglingChineseUi || anyAppBusy}
                    onClick={onToggleMainChineseUi}
                    title={
                      chineseFullyActive
                        ? "三端简体中文配置与界面汉化已生效（后续词典更新将自动同步）· 点击可一键关闭并恢复"
                        : preferZh && anyUpdatableUiPatch
                          ? "检测到新版简体中文词典（客户端关闭时会自动同步，点击也可立即更新）"
                          : "一键同步 Codex / Claude / Antigravity 简体中文配置与界面汉化"
                    }
                    className={`h-6 px-2.5 rounded-full border text-[11px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60 shrink-0 ${
                      chineseFullyActive
                        ? "bg-[var(--success-soft)] border-[var(--success-border)] text-[var(--success)] hover:opacity-90"
                        : "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent)] hover:bg-[var(--accent-border)]"
                    }`}
                  >
                    <Globe className="h-3 w-3 shrink-0" />
                    <span>
                      {togglingChineseUi
                        ? "汉化同步中..."
                        : chineseFullyActive
                          ? "三端汉化：已开启"
                          : preferZh && anyUpdatableUiPatch
                            ? "更新三端汉化"
                            : "一键三端汉化"}
                    </span>
                  </button>
                </div>

                <div className="flex items-center gap-2 shrink-0">
                  {hiddenCount > 0 ? (
                    <button
                      type="button"
                      data-testid="overview-manage-hidden-apps"
                      onClick={() => onNavigate("general")}
                      title="前往通用设置管理首页显示的桌面工具"
                      className="h-6 px-2.5 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0"
                    >
                      <span>已隐藏 {hiddenCount} 个工具 · 管理</span>
                    </button>
                  ) : editingOrder ? (
                    <span className="hidden sm:inline text-[11px] text-[var(--accent)]">
                      可拖拽或点箭头调整顺序
                    </span>
                  ) : null}
                </div>
              </div>

        {/* Live Chinese Localization Progress Card */}
        {uiPatchProgress ? (
          <div
            data-testid="ui-patch-progress-card"
            className="rounded-[12px] border px-3.5 py-2.5 flex flex-col gap-1.5 transition-all"
            style={{
              backgroundColor:
                uiPatchProgress.stage === "done"
                  ? "var(--success-soft)"
                  : uiPatchProgress.stage === "error"
                    ? "var(--danger-soft)"
                    : "var(--accent-soft)",
              borderColor:
                uiPatchProgress.stage === "done"
                  ? "var(--success-border)"
                  : uiPatchProgress.stage === "error"
                    ? "rgba(201, 76, 76, 0.28)"
                    : "var(--accent-border)",
            }}
          >
            <div className="flex items-center justify-between gap-2 text-[12px]">
              <div className="flex items-center gap-2 min-w-0 font-medium text-[var(--text-primary)]">
                {uiPatchProgress.stage === "done" ? (
                  <CheckCircle2 className="h-3.5 w-3.5 text-[var(--success)] shrink-0" />
                ) : (
                  <Loader2 className="h-3.5 w-3.5 text-[var(--accent)] animate-spin shrink-0" />
                )}
                <span className="truncate">{uiPatchProgress.message}</span>
              </div>
              <span
                className="tabular-nums font-semibold shrink-0"
                style={{
                  color:
                    uiPatchProgress.stage === "done"
                      ? "var(--success)"
                      : uiPatchProgress.stage === "error"
                        ? "var(--danger)"
                        : "var(--accent)",
                }}
              >
                {Math.round(uiPatchProgress.percent)}%
              </span>
            </div>
            <div className="h-1.5 w-full rounded-full bg-[var(--bg-card)]/75 overflow-hidden">
              <div
                className="h-full rounded-full transition-all duration-300 ease-out"
                style={{
                  width: `${Math.max(4, Math.min(100, uiPatchProgress.percent))}%`,
                  backgroundColor:
                    uiPatchProgress.stage === "done"
                      ? "var(--success)"
                      : uiPatchProgress.stage === "error"
                        ? "var(--danger)"
                        : "var(--accent)",
                }}
              />
            </div>
          </div>
        ) : preferZh && anyUpdatableUiPatch ? (
          <div
            data-testid="ui-patch-update-banner"
            className="rounded-[12px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/75 px-3.5 py-2 flex flex-wrap items-center justify-between gap-2"
          >
            <div className="flex items-center gap-2 min-w-0 text-[12px] text-[var(--text-primary)]">
              <Globe className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
              <span className="truncate">
                检测到新版简体中文汉化（
                {orderedApps
                  .filter(
                    (a) =>
                      (a.id === "antigravity" || a.id === "claude") &&
                      a.install.installed &&
                      (a.uiPatch.status === "outdated_after_upgrade" ||
                        Boolean(a.uiPatch.updateAvailable)),
                  )
                  .map((a) => APP_DISPLAY_NAMES[a.id] ?? a.name)
                  .join("、")}
                ），关闭应用后将自动更新
              </span>
            </div>
            <button
              type="button"
              disabled={togglingChineseUi || anyAppBusy}
              onClick={onToggleMainChineseUi}
              className="h-7 px-2.5 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium cursor-pointer disabled:opacity-60 shrink-0"
            >
              立即更新汉化
            </button>
          </div>
        ) : null}

        {loading ? (
          <div className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] p-6 text-center text-[13px] text-[var(--text-secondary)]">
            正在读取本机客户端与配置...
          </div>
        ) : (
          <div className="flex flex-col tako-list-stack tako-stagger-list">
            {orderedApps.map((app, appIndex) => {
              const update = updatesMap[app.id];
              const progress = installProgress[app.id];
              const isBusy = Boolean(busyApps[app.id]);
              const isCancelling = Boolean(cancellingApps[app.id]);
              const restartRequired = Boolean(needsRestart[app.id]);
              const hasIssue = app.diagnostic.issues.length > 0;
              const pendingAutoTako =
                Boolean(dashboard?.account.loggedIn) &&
                app.mode === "official" &&
                app.id !== "codex" &&
                !(dashboard?.state.explicitOfficialApps ?? []).includes(app.id);
              const codexPendingFusion =
                app.id === "codex" &&
                Boolean(dashboard?.account.loggedIn) &&
                app.mode === "official" &&
                !(dashboard?.state.explicitOfficialApps ?? []).includes(app.id);
              const displayMode: AppMode = pendingAutoTako
                ? "tako"
                : codexPendingFusion
                  ? "fusion"
                  : app.mode;
              const modeChoices: { id: AppMode; label: string }[] =
                app.id === "codex"
                  ? [
                      { id: "fusion", label: "融合" },
                      { id: "tako", label: "全托管" },
                    ]
                  : MODE_OPTIONS;
              const isDragOver = editingOrder && dragOverDesktopId === app.id && draggingDesktopId !== app.id;

              return (
                <div
                  key={app.id}
                  draggable={editingOrder}
                  onDragStart={(e) => {
                    if (!editingOrder) return;
                    setDraggingDesktopId(app.id);
                    e.dataTransfer.effectAllowed = "move";
                    e.dataTransfer.setData("text/plain", app.id);
                  }}
                  onDragOver={(e) => {
                    if (!editingOrder || !draggingDesktopId) return;
                    e.preventDefault();
                    e.dataTransfer.dropEffect = "move";
                    if (dragOverDesktopId !== app.id) setDragOverDesktopId(app.id);
                  }}
                  onDrop={(e) => {
                    if (!editingOrder || !draggingDesktopId) return;
                    e.preventDefault();
                    const fromIdx = orderedApps.findIndex((item) => item.id === draggingDesktopId);
                    if (fromIdx >= 0 && fromIdx !== appIndex) {
                      handleReorderVisibleDesktop(fromIdx, appIndex);
                    }
                    setDraggingDesktopId(null);
                    setDragOverDesktopId(null);
                  }}
                  onDragEnd={() => {
                    setDraggingDesktopId(null);
                    setDragOverDesktopId(null);
                  }}
                  className={`relative hover:z-20 focus-within:z-20 tako-card-surface tako-card-lift border bg-[var(--bg-card)] shadow-[var(--shadow-card)] ${
                    isDragOver
                      ? "border-[var(--accent)] ring-1 ring-[var(--accent-border)]"
                      : app.running
                        ? "border-[var(--success-border)]"
                        : "border-[var(--border)] hover:border-[var(--border-strong)]"
                  } ${editingOrder && draggingDesktopId === app.id ? "opacity-60" : ""}`}
                >
                  <div className="tako-client-row flex flex-wrap sm:flex-nowrap items-center gap-x-2 min-[860px]:gap-x-3 gap-y-2">
                    {editingOrder && (
                      <div className="flex items-center gap-0.5 shrink-0">
                        <span
                          className="text-[var(--text-muted)] cursor-grab active:cursor-grabbing p-0.5"
                          title="拖动排序"
                        >
                          <GripVertical className="h-3.5 w-3.5" />
                        </span>
                        <button
                          type="button"
                          data-testid={`desktop-order-up-${app.id}`}
                          disabled={appIndex === 0}
                          onClick={() => handleReorderVisibleDesktop(appIndex, appIndex - 1)}
                          aria-label={`上移 ${APP_DISPLAY_NAMES[app.id]}`}
                          className="h-6 w-6 rounded-[6px] border border-[var(--border)] bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center transition cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed"
                        >
                          <ArrowUp className="h-3 w-3" />
                        </button>
                        <button
                          type="button"
                          data-testid={`desktop-order-down-${app.id}`}
                          disabled={appIndex === orderedApps.length - 1}
                          onClick={() => handleReorderVisibleDesktop(appIndex, appIndex + 1)}
                          aria-label={`下移 ${APP_DISPLAY_NAMES[app.id]}`}
                          className="h-6 w-6 rounded-[6px] border border-[var(--border)] bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center transition cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed"
                        >
                          <ArrowDown className="h-3 w-3" />
                        </button>
                      </div>
                    )}
                    {/* Brand & Summary (click enters client subpage) */}
                    <button
                      type="button"
                      onClick={() => onNavigate(app.id)}
                      className="w-full sm:w-auto sm:flex-1 min-w-0 flex items-center gap-3 text-left group cursor-pointer"
                    >
                      <AppBrandIcon appId={app.id} className="tako-brand-size" />
                      <div className="min-w-0 flex-1 flex items-center gap-1.5">
                        <span className="text-[13.5px] font-semibold tracking-[-0.01em] text-[var(--text-primary)] group-hover:text-[var(--accent)] transition truncate">
                          {APP_DISPLAY_NAMES[app.id]}
                        </span>
                        {app.install.installed && app.install.version && (
                          <span className="text-[11px] text-[var(--text-muted)] tabular-nums shrink-0">
                            {formatVersion(app.install.version)}
                          </span>
                        )}
                        {!app.install.installed && (
                          <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-muted)] shrink-0">
                            未安装
                          </span>
                        )}
                        {app.running && (
                          <span
                            className="inline-flex items-center gap-1 text-[11px] text-[var(--success)] shrink-0"
                            title="正在运行"
                          >
                            <span className="tako-live-dot" />
                            <span>运行中</span>
                          </span>
                        )}
                        {update?.hasUpdate && (
                          <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] shrink-0">
                            有更新
                          </span>
                        )}
                        {preferZh && app.uiPatch.updateAvailable && !update?.hasUpdate && (
                          <span
                            className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] shrink-0"
                            title="检测到新版汉化词典，关闭客户端后将自动同步，或点顶部「更新三端汉化」立即应用"
                          >
                            汉化可更新
                          </span>
                        )}
                        {hasIssue && (
                          <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--warning-soft)] text-[var(--warning)] shrink-0">
                            需检查
                          </span>
                        )}
                      </div>
                    </button>

                    {/* Fixed-Width Mode Switcher */}
                    <div className={`${app.id === "codex" ? "w-[122px] min-[860px]:w-[132px]" : "w-[108px] min-[860px]:w-[116px]"} shrink-0 grid grid-cols-2 p-0.5 rounded-[9px] bg-[var(--bg-pill)] border border-[var(--border)]`}>
                      {modeChoices.map((option) => {
                        const active = displayMode === option.id;
                        const label =
                          app.id === "dsh-tako"
                            ? option.id === "tako"
                              ? "同步"
                              : "独立"
                            : option.label;
                        const tooltip = modeOptionTooltip(app.id, option.id);
                        return (
                          <button
                            key={option.id}
                            type="button"
                            disabled={isBusy}
                            onClick={() => onSetMode(app, option.id)}
                            aria-label={`${label}：${tooltip}`}
                            className={`relative group h-[var(--density-ctrl-sm-h)] rounded-[7px] text-[12px] transition cursor-pointer disabled:opacity-60 ${
                              active
                                ? "bg-[var(--bg-card)] font-semibold shadow-[var(--shadow-segment)]"
                                : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                            }`}
                            style={
                              active
                                ? {
                                    color:
                                      option.id === "official"
                                        ? "var(--text-primary)"
                                        : "var(--accent)",
                                  }
                                : undefined
                            }
                          >
                            <span>{label}</span>
                            <span
                              role="tooltip"
                              data-testid={`overview-mode-tooltip-${app.id}-${option.id}`}
                              className="pointer-events-none absolute top-full left-1/2 -translate-x-1/2 z-30 mt-2 w-[min(230px,56vw)] whitespace-normal text-left rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] px-3 py-2 text-[11.5px] font-normal leading-relaxed text-[var(--text-secondary)] opacity-0 invisible transition duration-150 group-hover:opacity-100 group-hover:visible group-focus-visible:opacity-100 group-focus-visible:visible"
                            >
                              {tooltip}
                            </span>
                          </button>
                        );
                      })}
                    </div>

                    {/* Standalone Per-App Update Button (never batch-updates other tools) */}
                    {!editingOrder && app.install.installed && update?.hasUpdate && !progress && (
                      <button
                        type="button"
                        data-testid={`overview-upgrade-${app.id}`}
                        disabled={isBusy}
                        onClick={() => onInstallOrUpgrade(app.id)}
                        title={`单独更新 ${APP_DISPLAY_NAMES[app.id]}${
                          update.remoteVersion ? ` 至 ${formatVersion(update.remoteVersion)}` : ""
                        }`}
                        className="tako-ctrl-h px-2 min-[860px]:px-2.5 rounded-[9px] bg-[var(--accent-soft)] hover:bg-[var(--accent-border)] text-[var(--accent)] border border-[var(--accent-border)] text-[12px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60 shrink-0 whitespace-nowrap"
                      >
                        <ArrowUpCircle className="h-3.5 w-3.5 shrink-0" />
                        <span>更新</span>
                      </button>
                    )}

                    {/* Fixed-Width Primary Action Slot */}
                    <div className="w-[86px] min-[860px]:w-[96px] shrink-0 flex items-center justify-end">
                      {progress ? (
                        progress.stage === "downloading" ? (
                          <div className="w-full h-8 px-2 rounded-[9px] bg-[var(--accent-soft)] border border-[var(--accent-border)] flex items-center justify-between gap-1 text-[11px] font-medium text-[var(--accent)] tabular-nums">
                            <span className="truncate">{Math.round(progress.percent)}%</span>
                            <button
                              type="button"
                              data-testid={`overview-cancel-${app.id}`}
                              disabled={isCancelling}
                              onClick={() => onCancelInstall(app.id)}
                              className="px-1 py-0.5 rounded bg-[var(--bg-card)]/80 hover:bg-[var(--bg-card)] text-[var(--text-secondary)] hover:text-[var(--danger)] text-[10.5px] shrink-0 cursor-pointer disabled:opacity-50"
                            >
                              {isCancelling ? "..." : "取消"}
                            </button>
                          </div>
                        ) : (
                          <div className="w-full h-8 px-2 rounded-[9px] bg-[var(--accent-soft)] border border-[var(--accent-border)] flex items-center justify-center text-[11px] font-medium text-[var(--accent)] tabular-nums truncate">
                            {installStageLabel(progress.stage)} {Math.round(progress.percent)}%
                          </div>
                        )
                      ) : !app.install.installed ? (
                        update && !update.platformSupported ? (
                          <span
                            data-testid={`overview-unsupported-${app.id}`}
                            title={formatUnsupportedPlatformMessage(
                              APP_DISPLAY_NAMES[app.id] ?? app.name,
                              update,
                              dashboard?.os,
                              dashboard?.arch,
                            )}
                            className="w-full tako-ctrl-h rounded-[9px] bg-[var(--bg-subtle)] text-[var(--text-muted)] text-[12px] font-medium flex items-center justify-center cursor-not-allowed"
                          >
                            暂不支持
                          </span>
                        ) : (
                          <button
                            type="button"
                            data-testid={`overview-action-${app.id}`}
                            disabled={isBusy}
                            onClick={() => onInstallOrUpgrade(app.id)}
                            className="w-full tako-ctrl-h rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60"
                          >
                            <Download className="h-3.5 w-3.5" />
                            <span>{isBusy ? "安装中" : "安装"}</span>
                          </button>
                        )
                      ) : restartRequired ? (
                        <button
                          type="button"
                          data-testid={`overview-action-${app.id}`}
                          disabled={isBusy}
                          onClick={() => onRestartApp(app.id)}
                          title="重启应用使最新配置生效"
                          className="w-full tako-ctrl-h rounded-[9px] text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60"
                          style={{
                            backgroundColor: "var(--warning-soft)",
                            color: "var(--warning)",
                          }}
                        >
                          <RotateCw className={`h-3.5 w-3.5 ${isBusy ? "animate-spin" : ""}`} />
                          <span>重启生效</span>
                        </button>
                      ) : app.running ? (
                        app.id === "codex" ? (
                          <>
                            <button
                              type="button"
                              data-testid={`overview-activate-${app.id}`}
                              disabled={isBusy}
                              onClick={() => onLaunchApp(app.id)}
                              title={`唤醒或打开 ${APP_DISPLAY_NAMES[app.id]}`}
                              className="tako-ctrl-h flex-1 mr-1.5 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center justify-center transition cursor-pointer disabled:opacity-60"
                            >
                              打开
                            </button>
                            <button
                              type="button"
                              data-testid={`overview-action-${app.id}`}
                              disabled={isBusy}
                              onClick={() => onCloseApp(app.id)}
                              title={`关闭 ${APP_DISPLAY_NAMES[app.id]}`}
                              aria-label={`关闭 ${APP_DISPLAY_NAMES[app.id]}`}
                              className="w-8 tako-ctrl-h rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] text-[12px] font-medium inline-flex items-center justify-center transition cursor-pointer disabled:opacity-60 shrink-0"
                            >
                              <Power className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                            </button>
                          </>
                        ) : (
                          <button
                            type="button"
                            data-testid={`overview-action-${app.id}`}
                            disabled={isBusy}
                            onClick={() => onCloseApp(app.id)}
                            title={`关闭 ${APP_DISPLAY_NAMES[app.id]}`}
                            className="w-full tako-ctrl-h rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60"
                          >
                            <Power className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                            <span>{isBusy ? "关闭中" : "关闭"}</span>
                          </button>
                        )
                      ) : (
                        <button
                          type="button"
                          data-testid={`overview-action-${app.id}`}
                          disabled={isBusy}
                          onClick={() => onLaunchApp(app.id)}
                          title={`一键打开 ${APP_DISPLAY_NAMES[app.id]}`}
                          className="w-full tako-ctrl-h rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60"
                        >
                          <ExternalLink className="h-3.5 w-3.5" />
                          <span>{isBusy ? "打开中" : "打开"}</span>
                        </button>
                      )}
                    </div>

                    {/* Secondary Page Entry: Per-Client Settings */}
                    <button
                      type="button"
                      data-testid={`open-client-settings-${app.id}`}
                      onClick={() => onNavigate(app.id)}
                      title={`进入 ${APP_DISPLAY_NAMES[app.id]} 独立设置（模型、汉化、升级与诊断）`}
                      className="tako-ctrl-h px-2 min-[860px]:px-2.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap"
                    >
                      <SlidersHorizontal className="h-3.5 w-3.5" />
                      <span>设置</span>
                    </button>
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
        )}
      </section>
          );
        }

        if (group === "cli") {
          return (
            <CliToolsSection
              key="cli"
              snapshot={cliSnapshot}
              loading={cliLoading}
              loggedIn={Boolean(dashboard?.account.loggedIn)}
              busyCliKey={busyCliKey}
              cliUpdates={cliUpdates}
              cliUpdatesCheckedAt={cliUpdatesCheckedAt}
              updateAllEntries={updateAllEntries}
              onCheckCliUpdates={() => onCheckCliUpdates?.()}
              onUpdateAllCliTools={() => onUpdateAllCliTools?.()}
              preferredTerminal={dashboard?.state.preferredTerminal}
              cliWorkDir={dashboard?.state.cliWorkDir}
              onOpenCliDetail={(toolId) => onOpenCliDetail?.(toolId)}
              onSetMode={(toolId, mode) => onSetCliToolMode?.(toolId, mode)}
              onInstallTakoCli={() => onInstallTakoCli?.()}
              onInstallCliTool={(toolId) => onInstallCliTool?.(toolId)}
              onSyncTakoCliAuth={() => onSyncTakoCliAuth?.()}
              onLaunchInTerminal={(toolId, terminalId, workDir) =>
                onLaunchCliInTerminal?.(toolId, terminalId, workDir)
              }
              onSelectTerminal={(terminalId) =>
                onSaveLayoutPatch(
                  { preferredTerminal: terminalId },
                  "已更新默认启动终端",
                )
              }
              onChangeWorkDir={(workDir) =>
                onSaveLayoutPatch({ cliWorkDir: workDir }, "已更新默认工作目录")
              }
              onRefresh={() => onRefreshCliTools?.()}
              onNotify={(msg) => onNotify?.(msg)}
            />
          );
        }

        // IDE Plugins Group
        const editorRestartNeeded = Boolean(activeEditor && needsIdeRestart[activeEditor.id]);
        const editorBusy = Boolean(
          activeEditor &&
            (busyIdeKey === `${activeEditor.id}:launch` ||
              busyIdeKey === `${activeEditor.id}:restart`),
        );

        return (
          <section
            key="ide"
            data-testid="overview-ide-section"
            className="flex flex-col gap-2 min-w-0"
          >
            <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5 px-0.5 min-w-0">
              <div className="flex items-center flex-wrap gap-1.5 min-w-0">
                <h2 className="text-[12.5px] font-semibold text-[var(--text-secondary)] shrink-0">
                  IDE 插件
                </h2>

                {/* Unified L2 Segmented Multi-Editor Selector */}
                <div
                  data-testid="overview-ide-editor-tabs"
                  role="tablist"
                  aria-label="选择 IDE 编辑器"
                  className="tako-tab-seg tako-tab-seg-sm flex-wrap"
                >
                  {IDE_EDITOR_ORDER.map((editorId) => {
                    const ed = editorsById.get(editorId);
                    const selected = activeEditor?.id === editorId;
                    const installed = Boolean(ed?.installed);
                    const running = Boolean(ed?.running);
                    return (
                      <button
                        key={editorId}
                        type="button"
                        role="tab"
                        aria-selected={selected}
                        data-testid={`overview-ide-editor-${editorId}`}
                        data-active={selected ? "true" : "false"}
                        data-muted={!installed ? "true" : "false"}
                        onClick={() => handleSelectEditor(editorId)}
                        title={
                          running
                            ? `${IDE_EDITOR_DISPLAY_NAMES[editorId]} · 运行中`
                            : installed
                              ? `${IDE_EDITOR_DISPLAY_NAMES[editorId]} · 已安装`
                              : `${IDE_EDITOR_DISPLAY_NAMES[editorId]} · 未检测到安装`
                        }
                        className="tako-tab-seg-btn"
                      >
                        <IdeEditorIcon editorId={editorId} className="h-3.5 w-3.5" />
                        <span>{IDE_EDITOR_SHORT_NAMES[editorId]}</span>
                        {running ? (
                          <span className="h-1.5 w-1.5 rounded-full bg-[var(--success)] shrink-0" />
                        ) : installed ? (
                          <span className="h-1.5 w-1.5 rounded-full bg-[var(--accent)]/70 shrink-0" />
                        ) : null}
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="flex items-center gap-1.5 shrink-0">
                {activeEditor?.installed && editorRestartNeeded && (
                  <button
                    type="button"
                    data-testid="overview-ide-restart-editor-pill"
                    disabled={editorBusy}
                    onClick={() => onRestartIdeEditor(activeEditor.id)}
                    className="h-6 px-2.5 rounded-full border border-[var(--warning-border)] bg-[var(--warning-soft)] text-[var(--warning)] text-[11px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60 shrink-0"
                  >
                    <RotateCw className={`h-3 w-3 ${editorBusy ? "animate-spin" : ""}`} />
                    <span>重启 {IDE_EDITOR_SHORT_NAMES[activeEditor.id]}</span>
                  </button>
                )}

                <button
                  type="button"
                  data-testid="open-ide-plugins-page"
                  onClick={() => onOpenIdePlugins(activeEditor?.id)}
                  title="进入 IDE 插件管理与诊断（多编辑器同步、备份恢复、路径排查）"
                  className="h-6 px-2.5 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0"
                >
                  <span>管理与诊断 →</span>
                </button>
              </div>
            </div>

            {ideLoading && !ideSnapshot ? (
              <div className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] p-5 text-center text-[12.5px] text-[var(--text-secondary)]">
                正在检测 Trae CN / VS Code / Cursor / Windsurf 与插件配置...
              </div>
            ) : (
              <div className="flex flex-col tako-list-stack">
                {activeEditor && !activeEditor.installed && (
                  <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)]/70 px-3 py-2 flex flex-wrap items-center justify-between gap-2 text-[11.5px] text-[var(--text-secondary)]">
                    <span className="truncate">
                      未检测到 {activeEditor.name} · 底层配置可提前写入
                    </span>
                    <button
                      type="button"
                      onClick={() => void api.openUrl(activeEditor.downloadUrl)}
                      className="text-[11.5px] font-medium text-[var(--accent)] hover:underline inline-flex items-center gap-1 cursor-pointer shrink-0"
                    >
                      <span>下载 {IDE_EDITOR_SHORT_NAMES[activeEditor.id]}</span>
                      <ExternalLink className="h-3 w-3" />
                    </button>
                  </div>
                )}

                {orderedIdePlugins.map((plugin, pluginIndex) => {
                  const editor = activeEditor!;
                  const modeBusy = busyIdeKey === `${editor.id}:${plugin.id}:mode`;
                  const installBusy = busyIdeKey === `${editor.id}:${plugin.id}:install`;
                  const rowBusy = modeBusy || installBusy || editorBusy;
                  const hasIssue = plugin.diagnostic.issues.length > 0;
                  const modeChoices =
                    plugin.id === "codex" ? IDE_CODEX_MODE_OPTIONS : MODE_OPTIONS;
                  const isDragOver =
                    editingOrder &&
                    dragOverIdePluginId === plugin.id &&
                    draggingIdePluginId !== plugin.id;

                  return (
                    <div
                      key={`${editor.id}-${plugin.id}`}
                      data-testid={`overview-ide-plugin-${plugin.id}`}
                      draggable={editingOrder}
                      onDragStart={(e) => {
                        if (!editingOrder) return;
                        setDraggingIdePluginId(plugin.id);
                        e.dataTransfer.effectAllowed = "move";
                        e.dataTransfer.setData("text/plain", plugin.id);
                      }}
                      onDragOver={(e) => {
                        if (!editingOrder || !draggingIdePluginId) return;
                        e.preventDefault();
                        e.dataTransfer.dropEffect = "move";
                        if (dragOverIdePluginId !== plugin.id) setDragOverIdePluginId(plugin.id);
                      }}
                      onDrop={(e) => {
                        if (!editingOrder || !draggingIdePluginId) return;
                        e.preventDefault();
                        const fromIdx = orderedIdePlugins.findIndex(
                          (item) => item.id === draggingIdePluginId,
                        );
                        if (fromIdx >= 0 && fromIdx !== pluginIndex) {
                          handleReorderIdePlugins(fromIdx, pluginIndex);
                        }
                        setDraggingIdePluginId(null);
                        setDragOverIdePluginId(null);
                      }}
                      onDragEnd={() => {
                        setDraggingIdePluginId(null);
                        setDragOverIdePluginId(null);
                      }}
                      className={`relative hover:z-20 focus-within:z-20 tako-card-surface tako-card-lift border bg-[var(--bg-card)] shadow-[var(--shadow-card)] ${
                        isDragOver
                          ? "border-[var(--accent)] ring-1 ring-[var(--accent-border)]"
                          : plugin.mode !== "official" && plugin.installed
                            ? "border-[var(--accent-border)]/75"
                            : "border-[var(--border)] hover:border-[var(--border-strong)]"
                      } ${editingOrder && draggingIdePluginId === plugin.id ? "opacity-60" : ""}`}
                    >
                      <div className="tako-client-row flex flex-wrap sm:flex-nowrap items-center gap-x-2 min-[860px]:gap-x-3 gap-y-2">
                        {editingOrder && (
                          <div className="flex items-center gap-0.5 shrink-0">
                            <span
                              className="text-[var(--text-muted)] cursor-grab active:cursor-grabbing p-0.5"
                              title="拖动排序"
                            >
                              <GripVertical className="h-3.5 w-3.5" />
                            </span>
                            <button
                              type="button"
                              data-testid={`ide-order-up-${plugin.id}`}
                              disabled={pluginIndex === 0}
                              onClick={() => handleReorderIdePlugins(pluginIndex, pluginIndex - 1)}
                              aria-label={`上移 ${IDE_PLUGIN_DISPLAY_NAMES[plugin.id]}`}
                              className="h-6 w-6 rounded-[6px] border border-[var(--border)] bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center transition cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed"
                            >
                              <ArrowUp className="h-3 w-3" />
                            </button>
                            <button
                              type="button"
                              data-testid={`ide-order-down-${plugin.id}`}
                              disabled={pluginIndex === orderedIdePlugins.length - 1}
                              onClick={() => handleReorderIdePlugins(pluginIndex, pluginIndex + 1)}
                              aria-label={`下移 ${IDE_PLUGIN_DISPLAY_NAMES[plugin.id]}`}
                              className="h-6 w-6 rounded-[6px] border border-[var(--border)] bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center transition cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed"
                            >
                              <ArrowDown className="h-3 w-3" />
                            </button>
                          </div>
                        )}

                        {/* Plugin Icon & Status Summary */}
                        <button
                          type="button"
                          onClick={() => onOpenIdePlugins(editor.id, plugin.id)}
                          className="w-full sm:w-auto sm:flex-1 min-w-0 flex items-center gap-3 text-left group cursor-pointer"
                        >
                          <IdePluginIcon pluginId={plugin.id} className="tako-brand-size" />
                          <div className="min-w-0 flex-1">
                            <div className="flex items-center gap-1.5 min-w-0">
                              <span className="text-[13.5px] font-semibold tracking-[-0.01em] text-[var(--text-primary)] group-hover:text-[var(--accent)] transition truncate">
                                {IDE_PLUGIN_DISPLAY_NAMES[plugin.id]}
                              </span>
                              {plugin.installed && plugin.version && (
                                <span className="text-[11px] text-[var(--text-muted)] tabular-nums shrink-0">
                                  {formatVersion(plugin.version)}
                                </span>
                              )}
                              {plugin.installed ? (
                                <span className="text-[10px] font-medium px-1.5 py-0.5 rounded bg-[var(--success-soft)] text-[var(--success)] shrink-0">
                                  已安装
                                </span>
                              ) : editor.installed ? (
                                <span className="text-[10px] font-medium px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-muted)] shrink-0">
                                  插件未装
                                </span>
                              ) : null}
                              <span
                                className="hidden min-[900px]:inline text-[10px] font-medium px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-secondary)] shrink-0"
                                title={
                                  plugin.sharesDesktopConfig
                                    ? "与桌面客户端共用底层配置，无需安装独立桌面端也可直接生效"
                                    : "仅作用于当前编辑器，与 Claude Desktop 互不干扰"
                                }
                              >
                                {plugin.sharesDesktopConfig ? "共用底层" : "独立配置"}
                              </span>
                              {hasIssue && (
                                <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--warning-soft)] text-[var(--warning)] shrink-0">
                                  需检查
                                </span>
                              )}
                            </div>
                            <div className="text-[11.5px] text-[var(--text-muted)] truncate mt-0.5">
                              {briefIdePluginSummary(plugin, editor)}
                            </div>
                          </div>
                        </button>

                        {/* Mode Switcher Pill */}
                        <div
                          className={`${
                            plugin.id === "codex" ? "w-[138px] min-[860px]:w-[152px] grid-cols-3" : "w-[108px] min-[860px]:w-[116px] grid-cols-2"
                          } shrink-0 grid p-0.5 rounded-[9px] bg-[var(--bg-pill)] border border-[var(--border)]`}
                        >
                          {modeChoices.map((option) => {
                            const active = plugin.mode === option.id;
                            const tooltip = idePluginModeTooltip(plugin.id, option.id);
                            return (
                              <button
                                key={option.id}
                                type="button"
                                data-testid={`overview-ide-mode-${plugin.id}-${option.id}`}
                                disabled={rowBusy}
                                onClick={() => onSetIdePluginMode(editor.id, plugin.id, option.id)}
                                aria-label={`${option.label}：${tooltip}`}
                                className={`relative group h-[var(--density-ctrl-sm-h)] rounded-[7px] text-[12px] transition cursor-pointer disabled:opacity-60 ${
                                  active
                                    ? "bg-[var(--bg-card)] font-semibold shadow-[var(--shadow-segment)]"
                                    : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                                }`}
                                style={
                                  active
                                    ? {
                                        color:
                                          option.id === "official"
                                            ? "var(--text-primary)"
                                            : "var(--accent)",
                                      }
                                    : undefined
                                }
                              >
                                <span>{option.label}</span>
                                <span
                                  role="tooltip"
                                  data-testid={`overview-ide-mode-tooltip-${plugin.id}-${option.id}`}
                                  className="pointer-events-none absolute top-full left-1/2 -translate-x-1/2 z-30 mt-2 w-[min(240px,58vw)] whitespace-normal text-left rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] px-3 py-2 text-[11.5px] font-normal leading-relaxed text-[var(--text-secondary)] opacity-0 invisible transition duration-150 group-hover:opacity-100 group-hover:visible group-focus-visible:opacity-100 group-focus-visible:visible"
                                >
                                  {tooltip}
                                </span>
                              </button>
                            );
                          })}
                        </div>

                        {/* Fixed-Width Primary Action Slot */}
                        <div className="w-[86px] min-[860px]:w-[96px] shrink-0 flex items-center justify-end">
                          {!editor.installed ? (
                            <button
                              type="button"
                              data-testid={`overview-ide-action-${plugin.id}`}
                              onClick={() => void api.openUrl(editor.downloadUrl)}
                              className="w-full tako-ctrl-h rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] text-[12px] font-medium flex items-center justify-center gap-1 transition cursor-pointer"
                            >
                              <Download className="h-3.5 w-3.5 text-[var(--accent)]" />
                              <span>下载 IDE</span>
                            </button>
                          ) : !plugin.installed ? (
                            editor.cliAvailable ? (
                              <button
                                type="button"
                                data-testid={`overview-ide-action-${plugin.id}`}
                                disabled={rowBusy}
                                onClick={() => onInstallIdePlugin(editor.id, plugin.id)}
                                className="w-full tako-ctrl-h rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium flex items-center justify-center gap-1 transition cursor-pointer disabled:opacity-60"
                              >
                                {installBusy ? (
                                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                                ) : (
                                  <Download className="h-3.5 w-3.5" />
                                )}
                                <span>{installBusy ? "安装中" : "装插件"}</span>
                              </button>
                            ) : (
                              <button
                                type="button"
                                data-testid={`overview-ide-action-${plugin.id}`}
                                onClick={() => onOpenIdePlugins(editor.id, plugin.id)}
                                className="w-full tako-ctrl-h rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] text-[12px] font-medium flex items-center justify-center gap-1 transition cursor-pointer"
                              >
                                <span>安装指引</span>
                              </button>
                            )
                          ) : editorRestartNeeded ? (
                            <button
                              type="button"
                              data-testid={`overview-ide-action-${plugin.id}`}
                              disabled={rowBusy}
                              onClick={() => onRestartIdeEditor(editor.id)}
                              title={`重启 ${editor.name} 使最新配置与环境变量生效`}
                              className="w-full tako-ctrl-h rounded-[9px] text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60"
                              style={{
                                backgroundColor: "var(--warning-soft)",
                                color: "var(--warning)",
                              }}
                            >
                              <RotateCw className={`h-3.5 w-3.5 ${editorBusy ? "animate-spin" : ""}`} />
                              <span>重启生效</span>
                            </button>
                          ) : (
                            <button
                              type="button"
                              data-testid={`overview-ide-action-${plugin.id}`}
                              disabled={rowBusy}
                              onClick={() => onLaunchIdeEditor(editor.id)}
                              title={`打开或切换到 ${editor.name}`}
                              className={`w-full tako-ctrl-h rounded-[9px] text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-60 ${
                                editor.running
                                  ? "border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)]"
                                  : "bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white"
                              }`}
                            >
                              <ExternalLink className="h-3.5 w-3.5" />
                              <span>{editor.running ? "切到窗口" : "打开"}</span>
                            </button>
                          )}
                        </div>

                        <button
                          type="button"
                          data-testid={`overview-ide-models-${plugin.id}`}
                          onClick={() =>
                            onOpenModelSquare(
                              plugin.id === "claude-code"
                                ? "claude"
                                : plugin.id === "codex"
                                  ? "codex"
                                  : "antigravity",
                            )
                          }
                          title={`前往模型广场配置 ${IDE_PLUGIN_DISPLAY_NAMES[plugin.id]} 可用模型`}
                          className="tako-ctrl-h px-2 min-[860px]:px-2.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap"
                        >
                          <SlidersHorizontal className="h-3.5 w-3.5 text-[var(--accent)]" />
                          <span>模型</span>
                        </button>

                        {/* Secondary Page Entry: IDE Plugin Detail */}
                        <button
                          type="button"
                          data-testid={`open-ide-plugin-detail-${plugin.id}`}
                          onClick={() => onOpenIdePlugins(editor.id, plugin.id)}
                          title={`查看 ${IDE_PLUGIN_DISPLAY_NAMES[plugin.id]} 配置文件、诊断与安装状态`}
                          className="tako-ctrl-h px-2 min-[860px]:px-2.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap"
                        >
                          <SlidersHorizontal className="h-3.5 w-3.5" />
                          <span>配置</span>
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>
        );
      })}

      {/* Remote Sync Strip (strict 简洁 ⊂ 专业 superset parity; ZERO DOM when not allowed) */}
      {remoteHubAllowed === true && onOpenRemote && (
        <RemoteSyncStrip
          key={
            remoteAccountIdentity ??
            (dashboard?.account.loggedIn
              ? `${dashboard.account.activeKeyId ?? ""}|${dashboard.account.maskedKey ?? ""}|${dashboard.state.baseUrl ?? ""}`
              : "logged_out")
          }
          onOpenManage={onOpenRemote}
          onNotify={onNotify ?? (() => {})}
          onAccessRevoked={onRemoteAccessRevoked}
        />
      )}

      {/* Cloud Seats Entry Strip (ZERO DOM when not allowed) */}
      {cloudSeats?.allowed === true && (() => {
        const activeLease = cloudSeats.activeLeases[0] ?? null;
        const activeSeatTag = resolveActiveSeatTag(cloudSeats);
        const purchasedSeats = resolvePurchasedSeats(cloudSeats);
        const hasSeatAccess =
          purchasedSeats > 0 ||
          Boolean(activeLease) ||
          Boolean(cloudSeats.mySummary?.hasActiveLease);
        const seatReady = cloudSeats.seatRuntimeReady ?? true;
        const remainCny = cloudSeats.user?.remainCny;
        const summaryParts: string[] = [];
        if (activeLease && activeSeatTag) {
          summaryParts.push(`当前在线 ${activeSeatTag}`);
        } else if (purchasedSeats > 0) {
          summaryParts.push(`已开通 ${purchasedSeats}x 双轨坐席`);
        } else {
          summaryParts.push("Gemini + Claude 双轨独立额度");
          summaryParts.push("5x 起购");
        }
        if (typeof remainCny === "number") {
          summaryParts.push(`余额 ¥${remainCny.toFixed(2)}`);
        }

        return (
          <section
            data-testid="cloud-seats-entry-card"
            aria-label="Antigravity 云端坐席"
            className="tako-card-surface border border-[var(--accent-border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-2.5 flex flex-wrap items-center justify-between gap-2.5 min-w-0 transition-colors"
          >
            <div className="flex items-center gap-2.5 min-w-0 flex-1">
              <CloudSeatBrandMark className="h-7 w-7 shrink-0" />
              <div className="min-w-0">
                <div className="flex items-center gap-1.5 flex-wrap">
                  <span className="text-[13px] font-semibold text-[var(--text-primary)]">
                    Antigravity 云端坐席
                  </span>
                  <span className="inline-flex items-center gap-1 text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent-border)] shrink-0">
                    <ShieldCheck className="h-2.5 w-2.5" />
                    <span>双轨独立额度</span>
                  </span>
                  {(activeLease || cloudSeats.mySummary?.hasActiveLease) && (
                    <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--success-soft)] text-[var(--success)] shrink-0">
                      租约在线
                    </span>
                  )}
                </div>
                <p className="text-[11.5px] text-[var(--text-secondary)] truncate mt-0.5 tabular-nums">
                  {summaryParts.join(" · ")}
                </p>
              </div>
            </div>

            <div className="flex items-center gap-1.5 flex-wrap shrink-0">
              {hasSeatAccess && onLaunchCloudSeat && (
                <>
                  <button
                    type="button"
                    data-testid="overview-cloud-seats-launch-hub"
                    disabled={busyCloudSeatKey !== null || !seatReady}
                    onClick={() => onLaunchCloudSeat("hub")}
                    className="tako-btn-press h-[28px] px-2.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
                  >
                    <Laptop className="h-3 w-3 shrink-0" />
                    <span>{busyCloudSeatKey === "hub:auto" ? "启动中..." : "启动桌面坐席"}</span>
                  </button>
                  <button
                    type="button"
                    data-testid="overview-cloud-seats-launch-tui"
                    disabled={busyCloudSeatKey !== null}
                    onClick={() => onLaunchCloudSeat("tui")}
                    className="tako-btn-press h-[28px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
                  >
                    <Terminal className="h-3 w-3 text-[var(--accent)] shrink-0" />
                    <span>终端坐席 TUI</span>
                  </button>
                </>
              )}
              {onOpenCloudSeats && (
                <button
                  type="button"
                  data-testid="open-cloud-seats-panel"
                  onClick={onOpenCloudSeats}
                  className={
                    hasSeatAccess
                      ? "tako-btn-press h-[28px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer whitespace-nowrap"
                      : "tako-btn-press h-[28px] px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium inline-flex items-center gap-1 transition cursor-pointer whitespace-nowrap"
                  }
                >
                  <span>{hasSeatAccess ? "坐席面板 →" : "前往开通 →"}</span>
                </button>
              )}
            </div>
          </section>
        );
      })()}

      {/* Section 2: Three Equal-Tier Capability Entry Cards (Desktop Clients above untouched) */}
      {(() => {
        const safeSites = Array.isArray(edgeOneSites) ? edgeOneSites : [];
        const siteCount = safeSites.length;
        const previewCount = safeSites.filter((s) => s.environment === "preview").length;
        const wpAuthed = Boolean(edgeOneStatus?.authenticated);
        const wpStatusText = wpAuthed
          ? "EdgeOne · 已就绪"
          : edgeOneStatus?.error
            ? "EdgeOne · 需处理"
            : "EdgeOne · 待登录";
        const extMcpCount = extensionsSummary?.mcpCount ?? 0;
        const extSkillsCount = extensionsSummary?.skillsCount ?? 0;
        const extSkillsUpdatable = extensionsSummary?.skillsUpdatableCount ?? 0;
        const extPluginsCount = extensionsSummary?.pluginsCount ?? 0;
        const extPromptsCount = extensionsSummary?.promptsCount ?? 0;
        const extTotalCount =
          extMcpCount + extSkillsCount + extPluginsCount + extPromptsCount;

        return (
          <section className="grid grid-cols-1 min-[640px]:grid-cols-3 gap-[var(--density-section-gap)] min-w-0">
            {/* Card 1: Tako Super MCP */}
            <article className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-2.5 min-w-0 transition-colors">
              <div className="flex items-center gap-2 min-w-0">
                <span className="h-7 w-7 rounded-[8px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
                  <Sparkles className="h-3.5 w-3.5" strokeWidth={1.9} />
                </span>
                <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                  Tako 超级 MCP
                </h2>
              </div>

              <div className="min-w-0">
                <div className="text-[12px] font-semibold text-[var(--text-primary)] tabular-nums">
                  核心能力 {mcpEnabledCount} / {mcpTotalCount} 已开启
                </div>
                <p className="text-[11.5px] text-[var(--text-secondary)] truncate mt-0.5">
                  图像 · 视频 · 声音 · 搜索 · 多模型会诊
                </p>
              </div>

              <div className="mt-auto pt-1">
                <button
                  type="button"
                  data-testid="open-mcp-center"
                  onClick={() => onOpenMcpDetail()}
                  className="w-full h-[29px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center justify-center gap-1 transition cursor-pointer"
                >
                  <span>配置与演示 →</span>
                </button>
              </div>
            </article>

            {/* Card 2: Website Hosting · Tako Web Page */}
            <article
              data-testid="overview-webpage-card"
              className="tako-card-surface border border-[var(--accent-border)] hover:border-[var(--accent)]/60 shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-2.5 min-w-0 transition-colors"
              style={{ background: "var(--webpage-grad)" }}
            >
              <div className="flex items-center gap-2 min-w-0">
                <span className="h-7 w-7 rounded-[8px] bg-[var(--success-soft)] text-[var(--success)] inline-flex items-center justify-center shrink-0">
                  <Globe2 className="h-3.5 w-3.5" strokeWidth={1.9} />
                </span>
                <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                  网站托管 · Web Page
                </h2>
              </div>

              <div className="min-w-0">
                <div className="text-[12px] font-semibold text-[var(--text-primary)] truncate">
                  {wpStatusText}
                </div>
                <p className="text-[11.5px] text-[var(--text-secondary)] truncate mt-0.5 tabular-nums">
                  {siteCount > 0
                    ? `${siteCount} 个站点${previewCount > 0 ? ` · ${previewCount} 个预览` : ""}`
                    : "暂无托管站点"}
                  {" · AI MCP "}
                  {mcp?.webPage ? "已启用" : "已关闭"}
                </p>
              </div>

              <div className="mt-auto pt-1 flex items-center gap-1.5">
                <button
                  type="button"
                  data-testid="overview-webpage-deploy"
                  onClick={() => onOpenWebPage(true)}
                  className="h-[29px] px-2.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center justify-center gap-1 transition cursor-pointer shrink-0"
                >
                  <Rocket className="h-3 w-3 shrink-0" />
                  <span>快捷部署</span>
                </button>
                <button
                  type="button"
                  data-testid="open-webpage"
                  onClick={() => onOpenWebPage(false)}
                  className="flex-1 h-[29px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center justify-center transition cursor-pointer min-w-0"
                >
                  <span>管理 →</span>
                </button>
              </div>
            </article>

            {/* Card 3: Universal Extensions Hub (preserves all existing E2E testids) */}
            <article
              data-testid="ext-hub-home-section"
              className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-2.5 min-w-0 transition-colors"
            >
              <div className="flex items-center justify-between gap-2 min-w-0">
                <div className="flex items-center gap-2 min-w-0">
                  <span className="h-7 w-7 rounded-[8px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
                    <LayoutGrid className="h-3.5 w-3.5" strokeWidth={1.9} />
                  </span>
                  <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                    通用扩展中心
                  </h2>
                </div>
                {extSkillsUpdatable > 0 && (
                  <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)] shrink-0 tabular-nums">
                    {extSkillsUpdatable} 可更新
                  </span>
                )}
              </div>

              <div className="min-w-0">
                <div className="text-[12px] font-semibold text-[var(--text-primary)] tabular-nums">
                  共 {extTotalCount} 项扩展
                </div>
                <div className="grid grid-cols-2 min-[760px]:flex min-[760px]:items-center min-[760px]:justify-between gap-x-1.5 gap-y-1 mt-1 text-[11px] text-[var(--text-secondary)] tabular-nums">
                  {(
                    [
                      { id: "mcp", label: "MCP", count: extMcpCount, updatable: 0 },
                      {
                        id: "skills",
                        label: "Skills",
                        count: extSkillsCount,
                        updatable: extSkillsUpdatable,
                      },
                      { id: "plugins", label: "插件", count: extPluginsCount, updatable: 0 },
                      { id: "prompts", label: "预设", count: extPromptsCount, updatable: 0 },
                    ] as const
                  ).map((item) => {
                    const detailText =
                      item.updatable > 0
                        ? `${item.count} 项 · ${item.updatable} 可更新`
                        : `${item.count} 项`;
                    return (
                      <button
                        key={item.id}
                        type="button"
                        data-testid={`open-ext-hub-${item.id}`}
                        onClick={() => onOpenExtensions(item.id)}
                        title={`${item.label}：${detailText}`}
                        className="relative inline-flex items-center gap-1 text-left min-[760px]:justify-center whitespace-nowrap rounded-[5px] px-1 py-0.5 -mx-1 hover:bg-[var(--bg-subtle)] hover:text-[var(--accent)] transition cursor-pointer"
                      >
                        <span aria-hidden="true">
                          {item.label} {item.count}
                        </span>
                        {item.updatable > 0 && (
                          <span
                            aria-hidden="true"
                            className="h-1.5 w-1.5 rounded-full bg-[var(--success)] shrink-0"
                          />
                        )}
                        <span className="sr-only">
                          {item.label} {detailText}
                        </span>
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="mt-auto pt-1">
                <button
                  type="button"
                  data-testid="open-ext-hub"
                  onClick={() => onOpenExtensions()}
                  className="w-full h-[29px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center justify-center gap-1 transition cursor-pointer"
                >
                  <span>打开扩展中心 →</span>
                </button>
              </div>
            </article>
          </section>
        );
      })()}

      {/* Section 3: Compact Bottom Usage & Invite Strip */}
      {(() => {
        if (dashboard?.state.hideGrowthCard) return null;
        const loggedIn = Boolean(dashboard?.account.loggedIn);
        const effectiveBaseUrl = dashboard?.account.baseUrl ?? dashboard?.state.baseUrl;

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
                                fill={
                                  pt.consumeUsd > 0
                                    ? "var(--accent)"
                                    : "var(--border-strong)"
                                }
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
      })()}
    </div>
  );
}
