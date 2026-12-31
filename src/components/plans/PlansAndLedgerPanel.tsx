import { useCallback, useEffect, useState } from "react";
import {
  CheckCircle2,
  Edit3,
  Globe,
  KeyRound,
  Plus,
  RefreshCw,
  Sliders,
  Sparkles,
  Trash2,
  Wallet,
} from "lucide-react";
import {
  planLedgerApi,
  type ComputePlan,
  type PlanKind,
  type PlanQuotaStatus,
  type PlanRegistry,
  type ProposedPlanDraft,
  type ProtocolDialect,
} from "../../lib/planLedgerApi";
import { useHostSdk } from "../../sdk/hostSdk";
import { CloudSeatBrandMark } from "../CloudSeatBrandMark";
import {
  ClientTargetIcon,
  ComputePlanBrandIcon,
} from "./PlanAndClientIcons";
import { PlanEditorModal } from "./PlanEditorModal";
import { UsageLedgerView } from "./UsageLedgerView";

export interface PlansAndLedgerPanelProps {
  onOpenCloudSeats?: () => void;
  onOpenDoctorImport?: () => void;
  incomingDraft?: ProposedPlanDraft | null;
  onConsumeIncomingDraft?: () => void;
  onNotify?: (msg: string) => void;
}

const ROUTING_TARGETS = [
  { key: "antigravity", name: "Antigravity", badge: "桌面端", isCli: false },
  { key: "claude", name: "Claude Desktop", badge: "桌面端", isCli: false },
  { key: "codex", name: "Codex Desktop", badge: "桌面端", isCli: false },
  { key: "workbuddy", name: "WorkBuddy", badge: "桌面端", isCli: false },
  { key: "claude-cli", name: "Claude Code", badge: "CLI", isCli: true },
  { key: "codex-cli", name: "Codex CLI", badge: "CLI", isCli: true },
  { key: "agy-cli", name: "AGY CLI", badge: "CLI", isCli: true },
] as const;

const KIND_LABELS: Record<PlanKind, string> = {
  official: "官方直连",
  tako_payg: "Tako 按量",
  cloud_seats: "云端坐席",
  third_party_token_plan: "第三方套餐",
};

const PROTOCOL_LABELS: Record<ProtocolDialect, string> = {
  open_ai_chat: "OpenAI Chat",
  open_ai_responses: "OpenAI Responses",
  anthropic_messages: "Anthropic",
  gemini_native: "Gemini",
};

function fmtQuota(n: number): string {
  if (Math.abs(n) >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`;
  if (Math.abs(n) >= 1_000) return `${(n / 1_000).toFixed(1)}K`;
  return Number.isInteger(n) ? String(n) : n.toFixed(2);
}

export function PlansAndLedgerPanel({
  onOpenCloudSeats,
  onOpenDoctorImport,
  incomingDraft,
  onConsumeIncomingDraft,
  onNotify,
}: PlansAndLedgerPanelProps) {
  const hostSdk = useHostSdk();
  const notify = onNotify ?? hostSdk.notify;

  const [registry, setRegistry] = useState<PlanRegistry | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [quotaMap, setQuotaMap] = useState<Record<string, PlanQuotaStatus>>({});
  const [probingId, setProbingId] = useState<string | null>(null);
  const [busyPlanId, setBusyPlanId] = useState<string | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [ledgerRefresh, setLedgerRefresh] = useState(0);

  const [editorOpen, setEditorOpen] = useState(false);
  const [editingPlan, setEditingPlan] = useState<ComputePlan | null>(null);
  const [activeDraft, setActiveDraft] = useState<ProposedPlanDraft | null>(null);

  const loadRegistry = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setRegistry(await planLedgerApi.getPlanRegistry());
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadRegistry();
  }, [loadRegistry]);

  useEffect(() => {
    const onUpdated = () => {
      void loadRegistry();
      setLedgerRefresh((n) => n + 1);
    };
    window.addEventListener("tako:plans-updated", onUpdated);
    return () => window.removeEventListener("tako:plans-updated", onUpdated);
  }, [loadRegistry]);

  useEffect(() => {
    if (!incomingDraft) return;
    setEditingPlan(null);
    setActiveDraft(incomingDraft);
    setEditorOpen(true);
    onConsumeIncomingDraft?.();
  }, [incomingDraft, onConsumeIncomingDraft]);

  useEffect(() => {
    if (!confirmDeleteId) return;
    const t = window.setTimeout(() => setConfirmDeleteId(null), 4000);
    return () => window.clearTimeout(t);
  }, [confirmDeleteId]);

  const handleProbeQuota = async (plan: ComputePlan) => {
    setProbingId(plan.id);
    try {
      const status = await planLedgerApi.probePlanQuota(plan.id);
      setQuotaMap((prev) => ({ ...prev, [plan.id]: status }));
      notify(status.error ? `${plan.name} 余量查询异常：${status.error}` : `${plan.name} 余量已更新`);
    } catch (err) {
      notify(`余量查询失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setProbingId(null);
    }
  };

  const handleSetDefault = async (planId: string) => {
    setBusyPlanId(planId);
    try {
      setRegistry(await planLedgerApi.setDefaultComputePlan(planId));
      notify("已更新全局默认算力套餐");
    } catch (err) {
      notify(`设置默认套餐失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setBusyPlanId(null);
    }
  };

  const handleDeletePlan = async (plan: ComputePlan) => {
    if (confirmDeleteId !== plan.id) { setConfirmDeleteId(plan.id); return; }
    setBusyPlanId(plan.id);
    try {
      setRegistry(await planLedgerApi.removeComputePlan(plan.id));
      setConfirmDeleteId(null);
      notify(`已删除套餐：${plan.name}`);
    } catch (err) {
      notify(`删除套餐失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setBusyPlanId(null);
    }
  };

  const handleBindClient = async (clientKey: string, isCli: boolean, val: string) => {
    try {
      setRegistry(await planLedgerApi.bindClientComputePlan(clientKey, isCli, val === "__default__" ? null : val));
      notify(`已更新 ${clientKey} 的算力路由绑定`);
    } catch (err) {
      notify(`更新路由失败：${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const plans = registry?.plans ?? [];
  const enabledPlans = plans.filter((p) => p.enabled);

  return (
    <div
      data-testid="plans-and-ledger-panel"
      className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] py-[var(--density-subpage-py)] flex flex-col gap-3.5 overflow-x-hidden min-w-0"
    >
      <section
        data-testid="plans-wallet-section"
        className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-3.5 flex flex-col gap-3.5 min-w-0"
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2.5 min-w-0">
            <span className="h-7 w-7 rounded-[8px] bg-[var(--accent-soft)] border border-[var(--accent-border)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
              <Wallet className="h-3.5 w-3.5" />
            </span>
            <h1 className="text-[14.5px] font-semibold text-[var(--text-primary)] tracking-tight">
              算力卡包与客户端分流
            </h1>
            <span className="text-[10.5px] font-medium px-2 py-0.5 rounded-full bg-[var(--bg-pill)] text-[var(--text-secondary)]">
              {plans.length} 个套餐
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-2 shrink-0">
            <button
              type="button"
              data-testid="open-doctor-import-btn"
              onClick={() =>
                onOpenDoctorImport ? onOpenDoctorImport() : hostSdk.openDoctorDrawer("import-doc")
              }
              className="tako-btn-press h-[30px] px-3 rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:brightness-95 text-[12px] font-semibold text-[var(--accent)] inline-flex items-center gap-1.5 cursor-pointer whitespace-nowrap"
            >
              <Sparkles className="h-3.5 w-3.5 shrink-0" />
              <span>AI 一句话配号</span>
            </button>
            <button
              type="button"
              data-testid="open-add-plan-modal"
              onClick={() => { setEditingPlan(null); setActiveDraft(null); setEditorOpen(true); }}
              className="tako-btn-press h-[30px] px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[12px] font-semibold inline-flex items-center gap-1 cursor-pointer whitespace-nowrap"
            >
              <Plus className="h-3.5 w-3.5 shrink-0" />
              <span>导入第三方套餐</span>
            </button>
            <button
              type="button"
              disabled={loading}
              onClick={() => { void loadRegistry(); setLedgerRefresh((n) => n + 1); }}
              className="tako-btn-press h-[30px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] inline-flex items-center cursor-pointer disabled:opacity-50"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
            </button>
          </div>
        </div>

        {error && (
          <div className="rounded-[8px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3 py-2 text-[12px] text-[var(--danger)]">
            套餐注册表加载失败：{error}
          </div>
        )}

        {/* ComputePlan Cards Grid */}
        <div className="grid grid-cols-1 md:grid-cols-2 gap-3 min-w-0">
          {plans.map((plan) => {
            const isDefault = registry?.defaultPlanId === plan.id;
            const isCloudSeats = plan.kind === "cloud_seats" || plan.id === "cloud-seats";
            const isThirdParty = plan.kind === "third_party_token_plan";
            const quota = quotaMap[plan.id];
            const pct =
              typeof quota?.remainingPct === "number"
                ? Math.max(0, Math.min(100, quota.remainingPct))
                : null;

            return (
              <div
                key={plan.id}
                data-testid={`plan-card-${plan.id}`}
                className={`rounded-[12px] border p-3 flex flex-col gap-2.5 min-w-0 ${
                  isDefault
                    ? "border-[var(--accent-border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)]"
                    : "border-[var(--border)] bg-[var(--bg-subtle)]"
                }`}
              >
                <div className="flex items-start justify-between gap-2 min-w-0">
                  <div className="flex items-start gap-2.5 min-w-0">
                    <ComputePlanBrandIcon
                      kind={plan.kind}
                      protocol={plan.protocol}
                      name={plan.name}
                      baseUrl={plan.baseUrl}
                      size="lg"
                    />
                    <div className="flex flex-col gap-1 min-w-0">
                      <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                        <span className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
                          {plan.name}
                        </span>
                        <span className="text-[10px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--bg-pill)] text-[var(--text-secondary)]">
                          {KIND_LABELS[plan.kind] ?? plan.kind}
                        </span>
                        <span className="text-[10px] font-medium px-1.5 py-0.5 rounded-full border border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-secondary)]">
                          {PROTOCOL_LABELS[plan.protocol] ?? plan.protocol}
                        </span>
                      </div>
                      <div className="inline-flex items-center gap-1 text-[11px] text-[var(--text-muted)] font-mono truncate">
                        <Globe className="h-3 w-3 shrink-0" />
                        <span className="truncate">{plan.baseUrl || "官方默认直连端点"}</span>
                      </div>
                    </div>
                  </div>

                  {isDefault ? (
                    <span className="shrink-0 inline-flex items-center gap-1 text-[10.5px] font-semibold px-2 py-0.5 rounded-full border border-[var(--success-border)] bg-[var(--success-soft)] text-[var(--success)]">
                      <CheckCircle2 className="h-3 w-3" />
                      <span>全局默认</span>
                    </span>
                  ) : (
                    <button
                      type="button"
                      data-testid={`set-default-plan-${plan.id}`}
                      disabled={busyPlanId === plan.id}
                      onClick={() => void handleSetDefault(plan.id)}
                      className="shrink-0 h-[24px] px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--accent-border)] hover:text-[var(--accent)] text-[11px] font-medium text-[var(--text-secondary)] cursor-pointer disabled:opacity-50"
                    >
                      设为默认
                    </button>
                  )}
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 text-[11px]">
                  <span className="inline-flex items-center gap-1 font-mono text-[var(--text-muted)] truncate">
                    <KeyRound className="h-3 w-3 shrink-0 text-[var(--accent)]" />
                    <span>{plan.maskedKey || "无需额外密钥"}</span>
                  </span>
                  <button
                    type="button"
                    data-testid={`probe-plan-quota-${plan.id}`}
                    disabled={probingId === plan.id}
                    onClick={() => void handleProbeQuota(plan)}
                    className="h-[24px] px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
                  >
                    <RefreshCw className={`h-3 w-3 ${probingId === plan.id ? "animate-spin" : ""}`} />
                    <span>刷新余量</span>
                  </button>
                </div>

                {quota && (
                  <div className="rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 py-2 flex flex-col gap-1">
                    {quota.error ? (
                      <div className="text-[11px] text-[var(--danger)]">{quota.error}</div>
                    ) : (
                      <>
                        <div className="flex items-center justify-between text-[11px] tabular-nums">
                          <span className="text-[var(--text-muted)]">
                            {quota.mode === "local_budget" ? "周期预算池" : "实时剩余额度"}
                          </span>
                          <span className="font-semibold text-[var(--text-primary)]">
                            {typeof quota.remaining === "number"
                              ? `${fmtQuota(quota.remaining)}${
                                  typeof quota.total === "number" ? ` / ${fmtQuota(quota.total)}` : ""
                                } ${quota.currencyLabel}`
                              : "已追踪"}
                          </span>
                        </div>
                        {pct !== null && (
                          <div className="h-1.5 w-full rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                            <div
                              className={`h-full rounded-full transition-all ${
                                pct > 25
                                  ? "bg-[var(--success)]"
                                  : pct > 10
                                    ? "bg-[var(--warning)]"
                                    : "bg-[var(--danger)]"
                              }`}
                              style={{ width: `${pct}%` }}
                            />
                          </div>
                        )}
                      </>
                    )}
                  </div>
                )}

                {isCloudSeats && (
                  <div className="rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)] px-2.5 py-2 flex flex-wrap items-center justify-between gap-2">
                    <span className="inline-flex items-center gap-1.5 text-[11.5px] font-medium text-[var(--accent)]">
                      <CloudSeatBrandMark className="h-4 w-4 shrink-0" />
                      <span>Gemini + Claude 双轨独立额度 · 30 天循环回满</span>
                    </span>
                    <button
                      type="button"
                      data-testid="plans-open-cloud-seats"
                      onClick={() =>
                        onOpenCloudSeats ? onOpenCloudSeats() : hostSdk.navigateToRoute("cloud-seats")
                      }
                      className="tako-btn-press h-[26px] px-2.5 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[11px] font-semibold cursor-pointer whitespace-nowrap"
                    >
                      打开双轨云端坐席面板
                    </button>
                  </div>
                )}

                {isThirdParty && (
                  <div className="flex items-center justify-end gap-1.5 pt-1 border-t border-[var(--border)]">
                    <button
                      type="button"
                      onClick={() => {
                        setEditingPlan(plan);
                        setActiveDraft(null);
                        setEditorOpen(true);
                      }}
                      className="h-[24px] px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11px] text-[var(--text-secondary)] inline-flex items-center gap-1 cursor-pointer"
                    >
                      <Edit3 className="h-3 w-3" />
                      <span>编辑</span>
                    </button>
                    <button
                      type="button"
                      disabled={busyPlanId === plan.id}
                      onClick={() => void handleDeletePlan(plan)}
                      className={`h-[24px] px-2 rounded-[6px] border text-[11px] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50 ${
                        confirmDeleteId === plan.id
                          ? "border-[var(--danger-border)] bg-[var(--danger-soft)] text-[var(--danger)]"
                          : "border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-secondary)] hover:text-[var(--danger)]"
                      }`}
                    >
                      <Trash2 className="h-3 w-3" />
                      <span>{confirmDeleteId === plan.id ? "确认删除" : "删除"}</span>
                    </button>
                  </div>
                )}
              </div>
            );
          })}
        </div>

        {/* Per-Client Independent Routing Matrix with Real App & CLI Brand Icons */}
        <div
          data-testid="client-plan-routing-matrix"
          className="rounded-[12px] border border-[var(--border)] bg-[var(--bg-subtle)] p-3 flex flex-col gap-2.5 min-w-0"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <span className="h-6 w-6 rounded-[7px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
                <Sliders className="h-3.5 w-3.5" />
              </span>
              <h2 className="text-[12.5px] font-semibold text-[var(--text-primary)]">
                各客户端与命令行独立分流
              </h2>
            </div>
            <span className="text-[11px] text-[var(--text-muted)]">
              可按软件单独指定算力套餐，未单独指定则跟随全局默认
            </span>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2">
            {ROUTING_TARGETS.map((t) => {
              const bound =
                (t.isCli ? registry?.cliBindings[t.key] : registry?.clientBindings[t.key]) ??
                "__default__";
              return (
                <label
                  key={t.key}
                  data-testid={`routing-card-${t.key}`}
                  className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 py-2 flex flex-col gap-1.5 min-w-0"
                >
                  <div className="flex items-center justify-between gap-1.5 min-w-0">
                    <div className="flex items-center gap-2 min-w-0">
                      <ClientTargetIcon clientId={t.key} size="sm" />
                      <span className="text-[11.5px] font-semibold text-[var(--text-primary)] truncate">
                        {t.name}
                      </span>
                    </div>
                    <span className="text-[9.5px] font-medium px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-muted)] shrink-0">
                      {t.badge}
                    </span>
                  </div>
                  <select
                    data-testid={`bind-client-plan-${t.key}`}
                    value={bound}
                    onChange={(e) => void handleBindClient(t.key, t.isCli, e.target.value)}
                    className="h-[28px] w-full rounded-[6px] border border-[var(--border)] bg-[var(--bg-canvas)] px-2 text-[11.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
                  >
                    <option value="__default__">跟随全局默认</option>
                    {enabledPlans.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name}
                      </option>
                    ))}
                  </select>
                </label>
              );
            })}
          </div>
        </div>
      </section>

      <UsageLedgerView plans={plans} refreshSignal={ledgerRefresh} onNotify={notify} />

      <PlanEditorModal
        open={editorOpen}
        editingPlan={editingPlan}
        draft={activeDraft}
        onClose={() => { setEditorOpen(false); setEditingPlan(null); setActiveDraft(null); }}
        onSaved={() => { void loadRegistry(); setLedgerRefresh((n) => n + 1); }}
        onNotify={notify}
      />
    </div>
  );
}
