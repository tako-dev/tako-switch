import { useEffect, useMemo, useState, type FormEvent } from "react";
import {
  AlertTriangle,
  Blocks,
  Brain,
  Check,
  ChevronDown,
  ChevronRight,
  Crosshair,
  Eye,
  EyeOff,
  Feather,
  Globe,
  KeyRound,
  Layers,
  Lock,
  Monitor,
  Pencil,
  Terminal,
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
import { AppBrandIcon, TakoBrandMark } from "../BrandIcons";
import {
  PlanAdvancedFields,
  type MappingRow,
  type QuotaMode,
} from "./PlanAdvancedFields";
import { ClientTargetIcon } from "./PlanAndClientIcons";
import { TierModelSelector } from "./TierModelSelector";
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
  "h-[34px] w-full rounded-[8.5px] border border-[var(--border)] bg-[var(--bg-card)] px-3 text-[12.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]";

const MENU_PREVIEW_APPS = [
  { id: "antigravity", label: "Antigravity" },
  { id: "claude", label: "Claude" },
  { id: "codex", label: "Codex" },
  { id: "workbuddy", label: "WorkBuddy" },
] as const;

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

function StepNumberBadge({ n }: { n: 1 | 2 | 3 }) {
  return (
    <span className="h-[19px] w-[19px] rounded-full bg-[var(--accent)] text-white text-[11px] font-bold inline-flex items-center justify-center shrink-0 tabular-nums">
      {n}
    </span>
  );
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
  const [editingName, setEditingName] = useState(false);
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

  // Step 3: Visual 3-Tier Slot Alignment (Zero Regex!)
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
      setEditingName(false);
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
      setName(draft.name || "第三方密钥");
      setEditingName(!draft.name);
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
      setEditingName(false);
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
    setEditingName(true);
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
  const displayVendorName = name.trim() || preset?.name || "自带密钥";
  const hasKeyReady = Boolean(rawApiKey.trim() || existingSecretHandle);

  const primaryCliItems = ASSIGNABLE_CLIENTS.filter((c) => c.family === "cli" && !c.secondary);
  const secondaryCliItems = ASSIGNABLE_CLIENTS.filter((c) => c.family === "cli" && c.secondary);
  const ideItems = ASSIGNABLE_CLIENTS.filter((c) => c.family === "ide");
  const desktopItems = ASSIGNABLE_CLIENTS.filter((c) => c.family === "desktop");

  const previewModelName =
    sonnetModel.trim() || opusModel.trim() || candidateModels[0] || "已选模型";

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
      setError("请填写供应商名称（如 DeepSeek / MiniMax / 智谱 GLM）");
      setEditingName(true);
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

  /**
   * Renders an app/CLI/IDE pill that ALWAYS displays its colorful brand icon,
   * and lights up with an indigo border + soft tint + circular ✓ badge when selected.
   */
  const renderClientChip = (client: (typeof ASSIGNABLE_CLIENTS)[number]) => {
    const selected = assignedKeys.has(client.key);
    return (
      <button
        key={client.key}
        type="button"
        data-testid={`plan-assign-chip-${client.key}`}
        aria-pressed={selected}
        onClick={() => toggleClientChip(client.key)}
        className={`h-[30px] pl-2 pr-2.5 rounded-[8.5px] border text-[11.5px] inline-flex items-center gap-1.5 transition cursor-pointer ${
          selected
            ? "border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)] font-semibold ring-1 ring-[var(--accent)]/25 shadow-xs"
            : "border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-primary)] hover:border-[var(--border-strong)] hover:bg-[var(--bg-subtle)]/60"
        }`}
      >
        <ClientTargetIcon
          clientId={client.key}
          size="sm"
          showCliBadge={false}
        />
        <span>{client.label}</span>
        {selected && (
          <span className="ml-0.5 h-3.5 w-3.5 rounded-full bg-[var(--accent)] text-white inline-flex items-center justify-center shrink-0">
            <Check className="h-2.5 w-2.5" strokeWidth={2.8} />
          </span>
        )}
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
      <div className="tako-modal-enter w-full max-w-[780px] max-h-[92vh] flex flex-col rounded-[16px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden">
        {/* ==================== HEADER: LARGE BRAND ICON + HUMAN GUIDANCE ==================== */}
        <div className="flex items-center justify-between gap-3 px-5 py-3.5 border-b border-[var(--border)] bg-[var(--bg-subtle)]/35">
          <div className="flex items-center gap-3 min-w-0">
            <span className="h-9 w-9 rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] shadow-2xs inline-flex items-center justify-center shrink-0">
              <CleanProviderLogo
                kind={editingPlan?.kind ?? "third_party_token_plan"}
                name={name || preset?.name}
                baseUrl={baseUrl || preset?.baseUrl}
                protocol={protocol}
                className="h-5 w-5"
              />
            </span>
            <div className="min-w-0">
              <div className="flex items-center gap-2 flex-wrap">
                {editingName ? (
                  <input
                    type="text"
                    data-testid="plan-input-name"
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                    placeholder="输入名称（如 MiniMax / 智谱包月卡）"
                    className="h-[28px] w-[190px] rounded-[7px] border border-[var(--accent)] bg-[var(--bg-card)] px-2.5 text-[13.5px] font-bold text-[var(--text-primary)] outline-none"
                  />
                ) : (
                  <>
                    <input
                      type="hidden"
                      data-testid="plan-input-name"
                      value={name}
                      readOnly
                    />
                    <h2 className="text-[15.5px] font-bold text-[var(--text-primary)] truncate">
                      {displayVendorName}
                    </h2>
                    <button
                      type="button"
                      onClick={() => setEditingName(true)}
                      title="修改显示名称"
                      className="h-5 px-1.5 rounded-[5px] text-[11px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center gap-0.5 cursor-pointer"
                    >
                      <Pencil className="h-2.5 w-2.5" />
                      <span>改名</span>
                    </button>
                  </>
                )}

                {hasNativeDualChannel && (
                  <span className="text-[11px] font-semibold px-2 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center gap-1 shrink-0">
                    <Zap className="h-3 w-3 shrink-0" />
                    <span>原生 Anthropic + OpenAI 双通道</span>
                  </span>
                )}
              </div>
              <p className="text-[11.5px] text-[var(--text-muted)] truncate mt-0.5">
                按下方 ① → ② → ③ 确认即可生效，无需重启任何客户端，也无需手改配置文件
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
            <div className="rounded-[9px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/55 px-3 py-2 text-[11.5px] text-[var(--accent)] flex items-center justify-between gap-2">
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

          {/* ==================== STEP 1: PASTE API KEY ==================== */}
          <div className="flex flex-col gap-1.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <StepNumberBadge n={1} />
                <span className="text-[13px] font-bold text-[var(--text-primary)]">
                  填入 {displayVendorName} 的 API 密钥
                </span>
                <span className="hidden sm:inline-flex items-center gap-1 text-[11px] text-[var(--text-muted)]">
                  <Lock className="h-3 w-3 text-[var(--text-muted)]" />
                  <span>仅加密保存在你本机</span>
                </span>
              </div>

              {!editingUrl && baseUrl && (
                <button
                  type="button"
                  data-testid="plan-edit-baseurl-btn"
                  onClick={() => setEditingUrl(true)}
                  className="text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--accent)] inline-flex items-center gap-1 cursor-pointer"
                >
                  <Globe className="h-3 w-3 text-[var(--accent)]" />
                  <span className="font-mono">
                    {(() => {
                      try {
                        return new URL(baseUrl).host;
                      } catch {
                        return baseUrl;
                      }
                    })()}
                  </span>
                  <span className="text-[var(--accent)]">修改端点</span>
                </button>
              )}
            </div>

            <div className="relative flex items-center">
              <KeyRound className="h-4 w-4 text-[var(--accent)] absolute left-3 pointer-events-none" />
              <input
                type={showKey ? "text" : "password"}
                data-testid="plan-input-apikey"
                value={rawApiKey}
                onChange={(e) => setRawApiKey(e.target.value)}
                placeholder={
                  existingSecretHandle
                    ? `已保存 ${maskedKeyPreview || "••••"}（不改密钥可留空）`
                    : `在此粘贴你的 ${displayVendorName} API Key (如 sk-...)`
                }
                className={`${INPUT_CLS} pl-9 pr-24 font-mono`}
              />
              <div className="absolute right-2.5 flex items-center gap-1.5">
                {hasKeyReady && (
                  <span className="text-[10.5px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center gap-0.5">
                    <Check className="h-2.5 w-2.5" />
                    <span>{rawApiKey.trim() ? "已填入" : "已就绪"}</span>
                  </span>
                )}
                <button
                  type="button"
                  onClick={() => setShowKey((s) => !s)}
                  className="h-6 w-6 rounded-[6px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center justify-center cursor-pointer"
                  aria-label="显示或隐藏密钥"
                >
                  {showKey ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
                </button>
              </div>
            </div>

            {editingUrl && (
              <div className="flex flex-col gap-1 pt-1">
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

          {/* ==================== STEP 2: VISUAL CLIENT MAPPING WITH RICH APP ICONS ==================== */}
          <div className="flex flex-col gap-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <StepNumberBadge n={2} />
                <span className="text-[13px] font-bold text-[var(--text-primary)]">
                  选择怎么在你的软件里用它
                </span>
              </div>
              <span className="text-[11.5px] text-[var(--text-muted)]">
                左卡默认开启（不抢 Tako 主力）；右卡按需点亮特定工具图标
              </span>
            </div>

            <div className="grid grid-cols-1 min-[660px]:grid-cols-[1fr_1.24fr] gap-3">
              {/* LEFT CARD: Append to Software Menus (with Switch + Visual 4-App Icon Tray!) */}
              <div
                data-testid="plan-strategy-append"
                role="button"
                tabIndex={0}
                aria-pressed={appendToMenus}
                onClick={() => setAppendToMenus((v) => !v)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    setAppendToMenus((v) => !v);
                  }
                }}
                className={`rounded-[13px] border-[1.5px] p-3.5 flex flex-col justify-between gap-3 transition cursor-pointer select-none ${
                  appendToMenus
                    ? "border-[var(--accent-border)] bg-[var(--accent-soft)]/35"
                    : "border-[var(--border)] bg-[var(--bg-subtle)]/40 hover:border-[var(--border-strong)]"
                }`}
              >
                <div className="flex flex-col gap-2">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2 min-w-0">
                      <span
                        className={`h-7 w-7 rounded-[8px] inline-flex items-center justify-center shrink-0 ${
                          appendToMenus
                            ? "bg-[var(--accent)] text-white"
                            : "bg-[var(--bg-card)] text-[var(--text-muted)] border border-[var(--border)]"
                        }`}
                      >
                        <Layers className="h-3.5 w-3.5" />
                      </span>
                      <div className="min-w-0">
                        <div className="text-[12.5px] font-bold text-[var(--text-primary)] truncate">
                          加进各软件的模型菜单
                        </div>
                        <span className="inline-flex items-center gap-1 text-[10.5px] font-semibold text-[var(--accent)]">
                          <TakoBrandMark className="h-3 w-3 rounded-[3px]" />
                          <span>Tako 保持主力（推荐开启）</span>
                        </span>
                      </div>
                    </div>

                    {/* Visual Sliding Switch so user immediately sees ON/OFF */}
                    <span
                      aria-hidden="true"
                      className={`h-[20px] w-[36px] rounded-full p-0.5 transition-colors inline-flex items-center shrink-0 ${
                        appendToMenus ? "bg-[var(--accent)] justify-end" : "bg-[var(--border-strong)] justify-start"
                      }`}
                    >
                      <span className="h-4 w-4 rounded-full bg-white shadow-xs" />
                    </span>
                  </div>

                  <p className="text-[11.5px] leading-relaxed text-[var(--text-secondary)]">
                    平时打开软件默认继续走 <b>Tako</b>；同时把{" "}
                    <code className="font-mono text-[11px]">{previewModelName}</code>{" "}
                    加进以下 4 款软件自带的模型下拉框末尾，随手可切：
                  </p>
                </div>

                {/* Visual 4-App Icon Showcase Grid (eliminates dead whitespace!) */}
                <div className="grid grid-cols-2 gap-1.5 pt-0.5">
                  {MENU_PREVIEW_APPS.map((app) => (
                    <div
                      key={app.id}
                      className={`h-[30px] px-2 rounded-[8px] border bg-[var(--bg-card)] flex items-center justify-between gap-1.5 ${
                        appendToMenus
                          ? "border-[var(--accent-border)]"
                          : "border-[var(--border)] opacity-55"
                      }`}
                    >
                      <span className="inline-flex items-center gap-1.5 min-w-0">
                        <AppBrandIcon appId={app.id} className="h-4 w-4 rounded-[4px] shrink-0" />
                        <span className="text-[11px] font-medium text-[var(--text-primary)] truncate">
                          {app.label}
                        </span>
                      </span>
                      <span
                        className={`text-[10px] font-bold shrink-0 ${
                          appendToMenus ? "text-[var(--accent)]" : "text-[var(--text-muted)]"
                        }`}
                      >
                        {appendToMenus ? "+菜单" : "关闭"}
                      </span>
                    </div>
                  ))}
                </div>
              </div>

              {/* RIGHT CARD: Assign Specific Tools as Default (Every Chip Has Full-Color Icon!) */}
              <div
                data-testid="plan-strategy-assign"
                className={`rounded-[13px] border-[1.5px] p-3.5 flex flex-col gap-2.5 transition ${
                  assignedKeys.size > 0
                    ? "border-[var(--accent-border)] bg-[var(--accent-soft)]/35"
                    : "border-[var(--border)] bg-[var(--bg-subtle)]/35"
                }`}
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2 min-w-0">
                    <span
                      className={`h-7 w-7 rounded-[8px] inline-flex items-center justify-center shrink-0 ${
                        assignedKeys.size > 0
                          ? "bg-[var(--accent)] text-white"
                          : "bg-[var(--bg-card)] text-[var(--accent)] border border-[var(--border)]"
                      }`}
                    >
                      <Crosshair className="h-3.5 w-3.5" />
                    </span>
                    <div className="min-w-0">
                      <div className="text-[12.5px] font-bold text-[var(--text-primary)] truncate">
                        指定特定工具「默认直接走它」
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)] truncate">
                        点亮哪个图标，哪个工具就默认用它（适合包月卡）
                      </div>
                    </div>
                  </div>

                  <span
                    className={`text-[11px] font-semibold px-2 py-0.5 rounded-full shrink-0 ${
                      assignedKeys.size > 0
                        ? "bg-[var(--accent)] text-white"
                        : "bg-[var(--bg-card)] border border-[var(--border)] text-[var(--text-muted)]"
                    }`}
                  >
                    {assignedKeys.size > 0 ? `已点亮 ${assignedKeys.size} 款` : "可选"}
                  </span>
                </div>

                <div className="flex flex-col gap-2 pt-0.5">
                  <div className="grid grid-cols-[52px_1fr] items-start gap-2">
                    <span className="h-[30px] inline-flex items-center gap-1 text-[11px] font-semibold text-[var(--text-muted)]">
                      <Terminal className="h-3 w-3 shrink-0" />
                      <span>终端</span>
                    </span>
                    <div className="flex flex-wrap gap-1.5">
                      {primaryCliItems.map(renderClientChip)}
                      {showMoreCli
                        ? secondaryCliItems.map(renderClientChip)
                        : secondaryCliItems.length > 0 && (
                            <button
                              type="button"
                              onClick={() => setShowMoreCli(true)}
                              className="h-[30px] px-2 rounded-[8.5px] border border-dashed border-[var(--border-strong)] text-[11px] text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"
                            >
                              +{secondaryCliItems.length} 款 CLI ▾
                            </button>
                          )}
                    </div>
                  </div>

                  <div className="grid grid-cols-[52px_1fr] items-start gap-2">
                    <span className="h-[30px] inline-flex items-center gap-1 text-[11px] font-semibold text-[var(--text-muted)]">
                      <Blocks className="h-3 w-3 shrink-0" />
                      <span>插件</span>
                    </span>
                    <div className="flex flex-wrap gap-1.5">{ideItems.map(renderClientChip)}</div>
                  </div>

                  <div className="grid grid-cols-[52px_1fr] items-start gap-2">
                    <span className="h-[30px] inline-flex items-center gap-1 text-[11px] font-semibold text-[var(--text-muted)]">
                      <Monitor className="h-3 w-3 shrink-0" />
                      <span>桌面</span>
                    </span>
                    <div className="flex flex-wrap gap-1.5">
                      {desktopItems.map(renderClientChip)}
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>

          {/* ==================== STEP 3: VISUAL 3-TIER MODEL SLOTS WITH ICONS & DROPDOWN ==================== */}
          <div className="flex flex-col gap-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2 flex-wrap">
                <StepNumberBadge n={3} />
                <span className="text-[13px] font-bold text-[var(--text-primary)]">
                  三档模型自动对位
                </span>
                <span className="text-[10.5px] font-semibold px-2 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-secondary)] inline-flex items-center gap-1">
                  <Check className="h-3 w-3 text-[var(--accent)]" />
                  <span>已按最佳组合自动填好</span>
                </span>
              </div>
              <span className="text-[11.5px] text-[var(--text-muted)]">
                点右侧 ▾ 可切换预设模型，也可直接输入新模型名
              </span>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
              {(
                [
                  {
                    testId: "plan-tier-opus",
                    title: "深度思考档",
                    badge: "Opus 槽",
                    desc: "复杂架构规划与疑难 Debug",
                    Icon: Brain,
                    iconTone: "bg-[var(--accent-soft)] text-[var(--accent)]",
                    value: opusModel,
                    onChange: setOpusModel,
                  },
                  {
                    testId: "plan-tier-sonnet",
                    title: "日常主力档",
                    badge: "Sonnet 默认槽",
                    desc: "日常写代码与工具默认启动模型",
                    Icon: Zap,
                    iconTone: "bg-[var(--accent-soft)] text-[var(--accent)]",
                    value: sonnetModel,
                    onChange: setSonnetModel,
                  },
                  {
                    testId: "plan-tier-haiku",
                    title: "轻量快速档",
                    badge: "Haiku 子任务槽",
                    desc: "后台搜文件、起标题，省额度不卡",
                    Icon: Feather,
                    iconTone: "bg-[var(--accent-soft)] text-[var(--accent)]",
                    value: haikuModel,
                    onChange: setHaikuModel,
                  },
                ] as const
              ).map((slot) => {
                const SlotIcon = slot.Icon;
                return (
                  <div
                    key={slot.testId}
                    className="rounded-[12px] border border-[var(--border)] bg-[var(--bg-subtle)]/40 p-3 flex flex-col justify-between gap-2"
                  >
                    <div className="flex items-center justify-between gap-1.5">
                      <span className="inline-flex items-center gap-1.5 min-w-0">
                        <span
                          className={`h-6 w-6 rounded-[7px] inline-flex items-center justify-center shrink-0 ${slot.iconTone}`}
                        >
                          <SlotIcon className="h-3.5 w-3.5" />
                        </span>
                        <span className="text-[12.5px] font-bold text-[var(--text-primary)] truncate">
                          {slot.title}
                        </span>
                      </span>
                      <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--bg-card)] border border-[var(--border)] text-[var(--text-muted)] shrink-0">
                        {slot.badge}
                      </span>
                    </div>

                    <span className="text-[11px] text-[var(--text-muted)]">{slot.desc}</span>

                    <TierModelSelector
                      testId={slot.testId}
                      value={slot.value}
                      onChange={slot.onChange}
                      candidates={candidateModels}
                      vendorName={displayVendorName}
                      vendorBaseUrl={baseUrl || preset?.baseUrl}
                      vendorProtocol={protocol}
                    />
                  </div>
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

          {/* Footer */}
          <div className="flex flex-wrap items-center justify-between gap-2 pt-3 border-t border-[var(--border)]">
            <div className="flex items-center gap-3 min-w-0">
              <span className="hidden min-[620px]:inline-flex items-center gap-1.5 text-[11.5px] text-[var(--text-muted)] truncate">
                <TakoBrandMark className="h-3.5 w-3.5 rounded-[3.5px] shrink-0" />
                <span>
                  未点亮的客户端继续由 <b className="text-[var(--text-primary)]">Tako 官方算力</b> 守护
                </span>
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
                className="h-[33px] px-3 rounded-[8.5px] text-[12px] font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] cursor-pointer"
              >
                取消
              </button>
              <button
                type="submit"
                data-testid="plan-save-submit"
                disabled={saving}
                className="tako-btn-press h-[33px] px-4 rounded-[8.5px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
              >
                <Check className="h-3.5 w-3.5" />
                <span>{saving ? "保存同步中..." : "保存并同步至客户端"}</span>
              </button>
            </div>
          </div>
        </form>
      </div>
    </div>
  );
}
