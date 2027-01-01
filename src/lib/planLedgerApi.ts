import { invoke } from "@tauri-apps/api/core";

export type ProtocolDialect =
  | "open_ai_chat"
  | "open_ai_responses"
  | "anthropic_messages"
  | "gemini_native";

export type PlanKind =
  | "official"
  | "tako_payg"
  | "cloud_seats"
  | "third_party_token_plan";

export type BudgetWindowKind = "rolling5h" | "daily" | "weekly" | "monthly30d";

export type QuotaTrackerSpec =
  | { mode: "none" }
  | {
      mode: "http_probe";
      endpoint_path: string;
      remain_json_path: string;
      total_json_path?: string | null;
      used_json_path?: string | null;
      unit_scale?: number;
      currency_label?: string;
    }
  | {
      mode: "local_budget";
      window: BudgetWindowKind;
      max_total_tokens?: number | null;
      max_requests?: number | null;
      anchor_epoch_secs?: number;
    };

export interface ComputePlan {
  id: string;
  name: string;
  kind: PlanKind;
  protocol: ProtocolDialect;
  baseUrl: string;
  anthropicBaseUrl?: string | null;
  secretHandle: string;
  maskedKey: string;
  appendToMenus?: boolean;
  models?: string[];
  opusModel?: string | null;
  sonnetModel?: string | null;
  haikuModel?: string | null;
  modelMappings: Record<string, string>;
  defaultUpstreamModel?: string | null;
  extraHeaders?: Record<string, string>;
  quotaTracker: QuotaTrackerSpec;
  enabled: boolean;
  updatedAtMs: number;
}

export interface PlanRegistry {
  schemaVersion: number;
  defaultPlanId: string;
  clientBindings: Record<string, string>;
  cliBindings: Record<string, string>;
  plans: ComputePlan[];
}

export interface UpsertPlanInput {
  id?: string | null;
  name: string;
  kind: PlanKind;
  protocol: ProtocolDialect;
  baseUrl: string;
  anthropicBaseUrl?: string | null;
  rawApiKey?: string | null;
  existingSecretHandle?: string | null;
  appendToMenus?: boolean;
  models?: string[];
  opusModel?: string | null;
  sonnetModel?: string | null;
  haikuModel?: string | null;
  modelMappings?: Record<string, string>;
  defaultUpstreamModel?: string | null;
  extraHeaders?: Record<string, string>;
  quotaTracker?: QuotaTrackerSpec;
  enabled?: boolean;
}

export interface PlanQuotaStatus {
  planId: string;
  mode: string;
  remaining?: number | null;
  total?: number | null;
  used?: number | null;
  remainingPct?: number | null;
  currencyLabel: string;
  checkedAtMs: number;
  error?: string | null;
}

export interface UsageEventRecord {
  tsMs: number;
  clientId: string;
  planId: string;
  planName: string;
  model: string;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  ttftMs?: number | null;
  durationMs: number;
  statusCode: number;
}

export interface PlanUsageBreakdown {
  planId: string;
  planName: string;
  requests: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
}

export interface ClientUsageBreakdown {
  clientId: string;
  requests: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
}

export interface UsageTimeBucket {
  bucketTsMs: number;
  label: string;
  requests: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
}

export interface LedgerSummary {
  windowHours: number;
  totalRequests: number;
  successRequests: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  avgTtftMs?: number | null;
  byPlan: PlanUsageBreakdown[];
  byClient: ClientUsageBreakdown[];
  series: UsageTimeBucket[];
}

export interface DoctorStepTrace {
  tool: string;
  summary: string;
  ok: boolean;
}

export interface ProposedPlanDraft {
  existingPlanId?: string | null;
  name: string;
  baseUrl: string;
  protocol: ProtocolDialect;
  secretHandle?: string | null;
  maskedKey: string;
  discoveredModels: string[];
  recommendedMappings: Record<string, string>;
  quotaTracker: QuotaTrackerSpec;
  probeVerified: boolean;
  probeLatencyMs?: number | null;
  warnings: string[];
  toolTrace: DoctorStepTrace[];
}

export interface ClientHealthFinding {
  clientId: string;
  severity: "info" | "warn" | "error" | string;
  issueCode: string;
  summary: string;
  targetPath: string;
  canAutoRepair: boolean;
}

export interface DoctorUndoReceipt {
  snapshotId: string;
  createdAtMs: number;
  summary: string;
  filesBackedUp: string[];
}

export interface DoctorChatTurnMessage {
  role: "user" | "assistant";
  text: string;
}

export interface DoctorChatTurnInput {
  userMessage: string;
  history?: DoctorChatTurnMessage[];
  allowAutoFix?: boolean;
}

export type DoctorActionKind =
  | "repaired_config"
  | "restarted_gateway"
  | "healthy_check"
  | "created_plan"
  | "bound_client"
  | "restored_official"
  | "quota_report"
  | "undone_change";

export interface DoctorActionCard {
  kind: DoctorActionKind;
  title: string;
  detail: string;
  clientId?: string | null;
  planId?: string | null;
  planKind?: PlanKind | null;
  protocol?: ProtocolDialect | null;
  baseUrl?: string | null;
  undoSnapshotId?: string | null;
  ok: boolean;
}

export interface DoctorChatReply {
  maskedUserText: string;
  hadSecretRedacted: boolean;
  replyText: string;
  actions: DoctorActionCard[];
  createdPlan?: ComputePlan | null;
  pendingPlanDraft?: ProposedPlanDraft | null;
  suggestedReplies: string[];
}

export type PackId =
  | "cloud-seats"
  | "tako-cli"
  | "client-harness"
  | "doctor-harness"
  | "web-deploy"
  | "remote-and-hub";

export interface PackStatusSnapshot {
  id: PackId;
  title: string;
  subtitle: string;
  installed: boolean;
  enabled: boolean;
  activeVersion?: string | null;
  sha256?: string | null;
  diskBytes: number;
  circuitBrokenReason?: string | null;
}

export interface KernelHotSwapStatus {
  activeVersion: string;
  stage: string;
  stagedVersion?: string | null;
  lastVerifiedVersion?: string | null;
  rollbackCount: number;
  totalSwapCount: number;
}

export const planLedgerApi = {
  getPlanRegistry: () => invoke<PlanRegistry>("get_plan_registry"),
  upsertComputePlan: (input: UpsertPlanInput) =>
    invoke<ComputePlan>("upsert_compute_plan", { input }),
  removeComputePlan: (planId: string) =>
    invoke<PlanRegistry>("remove_compute_plan", { planId }),
  setDefaultComputePlan: (planId: string) =>
    invoke<PlanRegistry>("set_default_compute_plan", { planId }),
  bindClientComputePlan: (
    clientKey: string,
    isCli: boolean,
    planId: string | null,
  ) =>
    invoke<PlanRegistry>("bind_client_compute_plan", {
      clientKey,
      isCli,
      planId,
    }),
  probePlanQuota: (planId: string) =>
    invoke<PlanQuotaStatus>("probe_plan_quota", { planId }),

  getUsageLedgerSummary: (
    windowHours: number,
    planFilter?: string | null,
    clientFilter?: string | null,
  ) =>
    invoke<LedgerSummary>("get_usage_ledger_summary", {
      windowHours,
      planFilter: planFilter || null,
      clientFilter: clientFilter || null,
    }),
  getUsageRecentEvents: (
    limit: number,
    offset = 0,
    planFilter?: string | null,
    clientFilter?: string | null,
  ) =>
    invoke<UsageEventRecord[]>("get_usage_recent_events", {
      limit,
      offset,
      planFilter: planFilter || null,
      clientFilter: clientFilter || null,
    }),
  clearUsageLedger: () => invoke<void>("clear_usage_ledger"),

  doctorAnalyzePlanDoc: (
    rawDoc: string,
    explicitApiKey?: string | null,
    runLiveProbe = true,
  ) =>
    invoke<ProposedPlanDraft>("doctor_analyze_plan_doc", {
      rawDoc,
      explicitApiKey: explicitApiKey || null,
      runLiveProbe,
    }),
  doctorDiagnoseClients: () =>
    invoke<ClientHealthFinding[]>("doctor_diagnose_clients"),
  doctorRepairClientConfig: (targetPath: string) =>
    invoke<DoctorUndoReceipt>("doctor_repair_client_config", { targetPath }),
  doctorListUndoSnapshots: () =>
    invoke<DoctorUndoReceipt[]>("doctor_list_undo_snapshots"),
  doctorUndoRepair: (snapshotId: string) =>
    invoke<void>("doctor_undo_repair", { snapshotId }),
  doctorChatTurn: (input: DoctorChatTurnInput) =>
    invoke<DoctorChatReply>("doctor_chat_turn", { input }),

  listDynamicPacks: () => invoke<PackStatusSnapshot[]>("list_dynamic_packs"),
  enableDynamicPack: (packId: PackId) =>
    invoke<PackStatusSnapshot>("enable_dynamic_pack", { packId }),
  uninstallDynamicPack: (packId: PackId) =>
    invoke<PackStatusSnapshot>("uninstall_dynamic_pack", { packId }),
  getKernelHotswapStatus: () =>
    invoke<KernelHotSwapStatus>("get_kernel_hotswap_status"),
};
