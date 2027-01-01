import { useEffect, useId, useMemo, useState, type FormEvent } from "react";
import {
  AlertTriangle,
  Check,
  ChevronDown,
  ChevronRight,
  Eye,
  EyeOff,
  X,
  Zap,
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
import {
  ASSIGNABLE_CLIENTS,
  CleanProviderLogo,
  findPresetForPlan,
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
  "h-[33px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] px-3 text-[12.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]";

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
  const datalistId = useId();

  const [name, setName] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [anthropicBaseUrl, setAnthropicBaseUrl] = useState<string | null>(null);
  const [editingUrl, setEditingUrl] = useState(false);
  const [protocol, setProtocol] = useState<ProtocolDialect>("open_ai_chat");
  const [rawApiKey, setRawApiKey] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [existingSecretHandle, setExistingSecretHandle] = useState<string | null>(null);
  const [maskedKeyPreview, setMaskedKeyPreview] = useState("");

  // Strategy 1 (Default ON: Tako stays primary!) + Strategy 2 (Optional Dedicated Default)
  const [appendToMenus, setAppendToMenus] = useState(true);
  const [assignedKeys, setAssignedKeys] = useState<Set<string>>(new Set());
  const [showMoreCli, setShowMoreCli] = useState(false);

  // Step 2: Visual 3-Tier Slot Alignment (Zero Regex!)
  const [candidateModels, setCandidateModels] = useState<string[]>([]);
  const [opusModel, setOpusModel] = useState("");
  const [sonnetModel, setSonnetModel] = useState("");
  const [haikuModel, setHaikuModel] = useState("");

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
    setShowMoreCli(false);

    const loadQuota = (spec?: QuotaTrackerSpec) => {
      if (!spec || spec.mode === "none") {
        setQuotaMode("none");
        return;
      }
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
      setBudgetMaxTokens(
        typeof spec.max_total_tokens === "number" ? String(spec.max_total_tokens) : "",
      );
      setBudgetMaxRequests(
        typeof spec.max_requests === "number" ? String(spec.max_requests) : "",
      );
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
      const inferredPreset = findPresetForPlan(
        editingPlan.name,
        editingPlan.baseUrl,
        editingPlan.protocol,
      );
      const mergedModels = Array.from(
        new Set([
          ...(editingPlan.models ?? []),
          ...(inferredPreset?.models ?? []),
          ...(editingPlan.opusModel ? [editingPlan.opusModel] : []),
          ...(editingPlan.sonnetModel ? [editingPlan.sonnetModel] : []),
          ...(editingPlan.haikuModel ? [editingPlan.haikuModel] : []),
          ...(editingPlan.defaultUpstreamModel ? [editingPlan.defaultUpstreamModel] : []),
        ]),
      );
      setName(editingPlan.name);
      setBaseUrl(editingPlan.baseUrl);
      setAnthropicBaseUrl(
        editingPlan.anthropicBaseUrl ?? inferredPreset?.anthropicBaseUrl ?? null,
      );
      setEditingUrl(false);
      setProtocol(editingPlan.protocol);
      setExistingSecretHandle(editingPlan.secretHandle || null);
      setMaskedKeyPreview(editingPlan.maskedKey || "");
      setAppendToMenus(editingPlan.appendToMenus ?? true);
      setAssignedKeys(currentBoundSet(editingPlan.id));
      setCandidateModels(mergedModels);
      const def =
        editingPlan.defaultUpstreamModel ??
        inferredPreset?.defaultModel ??
        mergedModels[0] ??
        "";
      setOpusModel(editingPlan.opusModel ?? inferredPreset?.tierDefaults.opus ?? def);
      setSonnetModel(editingPlan.sonnetModel ?? inferredPreset?.tierDefaults.sonnet ?? def);
      setHaikuModel(editingPlan.haikuModel ?? inferredPreset?.tierDefaults.haiku ?? def);
      setRows(recordToRows(editingPlan.modelMappings));
      setDefaultUpstreamModel(editingPlan.defaultUpstreamModel ?? "");
      loadQuota(editingPlan.quotaTracker);
      setShowAdvanced(false);
      return;
    }

    if (draft) {
      const inferredPreset = findPresetForPlan(draft.name, draft.baseUrl, draft.protocol);
      const disc = Array.from(
        new Set([...(draft.discoveredModels ?? []), ...(inferredPreset?.models ?? [])]),
      );
      const first = disc[0] ?? inferredPreset?.defaultModel ?? "";
      const last = disc[disc.length - 1] ?? first;
      setName(draft.name || "第三方供应商");
      setBaseUrl(draft.baseUrl || "");
      setAnthropicBaseUrl(inferredPreset?.anthropicBaseUrl ?? null);
      setEditingUrl(!draft.baseUrl);
      setProtocol(draft.protocol || "open_ai_chat");
      setExistingSecretHandle(draft.secretHandle ?? null);
      setMaskedKeyPreview(draft.maskedKey || "");
      setAppendToMenus(true);
      setAssignedKeys(currentBoundSet(draft.existingPlanId));
      setCandidateModels(disc);
      setOpusModel(inferredPreset?.tierDefaults.opus ?? first);
      setSonnetModel(inferredPreset?.tierDefaults.sonnet ?? first);
      setHaikuModel(inferredPreset?.tierDefaults.haiku ?? last);
      setRows(recordToRows(draft.recommendedMappings));
      setDefaultUpstreamModel(first);
      loadQuota(draft.quotaTracker);
      setShowAdvanced(false);
      return;
    }

    if (preset) {
      setName(preset.name);
      setBaseUrl(preset.baseUrl);
      setAnthropicBaseUrl(preset.anthropicBaseUrl ?? null);
      setEditingUrl(false);
      setProtocol(preset.protocol);
      setExistingSecretHandle(null);
      setMaskedKeyPreview("");
      setAppendToMenus(true);
      setAssignedKeys(new Set());
      setCandidateModels([...preset.models]);
      setOpusModel(preset.tierDefaults.opus);
      setSonnetModel(preset.tierDefaults.sonnet);
      setHaikuModel(preset.tierDefaults.haiku);
      setRows([]);
      setDefaultUpstreamModel(preset.defaultModel ?? preset.tierDefaults.sonnet);
      loadQuota(preset.quotaTracker);
      setShowAdvanced(false);
      return;
    }

    setName("");
    setBaseUrl("");
    setAnthropicBaseUrl(null);
    setEditingUrl(true);
    setProtocol("open_ai_chat");
    setExistingSecretHandle(null);
    setMaskedKeyPreview("");
    setAppendToMenus(true);
    setAssignedKeys(new Set());
    setCandidateModels([]);
    setOpusModel("");
    setSonnetModel("");
    setHaikuModel("");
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

  const hasNativeDualChannel = Boolean(
    anthropicBaseUrl || preset?.anthropicBaseUrl || protocol === "anthropic_messages",
  );

  const primaryCliItems = ASSIGNABLE_CLIENTS.filter((c) => c.family === "cli" && !c.secondary);
  const secondaryCliItems = ASSIGNABLE_CLIENTS.filter((c) => c.family === "cli" && c.secondary);
  const ideItems = ASSIGNABLE_CLIENTS.filter((c) => c.family === "ide");
  const desktopItems = ASSIGNABLE_CLIENTS.filter((c) => c.family === "desktop");

  const previewModelName =
    sonnetModel.trim() || opusModel.trim() || candidateModels[0] || "第三方模型";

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
      setError("请填写供应商名称（如 DeepSeek / 智谱 GLM）");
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

    const finalModels = Array.from(
      new Set(
        [
          ...candidateModels,
          sonnetModel.trim(),
          opusModel.trim(),
          haikuModel.trim(),
          defaultUpstreamModel.trim(),
        ].filter(Boolean),
      ),
    );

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
      anthropicBaseUrl,
      rawApiKey: rawApiKey.trim() || null,
      existingSecretHandle,
      appendToMenus,
      models: finalModels,
      opusModel: opusModel.trim() || null,
      sonnetModel: sonnetModel.trim() || null,
      haikuModel: haikuModel.trim() || null,
      modelMappings,
      defaultUpstreamModel:
        defaultUpstreamModel.trim() || sonnetModel.trim() || opusModel.trim() || null,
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
      notify(`已保存并同步至客户端：${saved.name}`);
      window.dispatchEvent(new CustomEvent("tako:plans-updated"));
      onSaved(saved);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  const renderClientChip = (client: (typeof ASSIGNABLE_CLIENTS)[number]) => {
    const selected = assignedKeys.has(client.key);
    return (
      <button
        key={client.key}
        type="button"
        data-testid={`plan-assign-chip-${client.key}`}
        onClick={() => toggleClientChip(client.key)}
        className={`h-[27px] px-2.5 rounded-[7.5px] border text-[11.5px] inline-flex items-center gap-1.5 transition cursor-pointer ${
          selected
            ? "border-[var(--accent)] bg-[var(--accent)] text-white font-semibold shadow-xs"
            : "border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:border-[var(--border-strong)]"
        }`}
      >
        {selected && <Check className="h-3 w-3 shrink-0" />}
        <span>{client.label}</span>
      </button>
    );
  };

  return (
    <div
      data-testid="plan-editor-modal"
      className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--backdrop)] p-3"
      role="dialog"
      aria-modal="true"
    >
      <div className="tako-modal-enter w-full max-w-[760px] max-h-[92vh] flex flex-col rounded-[16px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden">
        {/* Header matching design-tako-first-03-intuitive-mapping.png */}
        <div className="flex items-center justify-between gap-3 px-5 py-3.5 border-b border-[var(--border)]">
          <div className="flex items-center gap-3 min-w-0">
            <CleanProviderLogo
              kind={editingPlan?.kind ?? "third_party_token_plan"}
              name={name || preset?.name}
              baseUrl={baseUrl || preset?.baseUrl}
              protocol={protocol}
              className="h-6 w-6"
            />
            <div className="min-w-0">
              <div className="flex items-center gap-2 flex-wrap">
                <h2 className="text-[15px] font-bold text-[var(--text-primary)] truncate">
                  {editingPlan
                    ? editingPlan.name
                    : preset
                      ? preset.name
                      : draft?.name || "自定义第三方密钥"}
                </h2>
                {hasNativeDualChannel && (
                  <span className="text-[11px] font-semibold px-2 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)] inline-flex items-center gap-1 shrink-0">
                    <Zap className="h-3 w-3 shrink-0" />
                    <span>已自动匹配官方原生 Anthropic + OpenAI 双通道</span>
                  </span>
                )}
              </div>
              <p className="text-[11.5px] text-[var(--text-muted)] truncate mt-0.5">
                {existingSecretHandle
                  ? `密钥已加密保存 (${maskedKeyPreview || "••••"})${
                      candidateModels.length > 0
                        ? ` · 已配置 ${candidateModels.length} 个可用编码模型`
                        : ""
                    }`
                  : "所有客户端只连本地网关 127.0.0.1:18419，切换毫秒热生效"}
              </p>
            </div>
          </div>

          <button
            type="button"
            onClick={onClose}
            aria-label="关闭"
            className="h-7 w-7 rounded-[7px] inline-flex items-center justify-center text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] cursor-pointer shrink-0"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <form
          onSubmit={(e) => void handleSubmit(e)}
          className="flex-1 overflow-y-auto px-5 py-4 flex flex-col gap-4 subtle-scroll"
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

          {/* Compact Credential Strip (Name + API Key + Optional Base URL) */}
          <div className="grid grid-cols-1 min-[600px]:grid-cols-[200px_1fr] gap-2.5">
            <div className="flex flex-col gap-1">
              <label className="text-[11.5px] font-semibold text-[var(--text-secondary)]">
                供应商名称
              </label>
              <input
                type="text"
                data-testid="plan-input-name"
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="例如：DeepSeek / 智谱 GLM"
                className={INPUT_CLS}
              />
            </div>

            <div className="flex flex-col gap-1">
              <div className="flex items-center justify-between gap-2">
                <label className="text-[11.5px] font-semibold text-[var(--text-secondary)]">
                  API 密钥（仅加密保存在本机 0600 密钥库）
                </label>
                {!editingUrl && baseUrl && (
                  <button
                    type="button"
                    data-testid="plan-edit-baseurl-btn"
                    onClick={() => setEditingUrl(true)}
                    className="text-[11px] font-medium text-[var(--accent)] hover:underline cursor-pointer"
                  >
                    端点：{(() => {
                      try {
                        return new URL(baseUrl).host;
                      } catch {
                        return baseUrl;
                      }
                    })()}（修改）
                  </button>
                )}
              </div>
              <div className="relative flex items-center">
                <input
                  type={showKey ? "text" : "password"}
                  data-testid="plan-input-apikey"
                  value={rawApiKey}
                  onChange={(e) => setRawApiKey(e.target.value)}
                  placeholder={
                    existingSecretHandle
                      ? `已存 ${maskedKeyPreview || "••••"}（留空保持原密钥不变）`
                      : "粘贴你的 API Key (sk-...)"
                  }
                  className={`${INPUT_CLS} pr-9 font-mono`}
                />
                <button
                  type="button"
                  onClick={() => setShowKey((s) => !s)}
                  className="absolute right-2.5 text-[var(--text-muted)] hover:text-[var(--text-primary)] inline-flex items-center cursor-pointer"
                  aria-label="显示或隐藏密钥"
                >
                  {showKey ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
                </button>
              </div>
            </div>
          </div>

          {editingUrl && (
            <div className="flex flex-col gap-1">
              <label className="text-[11.5px] font-semibold text-[var(--text-secondary)]">
                接口 Base URL
              </label>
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

          {/* ==================== STEP 1: INTUITIVE 2-STRATEGY CLIENT MAPPING ==================== */}
          <div className="flex flex-col gap-2">
            <div className="text-[12.5px] font-bold text-[var(--text-primary)]">
              1. 如何映射到你的客户端？
            </div>

            <div className="grid grid-cols-1 min-[640px]:grid-cols-[1fr_1.22fr] gap-3">
              {/* Strategy A: Append to Software Model Menus (Tako Stays Primary!) */}
              <button
                type="button"
                data-testid="plan-strategy-append"
                onClick={() => setAppendToMenus((v) => !v)}
                className={`rounded-[12px] border-[1.5px] p-3.5 text-left flex flex-col gap-2 transition cursor-pointer ${
                  appendToMenus
                    ? "border-[var(--success)] bg-[var(--success-soft)]/55"
                    : "border-[var(--border)] bg-[var(--bg-subtle)]/45 hover:border-[var(--border-strong)]"
                }`}
              >
                <div className="flex items-center justify-between gap-2">
                  <span
                    className={`text-[12.5px] font-bold inline-flex items-center gap-1.5 whitespace-nowrap ${
                      appendToMenus ? "text-[var(--success)]" : "text-[var(--text-primary)]"
                    }`}
                  >
                    {appendToMenus && <Check className="h-3.5 w-3.5 shrink-0" />}
                    <span>追加至软件模型列表（默认）</span>
                  </span>
                  <span className="text-[10.5px] font-bold px-2 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)] shrink-0">
                    Tako 保持主力
                  </span>
                </div>
                <p className="text-[11.5px] leading-relaxed text-[var(--text-secondary)]">
                  所有桌面软件默认继续走 <b className="text-[var(--text-primary)]">Tako</b>；同时把{" "}
                  <code className="font-mono text-[11px]">{previewModelName}</code>{" "}
                  等模型自动注入 Antigravity、Codex、Claude Desktop 与 WorkBuddy 的下拉菜单末尾，想用时随手点选。
                </p>
              </button>

              {/* Strategy B: Dedicated Default for Specific Clients */}
              <div
                data-testid="plan-strategy-assign"
                className={`rounded-[12px] border-[1.5px] p-3.5 flex flex-col gap-2.5 transition ${
                  assignedKeys.size > 0
                    ? "border-[var(--accent)] bg-[var(--accent-soft)]/45"
                    : "border-[var(--border)] bg-[var(--bg-subtle)]/35"
                }`}
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[12.5px] font-bold text-[var(--text-primary)]">
                    指派给特定工具当「默认主力」
                  </span>
                  <span className="text-[11px] font-semibold text-[var(--accent)] shrink-0">
                    {assignedKeys.size > 0 ? `已选 ${assignedKeys.size} 项` : "可选"}
                  </span>
                </div>

                <div className="flex flex-col gap-2">
                  <div className="grid grid-cols-[62px_1fr] items-start gap-2">
                    <span className="text-[11px] font-semibold text-[var(--text-muted)] pt-1">
                      终端 CLI
                    </span>
                    <div className="flex flex-wrap gap-1.5">
                      {primaryCliItems.map(renderClientChip)}
                      {showMoreCli
                        ? secondaryCliItems.map(renderClientChip)
                        : secondaryCliItems.length > 0 && (
                            <button
                              type="button"
                              onClick={() => setShowMoreCli(true)}
                              className="h-[27px] px-2 rounded-[7.5px] border border-dashed border-[var(--border-strong)] text-[11px] text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"
                            >
                              更多 ({secondaryCliItems.length}) ▾
                            </button>
                          )}
                    </div>
                  </div>

                  <div className="grid grid-cols-[62px_1fr] items-center gap-2">
                    <span className="text-[11px] font-semibold text-[var(--text-muted)]">
                      IDE 插件
                    </span>
                    <div className="flex flex-wrap gap-1.5">{ideItems.map(renderClientChip)}</div>
                  </div>

                  <div className="grid grid-cols-[62px_1fr] items-start gap-2">
                    <span className="text-[11px] font-semibold text-[var(--text-muted)] pt-1">
                      桌面软件
                    </span>
                    <div className="flex flex-wrap gap-1.5">
                      {desktopItems.map(renderClientChip)}
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>

          {/* ==================== STEP 2: VISUAL 3-TIER SLOT ALIGNMENT ==================== */}
          <div className="flex flex-col gap-2">
            <div className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5">
              <span className="text-[12.5px] font-bold text-[var(--text-primary)]">
                2. 智能三档模型对位
              </span>
              <span className="text-[11.5px] text-[var(--text-muted)]">
                已按预设自动填好：完美兼容 Claude Code 主对话、子 Agent 与后台起标题，不会报模型不存在
              </span>
            </div>

            <datalist id={datalistId}>
              {candidateModels.map((m) => (
                <option key={m} value={m} />
              ))}
            </datalist>

            <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
              {(
                [
                  {
                    testId: "plan-tier-opus",
                    title: "深度思考档",
                    badge: "对应 Opus 槽位",
                    desc: "处理复杂架构规划与疑难 Debug",
                    value: opusModel,
                    onChange: setOpusModel,
                  },
                  {
                    testId: "plan-tier-sonnet",
                    title: "日常主力档",
                    badge: "对应 Sonnet / 默认",
                    desc: "日常写代码与工具启动默认模型",
                    value: sonnetModel,
                    onChange: setSonnetModel,
                  },
                  {
                    testId: "plan-tier-haiku",
                    title: "轻量快速档",
                    badge: "对应 Haiku 子任务",
                    desc: "后台检索文件、起标题，省额度不卡顿",
                    value: haikuModel,
                    onChange: setHaikuModel,
                  },
                ] as const
              ).map((slot) => (
                <div
                  key={slot.testId}
                  className="rounded-[12px] border border-[var(--border)] bg-[var(--bg-subtle)]/45 p-3 flex flex-col gap-2"
                >
                  <div className="flex items-center justify-between gap-1.5">
                    <span className="text-[12.5px] font-bold text-[var(--text-primary)]">
                      {slot.title}
                    </span>
                    <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-muted)] shrink-0">
                      {slot.badge}
                    </span>
                  </div>
                  <span className="text-[11px] text-[var(--text-muted)]">{slot.desc}</span>
                  <input
                    type="text"
                    list={datalistId}
                    data-testid={slot.testId}
                    value={slot.value}
                    onChange={(e) => slot.onChange(e.target.value)}
                    placeholder="选择或输入模型名"
                    className="h-[31px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 font-mono text-[12px] font-semibold text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
                  />
                </div>
              ))}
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

          {/* Footer matching design-tako-first-03-intuitive-mapping.png */}
          <div className="flex flex-wrap items-center justify-between gap-2 pt-3 border-t border-[var(--border)]">
            <div className="flex items-center gap-3 min-w-0">
              <span className="hidden min-[620px]:inline text-[11.5px] text-[var(--text-muted)] truncate">
                其余未勾选的客户端继续使用 <b className="text-[var(--text-primary)]">Tako 官方算力</b>
              </span>

              <button
                type="button"
                data-testid="plan-toggle-advanced"
                onClick={() => setShowAdvanced((v) => !v)}
                className="inline-flex items-center gap-0.5 text-[11.5px] text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer shrink-0"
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
                  className={`text-[11.5px] font-medium cursor-pointer shrink-0 ${
                    confirmDelete
                      ? "text-[var(--danger)] underline"
                      : "text-[var(--text-muted)] hover:text-[var(--danger)]"
                  }`}
                >
                  {confirmDelete ? "确认移除" : "移除密钥"}
                </button>
              )}
            </div>

            <div className="flex items-center gap-2.5 ml-auto">
              <button
                type="button"
                onClick={onClose}
                className="h-[32px] px-3 rounded-[8px] text-[12px] font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] cursor-pointer"
              >
                取消
              </button>
              <button
                type="submit"
                data-testid="plan-save-submit"
                disabled={saving}
                className="tako-btn-press h-[32px] px-4 rounded-[8px] bg-[var(--btn-dark-bg)] hover:bg-[var(--btn-dark-hover)] text-[var(--btn-dark-fg)] text-[12px] font-semibold cursor-pointer disabled:opacity-50"
              >
                {saving ? "保存中..." : "保存并同步至客户端"}
              </button>
            </div>
          </div>
        </form>
      </div>
    </div>
  );
}
