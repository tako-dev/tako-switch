import { useCallback, useEffect, useMemo, useState } from "react";
import { ChevronRight, Plus, RefreshCw } from "lucide-react";
import {
  planLedgerApi,
  type ComputePlan,
  type PlanQuotaStatus,
  type PlanRegistry,
  type ProposedPlanDraft,
} from "../../lib/planLedgerApi";
import { useHostSdk } from "../../sdk/hostSdk";
import { ClientTargetIcon } from "./PlanAndClientIcons";
import { PlanEditorModal } from "./PlanEditorModal";
import { ProviderPresetModal } from "./ProviderPresetModal";
import {
  ASSIGNABLE_CLIENTS,
  CleanProviderLogo,
  type VendorPresetItem,
} from "./vendorPresets";

export interface PlansAndLedgerPanelProps {
  onOpenCloudSeats?: () => void;
  onOpenDoctorImport?: () => void;
  incomingDraft?: ProposedPlanDraft | null;
  onConsumeIncomingDraft?: () => void;
  onNotify?: (msg: string) => void;
}

export function friendlyPlanTitle(plan: ComputePlan): string {
  if (plan.kind === "tako_payg") return "Tako 按量钱包";
  if (plan.kind === "cloud_seats") return "Antigravity 云端坐席";
  if (plan.kind === "official") return "软件官方原版";
  return plan.name;
}

function fmtQuota(n: number): string {
  if (Math.abs(n) >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`;
  if (Math.abs(n) >= 1_000) return `${(n / 1_000).toFixed(1)}K`;
  return Number.isInteger(n) ? String(n) : n.toFixed(2);
}

function planSubtitle(plan: ComputePlan, quota?: PlanQuotaStatus): string {
  if (quota && !quota.error && typeof quota.remaining === "number") {
    const quotaText = `余额 ${fmtQuota(quota.remaining)}${
      typeof quota.total === "number" ? ` / ${fmtQuota(quota.total)}` : ""
    } ${quota.currencyLabel}`;
    const host = (() => {
      try {
        return plan.baseUrl ? new URL(plan.baseUrl).host : "";
      } catch {
        return "";
      }
    })();
    return [host, quotaText].filter(Boolean).join(" · ");
  }
  if (plan.kind === "tako_payg") {
    return "tako.shiroha.tech · 按量畅用 Claude / GPT / Gemini 全系模型";
  }
  if (plan.kind === "cloud_seats") {
    return "包月专属席位 · Gemini + Claude 双轨独立额度（不扣钱包）";
  }
  if (plan.kind === "official") {
    return "不经过本地网关，保持软件原本自带账号直连";
  }
  const host = (() => {
    try {
      return plan.baseUrl ? new URL(plan.baseUrl).host : plan.baseUrl;
    } catch {
      return plan.baseUrl;
    }
  })();
  const mappingCount = Object.keys(plan.modelMappings ?? {}).length;
  const modelHint =
    mappingCount > 0
      ? `${mappingCount} 条映射`
      : plan.defaultUpstreamModel
        ? plan.defaultUpstreamModel
        : "已启用";
  return [host, modelHint].filter(Boolean).join(" · ");
}

function statusRightText(plan: ComputePlan): string {
  if (plan.kind === "cloud_seats") return plan.maskedKey || "席位就绪";
  if (plan.kind === "official") return "官方直连";
  return plan.maskedKey || "已配置";
}

export function PlansAndLedgerPanel({
  onOpenCloudSeats,
  incomingDraft,
  onConsumeIncomingDraft,
  onNotify,
}: PlansAndLedgerPanelProps) {
  const hostSdk = useHostSdk();
  const notify = onNotify ?? hostSdk.notify;

  const [registry, setRegistry] = useState<PlanRegistry | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [quotaMap, setQuotaMap] = useState<Record<string, PlanQuotaStatus>>({});
  const [probingId, setProbingId] = useState<string | null>(null);

  const [presetModalOpen, setPresetModalOpen] = useState(false);
  const [presetInitialMode, setPresetInitialMode] = useState<"presets" | "paste">("presets");

  const [editorOpen, setEditorOpen] = useState(false);
  const [editingPlan, setEditingPlan] = useState<ComputePlan | null>(null);
  const [selectedPreset, setSelectedPreset] = useState<VendorPresetItem | null>(null);
  const [activeDraft, setActiveDraft] = useState<ProposedPlanDraft | null>(null);

  const loadRegistry = useCallback(async () => {
    setError(null);
    try {
      setRegistry(await planLedgerApi.getPlanRegistry());
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void loadRegistry();
  }, [loadRegistry]);

  useEffect(() => {
    const onUpdated = () => void loadRegistry();
    window.addEventListener("tako:plans-updated", onUpdated);
    return () => window.removeEventListener("tako:plans-updated", onUpdated);
  }, [loadRegistry]);

  useEffect(() => {
    if (!incomingDraft) return;
    setEditingPlan(null);
    setSelectedPreset(null);
    setActiveDraft(incomingDraft);
    setEditorOpen(true);
    onConsumeIncomingDraft?.();
  }, [incomingDraft, onConsumeIncomingDraft]);

  const orderedPlans = useMemo(() => {
    const raw = registry?.plans ?? [];
    const rank = (p: ComputePlan) =>
      p.kind === "tako_payg"
        ? 0
        : p.kind === "cloud_seats"
          ? 1
          : p.kind === "third_party_token_plan"
            ? 2
            : 3;
    return [...raw].sort((a, b) => rank(a) - rank(b));
  }, [registry]);

  const clientsByPlanId = useMemo(() => {
    const map = new Map<string, string[]>();
    if (!registry) return map;
    for (const c of ASSIGNABLE_CLIENTS) {
      const bound = c.isCli ? registry.cliBindings[c.key] : registry.clientBindings[c.key];
      const effectiveId = bound || (!c.isCli ? registry.defaultPlanId : "");
      if (!effectiveId) continue;
      const list = map.get(effectiveId) ?? [];
      list.push(c.key);
      map.set(effectiveId, list);
    }
    return map;
  }, [registry]);

  const handleProbeQuota = async (e: React.MouseEvent, plan: ComputePlan) => {
    e.stopPropagation();
    setProbingId(plan.id);
    try {
      const status = await planLedgerApi.probePlanQuota(plan.id);
      setQuotaMap((prev) => ({ ...prev, [plan.id]: status }));
      notify(
        status.error ? `查询失败：${status.error}` : `${friendlyPlanTitle(plan)} 余额已更新`,
      );
    } catch (err) {
      notify(`查询失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setProbingId(null);
    }
  };

  const handleChangeDefaultPlan = async (planId: string) => {
    try {
      setRegistry(await planLedgerApi.setDefaultComputePlan(planId));
      window.dispatchEvent(new CustomEvent("tako:plans-updated"));
      const found = orderedPlans.find((p) => p.id === planId);
      if (found) notify(`默认供应商已切换为「${friendlyPlanTitle(found)}」`);
    } catch (err) {
      notify(`切换失败：${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const handleRowClick = (plan: ComputePlan) => {
    if (plan.kind === "cloud_seats") {
      if (onOpenCloudSeats) onOpenCloudSeats();
      else hostSdk.navigateToRoute("cloud-seats");
      return;
    }
    if (plan.kind === "third_party_token_plan") {
      setEditingPlan(plan);
      setSelectedPreset(null);
      setActiveDraft(null);
      setEditorOpen(true);
      return;
    }
    if (registry?.defaultPlanId !== plan.id) {
      void handleChangeDefaultPlan(plan.id);
    }
  };

  const enabledPlans = orderedPlans.filter((p) => p.enabled);

  return (
    <div
      data-testid="plans-and-ledger-panel"
      className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] py-[var(--density-subpage-py)] flex flex-col gap-3 overflow-x-hidden min-w-0"
    >
      {error && (
        <div className="rounded-[10px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3.5 py-2 text-[12px] text-[var(--danger)]">
          读取供应商列表失败：{error}
        </div>
      )}

      {/* Magpie-style Single White Rounded Inset List */}
      <section
        data-testid="plans-wallet-section"
        className="rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] divide-y divide-[var(--border)] overflow-hidden min-w-0"
      >
        {orderedPlans.map((plan) => {
          const isDefault = registry?.defaultPlanId === plan.id;
          const isCloudSeats = plan.kind === "cloud_seats";
          const hasQuotaProbe = plan.quotaTracker.mode !== "none";
          const quota = quotaMap[plan.id];
          const activeClients = clientsByPlanId.get(plan.id) ?? [];

          return (
            <div
              key={plan.id}
              data-testid={`plan-card-${plan.id}`}
              role="button"
              tabIndex={0}
              onClick={() => handleRowClick(plan)}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  handleRowClick(plan);
                }
              }}
              className="group px-4 py-3 flex items-center justify-between gap-3 hover:bg-[var(--bg-subtle)]/55 transition-colors cursor-pointer min-w-0"
            >
              {/* Left: Clean Vector Mark + Title + Calm 1-Line Subtitle */}
              <div className="flex items-center gap-3.5 min-w-0">
                <CleanProviderLogo
                  kind={plan.kind}
                  name={plan.name}
                  baseUrl={plan.baseUrl}
                  protocol={plan.protocol}
                  className="h-6 w-6"
                />
                <div className="min-w-0">
                  <div className="flex items-center gap-2 min-w-0">
                    <span className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                      {friendlyPlanTitle(plan)}
                    </span>
                    {isDefault && (
                      <span className="text-[10.5px] font-semibold px-2 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-secondary)] shrink-0">
                        默认
                      </span>
                    )}
                  </div>
                  <div className="text-[12px] text-[var(--text-muted)] truncate mt-0.5">
                    {planSubtitle(plan, quota)}
                  </div>
                </div>
              </div>

              {/* Right: Mini Active App Icons + Probe/Action + Aligned Status Dot & Masked Key + Chevron */}
              <div className="flex items-center gap-3 shrink-0">
                {activeClients.length > 0 && (
                  <div
                    className="hidden sm:inline-flex items-center gap-1"
                    title={`当前正在使用 ${friendlyPlanTitle(plan)} 的软件`}
                  >
                    {activeClients.slice(0, 4).map((clientKey) => (
                      <span
                        key={clientKey}
                        className="h-6 w-6 rounded-[6px] bg-[var(--bg-subtle)] border border-[var(--border)]/70 inline-flex items-center justify-center overflow-hidden"
                      >
                        <ClientTargetIcon clientId={clientKey} size="xs" />
                      </span>
                    ))}
                  </div>
                )}

                {isCloudSeats && (
                  <button
                    type="button"
                    data-testid="plans-open-cloud-seats"
                    onClick={(e) => {
                      e.stopPropagation();
                      if (onOpenCloudSeats) onOpenCloudSeats();
                      else hostSdk.navigateToRoute("cloud-seats");
                    }}
                    className="h-6 px-2 rounded-[6px] bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[11px] font-medium text-[var(--text-secondary)] cursor-pointer"
                  >
                    管理席位
                  </button>
                )}

                {hasQuotaProbe && (
                  <button
                    type="button"
                    data-testid={`probe-plan-quota-${plan.id}`}
                    disabled={probingId === plan.id}
                    onClick={(e) => void handleProbeQuota(e, plan)}
                    title="刷新余额"
                    className="h-6 px-2 rounded-[6px] bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[11px] font-medium text-[var(--text-secondary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
                  >
                    <RefreshCw
                      className={`h-3 w-3 ${probingId === plan.id ? "animate-spin" : ""}`}
                    />
                    <span>查余额</span>
                  </button>
                )}

                <span className="w-[116px] inline-flex items-center justify-start gap-1.5 font-mono text-[12px] text-[var(--text-secondary)] truncate">
                  <span
                    className={`h-1.5 w-1.5 rounded-full shrink-0 ${
                      plan.kind === "official"
                        ? "bg-[var(--border-strong)]"
                        : "bg-[var(--success)]"
                    }`}
                  />
                  <span className="truncate">{statusRightText(plan)}</span>
                </span>

                <ChevronRight className="h-4 w-4 text-[var(--text-muted)] shrink-0" />
              </div>
            </div>
          );
        })}
      </section>

      {/* Calm Footer Strip below the White Card */}
      <div className="flex flex-wrap items-center justify-between gap-2 px-1 pt-0.5 text-[12.5px]">
        <div className="flex items-center gap-4">
          <button
            type="button"
            data-testid="open-add-plan-modal"
            onClick={() => {
              setPresetInitialMode("presets");
              setPresetModalOpen(true);
            }}
            className="inline-flex items-center gap-1 font-semibold text-[var(--text-primary)] hover:text-[var(--accent)] transition cursor-pointer"
          >
            <Plus className="h-3.5 w-3.5" />
            <span>添加供应商</span>
          </button>

          <button
            type="button"
            data-testid="open-smart-paste-modal"
            onClick={() => {
              setPresetInitialMode("paste");
              setPresetModalOpen(true);
            }}
            className="font-medium text-[var(--accent)] hover:underline cursor-pointer"
          >
            粘贴配置智能导入...
          </button>
        </div>

        {enabledPlans.length > 0 && registry && (
          <label className="inline-flex items-center gap-1.5 text-[12px] text-[var(--text-muted)]">
            <span>未单独指定的软件默认走</span>
            <select
              data-testid="default-plan-selector"
              value={registry.defaultPlanId}
              onChange={(e) => void handleChangeDefaultPlan(e.target.value)}
              className="h-[26px] rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] px-2 text-[12px] font-medium text-[var(--text-primary)] outline-none cursor-pointer"
            >
              {enabledPlans.map((p) => (
                <option key={p.id} value={p.id}>
                  {friendlyPlanTitle(p)}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>

      <ProviderPresetModal
        key={presetInitialMode}
        open={presetModalOpen}
        initialMode={presetInitialMode}
        existingPlans={orderedPlans}
        onClose={() => setPresetModalOpen(false)}
        onOpenCloudSeats={onOpenCloudSeats}
        onSelectPreset={(preset) => {
          setPresetModalOpen(false);
          setEditingPlan(null);
          setActiveDraft(null);
          setSelectedPreset(preset);
          setEditorOpen(true);
        }}
        onSelectSmartDraft={(draft) => {
          setPresetModalOpen(false);
          setEditingPlan(null);
          setSelectedPreset(null);
          setActiveDraft(draft);
          setEditorOpen(true);
        }}
        onSmartImported={() => void loadRegistry()}
        onNotify={notify}
      />

      <PlanEditorModal
        open={editorOpen}
        editingPlan={editingPlan}
        preset={selectedPreset}
        draft={activeDraft}
        registry={registry}
        onClose={() => {
          setEditorOpen(false);
          setEditingPlan(null);
          setSelectedPreset(null);
          setActiveDraft(null);
        }}
        onSaved={() => void loadRegistry()}
        onDeleted={() => void loadRegistry()}
        onNotify={notify}
      />
    </div>
  );
}
