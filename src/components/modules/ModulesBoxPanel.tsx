import { useCallback, useEffect, useState } from "react";
import { AlertTriangle, ChevronRight, Globe, LayoutGrid, Sparkles } from "lucide-react";
import type { ExtensionsSummary } from "../../lib/api";
import {
  planLedgerApi,
  type KernelHotSwapStatus,
  type PackId,
  type PackStatusSnapshot,
} from "../../lib/planLedgerApi";
import { useHostSdk } from "../../sdk/hostSdk";
import { DynamicPackIconTile } from "../plans/PlanAndClientIcons";
import { ToggleSwitch, type ExtensionTab } from "../UiPrimitives";

export interface ModulesBoxPanelProps {
  extensionsSummary?: ExtensionsSummary | null;
  mcpEnabledCount?: number;
  mcpTotalCount?: number;
  chineseFullyActive?: boolean;
  togglingChineseUi?: boolean;
  onToggleMainChineseUi?: () => void;
  onOpenMcpDetail?: () => void;
  onOpenExtensions?: (tab?: ExtensionTab) => void;
  onOpenPackSurface?: (surface: string, packId: PackId) => void;
  onOpenDoctorDrawer?: (tab?: "import-doc" | "client-doctor") => void;
  onNotify?: (msg: string) => void;
}

const HUMAN_PACK_COPY: Record<
  PackId,
  { title: string; subtitle: string; actionLabel: string }
> = {
  "cloud-seats": {
    title: "云端包月坐席",
    subtitle: "包月畅用 Claude 与 Gemini 专属席位，日常编码不扣按量钱包",
    actionLabel: "管理席位",
  },
  "tako-cli": {
    title: "命令行工具管理",
    subtitle: "一键安装、更新并启动 Claude Code、Codex CLI、AGY CLI",
    actionLabel: "管理",
  },
  "client-harness": {
    title: "客户端汉化与 IDE 插件",
    subtitle: "Claude / Antigravity 简体中文界面，以及 VS Code / Cursor 插件配置",
    actionLabel: "设置",
  },
  "doctor-harness": {
    title: "智能排障助手",
    subtitle: "软件连不上、报错或想配第三方密钥时，直接打字对话就能自动修好",
    actionLabel: "打开对话",
  },
  "web-deploy": {
    title: "网站托管 · Web Page",
    subtitle: "把本地做好的网页或原型一键发布成别人能打开的在线网址",
    actionLabel: "打开",
  },
  "remote-and-hub": {
    title: "手机远程协同",
    subtitle: "出门在外用手机实时查看并审批电脑上的 AI 编码任务",
    actionLabel: "设置",
  },
};

function resolveSurfaceForPack(packId: PackId): string {
  switch (packId) {
    case "cloud-seats":
      return "cloud-seats";
    case "web-deploy":
      return "webpage";
    case "remote-and-hub":
      return "remote";
    case "client-harness":
      return "ide-plugins";
    case "tako-cli":
      return "overview";
    case "doctor-harness":
      return "doctor";
  }
}

export function ModulesBoxPanel({
  extensionsSummary = null,
  mcpEnabledCount = 5,
  mcpTotalCount = 5,
  chineseFullyActive = true,
  togglingChineseUi = false,
  onToggleMainChineseUi,
  onOpenMcpDetail,
  onOpenExtensions,
  onOpenPackSurface,
  onOpenDoctorDrawer,
  onNotify,
}: ModulesBoxPanelProps) {
  const hostSdk = useHostSdk();
  const notify = onNotify ?? hostSdk.notify;

  const [kernel, setKernel] = useState<KernelHotSwapStatus | null>(null);
  const [packs, setPacks] = useState<PackStatusSnapshot[]>([]);
  const [busyPackId, setBusyPackId] = useState<PackId | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadAll = useCallback(async () => {
    setError(null);
    try {
      const [kernelRes, packsRes] = await Promise.all([
        planLedgerApi.getKernelHotswapStatus(),
        planLedgerApi.listDynamicPacks(),
      ]);
      setKernel(kernelRes);
      setPacks(packsRes);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  const openPackFeature = (packId: PackId) => {
    if (packId === "doctor-harness") {
      if (onOpenDoctorDrawer) onOpenDoctorDrawer("client-doctor");
      else hostSdk.openDoctorDrawer("client-doctor");
      return;
    }
    const surface = resolveSurfaceForPack(packId);
    if (onOpenPackSurface) onOpenPackSurface(surface, packId);
    else hostSdk.navigateToRoute(surface);
  };

  const handleTogglePack = async (pack: PackStatusSnapshot, nextEnabled: boolean) => {
    const copy = HUMAN_PACK_COPY[pack.id];
    setBusyPackId(pack.id);
    try {
      if (nextEnabled) {
        await planLedgerApi.enableDynamicPack(pack.id);
        notify(`已开启：${copy?.title ?? pack.title}`);
      } else {
        await planLedgerApi.uninstallDynamicPack(pack.id);
        notify(`已关闭并释放资源：${copy?.title ?? pack.title}`);
      }
      await loadAll();
    } catch (err) {
      notify(`操作失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setBusyPackId(null);
    }
  };

  const handleOpenOrEnable = async (pack: PackStatusSnapshot) => {
    const copy = HUMAN_PACK_COPY[pack.id];
    if (!pack.enabled) {
      setBusyPackId(pack.id);
      try {
        await planLedgerApi.enableDynamicPack(pack.id);
        notify(`已开启：${copy?.title ?? pack.title}`);
        await loadAll();
      } catch (err) {
        notify(`开启失败：${err instanceof Error ? err.message : String(err)}`);
        setBusyPackId(null);
        return;
      } finally {
        setBusyPackId(null);
      }
    }
    openPackFeature(pack.id);
  };

  const enabledCount = packs.filter((p) => p.enabled).length;
  const extMcpCount = extensionsSummary?.mcpCount ?? 0;
  const extSkillsCount = extensionsSummary?.skillsCount ?? 0;
  const extSkillsUpdatable = extensionsSummary?.skillsUpdatableCount ?? 0;
  const extPluginsCount = extensionsSummary?.pluginsCount ?? 0;
  const extPromptsCount = extensionsSummary?.promptsCount ?? 0;
  const extTotalCount = extMcpCount + extSkillsCount + extPluginsCount + extPromptsCount;

  return (
    <div
      data-testid="modules-box-panel"
      className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] py-[var(--density-page-py)] flex flex-col gap-[var(--density-section-gap)] overflow-x-hidden min-w-0"
    >
      {error && (
        <div className="rounded-[10px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3.5 py-2 text-[12px] text-[var(--danger)]">
          加载扩展列表失败：{error}
        </div>
      )}

      {/* Top Quick Capabilities Strip (True 50/50 split & aligned 36px icon column matching list below!) */}
      <div className="grid grid-cols-1 min-[720px]:grid-cols-2 gap-3 min-w-0">
        {/* Card A: Tako Super MCP + 3-App Chinese Localization */}
        <article className="rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-4 py-3 flex items-center justify-between gap-3 min-w-0">
          <div className="flex items-center gap-3.5 min-w-0">
            <span className="h-9 w-9 rounded-[9px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
              <Sparkles className="h-4 w-4" />
            </span>
            <div className="min-w-0">
              <div className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                Tako 超级 MCP（{mcpEnabledCount}/{mcpTotalCount} 已开启）
              </div>
              <div className="text-[12px] text-[var(--text-muted)] truncate mt-0.5">
                生图 · 视频 · 语音 · 搜索 · 多模型会诊
              </div>
            </div>
          </div>

          <div className="flex items-center gap-2 shrink-0">
            {onToggleMainChineseUi && (
              <button
                type="button"
                data-testid="main-chinese-ui-toggle"
                disabled={togglingChineseUi}
                onClick={onToggleMainChineseUi}
                title="一键同步三端简体中文界面"
                className={`h-[28px] px-2.5 rounded-[7.5px] border text-[11.5px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-60 ${
                  chineseFullyActive
                    ? "border-[var(--accent-border)] bg-[var(--accent-soft)] text-[var(--accent)]"
                    : "border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
              >
                <Globe className="h-3 w-3" />
                <span>{togglingChineseUi ? "同步中" : chineseFullyActive ? "三端汉化已开" : "一键汉化"}</span>
              </button>
            )}

            <button
              type="button"
              data-testid="open-mcp-center"
              onClick={() => {
                if (onOpenMcpDetail) onOpenMcpDetail();
                else hostSdk.navigateToRoute("mcp");
              }}
              className="h-[28px] px-2.5 rounded-[7.5px] border border-[var(--border)] bg-[var(--bg-subtle)]/70 hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-0.5 cursor-pointer"
            >
              <span>配置</span>
              <ChevronRight className="h-3.5 w-3.5" />
            </button>
          </div>
        </article>

        {/* Card B: Universal Extensions Hub (preserves 4-category quick entries cleanly inside 扩展) */}
        <article
          data-testid="ext-hub-home-section"
          className="rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-4 py-3 flex items-center justify-between gap-3 min-w-0"
        >
          <div className="flex items-center gap-3.5 min-w-0 flex-1">
            <span className="h-9 w-9 rounded-[9px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
              <LayoutGrid className="h-4 w-4" />
            </span>
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2">
                <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                  通用扩展中心
                </h2>
                <span className="text-[11px] text-[var(--text-muted)] tabular-nums shrink-0">
                  共 {extTotalCount} 项扩展
                </span>
              </div>
              <div className="grid grid-cols-2 min-[760px]:flex min-[760px]:items-center gap-x-2.5 gap-y-0.5 mt-0.5 text-[11.5px] text-[var(--text-secondary)] tabular-nums">
                {(
                  [
                    { id: "mcp", label: "MCP", count: extMcpCount, updatable: 0 },
                    { id: "skills", label: "Skills", count: extSkillsCount, updatable: extSkillsUpdatable },
                    { id: "plugins", label: "插件", count: extPluginsCount, updatable: 0 },
                    { id: "prompts", label: "预设", count: extPromptsCount, updatable: 0 },
                  ] as const
                ).map((item) => (
                  <button
                    key={item.id}
                    type="button"
                    data-testid={`open-ext-hub-${item.id}`}
                    onClick={() => {
                      if (onOpenExtensions) onOpenExtensions(item.id);
                      else hostSdk.navigateToRoute("extensions");
                    }}
                    className="inline-flex items-center gap-1 hover:text-[var(--accent)] transition cursor-pointer whitespace-nowrap"
                  >
                    <span>
                      {item.label} {item.count}
                    </span>
                    {item.updatable > 0 && (
                      <span className="h-1.5 w-1.5 rounded-full bg-[var(--success)] shrink-0" />
                    )}
                  </button>
                ))}
              </div>
            </div>
          </div>

          <button
            type="button"
            data-testid="open-ext-hub"
            onClick={() => {
              if (onOpenExtensions) onOpenExtensions();
              else hostSdk.navigateToRoute("extensions");
            }}
            className="h-[28px] px-2.5 rounded-[7.5px] border border-[var(--border)] bg-[var(--bg-subtle)]/70 hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-0.5 shrink-0 cursor-pointer"
          >
            <span>打开扩展中心</span>
            <ChevronRight className="h-3.5 w-3.5" />
          </button>
        </article>
      </div>

      {/* Raycast / macOS System Settings Single-Card Sliding Switch List */}
      <section className="rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] divide-y divide-[var(--border)] overflow-hidden min-w-0">
        {packs.map((pack) => {
          const isBusy = busyPackId === pack.id;
          const isActive = pack.enabled;
          const copy = HUMAN_PACK_COPY[pack.id];

          return (
            <div
              key={pack.id}
              data-testid={`pack-card-${pack.id}`}
              className="px-4 py-3 flex items-center justify-between gap-4 hover:bg-[var(--bg-subtle)]/40 transition-colors min-w-0"
            >
              <div
                className={`flex items-center gap-3.5 min-w-0 ${
                  !isActive ? "opacity-75" : ""
                }`}
              >
                <DynamicPackIconTile packId={pack.id} />
                <div className="min-w-0">
                  <div
                    className={`text-[13.5px] font-semibold truncate ${
                      isActive
                        ? "text-[var(--text-primary)]"
                        : "text-[var(--text-secondary)]"
                    }`}
                  >
                    {copy?.title ?? pack.title}
                  </div>
                  <div className="text-[12px] text-[var(--text-muted)] truncate mt-0.5">
                    {copy?.subtitle ?? pack.subtitle}
                  </div>
                  {pack.circuitBrokenReason && (
                    <div className="mt-1 inline-flex items-center gap-1 text-[11px] text-[var(--warning)]">
                      <AlertTriangle className="h-3 w-3 shrink-0" />
                      <span>因版本更新已自动暂停保护：{pack.circuitBrokenReason}</span>
                    </div>
                  )}
                </div>
              </div>

              <div className="flex items-center gap-3 shrink-0">
                <div className="w-[82px] flex items-center justify-end">
                  {isActive ? (
                    <button
                      type="button"
                      data-testid={`pack-open-or-enable-${pack.id}`}
                      disabled={isBusy}
                      onClick={() => void handleOpenOrEnable(pack)}
                      className="h-[28px] px-2.5 rounded-[7.5px] border border-[var(--border)] bg-[var(--bg-subtle)]/70 hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-0.5 transition cursor-pointer disabled:opacity-50 whitespace-nowrap"
                    >
                      <span>{copy?.actionLabel ?? "打开"}</span>
                      <ChevronRight className="h-3.5 w-3.5" />
                    </button>
                  ) : (
                    <button
                      type="button"
                      data-testid={`pack-open-or-enable-${pack.id}`}
                      disabled={isBusy}
                      onClick={() => void handleOpenOrEnable(pack)}
                      className="h-[28px] px-2 rounded-[7.5px] text-[11.5px] text-[var(--text-muted)] hover:text-[var(--text-primary)] inline-flex items-center cursor-pointer disabled:opacity-50 whitespace-nowrap"
                    >
                      未启用
                    </button>
                  )}
                </div>

                <ToggleSwitch
                  checked={isActive}
                  disabled={isBusy}
                  ariaLabel={`开启或关闭 ${copy?.title ?? pack.title}`}
                  testId={`pack-toggle-${pack.id}`}
                  onChange={(next) => void handleTogglePack(pack, next)}
                />
              </div>
            </div>
          );
        })}
      </section>

      {/* Calm Single-Line Footer */}
      <footer
        data-testid="kernel-hotswap-strip"
        className="px-1 flex flex-wrap items-center justify-between gap-2 text-[12px] text-[var(--text-muted)]"
      >
        <span>
          关闭用不到的扩展会自动释放后台内存 · 当前版本 v{kernel?.activeVersion ?? "2.4.38"}
          （后台自动无感更新已开启）
        </span>
        <span className="tabular-nums">
          已开启 {enabledCount} / {packs.length || 6}
        </span>
      </footer>
    </div>
  );
}
