import { useDeferredValue, useEffect, useMemo, useState } from "react";
import {
  Check,
  ChevronDown,
  Coins,
  Copy,
  Download,
  Flame,
  FolderOpen,
  Gauge,
  Globe,
  KeyRound,
  Layers,
  Loader2,
  Play,
  RefreshCw,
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
  type ClientModelOption,
  type ClientModelsResponse,
} from "../lib/api";
import { copyTextWithFallback } from "../lib/growth";
import { traexEfforts, traexModelPatch } from "../lib/traex-efforts";
import {
  formatOfficialDiscountBadge,
  formatPlazaMoney,
  formatPromoBadge,
  matchesPlazaQuickFilter,
  readStoredPlazaCurrency,
  readStoredPlazaPriceMode,
  readStoredTokenUnit,
  writeStoredPlazaPriceMode,
  type PlazaPriceMode,
  type PlazaQuickFilterId,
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

const QUICK_FILTERS: { id: PlazaQuickFilterId | "recommended"; label: string }[] = [
  { id: "all", label: "全部" },
  { id: "recommended", label: "推荐" },
  { id: "promo", label: "🔥 特惠" },
  { id: "cheap", label: "≤9折" },
  { id: "code", label: "编程" },
  { id: "long", label: "1M+上下文" },
];

function formatContextWindow(tokens: number | null): string | null {
  if (!tokens || tokens <= 0) return null;
  if (tokens >= 1_000_000) {
    const m = tokens / 1_000_000;
    return Number.isInteger(m) ? `${m}M` : `${Number(m.toFixed(1))}M`;
  }
  if (tokens >= 1_000) return `${Math.round(tokens / 1_000)}K`;
  return `${tokens}`;
}

function getEffectiveSortPrice(
  m: ClientModelOption,
  priceMode: PlazaPriceMode,
): number | null {
  if (m.isFree) return 0;
  if (m.quotaType === 1 || (m.requestUsd != null && m.inputUsdPerM == null)) {
    return m.requestUsd != null && m.requestUsd > 0 ? m.requestUsd : null;
  }
  if (priceMode === "detail" && m.inputUsdPerM != null && m.inputUsdPerM > 0) {
    return m.inputUsdPerM;
  }
  if (m.realizedUsdPerM != null && m.realizedUsdPerM > 0) return m.realizedUsdPerM;
  if (m.standardLoadUsdPerM != null && m.standardLoadUsdPerM > 0)
    return m.standardLoadUsdPerM;
  if (m.inputUsdPerM != null && m.inputUsdPerM > 0) return m.inputUsdPerM;
  return null;
}

export function CliToolDetailPanel({
  toolId,
  snapshot,
  loading,
  loggedIn,
  busyCliKey,
  preferredTerminal,
  cliWorkDir,
  onSelectTool,
  onSetMode,
  onUpdateConfig,
  onInstallTakoCli,
  onInstallCliTool,
  cliUpdates = null,
  onSyncTakoCliAuth,
  onLaunchInTerminal,
  onSelectTerminal,
  onChangeWorkDir,
  onRefresh,
  onNotify,
}: CliToolDetailPanelProps) {
  const tools = snapshot?.tools ?? [];
  const tool: CliToolSnapshot | null =
    tools.find((t) => t.id === toolId) ?? tools[0] ?? null;
  const takoCli = snapshot?.takoCli;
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
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  // Embedded Model Square Catalog State
  const [catalog, setCatalog] = useState<ClientModelsResponse | null>(null);
  const [catalogLoading, setCatalogLoading] = useState(false);
  const [catalogError, setCatalogError] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const deferredSearch = useDeferredValue(search);
  const [quickFilter, setQuickFilter] = useState<PlazaQuickFilterId | "recommended">("all");
  const [activeFamily, setActiveFamily] = useState<string>("__all__");
  const [sortBy, setSortBy] = useState<"default" | "price" | "speed">("default");
  const [priceMode, setPriceMode] = useState<PlazaPriceMode>(() =>
    readStoredPlazaPriceMode(),
  );
  const [expandedModelId, setExpandedModelId] = useState<string | null>(null);

  const currency = readStoredPlazaCurrency();
  const tokenUnit = readStoredTokenUnit();

  useEffect(() => {
    const nextDir = cliWorkDir || snapshot?.defaultWorkDir;
    if (nextDir) setWorkDirDraft(nextDir);
  }, [cliWorkDir, snapshot?.defaultWorkDir]);

  useEffect(() => {
    setExpandedModelId(null);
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

  const familyStats = useMemo(() => {
    if (!catalog) return [];
    const map = new Map<string, number>();
    for (const m of catalog.models) {
      map.set(m.family, (map.get(m.family) ?? 0) + 1);
    }
    return Array.from(map.entries()).map(([family, total]) => ({ family, total }));
  }, [catalog]);

  const filteredModels = useMemo(() => {
    if (!catalog) return [];
    const q = deferredSearch.trim().toLowerCase();
    const matched = catalog.models.filter((m) => {
      // Exclude pure embedding/video/audio models unless explicitly searched
      if (
        !q &&
        m.capabilities.length > 0 &&
        !m.capabilities.includes("chat") &&
        !m.capabilities.includes("code") &&
        !m.capabilities.includes("reason")
      ) {
        return false;
      }
      if (quickFilter === "recommended") {
        if (!m.recommended) return false;
      } else if (!matchesPlazaQuickFilter(m, quickFilter)) {
        return false;
      }
      if (activeFamily !== "__all__" && m.family !== activeFamily) return false;
      if (!q) return true;
      return (
        m.id.toLowerCase().includes(q) ||
        m.displayName.toLowerCase().includes(q) ||
        m.family.toLowerCase().includes(q) ||
        (m.vendorName ?? "").toLowerCase().includes(q) ||
        m.description.toLowerCase().includes(q)
      );
    });

    if (sortBy === "default") return matched;
    const indexed = matched.map((item, idx) => ({ item, idx }));
    if (sortBy === "price") {
      indexed.sort((a, b) => {
        const pa = getEffectiveSortPrice(a.item, priceMode);
        const pb = getEffectiveSortPrice(b.item, priceMode);
        if (pa == null && pb == null) return a.idx - b.idx;
        if (pa == null) return 1;
        if (pb == null) return -1;
        return pa !== pb ? pa - pb : a.idx - b.idx;
      });
    } else if (sortBy === "speed") {
      indexed.sort((a, b) => {
        const sa = a.item.avgTps != null && a.item.avgTps > 0 ? a.item.avgTps : null;
        const sb = b.item.avgTps != null && b.item.avgTps > 0 ? b.item.avgTps : null;
        if (sa == null && sb == null) return a.idx - b.idx;
        if (sa == null) return 1;
        if (sb == null) return -1;
        return sb !== sa ? sb - sa : a.idx - b.idx;
      });
    }
    return indexed.map((entry) => entry.item);
  }, [activeFamily, catalog, deferredSearch, priceMode, quickFilter, sortBy]);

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
  const takoEngineBusy = busyCliKey === "tako-cli:install";
  const syncAuthBusy = busyCliKey === "tako-cli:sync-auth";
  const anyToolBusy = modeBusy || configBusy || launchBusy || installBusy;
  const findModel = (id: string) => catalog?.models.find((model) => model.id.toLowerCase() === id.toLowerCase());
  const effortOptions = traexEfforts(findModel(tool.model));
  const selectModel = (id: string) => {
    const model = findModel(id);
    onUpdateConfig(tool.id, tool.supportsEffort && model ? traexModelPatch(model, tool.effort) : { model: id });
  };

  const modeChoices: { id: AppMode; label: string }[] = tool.supportedModes.map((m) => ({
    id: m,
    label:
      m === "fusion"
        ? "融合 Profile"
        : m === "tako"
          ? tool.id === "traex"
            ? "Tako 全托管"
            : "Tako CLI 托管"
          : "官方原版",
  }));

  return (
    <div
      data-testid={`cli-detail-panel-${tool.id}`}
      className="w-full max-w-[820px] mx-auto flex flex-col gap-3.5 pb-6 min-w-0"
    >
      {/* Quick Horizontal Switcher across all 6 CLI Tools */}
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
            onClick={onRefresh}
            disabled={loading}
            className="h-7 px-2.5 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
          >
            <RefreshCw className={`h-3 w-3 ${loading ? "animate-spin" : ""}`} />
            <span>刷新状态</span>
          </button>
        </div>
      )}

      {/* 1. Hero Summary Card */}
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
                  <span className="text-[11px] font-medium px-2 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)] tabular-nums">
                    {tool.installSource === "tako-cli" ? "Tako CLI 托管" : "系统已安装"}
                    {tool.version ? ` ${formatVersion(tool.version)}` : ""}
                  </span>
                ) : (
                  <span className="text-[11px] font-medium px-2 py-0.5 rounded-full bg-[var(--warning-soft)] text-[var(--warning)]">
                    尚未安装
                  </span>
                )}
                {tool.installed && updateInfo?.hasUpdate && (
                  <span
                    data-testid="cli-detail-update-badge"
                    className="text-[11px] font-semibold px-2 py-0.5 rounded-full bg-[var(--warning-soft)] text-[var(--warning)] tabular-nums"
                  >
                    可更新到{updateInfo.latestVersion ? ` ${formatVersion(updateInfo.latestVersion)}` : "最新版"}
                  </span>
                )}
                {tool.installed && updateInfo && !updateInfo.hasUpdate && updateInfo.latestVersion && (
                  <span className="text-[11px] font-medium px-2 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-secondary)] tabular-nums">
                    已是最新
                  </span>
                )}
                {updateInfo?.error && (
                  <span
                    title={updateInfo.error}
                    className="text-[11px] font-medium px-2 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-muted)] cursor-help"
                  >
                    远端版本检测失败
                  </span>
                )}
              </div>
              <p className="text-[12px] text-[var(--text-secondary)] mt-0.5">
                {tool.subtitle}
              </p>
            </div>
          </div>

          {/* Hero Primary Actions */}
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
                    title={
                      updateInfo?.hasUpdate && updateInfo.latestVersion
                        ? `升级到 ${formatVersion(updateInfo.latestVersion)}（运行 ${tool.installCommand}）`
                        : `运行 ${tool.installCommand}`
                    }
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
                <span>
                  {installBusy
                    ? "正在通过 Tako CLI 安装..."
                    : "通过 Tako CLI 一键安装"}
                </span>
              </button>
            ) : (
              <button
                type="button"
                onClick={() =>
                  void handleCopy("install-cmd", tool.installCommand, "安装命令")
                }
                className="h-8 px-3.5 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold inline-flex items-center gap-1.5 transition cursor-pointer"
              >
                {copiedKey === "install-cmd" ? (
                  <Check className="h-3.5 w-3.5" />
                ) : (
                  <Copy className="h-3.5 w-3.5" />
                )}
                <span>复制官方安装命令</span>
              </button>
            )}
          </div>
        </div>

        {/* Live Command Bar */}
        <div className="rounded-[9px] border border-[var(--border)] bg-[var(--bg-canvas)]/80 px-3 py-2 flex items-center justify-between gap-2">
          <div className="flex items-center gap-2 min-w-0">
            <Terminal className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
            <code
              data-testid="cli-detail-launch-command"
              className="text-[12px] font-mono text-[var(--text-primary)] truncate selectable"
            >
              {tool.installed ? tool.launchCommand : tool.installCommand}
            </code>
          </div>
          <button
            type="button"
            onClick={() =>
              void handleCopy(
                "hero-cmd",
                tool.installed ? tool.launchCommand : tool.installCommand,
                tool.installed ? "启动命令" : "安装命令",
              )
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
      </section>

      {/* 2. Mode & Runtime Settings Card */}
      <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] overflow-hidden">
        <div className="tako-panel-head border-b border-[var(--border)] flex items-center justify-between gap-2">
          <div>
            <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
              运行模式与终端参数
            </h2>
            <p className="text-[11px] text-[var(--text-muted)] mt-0.5">
              修改会立即持久化并在下次点击「打开终端」时生效。
            </p>
          </div>
        </div>

        <div className="divide-y divide-[var(--border)] tako-panel-body">
          {/* Mode Row */}
          <div className="tako-setting-row flex flex-wrap items-center justify-between gap-3">
            <div className="min-w-0 flex-1">
              <div className="text-[13px] font-medium text-[var(--text-primary)]">
                接入模式
              </div>
              <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5">
                {tool.id === "traex"
                  ? "推荐「融合 Profile」，保留官方默认配置并通过 traex -p tako 接入 Tako 网关。"
                  : "选择 Tako CLI 托管将自动使用 Tako 账号与下方所选模型；切回官方则原版直连。"}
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

          {/* Tako CLI Engine Linkage Row */}
          {tool.managedByTakoCli && takoCli && (
            <div className="tako-setting-row flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[13px] font-medium text-[var(--text-primary)] flex items-center gap-1.5">
                  <Sparkles className="h-3.5 w-3.5 text-[var(--accent)]" />
                  <span>Tako CLI 引擎与密钥联动</span>
                </div>
                <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5">
                  {takoCli.installed
                    ? takoCli.keySynced
                      ? `Tako CLI ${formatVersion(takoCli.version)} 已就绪，当前账号密钥已同步至 ~/.tako/config.json`
                      : `Tako CLI ${formatVersion(takoCli.version)} 已安装；启动时会自动同步当前密钥（也可手动立即同步）`
                    : "尚未安装 Tako CLI，点击右侧即可自动安装并打通所有 CLI 的一键安装与模型透传。"}
                </p>
              </div>
              <div className="flex items-center gap-1.5 shrink-0">
                {takoCli.installed && loggedIn && !takoCli.keySynced && (
                  <button
                    type="button"
                    disabled={syncAuthBusy || takoEngineBusy}
                    onClick={onSyncTakoCliAuth}
                    className="h-8 px-2.5 rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:bg-[var(--accent)] hover:text-white text-[var(--accent)] text-[12px] font-medium inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
                  >
                    {syncAuthBusy ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <KeyRound className="h-3.5 w-3.5" />
                    )}
                    <span>同步密钥</span>
                  </button>
                )}
                <button
                  type="button"
                  disabled={takoEngineBusy}
                  onClick={onInstallTakoCli}
                  className="h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
                >
                  {takoEngineBusy ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Download className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                  )}
                  <span>{takoCli.installed ? "更新 Tako CLI" : "安装 Tako CLI"}</span>
                </button>
              </div>
            </div>
          )}

          {/* Version Update Row */}
          {tool.installed && (
            <div className="tako-setting-row flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[13px] font-medium text-[var(--text-primary)] flex items-center gap-1.5">
                  <Download className="h-3.5 w-3.5 text-[var(--accent)]" />
                  <span>版本更新</span>
                </div>
                <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5">
                  {!tool.canOneClickInstall
                    ? "该工具由官方渠道分发，重新执行安装命令即可覆盖升级到最新版。"
                    : updateInfo?.hasUpdate && updateInfo.latestVersion
                      ? `检测到新版本 ${formatVersion(updateInfo.latestVersion)}（当前 ${tool.version ? formatVersion(tool.version) : "未知"}），点击右侧一键升级。`
                      : updateInfo?.latestVersion
                        ? "当前已是最新版本，点击右侧仍可强制重装最新版。"
                        : updateInfo?.error
                          ? "远端最新版本检测失败，点击「检查更新」重试；仍可直接执行更新命令。"
                          : "点击「检查更新」查询远端最新版本；更新执行后会显示升级前后版本对比。"}
                </p>
                {tool.installed && !tool.canOneClickInstall && (
                  <p className="text-[11px] text-[var(--text-secondary)] mt-1">
                    更新指引：复制下方安装命令在终端重新执行即可覆盖安装最新版。
                  </p>
                )}
              </div>
              <div className="flex items-center gap-1.5 shrink-0">
                {!tool.canOneClickInstall && (
                  <button
                    type="button"
                    onClick={() =>
                      void handleCopy("update-cmd", tool.installCommand, "更新命令")
                    }
                    className="h-8 px-2.5 rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:bg-[var(--accent)] hover:text-white text-[var(--accent)] text-[12px] font-medium inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    {copiedKey === "update-cmd" ? (
                      <Check className="h-3.5 w-3.5" />
                    ) : (
                      <Copy className="h-3.5 w-3.5" />
                    )}
                    <span>复制更新命令</span>
                  </button>
                )}
              </div>
            </div>
          )}

          {/* Terminal & WorkDir Row */}
          <div className="tako-setting-row flex flex-wrap items-center justify-between gap-3">
            <div className="min-w-0 flex-1">
              <div className="text-[13px] font-medium text-[var(--text-primary)]">
                启动终端与工作目录
              </div>
              <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5">
                一键启动时自动切换到此目录并在所选终端运行命令。
              </p>
            </div>
            <div className="flex items-center flex-wrap gap-2 shrink-0">
              <select
                aria-label="选择启动终端"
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

              <div className="flex items-center gap-1">
                <div className="relative">
                  <FolderOpen className="h-3.5 w-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                  <input
                    type="text"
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
          </div>

          {/* Reasoning Effort (TraeX) */}
          {tool.supportsEffort && effortOptions.length > 0 && (
            <div className="tako-setting-row flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[13px] font-medium text-[var(--text-primary)]">
                  模型推理深度
                </div>
                <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5">
                  写入 <code className="font-mono">model_reasoning_effort</code>，控制思考预算。
                </p>
              </div>
              <div className="tako-tab-seg tako-tab-seg-sm">
                {effortOptions.map((ef) => (
                  <button
                    key={ef.id}
                    type="button"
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
                  {tool.skipPermissionsLabel}，适合受信任的本地代码仓库。
                </p>
              </div>
              <button
                type="button"
                role="switch"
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

          {/* Collapsible Config Preview */}
          <div className="py-2.5">
            <button
              type="button"
              onClick={() => setPreviewOpen((prev) => !prev)}
              className="w-full flex items-center justify-between text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
            >
              <span>查看配置文件与启动命令预览（{tool.configPath}）</span>
              <ChevronDown
                className={`h-3.5 w-3.5 transition-transform ${
                  previewOpen ? "rotate-180" : ""
                }`}
              />
            </button>
            {previewOpen && (
              <div className="mt-2.5 flex flex-col gap-2">
                <pre className="rounded-[9px] bg-[#131722] text-[#e2e8f0] p-3 font-mono text-[11.5px] leading-[1.6] overflow-x-auto whitespace-pre-wrap break-words selectable">
                  {tool.configPreview}
                </pre>
                {tool.notes.length > 0 && (
                  <div className="flex flex-col gap-1 text-[11.5px] text-[var(--text-muted)]">
                    {tool.notes.map((n, idx) => (
                      <div key={idx}>· {n}</div>
                    ))}
                  </div>
                )}
              </div>
            )}
          </div>
        </div>
      </section>

      {/* 3. Inline Model Square Style Visual Model Selector */}
      <section
        data-testid="cli-detail-model-picker"
        className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden flex flex-col"
      >
        {/* Header */}
        <div className="px-4 py-3 border-b border-[var(--border)] flex flex-wrap items-center justify-between gap-2.5">
          <div className="min-w-0">
            <div className="flex items-center flex-wrap gap-2">
              <h2 className="text-[14px] font-semibold text-[var(--text-primary)]">
                模型选择与实时定价
              </h2>
              <span className="text-[11px] font-mono font-medium px-2 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)]">
                当前默认: {tool.model}
              </span>
            </div>
            <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5">
              同步模型广场全量实时价格与吞吐；点选任意卡片即刻切换默认模型，或直接用该模型启动终端。
            </p>
          </div>

          <div className="flex items-center gap-1.5 shrink-0">
            <div className="tako-tab-seg tako-tab-seg-sm">
              <button
                type="button"
                data-active={priceMode === "detail" ? "true" : "false"}
                onClick={() => {
                  setPriceMode("detail");
                  writeStoredPlazaPriceMode("detail");
                }}
                className="tako-tab-seg-btn"
              >
                明细价
              </button>
              <button
                type="button"
                data-active={priceMode === "avg" ? "true" : "false"}
                onClick={() => {
                  setPriceMode("avg");
                  writeStoredPlazaPriceMode("avg");
                }}
                className="tako-tab-seg-btn"
              >
                均价
              </button>
            </div>
            <button
              type="button"
              disabled={catalogLoading}
              onClick={() => void loadCatalog(true)}
              title="重新同步网关最新模型与价格"
              className="h-7 w-7 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center cursor-pointer disabled:opacity-50"
            >
              <RefreshCw
                className={`h-3.5 w-3.5 ${catalogLoading ? "animate-spin" : ""}`}
              />
            </button>
          </div>
        </div>

        {/* Search + Sort + Custom Model Input + Quick Filters */}
        <div className="px-4 py-2.5 border-b border-[var(--border)] bg-[var(--bg-canvas)]/45 flex flex-col gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <div className="relative flex-1 min-w-[180px]">
              <Search className="h-3.5 w-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
              <input
                type="text"
                data-testid="cli-detail-model-search"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="搜索模型名、ID 或厂商..."
                className="w-full h-8 pl-8 pr-7 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] text-[12px] text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
              />
              {search && (
                <button
                  type="button"
                  onClick={() => setSearch("")}
                  className="p-0.5 rounded text-[var(--text-muted)] hover:text-[var(--text-primary)] absolute right-2 top-1/2 -translate-y-1/2 cursor-pointer"
                >
                  <X className="h-3 w-3" />
                </button>
              )}
            </div>

            <div className="tako-tab-seg tako-tab-seg-sm">
              {(
                [
                  { id: "default", label: "推荐", Icon: null },
                  { id: "price", label: "价格↑", Icon: Coins },
                  { id: "speed", label: "吞吐↓", Icon: Gauge },
                ] as const
              ).map(({ id, label, Icon }) => (
                <button
                  key={id}
                  type="button"
                  data-active={sortBy === id ? "true" : "false"}
                  onClick={() => setSortBy(id)}
                  className="tako-tab-seg-btn"
                >
                  {Icon && <Icon className="h-3 w-3 shrink-0" />}
                  <span>{label}</span>
                </button>
              ))}
            </div>

            {/* Custom Model ID Quick Apply */}
            <div className="flex items-center gap-1">
              <input
                type="text"
                value={customModelDraft}
                onChange={(e) => setCustomModelDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && customModelDraft.trim()) {
                    selectModel(customModelDraft.trim());
                    setCustomModelDraft("");
                  }
                }}
                placeholder="自定义模型 ID..."
                className="h-8 w-[142px] px-2.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] text-[11.5px] font-mono text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
              />
              {customModelDraft.trim() && (
                <button
                  type="button"
                  onClick={() => {
                    selectModel(customModelDraft.trim());
                    setCustomModelDraft("");
                  }}
                  className="h-8 px-2.5 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium cursor-pointer"
                >
                  应用
                </button>
              )}
            </div>
          </div>

          {/* Scene Quick Filters + Vendor Chips */}
          <div className="flex flex-wrap items-center gap-1.5">
            {QUICK_FILTERS.map((qf) => {
              const active = quickFilter === qf.id;
              return (
                <button
                  key={qf.id}
                  type="button"
                  onClick={() => setQuickFilter(qf.id)}
                  className={`h-6 px-2.5 rounded-full text-[11px] font-medium transition cursor-pointer border ${
                    active
                      ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent)]"
                      : "bg-[var(--bg-card)] border-[var(--border)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  {qf.label}
                </button>
              );
            })}

            {familyStats.length > 0 && (
              <>
                <span className="h-3.5 w-px bg-[var(--border)] mx-0.5" aria-hidden="true" />
                <button
                  type="button"
                  onClick={() => setActiveFamily("__all__")}
                  className={`h-6 px-2 rounded-full text-[11px] transition cursor-pointer border ${
                    activeFamily === "__all__"
                      ? "bg-[var(--bg-card)] border-[var(--border-strong)] text-[var(--text-primary)] font-semibold"
                      : "border-transparent text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  全部厂商
                </button>
                {familyStats.slice(0, 7).map((st) => {
                  const active = activeFamily === st.family;
                  return (
                    <button
                      key={st.family}
                      type="button"
                      onClick={() => setActiveFamily(st.family)}
                      className={`h-6 px-2 rounded-full text-[11px] inline-flex items-center gap-1 transition cursor-pointer border ${
                        active
                          ? "bg-[var(--bg-card)] border-[var(--border-strong)] text-[var(--text-primary)] font-semibold"
                          : "border-transparent text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                      }`}
                    >
                      <span>{st.family}</span>
                      <span className="tabular-nums opacity-70 text-[10px]">
                        {st.total}
                      </span>
                    </button>
                  );
                })}
              </>
            )}
          </div>
        </div>

        {/* Model Cards Grid */}
        <div className="p-3.5">
          {catalogLoading && !catalog ? (
            <div className="py-12 text-center text-[12.5px] text-[var(--text-secondary)]">
              正在同步模型广场目录与实时定价...
            </div>
          ) : catalogError && !catalog ? (
            <div className="py-10 text-center flex flex-col items-center gap-2 text-[12.5px] text-[var(--danger)]">
              <span>{catalogError}</span>
              <button
                type="button"
                onClick={() => void loadCatalog(true)}
                className="h-7 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-primary)] text-[11.5px] cursor-pointer"
              >
                重试拉取
              </button>
            </div>
          ) : filteredModels.length === 0 ? (
            <div className="py-10 text-center text-[12.5px] text-[var(--text-muted)]">
              没有匹配的模型，可调整筛选或直接在上方输入自定义模型 ID。
            </div>
          ) : (
            <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
              {filteredModels.map((m) => {
                const isSelected = m.id.toLowerCase() === tool.model.toLowerCase();
                const isExpanded = expandedModelId === m.id;
                const ctxLabel = formatContextWindow(m.contextWindow);
                const discountBadge = formatOfficialDiscountBadge(m.officialMultiplier);
                const promoBadge = formatPromoBadge(m.promoEndsOn);
                const inPrice = formatPlazaMoney(m.inputUsdPerM, { currency, tokenUnit });
                const cachePrice = formatPlazaMoney(m.cacheUsdPerM, { currency, tokenUnit });
                const outPrice = formatPlazaMoney(m.outputUsdPerM, { currency, tokenUnit });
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
                      if ((e.key === "Enter" || e.key === " ") && !isSelected && !anyToolBusy) {
                        e.preventDefault();
                        selectModel(m.id);
                      }
                    }}
                    className={`rounded-[11px] border p-3 flex flex-col gap-2 transition cursor-pointer ${
                      isSelected
                        ? "border-[var(--accent)] bg-[var(--accent-soft)]/35 ring-1 ring-[var(--accent-border)]"
                        : "border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] hover:bg-[var(--bg-subtle)]/35"
                    }`}
                  >
                    {/* Top Row */}
                    <div className="flex items-start justify-between gap-2 min-w-0">
                      <div className="flex items-center gap-2 min-w-0 flex-1">
                        <ModelFamilyIcon family={m.family} size="sm" />
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5 min-w-0">
                            <span className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                              {m.displayName}
                            </span>
                            {m.recommended && (
                              <Star className="h-3 w-3 text-[var(--warning)] fill-current shrink-0" />
                            )}
                          </div>
                          <div className="text-[10.5px] font-mono text-[var(--text-muted)] truncate">
                            {m.id}
                          </div>
                        </div>
                      </div>

                      {isSelected ? (
                        <span className="h-5 px-2 rounded-full bg-[var(--accent)] text-white text-[10.5px] font-semibold inline-flex items-center gap-1 shrink-0">
                          <Check className="h-2.5 w-2.5 stroke-[2.5]" />
                          <span>当前默认</span>
                        </span>
                      ) : (
                        <span className="text-[10.5px] text-[var(--text-muted)] shrink-0">
                          点击选用
                        </span>
                      )}
                    </div>

                    {/* Badges Row */}
                    {(promoBadge || discountBadge) && (
                      <div className="flex flex-wrap items-center gap-1">
                        {promoBadge && (
                          <span className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded text-[10px] font-semibold bg-[var(--warning-soft)] text-[var(--warning)]">
                            <Flame className="h-2.5 w-2.5" />
                            <span>{promoBadge.replace(/^🔥\s*/, "")}</span>
                          </span>
                        )}
                        {discountBadge && (
                          <span
                            className="inline-flex items-center px-1.5 py-0.5 rounded text-[10px] font-medium tabular-nums"
                            style={
                              (m.officialMultiplier ?? 1) <= 1.005
                                ? {
                                    backgroundColor: "var(--success-soft)",
                                    color: "var(--success)",
                                  }
                                : {
                                    backgroundColor: "var(--bg-subtle)",
                                    color: "var(--text-secondary)",
                                  }
                            }
                          >
                            {discountBadge}
                          </span>
                        )}
                      </div>
                    )}

                    {/* Pricing Strip */}
                    <div className="rounded-[8px] bg-[var(--bg-canvas)]/75 border border-[var(--border)] px-2.5 py-1.5 text-[11px] tabular-nums">
                      {m.isFree ? (
                        <div className="flex items-center justify-between">
                          <span className="text-[var(--text-muted)]">平台计费</span>
                          <span className="font-semibold text-[var(--success)]">免费可用</span>
                        </div>
                      ) : priceMode === "detail" ? (
                        <div className="grid grid-cols-3 gap-1.5">
                          <div>
                            <div className="text-[9.5px] text-[var(--text-muted)]">
                              输入/{tokenUnit}
                            </div>
                            <div className="font-semibold text-[var(--text-primary)] truncate">
                              {inPrice ?? "—"}
                            </div>
                          </div>
                          <div>
                            <div className="text-[9.5px] text-[var(--text-muted)]">
                              缓存/{tokenUnit}
                            </div>
                            <div className="font-semibold text-[var(--success)] truncate">
                              {cachePrice ?? "—"}
                            </div>
                          </div>
                          <div>
                            <div className="text-[9.5px] text-[var(--text-muted)]">
                              输出/{tokenUnit}
                            </div>
                            <div className="font-semibold text-[var(--text-primary)] truncate">
                              {outPrice ?? "—"}
                            </div>
                          </div>
                        </div>
                      ) : (
                        <div className="flex items-center justify-between">
                          <span className="text-[10.5px] text-[var(--text-muted)]">
                            {m.realizedUsdPerM ? "7日实付均价" : "标准负载均价"}
                          </span>
                          <span className="font-semibold text-[var(--accent)]">
                            {avgPrice ? `${avgPrice}/${tokenUnit}` : "—"}
                          </span>
                        </div>
                      )}
                    </div>

                    {/* Footer Meta + Direct Actions */}
                    <div
                      className="flex items-center justify-between gap-2 text-[10.5px] text-[var(--text-muted)] mt-auto"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <div className="flex items-center gap-1.5 min-w-0">
                        {m.avgTps != null && m.avgTps > 0 && (
                          <span className="px-1.5 py-0.5 rounded bg-[var(--success-soft)] text-[var(--success)] font-medium tabular-nums">
                            {Math.round(m.avgTps)} t/s
                          </span>
                        )}
                        {ctxLabel && (
                          <span className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] tabular-nums">
                            <Layers className="h-2.5 w-2.5" />
                            <span>{ctxLabel}</span>
                          </span>
                        )}
                      </div>

                      <div className="flex items-center gap-1 shrink-0">
                        <button
                          type="button"
                          onClick={() =>
                            setExpandedModelId((prev) => (prev === m.id ? null : m.id))
                          }
                          className="h-6 px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[10.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
                        >
                          {isExpanded ? "收起" : "详情"}
                        </button>

                        {tool.installed && (
                          <button
                            type="button"
                            data-testid={`cli-model-launch-${m.id}`}
                            disabled={anyToolBusy}
                            onClick={() =>
                              onLaunchInTerminal(
                                tool.id,
                                activeTerm.id,
                                workDirDraft,
                                m.id,
                              )
                            }
                            className="h-6 px-2 rounded-[6px] bg-[var(--accent-soft)] hover:bg-[var(--accent)] text-[var(--accent)] hover:text-white text-[10.5px] font-semibold inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-50"
                          >
                            <Play className="h-2.5 w-2.5 fill-current" />
                            <span>直接启动</span>
                          </button>
                        )}
                      </div>
                    </div>

                    {/* Inline Expandable Details (no native tooltip guessing) */}
                    {isExpanded && (
                      <div
                        className="mt-1 pt-2 border-t border-[var(--border)] text-[11px] text-[var(--text-secondary)] flex flex-col gap-1"
                        onClick={(e) => e.stopPropagation()}
                      >
                        {m.description && <div>{m.description}</div>}
                        <div className="flex flex-wrap gap-x-3 gap-y-0.5 text-[10.5px] text-[var(--text-muted)] tabular-nums">
                          {m.cacheHitRate != null && (
                            <span>缓存命中 {(m.cacheHitRate * 100).toFixed(1)}%</span>
                          )}
                          {m.avgLatencyMs != null && m.avgLatencyMs > 0 && (
                            <span>平均耗时 {(m.avgLatencyMs / 1000).toFixed(1)}s</span>
                          )}
                          {m.successRate != null && (
                            <span>成功率 {m.successRate.toFixed(1)}%</span>
                          )}
                        </div>
                        {m.channels.length > 0 && (
                          <div className="text-[10.5px] text-[var(--text-muted)]">
                            可用渠道：
                            {m.channels
                              .slice(0, 4)
                              .map((c) => `${c.name} (${c.ratio}x)`)
                              .join(" · ")}
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </section>
    </div>
  );
}
