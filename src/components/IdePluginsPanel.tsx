import { useEffect, useState } from "react";
import {
  AlertTriangle,
  ArrowRight,
  Check,
  ChevronDown,
  ChevronUp,
  Copy,
  Download,
  ExternalLink,
  FolderOpen,
  Layers,
  Loader2,
  RefreshCw,
  RotateCcw,
  RotateCw,
  Sparkles,
  Terminal,
  Trash2,
  Wrench,
} from "lucide-react";
import {
  api,
  type AppMode,
  type DashboardPayload,
  type IdeEditorId,
  type IdeEditorSnapshot,
  type IdePluginId,
  type IdePluginSnapshot,
  type IdePluginsSnapshot,
  type SettingsPatch,
} from "../lib/api";
import { copyTextWithFallback } from "../lib/growth";
import { IdeEditorIcon, IdePluginIcon } from "./BrandIcons";
import {
  IDE_EDITOR_DISPLAY_NAMES,
  IDE_EDITOR_ORDER,
  IDE_PLUGIN_DISPLAY_NAMES,
  IDE_PLUGIN_ORDER,
  formatVersion,
  type NavRoute,
} from "./UiPrimitives";

interface IdePluginsPanelProps {
  dashboard: DashboardPayload | null;
  snapshot: IdePluginsSnapshot | null;
  loading: boolean;
  busyIdeKey: string | null;
  fixingGateway: boolean;
  needsIdeRestart: Partial<Record<IdeEditorId, boolean>>;
  focusedPluginId?: IdePluginId | null;
  onConsumeFocusPlugin?: () => void;
  onRefresh: () => void;
  onSaveLayoutPatch: (patch: SettingsPatch, note?: string) => void;
  onSetIdePluginMode: (editorId: IdeEditorId, pluginId: IdePluginId, mode: AppMode) => void;
  onBatchClaudeCodeMode: (mode: AppMode) => void;
  onInstallIdePlugin: (editorId: IdeEditorId, pluginId: IdePluginId) => void;
  onUninstallIdePlugin: (editorId: IdeEditorId, pluginId: IdePluginId) => void;
  onLaunchIdeEditor: (editorId: IdeEditorId) => void;
  onRestartIdeEditor: (editorId: IdeEditorId) => void;
  onRestoreEditorBackup: (editorId: IdeEditorId) => void;
  onEnsureGateway: () => void;
  onNavigate: (route: NavRoute) => void;
  onOpenModelSquare?: (target: "claude" | "codex" | "antigravity") => void;
  onNotify?: (message: string) => void;
}

function normalizePluginOrder(saved?: readonly IdePluginId[]): IdePluginId[] {
  const out: IdePluginId[] = [];
  if (Array.isArray(saved)) {
    for (const id of saved) {
      if (IDE_PLUGIN_ORDER.includes(id) && !out.includes(id)) {
        out.push(id);
      }
    }
  }
  for (const id of IDE_PLUGIN_ORDER) {
    if (!out.includes(id)) out.push(id);
  }
  return out;
}

function editorCliName(editorId: IdeEditorId): string {
  switch (editorId) {
    case "trae-cn":
      return "trae-cn";
    case "vscode":
      return "code";
    case "vscode-insiders":
      return "code-insiders";
    case "cursor":
      return "cursor";
    case "windsurf":
      return "windsurf";
  }
}

function modeLabel(modeOpt: AppMode): string {
  if (modeOpt === "official") return "官方";
  if (modeOpt === "fusion") return "融合";
  return "Tako";
}

function installedGridClass(count: number): string {
  if (count <= 1) return "grid-cols-1";
  if (count === 2) return "grid-cols-2";
  if (count === 3) return "grid-cols-2 min-[680px]:grid-cols-3";
  if (count === 4) return "grid-cols-2 min-[720px]:grid-cols-4";
  return "grid-cols-2 min-[720px]:grid-cols-5";
}

export function IdePluginsPanel({
  dashboard,
  snapshot,
  loading,
  busyIdeKey,
  fixingGateway,
  needsIdeRestart,
  focusedPluginId = null,
  onConsumeFocusPlugin,
  onRefresh,
  onSaveLayoutPatch,
  onSetIdePluginMode,
  onBatchClaudeCodeMode,
  onInstallIdePlugin,
  onUninstallIdePlugin,
  onLaunchIdeEditor,
  onRestartIdeEditor,
  onRestoreEditorBackup,
  onEnsureGateway,
  onNavigate,
  onOpenModelSquare,
  onNotify,
}: IdePluginsPanelProps) {
  const editors = snapshot?.editors ?? [];
  const editorsById = new Map(editors.map((e) => [e.id, e]));
  const installedEditorIds = IDE_EDITOR_ORDER.filter((id) => Boolean(editorsById.get(id)?.installed));
  const uninstalledEditorIds = IDE_EDITOR_ORDER.filter((id) => !editorsById.get(id)?.installed);

  const recommendedInstalled =
    snapshot?.recommendedEditor && editorsById.get(snapshot.recommendedEditor)?.installed
      ? snapshot.recommendedEditor
      : installedEditorIds[0];
  const selectedEditorId: IdeEditorId =
    dashboard?.state.selectedIdeEditor ??
    recommendedInstalled ??
    snapshot?.recommendedEditor ??
    "vscode";
  const activeEditor: IdeEditorSnapshot | null =
    editorsById.get(selectedEditorId) ?? editors[0] ?? null;

  const pluginOrder = normalizePluginOrder(dashboard?.state.idePluginOrder);
  const pluginsById = new Map((activeEditor?.plugins ?? []).map((p) => [p.id, p]));
  const orderedPlugins = pluginOrder
    .map((id) => pluginsById.get(id))
    .filter((p): p is IdePluginSnapshot => Boolean(p));

  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [confirmRestoreEditor, setConfirmRestoreEditor] = useState<IdeEditorId | null>(null);
  const [expandedDiag, setExpandedDiag] = useState<Partial<Record<IdePluginId, boolean>>>({});
  const [uninstalledExpanded, setUninstalledExpanded] = useState(false);
  const [preconfigExpanded, setPreconfigExpanded] = useState<Partial<Record<IdeEditorId, boolean>>>(
    {},
  );

  useEffect(() => {
    if (!focusedPluginId) return;
    setExpandedDiag((prev) => ({ ...prev, [focusedPluginId]: true }));
    const el = document.querySelector(`[data-testid="ide-detail-card-${focusedPluginId}"]`);
    if (el) {
      el.scrollIntoView({ behavior: "smooth", block: "nearest" });
    }
    const timer = window.setTimeout(() => {
      onConsumeFocusPlugin?.();
    }, 1800);
    return () => window.clearTimeout(timer);
  }, [focusedPluginId, onConsumeFocusPlugin]);

  const handleCopy = async (key: string, text: string, label: string) => {
    const ok = await copyTextWithFallback(text);
    if (ok) {
      setCopiedKey(key);
      window.setTimeout(() => {
        setCopiedKey((prev) => (prev === key ? null : prev));
      }, 1600);
      onNotify?.(`${label}已复制`);
    } else {
      onNotify?.(`复制${label}失败，请手动选中复制`);
    }
  };

  const handleOpenPath = async (rawPath: string) => {
    try {
      await api.openLocalPath(rawPath);
    } catch (err) {
      onNotify?.(String(err));
    }
  };

  const loggedIn = Boolean(dashboard?.account.loggedIn);
  const installedEditorsCount = snapshot?.installedEditorCount ?? installedEditorIds.length;
  const gatewayHealthy = Boolean(snapshot?.localGatewayHealthy ?? dashboard?.localGatewayHealthy);
  const gatewayUrl = snapshot?.localGatewayUrl ?? dashboard?.localGatewayUrl ?? "http://127.0.0.1:18419";
  const computedActiveTakoCount = editors.reduce(
    (sum, ed) => sum + ed.plugins.filter((p) => p.mode !== "official").length,
    0,
  );
  const activeTakoCount = snapshot?.activeTakoPluginCount ?? computedActiveTakoCount;
  const showGatewayIndicator = activeTakoCount > 0 || !gatewayHealthy;

  const activeRestartNeeded = Boolean(activeEditor && needsIdeRestart[activeEditor.id]);
  const editorBusy = Boolean(
    activeEditor &&
      (busyIdeKey === `${activeEditor.id}:launch` ||
        busyIdeKey === `${activeEditor.id}:restart` ||
        busyIdeKey === `${activeEditor.id}:restore`),
  );
  const batchBusy = busyIdeKey === "batch:claude-code";
  const activeIsUninstalled = Boolean(activeEditor && !activeEditor.installed);
  const showUninstalledList =
    uninstalledExpanded || installedEditorIds.length === 0 || activeIsUninstalled;
  const showPluginCards = Boolean(
    activeEditor && (activeEditor.installed || preconfigExpanded[activeEditor.id]),
  );

  return (
    <div data-testid="ide-plugins-panel" className="tako-page-subpage flex flex-col">
      {/* Compact Header & Active Gateway Strip */}
      <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden">
        <div className="tako-panel-head flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex items-center gap-2 flex-wrap min-w-0">
            <h1 className="text-[15px] font-semibold tracking-[-0.015em] text-[var(--text-primary)]">
              IDE 插件管理
            </h1>
            {showGatewayIndicator && (
              <span
                data-testid="ide-gateway-indicator"
                title={gatewayHealthy ? `本地网关地址：${gatewayUrl}` : "本地统一网关未运行"}
                className={`text-[11px] font-medium px-2 py-0.5 rounded-full inline-flex items-center gap-1 ${
                  gatewayHealthy
                    ? "bg-[var(--success-soft)] text-[var(--success)]"
                    : "bg-[var(--warning-soft)] text-[var(--warning)]"
                }`}
              >
                <span
                  className={`h-1.5 w-1.5 rounded-full ${
                    gatewayHealthy ? "bg-[var(--success)]" : "bg-[var(--warning)]"
                  }`}
                />
                <span>{gatewayHealthy ? "本地网关正常" : "本地网关未运行"}</span>
              </span>
            )}
          </div>

          <div className="flex items-center gap-2 shrink-0">
            {!gatewayHealthy && (
              <button
                type="button"
                data-testid="ide-gateway-fix-btn"
                disabled={fixingGateway}
                onClick={onEnsureGateway}
                className="h-8 px-3 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-60"
              >
                <Wrench className={`h-3.5 w-3.5 ${fixingGateway ? "animate-spin" : ""}`} />
                <span>{fixingGateway ? "启动中..." : "启动网关"}</span>
              </button>
            )}
            <button
              type="button"
              data-testid="ide-plugins-refresh-btn"
              disabled={loading}
              onClick={onRefresh}
              className="h-8 px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-60"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
              <span>刷新检测</span>
            </button>
          </div>
        </div>

        {!loggedIn && (
          <div className="tako-panel-body py-2 border-t border-[var(--border)] bg-[var(--warning-soft)]/60 flex items-center gap-2 text-[12px] text-[var(--warning)]">
            <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
            <span>未登录 Tako 账号，请先完成登录或填入 API Key 后再切换 Tako 模式。</span>
          </div>
        )}
      </section>

      {/* Detected Editors Selector + Collapsed Uninstalled Summary */}
      <section className="flex flex-col gap-2 min-w-0">
        <div className="flex flex-wrap items-center justify-between gap-2 px-0.5">
          <h2 className="text-[12.5px] font-semibold text-[var(--text-secondary)]">
            已检测编辑器（{installedEditorsCount}/{IDE_EDITOR_ORDER.length}）
          </h2>
          {installedEditorsCount > 1 && (
            <div className="flex items-center gap-1.5">
              <span className="text-[11px] text-[var(--text-muted)] hidden sm:inline">
                Claude Code 批量：
              </span>
              <button
                type="button"
                data-testid="ide-batch-claude-tako"
                disabled={batchBusy || !loggedIn}
                onClick={() => onBatchClaudeCodeMode("tako")}
                className="h-6 px-2.5 rounded-full border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:bg-[var(--accent-border)] text-[var(--accent)] text-[11px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-50"
              >
                <Layers className="h-3 w-3" />
                <span>{batchBusy ? "同步中..." : "全部切 Tako"}</span>
              </button>
              <button
                type="button"
                data-testid="ide-batch-claude-official"
                disabled={batchBusy}
                onClick={() => onBatchClaudeCodeMode("official")}
                className="h-6 px-2.5 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] text-[11px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-50"
              >
                <span>全部切官方</span>
              </button>
            </div>
          )}
        </div>

        {installedEditorIds.length > 0 && (
          <div className={`grid ${installedGridClass(installedEditorIds.length)} gap-2`}>
            {installedEditorIds.map((editorId) => {
              const ed = editorsById.get(editorId);
              const selected = activeEditor?.id === editorId;
              const takoCount = (ed?.plugins ?? []).filter((p) => p.mode !== "official").length;
              const installedPluginCount = (ed?.plugins ?? []).filter((p) => p.installed).length;
              const totalPlugins = Math.max(ed?.plugins.length ?? 0, IDE_PLUGIN_ORDER.length);
              return (
                <button
                  key={editorId}
                  type="button"
                  data-testid={`ide-panel-editor-${editorId}`}
                  onClick={() => {
                    setConfirmRestoreEditor(null);
                    onSaveLayoutPatch({ selectedIdeEditor: editorId });
                  }}
                  className={`tako-card-surface border text-left px-3 py-2 flex flex-col gap-1 transition cursor-pointer ${
                    selected
                      ? "border-[var(--accent)] bg-[var(--accent-soft)]/45 shadow-[var(--shadow-segment)]"
                      : "border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)]"
                  }`}
                >
                  <div className="flex items-center justify-between gap-2 min-w-0">
                    <div className="flex items-center gap-2 min-w-0">
                      <IdeEditorIcon editorId={editorId} className="h-5 w-5" />
                      <span className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                        {IDE_EDITOR_DISPLAY_NAMES[editorId]}
                      </span>
                    </div>
                    {ed?.running ? (
                      <span className="inline-flex items-center gap-1 text-[10.5px] text-[var(--success)] shrink-0">
                        <span className="tako-live-dot" />
                        <span>运行中</span>
                      </span>
                    ) : (
                      <span className="text-[10.5px] text-[var(--text-secondary)] shrink-0">
                        已安装
                      </span>
                    )}
                  </div>

                  <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)] tabular-nums">
                    <span className="truncate">
                      {ed?.version ? formatVersion(ed.version) : "已检测"}
                    </span>
                    <span
                      className={takoCount > 0 ? "text-[var(--accent)] font-medium shrink-0" : "shrink-0"}
                    >
                      {takoCount > 0
                        ? `${takoCount}/${totalPlugins} Tako`
                        : `${installedPluginCount}/${totalPlugins} 插件`}
                    </span>
                  </div>
                </button>
              );
            })}
          </div>
        )}

        {/* Compact Collapsible Summary for Uninstalled Editors */}
        {uninstalledEditorIds.length > 0 && (
          <div
            data-testid="ide-uninstalled-editors-summary"
            className="rounded-[10px] border border-[var(--border)]/85 bg-[var(--bg-subtle)]/55 px-3 py-2 flex flex-col gap-2"
          >
            <div className="flex items-center justify-between gap-2 text-[11.5px] text-[var(--text-secondary)]">
              <span className="truncate">
                未安装编辑器（{uninstalledEditorIds.length}）：
                <span className="text-[var(--text-muted)]">
                  {uninstalledEditorIds.map((id) => IDE_EDITOR_DISPLAY_NAMES[id]).join("、")}
                </span>
              </span>
              {installedEditorIds.length > 0 && (
                <button
                  type="button"
                  data-testid="ide-uninstalled-editors-toggle"
                  onClick={() => setUninstalledExpanded((v) => !v)}
                  className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--accent)] hover:underline cursor-pointer shrink-0"
                >
                  <span>{showUninstalledList ? "收起" : "查看"}</span>
                  {showUninstalledList ? (
                    <ChevronUp className="h-3 w-3" />
                  ) : (
                    <ChevronDown className="h-3 w-3" />
                  )}
                </button>
              )}
            </div>

            {showUninstalledList && (
              <div
                data-testid="ide-uninstalled-editors-list"
                className="flex flex-wrap items-center gap-1.5"
              >
                {uninstalledEditorIds.map((editorId) => {
                  const selected = activeEditor?.id === editorId;
                  return (
                    <button
                      key={editorId}
                      type="button"
                      data-testid={`ide-panel-editor-${editorId}`}
                      onClick={() => {
                        setConfirmRestoreEditor(null);
                        onSaveLayoutPatch({ selectedIdeEditor: editorId });
                      }}
                      className={`h-7 px-2.5 rounded-[8px] border text-[11.5px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer ${
                        selected
                          ? "border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]"
                          : "border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:border-[var(--border-strong)]"
                      }`}
                    >
                      <IdeEditorIcon editorId={editorId} className="h-3.5 w-3.5" />
                      <span>{IDE_EDITOR_DISPLAY_NAMES[editorId]}</span>
                    </button>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </section>

      {/* Active Editor Controls / Uninstalled Compact State */}
      {activeEditor && (
        <section
          data-testid={activeEditor.installed ? undefined : "ide-editor-uninstalled-card"}
          className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden"
        >
          <div className="tako-panel-head flex flex-wrap items-center justify-between gap-2.5">
            <div className="flex items-center gap-2.5 min-w-0">
              <IdeEditorIcon editorId={activeEditor.id} className="h-6 w-6 shrink-0" />
              <div className="min-w-0">
                <div className="flex items-center gap-1.5 flex-wrap">
                  <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                    {activeEditor.name}
                  </h2>
                  {activeEditor.version && (
                    <span className="text-[11px] text-[var(--text-muted)] tabular-nums">
                      {formatVersion(activeEditor.version)}
                    </span>
                  )}
                  {activeEditor.installed ? (
                    <span
                      className={`text-[10.5px] font-medium px-1.5 py-0.5 rounded ${
                        activeEditor.cliAvailable
                          ? "bg-[var(--success-soft)] text-[var(--success)]"
                          : "bg-[var(--bg-subtle)] text-[var(--text-muted)]"
                      }`}
                    >
                      {activeEditor.cliAvailable ? "CLI 就绪" : "无 CLI"}
                    </span>
                  ) : (
                    <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-muted)]">
                      本机未安装
                    </span>
                  )}
                </div>

                {activeEditor.installed && (
                  <div className="flex items-center gap-1 text-[11px] font-mono text-[var(--text-muted)] mt-0.5 min-w-0">
                    <span className="truncate" title={activeEditor.settingsPath}>
                      {activeEditor.settingsPath}
                    </span>
                    <button
                      type="button"
                      onClick={() =>
                        void handleCopy("editor-settings", activeEditor.settingsPath, "配置路径")
                      }
                      className="p-0.5 rounded hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] cursor-pointer shrink-0"
                      title="复制 settings.json 路径"
                    >
                      {copiedKey === "editor-settings" ? (
                        <Check className="h-3 w-3 text-[var(--success)]" />
                      ) : (
                        <Copy className="h-3 w-3" />
                      )}
                    </button>
                    <button
                      type="button"
                      onClick={() => void handleOpenPath(activeEditor.settingsPath)}
                      className="p-0.5 rounded hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] cursor-pointer shrink-0"
                      title="在系统中定位该文件"
                    >
                      <FolderOpen className="h-3 w-3" />
                    </button>
                  </div>
                )}
              </div>
            </div>

            <div className="flex items-center flex-wrap gap-1.5 shrink-0">
              {activeEditor.installed ? (
                <>
                  <button
                    key="launch-editor"
                    type="button"
                    data-testid="ide-editor-launch-btn"
                    disabled={editorBusy}
                    onClick={() => onLaunchIdeEditor(activeEditor.id)}
                    className="h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-60"
                  >
                    <ExternalLink className="h-3.5 w-3.5 text-[var(--accent)]" />
                    <span>{activeEditor.running ? "切到窗口" : "打开"}</span>
                  </button>
                  <button
                    type="button"
                    data-testid="ide-editor-restart-btn"
                    disabled={editorBusy}
                    onClick={() => onRestartIdeEditor(activeEditor.id)}
                    className={`h-8 px-2.5 rounded-[8px] text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-60 ${
                      activeRestartNeeded
                        ? "bg-[var(--warning-soft)] border border-[var(--warning-border)] text-[var(--warning)]"
                        : "border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)]"
                    }`}
                  >
                    <RotateCw className={`h-3.5 w-3.5 ${editorBusy ? "animate-spin" : ""}`} />
                    <span>{activeRestartNeeded ? "重启生效" : "重启"}</span>
                  </button>
                </>
              ) : (
                <>
                  <button
                    key="download-editor"
                    type="button"
                    onClick={() => void api.openUrl(activeEditor.downloadUrl)}
                    className="h-8 px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer"
                  >
                    <Download className="h-3.5 w-3.5" />
                    <span>下载 {activeEditor.name}</span>
                  </button>
                  {orderedPlugins.length > 0 && (
                    <button
                      type="button"
                      data-testid="ide-uninstalled-preconfig-toggle"
                      onClick={() =>
                        setPreconfigExpanded((prev) => ({
                          ...prev,
                          [activeEditor.id]: !prev[activeEditor.id],
                        }))
                      }
                      className="h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer"
                    >
                      <span>{showPluginCards ? "收起预配" : `底层预配 (${orderedPlugins.length})`}</span>
                      {showPluginCards ? (
                        <ChevronUp className="h-3.5 w-3.5" />
                      ) : (
                        <ChevronDown className="h-3.5 w-3.5" />
                      )}
                    </button>
                  )}
                </>
              )}

              {activeEditor.hasSettingsBackup &&
                (confirmRestoreEditor === activeEditor.id ? (
                  <div className="inline-flex items-center gap-1 rounded-[8px] border border-[var(--warning-border)] bg-[var(--warning-soft)] px-2 h-8">
                    <span className="text-[11px] text-[var(--warning)] font-medium">
                      确认覆盖还原？
                    </span>
                    <button
                      type="button"
                      data-testid="ide-editor-restore-confirm"
                      disabled={editorBusy}
                      onClick={() => {
                        setConfirmRestoreEditor(null);
                        onRestoreEditorBackup(activeEditor.id);
                      }}
                      className="px-2 py-0.5 rounded border border-[var(--warning-border)] bg-[var(--bg-card)] hover:bg-[var(--warning-soft)] text-[var(--warning)] text-[11px] font-semibold cursor-pointer"
                    >
                      恢复
                    </button>
                    <button
                      type="button"
                      onClick={() => setConfirmRestoreEditor(null)}
                      className="px-1.5 py-0.5 rounded text-[11px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
                    >
                      取消
                    </button>
                  </div>
                ) : (
                  <button
                    type="button"
                    data-testid="ide-editor-restore-btn"
                    disabled={editorBusy}
                    onClick={() => setConfirmRestoreEditor(activeEditor.id)}
                    title="还原首次修改前自动备份的原始 settings.json"
                    className="h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/60 hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60"
                  >
                    <RotateCcw className="h-3.5 w-3.5" />
                    <span>恢复备份</span>
                  </button>
                ))}
            </div>
          </div>

          {activeEditor.installed && activeRestartNeeded && (
            <div
              data-testid="ide-editor-restart-banner"
              className="tako-panel-body py-2 border-t border-[var(--warning-border)]/70 bg-[var(--warning-soft)]/70 flex flex-wrap items-center justify-between gap-2 text-[12px] text-[var(--warning)]"
            >
              <div className="flex items-center gap-1.5 min-w-0">
                <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                <span>配置已变更，需重启 {activeEditor.name} 使新模式生效。</span>
              </div>
              <button
                type="button"
                disabled={editorBusy}
                onClick={() => onRestartIdeEditor(activeEditor.id)}
                className="h-6 px-2.5 rounded-[7px] border border-[var(--warning-border)] bg-[var(--bg-card)] hover:bg-[var(--warning-soft)] text-[var(--warning)] text-[11px] font-semibold inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60 shrink-0"
              >
                <RotateCw className={`h-3 w-3 ${editorBusy ? "animate-spin" : ""}`} />
                <span>立即重启</span>
              </button>
            </div>
          )}
        </section>
      )}

      {/* Plugin Management Cards */}
      {loading && !snapshot ? (
        <div className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] p-8 text-center text-[13px] text-[var(--text-secondary)]">
          正在扫描本机编辑器与扩展状态...
        </div>
      ) : showPluginCards && activeEditor ? (
        <div className="flex flex-col gap-2.5 min-w-0">
          {orderedPlugins.map((plugin) => {
            const isFocused = focusedPluginId === plugin.id;
            const modeBusy = busyIdeKey === `${activeEditor.id}:${plugin.id}:mode`;
            const installBusy = busyIdeKey === `${activeEditor.id}:${plugin.id}:install`;
            const uninstallBusy = busyIdeKey === `${activeEditor.id}:${plugin.id}:uninstall`;
            const cardBusy = modeBusy || installBusy || uninstallBusy || editorBusy;
            const hasIssues = plugin.diagnostic.issues.length > 0;
            const diagOpen = Boolean(expandedDiag[plugin.id]) || hasIssues;
            const cliInstallCmd = `${editorCliName(activeEditor.id)} --install-extension ${plugin.extensionId}`;

            return (
              <section
                key={`${activeEditor.id}-${plugin.id}`}
                data-testid={`ide-detail-card-${plugin.id}`}
                className={`tako-card-surface border bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden transition-colors ${
                  isFocused
                    ? "border-[var(--accent)] ring-1 ring-[var(--accent-border)]"
                    : "border-[var(--border)]"
                }`}
              >
                {/* Primary Row: Identity + Mode Switch + Install/Uninstall */}
                <div className="tako-panel-head flex flex-wrap items-center justify-between gap-2.5">
                  <div className="flex items-center gap-2.5 min-w-0">
                    <IdePluginIcon pluginId={plugin.id} className="h-8 w-8 shrink-0" />
                    <div className="flex items-center flex-wrap gap-1.5 min-w-0">
                      <h3 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                        {IDE_PLUGIN_DISPLAY_NAMES[plugin.id]}
                      </h3>
                      {plugin.installed ? (
                        <span className="text-[11px] font-medium px-2 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)] tabular-nums">
                          已安装{plugin.version ? ` ${formatVersion(plugin.version)}` : ""}
                        </span>
                      ) : (
                        <span className="text-[11px] font-medium px-2 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-muted)]">
                          未安装
                        </span>
                      )}
                      {plugin.mcpEnabled && (
                        <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)] inline-flex items-center gap-1">
                          <Sparkles className="h-2.5 w-2.5" />
                          <span>MCP</span>
                        </span>
                      )}
                      {hasIssues && (
                        <span className="text-[10.5px] font-semibold px-1.5 py-0.5 rounded-full bg-[var(--warning-soft)] text-[var(--warning)]">
                          需检查
                        </span>
                      )}
                    </div>
                  </div>

                  <div className="flex items-center flex-wrap gap-2 shrink-0">
                    <div className="inline-flex p-0.5 rounded-[9px] bg-[var(--bg-pill)] border border-[var(--border)]">
                      {plugin.supportedModes.map((modeOpt) => {
                        const active = plugin.mode === modeOpt;
                        return (
                          <button
                            key={modeOpt}
                            type="button"
                            data-testid={`ide-detail-mode-${plugin.id}-${modeOpt}`}
                            disabled={cardBusy}
                            onClick={() => onSetIdePluginMode(activeEditor.id, plugin.id, modeOpt)}
                            className={`h-[26px] px-2.5 rounded-[7px] text-[12px] transition cursor-pointer disabled:opacity-60 ${
                              active
                                ? "bg-[var(--bg-card)] font-semibold shadow-[var(--shadow-segment)]"
                                : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                            }`}
                            style={
                              active
                                ? {
                                    color:
                                      modeOpt === "official"
                                        ? "var(--text-primary)"
                                        : "var(--accent)",
                                  }
                                : undefined
                            }
                          >
                            {modeLabel(modeOpt)}
                          </button>
                        );
                      })}
                    </div>

                    {modeBusy && (
                      <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--accent)]" />
                    )}

                    {activeEditor.installed && activeEditor.cliAvailable ? (
                      plugin.installed ? (
                        <button
                          type="button"
                          data-testid={`ide-detail-uninstall-${plugin.id}`}
                          disabled={cardBusy}
                          onClick={() => onUninstallIdePlugin(activeEditor.id, plugin.id)}
                          className="h-7 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)] hover:border-[var(--danger)]/30 text-[11.5px] font-medium text-[var(--text-secondary)] inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-50"
                        >
                          {uninstallBusy ? (
                            <Loader2 className="h-3 w-3 animate-spin" />
                          ) : (
                            <Trash2 className="h-3 w-3" />
                          )}
                          <span>{uninstallBusy ? "卸载中" : "卸载"}</span>
                        </button>
                      ) : (
                        <button
                          type="button"
                          data-testid={`ide-detail-install-${plugin.id}`}
                          disabled={cardBusy}
                          onClick={() => onInstallIdePlugin(activeEditor.id, plugin.id)}
                          className="h-7 px-2.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60"
                        >
                          {installBusy ? (
                            <Loader2 className="h-3 w-3 animate-spin" />
                          ) : (
                            <Download className="h-3 w-3" />
                          )}
                          <span>{installBusy ? "安装中..." : "安装插件"}</span>
                        </button>
                      )
                    ) : !plugin.installed ? (
                      <button
                        type="button"
                        onClick={() => void handleCopy(`cli-${plugin.id}`, cliInstallCmd, "安装命令")}
                        className="h-7 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/70 hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer"
                        title={`复制命令：${cliInstallCmd}`}
                      >
                        {copiedKey === `cli-${plugin.id}` ? (
                          <Check className="h-3 w-3 text-[var(--success)]" />
                        ) : (
                          <Terminal className="h-3 w-3" />
                        )}
                        <span>复制安装命令</span>
                      </button>
                    ) : null}
                  </div>
                </div>

                {/* Compact Secondary Footer: Quick Links & Diagnostics Disclosure */}
                <div className="tako-panel-body py-2 border-t border-[var(--border)]/70 bg-[var(--bg-subtle)]/35 flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center flex-wrap gap-1.5">
                    {onOpenModelSquare && (
                      <button
                        type="button"
                        data-testid={`ide-detail-models-${plugin.id}`}
                        onClick={() =>
                          onOpenModelSquare(
                            plugin.id === "claude-code"
                              ? "claude"
                              : plugin.id === "codex"
                                ? "codex"
                                : "antigravity",
                          )
                        }
                        className="h-6 px-2 rounded-full border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:bg-[var(--accent)] hover:text-white text-[11px] font-medium text-[var(--accent)] inline-flex items-center gap-1 transition cursor-pointer"
                      >
                        <span>配置模型</span>
                        <ArrowRight className="h-2.5 w-2.5" />
                      </button>
                    )}

                    {plugin.sharedWithAppId && (
                      <button
                        type="button"
                        data-testid={`ide-detail-jump-desktop-${plugin.id}`}
                        onClick={() => onNavigate(plugin.sharedWithAppId!)}
                        className="h-6 px-2 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer"
                      >
                        <span>
                          {plugin.id === "codex" ? "Codex 桌面设置" : "Antigravity 专用密钥"}
                        </span>
                        <ArrowRight className="h-2.5 w-2.5 text-[var(--accent)]" />
                      </button>
                    )}
                  </div>

                  <button
                    type="button"
                    data-testid={`ide-detail-diag-toggle-${plugin.id}`}
                    onClick={() =>
                      setExpandedDiag((prev) => ({ ...prev, [plugin.id]: !diagOpen }))
                    }
                    className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--accent)] cursor-pointer shrink-0"
                  >
                    <span>{diagOpen ? "收起诊断" : "诊断与路径"}</span>
                    {diagOpen ? (
                      <ChevronUp className="h-3 w-3" />
                    ) : (
                      <ChevronDown className="h-3 w-3" />
                    )}
                  </button>
                </div>

                {/* Collapsible Diagnostic Details & Config Paths */}
                {diagOpen && (
                  <div className="tako-panel-body py-2.5 border-t border-[var(--border)]/70 bg-[var(--bg-canvas)]/55 flex flex-col gap-2 text-[11.5px]">
                    {hasIssues && (
                      <div className="rounded-[8px] border border-[var(--warning-border)] bg-[var(--warning-soft)] px-2.5 py-1.5 flex flex-col gap-1 text-[var(--warning)]">
                        {plugin.diagnostic.issues.map((issue, idx) => (
                          <div key={idx} className="flex items-start gap-1.5">
                            <AlertTriangle className="h-3.5 w-3.5 mt-0.5 shrink-0" />
                            <span>{issue}</span>
                          </div>
                        ))}
                      </div>
                    )}

                    <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-[var(--text-secondary)]">
                      <span>{plugin.restartHint}</span>
                      <button
                        type="button"
                        onClick={() =>
                          void handleCopy(`ext-${plugin.id}`, plugin.extensionId, "扩展 ID")
                        }
                        title="点击复制 Marketplace 扩展 ID"
                        className="font-mono px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] inline-flex items-center gap-1 cursor-pointer shrink-0"
                      >
                        <span>{plugin.extensionId}</span>
                        {copiedKey === `ext-${plugin.id}` ? (
                          <Check className="h-2.5 w-2.5 text-[var(--success)]" />
                        ) : (
                          <Copy className="h-2.5 w-2.5 opacity-70" />
                        )}
                      </button>
                    </div>

                    {plugin.configPaths.length > 0 && (
                      <div className="flex flex-col gap-1 pt-1 border-t border-[var(--border)]/60">
                        {plugin.configPaths.map((cfgPath, idx) => (
                          <div
                            key={idx}
                            className="flex items-center justify-between gap-2 font-mono text-[11px] text-[var(--text-muted)]"
                          >
                            <span className="truncate" title={cfgPath}>
                              {cfgPath}
                            </span>
                            <div className="flex items-center gap-1 shrink-0">
                              <button
                                type="button"
                                onClick={() =>
                                  void handleCopy(`cfg-${plugin.id}-${idx}`, cfgPath, "路径")
                                }
                                className="px-1.5 py-0.5 rounded hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] cursor-pointer"
                              >
                                {copiedKey === `cfg-${plugin.id}-${idx}` ? "已复制" : "复制"}
                              </button>
                              <button
                                type="button"
                                onClick={() => void handleOpenPath(cfgPath)}
                                className="px-1.5 py-0.5 rounded hover:bg-[var(--bg-subtle)] text-[var(--accent)] cursor-pointer"
                              >
                                定位
                              </button>
                            </div>
                          </div>
                        ))}
                      </div>
                    )}

                    {plugin.diagnostic.notes.length > 0 && (
                      <ul className="list-disc pl-4 space-y-0.5 text-[11px] text-[var(--text-secondary)] pt-1 border-t border-[var(--border)]/60">
                        {plugin.diagnostic.notes.map((note, idx) => (
                          <li key={idx} className="break-all">
                            {note}
                          </li>
                        ))}
                      </ul>
                    )}
                  </div>
                )}
              </section>
            );
          })}
        </div>
      ) : null}
    </div>
  );
}
