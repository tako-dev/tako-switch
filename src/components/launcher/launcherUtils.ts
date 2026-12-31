import type {
  AppId,
  AppMode,
  AppSnapshot,
  AppUpdateStatus,
  CliToolId,
  CliToolsSnapshot,
  CliToolUpdateEntry,
  CliUpdateInfo,
  CloudSeatLaunchTarget,
  CloudSeatsSnapshot,
  DashboardPayload,
  EdgeOneSiteRecord,
  EdgeOneStatus,
  ExtensionsSummary,
  GrowthSnapshot,
  HomeEntryGroup,
  HomeEntryView,
  IdeEditorId,
  IdeEditorSnapshot,
  IdePluginId,
  IdePluginSnapshot,
  IdePluginsSnapshot,
  InstallProgressEvent,
  SettingsPatch,
  UiMode,
  UiPatchProgressEvent,
} from "../../lib/api";
import type { McpToolKey } from "../McpInlineTheater";
import type { ExtensionTab, NavRoute } from "../UiPrimitives";

export interface SelfUpdateSummary {
  status: "idle" | "checking" | "latest" | "available" | "downloading" | "installing" | "error";
  version?: string;
  source?: string;
  percent?: number;
}

export interface OverviewPanelProps {
  uiMode?: UiMode;
  onExpandFullView?: () => void;
  dashboard: DashboardPayload | null;
  loading: boolean;
  onOAuthLogin?: () => void;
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

export const MODE_OPTIONS: { id: "official" | "tako"; label: string }[] = [
  { id: "official", label: "官方" },
  { id: "tako", label: "Tako" },
];

export const IDE_CODEX_MODE_OPTIONS: { id: AppMode; label: string }[] = [
  { id: "official", label: "官方" },
  { id: "fusion", label: "融合" },
  { id: "tako", label: "全托管" },
];

export const DEFAULT_HOME_GROUPS: HomeEntryGroup[] = ["desktop", "cli", "ide"];

export const HOME_VIEW_OPTIONS: { id: HomeEntryView; label: string }[] = [
  { id: "desktop", label: "桌面客户端" },
  { id: "cli", label: "终端 CLI" },
  { id: "ide", label: "IDE 插件" },
];

export function normalizeOrder<T>(saved: readonly T[] | undefined, canonical: readonly T[]): T[] {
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

export function reorderArray<T>(items: readonly T[], fromIndex: number, toIndex: number): T[] {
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

export function sameOrder<T>(a: readonly T[], b: readonly T[]): boolean {
  return a.length === b.length && a.every((item, idx) => item === b[idx]);
}

export function briefIdePluginSummary(
  plugin: IdePluginSnapshot,
  editor: IdeEditorSnapshot | null,
): string {
  const parts: string[] = [];
  if (!editor?.installed) {
    if (plugin.id !== "claude-code" && plugin.mode !== "official") {
      parts.push(
        plugin.mode === "fusion"
          ? "融合配置已就绪 · 待安装编辑器"
          : "Tako 配置已就绪 · 待安装编辑器",
      );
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

export function idePluginModeTooltip(pluginId: IdePluginId, mode: AppMode): string {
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

export function modeOptionTooltip(appId: AppId, mode: AppMode): string {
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
