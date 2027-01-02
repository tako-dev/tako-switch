import { useEffect, useRef, useState } from "react";
import {
  ArrowUpCircle,
  Check,
  ChevronDown,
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
  CliToolUpdateEntry,
  CliUpdateInfo,
} from "../lib/api";
import type { PlanRegistry } from "../lib/planLedgerApi";
import { copyTextWithFallback } from "../lib/growth";
import { CliToolIcon } from "./BrandIcons";
import { TakoRoutePopover } from "./launcher/TakoRoutePopover";
import { formatVersion, isRawInstallScript } from "./UiPrimitives";

interface CliToolsSectionProps {
  snapshot: CliToolsSnapshot | null;
  loading: boolean;
  loggedIn: boolean;
  busyCliKey: string | null;
  preferredTerminal?: string | null;
  cliWorkDir?: string | null;
  cliUpdates: Record<string, CliUpdateInfo> | null;
  cliUpdatesCheckedAt: number | null;
  updateAllEntries: CliToolUpdateEntry[] | null;
  onCheckCliUpdates: () => void;
  onUpdateAllCliTools: () => void;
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
  planRegistry?: PlanRegistry | null;
  walletBalanceText?: string | null;
  cloudSeatsAllowed?: boolean;
  purchasedSeats?: number;
  onBindCliPlan?: (toolId: CliToolId, currentMode: AppMode, planId: string) => void;
  onOpenPlansPage?: () => void;
}

export function CliToolsSection({
  snapshot,
  loading,
  loggedIn,
  busyCliKey,
  preferredTerminal,
  cliWorkDir,
  cliUpdates,
  cliUpdatesCheckedAt,
  updateAllEntries,
  onCheckCliUpdates,
  onUpdateAllCliTools,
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
  planRegistry = null,
  walletBalanceText = null,
  cloudSeatsAllowed = false,
  purchasedSeats = 0,
  onBindCliPlan,
  onOpenPlansPage,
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
  const checkUpdatesBusy = busyCliKey === "cli-updates:check";
  const updateAllBusy = busyCliKey === "cli-updates:update-all";

  const updateInfoFor = (toolId: CliToolId): CliUpdateInfo | undefined =>
    cliUpdates?.[toolId];
  const outdatedCount = tools.filter((t) => updateInfoFor(t.id)?.hasUpdate).length;
  const checkedCount = cliUpdates ? Object.keys(cliUpdates).length : 0;

  const handleCopyCommand = async (key: string, cmd: string, label: string) => {
    if (isRawInstallScript(cmd)) {
      onNotify("请安装官方客户端并启用命令行工具后重新检测");
      return;
    }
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
      {/* Section Header + Terminal Picker (flush 0px with card borders & uniform 30px height) */}
      <div className="flex flex-wrap items-center justify-between gap-2 min-w-0">
        <div className="flex items-center flex-wrap gap-2 min-w-0">
          <span className="text-[12.5px] font-semibold text-[var(--text-primary)]">
            终端 CLI 工具
          </span>
          {tools.length > 0 && (
            <span className="text-[11px] font-medium px-2 py-0.5 rounded-[6px] bg-[var(--bg-subtle)] text-[var(--text-secondary)] tabular-nums">
              已安装 {installedCount}/{tools.length}
            </span>
          )}
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          {/* Check Updates / Update All */}
          <button
            type="button"
            data-testid="cli-check-updates-btn"
            onClick={onCheckCliUpdates}
            disabled={busyCliKey != null}
            title="逐个查询远端最新版本并标记可升级的 CLI"
            className="h-[30px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50 shadow-[var(--shadow-card)]"
          >
            {checkUpdatesBusy ? (
              <Loader2 className="h-3 w-3 animate-spin shrink-0" />
            ) : (
              <RefreshCw className="h-3 w-3 text-[var(--accent)] shrink-0" />
            )}
            <span>{checkUpdatesBusy ? "检测中..." : "检查更新"}</span>
            {!checkUpdatesBusy && outdatedCount > 0 && (
              <span className="text-[10px] font-semibold px-1.5 py-px rounded-full bg-[var(--warning-soft)] text-[var(--warning)] tabular-nums">
                {outdatedCount}
              </span>
            )}
          </button>

          {cliUpdatesCheckedAt != null && checkedCount > 0 && !checkUpdatesBusy && (
            <span
              title={`已检测 ${checkedCount} 个目标的远端最新版本`}
              className="text-[10px] text-[var(--text-muted)] whitespace-nowrap hidden min-[880px]:inline"
            >
              {new Date(cliUpdatesCheckedAt).toLocaleTimeString("zh-CN", {
                hour: "2-digit",
                minute: "2-digit",
              })}{" "}
              已检测
            </span>
          )}

          {tools.some((t) => t.installed && t.canOneClickInstall) && (
            <button
              type="button"
              data-testid="cli-update-all-btn"
              onClick={onUpdateAllCliTools}
              disabled={busyCliKey != null}
              title="一键更新全部已安装的托管 CLI（TraeX 除外）"
              className="h-[30px] px-2.5 rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:bg-[var(--accent)] hover:text-white text-[var(--accent)] text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50"
            >
              {updateAllBusy ? (
                <Loader2 className="h-3 w-3 animate-spin shrink-0" />
              ) : (
                <ArrowUpCircle className="h-3 w-3 shrink-0" />
              )}
              <span>{updateAllBusy ? "更新中..." : "一键更新全部"}</span>
            </button>
          )}

          {/* Terminal Picker Popover */}
          <div className="relative" ref={termPopRef}>
            <button
              type="button"
              data-testid="cli-terminal-picker-trigger"
              onClick={() => setTermPopOpen((prev) => !prev)}
              title="选择一键启动终端与默认工作目录"
              className="h-[30px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer shadow-[var(--shadow-card)]"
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
            className="h-[30px] w-[30px] rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center transition cursor-pointer disabled:opacity-50 shadow-[var(--shadow-card)]"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
          </button>
        </div>
      </div>

      {/* Tako CLI On-Demand Status Strip (zero warning wall, zero background overhead when disabled) */}
      {takoCli && (
        <div
          data-testid="tako-cli-engine-banner"
          className="rounded-[12px] border border-[var(--border)]/85 bg-[var(--bg-subtle)]/65 px-4 py-2 flex flex-wrap items-center justify-between gap-2 min-w-0"
        >
          <div className="flex items-center gap-2 min-w-0 flex-1">
            <Sparkles
              className={`h-3.5 w-3.5 shrink-0 ${
                takoCli.installed ? "text-[var(--accent)]" : "text-[var(--text-muted)]"
              }`}
            />
            <span className="text-[12px] font-semibold text-[var(--text-primary)] shrink-0">
              Tako CLI
            </span>
            {takoCli.installed ? (
              <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)] tabular-nums shrink-0">
                已启用{takoCli.version ? ` ${formatVersion(takoCli.version)}` : ""}
              </span>
            ) : (
              <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--bg-card)] border border-[var(--border)] text-[var(--text-muted)] shrink-0">
                待启用
              </span>
            )}
            {takoCli.installed && cliUpdates?.["tako-cli"]?.hasUpdate && cliUpdates["tako-cli"].latestVersion && (
              <span
                title={`Tako CLI 有新版本 ${formatVersion(cliUpdates["tako-cli"].latestVersion!)}，点击右侧「更新 Tako CLI」升级`}
                className="text-[10.5px] font-semibold px-1.5 py-0.5 rounded-full bg-[var(--warning-soft)] text-[var(--warning)] tabular-nums shrink-0"
              >
                新版 {formatVersion(cliUpdates["tako-cli"].latestVersion!)}
              </span>
            )}
            {takoCli.installed && loggedIn && takoCli.keySynced && (
              <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--bg-card)] text-[var(--text-secondary)] shrink-0">
                密钥已同步
              </span>
            )}
            <span className="hidden sm:inline text-[11px] text-[var(--text-secondary)] truncate">
              · {takoCli.installed ? "按需启用 · 隔离托管与会话级模型透传" : "按需启用 · 未启用零后台占用"}
            </span>
          </div>

          <div className="flex items-center gap-1.5 shrink-0">
            {takoCli.installed && loggedIn && !takoCli.keySynced && (
              <button
                type="button"
                data-testid="tako-cli-sync-auth-btn"
                disabled={syncAuthBusy || takoEngineBusy}
                onClick={onSyncTakoCliAuth}
                className="h-6 px-2.5 rounded-[7px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:bg-[var(--accent)] hover:text-white text-[var(--accent)] text-[11px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-50"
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
              className="h-6 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[11px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-50"
            >
              {takoEngineBusy ? (
                <Loader2 className="h-3 w-3 animate-spin" />
              ) : (
                <Download className="h-3 w-3 text-[var(--accent)]" />
              )}
              <span>
                {takoEngineBusy
                  ? takoCli.installed
                    ? "更新中..."
                    : "初始化中..."
                  : takoCli.installed
                    ? "更新 Tako CLI"
                    : "按需启用"}
              </span>
            </button>
          </div>
        </div>
      )}

      {/* Batch Update Result Strip */}
      {updateAllEntries && updateAllEntries.length > 0 && (
        <div
          data-testid="cli-update-all-result"
          className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] px-3 py-2 flex flex-col gap-1"
        >
          <span className="text-[11px] font-semibold text-[var(--text-secondary)]">
            一键更新结果
          </span>
          {updateAllEntries.map((entry) => (
            <div
              key={entry.toolId}
              data-testid={`cli-update-all-entry-${entry.toolId}`}
              className="flex items-baseline gap-1.5 text-[11px] min-w-0"
            >
              <span
                className={`shrink-0 font-semibold ${
                  entry.skipped
                    ? "text-[var(--text-muted)]"
                    : entry.ok
                      ? "text-[var(--success)]"
                      : "text-[var(--danger)]"
                }`}
              >
                {entry.skipped ? "跳过" : entry.ok ? "成功" : "失败"}
              </span>
              <span className="font-medium text-[var(--text-primary)] shrink-0">
                {entry.displayName}
              </span>
              {entry.ok && !entry.skipped && (entry.beforeVersion || entry.afterVersion) && (
                <span className="tabular-nums text-[var(--text-secondary)] shrink-0">
                  {entry.beforeVersion ? formatVersion(entry.beforeVersion) : "未安装"}
                  {" → "}
                  {entry.afterVersion ? formatVersion(entry.afterVersion) : "未知"}
                </span>
              )}
              <span className="text-[var(--text-muted)] truncate min-w-0">
                {entry.skipped ? entry.message : entry.sourceSwitchHint ?? (!entry.ok ? entry.message : "")}
              </span>
            </div>
          ))}
        </div>
      )}

      {/* CLI Tool Rows (Click whole row -> Full-page Detail & Visual Model Picker) */}
      {loading && !snapshot ? (
        <div className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] p-6 text-center text-[12.5px] text-[var(--text-secondary)]">
          正在扫描本机 Tako CLI 与终端编码工具...
        </div>
      ) : (
        <div className="rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] divide-y divide-[var(--border)] overflow-hidden">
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
                className="group relative px-4 py-3 hover:bg-[var(--bg-subtle)]/45 flex flex-wrap sm:flex-nowrap items-center justify-between gap-2 transition cursor-pointer"
              >
                {/* Left Identity */}
                <div className="flex items-center gap-3.5 min-w-0 flex-1">
                  <CliToolIcon toolId={tool.id} className="h-9 w-9" />
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5 min-w-0">
                      <span className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                        {tool.name}
                      </span>

                      {tool.installed ? (
                        <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-secondary)] tabular-nums max-w-[84px] truncate shrink-0">
                          {tool.version ? formatVersion(tool.version) : "已安装"}
                        </span>
                      ) : (
                        <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-muted)] whitespace-nowrap shrink-0">
                          未安装
                        </span>
                      )}

                      {tool.installed && updateInfoFor(tool.id)?.hasUpdate && (
                        <span
                          data-testid={`cli-update-badge-${tool.id}`}
                          title={
                            updateInfoFor(tool.id)?.latestVersion
                              ? `发现新版本 ${formatVersion(updateInfoFor(tool.id)!.latestVersion!)}，点击行内「更新」一键升级`
                              : "发现新版本，点击行内「更新」一键升级"
                          }
                          className="text-[10px] font-semibold px-1.5 py-0.5 rounded-full bg-[var(--warning-soft)] text-[var(--warning)] whitespace-nowrap shrink-0 inline-flex items-center gap-0.5"
                        >
                          <ArrowUpCircle className="h-2.5 w-2.5" />
                          <span>
                            {updateInfoFor(tool.id)?.latestVersion
                              ? `可更新 ${formatVersion(updateInfoFor(tool.id)!.latestVersion!)}`
                              : "可更新"}
                          </span>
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
                      {(() => {
                        const hideRawInstall =
                          !tool.installed &&
                          (isRawInstallScript(tool.installCommand) ||
                            !tool.canOneClickInstall);
                        const calmManualHint =
                          "安装官方客户端并启用命令行工具后自动识别";
                        const shownCmd = tool.installed
                          ? tool.launchCommand
                          : tool.installCommand;
                        return hideRawInstall ? (
                          <span
                            title={calmManualHint}
                            className="text-[11px] text-[var(--text-muted)] truncate min-w-0 flex-1"
                          >
                            {calmManualHint}
                          </span>
                        ) : (
                          <span
                            title={shownCmd}
                            className="text-[11px] text-[var(--text-muted)] truncate min-w-0 flex-1"
                          >
                            <span className="font-mono">$ {shownCmd}</span>
                          </span>
                        );
                      })()}
                    </div>
                  </div>
                </div>

                {/* Right Action Controls */}
                <div
                  className="flex items-center gap-1.5 shrink-0"
                  onClick={(e) => e.stopPropagation()}
                  onKeyDown={(e) => e.stopPropagation()}
                >
                  {/* Contextual Update Button (LEFT of mode switcher & fixed action column so columns stay vertically locked!) */}
                  {tool.installed && (
                    tool.canOneClickInstall ? (
                      <button
                        type="button"
                        data-testid={`cli-update-${tool.id}`}
                        disabled={rowBusy}
                        onClick={() => onInstallCliTool(tool.id)}
                        title={
                          isRawInstallScript(tool.installCommand)
                            ? updateInfoFor(tool.id)?.hasUpdate && updateInfoFor(tool.id)?.latestVersion
                              ? `一键升级到 ${formatVersion(updateInfoFor(tool.id)!.latestVersion!)}`
                              : `检查并一键升级 ${tool.name} 到最新版`
                            : updateInfoFor(tool.id)?.hasUpdate && updateInfoFor(tool.id)?.latestVersion
                              ? `升级到 ${formatVersion(updateInfoFor(tool.id)!.latestVersion!)}（执行 ${tool.installCommand}）`
                              : `执行 ${tool.installCommand} 检查并升级到最新版`
                        }
                        className={`h-[30px] px-2.5 rounded-[8px] text-[12px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-50 shrink-0 whitespace-nowrap border ${
                          updateInfoFor(tool.id)?.hasUpdate
                            ? "border-[var(--warning)]/50 bg-[var(--warning-soft)] text-[var(--warning)] hover:brightness-95"
                            : "border-[var(--border)] bg-[var(--bg-subtle)]/65 hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                        }`}
                      >
                        {installBusy ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <ArrowUpCircle className="h-3.5 w-3.5" />
                        )}
                        <span>{installBusy ? "更新中" : "更新"}</span>
                      </button>
                    ) : isRawInstallScript(tool.installCommand) ? (
                      <button
                        type="button"
                        data-testid={`cli-update-${tool.id}`}
                        onClick={() => onOpenCliDetail(tool.id)}
                        title="查看官方客户端升级说明"
                        className="h-[30px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/65 hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap"
                      >
                        <ArrowUpCircle className="h-3.5 w-3.5" />
                        <span>查看说明</span>
                      </button>
                    ) : (
                      <button
                        type="button"
                        data-testid={`cli-update-${tool.id}`}
                        onClick={() =>
                          void handleCopyCommand(
                            `upd-${tool.id}`,
                            tool.installCommand,
                            "更新命令",
                          )
                        }
                        title="重新执行官方安装命令即可覆盖升级到最新版（点击复制）"
                        className="h-[30px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/65 hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap"
                      >
                        {copiedId === `upd-${tool.id}` ? (
                          <Check className="h-3.5 w-3.5 text-[var(--success)]" />
                        ) : (
                          <ArrowUpCircle className="h-3.5 w-3.5" />
                        )}
                        <span>更新</span>
                      </button>
                    )
                  )}

                  {/* Show BYOK Route Pill on CLI row ONLY when user has 3rd-party BYOK plans (avoids duplicate [Tako ▾] + [Tako | 官方] side-by-side!) */}
                  {tool.installed &&
                    planRegistry &&
                    onBindCliPlan &&
                    planRegistry.plans.some(
                      (p) => p.enabled && p.kind === "third_party_token_plan",
                    ) && (
                      <TakoRoutePopover
                        clientKey={tool.id}
                        clientLabel={tool.name}
                        isCli
                        isOfficialMode={tool.mode === "official"}
                        supportsCloudSeats={tool.id === "agy-cli" && cloudSeatsAllowed}
                        purchasedSeats={purchasedSeats}
                        walletBalanceText={walletBalanceText}
                        disabled={rowBusy}
                        planRegistry={planRegistry}
                        onSelectPlan={(planId) => onBindCliPlan(tool.id, tool.mode, planId)}
                        onOpenPlansPage={onOpenPlansPage}
                      />
                    )}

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

                  {/* Fixed-Width (88px) Primary Action Slot */}
                  <div className="w-[88px] shrink-0 flex items-center justify-end">
                    {tool.installed ? (
                      <button
                        type="button"
                        data-testid={`cli-launch-${tool.id}`}
                        disabled={rowBusy}
                        onClick={() =>
                          onLaunchInTerminal(tool.id, activeTerm.id, draftWorkDir)
                        }
                        title={`在 ${activeTerm.name} 中运行：${tool.launchCommand}`}
                        className="w-full h-[30px] rounded-[8px] border border-[var(--border-strong)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--accent-border)] text-[var(--text-primary)] text-[12px] font-semibold inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-50 whitespace-nowrap"
                      >
                        {launchBusy ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <Play className="h-3 w-3 text-[var(--accent)] fill-current" />
                        )}
                        <span>启动</span>
                      </button>
                    ) : tool.canOneClickInstall && !isRawInstallScript(tool.installCommand) ? (
                      <button
                        type="button"
                        data-testid={`cli-install-${tool.id}`}
                        disabled={rowBusy}
                        onClick={() => onInstallCliTool(tool.id)}
                        title={`执行 ${tool.installCommand}`}
                        className="w-full h-[30px] rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-50 whitespace-nowrap"
                      >
                        {installBusy ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <Download className="h-3.5 w-3.5" />
                        )}
                        <span>{installBusy ? "安装中" : "安装"}</span>
                      </button>
                    ) : tool.canOneClickInstall ? (
                      <button
                        type="button"
                        data-testid={`cli-install-${tool.id}`}
                        disabled={rowBusy}
                        onClick={() => onInstallCliTool(tool.id)}
                        title={`一键安装 ${tool.name}`}
                        className="w-full h-[30px] rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-50 whitespace-nowrap"
                      >
                        {installBusy ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <Download className="h-3.5 w-3.5" />
                        )}
                        <span>{installBusy ? "安装中" : "安装"}</span>
                      </button>
                    ) : (
                      <button
                        type="button"
                        data-testid={`cli-guide-${tool.id}`}
                        onClick={() => onOpenCliDetail(tool.id)}
                        title="安装官方客户端并启用命令行工具后自动识别"
                        className="w-full h-[30px] rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/70 hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center justify-center gap-1 transition cursor-pointer whitespace-nowrap"
                      >
                        <span>查看说明</span>
                      </button>
                    )}
                  </div>

                  {/* Enter Full-Page Detail & Model Picker */}
                  <button
                    type="button"
                    data-testid={`cli-config-${tool.id}`}
                    onClick={() => onOpenCliDetail(tool.id)}
                    title={`进入 ${tool.name} 详情与模型选择`}
                    className="h-[30px] w-[30px] rounded-[8px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center justify-center transition cursor-pointer shrink-0"
                    aria-label={`${tool.name} 配置`}
                  >
                    <SlidersHorizontal className="h-3.5 w-3.5" />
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
