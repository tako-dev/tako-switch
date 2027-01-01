import {
  ArrowUpCircle,
  ArrowUpDown,
  FileText,
  LayoutGrid,
  RotateCcw,
} from "lucide-react";
import type {
  AppId,
  CliToolsSnapshot,
  HomeEntryView,
} from "../../lib/api";
import { IDE_PLUGIN_ORDER, type NavRoute } from "../UiPrimitives";
import { HOME_VIEW_OPTIONS, type SelfUpdateSummary } from "./launcherUtils";

interface LauncherHeaderToolbarProps {
  selfUpdateSummary: SelfUpdateSummary;
  homeEntryView: HomeEntryView;
  desktopCount: number;
  hiddenCount?: number;
  appendedByokCount?: number;
  installedCliCount: number;
  cliSnapshot: CliToolsSnapshot | null;
  idePluginCount: number;
  editingOrder: boolean;
  hasCustomOrder: boolean;
  onSetView: (view: HomeEntryView) => void;
  onNavigate?: (route: NavRoute) => void;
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
  hiddenCount = 0,
  appendedByokCount = 0,
  installedCliCount,
  cliSnapshot,
  idePluginCount,
  editingOrder,
  hasCustomOrder,
  onSetView,
  onNavigate,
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
        <div className="rounded-[12px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/70 px-3.5 py-2 flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex items-center gap-2 min-w-0">
            <ArrowUpCircle className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
            <div className="text-[12px] font-medium text-[var(--text-primary)] truncate">
              {selfUpdateSummary.status === "downloading"
                ? `正在下载新版本 v${selfUpdateSummary.version ?? ""}（${Math.round(selfUpdateSummary.percent ?? 0)}%）`
                : selfUpdateSummary.status === "installing"
                  ? "正在安装新版本，完成后将自动重启..."
                  : `发现新版本 v${selfUpdateSummary.version ?? ""}`}
            </div>
          </div>
          {selfUpdateSummary.status === "available" && (
            <div className="flex items-center gap-1.5 shrink-0">
              <button
                type="button"
                onClick={onOpenChangelog}
                className="h-6 px-2 rounded-[6px] text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer"
              >
                <FileText className="h-3 w-3" />
                <span>日志</span>
              </button>
              <button
                type="button"
                onClick={onInstallSelfUpdate}
                className="h-6 px-2.5 rounded-[6px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11px] font-semibold cursor-pointer"
              >
                立即更新
              </button>
            </div>
          )}
        </div>
      )}

      {/* Single Unified Sub-Filter Bar (flush 0px with card borders & uniform 30px height!) */}
      <div className="tako-pro-only flex flex-wrap items-center justify-between gap-2 min-w-0">
        <div
          data-testid="home-entry-view-switcher"
          role="tablist"
          aria-label="客户端类型筛选"
          className="tako-tab-seg"
        >
          {HOME_VIEW_OPTIONS.map((opt) => {
            const active = homeEntryView === opt.id;
            const badgeText =
              opt.id === "desktop"
                ? `${desktopCount}`
                : opt.id === "cli"
                  ? `${cliSnapshot ? installedCliCount || cliSnapshot.tools.length : 6}`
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
                <span className="tako-tab-cnt">{badgeText}</span>
              </button>
            );
          })}
        </div>

        <div className="flex items-center flex-wrap gap-1.5 shrink-0">
          {homeEntryView === "desktop" && appendedByokCount > 0 && (
            <button
              type="button"
              onClick={() => onNavigate?.("plans")}
              className="hidden min-[820px]:inline-flex items-center h-[30px] px-2 text-[11.5px] text-[var(--text-muted)] hover:text-[var(--accent)] transition cursor-pointer"
            >
              已合并 {appendedByokCount} 个自带模型
            </button>
          )}

          {homeEntryView === "desktop" && hiddenCount > 0 && (
            <button
              type="button"
              data-testid="overview-manage-hidden-apps"
              onClick={() => onNavigate?.("general")}
              className="inline-flex items-center h-[30px] px-2 text-[11.5px] text-[var(--text-muted)] hover:text-[var(--text-primary)] transition cursor-pointer"
            >
              已隐藏 {hiddenCount} 项 ›
            </button>
          )}

          <button
            type="button"
            data-testid="open-model-square-btn"
            onClick={() => onOpenModelSquare()}
            title="浏览全量模型单价、折扣倍率与吞吐速度"
            className="h-[30px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer shrink-0 shadow-[var(--shadow-card)]"
          >
            <LayoutGrid className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
            <span>模型广场</span>
          </button>

          {homeEntryView !== "cli" && editingOrder && hasCustomOrder && (
            <button
              type="button"
              data-testid="home-order-reset-btn"
              onClick={onResetAllOrder}
              className="h-[30px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] inline-flex items-center gap-1 transition cursor-pointer shrink-0 shadow-[var(--shadow-card)]"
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
              title="拖拽调整工具顺序"
              className={`h-[30px] px-2.5 rounded-[8px] border text-[12px] font-medium inline-flex items-center gap-1 transition cursor-pointer shrink-0 shadow-[var(--shadow-card)] ${
                editingOrder
                  ? "bg-[var(--accent)] border-[var(--accent)] text-white"
                  : "border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
            >
              <ArrowUpDown className="h-3 w-3 shrink-0" />
              <span>{editingOrder ? "完成" : "排序"}</span>
            </button>
          )}
        </div>
      </div>
    </>
  );
}
