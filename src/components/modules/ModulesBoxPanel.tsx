import { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  ArrowRight,
  Blocks,
  CheckCircle2,
  RefreshCw,
  Trash2,
} from "lucide-react";
import {
  planLedgerApi,
  type KernelHotSwapStatus,
  type PackId,
  type PackStatusSnapshot,
} from "../../lib/planLedgerApi";
import { useHostSdk } from "../../sdk/hostSdk";
import {
  DynamicPackIconTile,
  PackEcosystemBadges,
} from "../plans/PlanAndClientIcons";

export interface ModulesBoxPanelProps {
  onOpenPackSurface?: (surface: string, packId: PackId) => void;
  onOpenDoctorDrawer?: (tab?: "import-doc" | "client-doctor") => void;
  onNotify?: (msg: string) => void;
}

const HUMAN_PACK_COPY: Record<PackId, { title: string; subtitle: string; actionLabel: string }> = {
  "cloud-seats": {
    title: "云端包月坐席",
    subtitle: "开通后包月畅用 Claude 与 Gemini 专属席位，不用按次扣钱包余额。",
    actionLabel: "打开坐席面板",
  },
  "tako-cli": {
    title: "命令行工具管理",
    subtitle: "一键安装和启动 Claude Code、Codex CLI 等终端编程工具。",
    actionLabel: "前往管理",
  },
  "client-harness": {
    title: "软件汉化与编辑器插件",
    subtitle: "把 Claude、Antigravity 界面变成中文，或给 VS Code、Cursor 安装插件。",
    actionLabel: "前往设置",
  },
  "doctor-harness": {
    title: "智能排障与配号助手",
    subtitle: "软件连不上、报错，或者想配自己的第三方 Key，直接跟它说话就能自动搞定。",
    actionLabel: "打开智能助手",
  },
  "web-deploy": {
    title: "一键发网站",
    subtitle: "把本地做好的网页一键发布成别人能直接打开的在线网址。",
    actionLabel: "打开网站发布",
  },
  "remote-and-hub": {
    title: "手机远程与技能扩展",
    subtitle: "用手机随时查看电脑上的 AI 任务，或给 AI 安装联网、画图等新技能。",
    actionLabel: "打开扩展中心",
  },
};

function formatDiskBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${Math.round(bytes)} B`;
}

function resolveSurfaceForPack(packId: PackId): string {
  switch (packId) {
    case "cloud-seats":
      return "cloud-seats";
    case "web-deploy":
      return "webpage";
    case "remote-and-hub":
      return "extensions";
    case "client-harness":
      return "ide-plugins";
    case "tako-cli":
      return "overview";
    case "doctor-harness":
      return "doctor";
  }
}

export function ModulesBoxPanel({
  onOpenPackSurface,
  onOpenDoctorDrawer,
  onNotify,
}: ModulesBoxPanelProps) {
  const hostSdk = useHostSdk();
  const notify = onNotify ?? hostSdk.notify;

  const [kernel, setKernel] = useState<KernelHotSwapStatus | null>(null);
  const [packs, setPacks] = useState<PackStatusSnapshot[]>([]);
  const [loading, setLoading] = useState<boolean>(false);
  const [busyPackId, setBusyPackId] = useState<PackId | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadAll = useCallback(async () => {
    setLoading(true);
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
    } finally {
      setLoading(false);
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

  const handleUninstall = async (pack: PackStatusSnapshot) => {
    const copy = HUMAN_PACK_COPY[pack.id];
    setBusyPackId(pack.id);
    try {
      await planLedgerApi.uninstallDynamicPack(pack.id);
      notify(`已卸载：${copy?.title ?? pack.title}`);
      await loadAll();
    } catch (err) {
      notify(`卸载失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setBusyPackId(null);
    }
  };

  return (
    <div
      data-testid="modules-box-panel"
      className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] py-[var(--density-subpage-py)] flex flex-col gap-3 overflow-x-hidden min-w-0"
    >
      {error && (
        <div className="rounded-[8px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3 py-2 text-[12px] text-[var(--danger)]">
          加载失败：{error}
        </div>
      )}

      <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-3.5 flex flex-col gap-3 min-w-0">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2.5">
            <span className="h-7 w-7 rounded-[8px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
              <Blocks className="h-3.5 w-3.5" />
            </span>
            <div>
              <h1 className="text-[14.5px] font-semibold text-[var(--text-primary)]">
                扩展功能
              </h1>
              <p className="text-[11.5px] text-[var(--text-muted)]">
                需要哪个开哪个；平时用不到的功能可以随时卸载，不占电脑空间和内存
              </p>
            </div>
          </div>

          <button
            type="button"
            disabled={loading}
            onClick={() => void loadAll()}
            className="tako-btn-press h-[28px] px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] text-[var(--text-secondary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
          >
            <RefreshCw className={`h-3 w-3 ${loading ? "animate-spin" : ""}`} />
            <span>刷新</span>
          </button>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-2 gap-3 min-w-0">
          {packs.map((pack) => {
            const isBusy = busyPackId === pack.id;
            const isActive = pack.enabled;
            const copy = HUMAN_PACK_COPY[pack.id];

            return (
              <div
                key={pack.id}
                data-testid={`pack-card-${pack.id}`}
                className={`rounded-[12px] border p-3 flex flex-col justify-between gap-2.5 min-w-0 transition-colors ${
                  isActive
                    ? "border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)]"
                    : "border-[var(--border)] bg-[var(--bg-subtle)]"
                }`}
              >
                <div className="flex flex-col gap-2 min-w-0">
                  <div className="flex items-start justify-between gap-2">
                    <div className="flex items-center gap-2.5 min-w-0">
                      <DynamicPackIconTile packId={pack.id} />
                      <div className="flex flex-col gap-1 min-w-0">
                        <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                          {copy?.title ?? pack.title}
                        </h2>
                        <PackEcosystemBadges packId={pack.id} />
                      </div>
                    </div>
                    <span
                      className={`text-[10.5px] font-semibold px-2 py-0.5 rounded-full border shrink-0 ${
                        isActive
                          ? "border-[var(--success-border)] bg-[var(--success-soft)] text-[var(--success)]"
                          : "border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-muted)]"
                      }`}
                    >
                      {isActive ? "已开启" : "未安装"}
                    </span>
                  </div>

                  <p className="text-[12px] text-[var(--text-secondary)] leading-relaxed">
                    {copy?.subtitle ?? pack.subtitle}
                  </p>

                  {pack.circuitBrokenReason && (
                    <div className="rounded-[8px] border border-[var(--warning-border)] bg-[var(--warning-soft)] px-2.5 py-1.5 text-[11px] text-[var(--warning)] flex items-start gap-1.5">
                      <AlertTriangle className="h-3.5 w-3.5 shrink-0 mt-0.5" />
                      <span>因版本更新已自动暂停保护：{pack.circuitBrokenReason}</span>
                    </div>
                  )}
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 pt-2 border-t border-[var(--border)]">
                  <button
                    type="button"
                    data-testid={`pack-open-or-enable-${pack.id}`}
                    disabled={isBusy}
                    onClick={() => void handleOpenOrEnable(pack)}
                    className={`tako-btn-press h-[28px] px-3 rounded-[7px] text-[11.5px] font-semibold inline-flex items-center gap-1 cursor-pointer disabled:opacity-50 ${
                      isActive
                        ? "border border-[var(--accent-border)] bg-[var(--accent-soft)] text-[var(--accent)] hover:brightness-95"
                        : "bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)]"
                    }`}
                  >
                    <span>
                      {isBusy ? "处理中..." : isActive ? (copy?.actionLabel ?? "打开") : "开启并打开"}
                    </span>
                    <ArrowRight className="h-3 w-3 shrink-0" />
                  </button>

                  <div className="flex items-center gap-2 ml-auto">
                    <span className="text-[11px] text-[var(--text-muted)] tabular-nums">
                      {pack.diskBytes > 0 ? `占用 ${formatDiskBytes(pack.diskBytes)}` : "未占空间"}
                    </span>
                    {(pack.installed || pack.enabled) && (
                      <button
                        type="button"
                        data-testid={`pack-uninstall-${pack.id}`}
                        disabled={isBusy}
                        onClick={() => void handleUninstall(pack)}
                        title="卸载并清理本地文件"
                        className="h-[26px] px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-subtle)] hover:border-[var(--danger-border)] hover:text-[var(--danger)] text-[11px] font-medium text-[var(--text-secondary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
                      >
                        <Trash2 className="h-3 w-3 shrink-0" />
                        <span>卸载</span>
                      </button>
                    )}
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      </section>

      {/* Subtle Reassuring Version Footer (zero microkernel/A-B engineering jargon) */}
      <footer
        data-testid="kernel-hotswap-strip"
        className="px-1 py-0.5 flex flex-wrap items-center justify-between gap-2 text-[11px] text-[var(--text-muted)]"
      >
        <span className="inline-flex items-center gap-1.5">
          <CheckCircle2 className="h-3.5 w-3.5 text-[var(--success)] shrink-0" />
          <span>当前版本 v{kernel?.activeVersion ?? "2.4.38"} · 后台自动无感更新已开启</span>
        </span>
        <span>卸载任意扩展功能不会影响你的主账号与聊天记录</span>
      </footer>
    </div>
  );
}
