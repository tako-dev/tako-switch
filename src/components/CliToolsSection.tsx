import { useEffect, useRef, useState } from "react";
import {
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Download,
  FolderOpen,
  KeyRound,
  Loader2,
  Play,
  RefreshCw,
  SlidersHorizontal,
  Sparkles,
  Terminal,
} from "lucide-react";
import type {
  AppMode,
  CliToolId,
  CliToolsSnapshot,
} from "../lib/api";
import { copyTextWithFallback } from "../lib/growth";
import { CliToolIcon } from "./BrandIcons";
import { formatVersion } from "./UiPrimitives";

interface CliToolsSectionProps {
  snapshot: CliToolsSnapshot | null;
  loading: boolean;
  loggedIn: boolean;
  busyCliKey: string | null;
  preferredTerminal?: string | null;
  cliWorkDir?: string | null;
  onOpenCliDetail: (toolId: CliToolId) => void;
  onSetMode: (toolId: CliToolId, mode: AppMode) => void;
  onInstallTakoCli: () => void;
  onInstallCliTool: (toolId: CliToolId) => void;
  onSyncTakoCliAuth: () => void;
  onLaunchInTerminal: (
    toolId: CliToolId,
    terminalId?: string | null,
    workDir?: string | null,
  ) => void;
  onSelectTerminal: (terminalId: string) => void;
  onChangeWorkDir: (workDir: string) => void;
  onRefresh: () => void;
  onNotify: (message: string) => void;
}

export function CliToolsSection({
  snapshot,
  loading,
  loggedIn,
  busyCliKey,
  preferredTerminal,
  cliWorkDir,
  onOpenCliDetail,
  onSetMode,
  onInstallTakoCli,
  onInstallCliTool,
  onSyncTakoCliAuth,
  onLaunchInTerminal,
  onSelectTerminal,
  onChangeWorkDir,
  onRefresh,
  onNotify,
}: CliToolsSectionProps) {
  const [termPopOpen, setTermPopOpen] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [draftWorkDir, setDraftWorkDir] = useState(
    cliWorkDir || snapshot?.defaultWorkDir || "~",
  );
  const termPopRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const nextDir = cliWorkDir || snapshot?.defaultWorkDir;
    if (nextDir) setDraftWorkDir(nextDir);
  }, [cliWorkDir, snapshot?.defaultWorkDir]);

  useEffect(() => {
    if (!termPopOpen) return;
    const onDown = (e: MouseEvent) => {
      if (termPopRef.current && !termPopRef.current.contains(e.target as Node)) {
        setTermPopOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setTermPopOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [termPopOpen]);

  const tools = snapshot?.tools ?? [];
  const takoCli = snapshot?.takoCli;
  const terminals = snapshot?.terminals ?? [];
  const installedTerms = terminals.filter((t) => t.installed);
  const missingTerms = terminals.filter((t) => !t.installed);

  const activeTermId =
    preferredTerminal && installedTerms.some((t) => t.id === preferredTerminal)
      ? preferredTerminal
      : snapshot?.recommendedTerminalId || installedTerms[0]?.id || "terminal-app";
  const activeTerm =
    terminals.find((t) => t.id === activeTermId) ??
    installedTerms[0] ?? {
      id: "terminal-app",
      name: "系统终端",
      subtitle: "默认终端",
      installed: true,
      launchMethod: "applescript",
    };

  const installedCount = tools.filter((t) => t.installed).length;
  const takoEngineBusy = busyCliKey === "tako-cli:install";
  const syncAuthBusy = busyCliKey === "tako-cli:sync-auth";

  const handleCopyCommand = async (key: string, cmd: string, label: string) => {
    const ok = await copyTextWithFallback(cmd);
    if (ok) {
      setCopiedId(key);
      window.setTimeout(() => {
        setCopiedId((prev) => (prev === key ? null : prev));
      }, 1600);
      onNotify(`已复制${label}：${cmd}`);
    } else {
      onNotify("复制失败，请手动复制命令");
    }
  };

  return (
    <section
      data-testid="overview-cli-section"
      className="flex flex-col gap-2.5 min-w-0"
    >
      {/* Section Header + Terminal Picker */}
      <div className="flex flex-wrap items-center justify-between gap-2 px-0.5 min-w-0">
        <div className="flex items-center flex-wrap gap-2 min-w-0">
          <span className="text-[12px] font-semibold text-[var(--text-secondary)]">
            终端 CLI 工具
          </span>
          {tools.length > 0 && (
            <span className="text-[11px] font-medium px-2 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-secondary)] tabular-nums">
              已安装 {installedCount}/{tools.length}
            </span>
          )}
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          {/* Terminal Picker Popover */}
          <div className="relative" ref={termPopRef}>
            <button
              type="button"
              data-testid="cli-terminal-picker-trigger"
              onClick={() => setTermPopOpen((prev) => !prev)}
              title="选择一键启动终端与默认工作目录"
              className="h-7 px-2.5 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer"
            >
              <Terminal className="h-3 w-3 text-[var(--accent)] shrink-0" />
              <span className="max-w-[110px] truncate">{activeTerm.name}</span>
              <ChevronDown className="h-3 w-3 text-[var(--text-muted)] shrink-0" />
            </button>

            {termPopOpen && (
              <div className="absolute right-0 mt-1.5 w-[280px] rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] p-2.5 z-40 flex flex-col gap-2">
                <div className="flex items-center justify-between px-1">
                  <span className="text-[11px] font-semibold text-[var(--text-secondary)]">
                    选择启动终端
                  </span>
                  <span className="text-[10.5px] text-[var(--text-muted)]">
                    已检测 {installedTerms.length} 个
                  </span>
                </div>

                <div className="flex flex-col gap-0.5">
                  {installedTerms.map((term) => {
                    const selected = term.id === activeTerm.id;
                    return (
                      <button
                        key={term.id}
                        type="button"
                        onClick={() => {
                          onSelectTerminal(term.id);
                          setTermPopOpen(false);
                        }}
                        className={`w-full text-left px-2.5 py-2 rounded-[8px] flex items-center justify-between gap-2 transition cursor-pointer ${
                          selected
                            ? "bg-[var(--accent-soft)] text-[var(--accent)]"
                            : "hover:bg-[var(--bg-subtle)] text-[var(--text-primary)]"
                        }`}
                      >
                        <div className="min-w-0">
                          <div className="text-[12px] font-semibold truncate">
                            {term.name}
                          </div>
                          <div className="text-[10.5px] text-[var(--text-muted)] truncate">
                            {term.subtitle}
                          </div>
                        </div>
                        {selected && <Check className="h-3.5 w-3.5 shrink-0" />}
                      </button>
                    );
                  })}

                  {missingTerms.length > 0 && (
                    <div className="pt-1.5 mt-1 border-t border-[var(--border)]">
                      <div className="px-1.5 pb-1 text-[10px] text-[var(--text-muted)]">
                        未安装
                      </div>
                      {missingTerms.map((term) => (
                        <div
                          key={term.id}
                          className="px-2.5 py-1 text-[11.5px] text-[var(--text-muted)] opacity-60 flex items-center justify-between"
                        >
                          <span>{term.name}</span>
                          <span className="text-[10px]">未检测到</span>
                        </div>
                      ))}
                    </div>
                  )}
                </div>

                <div className="pt-2 border-t border-[var(--border)] flex flex-col gap-1.5">
                  <label className="text-[10.5px] font-medium text-[var(--text-secondary)] flex items-center gap-1 px-0.5">
                    <FolderOpen className="h-3 w-3 text-[var(--text-muted)]" />
                    <span>默认工作目录</span>
                  </label>
                  <div className="flex items-center gap-1.5">
                    <input
                      type="text"
                      value={draftWorkDir}
                      onChange={(e) => setDraftWorkDir(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") {
                          onChangeWorkDir(draftWorkDir.trim() || "~");
                          setTermPopOpen(false);
                        }
                      }}
                      placeholder="~/projects"
                      className="flex-1 min-w-0 h-7 px-2 rounded-[7px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[11.5px] font-mono text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
                    />
                    <button
                      type="button"
                      onClick={() => {
                        onChangeWorkDir(draftWorkDir.trim() || "~");
                        setTermPopOpen(false);
                      }}
                      className="h-7 px-2.5 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11px] font-medium cursor-pointer shrink-0"
                    >
                      保存
                    </button>
                  </div>
                </div>
              </div>
            )}
          </div>

          <button
            type="button"
            onClick={onRefresh}
            disabled={loading}
            title="重新扫描本机 CLI 与 Tako CLI 状态"
            className="h-7 w-7 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center transition cursor-pointer disabled:opacity-50"
          >
            <RefreshCw className={`h-3 w-3 ${loading ? "animate-spin" : ""}`} />
          </button>
        </div>
      </div>

      {/* Tako CLI Engine Status Strip */}
      {takoCli && (
        <div
          data-testid="tako-cli-engine-banner"
          className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2.5"
        >
          <div className="flex items-center gap-2.5 min-w-0 flex-1">
            <span
              className={`h-7 w-7 rounded-[8px] inline-flex items-center justify-center shrink-0 ${
                takoCli.installed
                  ? "bg-[var(--accent-soft)] text-[var(--accent)]"
                  : "bg-[var(--warning-soft)] text-[var(--warning)]"
              }`}
            >
              <Sparkles className="h-3.5 w-3.5" />
            </span>
            <div className="min-w-0">
              <div className="flex items-center flex-wrap gap-1.5">
                <span className="text-[12.5px] font-semibold text-[var(--text-primary)]">
                  Tako CLI 驱动引擎
                </span>
                {takoCli.installed ? (
                  <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)] tabular-nums">
                    已就绪{takoCli.version ? ` ${formatVersion(takoCli.version)}` : ""}
                  </span>
                ) : (
                  <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--warning-soft)] text-[var(--warning)]">
                    未安装
                  </span>
                )}
                {takoCli.installed && loggedIn && takoCli.keySynced && (
                  <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-secondary)]">
                    密钥已同步
                  </span>
                )}
              </div>
              <p className="text-[11px] text-[var(--text-secondary)] truncate mt-0.5">
                {takoCli.installed
                  ? "支持一键隔离安装、更新与免污染透传模型启动 Claude / Codex / Agy / Pi / Grok CLI"
                  : "安装 Tako CLI 后可一键帮用户安装并按模型拉起全部主流终端编程工具"}
              </p>
            </div>
          </div>

          <div className="flex items-center gap-1.5 shrink-0">
            {takoCli.installed && loggedIn && !takoCli.keySynced && (
              <button
                type="button"
                data-testid="tako-cli-sync-auth-btn"
                disabled={syncAuthBusy || takoEngineBusy}
                onClick={onSyncTakoCliAuth}
                className="h-7 px-2.5 rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:bg-[var(--accent)] hover:text-white text-[var(--accent)] text-[11.5px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-50"
              >
                {syncAuthBusy ? (
                  <Loader2 className="h-3 w-3 animate-spin" />
                ) : (
                  <KeyRound className="h-3 w-3" />
                )}
                <span>同步当前密钥</span>
              </button>
            )}

            <button
              type="button"
              data-testid="tako-cli-install-btn"
              disabled={takoEngineBusy || syncAuthBusy}
              onClick={onInstallTakoCli}
              className={`h-7 px-2.5 rounded-[8px] text-[11.5px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-50 ${
                takoCli.installed
                  ? "border border-[var(--border)] bg-[var(--bg-subtle)]/70 hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                  : "bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white"
              }`}
            >
              {takoEngineBusy ? (
                <Loader2 className="h-3 w-3 animate-spin" />
              ) : (
                <Download className="h-3 w-3" />
              )}
              <span>
                {takoEngineBusy
                  ? takoCli.installed
                    ? "更新中..."
                    : "安装中..."
                  : takoCli.installed
                    ? "更新 Tako CLI"
                    : "一键安装 Tako CLI"}
              </span>
            </button>
          </div>
        </div>
      )}

      {/* CLI Tool Rows (Click whole row -> Full-page Detail & Visual Model Picker) */}
      {loading && !snapshot ? (
        <div className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] p-6 text-center text-[12.5px] text-[var(--text-secondary)]">
          正在扫描本机 Tako CLI 与终端编码工具...
        </div>
      ) : (
        <div className="flex flex-col tako-list-stack">
          {tools.map((tool) => {
            const modeBusy = busyCliKey === `${tool.id}:mode`;
            const launchBusy = busyCliKey === `${tool.id}:launch`;
            const installBusy = busyCliKey === `${tool.id}:install`;
            const rowBusy = modeBusy || launchBusy || installBusy;

            const modeChoices: { id: AppMode; label: string }[] = tool.supportedModes.map(
              (m) => ({
                id: m,
                label:
                  m === "fusion"
                    ? "融合"
                    : m === "tako"
                      ? tool.id === "traex"
                        ? "全托管"
                        : "Tako"
                      : "官方",
              }),
            );

            return (
              <div
                key={tool.id}
                data-testid={`overview-cli-${tool.id}`}
                role="button"
                tabIndex={0}
                onClick={() => onOpenCliDetail(tool.id)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    onOpenCliDetail(tool.id);
                  }
                }}
                className="group relative tako-card-surface tako-client-row border border-[var(--border)] hover:border-[var(--border-strong)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] flex flex-wrap sm:flex-nowrap items-center justify-between gap-2 min-[860px]:gap-2.5 transition cursor-pointer overflow-hidden"
              >
                {/* Left Identity */}
                <div className="flex items-center gap-2.5 min-w-0 flex-1">
                  <CliToolIcon toolId={tool.id} className="h-9 w-9" />
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5 min-w-0">
                      <span className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                        {tool.name}
                      </span>

                      {tool.installed ? (
                        <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)] tabular-nums max-w-[84px] truncate shrink-0">
                          {tool.version ? formatVersion(tool.version) : "已安装"}
                        </span>
                      ) : (
                        <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-muted)] whitespace-nowrap shrink-0">
                          未安装
                        </span>
                      )}

                      {tool.installed && tool.installSource === "tako-cli" && (
                        <span className="hidden min-[880px]:inline-flex text-[10px] font-medium px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-secondary)] whitespace-nowrap shrink-0">
                          Tako 托管
                        </span>
                      )}
                    </div>

                    <div className="flex items-center gap-1.5 min-w-0 mt-0.5">
                      {tool.mode !== "official" && (
                        <span
                          title="当前默认模型（点击进入详情可视化切换）"
                          className="text-[10.5px] font-mono px-1.5 py-0.5 leading-none rounded bg-[var(--accent-soft)] text-[var(--accent)] max-w-[118px] min-[860px]:max-w-[146px] truncate shrink-0"
                        >
                          {tool.model}
                        </span>
                      )}
                      <span
                        title={tool.installed ? tool.launchCommand : tool.subtitle}
                        className="text-[11px] text-[var(--text-muted)] truncate min-w-0 flex-1"
                      >
                        {tool.installed ? (
                          <span className="font-mono">$ {tool.launchCommand}</span>
                        ) : (
                          tool.subtitle
                        )}
                      </span>
                    </div>
                  </div>
                </div>

                {/* Right Action Controls */}
                <div
                  className="flex items-center gap-1.5 shrink-0"
                  onClick={(e) => e.stopPropagation()}
                  onKeyDown={(e) => e.stopPropagation()}
                >
                  {/* Unified L2 Segmented Mode Switcher */}
                  <div className="tako-tab-seg tako-tab-seg-sm">
                    {modeChoices.map((opt) => {
                      const active = tool.mode === opt.id;
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          data-testid={`cli-mode-${tool.id}-${opt.id}`}
                          data-active={active ? "true" : "false"}
                          data-tone={opt.id === "official" ? undefined : "accent"}
                          disabled={rowBusy}
                          onClick={() => onSetMode(tool.id, opt.id)}
                          className="tako-tab-seg-btn disabled:opacity-50"
                        >
                          {opt.label}
                        </button>
                      );
                    })}
                  </div>

                  {/* Primary Action: One-click Install or One-click Launch */}
                  {tool.installed ? (
                    <button
                      type="button"
                      data-testid={`cli-launch-${tool.id}`}
                      disabled={rowBusy}
                      onClick={() =>
                        onLaunchInTerminal(tool.id, activeTerm.id, draftWorkDir)
                      }
                      title={`在 ${activeTerm.name} 中运行：${tool.launchCommand}`}
                      className="tako-ctrl-h px-2.5 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-50 shrink-0 whitespace-nowrap"
                    >
                      {launchBusy ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Play className="h-3 w-3 fill-current" />
                      )}
                      <span>启动</span>
                    </button>
                  ) : tool.canOneClickInstall ? (
                    <button
                      type="button"
                      data-testid={`cli-install-${tool.id}`}
                      disabled={rowBusy}
                      onClick={() => onInstallCliTool(tool.id)}
                      title={`执行 ${tool.installCommand}`}
                      className="tako-ctrl-h px-2.5 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-50 shrink-0 whitespace-nowrap"
                    >
                      {installBusy ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Download className="h-3.5 w-3.5" />
                      )}
                      <span>{installBusy ? "安装中..." : "一键安装"}</span>
                    </button>
                  ) : (
                    <button
                      type="button"
                      data-testid={`cli-copy-install-${tool.id}`}
                      onClick={() =>
                        void handleCopyCommand(
                          `inst-${tool.id}`,
                          tool.installCommand,
                          "安装命令",
                        )
                      }
                      title={`复制安装命令：${tool.installCommand}`}
                      className="tako-ctrl-h px-2.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)]/70 hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap"
                    >
                      {copiedId === `inst-${tool.id}` ? (
                        <Check className="h-3.5 w-3.5 text-[var(--success)]" />
                      ) : (
                        <Copy className="h-3.5 w-3.5" />
                      )}
                      <span>复制安装</span>
                    </button>
                  )}

                  {/* Enter Full-Page Detail & Model Picker */}
                  <button
                    type="button"
                    data-testid={`cli-config-${tool.id}`}
                    onClick={() => onOpenCliDetail(tool.id)}
                    title={`进入 ${tool.name} 详情与模型选择`}
                    className="tako-ctrl-h px-2 rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap"
                  >
                    <SlidersHorizontal className="h-3.5 w-3.5" />
                    <span>配置</span>
                    <ChevronRight className="h-3.5 w-3.5 opacity-60 group-hover:translate-x-0.5 transition-transform" />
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
