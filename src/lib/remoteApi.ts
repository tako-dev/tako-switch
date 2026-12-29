import { invoke, isTauri } from "@tauri-apps/api/core";

/**
 * 与 02-http-openapi-contract.yaml / 03-ws-device-mesh-protocol.md
 * 完全一致的跨端协同与本机同步类型定义。
 */
export type MeshClientId =
  | "agy"
  | "claude"
  | "codex"
  | "workbuddy"
  | "grok"
  | "pi"
  | "traex"
  | "gemini"
  | "dsh-tako";

export type MeshSessionStatus =
  | "running"
  | "waiting_approval"
  | "idle_online"
  | "offline_resumable";

export type DeviceBindStatus =
  | "unbound"
  | "pending_approval"
  | "approved_pending_claim"
  | "active"
  | "revoked"
  | "enterprise_not_supported";

export type DevicePlatform = "macos" | "windows" | "linux";

export type DeviceTaskOrigin = "mobile_text" | "desktop";

export type DeviceTaskAction = "launch" | "chat" | "read" | "list";

export type DeviceTaskStatus =
  | "queued"
  | "running"
  | "awaiting_approval"
  | "done"
  | "rejected"
  | "cancelled"
  | "failed";

export interface SyncSourceStatus {
  id: string;
  name: string;
  last_sync_at: number;
  count_text: string;
  local_info: string;
  item_count?: number;
}

export interface MeshPendingInteractionQuestion {
  question: string;
  options: string[];
  multi_select?: boolean;
}

export interface MeshPendingInteraction {
  id?: string;
  kind?: string;
  tool_name?: string;
  summary?: string;
  command?: string;
  file_path?: string;
  diff_preview?: string;
  questions?: MeshPendingInteractionQuestion[];
  can_respond_remotely?: boolean;
  created_at?: number;
}

export interface MeshLastTurnSummary {
  completed_at?: number;
  duration_ms?: number;
  tool_count?: number;
  stop_reason?: string;
  model?: string;
}

export interface MeshSessionBrief {
  session_id: string;
  client: MeshClientId;
  status: MeshSessionStatus;
  title: string;
  cwd?: string;
  preview?: string;
  model?: string;
  updated_at?: number;
  git_branch?: string;
  current_activity?: string;
  pending_interaction?: MeshPendingInteraction;
  last_turn_summary?: MeshLastTurnSummary;
}

export interface TaskApprovalPayload {
  branch_name?: string;
  worktree_path?: string;
  repo_root?: string;
  base_commit?: string;
  changed_files?: string[];
  diff_stat?: string;
  diff_preview?: string;
  expires_at?: number;
}

export interface RemoteTaskItem {
  id: string;
  device_id: string;
  origin: DeviceTaskOrigin;
  action: DeviceTaskAction;
  target_client?: MeshClientId;
  model?: string;
  session_id?: string;
  cwd?: string;
  instruction: string;
  status: DeviceTaskStatus;
  approval_payload?: TaskApprovalPayload | null;
  result_summary?: string;
  created_at: number;
  updated_at: number;
}

export interface RemoteAuditEntry {
  id: string;
  tsMs: number;
  method: string;
  summary: string;
  ok: boolean;
  riskLevel: string;
}

export interface RemoteControlStatus {
  keepAwake: boolean;
  keepAwakeActive: boolean;
  keepAwakeBackend: string;
  remoteControlEnabled: boolean;
  remoteControlRequireConfirm: boolean;
  remoteControlHasPin: boolean;
  activeRemoteOps: number;
  auditLog: RemoteAuditEntry[];
}

export interface RemoteControlPrefsPayload {
  keepAwake?: boolean;
  remoteControlEnabled?: boolean;
  remoteControlRequireConfirm?: boolean;
  newPin?: string | null;
  clearPin?: boolean;
}

export interface RemoteDeviceState {
  deviceId: string;
  deviceName: string;
  platform: DevicePlatform;
  switchVersion: string;
  hubAllowed: boolean;
  bindStatus: DeviceBindStatus;
  online: boolean;
  remoteEnabled: boolean;
  requireConfirm: boolean;
  syncing: boolean;
  lastSeenAt?: number | null;
  lastSyncAt?: number | null;
  syncDirs: string[];
  syncSources: SyncSourceStatus[];
  meshSessions: MeshSessionBrief[];
  activeTasks: RemoteTaskItem[];
  lastError?: string | null;
  baseUrl?: string | null;
  defaultWorkspace?: string | null;
  vectorEngineSummary?: string | null;
}

export const MESH_CLIENT_LABELS: Record<MeshClientId, string> = {
  agy: "Antigravity",
  claude: "Claude",
  codex: "Codex",
  workbuddy: "WorkBuddy",
  grok: "Grok",
  pi: "Pi",
  traex: "TraeX",
  gemini: "Gemini",
  "dsh-tako": "DeepSeek",
};

const VALID_BIND_STATUSES = new Set<DeviceBindStatus>([
  "unbound",
  "pending_approval",
  "approved_pending_claim",
  "active",
  "revoked",
  "enterprise_not_supported",
]);

const VALID_PLATFORMS = new Set<DevicePlatform>(["macos", "windows", "linux"]);

const VALID_SESSION_STATUSES = new Set<MeshSessionStatus>([
  "running",
  "waiting_approval",
  "idle_online",
  "offline_resumable",
]);

const VALID_TASK_STATUSES = new Set<DeviceTaskStatus>([
  "queued",
  "running",
  "awaiting_approval",
  "done",
  "rejected",
  "cancelled",
  "failed",
]);

const VALID_TASK_ACTIONS = new Set<DeviceTaskAction>([
  "launch",
  "chat",
  "read",
  "list",
]);

const VALID_MESH_CLIENTS = new Set<MeshClientId>([
  "agy",
  "claude",
  "codex",
  "workbuddy",
  "grok",
  "pi",
  "traex",
  "gemini",
  "dsh-tako",
]);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function asString(value: unknown, fallback = ""): string {
  return typeof value === "string" ? value : fallback;
}

function asOptionalString(value: unknown): string | undefined {
  return typeof value === "string" && value.length > 0 ? value : undefined;
}

function asNumber(value: unknown, fallback = 0): number {
  return typeof value === "number" && Number.isFinite(value) ? value : fallback;
}

function asNullableNumber(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function normalizeMeshClientId(value: unknown): MeshClientId | undefined {
  if (typeof value !== "string") return undefined;
  const raw = value.trim().toLowerCase();
  if (!raw) return undefined;
  const mapped =
    raw === "antigravity" ? "agy" : raw === "claude-code" ? "claude" : raw;
  return VALID_MESH_CLIENTS.has(mapped as MeshClientId)
    ? (mapped as MeshClientId)
    : undefined;
}

function normalizeBindStatus(value: unknown): DeviceBindStatus {
  if (typeof value === "string" && VALID_BIND_STATUSES.has(value as DeviceBindStatus)) {
    return value as DeviceBindStatus;
  }
  return "unbound";
}

function normalizePlatform(value: unknown): DevicePlatform {
  if (typeof value === "string" && VALID_PLATFORMS.has(value as DevicePlatform)) {
    return value as DevicePlatform;
  }
  return "macos";
}

function normalizeSyncSource(raw: unknown): SyncSourceStatus | null {
  if (!isRecord(raw)) return null;
  const id = asString(raw.id);
  const name = asString(raw.name, id || "本机文档");
  const itemCount =
    typeof raw.item_count === "number" && Number.isFinite(raw.item_count)
      ? raw.item_count
      : typeof raw.itemCount === "number" && Number.isFinite(raw.itemCount)
        ? raw.itemCount
        : undefined;
  return {
    id: id || "docs",
    name,
    last_sync_at: asNumber(raw.last_sync_at ?? raw.lastSyncAt, 0),
    count_text: asString(
      raw.count_text ?? raw.countText,
      typeof itemCount === "number" ? `${itemCount} 篇笔记` : "已同步",
    ),
    local_info: asString(raw.local_info ?? raw.localInfo, "仅留本机目录"),
    item_count: itemCount,
  };
}

function normalizePendingInteraction(
  raw: unknown,
): MeshPendingInteraction | undefined {
  if (!isRecord(raw)) return undefined;
  const rawQuestions = Array.isArray(raw.questions) ? raw.questions : undefined;
  const questions: MeshPendingInteractionQuestion[] | undefined = rawQuestions
    ? rawQuestions
        .map((q): MeshPendingInteractionQuestion | null => {
          if (!isRecord(q)) return null;
          const question = asOptionalString(q.question);
          if (!question) return null;
          const options = Array.isArray(q.options)
            ? q.options.filter((o): o is string => typeof o === "string")
            : [];
          const multi = q.multi_select ?? q.multiSelect;
          return {
            question,
            options,
            ...(typeof multi === "boolean" ? { multi_select: multi } : {}),
          };
        })
        .filter((q): q is MeshPendingInteractionQuestion => q !== null)
    : undefined;
  const id = asOptionalString(raw.id);
  const kind = asOptionalString(raw.kind);
  const toolName = asOptionalString(raw.tool_name ?? raw.toolName);
  const summary = asOptionalString(raw.summary);
  const command = asOptionalString(raw.command);
  const filePath = asOptionalString(raw.file_path ?? raw.filePath);
  const diffPreview = asOptionalString(raw.diff_preview ?? raw.diffPreview);
  const canRespond = raw.can_respond_remotely ?? raw.canRespondRemotely;
  const createdAt = raw.created_at ?? raw.createdAt;
  const hasQuestions = Boolean(questions && questions.length > 0);
  const hasCanRespond = typeof canRespond === "boolean";
  const hasCreatedAt =
    typeof createdAt === "number" && Number.isFinite(createdAt);

  if (
    !id &&
    !kind &&
    !toolName &&
    !summary &&
    !command &&
    !filePath &&
    !diffPreview &&
    !hasQuestions &&
    !hasCanRespond &&
    !hasCreatedAt
  ) {
    return undefined;
  }

  return {
    id,
    kind,
    tool_name: toolName,
    summary,
    command,
    file_path: filePath,
    diff_preview: diffPreview,
    ...(hasQuestions ? { questions } : {}),
    ...(hasCanRespond ? { can_respond_remotely: canRespond } : {}),
    ...(hasCreatedAt ? { created_at: createdAt } : {}),
  };
}

function normalizeLastTurnSummary(
  raw: unknown,
): MeshLastTurnSummary | undefined {
  if (!isRecord(raw)) return undefined;
  const completedAt = raw.completed_at ?? raw.completedAt;
  const durationMs = raw.duration_ms ?? raw.durationMs;
  const toolCount = raw.tool_count ?? raw.toolCount;
  return {
    ...(typeof completedAt === "number" && Number.isFinite(completedAt)
      ? { completed_at: completedAt }
      : {}),
    ...(typeof durationMs === "number" && Number.isFinite(durationMs)
      ? { duration_ms: durationMs }
      : {}),
    ...(typeof toolCount === "number" && Number.isFinite(toolCount)
      ? { tool_count: toolCount }
      : {}),
    stop_reason: asOptionalString(raw.stop_reason ?? raw.stopReason),
    model: asOptionalString(raw.model),
  };
}

function normalizeMeshSession(raw: unknown): MeshSessionBrief | null {
  if (!isRecord(raw)) return null;
  const sessionId = asString(raw.session_id ?? raw.sessionId);
  if (!sessionId) return null;
  const client = normalizeMeshClientId(raw.client) ?? "claude";
  const rawStatus = asString(raw.status);
  const status: MeshSessionStatus = VALID_SESSION_STATUSES.has(
    rawStatus as MeshSessionStatus,
  )
    ? (rawStatus as MeshSessionStatus)
    : "idle_online";
  const title =
    asOptionalString(raw.title) ||
    asOptionalString(raw.preview) ||
    asOptionalString(raw.sessionId) ||
    asOptionalString(raw.session_id) ||
    "未命名会话";
  const updatedAtRaw = raw.updated_at ?? raw.updatedAt;
  const updatedAt =
    typeof updatedAtRaw === "number" && Number.isFinite(updatedAtRaw)
      ? updatedAtRaw
      : undefined;
  return {
    session_id: sessionId,
    client,
    status,
    title,
    cwd: asOptionalString(raw.cwd),
    preview: asOptionalString(raw.preview),
    model: asOptionalString(raw.model),
    updated_at: updatedAt,
    git_branch: asOptionalString(raw.git_branch ?? raw.gitBranch),
    current_activity: asOptionalString(
      raw.current_activity ?? raw.currentActivity,
    ),
    pending_interaction: normalizePendingInteraction(
      raw.pending_interaction ?? raw.pendingInteraction,
    ),
    last_turn_summary: normalizeLastTurnSummary(
      raw.last_turn_summary ?? raw.lastTurnSummary,
    ),
  };
}

function normalizeApprovalPayload(raw: unknown): TaskApprovalPayload | null {
  if (!isRecord(raw)) return null;
  const changedFilesRaw = raw.changed_files ?? raw.changedFiles;
  const changedFiles = Array.isArray(changedFilesRaw)
    ? changedFilesRaw.filter((f): f is string => typeof f === "string")
    : undefined;
  return {
    branch_name: asOptionalString(raw.branch_name ?? raw.branchName),
    worktree_path: asOptionalString(raw.worktree_path ?? raw.worktreePath),
    repo_root: asOptionalString(raw.repo_root ?? raw.repoRoot),
    base_commit: asOptionalString(raw.base_commit ?? raw.baseCommit),
    changed_files: changedFiles,
    diff_stat: asOptionalString(raw.diff_stat ?? raw.diffStat),
    diff_preview: asOptionalString(raw.diff_preview ?? raw.diffPreview),
    expires_at:
      typeof raw.expires_at === "number"
        ? raw.expires_at
        : typeof raw.expiresAt === "number"
          ? raw.expiresAt
          : undefined,
  };
}

function normalizeRemoteTask(
  raw: unknown,
  fallbackDeviceId: string,
): RemoteTaskItem | null {
  if (!isRecord(raw)) return null;
  const id = asString(raw.id ?? raw.taskId ?? raw.task_id);
  if (!id) return null;
  const rawOrigin = asString(raw.origin);
  const origin: DeviceTaskOrigin =
    rawOrigin === "desktop" ? "desktop" : "mobile_text";
  const rawAction = asString(raw.action);
  const action: DeviceTaskAction = VALID_TASK_ACTIONS.has(
    rawAction as DeviceTaskAction,
  )
    ? (rawAction as DeviceTaskAction)
    : "launch";
  const rawStatus = asString(raw.status);
  const status: DeviceTaskStatus = VALID_TASK_STATUSES.has(
    rawStatus as DeviceTaskStatus,
  )
    ? (rawStatus as DeviceTaskStatus)
    : "running";
  const updatedAt = asNumber(
    raw.updated_at ??
      raw.updatedAt ??
      raw.startedAt ??
      raw.started_at ??
      raw.created_at ??
      raw.createdAt,
    0,
  );
  const createdAt = asNumber(
    raw.created_at ?? raw.createdAt ?? raw.startedAt ?? raw.started_at,
    updatedAt,
  );
  return {
    id,
    device_id: asString(raw.device_id ?? raw.deviceId, fallbackDeviceId),
    origin,
    action,
    target_client: normalizeMeshClientId(raw.target_client ?? raw.targetClient),
    model: asOptionalString(raw.model),
    session_id: asOptionalString(raw.session_id ?? raw.sessionId),
    cwd: asOptionalString(raw.cwd),
    instruction: asString(raw.instruction, "远程任务"),
    status,
    approval_payload: normalizeApprovalPayload(
      raw.approval_payload ?? raw.approvalPayload,
    ),
    result_summary: asOptionalString(raw.result_summary ?? raw.resultSummary),
    created_at: createdAt,
    updated_at: updatedAt,
  };
}

export function isFullRemoteState(raw: unknown): raw is Record<string, unknown> {
  if (!isRecord(raw)) return false;
  const hasDeviceId =
    typeof raw.deviceId === "string" || typeof raw.device_id === "string";
  const hasRemoteEnabled =
    typeof raw.remoteEnabled === "boolean" ||
    typeof raw.remote_enabled === "boolean";
  return hasDeviceId && hasRemoteEnabled;
}

export function normalizeRemoteState(raw: unknown): RemoteDeviceState {
  const src = isRecord(raw) ? raw : {};
  const deviceId = asString(src.deviceId ?? src.device_id);
  const syncDirsRaw = src.syncDirs ?? src.sync_dirs;
  const syncDirs = Array.isArray(syncDirsRaw)
    ? syncDirsRaw.filter((item): item is string => typeof item === "string")
    : [];
  const syncSourcesRaw = src.syncSources ?? src.sync_sources;
  const syncSources = Array.isArray(syncSourcesRaw)
    ? syncSourcesRaw
        .map(normalizeSyncSource)
        .filter((item): item is SyncSourceStatus => item !== null)
    : [];
  const meshSessionsRaw = src.meshSessions ?? src.mesh_sessions;
  const meshSessions = Array.isArray(meshSessionsRaw)
    ? meshSessionsRaw
        .map(normalizeMeshSession)
        .filter((item): item is MeshSessionBrief => item !== null)
    : [];
  const activeTasksRaw = src.activeTasks ?? src.active_tasks;
  const activeTasks = Array.isArray(activeTasksRaw)
    ? activeTasksRaw
        .map((item) => normalizeRemoteTask(item, deviceId))
        .filter((item): item is RemoteTaskItem => item !== null)
    : [];
  const lastSyncFromSources = syncSources.reduce<number | null>((acc, s) => {
    if (s.last_sync_at <= 0) return acc;
    return acc === null ? s.last_sync_at : Math.max(acc, s.last_sync_at);
  }, null);

  return {
    deviceId,
    deviceName: asString(src.deviceName ?? src.device_name, "本机"),
    platform: normalizePlatform(src.platform),
    switchVersion: asString(src.switchVersion ?? src.switch_version),
    hubAllowed: (src.hubAllowed ?? src.hub_allowed) === true,
    bindStatus: normalizeBindStatus(src.bindStatus ?? src.status ?? "unbound"),
    online: Boolean(src.online),
    remoteEnabled: Boolean(src.remoteEnabled ?? src.remote_enabled),
    requireConfirm: Boolean(src.requireConfirm ?? src.require_confirm),
    syncing: Boolean(src.syncing),
    lastSeenAt: asNullableNumber(src.lastSeenAt ?? src.last_seen_at),
    lastSyncAt:
      asNullableNumber(src.lastSyncAt ?? src.last_sync_at) ?? lastSyncFromSources,
    syncDirs,
    syncSources,
    meshSessions,
    activeTasks,
    lastError:
      typeof (src.lastError ?? src.last_error) === "string"
        ? asString(src.lastError ?? src.last_error)
        : null,
    baseUrl:
      typeof (src.baseUrl ?? src.base_url) === "string"
        ? asString(src.baseUrl ?? src.base_url)
        : null,
    defaultWorkspace:
      typeof (src.defaultWorkspace ?? src.default_workspace) === "string"
        ? asString(src.defaultWorkspace ?? src.default_workspace)
        : null,
    vectorEngineSummary:
      typeof (src.vectorEngineSummary ?? src.vector_engine_summary) === "string"
        ? asString(src.vectorEngineSummary ?? src.vector_engine_summary)
        : null,
  };
}

const DEFAULT_REMOTE_HUB_URL = "https://tako.shiroha.tech/hub";
const CONTROL_OR_QUOTE_RE = /[\u0000-\u001f\u007f'"]/;
const HTTP_SCHEME_PREFIX_RE = /^https?:\/\/[^/]/i;

function isValidHttpHostname(hostname: string): boolean {
  const h = hostname.trim();
  if (
    !h ||
    h === "." ||
    h === ".." ||
    h.startsWith("-") ||
    h.endsWith("-") ||
    h.includes("_")
  ) {
    return false;
  }
  if (h.toLowerCase() === "localhost") {
    return true;
  }
  // IPv6 literal (WHATWG URL retains surrounding brackets)
  if (h.startsWith("[") && h.endsWith("]")) {
    const inner = h.slice(1, -1);
    return (
      inner.length >= 2 &&
      inner.length <= 45 &&
      inner.includes(":") &&
      !inner.includes(":::") &&
      /^[0-9a-fA-F:.]+$/.test(inner)
    );
  }
  // IPv4 literal: exactly 4 octets in 0..255
  if (/^\d+(?:\.\d+)*$/.test(h)) {
    const parts = h.split(".");
    if (parts.length !== 4) return false;
    return parts.every(
      (part) => /^(?:0|[1-9]\d{0,2})$/.test(part) && Number(part) <= 255,
    );
  }
  // Valid FQDN
  if (h.length > 253 || h.startsWith(".") || h.endsWith(".") || h.includes("..")) {
    return false;
  }
  const labels = h.split(".");
  if (labels.length < 2) return false;
  const validLabels = labels.every((label) =>
    /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/i.test(label),
  );
  if (!validLabels) return false;
  const tld = labels[labels.length - 1];
  return /^(?:[a-z]{2,63}|xn--[a-z0-9-]{2,59})$/i.test(tld);
}

function parseValidatedRemoteHttpUrl(baseUrl?: string | null): URL | null {
  const candidate = (baseUrl ?? "").trim();
  if (
    !candidate ||
    CONTROL_OR_QUOTE_RE.test(candidate) ||
    !HTTP_SCHEME_PREFIX_RE.test(candidate)
  ) {
    return null;
  }
  const rawAuthority = candidate.replace(/^https?:\/\//i, "").split(/[/?#]/, 1)[0] ?? "";
  if (!rawAuthority || rawAuthority.includes("@")) {
    return null;
  }
  const rawHost = rawAuthority.startsWith("[")
    ? rawAuthority.slice(0, rawAuthority.indexOf("]") + 1)
    : rawAuthority.split(":", 1)[0];
  if (!isValidHttpHostname(rawHost)) {
    return null;
  }
  try {
    const parsed = new URL(candidate);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
      return null;
    }
    if (parsed.username || parsed.password) {
      return null;
    }
    if (!isValidHttpHostname(parsed.hostname)) {
      return null;
    }
    return parsed;
  } catch {
    return null;
  }
}

export function buildRemoteHubUrl(baseUrl?: string | null): string {
  const parsed = parseValidatedRemoteHttpUrl(baseUrl);
  if (!parsed) {
    return DEFAULT_REMOTE_HUB_URL;
  }
  const prefix = parsed.pathname.replace(/\/+$/, "");
  parsed.pathname = prefix || "/hub";
  parsed.search = "";
  parsed.hash = "";
  return parsed.toString();
}

export function buildRemoteAuthorizeUrl(baseUrl?: string | null): string {
  const parsed = new URL(buildRemoteHubUrl(baseUrl));
  const prefix = parsed.pathname.replace(/\/+$/, "");
  parsed.pathname = `${prefix}/`;
  parsed.search = "";
  parsed.hash = "";
  parsed.searchParams.set("open", "devices");
  return parsed.toString();
}

export function extractProjectFolderName(cwd?: string | null): string {
  const raw = (cwd ?? "").trim().replace(/[\\/]+$/, "");
  if (!raw) return "";
  const parts = raw.split(/[\\/]/).filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : raw;
}

export function formatRelativeTime(timestamp?: number | null): string {
  if (!timestamp || timestamp <= 0) return "未同步";
  const ms = timestamp < 1_000_000_000_000 ? timestamp * 1000 : timestamp;
  const diffSec = Math.max(0, Math.floor((Date.now() - ms) / 1000));
  if (diffSec < 60) return "刚刚";
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin} 分钟前`;
  const diffHour = Math.floor(diffMin / 60);
  if (diffHour < 24) return `${diffHour} 小时前`;
  const date = new Date(ms);
  const mm = String(date.getMonth() + 1).padStart(2, "0");
  const dd = String(date.getDate()).padStart(2, "0");
  return `${mm}-${dd}`;
}

export function isTaskActive(status: DeviceTaskStatus): boolean {
  return (
    status === "queued" ||
    status === "running" ||
    status === "awaiting_approval"
  );
}

function isPreviewRemoteAllowed(): boolean {
  if (typeof window === "undefined") return false;
  return new URLSearchParams(window.location.search).get("remote") === "1";
}

// 非 Tauri 浏览器预览模式下的静态演示状态（仅内存中模拟交互）
function createPreviewRemoteState(): RemoteDeviceState {
  const now = Date.now();
  return {
    deviceId: "preview-macbook-0001",
    deviceName: "MacBook Pro",
    platform: "macos",
    switchVersion: "2.4.25",
    hubAllowed: isPreviewRemoteAllowed(),
    bindStatus: "active",
    online: true,
    remoteEnabled: true,
    requireConfirm: true,
    syncing: false,
    lastSeenAt: now,
    lastSyncAt: now - 3 * 60 * 1000,
    syncDirs: ["~/TakoVault", "~/Documents/Notes"],
    syncSources: [
      {
        id: "docs",
        name: "本机文档",
        last_sync_at: now - 3 * 60 * 1000,
        count_text: "64 篇笔记",
        local_info: "仅留本机目录",
        item_count: 64,
      },
      {
        id: "wx",
        name: "微信",
        last_sync_at: now - 12 * 60 * 1000,
        count_text: "已整理 1,420 条",
        local_info: "1.8 GB 仅留本机",
        item_count: 1420,
      },
      {
        id: "mail",
        name: "QQ 邮箱",
        last_sync_at: now - 45 * 1000,
        count_text: "已整理 386 封",
        local_info: "420 MB 仅留本机",
        item_count: 386,
      },
    ],
    meshSessions: [
      {
        session_id: "sess-claude-01",
        client: "claude",
        status: "running",
        title: "主站稳定性巡检与日志分析",
        cwd: "~/workspace/tako",
      },
      {
        session_id: "sess-agy-02",
        client: "agy",
        status: "idle_online",
        title: "移动端交互细节复核",
        cwd: "~/workspace/switch",
      },
    ],
    activeTasks: [
      {
        id: "task-preview-01",
        device_id: "preview-macbook-0001",
        origin: "mobile_text",
        action: "launch",
        target_client: "claude",
        cwd: "~/workspace/switch",
        instruction: "修复断连立即重试为退避重连并运行检查",
        status: "awaiting_approval",
        approval_payload: {
          branch_name: "tako/task-preview",
          changed_files: ["src/lib/ws.ts", "src/lib/ws.test.ts"],
          diff_stat: "2 files changed, 28 insertions(+), 6 deletions(-)",
        },
        created_at: now - 2 * 60 * 1000,
        updated_at: now - 30 * 1000,
      },
      {
        id: "task-preview-02",
        device_id: "preview-macbook-0001",
        origin: "desktop",
        action: "chat",
        target_client: "codex",
        instruction: "巡检本机构建产物与依赖版本",
        status: "running",
        created_at: now - 5 * 60 * 1000,
        updated_at: now - 60 * 1000,
      },
    ],
    lastError: null,
    vectorEngineSummary:
      "系统自动调度 · 混合召回（SQL 精确 + WeMM-Omni 512d · pgvector HNSW）",
  };
}

let previewState: RemoteDeviceState | null = null;

function getPreviewState(): RemoteDeviceState {
  if (!previewState) {
    previewState = createPreviewRemoteState();
  }
  return previewState;
}

function clonePreviewState(state: RemoteDeviceState): RemoteDeviceState {
  return {
    ...state,
    syncDirs: [...state.syncDirs],
    syncSources: state.syncSources.map((s) => ({ ...s })),
    meshSessions: state.meshSessions.map((s) => ({ ...s })),
    activeTasks: state.activeTasks.map((t) => ({ ...t })),
  };
}

const REMOTE_STATE_FRESH_MS = 5_000;

export class RemoteStateStaleError extends Error {
  constructor(
    message = "Remote state was cleared while the cached snapshot was pending",
  ) {
    super(message);
    this.name = "RemoteStateStaleError";
  }
}

export function isRemoteStateStaleError(
  err: unknown,
): err is RemoteStateStaleError {
  return (
    err instanceof RemoteStateStaleError ||
    (typeof err === "object" &&
      err !== null &&
      (err as { name?: unknown }).name === "RemoteStateStaleError")
  );
}

let cachedRemoteState: RemoteDeviceState | null = null;
let cachedAtMs = 0;
let cacheEpoch = 0;
let opSeq = 0;
let minCommitSeq = 0;
let inFlightRefresh: {
  promise: Promise<RemoteDeviceState>;
  force: boolean;
  epoch: number;
  seq: number;
} | null = null;
const remoteStateListeners = new Set<(state: RemoteDeviceState | null) => void>();

function notifyRemoteStateListeners(): void {
  const snapshot = cachedRemoteState;
  for (const listener of remoteStateListeners) {
    listener(snapshot);
  }
}

export function getCachedRemoteState(): RemoteDeviceState | null {
  return cachedRemoteState;
}

function commitCachedState(next: RemoteDeviceState): RemoteDeviceState {
  cachedRemoteState = next;
  cachedAtMs = Date.now();
  notifyRemoteStateListeners();
  return next;
}

export function setCachedRemoteState(next: RemoteDeviceState): RemoteDeviceState {
  // 外部显式写入视为较新快照，作废此前所有在途操作的提交资格。
  opSeq += 1;
  minCommitSeq = opSeq;
  return commitCachedState(next);
}

export function subscribeRemoteState(
  listener: (state: RemoteDeviceState | null) => void,
): () => void {
  remoteStateListeners.add(listener);
  return () => {
    remoteStateListeners.delete(listener);
  };
}

export function clearCachedRemoteState(): void {
  cacheEpoch += 1;
  minCommitSeq = ++opSeq;
  cachedRemoteState = null;
  cachedAtMs = 0;
  inFlightRefresh = null;
  notifyRemoteStateListeners();
}

interface RemoteStateOp {
  epoch: number;
  seq: number;
}

// 权威写操作（本地偏好切换、强制刷新等）在开始时推进 minCommitSeq，
// 使更早启动的在途请求（含非强制轮询）无法在完成时覆盖更新的状态。
function beginAuthoritativeOp(): RemoteStateOp {
  const op = { epoch: cacheEpoch, seq: ++opSeq };
  minCommitSeq = op.seq;
  if (inFlightRefresh !== null && !inFlightRefresh.force) {
    inFlightRefresh = null;
  }
  return op;
}

// 非权威读操作（非强制轮询、getRemoteState）只占位序号，不推进 minCommitSeq，
// 避免并发轮询先完成时反过来阻止仍在途的写操作提交。
function beginNonAuthoritativeOp(): RemoteStateOp {
  return { epoch: cacheEpoch, seq: ++opSeq };
}

function finishOp(
  op: RemoteStateOp,
  next: RemoteDeviceState,
  authoritative: boolean,
): RemoteDeviceState {
  if (op.epoch === cacheEpoch && op.seq >= minCommitSeq) {
    if (authoritative) {
      minCommitSeq = ++opSeq;
    }
    return commitCachedState(next);
  }
  if (op.epoch === cacheEpoch && cachedRemoteState !== null) {
    return cachedRemoteState;
  }
  return next;
}

async function fetchRemoteStateRaw(): Promise<RemoteDeviceState> {
  if (!isTauri()) {
    return {
      ...clonePreviewState(getPreviewState()),
      hubAllowed: isPreviewRemoteAllowed(),
    };
  }
  const raw = await invoke<unknown>("get_remote_state");
  return normalizeRemoteState(raw);
}

async function fetchRefreshRemoteAccessRaw(): Promise<RemoteDeviceState> {
  if (!isTauri()) {
    return {
      ...clonePreviewState(getPreviewState()),
      hubAllowed: isPreviewRemoteAllowed(),
    };
  }
  const raw = await invoke<unknown>("refresh_remote_access");
  return normalizeRemoteState(raw);
}

async function resolveFullState(raw: unknown): Promise<RemoteDeviceState> {
  if (isFullRemoteState(raw)) {
    return normalizeRemoteState(raw);
  }
  return fetchRemoteStateRaw();
}

export interface RefreshRemoteStateOptions {
  force?: boolean;
  silent?: boolean;
}

export function refreshRemoteState(
  options?: RefreshRemoteStateOptions,
): Promise<RemoteDeviceState> {
  const force = options?.force === true;
  if (
    !force &&
    cachedRemoteState !== null &&
    Date.now() - cachedAtMs < REMOTE_STATE_FRESH_MS
  ) {
    const myEpoch = cacheEpoch;
    return Promise.resolve().then(() => {
      if (myEpoch !== cacheEpoch) {
        // 登出/换账号清空缓存后，快路径绝不重发 IPC、不回写也不返回上一账号快照。
        throw new RemoteStateStaleError();
      }
      if (cachedRemoteState !== null) {
        // 同账号代际下若已有更新写入提交，直接返回最新缓存。
        return cachedRemoteState;
      }
      return refreshRemoteState(options);
    });
  }
  if (
    inFlightRefresh !== null &&
    inFlightRefresh.epoch === cacheEpoch &&
    inFlightRefresh.seq >= minCommitSeq &&
    (!force || inFlightRefresh.force)
  ) {
    return inFlightRefresh.promise;
  }

  if (force) {
    const op = beginAuthoritativeOp();
    const promise = fetchRefreshRemoteAccessRaw().then((next) =>
      finishOp(op, next, true),
    );
    const entry = { promise, force: true, epoch: op.epoch, seq: op.seq };
    inFlightRefresh = entry;
    promise.finally(() => {
      if (inFlightRefresh === entry) {
        inFlightRefresh = null;
      }
    });
    return promise;
  }

  const op = beginNonAuthoritativeOp();
  const promise = fetchRemoteStateRaw().then((next) =>
    finishOp(op, next, false),
  );
  const entry = { promise, force: false, epoch: op.epoch, seq: op.seq };
  inFlightRefresh = entry;
  promise.finally(() => {
    if (inFlightRefresh === entry) {
      inFlightRefresh = null;
    }
  });
  return promise;
}

export async function getRemoteState(): Promise<RemoteDeviceState> {
  const op = beginNonAuthoritativeOp();
  const next = await fetchRemoteStateRaw();
  return finishOp(op, next, false);
}

export async function refreshRemoteAccess(): Promise<RemoteDeviceState> {
  const op = beginAuthoritativeOp();
  const next = await fetchRefreshRemoteAccessRaw();
  return finishOp(op, next, true);
}

export async function setRemotePrefs(
  remoteEnabled: boolean,
  requireConfirm: boolean,
): Promise<RemoteDeviceState> {
  const op = beginAuthoritativeOp();
  if (!isTauri()) {
    const next = getPreviewState();
    next.remoteEnabled = remoteEnabled;
    next.requireConfirm = requireConfirm;
    next.online = remoteEnabled;
    next.lastSeenAt = Date.now();
    const cloned = clonePreviewState(next);
    return finishOp(op, cloned, true);
  }
  const raw = await invoke<unknown>("set_remote_prefs", {
    remoteEnabled,
    requireConfirm,
  });
  const next = await resolveFullState(raw);
  return finishOp(op, next, true);
}

export async function pickAndAddSyncDir(): Promise<RemoteDeviceState> {
  const op = beginAuthoritativeOp();
  if (!isTauri()) {
    const next = getPreviewState();
    const candidate = `~/Documents/Shared-${next.syncDirs.length + 1}`;
    if (!next.syncDirs.includes(candidate)) {
      next.syncDirs = [...next.syncDirs, candidate];
    }
    const cloned = clonePreviewState(next);
    return finishOp(op, cloned, true);
  }
  const raw = await invoke<unknown>("pick_and_add_sync_dir");
  const next = await resolveFullState(raw);
  return finishOp(op, next, true);
}

export async function removeSyncDir(path: string): Promise<RemoteDeviceState> {
  const op = beginAuthoritativeOp();
  if (!isTauri()) {
    const next = getPreviewState();
    next.syncDirs = next.syncDirs.filter((item) => item !== path);
    const cloned = clonePreviewState(next);
    return finishOp(op, cloned, true);
  }
  const raw = await invoke<unknown>("remove_sync_dir", { path });
  const next = await resolveFullState(raw);
  return finishOp(op, next, true);
}

export async function triggerLocalSync(): Promise<RemoteDeviceState> {
  const op = beginAuthoritativeOp();
  if (!isTauri()) {
    const next = getPreviewState();
    const now = Date.now();
    next.syncing = false;
    next.lastSyncAt = now;
    next.syncSources = next.syncSources.map((source) => ({
      ...source,
      last_sync_at: now,
    }));
    const cloned = clonePreviewState(next);
    return finishOp(op, cloned, true);
  }
  // W5 返回局部回执 { ok, upserted, unchanged, deleted, totalFiles, lastSyncAt, syncSources }
  const raw = await invoke<unknown>("trigger_local_sync");
  const next = await resolveFullState(raw);
  return finishOp(op, next, true);
}

export async function cancelRemoteTask(
  taskId: string,
): Promise<RemoteDeviceState> {
  const op = beginAuthoritativeOp();
  if (!isTauri()) {
    const next = getPreviewState();
    const now = Date.now();
    next.activeTasks = next.activeTasks.map((task) =>
      task.id === taskId
        ? { ...task, status: "cancelled", updated_at: now }
        : task,
    );
    const cloned = clonePreviewState(next);
    return finishOp(op, cloned, true);
  }
  // W5 返回局部回执 { ok, taskId, cancelled }
  const raw = await invoke<unknown>("cancel_remote_task", { taskId });
  const next = await resolveFullState(raw);
  return finishOp(op, next, true);
}

function normalizeRemoteAuditEntry(raw: unknown): RemoteAuditEntry | null {
  if (!isRecord(raw)) return null;
  const id = asString(raw.id);
  const method = asString(raw.method);
  if (!id && !method) return null;
  const tsMs = asNumber(raw.tsMs ?? raw.ts_ms, 0);
  return {
    id: id || `${method}-${tsMs}`,
    tsMs,
    method: method || "unknown",
    summary: asString(raw.summary),
    ok: Boolean(raw.ok),
    riskLevel: asString(raw.riskLevel ?? raw.risk_level, "readonly"),
  };
}

export function normalizeRemoteControlStatus(raw: unknown): RemoteControlStatus {
  const src = isRecord(raw) ? raw : {};
  const auditRaw = src.auditLog ?? src.audit_log;
  const auditLog = Array.isArray(auditRaw)
    ? auditRaw
        .map(normalizeRemoteAuditEntry)
        .filter((item): item is RemoteAuditEntry => item !== null)
    : [];
  return {
    keepAwake: (src.keepAwake ?? src.keep_awake) !== false,
    keepAwakeActive: Boolean(src.keepAwakeActive ?? src.keep_awake_active),
    keepAwakeBackend: asString(
      src.keepAwakeBackend ?? src.keep_awake_backend,
      "none",
    ),
    remoteControlEnabled: Boolean(
      src.remoteControlEnabled ?? src.remote_control_enabled,
    ),
    remoteControlRequireConfirm:
      (src.remoteControlRequireConfirm ?? src.remote_control_require_confirm) !==
      false,
    remoteControlHasPin: Boolean(
      src.remoteControlHasPin ?? src.remote_control_has_pin,
    ),
    activeRemoteOps: asNumber(src.activeRemoteOps ?? src.active_remote_ops, 0),
    auditLog,
  };
}

let previewControlStatus: RemoteControlStatus | null = null;

function getPreviewControlStatus(): RemoteControlStatus {
  const remoteOn = getPreviewState().remoteEnabled;
  if (!previewControlStatus) {
    previewControlStatus = {
      keepAwake: true,
      keepAwakeActive: remoteOn,
      keepAwakeBackend: "preview",
      remoteControlEnabled: false,
      remoteControlRequireConfirm: true,
      remoteControlHasPin: false,
      activeRemoteOps: 0,
      auditLog: [],
    };
  } else {
    previewControlStatus.keepAwakeActive =
      previewControlStatus.keepAwake && remoteOn;
  }
  return previewControlStatus;
}

function cloneControlStatus(status: RemoteControlStatus): RemoteControlStatus {
  return {
    ...status,
    auditLog: status.auditLog.map((entry) => ({ ...entry })),
  };
}

export async function getRemoteControlStatus(): Promise<RemoteControlStatus> {
  if (!isTauri()) {
    return cloneControlStatus(getPreviewControlStatus());
  }
  const raw = await invoke<unknown>("remote_get_control_status");
  return normalizeRemoteControlStatus(raw);
}

export async function setRemoteControlPrefs(
  prefs: RemoteControlPrefsPayload,
): Promise<RemoteControlStatus> {
  if (!isTauri()) {
    const next = getPreviewControlStatus();
    if (typeof prefs.keepAwake === "boolean") {
      next.keepAwake = prefs.keepAwake;
      next.keepAwakeActive = prefs.keepAwake && getPreviewState().remoteEnabled;
    }
    if (typeof prefs.remoteControlEnabled === "boolean") {
      next.remoteControlEnabled = prefs.remoteControlEnabled;
    }
    if (typeof prefs.remoteControlRequireConfirm === "boolean") {
      next.remoteControlRequireConfirm = prefs.remoteControlRequireConfirm;
    }
    if (prefs.clearPin) {
      next.remoteControlHasPin = false;
    } else if (typeof prefs.newPin === "string" && prefs.newPin.trim().length > 0) {
      next.remoteControlHasPin = true;
    }
    return cloneControlStatus(next);
  }
  const raw = await invoke<unknown>("remote_set_control_prefs", {
    keepAwake: typeof prefs.keepAwake === "boolean" ? prefs.keepAwake : null,
    remoteControlEnabled:
      typeof prefs.remoteControlEnabled === "boolean" ? prefs.remoteControlEnabled : null,
    remoteControlRequireConfirm:
      typeof prefs.remoteControlRequireConfirm === "boolean"
        ? prefs.remoteControlRequireConfirm
        : null,
    newPin: prefs.newPin ?? null,
    clearPin: Boolean(prefs.clearPin),
  });
  return normalizeRemoteControlStatus(raw);
}

export async function emergencyDisconnectRemote(): Promise<RemoteControlStatus> {
  if (!isTauri()) {
    const next = getPreviewControlStatus();
    next.remoteControlEnabled = false;
    next.activeRemoteOps = 0;
    const now = Date.now();
    next.auditLog = [
      {
        id: `preview-emergency-${now}`,
        tsMs: now,
        method: "remote.emergency_disconnect",
        summary: "已紧急断开远程操控",
        ok: true,
        riskLevel: "high",
      },
      ...next.auditLog,
    ].slice(0, 50);
    return cloneControlStatus(next);
  }
  const raw = await invoke<unknown>("remote_emergency_disconnect");
  return normalizeRemoteControlStatus(raw);
}

export const remoteApi = {
  RemoteStateStaleError,
  isRemoteStateStaleError,
  getCachedRemoteState,
  setCachedRemoteState,
  subscribeRemoteState,
  clearCachedRemoteState,
  refreshRemoteState,
  getRemoteState,
  refreshRemoteAccess,
  setRemotePrefs,
  pickAndAddSyncDir,
  removeSyncDir,
  triggerLocalSync,
  cancelRemoteTask,
  normalizeRemoteState,
  normalizeRemoteControlStatus,
  getRemoteControlStatus,
  setRemoteControlPrefs,
  emergencyDisconnectRemote,
};
