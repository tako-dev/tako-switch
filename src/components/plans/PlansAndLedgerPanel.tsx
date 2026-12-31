import { useCallback, useEffect, useMemo, useState } from "react";
import {
  ArrowRight,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Edit3,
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
  type PlanQuotaStatus,
  type PlanRegistry,
  type ProposedPlanDraft,
} from "../../lib/planLedgerApi";
import { useHostSdk } from "../../sdk/hostSdk";
import { ClientTargetIcon, ComputePlanBrandIcon } from "./PlanAndClientIcons";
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
  { key: "antigravity", name: "Antigravity", badge: "桌面软件", isCli: false },
  { key: "claude", name: "Claude", badge: "桌面软件", isCli: false },
  { key: "codex", name: "Codex", badge: "桌面软件", isCli: false },
  { key: "workbuddy", name: "WorkBuddy", badge: "桌面软件", isCli: false },
  { key: "claude-cli", name: "Claude Code", badge: "命令行", isCli: true },
  { key: "codex-cli", name: "Codex CLI", badge: "命令行", isCli: true },
  { key: "agy-cli", name: "AGY CLI", badge: "命令行", isCli: true },
] as const;

function friendlyPlanTitle(plan: ComputePlan): string {
  if (plan.kind === "tako_payg") return "Tako 账号";
  if (plan.kind === "cloud_seats") return "云端包月坐席";
  if (plan.kind === "official") return "软件官方原版";
  return plan.name;
}

function friendlyPlanDesc(plan: ComputePlan): string {
  if (plan.kind === "tako_payg") {
    return plan.maskedKey
      ? `已登录（${plan.maskedKey}）· 直接畅用 Claude、GPT、Gemini 等主流模型`
      : "登录 Tako 账号即可一键使用主流大模型";
  }
  if (plan.kind === "cloud_seats") {
    return "包月畅用 Claude 与 Gemini 专属席位，不扣钱包余额";
  }
  if (plan.kind === "official") {
    return "不经过 Tako，直接用你在软件里登录的官方账号";
  }
  const host = (() => {
    try {
      return plan.baseUrl ? new URL(plan.baseUrl).host : "";
    } catch {
      return plan.baseUrl;
    }
  })();
  return [host, plan.maskedKey].filter(Boolean).join(" · ") || "自定义第三方密钥";
}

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
  const [showCliRouting, setShowCliRouting] = useState(hostSdk.uiMode === "developer");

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
    setShowCliRouting(hostSdk.uiMode === "developer");
  }, [hostSdk.uiMode]);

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
      notify(status.error ? `查询失败：${status.error}` : `${friendlyPlanTitle(plan)} 余额已更新`);
    } catch (err) {
      notify(`查询失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setProbingId(null);
    }
  };

  const handleSetDefault = async (plan: ComputePlan) => {
    setBusyPlanId(plan.id);
    try {
      setRegistry(await planLedgerApi.setDefaultComputePlan(plan.id));
      notify(`已将「${friendlyPlanTitle(plan)}」设为默认账号`);
    } catch (err) {
      notify(`切换失败：${err instanceof Error ? err.message : String(err)}`);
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
      notify(`已移除：${plan.name}`);
    } catch (err) {
      notify(`移除失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setBusyPlanId(null);
    }
  };

  const handleBindClient = async (clientKey: string, label: string, isCli: boolean, val: string) => {
    try {
      setRegistry(await planLedgerApi.bindClientComputePlan(clientKey, isCli, val === "__default__" ? null : val));
      notify(`已更新 ${label} 使用的账号`);
    } catch (err) {
      notify(`切换失败：${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const orderedPlans = useMemo(() => {
    const raw = registry?.plans ?? [];
    const rank = (p: ComputePlan) =>
      p.kind === "tako_payg" ? 0 : p.kind === "cloud_seats" ? 1 : p.kind === "third_party_token_plan" ? 2 : 3;
    return [...raw].sort((a, b) => rank(a) - rank(b));
  }, [registry]);

  const enabledPlans = orderedPlans.filter((p) => p.enabled);
  const defaultPlanTitle = useMemo(() => {
    const def = orderedPlans.find((p) => p.id === registry?.defaultPlanId);
    return def ? friendlyPlanTitle(def) : "Tako 账号";
  }, [orderedPlans, registry?.defaultPlanId]);

  const visibleRoutingTargets = ROUTING_TARGETS.filter(
    (t) => !t.isCli || showCliRouting || Boolean(registry?.cliBindings[t.key]),
  );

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
            <div>
              <h1 className="text-[14.5px] font-semibold text-[var(--text-primary)] tracking-tight">
                我的 AI 账号与第三方 Key
              </h1>
              <p className="text-[11.5px] text-[var(--text-muted)]">
                选择软件默认使用的账号；如果你有别的平台买的 Key，也可以直接加进来用
              </p>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2 shrink-0">
            <button
              type="button"
              data-testid="open-doctor-import-btn"
              onClick={() => (onOpenDoctorImport ? onOpenDoctorImport() : hostSdk.openDoctorDrawer("import-doc"))}
              className="tako-btn-press h-[30px] px-3 rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:brightness-95 text-[12px] font-semibold text-[var(--accent)] inline-flex items-center gap-1.5 cursor-pointer whitespace-nowrap"
            >
              <Sparkles className="h-3.5 w-3.5 shrink-0" />
              <span>让助手帮我配 Key</span>
            </button>
            <button
              type="button"
              data-testid="open-add-plan-modal"
              onClick={() => { setEditingPlan(null); setActiveDraft(null); setEditorOpen(true); }}
              className="tako-btn-press h-[30px] px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[12px] font-semibold inline-flex items-center gap-1 cursor-pointer whitespace-nowrap"
            >
              <Plus className="h-3.5 w-3.5 shrink-0" />
              <span>添加第三方 Key</span>
            </button>
          </div>
        </div>

        {error && (
          <div className="rounded-[8px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3 py-2 text-[12px] text-[var(--danger)]">
            加载失败：{error}
          </div>
        )}

        {/* Clean Human-Readable Account / Key Cards */}
        <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5 min-w-0">
          {orderedPlans.map((plan) => {
            const isDefault = registry?.defaultPlanId === plan.id;
            const isCloudSeats = plan.kind === "cloud_seats" || plan.id === "cloud-seats";
            const isThirdParty = plan.kind === "third_party_token_plan";
            const hasQuotaProbe = plan.quotaTracker.mode !== "none";
            const quota = quotaMap[plan.id];
            const pct = typeof quota?.remainingPct === "number" ? Math.max(0, Math.min(100, quota.remainingPct)) : null;

            return (
              <div
                key={plan.id}
                data-testid={`plan-card-${plan.id}`}
                className={`rounded-[12px] border p-3 flex flex-col justify-between gap-2.5 min-w-0 transition-colors ${
                  isDefault
                    ? "border-[var(--accent-border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)]"
                    : "border-[var(--border)] bg-[var(--bg-subtle)]"
                }`}
              >
                <div className="flex items-start justify-between gap-2.5 min-w-0">
                  <div className="flex items-start gap-2.5 min-w-0">
                    <ComputePlanBrandIcon
                      kind={plan.kind}
                      protocol={plan.protocol}
                      name={plan.name}
                      baseUrl={plan.baseUrl}
                      size="lg"
                    />
                    <div className="flex flex-col gap-0.5 min-w-0">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
                          {friendlyPlanTitle(plan)}
                        </span>
                        {isThirdParty && (
                          <span className="inline-flex items-center gap-1 text-[10px] font-medium px-1.5 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)]">
                            <KeyRound className="h-2.5 w-2.5" />
                            <span>自带 Key</span>
                          </span>
                        )}
                      </div>
                      <p className="text-[11.5px] text-[var(--text-secondary)] leading-snug">
                        {friendlyPlanDesc(plan)}
                      </p>
                    </div>
                  </div>

                  {isDefault ? (
                    <span className="shrink-0 inline-flex items-center gap-1 text-[10.5px] font-semibold px-2 py-0.5 rounded-full border border-[var(--success-border)] bg-[var(--success-soft)] text-[var(--success)]">
                      <CheckCircle2 className="h-3 w-3" />
                      <span>默认使用中</span>
                    </span>
                  ) : (
                    <button
                      type="button"
                      data-testid={`set-default-plan-${plan.id}`}
                      disabled={busyPlanId === plan.id}
                      onClick={() => void handleSetDefault(plan)}
                      className="shrink-0 h-[26px] px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--accent-border)] hover:text-[var(--accent)] text-[11px] font-medium text-[var(--text-secondary)] cursor-pointer disabled:opacity-50"
                    >
                      设为默认
                    </button>
                  )}
                </div>

                {quota && (
                  <div className="rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 py-2 flex flex-col gap-1">
                    {quota.error ? (
                      <div className="text-[11px] text-[var(--danger)]">{quota.error}</div>
                    ) : (
                      <>
                        <div className="flex items-center justify-between text-[11px] tabular-nums">
                          <span className="text-[var(--text-muted)]">剩余额度</span>
                          <span className="font-semibold text-[var(--text-primary)]">
                            {typeof quota.remaining === "number"
                              ? `${fmtQuota(quota.remaining)}${typeof quota.total === "number" ? ` / ${fmtQuota(quota.total)}` : ""} ${quota.currencyLabel}`
                              : "已更新"}
                          </span>
                        </div>
                        {pct !== null && (
                          <div className="h-1.5 w-full rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                            <div
                              className={`h-full rounded-full transition-all ${pct > 25 ? "bg-[var(--success)]" : pct > 10 ? "bg-[var(--warning)]" : "bg-[var(--danger)]"}`}
                              style={{ width: `${pct}%` }}
                            />
                          </div>
                        )}
                      </>
                    )}
                  </div>
                )}

                {(isCloudSeats || isThirdParty || hasQuotaProbe) && (
                  <div className="flex flex-wrap items-center justify-between gap-2 pt-1.5 border-t border-[var(--border)]">
                    <div className="flex items-center gap-1.5">
                      {isCloudSeats && (
                        <button
                          type="button"
                          data-testid="plans-open-cloud-seats"
                          onClick={() => (onOpenCloudSeats ? onOpenCloudSeats() : hostSdk.navigateToRoute("cloud-seats"))}
                          className="h-[26px] px-2.5 rounded-[7px] bg-[var(--accent-soft)] hover:brightness-95 text-[11px] font-semibold text-[var(--accent)] inline-flex items-center gap-1 cursor-pointer"
                        >
                          <span>查看我的坐席</span>
                          <ArrowRight className="h-3 w-3" />
                        </button>
                      )}
                      {hasQuotaProbe && (
                        <button
                          type="button"
                          data-testid={`probe-plan-quota-${plan.id}`}
                          disabled={probingId === plan.id}
                          onClick={() => void handleProbeQuota(plan)}
                          className="h-[25px] px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
                        >
                          <RefreshCw className={`h-3 w-3 ${probingId === plan.id ? "animate-spin" : ""}`} />
                          <span>查余额</span>
                        </button>
                      )}
                    </div>

                    {isThirdParty && (
                      <div className="flex items-center gap-1.5 ml-auto">
                        <button
                          type="button"
                          onClick={() => { setEditingPlan(plan); setActiveDraft(null); setEditorOpen(true); }}
                          className="h-[25px] px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11px] text-[var(--text-secondary)] inline-flex items-center gap-1 cursor-pointer"
                        >
                          <Edit3 className="h-3 w-3" />
                          <span>修改</span>
                        </button>
                        <button
                          type="button"
                          disabled={busyPlanId === plan.id}
                          onClick={() => void handleDeletePlan(plan)}
                          className={`h-[25px] px-2 rounded-[6px] border text-[11px] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50 ${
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
                )}
              </div>
            );
          })}
        </div>

        {/* Plain-Language Per-App Account Assignment */}
        <div
          data-testid="client-plan-routing-matrix"
          className="rounded-[12px] border border-[var(--border)] bg-[var(--bg-subtle)] p-3 flex flex-col gap-2.5 min-w-0"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <span className="h-6 w-6 rounded-[7px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
                <Sliders className="h-3.5 w-3.5" />
              </span>
              <div>
                <h2 className="text-[12.5px] font-semibold text-[var(--text-primary)]">
                  给单个软件指定不同账号
                </h2>
                <p className="text-[11px] text-[var(--text-muted)]">
                  一般不用改（默认全部使用「{defaultPlanTitle}」）；想让某个软件单独用自己的 Key 再选
                </p>
              </div>
            </div>

            <button
              type="button"
              onClick={() => setShowCliRouting((v) => !v)}
              className="h-[26px] px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11px] font-medium text-[var(--text-secondary)] inline-flex items-center gap-1 cursor-pointer"
            >
              <span>{showCliRouting ? "收起命令行工具" : "显示命令行工具"}</span>
              {showCliRouting ? <ChevronUp className="h-3 w-3" /> : <ChevronDown className="h-3 w-3" />}
            </button>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2">
            {visibleRoutingTargets.map((t) => {
              const bound = (t.isCli ? registry?.cliBindings[t.key] : registry?.clientBindings[t.key]) ?? "__default__";
              return (
                <label
                  key={t.key}
                  data-testid={`routing-card-${t.key}`}
                  className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 py-2 flex flex-col gap-1.5 min-w-0"
                >
                  <div className="flex items-center justify-between gap-1.5 min-w-0">
                    <div className="flex items-center gap-2 min-w-0">
                      <ClientTargetIcon clientId={t.key} size="sm" />
                      <span className="text-[12px] font-semibold text-[var(--text-primary)] truncate">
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
                    onChange={(e) => void handleBindClient(t.key, t.name, t.isCli, e.target.value)}
                    className="h-[28px] w-full rounded-[6px] border border-[var(--border)] bg-[var(--bg-canvas)] px-2 text-[11.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
                  >
                    <option value="__default__">跟随默认（{defaultPlanTitle}）</option>
                    {enabledPlans.map((p) => (
                      <option key={p.id} value={p.id}>
                        {friendlyPlanTitle(p)}
                      </option>
                    ))}
                  </select>
                </label>
              );
            })}
          </div>
        </div>
      </section>

      <UsageLedgerView plans={orderedPlans} loadingParent={loading} refreshSignal={ledgerRefresh} onNotify={notify} />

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
