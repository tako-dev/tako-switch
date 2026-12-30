import { useDeferredValue, useEffect, useMemo, useState } from "react";
import {
  Check,
  ChevronDown,
  Copy,
  Download,
  FolderOpen,
  Globe,
  Layers,
  Loader2,
  Play,
  RefreshCw,
  RotateCcw,
  Search,
  ShieldAlert,
  Sparkles,
  Star,
  Terminal,
  X,
} from "lucide-react";
import {
  api,
  type AppMode,
  type CliToolId,
  type CliToolSnapshot,
  type CliToolsSnapshot,
  type CliUpdateInfo,
  type ClientModelsResponse,
} from "../lib/api";
import { copyTextWithFallback } from "../lib/growth";
import { traexEfforts, traexModelPatch } from "../lib/traex-efforts";
import {
  formatPlazaMoney,
  readStoredPlazaCurrency,
  readStoredTokenUnit,
} from "../lib/plaza-pricing";
import { CliToolIcon } from "./BrandIcons";
import { ModelFamilyIcon } from "./ModelIcons";
import { CLI_TOOL_SHORT_NAMES, formatVersion } from "./UiPrimitives";

interface CliToolDetailPanelProps {
  toolId: CliToolId;
  snapshot: CliToolsSnapshot | null;
  loading: boolean;
  loggedIn: boolean;
  busyCliKey: string | null;
  preferredTerminal?: string | null;
  cliWorkDir?: string | null;
  onSelectTool: (toolId: CliToolId) => void;
  onSetMode: (toolId: CliToolId, mode: AppMode) => void;
  onUpdateConfig: (
    toolId: CliToolId,
    patch: { model?: string; effort?: string; skipPermissions?: boolean },
  ) => void;
  onInstallTakoCli: () => void;
  onInstallCliTool: (toolId: CliToolId) => void;
  cliUpdates?: Record<string, CliUpdateInfo> | null;
  onSyncTakoCliAuth: () => void;
  onLaunchInTerminal: (
    toolId: CliToolId,
    terminalId?: string | null,
    workDir?: string | null,
    overrideModel?: string | null,
    useSecondary?: boolean | null,
  ) => void;
  onSelectTerminal: (terminalId: string) => void;
  onChangeWorkDir: (workDir: string) => void;
  onRefresh: () => void;
  onNotify: (message: string) => void;
}

const RAW_INSTALL_SCRIPT_RE =
  /\b(?:curl|wget|irm|iwr)\b[\s\S]*?\|\s*(?:sudo\s+)?(?:ba|z)?sh\b|\b(?:irm|iwr)\b[\s\S]*?\|\s*iex\b/i;

function isRawInstallScript(text: string | null | undefined): boolean {
  if (!text) return false;
  return RAW_INSTALL_SCRIPT_RE.test(text);
}

function sanitizeConfigPreview(raw: string): string {
  return raw
    .split("\n")
    .filter((line) => !isRawInstallScript(line))
    .join("\n")
    .trim();
}

function formatContextWindow(tokens: number | null): string | null {
  if (!tokens || tokens <= 0) return null;
  if (tokens >= 1_000_000) {
    const m = tokens / 1_000_000;
    return Number.isInteger(m) ? `${m}M` : `${Number(m.toFixed(1))}M`;
  }
  if (tokens >= 1_000) return `${Math.round(tokens / 1_000)}K`;
  return `${tokens}`;
}

export function CliToolDetailPanel({
  toolId,
  snapshot,
  loading,
  loggedIn: _loggedIn,
  busyCliKey,
  preferredTerminal,
  cliWorkDir,
  onSelectTool,
  onSetMode,
  onUpdateConfig,
  onInstallTakoCli: _onInstallTakoCli,
  onInstallCliTool,
  cliUpdates = null,
  onSyncTakoCliAuth: _onSyncTakoCliAuth,
  onLaunchInTerminal,
  onSelectTerminal,
  onChangeWorkDir,
  onRefresh,
  onNotify,
}: CliToolDetailPanelProps) {
  const tools = snapshot?.tools ?? [];
  const tool: CliToolSnapshot | null =
    tools.find((t) => t.id === toolId) ?? tools[0] ?? null;
  const updateInfo = cliUpdates?.[tool?.id ?? ""] ?? null;
  const terminals = snapshot?.terminals ?? [];
  const installedTerms = terminals.filter((t) => t.installed);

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

  const [workDirDraft, setWorkDirDraft] = useState(
    cliWorkDir || snapshot?.defaultWorkDir || "~",
  );
  const [customModelDraft, setCustomModelDraft] = useState("");
  const [previewOpen, setPreviewOpen] = useState(false);
  const [showAllModels, setShowAllModels] = useState(false);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const [catalog, setCatalog] = useState<ClientModelsResponse | null>(null);
  const [catalogLoading, setCatalogLoading] = useState(false);
  const [catalogError, setCatalogError] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const deferredSearch = useDeferredValue(search);

  const currency = readStoredPlazaCurrency();
  const tokenUnit = readStoredTokenUnit();

  useEffect(() => {
    const nextDir = cliWorkDir || snapshot?.defaultWorkDir;
    if (nextDir) setWorkDirDraft(nextDir);
  }, [cliWorkDir, snapshot?.defaultWorkDir]);

  useEffect(() => {
    setPreviewOpen(false);
    setShowAllModels(false);
  }, [toolId]);

  const loadCatalog = async (forceRefresh = false) => {
    setCatalogLoading(true);
    setCatalogError(null);
    try {
      const resp = await api.listClientModels("dsh-tako", forceRefresh);
      setCatalog(resp);
    } catch (err) {
      setCatalogError(String(err));
    } finally {
      setCatalogLoading(false);
    }
  };

  useEffect(() => {
    void loadCatalog(false);
  }, []);

  const eligibleModels = useMemo(() => {
    if (!catalog) return [];
    const q = deferredSearch.trim().toLowerCase();
    return catalog.models.filter((m) => {
      if (
        !q &&
        m.capabilities.length > 0 &&
        !m.capabilities.includes("chat") &&
        !m.capabilities.includes("code") &&
        !m.capabilities.includes("reason")
      ) {
        return false;
      }
      if (!q) return true;
      return (
        m.id.toLowerCase().includes(q) ||
        m.displayName.toLowerCase().includes(q) ||
        m.family.toLowerCase().includes(q) ||
        (m.vendorName ?? "").toLowerCase().includes(q) ||
        m.description.toLowerCase().includes(q)
      );
    });
  }, [catalog, deferredSearch]);

  const displayedModels = useMemo(() => {
    if (!tool) return eligibleModels;
    if (deferredSearch.trim() || showAllModels) return eligibleModels;
    const currentId = tool.model.toLowerCase();
    const recommended = eligibleModels.filter(
      (m) => m.recommended || m.id.toLowerCase() === currentId,
    );
    if (recommended.length > 0) return recommended.slice(0, 8);
    return eligibleModels.slice(0, 8);
  }, [deferredSearch, eligibleModels, showAllModels, tool]);

  const handleCopy = async (key: string, text: string, label: string) => {
    const ok = await copyTextWithFallback(text);
    if (ok) {
      setCopiedKey(key);
      window.setTimeout(() => {
        setCopiedKey((prev) => (prev === key ? null : prev));
      }, 1600);
      onNotify(`${label}已复制`);
    } else {
      onNotify(`复制${label}失败`);
    }
  };

  if (loading && !tool) {
    return (
      <div className="w-full max-w-[820px] mx-auto py-16 text-center text-[13px] text-[var(--text-secondary)]">
        正在读取 CLI 工具详情...
      </div>
    );
  }

  if (!tool) {
    return (
      <div className="w-full max-w-[820px] mx-auto py-16 text-center text-[13px] text-[var(--text-secondary)]">
        未找到对应的 CLI 工具
      </div>
    );
  }

  const modeBusy = busyCliKey === `${tool.id}:mode`;
  const configBusy = busyCliKey === `${tool.id}:config`;
  const launchBusy = busyCliKey === `${tool.id}:launch`;
  const installBusy = busyCliKey === `${tool.id}:install`;
  const anyToolBusy = modeBusy || configBusy || launchBusy || installBusy;

  const findModel = (id: string) =>
    catalog?.models.find((model) => model.id.toLowerCase() === id.toLowerCase());
  const effortOptions = traexEfforts(findModel(tool.model));
  const selectModel = (id: string) => {
    const model = findModel(id);
    onUpdateConfig(
      tool.id,
      tool.supportsEffort && model
        ? traexModelPatch(model, tool.effort)
        : { model: id },
    );
  };

  const modeChoices: { id: AppMode; label: string }[] = tool.supportedModes.map((m) => ({
    id: m,
    label:
      m === "fusion"
        ? "融合 Profile"
        : m === "tako"
          ? tool.id === "traex"
            ? "Tako 全托管"
            : "Tako 托管"
          : "官方原版",
  }));

  const cleanPreview = sanitizeConfigPreview(tool.configPreview);
  const cleanNotes = tool.notes.filter((n) => !isRawInstallScript(n));
  const safeLaunchCommand =
    tool.installed && !isRawInstallScript(tool.launchCommand)
      ? tool.launchCommand
      : null;

  return (
    <div
      data-testid={`cli-detail-panel-${tool.id}`}
      className="w-full max-w-[820px] mx-auto flex flex-col gap-3.5 pb-6 min-w-0"
    >
      {/* Horizontal Switcher across all 6 CLI Tools */}
      {tools.length > 1 && (
        <div className="flex items-center justify-between gap-2 flex-wrap">
          <div className="tako-tab-seg overflow-x-auto max-w-full">
            {tools.map((item) => {
              const active = item.id === tool.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  data-testid={`cli-detail-tab-${item.id}`}
                  data-active={active ? "true" : "false"}
                  onClick={() => onSelectTool(item.id)}
                  className="tako-tab-seg-btn"
                >
                  <span>{CLI_TOOL_SHORT_NAMES[item.id]}</span>
                  {item.installed && (
                    <span
                      className="h-1.5 w-1.5 rounded-full bg-[var(--success)]"
                      aria-hidden="true"
                    />
                  )}
                </button>
              );
            })}
          </div>

          <button
            type="button"
            data-testid="cli-detail-refresh-btn"
            onClick={onRefresh}
            disabled={loading}
            className="h-7 px-2.5 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
          >
            <RefreshCw className={`h-3 w-3 ${loading ? "animate-spin" : ""}`} />
            <span>刷新状态</span>
          </button>
        </div>
      )}

      {/* 1. Tool Header Summary Card */}
      <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] p-4 flex flex-col gap-3">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="flex items-center gap-3 min-w-0 flex-1">
            <CliToolIcon toolId={tool.id} className="h-11 w-11" />
            <div className="min-w-0 flex-1">
              <div className="flex items-center flex-wrap gap-2">
                <h1 className="text-[16px] font-bold tracking-[-0.015em] text-[var(--text-primary)]">
                  {tool.name}
                </h1>
                {tool.installed ? (
                  <span
                    data-testid="cli-detail-source-badge"
                    className="text-[11px] font-medium px-2 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)] tabular-nums"
                  >
                    {tool.installSource === "tako-cli" ? "Tako 托管" : "系统已安装"}
                    {tool.version ? ` ${formatVersion(tool.version)}` : ""}
                  </span>
                ) : (
                  <span
                    data-testid="cli-detail-source-badge"
                    className="text-[11px] font-medium px-2 py-0.5 rounded-full bg-[var(--warning-soft)] text-[var(--warning)]"
                  >
                    尚未安装
                  </span>
                )}
                {tool.installed && updateInfo?.hasUpdate && (
                  <span
                    data-testid="cli-detail-update-badge"
                    className="text-[11px] font-semibold px-2 py-0.5 rounded-full bg-[var(--warning-soft)] text-[var(--warning)] tabular-nums"
                  >
                    可更新到
                    {updateInfo.latestVersion
                      ? ` ${formatVersion(updateInfo.latestVersion)}`
                      : "最新版"}
                  </span>
                )}
                {tool.installed &&
                  updateInfo &&
                  !updateInfo.hasUpdate &&
                  updateInfo.latestVersion && (
                    <span className="text-[11px] font-medium px-2 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-secondary)] tabular-nums">
                      已是最新
                    </span>
                  )}
              </div>
              <p className="text-[12px] text-[var(--text-secondary)] mt-0.5">
                {tool.subtitle}
              </p>
            </div>
          </div>

          {/* Primary Actions */}
          <div className="flex items-center flex-wrap gap-2 shrink-0">
            {tool.installed ? (
              <>
                <button
                  type="button"
                  data-testid="cli-detail-launch-btn"
                  disabled={anyToolBusy}
                  onClick={() =>
                    onLaunchInTerminal(tool.id, activeTerm.id, workDirDraft)
                  }
                  className="h-8 px-3.5 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50"
                >
                  {launchBusy ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Play className="h-3.5 w-3.5 fill-current" />
                  )}
                  <span>在 {activeTerm.name} 打开</span>
                </button>

                {tool.secondaryLaunchCommand && tool.secondaryLaunchLabel && (
                  <button
                    type="button"
                    data-testid="cli-detail-secondary-launch-btn"
                    disabled={anyToolBusy}
                    onClick={() =>
                      onLaunchInTerminal(tool.id, activeTerm.id, workDirDraft, null, true)
                    }
                    className="h-8 px-3 rounded-[9px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:bg-[var(--accent)] hover:text-white text-[var(--accent)] text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50"
                  >
                    <Globe className="h-3.5 w-3.5" />
                    <span>{tool.secondaryLaunchLabel}</span>
                  </button>
                )}

                {tool.canOneClickInstall && (
                  <button
                    type="button"
                    data-testid="cli-detail-update-btn"
                    disabled={anyToolBusy}
                    onClick={() => onInstallCliTool(tool.id)}
                    className={`h-8 px-3 rounded-[9px] border text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50 ${
                      updateInfo?.hasUpdate
                        ? "border-[var(--warning)]/50 bg-[var(--warning-soft)] text-[var(--warning)] hover:brightness-95"
                        : "border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)]"
                    }`}
                  >
                    {installBusy ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Download className="h-3.5 w-3.5 text-current opacity-70" />
                    )}
                    <span>
                      {installBusy
                        ? "更新中..."
                        : updateInfo?.hasUpdate && updateInfo.latestVersion
                          ? `更新到 ${formatVersion(updateInfo.latestVersion)}`
                          : "更新版本"}
                    </span>
                  </button>
                )}
              </>
            ) : tool.canOneClickInstall ? (
              <button
                type="button"
                data-testid="cli-detail-install-btn"
                disabled={anyToolBusy}
                onClick={() => onInstallCliTool(tool.id)}
                className="h-8 px-3.5 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50"
              >
                {installBusy ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Download className="h-3.5 w-3.5" />
                )}
                <span>{installBusy ? "正在初始化并安装..." : "一键安装"}</span>
              </button>
            ) : (
              <button
                type="button"
                data-testid="cli-detail-recheck-btn"
                disabled={loading}
                onClick={onRefresh}
                className="h-8 px-3.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] text-[12px] font-semibold inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50"
              >
                <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
                <span>重新检测</span>
              </button>
            )}
          </div>
        </div>

        {/* Installed: Active Launch Command Strip | Uninstalled: Clean On-Demand L3 Notice (Zero raw install scripts) */}
        {safeLaunchCommand ? (
          <div className="rounded-[9px] border border-[var(--border)] bg-[var(--bg-canvas)]/80 px-3 py-2 flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 min-w-0">
              <Terminal className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
              <code
                data-testid="cli-detail-launch-command"
                className="text-[12px] font-mono text-[var(--text-primary)] truncate selectable"
              >
                {safeLaunchCommand}
              </code>
            </div>
            <button
              type="button"
              onClick={() =>
                void handleCopy("hero-cmd", safeLaunchCommand, "启动命令")
              }
              className="h-6 px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer shrink-0"
            >
              {copiedKey === "hero-cmd" ? (
                <>
                  <Check className="h-3 w-3 text-[var(--success)]" />
                  <span className="text-[var(--success)]">已复制</span>
                </>
              ) : (
                <>
                  <Copy className="h-3 w-3" />
                  <span>复制</span>
                </>
              )}
            </button>
          </div>
        ) : (
          <div
            data-testid="cli-detail-ondemand-hint"
            className="rounded-[9px] border border-[var(--border)] bg-[var(--bg-canvas)]/70 px-3 py-2 flex items-center gap-2 text-[11.5px] text-[var(--text-secondary)]"
          >
            <Sparkles className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
            <span>
              {tool.canOneClickInstall
                ? "按需静默初始化，无需手动粘贴安装脚本；点击「一键安装」将自动准备独立运行环境并同步账号密钥。"
                : "按需静默初始化，无需手动粘贴安装脚本；通过 TRAE 客户端启用命令行工具后点击「重新检测」即可自动识别。"}
            </span>
          </div>
        )}
      </section>

      {/* 2. Connection Mode, Runtime & Backup Card */}
      <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] overflow-hidden">
        <div className="tako-panel-head border-b border-[var(--border)] flex items-center justify-between gap-2">
          <div>
            <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
              接入模式与终端运行参数
            </h2>
            <p className="text-[11px] text-[var(--text-muted)] mt-0.5">
              切换后立即生效，运行环境与鉴权将在启动时按需静默同步。
            </p>
          </div>
        </div>

        <div className="divide-y divide-[var(--border)] tako-panel-body">
          {/* Connection Mode Row */}
          <div className="tako-setting-row flex flex-wrap items-center justify-between gap-3">
            <div className="min-w-0 flex-1">
              <div className="text-[13px] font-medium text-[var(--text-primary)]">
                接入模式
              </div>
              <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5">
                {tool.id === "traex"
                  ? "推荐「融合 Profile」，保留官方默认配置并通过独立 Profile 接入 Tako 网关。"
                  : "选择「Tako 托管」自动注入当前账号与下方默认模型；切回「官方原版」则使用官方直连。"}
              </p>
            </div>
            <div className="tako-tab-seg tako-tab-seg-sm">
              {modeChoices.map((opt) => {
                const active = tool.mode === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    data-testid={`cli-detail-mode-${opt.id}`}
                    data-active={active ? "true" : "false"}
                    data-tone={opt.id === "official" ? undefined : "accent"}
                    disabled={anyToolBusy}
                    onClick={() => onSetMode(tool.id, opt.id)}
                    className="tako-tab-seg-btn disabled:opacity-50"
                  >
                    {opt.label}
                  </button>
                );
              })}
            </div>
          </div>

          {/* Terminal Emulator & Working Directory Row */}
          <div className="tako-setting-row flex flex-wrap items-center justify-between gap-3">
            <div className="min-w-0 flex-1">
              <div className="text-[13px] font-medium text-[var(--text-primary)]">
                启动终端与工作目录
              </div>
              <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5">
                一键启动时自动进入该工作目录并在所选终端拉起会话。
              </p>
            </div>
            <div className="flex items-center flex-wrap gap-2 shrink-0">
              <select
                aria-label="选择启动终端"
                data-testid="cli-detail-terminal-select"
                value={activeTerm.id}
                onChange={(e) => onSelectTerminal(e.target.value)}
                className="h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] text-[12px] font-medium text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)] cursor-pointer"
              >
                {installedTerms.map((term) => (
                  <option key={term.id} value={term.id}>
                    {term.name}
                  </option>
                ))}
              </select>

              <div className="relative">
                <FolderOpen className="h-3.5 w-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                <input
                  type="text"
                  data-testid="cli-detail-workdir-input"
                  value={workDirDraft}
                  onChange={(e) => setWorkDirDraft(e.target.value)}
                  onBlur={() => {
                    const trimmed = workDirDraft.trim() || "~";
                    if (trimmed !== (cliWorkDir || snapshot?.defaultWorkDir || "~")) {
                      onChangeWorkDir(trimmed);
                    }
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      onChangeWorkDir(workDirDraft.trim() || "~");
                    }
                  }}
                  placeholder="~/projects"
                  className="h-8 w-[190px] pl-8 pr-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12px] font-mono text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
                />
              </div>
            </div>
          </div>

          {/* Reasoning Effort Selector (TraeX) */}
          {tool.supportsEffort && effortOptions.length > 0 && (
            <div
              data-testid="cli-detail-effort-row"
              className="tako-setting-row flex flex-wrap items-center justify-between gap-3"
            >
              <div className="min-w-0 flex-1">
                <div className="text-[13px] font-medium text-[var(--text-primary)]">
                  模型推理深度
                </div>
                <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5">
                  写入 <code className="font-mono">model_reasoning_effort</code>，调节思考预算。
                </p>
              </div>
              <div className="tako-tab-seg tako-tab-seg-sm">
                {effortOptions.map((ef) => (
                  <button
                    key={ef.id}
                    type="button"
                    data-testid={`cli-detail-effort-${ef.id}`}
                    data-active={tool.effort === ef.id ? "true" : "false"}
                    data-tone="accent"
                    disabled={anyToolBusy}
                    onClick={() => onUpdateConfig(tool.id, { effort: ef.id })}
                    className="tako-tab-seg-btn"
                  >
                    {ef.label}
                  </button>
                ))}
              </div>
            </div>
          )}

          {/* Skip Permissions Toggle */}
          {tool.supportsSkipPermissions && tool.skipPermissionsLabel && (
            <div className="tako-setting-row flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[13px] font-medium text-[var(--text-primary)] flex items-center gap-1.5">
                  <ShieldAlert className="h-3.5 w-3.5 text-[var(--warning)]" />
                  <span>免确认快速模式</span>
                </div>
                <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5">
                  {tool.skipPermissionsLabel}；将跳过命令执行与文件写入确认提示，仅建议在受信任的本地代码仓开启。
                </p>
              </div>
              <button
                type="button"
                role="switch"
                data-testid="cli-detail-skip-permissions-switch"
                aria-checked={tool.skipPermissions}
                disabled={anyToolBusy}
                onClick={() =>
                  onUpdateConfig(tool.id, { skipPermissions: !tool.skipPermissions })
                }
                className="inline-flex items-center gap-2 cursor-pointer disabled:opacity-50"
              >
                <span className="text-[12px] text-[var(--text-secondary)]">
                  {tool.skipPermissions ? "已开启" : "已关闭"}
                </span>
                <span
                  className={`relative w-8 h-[18px] rounded-full transition-colors ${
                    tool.skipPermissions
                      ? "bg-[var(--accent)]"
                      : "bg-[var(--border-strong)]"
                  }`}
                >
                  <span
                    className={`absolute top-0.5 left-0.5 h-3.5 w-3.5 rounded-full bg-white shadow-sm transition-transform ${
                      tool.skipPermissions ? "translate-x-3.5" : "translate-x-0"
                    }`}
                  />
                </span>
              </button>
            </div>
          )}

          {/* 1-Click Restore Original Config Backup */}
          {tool.hasBackup && (
            <div
              data-testid="cli-detail-backup-row"
              className="tako-setting-row flex flex-wrap items-center justify-between gap-3"
            >
              <div className="min-w-0 flex-1">
                <div className="text-[13px] font-medium text-[var(--text-primary)]">
                  原版配置备份
                </div>
                <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5">
                  {tool.mode === "official"
                    ? "已还原为官方原版配置，备份文件仍安全保留。"
                    : "已自动备份接入前的原版配置，可随时一键无损还原并切回官方直连。"}
                </p>
              </div>
              <button
                type="button"
                data-testid="cli-detail-restore-backup-btn"
                disabled={anyToolBusy || tool.mode === "official"}
                onClick={() => onSetMode(tool.id, "official")}
                className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50"
              >
                <RotateCcw className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                <span>{tool.mode === "official" ? "已恢复原版" : "一键恢复备份"}</span>
              </button>
            </div>
          )}

          {/* Collapsible Raw Config File Preview (Closed by default) */}
          <div className="py-2.5">
            <button
              type="button"
              data-testid="cli-detail-config-preview-toggle"
              aria-expanded={previewOpen}
              onClick={() => setPreviewOpen((prev) => !prev)}
              className="w-full flex items-center justify-between gap-2 text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
            >
              <span className="inline-flex items-center gap-2 min-w-0">
                <span>查看底层配置文件预览</span>
                <code className="text-[11px] font-mono text-[var(--text-muted)] truncate">
                  {tool.configPath}
                </code>
              </span>
              <ChevronDown
                className={`h-3.5 w-3.5 shrink-0 transition-transform ${
                  previewOpen ? "rotate-180" : ""
                }`}
              />
            </button>
            {previewOpen && (
              <div
                data-testid="cli-detail-config-preview-content"
                className="mt-2.5 flex flex-col gap-2"
              >
                <pre className="rounded-[9px] bg-[#131722] text-[#e2e8f0] p-3 font-mono text-[11.5px] leading-[1.6] overflow-x-auto whitespace-pre-wrap break-words selectable">
                  {cleanPreview}
                </pre>
                {cleanNotes.length > 0 && (
                  <div className="flex flex-col gap-1 text-[11.5px] text-[var(--text-muted)]">
                    {cleanNotes.map((n, idx) => (
                      <div key={idx}>· {n}</div>
                    ))}
                  </div>
                )}
              </div>
            )}
          </div>
        </div>
      </section>

      {/* 3. Compact Default Model Selector */}
      <section
        data-testid="cli-detail-model-picker"
        className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden flex flex-col"
      >
        <div className="px-4 py-3 border-b border-[var(--border)] flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex items-center flex-wrap gap-2 min-w-0">
            <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
              默认模型
            </h2>
            <span
              data-testid="cli-detail-current-model"
              className="text-[11px] font-mono font-medium px-2 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)]"
            >
              当前默认: {tool.model}
            </span>
          </div>

          <div className="flex items-center flex-wrap gap-2">
            <div className="relative w-[176px]">
              <Search className="h-3.5 w-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
              <input
                type="text"
                data-testid="cli-detail-model-search"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="搜索模型..."
                className="w-full h-7 pl-8 pr-6 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[11.5px] text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
              />
              {search && (
                <button
                  type="button"
                  onClick={() => setSearch("")}
                  className="p-0.5 rounded text-[var(--text-muted)] hover:text-[var(--text-primary)] absolute right-1.5 top-1/2 -translate-y-1/2 cursor-pointer"
                >
                  <X className="h-3 w-3" />
                </button>
              )}
            </div>

            <div className="flex items-center gap-1">
              <input
                type="text"
                data-testid="cli-detail-custom-model-input"
                value={customModelDraft}
                onChange={(e) => setCustomModelDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && customModelDraft.trim()) {
                    selectModel(customModelDraft.trim());
                    setCustomModelDraft("");
                  }
                }}
                placeholder="自定义模型 ID..."
                className="h-7 w-[132px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[11.5px] font-mono text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
              />
              {customModelDraft.trim() && (
                <button
                  type="button"
                  onClick={() => {
                    selectModel(customModelDraft.trim());
                    setCustomModelDraft("");
                  }}
                  className="h-7 px-2.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11px] font-medium cursor-pointer"
                >
                  应用
                </button>
              )}
            </div>

            <button
              type="button"
              disabled={catalogLoading}
              onClick={() => void loadCatalog(true)}
              title="刷新模型列表"
              className="h-7 w-7 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center cursor-pointer disabled:opacity-50"
            >
              <RefreshCw
                className={`h-3.5 w-3.5 ${catalogLoading ? "animate-spin" : ""}`}
              />
            </button>
          </div>
        </div>

        <div className="p-3.5 flex flex-col gap-2.5">
          {catalogLoading && !catalog ? (
            <div className="py-10 text-center text-[12.5px] text-[var(--text-secondary)]">
              正在同步可用模型...
            </div>
          ) : catalogError && !catalog ? (
            <div className="py-8 text-center flex flex-col items-center gap-2 text-[12.5px] text-[var(--danger)]">
              <span>{catalogError}</span>
              <button
                type="button"
                onClick={() => void loadCatalog(true)}
                className="h-7 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-primary)] text-[11.5px] cursor-pointer"
              >
                重试拉取
              </button>
            </div>
          ) : displayedModels.length === 0 ? (
            <div className="py-8 text-center text-[12.5px] text-[var(--text-muted)]">
              没有匹配的模型，可调整搜索词或在上方直接输入自定义模型 ID。
            </div>
          ) : (
            <>
              <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
                {displayedModels.map((m) => {
                  const isSelected = m.id.toLowerCase() === tool.model.toLowerCase();
                  const ctxLabel = formatContextWindow(m.contextWindow);
                  const avgPrice = formatPlazaMoney(
                    m.realizedUsdPerM ?? m.standardLoadUsdPerM ?? m.inputUsdPerM,
                    { currency, tokenUnit },
                  );

                  return (
                    <div
                      key={m.id}
                      data-testid={`cli-model-card-${m.id}`}
                      role="button"
                      tabIndex={0}
                      onClick={() => {
                        if (!isSelected && !anyToolBusy) {
                          selectModel(m.id);
                        }
                      }}
                      onKeyDown={(e) => {
                        if (
                          (e.key === "Enter" || e.key === " ") &&
                          !isSelected &&
                          !anyToolBusy
                        ) {
                          e.preventDefault();
                          selectModel(m.id);
                        }
                      }}
                      className={`rounded-[10px] border px-3 py-2.5 flex flex-col gap-1.5 transition cursor-pointer ${
                        isSelected
                          ? "border-[var(--accent)] bg-[var(--accent-soft)]/35 ring-1 ring-[var(--accent-border)]"
                          : "border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] hover:bg-[var(--bg-subtle)]/35"
                      }`}
                    >
                      <div className="flex items-center justify-between gap-2 min-w-0">
                        <div className="flex items-center gap-2 min-w-0 flex-1">
                          <ModelFamilyIcon family={m.family} size="sm" />
                          <span className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                            {m.displayName}
                          </span>
                          {m.recommended && (
                            <Star className="h-3 w-3 text-[var(--warning)] fill-current shrink-0" />
                          )}
                        </div>

                        {isSelected ? (
                          <span className="h-5 px-2 rounded-full bg-[var(--accent)] text-white text-[10.5px] font-semibold inline-flex items-center gap-1 shrink-0">
                            <Check className="h-2.5 w-2.5 stroke-[2.5]" />
                            <span>当前默认</span>
                          </span>
                        ) : tool.installed ? (
                          <button
                            type="button"
                            data-testid={`cli-model-launch-${m.id}`}
                            disabled={anyToolBusy}
                            onClick={(e) => {
                              e.stopPropagation();
                              onLaunchInTerminal(
                                tool.id,
                                activeTerm.id,
                                workDirDraft,
                                m.id,
                              );
                            }}
                            className="h-5 px-2 rounded-full bg-[var(--accent-soft)] hover:bg-[var(--accent)] text-[var(--accent)] hover:text-white text-[10.5px] font-semibold inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-50 shrink-0"
                          >
                            <Play className="h-2.5 w-2.5 fill-current" />
                            <span>直接启动</span>
                          </button>
                        ) : (
                          <span className="text-[10.5px] text-[var(--text-muted)] shrink-0">
                            选用
                          </span>
                        )}
                      </div>

                      <div className="flex items-center justify-between gap-2 text-[10.5px] text-[var(--text-muted)] min-w-0">
                        <code className="font-mono truncate">{m.id}</code>
                        <div className="flex items-center gap-1.5 shrink-0 tabular-nums">
                          {ctxLabel && (
                            <span className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-[var(--bg-subtle)]">
                              <Layers className="h-2.5 w-2.5" />
                              <span>{ctxLabel}</span>
                            </span>
                          )}
                          <span className="font-medium text-[var(--text-secondary)]">
                            {m.isFree
                              ? "免费"
                              : avgPrice
                                ? `${avgPrice}/${tokenUnit}`
                                : "按量计费"}
                          </span>
                        </div>
                      </div>
                    </div>
                  );
                })}
              </div>

              {!deferredSearch.trim() && eligibleModels.length > displayedModels.length && (
                <button
                  type="button"
                  data-testid="cli-detail-toggle-all-models"
                  onClick={() => setShowAllModels(true)}
                  className="self-center h-7 px-3 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
                >
                  展开全部 {eligibleModels.length} 个模型
                </button>
              )}
              {!deferredSearch.trim() && showAllModels && eligibleModels.length > 8 && (
                <button
                  type="button"
                  data-testid="cli-detail-toggle-all-models"
                  onClick={() => setShowAllModels(false)}
                  className="self-center h-7 px-3 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
                >
                  收起至推荐模型
                </button>
              )}
            </>
          )}
        </div>
      </section>
    </div>
  );
}
