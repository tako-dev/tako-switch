import { useCallback, useEffect, useMemo, useState } from "react";
import {
  ArrowRight,
  Brain,
  CheckCircle2,
  Film,
  FolderOpen,
  Globe,
  Globe2,
  Headphones,
  Image as ImageIcon,
  Layers,
  RefreshCw,
  RotateCcw,
  Sparkles,
  X,
} from "lucide-react";
import {
  api,
  type AppSnapshot,
  type EdgeOneSiteRecord,
  type EdgeOneStatus,
  type McpToolsConfig,
} from "../lib/api";
import {
  CONSULT_MODEL_PRESETS,
  McpInlineTheater,
  type McpToolKey,
} from "./McpInlineTheater";
import {
  APP_DISPLAY_NAMES,
  CLIENT_ORDER,
  StatusPill,
  ToggleSwitch,
  clientModeLabel,
} from "./UiPrimitives";

interface McpCardSpec {
  key: McpToolKey;
  mcpToolAttr: string;
  title: string;
  shortLabel: string;
  description: string;
  Icon: typeof ImageIcon;
}

const CORE_MCP_CARDS: McpCardSpec[] = [
  {
    key: "search",
    mcpToolAttr: "tako_web_search",
    title: "联网搜索",
    shortLabel: "联网",
    description: "实时权威信源检索与引用溯源，免额外搜索密钥。",
    Icon: Globe,
  },
  {
    key: "image",
    mcpToolAttr: "tako_generate_image",
    title: "图像生成",
    shortLabel: "生图",
    description: "文字生图、局部改图与多参考图融合，结果自动落盘。",
    Icon: ImageIcon,
  },
  {
    key: "video",
    mcpToolAttr: "tako_generate_video",
    title: "视频生成",
    shortLabel: "生视频",
    description: "首尾帧控制与动态成片生成，超时凭任务号续传。",
    Icon: Film,
  },
  {
    key: "audio",
    mcpToolAttr: "tako_generate_audio",
    title: "配音与声音",
    shortLabel: "声音",
    description: "自然语音旁白、声音克隆与音乐创作编辑。",
    Icon: Headphones,
  },
  {
    key: "consult",
    mcpToolAttr: "tako_consult",
    title: "多模型会诊",
    shortLabel: "外脑",
    description: "邀请第二外脑模型独立审阅架构、代码与边界方案。",
    Icon: Brain,
  },
];

interface McpCenterPanelProps {
  mcp: McpToolsConfig | null;
  savingMcp: boolean;
  loggedIn: boolean;
  loggingIn: boolean;
  edgeOneStatus: EdgeOneStatus | null;
  edgeOneSites: EdgeOneSiteRecord[];
  initialDrawerTab?: McpToolKey | null;
  onConsumeInitialTab?: () => void;
  onGoHome: () => void;
  onOpenWebPage: () => void;
  onToggleCoreTool: (key: McpToolKey) => void;
  onToggleWebPage: (next: boolean) => Promise<void>;
  onSelectConsultModel: (model: string) => void;
  onRequestLogin: () => void;
  onNotify?: (msg: string) => void;
}

export function McpCenterPanel({
  mcp,
  savingMcp,
  loggedIn,
  loggingIn,
  edgeOneStatus,
  edgeOneSites,
  initialDrawerTab,
  onConsumeInitialTab,
  onGoHome: _onGoHome,
  onOpenWebPage,
  onToggleCoreTool,
  onToggleWebPage,
  onSelectConsultModel,
  onRequestLogin,
  onNotify,
}: McpCenterPanelProps) {
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [drawerTab, setDrawerTab] = useState<McpToolKey>("image");

  // Local synced MCP patch for actions saved directly from this panel
  // (master toggle + outputDir) while preserving parent prop updates.
  const [localMcp, setLocalMcp] = useState<McpToolsConfig | null>(null);
  const [localAhead, setLocalAhead] = useState(false);
  const [savingLocal, setSavingLocal] = useState(false);

  // Media output directory editor
  const [outputDirDraft, setOutputDirDraft] = useState("");
  const [savingOutputDir, setSavingOutputDir] = useState(false);

  // Client sync mount status (read-only snapshot from dashboard)
  const [clientApps, setClientApps] = useState<AppSnapshot[]>([]);
  const [gatewayHealthy, setGatewayHealthy] = useState<boolean | null>(null);
  const [loadingClients, setLoadingClients] = useState(false);

  // Keep localMcp aligned whenever parent pushes a newer mcp object
  // unless this panel has already persisted newer settings directly.
  useEffect(() => {
    if (mcp && !localAhead) {
      setLocalMcp(mcp);
      setOutputDirDraft(mcp.outputDir ?? "");
    }
  }, [mcp, localAhead]);

  useEffect(() => {
    if (initialDrawerTab) {
      setDrawerTab(initialDrawerTab);
      setDrawerOpen(true);
      onConsumeInitialTab?.();
    }
  }, [initialDrawerTab, onConsumeInitialTab]);

  const effectiveMcp = localMcp ?? mcp;
  const busy = savingMcp || savingLocal;

  const loadClientSyncStatus = useCallback(async () => {
    setLoadingClients(true);
    try {
      const snap = await api.getDashboard(false);
      if (snap?.apps) {
        setClientApps(snap.apps);
      }
      if (typeof snap?.localGatewayHealthy === "boolean") {
        setGatewayHealthy(snap.localGatewayHealthy);
      }
    } catch {
      // keep existing snapshot on transient read failure
    } finally {
      setLoadingClients(false);
    }
  }, []);

  useEffect(() => {
    void loadClientSyncStatus();
  }, [loadClientSyncStatus, mcp]);

  const orderedClients = useMemo(() => {
    const byId = new Map(clientApps.map((app) => [app.id, app]));
    return CLIENT_ORDER.map((id) => byId.get(id)).filter(
      (app): app is AppSnapshot => Boolean(app),
    );
  }, [clientApps]);

  const mountedClientCount = useMemo(
    () =>
      orderedClients.filter((app) => app.install.installed && app.mcpEnabled)
        .length,
    [orderedClients],
  );

  const webPageEnabled = Boolean(effectiveMcp?.webPage);
  const edgeOneAuthed = Boolean(edgeOneStatus?.authenticated);
  const coreEnabledCount = CORE_MCP_CARDS.filter((c) =>
    Boolean(effectiveMcp?.[c.key]),
  ).length;
  const masterEnabled = coreEnabledCount > 0;
  const consultModel = effectiveMcp?.consultModel?.trim() || "gpt-6.2-sol";
  const consultModelOptions = useMemo(() => {
    const list: string[] = [...CONSULT_MODEL_PRESETS];
    if (consultModel && !list.includes(consultModel)) {
      list.unshift(consultModel);
    }
    return list;
  }, [consultModel]);

  const savedOutputDir = (effectiveMcp?.outputDir ?? "").trim();
  const outputDirDirty =
    effectiveMcp != null && outputDirDraft.trim() !== savedOutputDir;

  const handleToggleMaster = async (nextEnabled: boolean) => {
    if (!effectiveMcp || busy) return;
    const prev = effectiveMcp;
    const nextMcp: McpToolsConfig = {
      ...effectiveMcp,
      image: nextEnabled,
      video: nextEnabled,
      audio: nextEnabled,
      search: nextEnabled,
      consult: nextEnabled,
    };
    setSavingLocal(true);
    setLocalAhead(true);
    setLocalMcp(nextMcp);
    try {
      const saved = await api.saveSettings({ mcp: nextMcp });
      if (saved?.mcp) {
        setLocalMcp(saved.mcp);
      }
      onNotify?.(
        nextEnabled
          ? "已开启全部 5 项内置超级 MCP 核心能力"
          : "已关闭全部内置超级 MCP 核心能力",
      );
      void loadClientSyncStatus();
    } catch (err) {
      setLocalMcp(prev);
      onNotify?.(`更新总开关失败：${String(err)}`);
    } finally {
      setSavingLocal(false);
    }
  };

  const handleToggleSingleCore = async (key: McpToolKey) => {
    if (!effectiveMcp || busy) return;
    if (!localAhead && mcp) {
      setLocalMcp({ ...effectiveMcp, [key]: !effectiveMcp[key] });
      onToggleCoreTool(key);
      return;
    }
    const prev = effectiveMcp;
    const nextMcp: McpToolsConfig = {
      ...effectiveMcp,
      [key]: !effectiveMcp[key],
    };
    setSavingLocal(true);
    setLocalMcp(nextMcp);
    try {
      const saved = await api.saveSettings({ mcp: nextMcp });
      if (saved?.mcp) {
        setLocalMcp(saved.mcp);
      }
    } catch (err) {
      setLocalMcp(prev);
      onNotify?.(`更新能力开关失败：${String(err)}`);
    } finally {
      setSavingLocal(false);
    }
  };

  const handleToggleWebPageAction = async (next: boolean) => {
    if (!effectiveMcp || busy) return;
    if (!localAhead) {
      setLocalMcp({ ...effectiveMcp, webPage: next });
      await onToggleWebPage(next);
      return;
    }
    const prev = effectiveMcp;
    const nextMcp: McpToolsConfig = { ...effectiveMcp, webPage: next };
    setSavingLocal(true);
    setLocalMcp(nextMcp);
    try {
      const saved = await api.saveSettings({ mcp: nextMcp });
      if (saved?.mcp) {
        setLocalMcp(saved.mcp);
      }
      onNotify?.(
        next ? "已开启网站上线（Tako Web Page）" : "已关闭网站上线（Tako Web Page）",
      );
    } catch (err) {
      setLocalMcp(prev);
      onNotify?.(`更新网站上线开关失败：${String(err)}`);
    } finally {
      setSavingLocal(false);
    }
  };

  const handleSaveOutputDir = async (targetDir: string) => {
    if (!effectiveMcp || savingOutputDir || busy) return;
    const trimmed = targetDir.trim();
    const prev = effectiveMcp;
    const nextMcp: McpToolsConfig = {
      ...effectiveMcp,
      outputDir: trimmed,
    };
    setSavingOutputDir(true);
    setLocalAhead(true);
    setLocalMcp(nextMcp);
    setOutputDirDraft(trimmed);
    try {
      const saved = await api.saveSettings({ mcp: nextMcp });
      if (saved?.mcp) {
        setLocalMcp(saved.mcp);
        setOutputDirDraft(saved.mcp.outputDir ?? trimmed);
      }
      onNotify?.(
        trimmed ? "媒体输出目录已保存" : "已恢复默认媒体输出目录（系统下载目录）",
      );
    } catch (err) {
      setLocalMcp(prev);
      setOutputDirDraft(prev.outputDir ?? "");
      onNotify?.(`保存输出目录失败：${String(err)}`);
    } finally {
      setSavingOutputDir(false);
    }
  };

  const handleSelectConsult = async (model: string) => {
    if (!effectiveMcp || busy) return;
    if (!localAhead) {
      setLocalMcp({ ...effectiveMcp, consultModel: model });
      onSelectConsultModel(model);
      return;
    }
    const prev = effectiveMcp;
    const nextMcp: McpToolsConfig = { ...effectiveMcp, consultModel: model };
    setSavingLocal(true);
    setLocalMcp(nextMcp);
    try {
      const saved = await api.saveSettings({ mcp: nextMcp });
      if (saved?.mcp) {
        setLocalMcp(saved.mcp);
      }
      onNotify?.(`默认外脑参谋模型已切换为 ${model}`);
    } catch (err) {
      setLocalMcp(prev);
      onNotify?.(`更新外脑模型失败：${String(err)}`);
    } finally {
      setSavingLocal(false);
    }
  };

  return (
    <div className="tako-page-sub flex flex-col">
      {/* 1. Page Header + Master Switch */}
      <div className="flex flex-wrap items-end justify-between gap-4">
        <div className="min-w-0">
          <div className="text-[11px] font-bold tracking-[0.08em] uppercase text-[var(--accent)] mb-1">
            Tako 超级 MCP · 按需启用
          </div>
          <h1 className="text-[20px] font-semibold tracking-[-0.025em] text-[var(--text-primary)] leading-tight">
            内置超级 MCP 中心
          </h1>
          <p className="text-[12.5px] text-[var(--text-secondary)] mt-1">
            统一管理联网搜索、多模态生成、外脑会诊与网站部署授权，开启后自动挂载到 Tako 模式客户端。
          </p>
        </div>

        <div className="flex items-center gap-2.5 shrink-0">
          <div
            data-testid="mcp-master-bar"
            className="h-[34px] px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] inline-flex items-center gap-2.5"
          >
            <span className="text-[12px] font-medium text-[var(--text-primary)]">
              核心总开关
            </span>
            <span className="text-[11.5px] text-[var(--text-muted)] tabular-nums">
              {coreEnabledCount}/{CORE_MCP_CARDS.length}
            </span>
            <ToggleSwitch
              checked={masterEnabled}
              disabled={busy || !effectiveMcp}
              ariaLabel="切换内置超级 MCP 核心能力总开关"
              data-testid="mcp-master-toggle"
              onChange={(next) => void handleToggleMaster(next)}
            />
          </div>

          <button
            type="button"
            data-testid="open-mcp-demo"
            onClick={() => setDrawerOpen(true)}
            className="h-[34px] px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer"
          >
            <Sparkles className="h-3.5 w-3.5 text-[var(--accent)]" />
            <span>能力示例</span>
          </button>
        </div>
      </div>

      {/* 2. Core 5 Capability Cards */}
      <section aria-label="内置核心能力开关" className="flex flex-col gap-2">
        <div className="grid grid-cols-1 min-[640px]:grid-cols-2 min-[760px]:grid-cols-3 tako-list-stack">
          {CORE_MCP_CARDS.map(
            ({ key, mcpToolAttr, title, shortLabel, description, Icon }) => {
              const enabled = Boolean(effectiveMcp?.[key]);
              return (
                <article
                  key={key}
                  data-mcp-tool={mcpToolAttr}
                  data-testid={`mcp-card-${key}`}
                  className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] tako-panel-pad min-h-[124px] flex flex-col transition"
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2 min-w-0">
                      <span
                        className={`h-8 w-8 rounded-[9px] inline-flex items-center justify-center shrink-0 ${
                          enabled
                            ? "bg-[var(--accent-soft)] text-[var(--accent)]"
                            : "bg-[var(--bg-subtle)] text-[var(--text-secondary)]"
                        }`}
                      >
                        <Icon className="h-[17px] w-[17px]" strokeWidth={1.75} />
                      </span>
                      <div className="min-w-0">
                        <h3 className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                          {title}
                        </h3>
                      </div>
                    </div>

                    <ToggleSwitch
                      checked={enabled}
                      disabled={busy || !effectiveMcp}
                      ariaLabel={`切换${title}开关`}
                      data-testid={`toggle-mcp-${key}`}
                      onChange={() => void handleToggleSingleCore(key)}
                    />
                  </div>

                  <p className="text-[11.5px] text-[var(--text-muted)] mt-2.5 leading-relaxed">
                    {description}
                  </p>

                  <div className="mt-auto pt-3 flex items-center justify-between gap-2">
                    <StatusPill tone={enabled ? "ok" : "neutral"}>
                      {enabled ? `${shortLabel} · 已开启` : "已关闭"}
                    </StatusPill>

                    {key === "consult" && (
                      <select
                        aria-label="外脑默认模型"
                        data-testid="mcp-consult-model-select"
                        disabled={busy || !effectiveMcp}
                        value={consultModel}
                        onChange={(e) => void handleSelectConsult(e.target.value)}
                        className="h-6 max-w-[148px] px-1.5 rounded-[6px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[11px] font-mono text-[var(--text-secondary)] focus:outline-none focus:border-[var(--accent)] cursor-pointer disabled:opacity-50"
                      >
                        {consultModelOptions.map((m) => (
                          <option key={m} value={m}>
                            {m}
                          </option>
                        ))}
                      </select>
                    )}
                  </div>
                </article>
              );
            },
          )}
        </div>
      </section>

      {/* 3. Website Deployment Authorization (Tako Web Page / EdgeOne) */}
      <article
        data-mcp-tool="tako_deploy_website"
        data-testid="mcp-webpage-bridge"
        className="tako-card-surface border border-[var(--accent-border)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-wrap items-center justify-between gap-3"
        style={{ background: "var(--webpage-grad)" }}
      >
        <div className="flex items-center gap-3 min-w-0 flex-1">
          <span className="h-8 w-8 rounded-[9px] bg-[var(--accent)] text-white inline-flex items-center justify-center shrink-0">
            <Globe2 className="h-4 w-4" strokeWidth={1.8} />
          </span>
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2 flex-wrap">
              <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                网站部署授权 · Tako Web Page
              </h2>
              {edgeOneAuthed ? (
                <StatusPill tone="ok">
                  已登录
                  {Array.isArray(edgeOneSites) && edgeOneSites.length > 0
                    ? ` · ${edgeOneSites.length} 个站点`
                    : ""}
                </StatusPill>
              ) : (
                <StatusPill tone="warn">待登录</StatusPill>
              )}
            </div>
            <p className="text-[11.5px] text-[var(--text-secondary)] truncate mt-0.5">
              允许 AI 客户端通过 MCP 一键发布站点到 EdgeOne，站点详情与域名在 Tako Web Page 页面集中管理。
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2.5 shrink-0">
          <ToggleSwitch
            checked={webPageEnabled}
            disabled={busy || !effectiveMcp}
            ariaLabel="开启网站上线 · Tako Web Page"
            data-testid="mcp-toggle-webpage"
            onChange={(next) => void handleToggleWebPageAction(next)}
          />
          <button
            type="button"
            data-testid="mcp-goto-webpage"
            onClick={onOpenWebPage}
            className="h-[30px] px-3 rounded-[8px] border border-[var(--accent-border)] bg-[var(--bg-card)] hover:bg-[var(--accent-soft)] text-[12px] font-semibold text-[var(--accent)] inline-flex items-center gap-1 transition cursor-pointer"
          >
            <span>{edgeOneAuthed ? "管理网站" : "前往登录"}</span>
            <ArrowRight className="h-3.5 w-3.5" />
          </button>
        </div>
      </article>

      {/* 4. Client Sync Mount Status + Media Output Directory */}
      <div className="grid grid-cols-1 min-[760px]:grid-cols-2 tako-list-stack">
        {/* Client Sync Status Card */}
        <section
          data-testid="mcp-client-sync-card"
          className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] tako-panel-pad flex flex-col gap-3"
        >
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 min-w-0">
              <Layers className="h-4 w-4 text-[var(--accent)] shrink-0" />
              <div className="min-w-0">
                <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                  各客户端同步挂载状态
                </h2>
                <p className="text-[11px] text-[var(--text-muted)]">
                  已挂载 {mountedClientCount} / {orderedClients.length || CLIENT_ORDER.length} 个客户端
                  {gatewayHealthy === true
                    ? " · 本地网关在线"
                    : gatewayHealthy === false
                      ? " · 本地网关未就绪"
                      : ""}
                </p>
              </div>
            </div>

            <button
              type="button"
              data-testid="mcp-client-sync-refresh"
              disabled={loadingClients}
              onClick={() => void loadClientSyncStatus()}
              className="h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-canvas)] hover:bg-[var(--bg-subtle)] text-[11.5px] text-[var(--text-secondary)] inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-50 shrink-0"
            >
              <RefreshCw
                className={`h-3 w-3 ${loadingClients ? "animate-spin" : ""}`}
              />
              <span>刷新</span>
            </button>
          </div>

          <div className="flex flex-col divide-y divide-[var(--border)]/70">
            {orderedClients.length === 0 ? (
              <div className="py-3 text-[11.5px] text-[var(--text-muted)]">
                正在读取客户端挂载状态...
              </div>
            ) : (
              orderedClients.map((app) => {
                const installed = app.install.installed;
                const synced = installed && app.mcpEnabled;
                return (
                  <div
                    key={app.id}
                    data-testid={`mcp-client-sync-${app.id}`}
                    className="py-2 first:pt-0 last:pb-0 flex items-center justify-between gap-2"
                  >
                    <div className="min-w-0 flex items-center gap-2">
                      <CheckCircle2
                        className={`h-3.5 w-3.5 shrink-0 ${
                          synced
                            ? "text-[var(--success)]"
                            : "text-[var(--border-strong)]"
                        }`}
                      />
                      <span className="text-[12.5px] font-medium text-[var(--text-primary)] truncate">
                        {APP_DISPLAY_NAMES[app.id] ?? app.name}
                      </span>
                      <span className="text-[11px] text-[var(--text-muted)] shrink-0">
                        {installed ? clientModeLabel(app) : "未安装"}
                      </span>
                    </div>

                    <StatusPill
                      tone={synced ? "ok" : installed ? "neutral" : "warn"}
                    >
                      {synced
                        ? "已同步挂载"
                        : installed
                          ? "未挂载"
                          : "未安装"}
                    </StatusPill>
                  </div>
                );
              })
            )}
          </div>
        </section>

        {/* Media Output Directory Card */}
        <section
          data-testid="mcp-output-dir-card"
          className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] tako-panel-pad flex flex-col gap-3"
        >
          <div className="flex items-center gap-2">
            <FolderOpen className="h-4 w-4 text-[var(--accent)] shrink-0" />
            <div className="min-w-0">
              <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                媒体文件输出目录
              </h2>
              <p className="text-[11px] text-[var(--text-muted)]">
                生图、视频与配音成片的默认本地落盘位置（留空则使用系统下载目录）。
              </p>
            </div>
          </div>

          <div className="flex flex-col gap-2">
            <label
              htmlFor="mcp-output-dir-input"
              className="text-[11.5px] font-medium text-[var(--text-secondary)]"
            >
              本地保存路径
            </label>
            <input
              id="mcp-output-dir-input"
              type="text"
              data-testid="mcp-output-dir-input"
              value={outputDirDraft}
              placeholder="~/Downloads/Tako"
              onChange={(e) => setOutputDirDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && outputDirDirty) {
                  void handleSaveOutputDir(outputDirDraft);
                }
              }}
              className="w-full h-8.5 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none focus:border-[var(--accent)]"
            />
            <div className="flex items-center justify-between gap-2 pt-0.5">
              <span className="text-[11px] text-[var(--text-muted)] truncate">
                当前生效：{savedOutputDir || "系统默认下载目录"}
              </span>
              <div className="flex items-center gap-1.5 shrink-0">
                {savedOutputDir && (
                  <button
                    type="button"
                    data-testid="mcp-output-dir-reset"
                    disabled={savingOutputDir || busy || !effectiveMcp}
                    onClick={() => void handleSaveOutputDir("")}
                    className="h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-canvas)] hover:bg-[var(--bg-subtle)] text-[11.5px] text-[var(--text-secondary)] inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-45"
                  >
                    <RotateCcw className="h-3 w-3" />
                    <span>恢复默认</span>
                  </button>
                )}
                <button
                  type="button"
                  data-testid="mcp-output-dir-save"
                  disabled={!outputDirDirty || savingOutputDir || busy || !effectiveMcp}
                  onClick={() => void handleSaveOutputDir(outputDirDraft)}
                  className="h-7 px-3 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium transition cursor-pointer disabled:opacity-45"
                >
                  {savingOutputDir ? "保存中..." : "保存目录"}
                </button>
              </div>
            </div>
          </div>

          <div className="mt-auto rounded-[9px] border border-[var(--border)] bg-[var(--bg-canvas)] px-3 py-2 text-[11px] text-[var(--text-secondary)] leading-relaxed">
            所有已挂载的客户端共享同一输出目录，生成的图片、视频与配音文件会自动按时间命名落盘并返回绝对路径。
          </div>
        </section>
      </div>

      {/* Slim On-Demand Drawer for McpInlineTheater */}
      {drawerOpen && (
        <div
          className="fixed inset-0 z-50 modal-backdrop flex justify-end"
          onClick={() => setDrawerOpen(false)}
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="drawer-enter w-[min(520px,92vw)] h-full bg-[var(--bg-canvas)] border-l border-[var(--border)] shadow-[var(--shadow-modal)] flex flex-col overflow-hidden"
          >
            <div className="h-[46px] shrink-0 px-4 border-b border-[var(--border)] bg-[var(--bg-card)] flex items-center justify-between gap-2">
              <div className="flex items-center gap-2 min-w-0">
                <Sparkles className="h-4 w-4 text-[var(--accent)] shrink-0" />
                <span className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                  MCP 能力示例与试跑
                </span>
              </div>
              <button
                type="button"
                aria-label="关闭能力体验抽屉"
                onClick={() => setDrawerOpen(false)}
                className="h-7 w-7 rounded-[7px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center justify-center cursor-pointer"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="flex-1 overflow-y-auto subtle-scroll p-4">
              <McpInlineTheater
                open={drawerOpen}
                activeTab={drawerTab}
                mcp={effectiveMcp}
                savingMcp={busy}
                loggedIn={loggedIn}
                loggingIn={loggingIn}
                onSelectTab={(tab) => setDrawerTab(tab)}
                onToggleMcp={(key) => void handleToggleSingleCore(key)}
                onSelectConsultModel={(model) => void handleSelectConsult(model)}
                onRequestLogin={onRequestLogin}
              />
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
