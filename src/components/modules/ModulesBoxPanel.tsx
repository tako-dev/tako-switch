import { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  Blocks,
  Cpu,
  HardDrive,
  Play,
  RefreshCw,
  ShieldCheck,
  Sparkles,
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

function formatDiskBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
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
      if (onOpenDoctorDrawer) {
        onOpenDoctorDrawer("client-doctor");
      } else {
        hostSdk.openDoctorDrawer("client-doctor");
      }
      return;
    }
    const surface = resolveSurfaceForPack(packId);
    if (onOpenPackSurface) {
      onOpenPackSurface(surface, packId);
    } else {
      hostSdk.navigateToRoute(surface);
    }
  };

  const handleOpenOrEnable = async (pack: PackStatusSnapshot) => {
    if (!pack.enabled) {
      setBusyPackId(pack.id);
      try {
        await planLedgerApi.enableDynamicPack(pack.id);
        notify(`已按需激活模块：${pack.title}`);
        await loadAll();
      } catch (err) {
        notify(`激活模块失败：${err instanceof Error ? err.message : String(err)}`);
        setBusyPackId(null);
        return;
      } finally {
        setBusyPackId(null);
      }
    }
    openPackFeature(pack.id);
  };

  const handleUninstall = async (pack: PackStatusSnapshot) => {
    setBusyPackId(pack.id);
    try {
      await planLedgerApi.uninstallDynamicPack(pack.id);
      notify("已卸载并清空模块目录");
      await loadAll();
    } catch (err) {
      notify(`卸载模块失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setBusyPackId(null);
    }
  };

  return (
    <div
      data-testid="modules-box-panel"
      className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] py-[var(--density-subpage-py)] flex flex-col gap-3.5 overflow-x-hidden min-w-0"
    >
      {/* Microkernel Health & Silent Hot-Swap Strip */}
      <section
        data-testid="kernel-hotswap-strip"
        className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-3 flex flex-wrap items-center justify-between gap-2.5 min-w-0"
      >
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          <span className="h-7 w-7 rounded-[8px] bg-[var(--accent-soft)] border border-[var(--accent-border)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
            <Cpu className="h-3.5 w-3.5" />
          </span>
          <span className="text-[13px] font-semibold text-[var(--text-primary)]">
            微内核状态
          </span>
          <span className="text-[11px] font-mono font-semibold px-2 py-0.5 rounded-full border border-[var(--accent-border)] bg-[var(--accent-soft)] text-[var(--accent)]">
            v{kernel?.activeVersion ?? "loading"}
          </span>
          <span className="inline-flex items-center gap-1 text-[10.5px] font-medium px-2 py-0.5 rounded-full border border-[var(--success-border)] bg-[var(--success-soft)] text-[var(--success)]">
            <ShieldCheck className="h-3 w-3 shrink-0" />
            <span>
              A/B 守护：{kernel?.stage ?? "idle"}
              {kernel?.lastVerifiedVersion
                ? ` · 已验证 v${kernel.lastVerifiedVersion}`
                : ""}
            </span>
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-2.5 text-[11px] text-[var(--text-muted)] shrink-0">
          <span className="inline-flex items-center gap-1">
            <Sparkles className="h-3 w-3 text-[var(--accent)]" />
            <span>闲置无感静默更新 · 10秒自检自动回滚保护</span>
          </span>
          {kernel && (
            <span className="tabular-nums font-mono">
              热换 {kernel.totalSwapCount} / 回滚 {kernel.rollbackCount}
            </span>
          )}
          <button
            type="button"
            disabled={loading}
            onClick={() => void loadAll()}
            className="tako-btn-press h-[26px] px-2 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
          >
            <RefreshCw className={`h-3 w-3 ${loading ? "animate-spin" : ""}`} />
            <span>刷新</span>
          </button>
        </div>
      </section>

      {error && (
        <div className="rounded-[8px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3 py-2 text-[12px] text-[var(--danger)]">
          模块箱状态读取失败：{error}
        </div>
      )}

      {/* Dynamic Packs Header & Grid */}
      <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-3.5 flex flex-col gap-3 min-w-0">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2.5">
            <span className="h-7 w-7 rounded-[8px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
              <Blocks className="h-3.5 w-3.5" />
            </span>
            <h1 className="text-[14px] font-semibold text-[var(--text-primary)]">
              按需能力模块箱
            </h1>
            <span className="text-[10.5px] px-2 py-0.5 rounded-full bg-[var(--bg-pill)] text-[var(--text-secondary)]">
              未启用模块零内存常驻 · 卸载即净盘
            </span>
          </div>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-2 gap-3 min-w-0">
          {packs.map((pack) => {
            const isBusy = busyPackId === pack.id;
            const isActive = pack.enabled;

            return (
              <div
                key={pack.id}
                data-testid={`pack-card-${pack.id}`}
                className="rounded-[12px] border border-[var(--border)] bg-[var(--bg-subtle)] p-3 flex flex-col justify-between gap-2.5 min-w-0"
              >
                <div className="flex flex-col gap-2 min-w-0">
                  <div className="flex items-start justify-between gap-2">
                    <div className="flex items-center gap-2.5 min-w-0">
                      <DynamicPackIconTile packId={pack.id} />
                      <div className="flex flex-col gap-1 min-w-0">
                        <h2 className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
                          {pack.title}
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
                      {isActive
                        ? `已激活 v${pack.activeVersion ?? "1.0"}`
                        : "按需未装 · 0 内存"}
                    </span>
                  </div>

                  <p className="text-[11.5px] text-[var(--text-secondary)] leading-relaxed">
                    {pack.subtitle}
                  </p>

                  <div className="flex flex-wrap items-center gap-2 text-[11px] text-[var(--text-muted)] tabular-nums">
                    <span className="inline-flex items-center gap-1">
                      <HardDrive className="h-3 w-3 shrink-0" />
                      <span>磁盘占用 {formatDiskBytes(pack.diskBytes)}</span>
                    </span>
                    {isActive && pack.sha256 && (
                      <span
                        title={pack.sha256}
                        className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-[5px] border border-[var(--success-border)] bg-[var(--success-soft)] text-[var(--success)] text-[10px] font-mono"
                      >
                        <ShieldCheck className="h-3 w-3 shrink-0" />
                        <span>完整性已校验</span>
                      </span>
                    )}
                  </div>

                  {pack.circuitBrokenReason && (
                    <div className="mt-1 rounded-[8px] border border-[var(--warning-border)] bg-[var(--warning-soft)] px-2.5 py-1.5 text-[11px] text-[var(--warning)] flex items-start gap-1.5">
                      <AlertTriangle className="h-3.5 w-3.5 shrink-0 mt-0.5" />
                      <span>已触发熔断保护：{pack.circuitBrokenReason}</span>
                    </div>
                  )}
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 pt-2 border-t border-[var(--border)]">
                  <button
                    type="button"
                    data-testid={`pack-open-or-enable-${pack.id}`}
                    disabled={isBusy}
                    onClick={() => void handleOpenOrEnable(pack)}
                    className={`tako-btn-press h-[28px] px-3 rounded-[7px] text-[11.5px] font-semibold inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50 ${
                      isActive
                        ? "border border-[var(--accent-border)] bg-[var(--accent-soft)] text-[var(--accent)] hover:brightness-95"
                        : "bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)]"
                    }`}
                  >
                    <Play className="h-3 w-3 shrink-0" />
                    <span>
                      {isBusy ? "处理中..." : isActive ? "打开功能" : "按需激活并打开"}
                    </span>
                  </button>

                  {(pack.installed || pack.enabled) && (
                    <button
                      type="button"
                      data-testid={`pack-uninstall-${pack.id}`}
                      disabled={isBusy}
                      onClick={() => void handleUninstall(pack)}
                      className="h-[28px] px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--danger-border)] hover:text-[var(--danger)] text-[11.5px] font-medium text-[var(--text-secondary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
                    >
                      <Trash2 className="h-3 w-3 shrink-0" />
                      <span>卸载并清空磁盘</span>
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </section>
    </div>
  );
}
