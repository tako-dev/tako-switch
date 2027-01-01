import { useCallback, useEffect, useMemo, useState } from "react";
import { Check, ChevronRight, Plus, RefreshCw } from "lucide-react";
import type { AccountStatus, CloudSeatsSnapshot, GrowthSnapshot } from "../../lib/api";
import {
  isEnterpriseAccount,
  isTokenUnlimited,
  resolveEnterpriseRemainUsd,
} from "../../lib/growth";
import {
  planLedgerApi,
  type ComputePlan,
  type PlanQuotaStatus,
  type PlanRegistry,
  type ProposedPlanDraft,
} from "../../lib/planLedgerApi";
import { useHostSdk } from "../../sdk/hostSdk";
import { TakoBrandMark } from "../BrandIcons";
import { CloudSeatBrandMark } from "../CloudSeatBrandMark";
import { clampPct, resolvePurchasedSeats } from "../cloud-seat-format";
import { ClientTargetIcon } from "./PlanAndClientIcons";
import { PlanEditorModal } from "./PlanEditorModal";
import { ProviderPresetModal } from "./ProviderPresetModal";
import {
  ASSIGNABLE_CLIENTS,
  CleanProviderLogo,
  findPresetForPlan,
  type VendorPresetItem,
} from "./vendorPresets";

export interface PlansAndLedgerPanelProps {
  account?: AccountStatus;
  growthSummary?: GrowthSnapshot | null;
  cloudSeats?: CloudSeatsSnapshot | null;
  onOpenCloudSeats?: () => void;
  onOpenModelSquare?: () => void;
  onOpenRecharge?: () => void;
  onOAuthLogin?: () => void;
  onOpenDoctorImport?: () => void;
  incomingDraft?: ProposedPlanDraft | null;
  onConsumeIncomingDraft?: () => void;
  onNotify?: (msg: string) => void;
}

export function friendlyPlanTitle(plan: ComputePlan): string {
  if (plan.kind === "tako_payg") return "Tako 全模型引擎";
  if (plan.kind === "cloud_seats") return "Tako 云端包月坐席";
  if (plan.kind === "official") return "软件官方原版";
  return plan.name;
}

function fmtQuota(n: number): string {
  if (Math.abs(n) >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`;
  if (Math.abs(n) >= 1_000) return `${(n / 1_000).toFixed(1)}K`;
  return Number.isInteger(n) ? String(n) : n.toFixed(2);
}

function byokPlanSubtitle(plan: ComputePlan, quota?: PlanQuotaStatus): string {
  const parts: string[] = [];
  const preset = findPresetForPlan(plan.name, plan.baseUrl, plan.protocol);
  const hasDualChannel = Boolean(plan.anthropicBaseUrl || preset?.anthropicBaseUrl);
  if (hasDualChannel) {
    parts.push("原生 Anthropic + OpenAI 双通道");
  } else {
    try {
      const h = plan.baseUrl ? new URL(plan.baseUrl).host : "";
      if (h) parts.push(h);
    } catch {
      if (plan.baseUrl) parts.push(plan.baseUrl);
    }
  }

  if (quota && !quota.error && typeof quota.remaining === "number") {
    const sym = quota.currencyLabel === "CNY" ? "¥" : quota.currencyLabel === "USD" ? "$" : "";
    const tail = sym ? "" : ` ${quota.currencyLabel}`;
    parts.push(`余额 ${sym}${fmtQuota(quota.remaining)}${tail}`);
  }

  const tierModels = Array.from(
    new Set(
      [plan.sonnetModel, plan.opusModel, plan.haikuModel, ...(plan.models ?? [])]
        .map((m) => m?.trim())
        .filter((m): m is string => Boolean(m)),
    ),
  );
  if (plan.sonnetModel || plan.haikuModel || plan.opusModel) {
    parts.push(`三档对位 (${tierModels.slice(0, 2).join(" / ")})`);
  } else if (tierModels.length > 0) {
    parts.push(`已提供 ${tierModels.slice(0, 2).join(" / ")}`);
  } else if (plan.defaultUpstreamModel) {
    parts.push(plan.defaultUpstreamModel);
  }
  return parts.join(" · ") || "已加密保存在本机";
}

const DESKTOP_GUARD_LABELS: ReadonlyArray<{ key: string; label: string }> = [
  { key: "claude", label: "Claude Desktop" },
  { key: "codex", label: "Codex" },
  { key: "antigravity", label: "Antigravity" },
  { key: "workbuddy", label: "WorkBuddy" },
];

export function PlansAndLedgerPanel({
  account,
  growthSummary,
  cloudSeats,
  onOpenCloudSeats,
  onOpenModelSquare,
  onOpenRecharge,
  onOAuthLogin,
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

  const takoPlan = useMemo(
    () => orderedPlans.find((p) => p.kind === "tako_payg") ?? null,
    [orderedPlans],
  );
  const cloudSeatsPlan = useMemo(
    () => orderedPlans.find((p) => p.kind === "cloud_seats") ?? null,
    [orderedPlans],
  );
  const officialPlan = useMemo(
    () => orderedPlans.find((p) => p.kind === "official") ?? null,
    [orderedPlans],
  );
  const thirdPartyPlans = useMemo(
    () => orderedPlans.filter((p) => p.kind === "third_party_token_plan"),
    [orderedPlans],
  );

  // Explicit (direct) assignments for 3rd-party BYOK plans
  const explicitAssignedByPlanId = useMemo(() => {
    const map = new Map<string, Array<{ key: string; shortLabel: string }>>();
    if (!registry) return map;
    for (const c of ASSIGNABLE_CLIENTS) {
      const bound = c.isCli ? registry.cliBindings[c.key] : registry.clientBindings[c.key];
      if (!bound) continue;
      const list = map.get(bound) ?? [];
      list.push({ key: c.key, shortLabel: c.shortLabel });
      map.set(bound, list);
    }
    return map;
  }, [registry]);

  const takoGuardedApps = useMemo(() => {
    if (!registry || !takoPlan) return ["Claude Desktop", "Codex", "Antigravity", "WorkBuddy"];
    const names: string[] = [];
    for (const item of DESKTOP_GUARD_LABELS) {
      const bound = registry.clientBindings[item.key] || registry.defaultPlanId;
      if (bound === takoPlan.id || (cloudSeatsPlan && bound === cloudSeatsPlan.id)) {
        names.push(item.label);
      }
    }
    return names;
  }, [registry, takoPlan, cloudSeatsPlan]);

  // Wallet balance display
  const isEnterprise = isEnterpriseAccount(account, growthSummary);
  const unlimited = isEnterprise && isTokenUnlimited(account, growthSummary?.usage);
  const remainUsd = isEnterprise
    ? resolveEnterpriseRemainUsd(account, growthSummary?.usage)
    : account?.walletRemainUsd;
  const walletText = !account?.loggedIn
    ? "免配置即享"
    : unlimited
      ? "无限额畅用"
      : typeof remainUsd === "number"
        ? `$${remainUsd.toFixed(2)}`
        : "$0.00";

  // Cloud seats live dual-track percentages
  const purchasedSeats = cloudSeats ? resolvePurchasedSeats(cloudSeats) : 0;
  const seatSummary = cloudSeats?.mySummary;
  const geminiPct = clampPct(
    seatSummary?.combinedQuota?.geminiUsable7dPct ??
      seatSummary?.combinedQuota?.geminiUsable5hPct ??
      seatSummary?.usable7dPct ??
      (purchasedSeats > 0 ? 100 : 0),
  );
  const claudePct = clampPct(
    seatSummary?.combinedQuota?.claudeUsable7dPct ??
      seatSummary?.combinedQuota?.claudeUsable5hPct ??
      seatSummary?.usable7dPct ??
      (purchasedSeats > 0 ? 100 : 0),
  );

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
      if (found) notify(`默认总底座已切换为「${friendlyPlanTitle(found)}」`);
    } catch (err) {
      notify(`切换失败：${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const isTakoDefault = !takoPlan || registry?.defaultPlanId === takoPlan.id;

  return (
    <div
      data-testid="plans-and-ledger-panel"
      className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] py-[var(--density-page-py)] flex flex-col gap-[var(--density-section-gap)] overflow-x-hidden min-w-0"
    >
      {error && (
        <div className="rounded-[10px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3.5 py-2 text-[12px] text-[var(--danger)]">
          读取算力与密钥配置失败：{error}
        </div>
      )}

      {/* ==================== TOP HERO STAGE: TAKO DUAL CROWN ENGINES (True 50/50 Split) ==================== */}
      <section
        data-testid="tako-crown-hero-stage"
        className="grid grid-cols-1 min-[780px]:grid-cols-2 gap-3 min-w-0"
      >
        {/* Left Crown Card: Tako All-Model Engine (#1 Default Base) */}
        <article
          data-testid={`plan-card-${takoPlan?.id ?? "tako-default"}`}
          className="rounded-[14px] border border-[var(--accent-border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] p-4 flex flex-col justify-between gap-3.5 min-w-0 relative overflow-hidden"
          style={{
            background:
              "linear-gradient(138deg, var(--bg-card) 58%, var(--accent-soft) 100%)",
          }}
        >
          <div className="flex items-start justify-between gap-2.5 min-w-0">
            <div className="flex items-center gap-3.5 min-w-0">
              <TakoBrandMark className="h-9 w-9 rounded-[9px] shrink-0" />
              <div className="min-w-0">
                <div className="flex items-center gap-2 flex-wrap">
                  <h2 className="text-[15px] font-bold tracking-[-0.015em] text-[var(--text-primary)]">
                    Tako 全模型引擎
                  </h2>
                  {isTakoDefault ? (
                    <span className="text-[10.5px] font-bold px-2 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent-border)] shrink-0">
                      默认总底座
                    </span>
                  ) : (
                    takoPlan && (
                      <button
                        type="button"
                        onClick={() => void handleChangeDefaultPlan(takoPlan.id)}
                        className="text-[10.5px] font-semibold px-2 py-0.5 rounded-full border border-[var(--accent-border)] bg-[var(--bg-card)] text-[var(--accent)] hover:bg-[var(--accent)] hover:text-white transition cursor-pointer shrink-0"
                      >
                        恢复为默认总底座
                      </button>
                    )
                  )}
                </div>
                <p className="text-[12px] text-[var(--text-secondary)] truncate mt-0.5">
                  免配任何 Key · 40+ 全球顶配模型与超级 MCP 即开即用
                </p>
              </div>
            </div>
          </div>

          <div className="flex items-end justify-between gap-3 pt-0.5 flex-wrap">
            <div>
              <div className="text-[11.5px] font-medium text-[var(--text-muted)]">
                {account?.loggedIn ? "当前可用钱包余额" : "Tako 官方顶配算力"}
              </div>
              <div className="text-[25px] leading-tight font-extrabold tracking-[-0.03em] text-[var(--text-primary)] tabular-nums">
                {walletText}
              </div>
            </div>

            <div className="flex items-center gap-2 shrink-0">
              <button
                type="button"
                data-testid="plans-open-model-square"
                onClick={() => {
                  if (onOpenModelSquare) onOpenModelSquare();
                  else hostSdk.navigateToRoute("model-square");
                }}
                className="h-[30px] px-3 rounded-[8px] border border-[var(--border-strong)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-semibold text-[var(--text-primary)] transition cursor-pointer"
              >
                模型广场
              </button>

              {account?.loggedIn ? (
                !isEnterprise && (
                  <button
                    type="button"
                    data-testid="plans-hero-recharge"
                    onClick={() => {
                      if (onOpenRecharge) onOpenRecharge();
                      else hostSdk.navigateToRoute("growth");
                    }}
                    className="tako-btn-press h-[30px] px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold transition cursor-pointer"
                  >
                    立即充值
                  </button>
                )
              ) : (
                <button
                  type="button"
                  data-testid="plans-hero-login"
                  onClick={() => onOAuthLogin?.()}
                  className="tako-btn-press h-[30px] px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold transition cursor-pointer"
                >
                  一键登录
                </button>
              )}
            </div>
          </div>

          <div className="pt-2.5 border-t border-[var(--border)]/70 h-[30px] flex items-center justify-between gap-2 text-[11.5px] text-[var(--text-secondary)] min-w-0">
            <span className="truncate">
              当前主力守护：
              <b className="font-semibold text-[var(--text-primary)]">
                {takoGuardedApps.length > 0
                  ? takoGuardedApps.join(" · ")
                  : "可随时在启动台一键切回 Tako"}
              </b>
            </span>
            <span className="font-mono text-[11px] text-[var(--text-muted)] shrink-0">
              {account?.maskedKey || takoPlan?.maskedKey || "官方安全通道"}
            </span>
          </div>
        </article>

        {/* Right Crown Card: Tako Cloud Monthly Seats */}
        <article
          data-testid={`plan-card-${cloudSeatsPlan?.id ?? "cloud-seats"}`}
          className="rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] p-4 flex flex-col justify-between gap-3.5 min-w-0 relative overflow-hidden"
        >
          <div className="flex items-start justify-between gap-2.5 min-w-0">
            <div className="flex items-center gap-3.5 min-w-0">
              <CloudSeatBrandMark className="h-9 w-9 rounded-[9px] shrink-0" />
              <div className="min-w-0">
                <div className="flex items-center gap-2 flex-wrap">
                  <h2 className="text-[15px] font-bold tracking-[-0.015em] text-[var(--text-primary)]">
                    Tako 云端包月坐席
                  </h2>
                  <span className="text-[10.5px] font-bold px-2 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] shrink-0">
                    {purchasedSeats > 0 ? `${purchasedSeats}x 专属在线` : "双轨包月"}
                  </span>
                </div>
                <p className="text-[12px] text-[var(--text-secondary)] truncate mt-0.5">
                  重度编码包月畅刷，不扣左方钱包余额
                </p>
              </div>
            </div>

            <button
              type="button"
              data-testid="plans-open-cloud-seats"
              onClick={() => {
                if (onOpenCloudSeats) onOpenCloudSeats();
                else hostSdk.navigateToRoute("cloud-seats");
              }}
              className="tako-btn-press h-[30px] px-3 rounded-[8px] border border-[var(--border-strong)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--accent-border)] text-[var(--text-primary)] text-[12px] font-semibold shrink-0 transition cursor-pointer"
            >
              {purchasedSeats > 0 ? "席位详情" : "了解席位"}
            </button>
          </div>

          <div className="grid grid-cols-2 gap-2.5">
            <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 px-3 py-2">
              <div className="flex items-center justify-between text-[11.5px] font-semibold text-[var(--text-primary)] tabular-nums">
                <span>Gemini 轨</span>
                <span>{purchasedSeats > 0 ? `${Math.round(geminiPct)}%` : "5h / 周回满"}</span>
              </div>
              <div className="h-[5px] w-full rounded-full bg-[var(--border)] mt-1.5 overflow-hidden">
                <div
                  className="h-full rounded-full bg-[var(--accent)] transition-all"
                  style={{ width: `${purchasedSeats > 0 ? Math.max(6, geminiPct) : 100}%`, opacity: purchasedSeats > 0 ? 1 : 0.35 }}
                />
              </div>
            </div>

            <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 px-3 py-2">
              <div className="flex items-center justify-between text-[11.5px] font-semibold text-[var(--text-primary)] tabular-nums">
                <span>Claude 轨</span>
                <span>{purchasedSeats > 0 ? `${Math.round(claudePct)}%` : "独立专属池"}</span>
              </div>
              <div className="h-[5px] w-full rounded-full bg-[var(--border)] mt-1.5 overflow-hidden">
                <div
                  className="h-full rounded-full bg-[var(--accent)] transition-all"
                  style={{ width: `${purchasedSeats > 0 ? Math.max(6, claudePct) : 100}%`, opacity: purchasedSeats > 0 ? 1 : 0.35 }}
                />
              </div>
            </div>
          </div>

          <div className="pt-2.5 border-t border-[var(--border)]/70 h-[30px] flex items-center gap-1.5 text-[11.5px] font-medium text-[var(--text-secondary)] min-w-0">
            <Check className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
            <span className="truncate">
              席位窗口冷却时自动由 Tako 钱包无感接力，写代码不断流
            </span>
          </div>
        </article>
      </section>

      {/* ==================== SECONDARY SECTION: SUBORDINATE BYOK ADD-ONS ==================== */}
      <div className="flex flex-wrap items-center justify-between gap-2 pt-1 min-w-0">
        <div className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5 min-w-0">
          <h3 className="text-[13.5px] font-bold text-[var(--text-primary)]">
            自带第三方密钥（补充外挂）
          </h3>
          <span className="text-[12px] text-[var(--text-muted)]">
            默认仅将模型追加进各软件菜单按需选用，不抢占 Tako 主力配置
          </span>
        </div>

        <div className="flex items-center gap-3 shrink-0 text-[12.5px]">
          <button
            type="button"
            data-testid="open-smart-paste-modal"
            onClick={() => {
              setPresetInitialMode("paste");
              setPresetModalOpen(true);
            }}
            className="font-semibold text-[var(--accent)] hover:underline cursor-pointer"
          >
            粘贴文档智能导入...
          </button>

          <button
            type="button"
            data-testid="open-add-plan-modal"
            onClick={() => {
              setPresetInitialMode("presets");
              setPresetModalOpen(true);
            }}
            className="h-[30px] px-3 rounded-[8px] border border-[var(--border-strong)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-semibold text-[var(--text-primary)] inline-flex items-center gap-1 shadow-[var(--shadow-card)] transition cursor-pointer"
          >
            <Plus className="h-3.5 w-3.5" />
            <span>添加自带密钥</span>
          </button>
        </div>
      </div>

      <section
        data-testid="plans-wallet-section"
        className="rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] divide-y divide-[var(--border)] overflow-hidden min-w-0"
      >
        {thirdPartyPlans.length === 0 ? (
          <div className="px-5 py-5 flex flex-wrap items-center justify-between gap-3 text-[12.5px] text-[var(--text-muted)]">
            <span>
              暂未添加自带第三方密钥 · Tako 官方引擎已默认守护所有客户端，有厂商包月卡或私有 Key 时可按需外挂。
            </span>
            <button
              type="button"
              onClick={() => {
                setPresetInitialMode("presets");
                setPresetModalOpen(true);
              }}
              className="text-[12px] font-semibold text-[var(--accent)] hover:underline shrink-0 cursor-pointer"
            >
              浏览支持的厂商预设 ›
            </button>
          </div>
        ) : (
          thirdPartyPlans.map((plan) => {
            const hasQuotaProbe = plan.quotaTracker.mode !== "none";
            const quota = quotaMap[plan.id];
            const assignedList = explicitAssignedByPlanId.get(plan.id) ?? [];
            const firstAssigned = assignedList[0];

            return (
              <div
                key={plan.id}
                data-testid={`plan-card-${plan.id}`}
                role="button"
                tabIndex={0}
                onClick={() => {
                  setEditingPlan(plan);
                  setSelectedPreset(null);
                  setActiveDraft(null);
                  setEditorOpen(true);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    setEditingPlan(plan);
                    setSelectedPreset(null);
                    setActiveDraft(null);
                    setEditorOpen(true);
                  }
                }}
                className="group px-4 py-3 flex flex-wrap sm:flex-nowrap items-center justify-between gap-3 hover:bg-[var(--bg-subtle)]/55 transition-colors cursor-pointer min-w-0"
              >
                <div className="flex items-center gap-3.5 min-w-0">
                  <span className="h-9 w-9 rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 inline-flex items-center justify-center shrink-0">
                    <CleanProviderLogo
                      kind={plan.kind}
                      name={plan.name}
                      baseUrl={plan.baseUrl}
                      protocol={plan.protocol}
                      className="h-5 w-5"
                    />
                  </span>
                  <div className="min-w-0">
                    <div className="flex items-center gap-2 min-w-0">
                      <span className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                        {plan.name}
                      </span>
                    </div>
                    <div className="text-[12px] text-[var(--text-muted)] truncate mt-0.5">
                      {byokPlanSubtitle(plan, quota)}
                    </div>
                  </div>
                </div>

                <div className="flex items-center gap-2.5 shrink-0 ml-auto">
                  {firstAssigned ? (
                    <span className="h-[25px] px-2.5 rounded-[7px] bg-[var(--accent-soft)] text-[var(--accent)] text-[11px] font-semibold inline-flex items-center gap-1.5">
                      <ClientTargetIcon clientId={firstAssigned.key} size="xs" />
                      <span>
                        已设为 {firstAssigned.shortLabel}
                        {assignedList.length > 1 ? ` 等 ${assignedList.length} 项` : ""} 默认
                      </span>
                    </span>
                  ) : (
                    <span className="h-[25px] px-2.5 rounded-[7px] bg-[var(--bg-subtle)] text-[var(--text-secondary)] text-[11px] font-semibold inline-flex items-center">
                      {plan.appendToMenus === false ? "仅按需备用" : "仅追加至软件模型菜单"}
                    </span>
                  )}

                  {hasQuotaProbe && (
                    <button
                      type="button"
                      data-testid={`probe-plan-quota-${plan.id}`}
                      disabled={probingId === plan.id}
                      onClick={(e) => void handleProbeQuota(e, plan)}
                      title="刷新余额"
                      className="h-[25px] px-2 rounded-[6px] bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[11px] font-medium text-[var(--text-secondary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
                    >
                      <RefreshCw
                        className={`h-3 w-3 ${probingId === plan.id ? "animate-spin" : ""}`}
                      />
                      <span>查余额</span>
                    </button>
                  )}

                  <span className="w-[104px] hidden min-[600px]:inline-flex items-center justify-start gap-1.5 font-mono text-[12px] text-[var(--text-secondary)] truncate">
                    <span className="h-1.5 w-1.5 rounded-full bg-[var(--success)] shrink-0" />
                    <span className="truncate">{plan.maskedKey || "已保存"}</span>
                  </span>

                  <span className="text-[12px] font-semibold text-[var(--accent)] inline-flex items-center gap-0.5 shrink-0">
                    <span>客户端映射</span>
                    <ChevronRight className="h-3.5 w-3.5" />
                  </span>
                </div>
              </div>
            );
          })
        )}
      </section>

      {/* Subtle footnote keeping official direct-mode visibility without cluttering the Tako hero stage */}
      {officialPlan && (
        <div
          data-testid={`plan-card-${officialPlan.id}`}
          className="flex flex-wrap items-center justify-between gap-2 px-1 text-[11.5px] text-[var(--text-muted)]"
        >
          <span className="inline-flex items-center gap-1.5">
            <CleanProviderLogo kind="official" className="h-4 w-4" />
            <span>
              所有客户端均只连本地网关 <code className="font-mono">127.0.0.1:18419</code>；若某款软件想暂停接管恢复官方原版，可在启动台该软件行内一键切换。
            </span>
          </span>
        </div>
      )}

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
