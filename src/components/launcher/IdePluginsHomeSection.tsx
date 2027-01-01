import { useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  Download,
  ExternalLink,
  GripVertical,
  Loader2,
  RotateCw,
  SlidersHorizontal,
} from "lucide-react";
import {
  api,
  type AppId,
  type AppMode,
  type IdeEditorId,
  type IdeEditorSnapshot,
  type IdePluginId,
  type IdePluginSnapshot,
  type IdePluginsSnapshot,
} from "../../lib/api";
import { IdeEditorIcon, IdePluginIcon } from "../BrandIcons";
import {
  IDE_EDITOR_DISPLAY_NAMES,
  IDE_EDITOR_ORDER,
  IDE_EDITOR_SHORT_NAMES,
  IDE_PLUGIN_DISPLAY_NAMES,
  formatVersion,
} from "../UiPrimitives";
import {
  IDE_CODEX_MODE_OPTIONS,
  MODE_OPTIONS,
  briefIdePluginSummary,
  idePluginModeTooltip,
} from "./launcherUtils";

interface IdePluginsHomeSectionProps {
  ideSnapshot: IdePluginsSnapshot | null;
  ideLoading: boolean;
  editorsById: Map<IdeEditorId, IdeEditorSnapshot>;
  activeEditor: IdeEditorSnapshot | null;
  orderedIdePlugins: IdePluginSnapshot[];
  editingOrder: boolean;
  busyIdeKey: string | null;
  needsIdeRestart: Partial<Record<IdeEditorId, boolean>>;
  onSelectEditor: (editorId: IdeEditorId) => void;
  onReorderIdePlugins: (fromIndex: number, toIndex: number) => void;
  onSetIdePluginMode: (editorId: IdeEditorId, pluginId: IdePluginId, mode: AppMode) => void;
  onInstallIdePlugin: (editorId: IdeEditorId, pluginId: IdePluginId) => void;
  onLaunchIdeEditor: (editorId: IdeEditorId) => void;
  onRestartIdeEditor: (editorId: IdeEditorId) => void;
  onOpenIdePlugins: (editorId?: IdeEditorId, pluginId?: IdePluginId) => void;
  onOpenModelSquare: (target?: AppId) => void;
}

export function IdePluginsHomeSection({
  ideSnapshot,
  ideLoading,
  editorsById,
  activeEditor,
  orderedIdePlugins,
  editingOrder,
  busyIdeKey,
  needsIdeRestart,
  onSelectEditor,
  onReorderIdePlugins,
  onSetIdePluginMode,
  onInstallIdePlugin,
  onLaunchIdeEditor,
  onRestartIdeEditor,
  onOpenIdePlugins,
  onOpenModelSquare,
}: IdePluginsHomeSectionProps) {
  const [draggingIdePluginId, setDraggingIdePluginId] = useState<IdePluginId | null>(null);
  const [dragOverIdePluginId, setDragOverIdePluginId] = useState<IdePluginId | null>(null);

  const editorRestartNeeded = Boolean(activeEditor && needsIdeRestart[activeEditor.id]);
  const editorBusy = Boolean(
    activeEditor &&
      (busyIdeKey === `${activeEditor.id}:launch` ||
        busyIdeKey === `${activeEditor.id}:restart`),
  );

  return (
    <section
      data-testid="overview-ide-section"
      className="tako-pro-only flex flex-col gap-2 min-w-0"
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
                  onClick={() => onSelectEditor(editorId)}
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
            const modeChoices = plugin.id === "codex" ? IDE_CODEX_MODE_OPTIONS : MODE_OPTIONS;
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
                    onReorderIdePlugins(fromIdx, pluginIndex);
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
                        onClick={() => onReorderIdePlugins(pluginIndex, pluginIndex - 1)}
                        aria-label={`上移 ${IDE_PLUGIN_DISPLAY_NAMES[plugin.id]}`}
                        className="h-6 w-6 rounded-[6px] border border-[var(--border)] bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center transition cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed"
                      >
                        <ArrowUp className="h-3 w-3" />
                      </button>
                      <button
                        type="button"
                        data-testid={`ide-order-down-${plugin.id}`}
                        disabled={pluginIndex === orderedIdePlugins.length - 1}
                        onClick={() => onReorderIdePlugins(pluginIndex, pluginIndex + 1)}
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
                          <span className="text-[10px] font-medium px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-secondary)] shrink-0">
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
                      plugin.id === "codex"
                        ? "w-[138px] min-[860px]:w-[152px] grid-cols-3"
                        : "w-[108px] min-[860px]:w-[116px] grid-cols-2"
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
}
