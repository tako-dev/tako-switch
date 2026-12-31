import {
  ArrowUpCircle,
  ArrowUpDown,
  FileText,
  Globe2,
  LayoutGrid,
  Rocket,
  RotateCcw,
  Sparkles,
} from "lucide-react";
import type {
  AppId,
  CliToolsSnapshot,
  EdgeOneSiteRecord,
  EdgeOneStatus,
  HomeEntryView,
  McpToolsConfig,
} from "../../lib/api";
import type { McpToolKey } from "../McpInlineTheater";
import { IDE_PLUGIN_ORDER } from "../UiPrimitives";
import { HOME_VIEW_OPTIONS, type SelfUpdateSummary } from "./launcherUtils";

interface LauncherHeaderToolbarProps {
  selfUpdateSummary: SelfUpdateSummary;
  homeEntryView: HomeEntryView;
  desktopCount: number;
  installedCliCount: number;
  cliSnapshot: CliToolsSnapshot | null;
  activeIdeTakoCount: number;
  idePluginCount: number;
  editingOrder: boolean;
  hasCustomOrder: boolean;
  onSetView: (view: HomeEntryView) => void;
  onOpenModelSquare: (target?: AppId) => void;
  onResetAllOrder: () => void;
  onToggleEditingOrder: () => void;
  onInstallSelfUpdate: () => void;
  onOpenChangelog: () => void;
}

export function LauncherHeaderToolbar({
  selfUpdateSummary,
  homeEntryView,
  desktopCount,
  installedCliCount,
  cliSnapshot,
  activeIdeTakoCount,
  idePluginCount,
  editingOrder,
  hasCustomOrder,
  onSetView,
  onOpenModelSquare,
  onResetAllOrder,
  onToggleEditingOrder,
  onInstallSelfUpdate,
  onOpenChangelog,
}: LauncherHeaderToolbarProps) {
  return (
    <>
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

      {/* Workbench Toolbar (Pro-only via CSS projection) */}
      <div className="tako-pro-only flex flex-wrap items-center justify-between gap-2 px-0.5 min-w-0">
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
                ? `${desktopCount}`
                : opt.id === "cli"
                  ? cliSnapshot
                    ? `${installedCliCount}/${cliSnapshot.tools.length}`
                    : "6"
                  : activeIdeTakoCount > 0
                    ? `${activeIdeTakoCount}/${idePluginCount || IDE_PLUGIN_ORDER.length}`
                    : `${idePluginCount || IDE_PLUGIN_ORDER.length}`;
            return (
              <button
                key={opt.id}
                type="button"
                role="tab"
                aria-selected={active}
                data-testid={`home-entry-view-${opt.id}`}
                data-active={active ? "true" : "false"}
                onClick={() => onSetView(opt.id)}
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
              onClick={onResetAllOrder}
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
              onClick={onToggleEditingOrder}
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
    </>
  );
}

interface LauncherCoreCapabilityCardsProps {
  mcp: McpToolsConfig | null;
  mcpEnabledCount: number;
  mcpTotalCount: number;
  edgeOneStatus: EdgeOneStatus | null;
  edgeOneSites: EdgeOneSiteRecord[];
  onOpenMcpDetail: (tab?: McpToolKey) => void;
  onOpenWebPage: (autoDeploy?: boolean) => void;
}

export function LauncherCoreCapabilityCards({
  mcp,
  mcpEnabledCount,
  mcpTotalCount,
  edgeOneStatus,
  edgeOneSites,
  onOpenMcpDetail,
  onOpenWebPage,
}: LauncherCoreCapabilityCardsProps) {
  const safeSites = Array.isArray(edgeOneSites) ? edgeOneSites : [];
  const siteCount = safeSites.length;
  const previewCount = safeSites.filter((s) => s.environment === "preview").length;
  const wpAuthed = Boolean(edgeOneStatus?.authenticated);
  const wpStatusText = wpAuthed
    ? "EdgeOne · 已就绪"
    : edgeOneStatus?.error
      ? "EdgeOne · 需处理"
      : "EdgeOne · 待登录";

  return (
    <>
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
        className="tako-pro-only tako-card-surface border border-[var(--accent-border)] hover:border-[var(--accent)]/60 shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-2.5 min-w-0 transition-colors"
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
    </>
  );
}
