import { useEffect, useMemo, useState, type FormEvent } from "react";
import {
  AlertTriangle,
  ArrowLeftRight,
  Eye,
  EyeOff,
  Gauge,
  Globe,
  KeyRound,
  Plus,
  ShieldCheck,
  Tag,
  Trash2,
  Workflow,
  X,
} from "lucide-react";
import {
  planLedgerApi,
  type BudgetWindowKind,
  type ComputePlan,
  type ProposedPlanDraft,
  type ProtocolDialect,
  type QuotaTrackerSpec,
  type UpsertPlanInput,
} from "../../lib/planLedgerApi";
import { useHostSdk } from "../../sdk/hostSdk";
import { ComputePlanBrandIcon } from "./PlanAndClientIcons";

export interface PlanEditorModalProps {
  open: boolean;
  editingPlan?: ComputePlan | null;
  draft?: ProposedPlanDraft | null;
  onClose: () => void;
  onSaved: (plan: ComputePlan) => void;
  onNotify?: (msg: string) => void;
}

interface MappingRow { id: string; pattern: string; upstream: string; }
type QuotaMode = "none" | "http_probe" | "local_budget";

const FIELD_CLS =
  "h-[34px] rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] px-2.5 text-[12.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]";
const SMALL_INPUT_CLS =
  "h-[30px] rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] px-2 text-[11.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]";

const PROTOCOL_OPTIONS: { value: ProtocolDialect; label: string }[] = [
  { value: "open_ai_chat", label: "OpenAI 通用对话 (/chat/completions)" },
  { value: "open_ai_responses", label: "OpenAI Responses (/responses)" },
  { value: "anthropic_messages", label: "Anthropic Claude 协议 (/messages)" },
  { value: "gemini_native", label: "Google Gemini 原生协议" },
];

const BUDGET_WINDOWS: { value: BudgetWindowKind; label: string }[] = [
  { value: "rolling5h", label: "滑动 5 小时 (5h)" },
  { value: "daily", label: "每日周期 (Daily)" },
  { value: "weekly", label: "每周周期 (Weekly)" },
  { value: "monthly30d", label: "30 天月度 (Monthly)" },
];

function recordToRows(mappings?: Record<string, string>): MappingRow[] {
  return Object.entries(mappings ?? {}).map(([pattern, upstream], idx) => ({
    id: `row-${idx}-${pattern}`,
    pattern,
    upstream,
  }));
}

function getBaseUrlHint(raw: string): { text: string; suggested: string } | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const endpointRe = /(\/v1)?\/(chat\/completions|responses|messages|models)\/?$/i;
  if (endpointRe.test(trimmed)) {
    return {
      text: "检测到末尾带有具体接口路径，建议只保留根地址，后续路径会自动补齐。",
      suggested: trimmed.replace(endpointRe, "").replace(/\/+$/, ""),
    };
  }
  if (/\/v1\/?$/i.test(trimmed)) {
    return {
      text: "检测到末尾含 /v1，可一键移除避免路径重复拼接。",
      suggested: trimmed.replace(/\/v1\/?$/i, "").replace(/\/+$/, ""),
    };
  }
  return null;
}

export function PlanEditorModal({
  open,
  editingPlan,
  draft,
  onClose,
  onSaved,
  onNotify,
}: PlanEditorModalProps) {
  const hostSdk = useHostSdk();
  const notify = onNotify ?? hostSdk.notify;

  const [name, setName] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [protocol, setProtocol] = useState<ProtocolDialect>("open_ai_chat");
  const [rawApiKey, setRawApiKey] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [existingSecretHandle, setExistingSecretHandle] = useState<string | null>(null);
  const [maskedKeyPreview, setMaskedKeyPreview] = useState("");
  const [rows, setRows] = useState<MappingRow[]>([]);
  const [defaultUpstreamModel, setDefaultUpstreamModel] = useState("");

  const [quotaMode, setQuotaMode] = useState<QuotaMode>("none");
  const [probeEndpoint, setProbeEndpoint] = useState("/v1/dashboard/billing/credit_grants");
  const [probeRemainPath, setProbeRemainPath] = useState("total_available");
  const [probeTotalPath, setProbeTotalPath] = useState("total_granted");
  const [probeCurrency, setProbeCurrency] = useState("USD");

  const [budgetWindow, setBudgetWindow] = useState<BudgetWindowKind>("rolling5h");
  const [budgetMaxTokens, setBudgetMaxTokens] = useState("");
  const [budgetMaxRequests, setBudgetMaxRequests] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setError(null);
    setRawApiKey("");
    setShowKey(false);

    const loadQuota = (spec?: QuotaTrackerSpec) => {
      if (!spec || spec.mode === "none") { setQuotaMode("none"); return; }
      if (spec.mode === "http_probe") {
        setQuotaMode("http_probe");
        setProbeEndpoint(spec.endpoint_path || "");
        setProbeRemainPath(spec.remain_json_path || "");
        setProbeTotalPath(spec.total_json_path ?? "");
        setProbeCurrency(spec.currency_label || "USD");
        return;
      }
      setQuotaMode("local_budget");
      setBudgetWindow(spec.window || "rolling5h");
      setBudgetMaxTokens(typeof spec.max_total_tokens === "number" ? String(spec.max_total_tokens) : "");
      setBudgetMaxRequests(typeof spec.max_requests === "number" ? String(spec.max_requests) : "");
    };

    if (editingPlan) {
      setName(editingPlan.name);
      setBaseUrl(editingPlan.baseUrl);
      setProtocol(editingPlan.protocol);
      setExistingSecretHandle(editingPlan.secretHandle || null);
      setMaskedKeyPreview(editingPlan.maskedKey || "");
      setRows(recordToRows(editingPlan.modelMappings));
      setDefaultUpstreamModel(editingPlan.defaultUpstreamModel ?? "");
      loadQuota(editingPlan.quotaTracker);
      return;
    }
    if (draft) {
      setName(draft.name || "第三方算力套餐");
      setBaseUrl(draft.baseUrl || "");
      setProtocol(draft.protocol || "open_ai_chat");
      setExistingSecretHandle(draft.secretHandle ?? null);
      setMaskedKeyPreview(draft.maskedKey || "");
      setRows(recordToRows(draft.recommendedMappings));
      setDefaultUpstreamModel(draft.discoveredModels[0] ?? "");
      loadQuota(draft.quotaTracker);
      return;
    }
    setName(""); setBaseUrl(""); setProtocol("open_ai_chat");
    setExistingSecretHandle(null); setMaskedKeyPreview("");
    setRows([]); setDefaultUpstreamModel(""); setQuotaMode("none");
    setProbeEndpoint("/v1/dashboard/billing/credit_grants");
    setProbeRemainPath("total_available"); setProbeTotalPath("total_granted"); setProbeCurrency("USD");
    setBudgetWindow("rolling5h"); setBudgetMaxTokens(""); setBudgetMaxRequests("");
  }, [open, editingPlan, draft]);

  const urlHint = useMemo(() => getBaseUrlHint(baseUrl), [baseUrl]);
  if (!open) return null;

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const cleanName = name.trim();
    const cleanUrl = baseUrl.trim();
    if (!cleanName) { setError("请填写套餐名称"); return; }
    if (!/^https?:\/\//i.test(cleanUrl)) { setError("接口地址必须以 https:// 或 http:// 开头"); return; }

    const modelMappings: Record<string, string> = {};
    for (const r of rows) {
      if (r.pattern.trim() && r.upstream.trim()) modelMappings[r.pattern.trim()] = r.upstream.trim();
    }

    let quotaTracker: QuotaTrackerSpec = { mode: "none" };
    if (quotaMode === "http_probe") {
      if (!probeEndpoint.trim() || !probeRemainPath.trim()) {
        setError("自动余额查询模式需要填写余额接口路径与字段路径");
        return;
      }
      quotaTracker = {
        mode: "http_probe",
        endpoint_path: probeEndpoint.trim(),
        remain_json_path: probeRemainPath.trim(),
        total_json_path: probeTotalPath.trim() || null,
        currency_label: probeCurrency.trim() || "USD",
      };
    } else if (quotaMode === "local_budget") {
      const maxTok = Number(budgetMaxTokens);
      const maxReq = Number(budgetMaxRequests);
      quotaTracker = {
        mode: "local_budget",
        window: budgetWindow,
        max_total_tokens: budgetMaxTokens.trim() && Number.isFinite(maxTok) && maxTok > 0 ? Math.round(maxTok) : null,
        max_requests: budgetMaxRequests.trim() && Number.isFinite(maxReq) && maxReq > 0 ? Math.round(maxReq) : null,
      };
    }

    const input: UpsertPlanInput = {
      id: editingPlan?.id ?? draft?.existingPlanId ?? null,
      name: cleanName,
      kind: editingPlan?.kind ?? "third_party_token_plan",
      protocol,
      baseUrl: cleanUrl,
      rawApiKey: rawApiKey.trim() || null,
      existingSecretHandle,
      modelMappings,
      defaultUpstreamModel: defaultUpstreamModel.trim() || null,
      quotaTracker,
      enabled: editingPlan?.enabled ?? true,
    };

    setSaving(true);
    setError(null);
    try {
      const saved = await planLedgerApi.upsertComputePlan(input);
      notify(`已保存算力套餐：${saved.name}`);
      onSaved(saved);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div data-testid="plan-editor-modal" className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--backdrop)] p-3" role="dialog" aria-modal="true">
      <div className="w-full max-w-[580px] max-h-[90vh] flex flex-col rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden">
        <div className="flex items-center justify-between px-4 py-3 border-b border-[var(--border)]">
          <div className="flex items-center gap-2.5">
            <ComputePlanBrandIcon
              kind={editingPlan?.kind ?? "third_party_token_plan"}
              protocol={protocol}
              name={name}
              baseUrl={baseUrl}
              size="md"
            />
            <h2 className="text-[14px] font-semibold text-[var(--text-primary)]">
              {editingPlan
                ? `编辑套餐 · ${editingPlan.name}`
                : draft?.existingPlanId
                  ? `微调套餐 · ${draft.name}`
                  : draft
                    ? "确认导入第三方算力套餐"
                    : "导入第三方算力套餐"}
            </h2>
          </div>
          <button type="button" onClick={onClose} className="h-7 w-7 rounded-[7px] inline-flex items-center justify-center text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] cursor-pointer">
            <X className="h-4 w-4" />
          </button>
        </div>

        <form onSubmit={(e) => void handleSubmit(e)} className="flex-1 overflow-y-auto px-4 py-3.5 flex flex-col gap-3">
          {draft && (
            <div className="rounded-[9px] border border-[var(--accent-border)] bg-[var(--accent-soft)] px-3 py-2 text-[11.5px] text-[var(--accent)] flex flex-wrap items-center justify-between gap-2">
              <span>已由智能助手自动填好参数{draft.probeVerified ? "（接口已测通）" : ""}</span>
              {draft.discoveredModels.length > 0 && <span className="text-[11px]">发现 {draft.discoveredModels.length} 个可用模型</span>}
            </div>
          )}

          {error && (
            <div className="rounded-[8px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3 py-2 text-[12px] text-[var(--danger)]">{error}</div>
          )}

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <label className="flex flex-col gap-1">
              <span className="inline-flex items-center gap-1.5 text-[11.5px] font-medium text-[var(--text-secondary)]">
                <Tag className="h-3.5 w-3.5 text-[var(--accent)]" />
                <span>套餐名称</span>
              </span>
              <input type="text" data-testid="plan-input-name" value={name} onChange={(e) => setName(e.target.value)} placeholder="如：DeepSeek 包月 / OpenRouter" className={FIELD_CLS} />
            </label>
            <label className="flex flex-col gap-1">
              <span className="inline-flex items-center gap-1.5 text-[11.5px] font-medium text-[var(--text-secondary)]">
                <Workflow className="h-3.5 w-3.5 text-[var(--accent)]" />
                <span>接口协议类型</span>
              </span>
              <select data-testid="plan-select-protocol" value={protocol} onChange={(e) => setProtocol(e.target.value as ProtocolDialect)} className={FIELD_CLS}>
                {PROTOCOL_OPTIONS.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
              </select>
            </label>
          </div>

          <div className="flex flex-col gap-1">
            <span className="inline-flex items-center gap-1.5 text-[11.5px] font-medium text-[var(--text-secondary)]">
              <Globe className="h-3.5 w-3.5 text-[var(--accent)]" />
              <span>服务商接口地址 (Base URL)</span>
            </span>
            <input type="text" data-testid="plan-input-baseurl" value={baseUrl} onChange={(e) => setBaseUrl(e.target.value)} placeholder="https://api.example.com" className={`${FIELD_CLS} font-mono`} />
            {urlHint && (
              <div className="mt-1 rounded-[7px] border border-[var(--warning-border)] bg-[var(--warning-soft)] px-2.5 py-1.5 text-[11px] text-[var(--warning)] flex flex-wrap items-center justify-between gap-2">
                <span className="inline-flex items-center gap-1"><AlertTriangle className="h-3.5 w-3.5 shrink-0" />{urlHint.text}</span>
                <button type="button" onClick={() => setBaseUrl(urlHint.suggested)} className="px-2 py-0.5 rounded-[5px] border border-[var(--warning-border)] bg-[var(--bg-card)] text-[11px] font-medium cursor-pointer">
                  改为 {urlHint.suggested}
                </button>
              </div>
            )}
          </div>

          <div className="flex flex-col gap-1">
            <div className="flex items-center justify-between">
              <span className="inline-flex items-center gap-1.5 text-[11.5px] font-medium text-[var(--text-secondary)]">
                <KeyRound className="h-3.5 w-3.5 text-[var(--accent)]" />
                <span>API Key（仅安全保存在本机）</span>
              </span>
              {existingSecretHandle && (
                <span className="inline-flex items-center gap-1 text-[10.5px] text-[var(--success)] font-mono">
                  <ShieldCheck className="h-3 w-3" />已保存 {maskedKeyPreview || "****"}
                </span>
              )}
            </div>
            <div className="relative flex items-center">
              <input
                type={showKey ? "text" : "password"}
                data-testid="plan-input-apikey"
                value={rawApiKey}
                onChange={(e) => setRawApiKey(e.target.value)}
                placeholder={existingSecretHandle ? "留空则继续使用已保存的密钥，填入新值将覆盖" : "sk-..."}
                className={`${FIELD_CLS} w-full pr-9 font-mono`}
              />
              <button type="button" onClick={() => setShowKey((s) => !s)} className="absolute right-2 text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer" aria-label="切换密钥可见性">
                {showKey ? <EyeOff className="h-4 w-4" /> : <Eye className="h-4 w-4" />}
              </button>
            </div>
          </div>

          {/* Model Mapping Table */}
          <div data-testid="plan-model-mappings" className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)] p-3 flex flex-col gap-2">
            <div className="flex items-center justify-between">
              <span className="inline-flex items-center gap-1.5 text-[12px] font-semibold text-[var(--text-primary)]">
                <ArrowLeftRight className="h-3.5 w-3.5 text-[var(--accent)]" />
                <span>模型名称映射（可选）</span>
              </span>
              <button
                type="button"
                onClick={() => setRows((prev) => [...prev, { id: `row-${Date.now()}-${prev.length}`, pattern: "", upstream: "" }])}
                className="h-[24px] px-2 rounded-[6px] border border-[var(--accent-border)] bg-[var(--accent-soft)] text-[11px] font-medium text-[var(--accent)] inline-flex items-center gap-1 cursor-pointer"
              >
                <Plus className="h-3 w-3" /><span>添加映射</span>
              </button>
            </div>
            {rows.length === 0 ? (
              <div className="text-[11px] text-[var(--text-muted)]">不填则直接按客户端请求的模型名发送；支持通配符如 <code className="font-mono">claude-*</code>。</div>
            ) : (
              <div className="flex flex-col gap-1.5">
                {rows.map((row) => (
                  <div key={row.id} className="grid grid-cols-[1fr_1fr_auto] gap-1.5 items-center">
                    <input
                      type="text"
                      value={row.pattern}
                      onChange={(e) => setRows((p) => p.map((r) => (r.id === row.id ? { ...r, pattern: e.target.value } : r)))}
                      placeholder="入站匹配 (如 claude-*)"
                      className={`${SMALL_INPUT_CLS} font-mono`}
                    />
                    <input
                      type="text"
                      value={row.upstream}
                      onChange={(e) => setRows((p) => p.map((r) => (r.id === row.id ? { ...r, upstream: e.target.value } : r)))}
                      placeholder="上游真实模型 ID"
                      className={`${SMALL_INPUT_CLS} font-mono`}
                    />
                    <button type="button" onClick={() => setRows((p) => p.filter((r) => r.id !== row.id))} className="h-[30px] w-[30px] rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-muted)] hover:text-[var(--danger)] inline-flex items-center justify-center cursor-pointer">
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                ))}
              </div>
            )}
            <label className="flex flex-col gap-1 pt-1">
              <span className="text-[11px] text-[var(--text-muted)]">默认兜底模型（可选）</span>
              <input type="text" value={defaultUpstreamModel} onChange={(e) => setDefaultUpstreamModel(e.target.value)} placeholder="未命中映射时统一改写到此模型，留空则原样发送" className={`${SMALL_INPUT_CLS} font-mono`} />
            </label>
          </div>

          {/* Dual-mode Quota Tracker */}
          <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)] p-3 flex flex-col gap-2">
            <label className="flex flex-col gap-1">
              <span className="inline-flex items-center gap-1.5 text-[12px] font-semibold text-[var(--text-primary)]">
                <Gauge className="h-3.5 w-3.5 text-[var(--accent)]" />
                <span>剩余额度显示方式</span>
              </span>
              <select data-testid="plan-quota-mode" value={quotaMode} onChange={(e) => setQuotaMode(e.target.value as QuotaMode)} className={`${SMALL_INPUT_CLS} h-[32px]`}>
                <option value="none">不追踪剩余额度</option>
                <option value="http_probe">自动从服务商接口查询余额</option>
                <option value="local_budget">按本地周期预算上限估算</option>
              </select>
            </label>

            {quotaMode === "http_probe" && (
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
                <input type="text" value={probeEndpoint} onChange={(e) => setProbeEndpoint(e.target.value)} placeholder="余额接口路径 (如 /v1/dashboard/billing)" className={`${SMALL_INPUT_CLS} font-mono`} />
                <input type="text" value={probeRemainPath} onChange={(e) => setProbeRemainPath(e.target.value)} placeholder="余额字段 (如 data.remain)" className={`${SMALL_INPUT_CLS} font-mono`} />
                <input type="text" value={probeTotalPath} onChange={(e) => setProbeTotalPath(e.target.value)} placeholder="总额字段 (可选)" className={`${SMALL_INPUT_CLS} font-mono`} />
                <input type="text" value={probeCurrency} onChange={(e) => setProbeCurrency(e.target.value)} placeholder="单位 (如 USD / CNY / 积分)" className={SMALL_INPUT_CLS} />
              </div>
            )}

            {quotaMode === "local_budget" && (
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-2">
                <select value={budgetWindow} onChange={(e) => setBudgetWindow(e.target.value as BudgetWindowKind)} className={SMALL_INPUT_CLS}>
                  {BUDGET_WINDOWS.map((w) => <option key={w.value} value={w.value}>{w.label}</option>)}
                </select>
                <input type="number" min={0} value={budgetMaxTokens} onChange={(e) => setBudgetMaxTokens(e.target.value)} placeholder="周期 Token 上限" className={SMALL_INPUT_CLS} />
                <input type="number" min={0} value={budgetMaxRequests} onChange={(e) => setBudgetMaxRequests(e.target.value)} placeholder="周期请求次数上限" className={SMALL_INPUT_CLS} />
              </div>
            )}
          </div>

          <div className="flex items-center justify-end gap-2 pt-2 border-t border-[var(--border)]">
            <button type="button" onClick={onClose} className="h-[32px] px-3.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] cursor-pointer">
              取消
            </button>
            <button type="submit" data-testid="plan-save-submit" disabled={saving} className="tako-btn-press h-[32px] px-4 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[12px] font-semibold cursor-pointer disabled:opacity-50">
              {saving ? "保存中..." : "保存算力套餐"}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
