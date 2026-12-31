import { useEffect, useMemo, useState, type FormEvent } from "react";
import {
  AlertTriangle,
  Check,
  ChevronDown,
  ChevronRight,
  Eye,
  EyeOff,
  X,
} from "lucide-react";
import {
  planLedgerApi,
  type BudgetWindowKind,
  type ComputePlan,
  type PlanRegistry,
  type ProposedPlanDraft,
  type ProtocolDialect,
  type QuotaTrackerSpec,
  type UpsertPlanInput,
} from "../../lib/planLedgerApi";
import { useHostSdk } from "../../sdk/hostSdk";
import {
  PlanAdvancedFields,
  type MappingRow,
  type QuotaMode,
} from "./PlanAdvancedFields";
import { ClientTargetIcon } from "./PlanAndClientIcons";
import {
  ASSIGNABLE_CLIENTS,
  CleanProviderLogo,
  type VendorPresetItem,
} from "./vendorPresets";

export interface PlanEditorModalProps {
  open: boolean;
  editingPlan?: ComputePlan | null;
  preset?: VendorPresetItem | null;
  draft?: ProposedPlanDraft | null;
  registry?: PlanRegistry | null;
  onClose: () => void;
  onSaved: (plan: ComputePlan) => void;
  onDeleted?: () => void;
  onNotify?: (msg: string) => void;
}

const INPUT_CLS =
  "h-[34px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] px-3 text-[12.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]";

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
      text: "末尾无需带具体接口路径，建议改为：",
      suggested: trimmed.replace(endpointRe, "").replace(/\/+$/, ""),
    };
  }
  return null;
}

export function PlanEditorModal({
  open,
  editingPlan,
  preset,
  draft,
  registry,
  onClose,
  onSaved,
  onDeleted,
  onNotify,
}: PlanEditorModalProps) {
  const hostSdk = useHostSdk();
  const notify = onNotify ?? hostSdk.notify;

  const [name, setName] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [editingUrl, setEditingUrl] = useState(true);
  const [protocol, setProtocol] = useState<ProtocolDialect>("open_ai_chat");
  const [rawApiKey, setRawApiKey] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [existingSecretHandle, setExistingSecretHandle] = useState<string | null>(null);
  const [maskedKeyPreview, setMaskedKeyPreview] = useState("");
  const [assignedKeys, setAssignedKeys] = useState<Set<string>>(new Set());

  const [rows, setRows] = useState<MappingRow[]>([]);
  const [defaultUpstreamModel, setDefaultUpstreamModel] = useState("");
  const [showAdvanced, setShowAdvanced] = useState(false);

  const [quotaMode, setQuotaMode] = useState<QuotaMode>("none");
  const [probeEndpoint, setProbeEndpoint] = useState("/v1/dashboard/billing/credit_grants");
  const [probeRemainPath, setProbeRemainPath] = useState("total_available");
  const [probeTotalPath, setProbeTotalPath] = useState("total_granted");
  const [probeCurrency, setProbeCurrency] = useState("USD");

  const [budgetWindow, setBudgetWindow] = useState<BudgetWindowKind>("rolling5h");
  const [budgetMaxTokens, setBudgetMaxTokens] = useState("");
  const [budgetMaxRequests, setBudgetMaxRequests] = useState("");

  const [saving, setSaving] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setError(null);
    setRawApiKey("");
    setShowKey(false);
    setConfirmDelete(false);

    const loadQuota = (spec?: QuotaTrackerSpec) => {
      if (!spec || spec.mode === "none") {
        setQuotaMode("none");
        return false;
      }
      if (spec.mode === "http_probe") {
        setQuotaMode("http_probe");
        setProbeEndpoint(spec.endpoint_path || "");
        setProbeRemainPath(spec.remain_json_path || "");
        setProbeTotalPath(spec.total_json_path ?? "");
        setProbeCurrency(spec.currency_label || "USD");
        return true;
      }
      setQuotaMode("local_budget");
      setBudgetWindow(spec.window || "rolling5h");
      setBudgetMaxTokens(
        typeof spec.max_total_tokens === "number" ? String(spec.max_total_tokens) : "",
      );
      setBudgetMaxRequests(
        typeof spec.max_requests === "number" ? String(spec.max_requests) : "",
      );
      return true;
    };

    const currentBoundSet = (targetPlanId?: string | null) => {
      const s = new Set<string>();
      if (!targetPlanId || !registry) return s;
      for (const c of ASSIGNABLE_CLIENTS) {
        const bound = c.isCli ? registry.cliBindings[c.key] : registry.clientBindings[c.key];
        if (bound === targetPlanId) s.add(c.key);
      }
      return s;
    };

    if (editingPlan) {
      setName(editingPlan.name);
      setBaseUrl(editingPlan.baseUrl);
      setEditingUrl(false);
      setProtocol(editingPlan.protocol);
      setExistingSecretHandle(editingPlan.secretHandle || null);
      setMaskedKeyPreview(editingPlan.maskedKey || "");
      setAssignedKeys(currentBoundSet(editingPlan.id));
      const r = recordToRows(editingPlan.modelMappings);
      setRows(r);
      setDefaultUpstreamModel(editingPlan.defaultUpstreamModel ?? "");
      loadQuota(editingPlan.quotaTracker);
      setShowAdvanced(false);
      return;
    }

    if (draft) {
      setName(draft.name || "第三方供应商");
      setBaseUrl(draft.baseUrl || "");
      setEditingUrl(!draft.baseUrl);
      setProtocol(draft.protocol || "open_ai_chat");
      setExistingSecretHandle(draft.secretHandle ?? null);
      setMaskedKeyPreview(draft.maskedKey || "");
      setAssignedKeys(currentBoundSet(draft.existingPlanId));
      const r = recordToRows(draft.recommendedMappings);
      setRows(r);
      setDefaultUpstreamModel(draft.discoveredModels[0] ?? "");
      loadQuota(draft.quotaTracker);
      setShowAdvanced(false);
      return;
    }

    if (preset) {
      setName(preset.name);
      setBaseUrl(preset.baseUrl);
      setEditingUrl(false);
      setProtocol(preset.protocol);
      setExistingSecretHandle(null);
      setMaskedKeyPreview("");
      setAssignedKeys(new Set());
      setRows([]);
      setDefaultUpstreamModel(preset.defaultModel ?? "");
      loadQuota(preset.quotaTracker);
      setShowAdvanced(false);
      return;
    }

    setName("");
    setBaseUrl("");
    setEditingUrl(true);
    setProtocol("open_ai_chat");
    setExistingSecretHandle(null);
    setMaskedKeyPreview("");
    setAssignedKeys(new Set());
    setRows([]);
    setDefaultUpstreamModel("");
    setQuotaMode("none");
    setShowAdvanced(false);
    setProbeEndpoint("/v1/dashboard/billing/credit_grants");
    setProbeRemainPath("total_available");
    setProbeTotalPath("total_granted");
    setProbeCurrency("USD");
  }, [open, editingPlan, preset, draft, registry]);

  const urlHint = useMemo(() => getBaseUrlHint(baseUrl), [baseUrl]);
  if (!open) return null;

  const toggleClientChip = (clientKey: string) => {
    setAssignedKeys((prev) => {
      const next = new Set(prev);
      if (next.has(clientKey)) next.delete(clientKey);
      else next.add(clientKey);
      return next;
    });
  };

  const handleDelete = async () => {
    if (!editingPlan) return;
    if (!confirmDelete) {
      setConfirmDelete(true);
      return;
    }
    setSaving(true);
    try {
      await planLedgerApi.removeComputePlan(editingPlan.id);
      notify(`已移除：${editingPlan.name}`);
      window.dispatchEvent(new CustomEvent("tako:plans-updated"));
      onDeleted?.();
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const cleanName = name.trim();
    const cleanUrl = baseUrl.trim();
    if (!cleanName) {
      setError("请填写供应商名称（如 DeepSeek）");
      return;
    }
    if (!/^https?:\/\//i.test(cleanUrl)) {
      setError("请填写以 https:// 开头的接口地址");
      setEditingUrl(true);
      return;
    }

    const modelMappings: Record<string, string> = {};
    for (const r of rows) {
      if (r.pattern.trim() && r.upstream.trim()) {
        modelMappings[r.pattern.trim()] = r.upstream.trim();
      }
    }

    let quotaTracker: QuotaTrackerSpec = { mode: "none" };
    if (quotaMode === "http_probe") {
      quotaTracker = {
        mode: "http_probe",
        endpoint_path: probeEndpoint.trim() || "/v1/dashboard/billing/credit_grants",
        remain_json_path: probeRemainPath.trim() || "total_available",
        total_json_path: probeTotalPath.trim() || null,
        currency_label: probeCurrency.trim() || "USD",
      };
    } else if (quotaMode === "local_budget") {
      const maxTok = Number(budgetMaxTokens);
      const maxReq = Number(budgetMaxRequests);
      quotaTracker = {
        mode: "local_budget",
        window: budgetWindow,
        max_total_tokens:
          budgetMaxTokens.trim() && Number.isFinite(maxTok) && maxTok > 0
            ? Math.round(maxTok)
            : null,
        max_requests:
          budgetMaxRequests.trim() && Number.isFinite(maxReq) && maxReq > 0
            ? Math.round(maxReq)
            : null,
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
      for (const c of ASSIGNABLE_CLIENTS) {
        const wasBound =
          (c.isCli ? registry?.cliBindings[c.key] : registry?.clientBindings[c.key]) ===
          saved.id;
        const wantBound = assignedKeys.has(c.key);
        if (wantBound && !wasBound) {
          await planLedgerApi.bindClientComputePlan(c.key, c.isCli, saved.id);
        } else if (!wantBound && wasBound) {
          await planLedgerApi.bindClientComputePlan(c.key, c.isCli, null);
        }
      }
      notify(`已保存：${saved.name}`);
      window.dispatchEvent(new CustomEvent("tako:plans-updated"));
      onSaved(saved);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      data-testid="plan-editor-modal"
      className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--backdrop)] p-3"
      role="dialog"
      aria-modal="true"
    >
      <div className="tako-modal-enter w-full max-w-[480px] max-h-[90vh] flex flex-col rounded-[16px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden">
        {/* Clean Header matching design-04-key-modal.png */}
        <div className="flex items-center justify-between px-5 py-3.5 border-b border-[var(--border)]">
          <div className="flex items-center gap-2.5 min-w-0">
            <CleanProviderLogo
              kind={editingPlan?.kind ?? "third_party_token_plan"}
              name={name || preset?.name}
              baseUrl={baseUrl || preset?.baseUrl}
              protocol={protocol}
              className="h-5 w-5"
            />
            <h2 className="text-[14.5px] font-bold text-[var(--text-primary)] truncate">
              {editingPlan
                ? editingPlan.name
                : preset
                  ? preset.name
                  : draft?.name || "自定义供应商"}
            </h2>
            {preset && !editingPlan && (
              <span className="text-[10.5px] font-medium px-2 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-secondary)] shrink-0">
                点选预设
              </span>
            )}
          </div>
          <button
            type="button"
            onClick={onClose}
            className="h-7 w-7 rounded-[7px] inline-flex items-center justify-center text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <form
          onSubmit={(e) => void handleSubmit(e)}
          className="flex-1 overflow-y-auto px-5 py-4 flex flex-col gap-3.5 subtle-scroll"
        >
          {draft && (
            <div className="rounded-[9px] border border-[var(--success-border)] bg-[var(--success-soft)] px-3 py-2 text-[11.5px] text-[var(--success)] flex items-center justify-between gap-2">
              <span>已自动填好接口参数{draft.probeVerified ? "（连通性已验证）" : ""}</span>
              {draft.discoveredModels.length > 0 && (
                <span>发现 {draft.discoveredModels.length} 个模型</span>
              )}
            </div>
          )}

          {error && (
            <div className="rounded-[8px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3 py-2 text-[12px] text-[var(--danger)]">
              {error}
            </div>
          )}

          {/* Horizontal Row 1: Name */}
          <div className="grid grid-cols-[64px_1fr] items-center gap-3">
            <span className="text-[12px] font-medium text-[var(--text-secondary)] text-right">
              名称
            </span>
            <input
              type="text"
              data-testid="plan-input-name"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="例如：DeepSeek / 智谱 GLM"
              className={INPUT_CLS}
            />
          </div>

          {/* Horizontal Row 2: API Key */}
          <div className="grid grid-cols-[64px_1fr] items-start gap-3">
            <span className="text-[12px] font-medium text-[var(--text-secondary)] text-right pt-2">
              API 密钥
            </span>
            <div className="flex flex-col gap-1">
              <div className="relative flex items-center">
                <input
                  type={showKey ? "text" : "password"}
                  data-testid="plan-input-apikey"
                  value={rawApiKey}
                  onChange={(e) => setRawApiKey(e.target.value)}
                  placeholder={
                    existingSecretHandle
                      ? `已存 ${maskedKeyPreview || "****"}（留空保持不变）`
                      : "粘贴 sk-..."
                  }
                  className={`${INPUT_CLS} pr-12 font-mono`}
                />
                <button
                  type="button"
                  onClick={() => setShowKey((s) => !s)}
                  className="absolute right-2.5 text-[11px] text-[var(--text-muted)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer"
                  aria-label="显示或隐藏密钥"
                >
                  {showKey ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
                </button>
              </div>
              <span className="text-[11px] text-[var(--text-muted)]">
                仅加密保存在本机 ~/.tako/switch
              </span>
            </div>
          </div>

          {/* Horizontal Row 3: Endpoint (read-only summary when preset, click 改 or custom to edit) */}
          <div className="grid grid-cols-[64px_1fr] items-start gap-3">
            <span className="text-[12px] font-medium text-[var(--text-secondary)] text-right pt-1.5">
              默认端点
            </span>
            {!editingUrl && baseUrl ? (
              <div className="min-h-[30px] flex items-center justify-between gap-2 text-[12px]">
                <span className="font-mono text-[var(--text-secondary)] truncate">{baseUrl}</span>
                <button
                  type="button"
                  data-testid="plan-edit-baseurl-btn"
                  onClick={() => setEditingUrl(true)}
                  className="text-[11.5px] font-medium text-[var(--accent)] hover:underline shrink-0 cursor-pointer"
                >
                  修改
                </button>
              </div>
            ) : (
              <div className="flex flex-col gap-1">
                <input
                  type="text"
                  data-testid="plan-input-baseurl"
                  value={baseUrl}
                  onChange={(e) => setBaseUrl(e.target.value)}
                  placeholder="https://api.deepseek.com"
                  className={`${INPUT_CLS} font-mono`}
                />
                {urlHint && (
                  <div className="rounded-[7px] border border-[var(--warning-border)] bg-[var(--warning-soft)] px-2.5 py-1.5 text-[11px] text-[var(--warning)] flex flex-wrap items-center justify-between gap-1.5">
                    <span className="inline-flex items-center gap-1">
                      <AlertTriangle className="h-3 w-3 shrink-0" />
                      {urlHint.text}
                    </span>
                    <button
                      type="button"
                      onClick={() => setBaseUrl(urlHint.suggested)}
                      className="underline font-medium cursor-pointer"
                    >
                      改成 {urlHint.suggested}
                    </button>
                  </div>
                )}
              </div>
            )}
          </div>

          {/* Horizontal Row 4: 给谁用 App Chips */}
          <div className="grid grid-cols-[64px_1fr] items-start gap-3">
            <span className="text-[12px] font-medium text-[var(--text-secondary)] text-right pt-1">
              给谁用
            </span>
            <div className="flex flex-wrap gap-1.5">
              {ASSIGNABLE_CLIENTS.map((client) => {
                const selected = assignedKeys.has(client.key);
                return (
                  <button
                    key={client.key}
                    type="button"
                    data-testid={`plan-assign-chip-${client.key}`}
                    onClick={() => toggleClientChip(client.key)}
                    className={`h-[27px] px-2.5 rounded-[7px] border text-[11.5px] inline-flex items-center gap-1.5 transition cursor-pointer ${
                      selected
                        ? "border-[var(--accent-border)] bg-[var(--accent-soft)] text-[var(--accent)] font-semibold"
                        : "border-[var(--border)] bg-[var(--bg-subtle)]/70 text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    {selected ? (
                      <Check className="h-3 w-3 shrink-0" />
                    ) : (
                      <ClientTargetIcon clientId={client.key} size="xs" />
                    )}
                    <span>{client.label}</span>
                  </button>
                );
              })}
            </div>
          </div>

          {/* Collapsible Advanced Mapping & Quota */}
          {showAdvanced && (
            <PlanAdvancedFields
              protocol={protocol}
              setProtocol={setProtocol}
              rows={rows}
              setRows={setRows}
              defaultUpstreamModel={defaultUpstreamModel}
              setDefaultUpstreamModel={setDefaultUpstreamModel}
              quotaMode={quotaMode}
              setQuotaMode={setQuotaMode}
              probeEndpoint={probeEndpoint}
              setProbeEndpoint={setProbeEndpoint}
              probeRemainPath={probeRemainPath}
              setProbeRemainPath={setProbeRemainPath}
              probeTotalPath={probeTotalPath}
              setProbeTotalPath={setProbeTotalPath}
              probeCurrency={probeCurrency}
              setProbeCurrency={setProbeCurrency}
              budgetWindow={budgetWindow}
              setBudgetWindow={setBudgetWindow}
              budgetMaxTokens={budgetMaxTokens}
              setBudgetMaxTokens={setBudgetMaxTokens}
              budgetMaxRequests={budgetMaxRequests}
              setBudgetMaxRequests={setBudgetMaxRequests}
            />
          )}

          {/* Clean Footer */}
          <div className="flex items-center justify-between gap-2 pt-2.5 border-t border-[var(--border)]">
            <div className="flex items-center gap-2">
              <button
                type="button"
                data-testid="plan-toggle-advanced"
                onClick={() => setShowAdvanced((v) => !v)}
                className="inline-flex items-center gap-0.5 text-[11.5px] text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"
              >
                <span>高级映射</span>
                {showAdvanced ? (
                  <ChevronDown className="h-3.5 w-3.5" />
                ) : (
                  <ChevronRight className="h-3.5 w-3.5" />
                )}
              </button>

              {editingPlan?.kind === "third_party_token_plan" && (
                <button
                  type="button"
                  data-testid="plan-delete-btn"
                  disabled={saving}
                  onClick={() => void handleDelete()}
                  className={`text-[11.5px] font-medium cursor-pointer ${
                    confirmDelete
                      ? "text-[var(--danger)] underline"
                      : "text-[var(--text-muted)] hover:text-[var(--danger)]"
                  }`}
                >
                  {confirmDelete ? "确认移除" : "移除"}
                </button>
              )}
            </div>

            <div className="flex items-center gap-2.5">
              <button
                type="button"
                onClick={onClose}
                className="h-[31px] px-3 rounded-[8px] text-[12px] font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] cursor-pointer"
              >
                取消
              </button>
              <button
                type="submit"
                data-testid="plan-save-submit"
                disabled={saving}
                className="tako-btn-press h-[31px] px-4 rounded-[8px] bg-[var(--btn-dark-bg)] hover:bg-[var(--btn-dark-hover)] text-[var(--btn-dark-fg)] text-[12px] font-semibold cursor-pointer disabled:opacity-50"
              >
                {saving ? "保存中..." : editingPlan ? "保存" : "添加并启用"}
              </button>
            </div>
          </div>
        </form>
      </div>
    </div>
  );
}
