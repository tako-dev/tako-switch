import { invoke } from "@tauri-apps/api/core";
export {
  displayErrorText,
  manualUrlFromError,
  OPEN_URL_MANUAL_MARKER,
} from "./login-fallback.js";

export type AppId = "dsh-tako" | "codex" | "claude" | "antigravity" | "workbuddy";
export type AppMode = "official" | "tako" | "fusion";
export type UiMode = "simple" | "developer";
export type HomeEntryView = "desktop" | "cli" | "ide";
export type HomeEntryGroup = "desktop" | "cli" | "ide";
export type IdeEditorId = "trae-cn" | "vscode" | "vscode-insiders" | "cursor" | "windsurf";
export type IdePluginId = "claude-code" | "codex" | "antigravity";
export type CliToolId =
  | "claude-cli"
  | "codex-cli"
  | "agy-cli"
  | "traex"
  | "pi-cli"
  | "grok-cli";

export interface TakoCliEngineInfo {
  installed: boolean;
  version: string | null;
  binaryPath: string | null;
  keySynced: boolean;
  installCommand: string;
}

export interface CliToolSnapshot {
  id: CliToolId;
  name: string;
  subtitle: string;
  binary: string;
  takoClientId: string | null;
  managedByTakoCli: boolean;
  canOneClickInstall: boolean;
  installSource: "tako-cli" | "system" | "none" | string;
  installed: boolean;
  binaryPath: string | null;
  version: string | null;
  mode: AppMode;
  supportedModes: AppMode[];
  configPath: string;
  model: string;
  effort: string;
  skipPermissions: boolean;
  supportsEffort: boolean;
  supportsSkipPermissions: boolean;
  skipPermissionsLabel: string | null;
  launchCommand: string;
  secondaryLaunchCommand: string | null;
  secondaryLaunchLabel: string | null;
  installCommand: string;
  configPreview: string;
  hasBackup: boolean;
  notes: string[];
}

export interface TerminalOption {
  id: string;
  name: string;
  subtitle: string;
  installed: boolean;
  launchMethod: string;
}

export interface CliToolsSnapshot {
  takoCli: TakoCliEngineInfo;
  tools: CliToolSnapshot[];
  terminals: TerminalOption[];
  recommendedTerminalId: string;
  defaultWorkDir: string;
  localGatewayHealthy: boolean;
  localGatewayUrl: string;
}

export interface CliActionOutcome {
  toolId: CliToolId | null;
  message: string;
  snapshot: CliToolsSnapshot;
  beforeVersion?: string | null;
  afterVersion?: string | null;
  sourceSwitchHint?: string | null;
}

export interface CliUpdateInfo {
  target: string;
  toolId: CliToolId | null;
  displayName: string;
  installed: boolean;
  currentVersion: string | null;
  latestVersion: string | null;
  hasUpdate: boolean;
  error: string | null;
  guidance: string | null;
}

export interface CliUpdatesCheckResult {
  items: CliUpdateInfo[];
}

export interface CliToolUpdateEntry {
  toolId: CliToolId;
  displayName: string;
  skipped: boolean;
  ok: boolean;
  beforeVersion: string | null;
  afterVersion: string | null;
  sourceSwitchHint: string | null;
  message: string;
}

export interface CliToolsUpdateAllResult {
  entries: CliToolUpdateEntry[];
  updatedCount: number;
  failedCount: number;
  skippedCount: number;
  message: string;
  snapshot: CliToolsSnapshot;
}

export interface IdeDiagnosticResult {
  issues: string[];
  notes: string[];
}

export interface IdePluginSnapshot {
  id: IdePluginId;
  editorId: IdeEditorId;
  extensionId: string;
  name: string;
  installed: boolean;
  version: string | null;
  installPath: string | null;
  mode: AppMode;
  supportedModes: AppMode[];
  mcpEnabled: boolean;
  sharesDesktopConfig: boolean;
  sharedWithAppId: AppId | null;
  requiresEditorRestart: boolean;
  restartHint: string;
  configPaths: string[];
  diagnostic: IdeDiagnosticResult;
}

export interface IdeEditorSnapshot {
  id: IdeEditorId;
  name: string;
  installed: boolean;
  running: boolean;
  version: string | null;
  appPath: string | null;
  cliPath: string | null;
  cliAvailable: boolean;
  settingsPath: string;
  extensionsDir: string;
  hasSettingsBackup: boolean;
  downloadUrl: string;
  plugins: IdePluginSnapshot[];
}

export interface IdePluginsSnapshot {
  editors: IdeEditorSnapshot[];
  recommendedEditor: IdeEditorId;
  installedEditorCount: number;
  activeTakoPluginCount: number;
  localGatewayHealthy: boolean;
  localGatewayUrl: string;
  claudeCodeGatewayUrl: string;
}

export interface IdeActionOutcome {
  editorId: IdeEditorId;
  pluginId: IdePluginId | null;
  message: string;
  needsEditorRestart: boolean;
  snapshot: IdePluginsSnapshot;
}

export interface IdeBatchApplyResult {
  appliedEditors: IdeEditorId[];
  failedEditors: string[];
  message: string;
  snapshot: IdePluginsSnapshot;
}

/** Read-only Codex login posture. UI for recovery ships after the designer sketch. */
export interface CodexLoginProbe {
  liveKind: string;
  backupKind: string;
  officialActive: boolean;
  recoverable: boolean;
  uncertainKeyring: boolean;
  recommendedMode: "fusion" | "tako" | "uncertain";
  livePath: string;
  backupPath: string;
}

/** Fusion catalog rewrite. Codex reads the file only at startup. */
export interface CodexCatalogRefresh {
  modelCount: number;
  needsRestart: boolean;
}
export type UiDensity = "compact" | "comfortable";
export type ThemePref = "system" | "light" | "dark";

export interface QuotaSummary {
  windowCostLimit: number;
  windowUsed: number;
  windowMinutes: number;
  dailyCostLimit: number;
  dailyUsed: number;
  weeklyCostLimit: number;
  weeklyUsed: number;
}

export interface SavedKeySummary {
  id: string;
  maskedKey: string;
  userName: string | null;
  keyName: string | null;
  alias: string | null;
  displayLabel: string;
  authSource: string | null;
  active: boolean;
}

export type AccountMode = "personal" | "enterprise";
export type UsageScope = "account" | "token";

export interface TokenQuotaInfo {
  id?: number | null;
  name?: string | null;
  unlimitedQuota: boolean;
  remainQuota?: number | null;
  usedQuota: number;
  remainUsd?: number | null;
  usedUsd: number;
  expiredTime: number;
}

export interface AccountStatus {
  loggedIn: boolean;
  baseUrl: string;
  maskedKey: string | null;
  userName: string | null;
  keyName?: string | null;
  activeKeyId?: string | null;
  activeKeyAlias?: string | null;
  displayLabel?: string | null;
  savedKeys?: SavedKeySummary[];
  planName: string | null;
  walletRemain: number | null;
  walletUsed: number | null;
  walletRemainUsd: number | null;
  walletUsedUsd: number | null;
  quota: QuotaSummary | null;
  growthSupported?: boolean;
  accountMode?: AccountMode | null;
  usageScope?: UsageScope | null;
  referralEnabled?: boolean;
  tokenQuota?: TokenQuotaInfo | null;
  error: string | null;
}

export interface McpToolsConfig {
  image: boolean;
  video: boolean;
  audio: boolean;
  search: boolean;
  consult: boolean;
  webPage?: boolean;
  edgeoneApiToken?: string | null;
  edgeoneProjectName?: string | null;
  outputDir: string;
  consultModel: string;
}

export interface NodeRuntimeInfo {
  available: boolean;
  version: string | null;
  major: number | null;
  meetsMinVersion: boolean;
  nodePath: string | null;
  npxPath: string | null;
}

export interface EdgeOneWorkspace {
  id: string;
  name: string;
  plan: string;
  status: string;
  available: boolean;
  current: boolean;
  cached: boolean;
}

export interface EdgeOneStatus {
  nodeAvailable: boolean;
  nodeVersion: string | null;
  nodeManaged: boolean;
  cliInstalled: boolean;
  cliVersion: string | null;
  cliPath: string | null;
  ready: boolean;
  hasLocalCredentials?: boolean;
  authenticated: boolean;
  authMode: "none" | "login" | "api_token" | string;
  accountName: string | null;
  accountId: string | null;
  workspaceId: string | null;
  workspaceName: string | null;
  plan: string | null;
  workspaceStatus: string | null;
  workspaces: EdgeOneWorkspace[];
  error: string | null;
  cached?: boolean;
  checkedAt?: number | null;
}

export interface EdgeOneProgressEvent {
  stage: string;
  percent: number;
  message: string;
  loginUrl?: string | null;
}

export interface EdgeOneDeployProgressEvent {
  stage: string;
  percent: number;
  message: string;
  projectName?: string | null;
  logLine?: string | null;
  elapsedMs: number;
}

export interface EdgeOneDeployRequest {
  path: string;
  projectName?: string | null;
  environment?: "production" | "preview" | string;
  area?: "global" | "overseas" | string;
  source?: string | null;
}

export interface EdgeOneDeployResult {
  url: string;
  projectName: string;
  projectId: string | null;
  deploymentId: string | null;
  consoleUrl: string | null;
  environment: string;
  area: string;
  durationMs?: number | null;
}

export interface EdgeOneSiteDeployment {
  id: string;
  url: string;
  deploymentId?: string | null;
  environment: string;
  area: string;
  source: string;
  deployedAt: number;
  durationMs?: number | null;
}

export interface EdgeOneSiteRecord {
  id: string;
  projectName: string;
  projectId?: string | null;
  url: string;
  consoleUrl?: string | null;
  environment: string;
  area: string;
  source: string;
  workspaceId?: string | null;
  workspaceName?: string | null;
  localSourcePath?: string | null;
  localSourceExists: boolean;
  pinned: boolean;
  note?: string | null;
  deployedAt: number;
  deployCount: number;
  history: EdgeOneSiteDeployment[];
}

export interface EdgeOneSourceInspection {
  path: string;
  exists: boolean;
  kind: "folder" | "html" | "zip" | "missing" | "unsupported" | string;
  name: string;
  fileCount: number;
  totalBytes: number;
  hasIndexHtml: boolean;
  hasPackageJson: boolean;
  linkedProjectName: string | null;
  suggestedProjectName: string;
  valid: boolean;
  warning: string | null;
}

export interface EdgeOneSiteHealth {
  url: string;
  reachable: boolean;
  statusCode: number | null;
  latencyMs: number;
  checkedAt: number;
  error: string | null;
}

export interface EdgeOneEnvVar {
  key: string;
  value: string;
  environment: string;
}

export interface EdgeOneSiteMetaPatch {
  id: string;
  pinned?: boolean;
  note?: string;
  localSourcePath?: string;
}

export type ModelFilterMode = "recommended" | "custom" | "all";

export interface ClientModelFilter {
  mode: ModelFilterMode;
  enabledIds: string[];
}

export interface ModelFiltersConfig {
  dshTako?: ClientModelFilter;
  claude: ClientModelFilter;
  codex: ClientModelFilter;
  antigravity: ClientModelFilter;
  workbuddy?: ClientModelFilter;
}

export interface ModelChannelPrice {
  name: string;
  ratio: number;
  standardLoadUsdPerM: number | null;
}

export interface CatalogCapabilityDef {
  id: string;
  labelZh: string;
  labelEn?: string | null;
  primaryEndpoint?: string | null;
  playgroundTab?: string | null;
  mcpTool?: string | null;
  order?: number;
}

export interface CatalogCapabilityTagDef {
  id: string;
  capability?: string | null;
  labelZh: string;
  labelEn?: string | null;
  group?: string | null;
}

export interface VideoMediaSpec {
  modes?: string[];
  requires_first_frame_for_last?: boolean;
  max_reference_images?: number;
  supports_prompt_mention?: boolean;
  audio?: {
    native_audio_sync?: boolean;
    toggleable_audio?: boolean;
    voice_reference?: boolean;
  };
  camera_control?: string[];
  resolutions?: string[];
  default_resolution?: string;
  aspect_ratios?: string[];
  default_aspect_ratio?: string;
  durations?: {
    values?: number[];
    min?: number;
    max?: number;
    step?: number;
    supports_auto_duration?: boolean;
  };
  default_duration?: number;
}

export interface CatalogMediaSpec {
  video?: VideoMediaSpec;
  image?: {
    modes?: string[];
    max_reference_images?: number;
    max_outputs?: number;
    resolutions?: string[];
    aspect_ratios?: string[];
  };
  music?: {
    modes?: string[];
    formats?: string[];
  };
  tts?: {
    modes?: string[];
    default_voice?: string;
    formats?: string[];
  };
}

export type ContextSeries = "codex" | "claude" | "other";

export interface ContextModel {
  id: string;
  family: string;
  displayName: string;
  series: ContextSeries;
  defaultWindow: number;
  maxWindow: number;
}

export interface ClientModelOption {
  id: string;
  displayName: string;
  family: string;
  description: string;
  contextWindow: number | null;
  maxContextWindow?: number | null;
  recommended: boolean;
  visible: boolean;
  effortLevels: string[];
  antigravityCustomSlots?: number;
  reasoningDeclared?: boolean;
  defaultReasoningLevel?: string;
  isFree: boolean;
  isDynamicPricing: boolean;
  standardLoadUsdPerM: number | null;
  standardLoadMaxUsdPerM: number | null;
  realizedUsdPerM: number | null;
  cacheHitRate: number | null;
  inputUsdPerM: number | null;
  cacheUsdPerM: number | null;
  outputUsdPerM: number | null;
  requestUsd: number | null;
  quotaType: number;
  modelRatio: number | null;
  officialMultiplier: number | null;
  promoEndsOn: string | null;
  capabilities: string[];
  tags: string[];
  vendorName: string | null;
  channels: ModelChannelPrice[];
  avgTps: number | null;
  avgLatencyMs: number | null;
  successRate: number | null;
  aihotRank?: number | null;
  aihotScore?: number | null;
  aihotUrl?: string | null;
  primaryCapability?: string | null;
  capabilityTags?: string[];
  inputModalities?: string[];
  outputModalities?: string[];
  maxOutputTokens?: number | null;
  mediaSpec?: CatalogMediaSpec | null;
}

export interface ClientModelsResponse {
  appId: AppId;
  filter: ClientModelFilter;
  recommendedIds: string[];
  visibleCount: number;
  totalCount: number;
  models: ClientModelOption[];
  capabilityRegistry?: CatalogCapabilityDef[];
  capabilityTagRegistry?: CatalogCapabilityTagDef[];
  clientPresets?: Record<string, Record<string, Record<string, unknown>>> | null;
}

export type ClaudeWorkspaceMode = "agent_only" | "full";
export type ClaudePermissionMode =
  | "acceptEdits"
  | "default"
  | "plan"
  | "bypassPermissions"
  | "follow_local";
export type ReleaseChannel = "stable" | "canary";
export type ProxyMode = "auto" | "direct" | "system";
export type EffectiveRoute = "direct" | "system";

export type ProbeErrorCategory =
  | "ok"
  | "no_proxy_configured"
  | "dead_proxy_port"
  | "proxy_error"
  | "dns_error"
  | "timeout"
  | "tls_error"
  | "connect_error"
  | "http_error"
  | "unknown";

export interface ProxyEnvVarEntry {
  name: string;
  value: string;
  source: "process" | "user_env" | string;
}

export interface SystemProxySnapshot {
  enabled: boolean;
  httpProxy?: string | null;
  httpsProxy?: string | null;
  socksProxy?: string | null;
  pacUrl?: string | null;
  bypassList: string[];
  envProxies: ProxyEnvVarEntry[];
  effectiveProxyUrl?: string | null;
  effectiveProxySource: string;
  targetBypassedByRule: boolean;
  proxyHostPort?: string | null;
  portReachable?: boolean | null;
  portCheckMs?: number | null;
  isDeadPort: boolean;
}

export interface RouteProbeResult {
  route: "direct" | "system" | string;
  configured: boolean;
  ok: boolean;
  httpStatus?: number | null;
  dnsMs?: number | null;
  tcpMs?: number | null;
  ttfbMs?: number | null;
  totalMs?: number | null;
  errorCategory: ProbeErrorCategory;
  errorDetail?: string | null;
  proxyEndpoint?: string | null;
}

export interface DiagnosticAction {
  id: string;
  label: string;
  kind: "set_proxy_mode" | "copy_bypass_rule";
  primary: boolean;
  targetMode?: ProxyMode | null;
  copyText?: string | null;
}

export interface DiagnosisVerdict {
  code: string;
  severity: "ok" | "warning" | "error" | string;
  headline: string;
  detail: string;
  recommendedMode?: ProxyMode | null;
  bypassRuleDomain?: string | null;
  actions: DiagnosticAction[];
}

export interface NetworkDiagnosticsReport {
  checkedAt: string;
  targetUrl: string;
  currentMode: ProxyMode;
  activeRoute: EffectiveRoute;
  systemProxy: SystemProxySnapshot;
  direct: RouteProbeResult;
  systemProxyProbe: RouteProbeResult;
  verdict: DiagnosisVerdict;
  sanitizedSummary: string;
}

export interface NetworkRuntimeStatus {
  proxyMode: ProxyMode;
  activeRoute: EffectiveRoute;
  autoDecided: boolean;
  lastDirectMs?: number | null;
  lastSystemMs?: number | null;
  systemProxyEnabled: boolean;
  proxyHostPort?: string | null;
  isDeadPort: boolean;
}

export interface ContextSync {
  failures: Partial<Record<AppId, string>>;
  codexUpdated: boolean;
}

export interface SwitchState {
  baseUrl: string;
  agyApiKey?: string | null;
  manifestUrl: string;
  fallbackManifestUrl: string;
  releaseChannel?: ReleaseChannel;
  autoCheckUpdates: boolean;
  codexDefaultPureView?: boolean;
  gatewayDisplayName?: string;
  gatewayDisplaySubtitle?: string;
  preferChineseUi?: boolean;
  agyFeedbackPreset?: boolean;
  showTrayBalance?: boolean;
  bypassSystemProxy?: boolean;
  proxyMode?: ProxyMode;
  telemetryEnabled?: boolean;
  autoLaunchAtLogin?: boolean;
  uiDensity?: UiDensity;
  themePref?: ThemePref;
  mcp: McpToolsConfig;
  modelFilters?: ModelFiltersConfig;
  explicitOfficialApps?: AppId[];
  hiddenApps?: AppId[];
  workbuddyDefaultModel?: string | null;
  claudeWorkspaceMode?: ClaudeWorkspaceMode;
  claudePermissionMode?: ClaudePermissionMode;
  hideGrowthCard?: boolean;
  homeEntryView?: HomeEntryView;
  homeEntryOrder?: HomeEntryGroup[];
  desktopAppOrder?: AppId[];
  idePluginOrder?: IdePluginId[];
  selectedIdeEditor?: IdeEditorId | null;
  uiMode?: UiMode;
  uiModeSelected?: boolean;
  preferredTerminal?: string | null;
  cliWorkDir?: string | null;
  readAnnouncementIds?: string[];
  maxContextWindow?: number | null;
  seriesOverrides?: Partial<Record<ContextSeries, number>>;
  modelOverrides?: Record<string, number>;
}

export type AnnouncementType =
  | "default"
  | "ongoing"
  | "success"
  | "warning"
  | "error";

export interface TakoAnnouncementAction {
  type: "quick_use_model" | string;
  label?: string;
  modelId?: string;
  targetHarnesses?: string[];
  url?: string;
}

export interface TakoAnnouncement {
  id: string;
  content: string;
  extra: string;
  type: AnnouncementType | string;
  publishDate: string;
  popup: boolean;
  popupVersion: number;
  popupExpiresAt?: string;
  republishedAt?: string;
  action?: TakoAnnouncementAction;
}

export interface InstallInfo {
  installed: boolean;
  version: string | null;
  installPath: string | null;
  installKind: string | null;
}

export interface DiagnosticResult {
  ok: boolean;
  issues: string[];
  notes: string[];
}

export type UiPatchStatus =
  | "not_applicable"
  | "not_installed"
  | "unpatched"
  | "patched"
  | "outdated_after_upgrade"
  | "unsupported";

export type UiPatchBlockKind =
  | "macos_app_management"
  | "windows_uac"
  | "windows_file_lock"
  | "windows_msix_read_only";

export interface UiPatchPermissionPrompt {
  appId: AppId;
  appName: string;
  action: "patch" | "restore" | string;
  kind: UiPatchBlockKind;
  targetPath: string | null;
  message: string;
}

export const UI_PATCH_BLOCK_PREFIX = "[TAKO_UI_PATCH_BLOCK]";

export function parseUiPatchBlockError(err: unknown): UiPatchPermissionPrompt | null {
  const raw = typeof err === "string" ? err : err instanceof Error ? err.message : String(err ?? "");
  const idx = raw.indexOf(UI_PATCH_BLOCK_PREFIX);
  if (idx < 0) return null;
  const rest = raw.slice(idx + UI_PATCH_BLOCK_PREFIX.length).trimStart();
  if (!rest.startsWith("{")) return null;

  let depth = 0;
  let inString = false;
  let escaped = false;
  let endIdx = -1;
  for (let i = 0; i < rest.length; i += 1) {
    const ch = rest[i];
    if (inString) {
      if (escaped) {
        escaped = false;
        continue;
      }
      if (ch === "\\") {
        escaped = true;
        continue;
      }
      if (ch === '"') {
        inString = false;
      }
      continue;
    }
    if (ch === '"') {
      inString = true;
    } else if (ch === "{") {
      depth += 1;
    } else if (ch === "}") {
      depth -= 1;
      if (depth === 0) {
        endIdx = i + 1;
        break;
      }
    }
  }
  if (endIdx < 0) return null;
  try {
    const parsed = JSON.parse(rest.slice(0, endIdx)) as Partial<UiPatchPermissionPrompt>;
    if (!parsed || !parsed.appId || !parsed.kind || !parsed.message) {
      return null;
    }
    return {
      appId: parsed.appId,
      appName: parsed.appName ?? parsed.appId,
      action: parsed.action ?? "patch",
      kind: parsed.kind,
      targetPath: parsed.targetPath ?? null,
      message: parsed.message,
    };
  } catch {
    return null;
  }
}

export interface UiPatchInfo {
  status: UiPatchStatus;
  patchVersion: string | null;
  targetPatchVersion?: string | null;
  updateAvailable?: boolean;
  hasValidBackup: boolean;
  targetAsarPath: string | null;
  note: string | null;
}

export interface UiPatchFailureEvent {
  appId: AppId;
  message: string;
}

export interface UiPatchAutoSyncEvent {
  updatedApps: AppId[];
  deferredRunningApps: AppId[];
  failures?: UiPatchFailureEvent[];
}

export interface AppSnapshot {
  id: AppId;
  name: string;
  mode: AppMode;
  mcpEnabled: boolean;
  hasBackup: boolean;
  running: boolean;
  install: InstallInfo;
  diagnostic: DiagnosticResult;
  chineseConfigured: boolean;
  uiPatch: UiPatchInfo;
}

export interface PlatformArtifact {
  url: string;
  fallbackUrl?: string;
  version?: string;
  sha256?: string;
  sha512?: string;
  size?: number;
  installType: string;
  appBundleName?: string;
}

export interface ManifestAppEntry {
  displayName: string;
  version: string;
  releaseNotes?: string | null;
  highlights?: string[];
  publishedAt?: string | null;
  changelogUrl?: string | null;
  compatibilityNote?: string | null;
  platforms: Record<string, PlatformArtifact>;
}

export interface Manifest {
  schemaVersion: number;
  generatedAt: string;
  apps: Record<string, ManifestAppEntry>;
}

export interface AppUpdateStatus {
  appId: AppId;
  installed: boolean;
  installedVersion: string | null;
  remoteVersion: string | null;
  hasUpdate: boolean;
  platformSupported: boolean;
  supportedPlatforms?: string[];
  artifact: PlatformArtifact | null;
  releaseNotes?: string | null;
  highlights?: string[];
  publishedAt?: string | null;
  changelogUrl?: string | null;
  compatibilityNote?: string | null;
}

export interface ManifestCheckResult {
  sourceUrl: string;
  manifest: Manifest;
  updates: AppUpdateStatus[];
}

export interface DashboardPayload {
  account: AccountStatus;
  state: SwitchState;
  apps: AppSnapshot[];
  cachedManifest: Manifest | null;
  cachedUpdates?: AppUpdateStatus[];
  localGatewayHealthy: boolean;
  localGatewayUrl: string;
  appVersion: string;
  os: string;
  arch?: string;
  uiPatchPrompts?: UiPatchPermissionPrompt[];
}

export const DEFAULT_MANIFEST_URL =
  "https://dl.lven.asia/tako-switch/manifest.json";
export const DEFAULT_FALLBACK_MANIFEST_URL =
  "https://raw.githubusercontent.com/tako-dev/tako-switch/main/manifest/manifest.json";
export const DEFAULT_CANARY_MANIFEST_URL =
  "https://dl.lven.asia/tako-switch/manifest-canary.json";
export const DEFAULT_FALLBACK_CANARY_MANIFEST_URL =
  "https://raw.githubusercontent.com/tako-dev/tako-switch/main/manifest/manifest-canary.json";
export const TAKO_FEEDBACK_URL = "https://github.com/tako-dev/tako-switch/issues";
export const TAKO_SUPPORT_URL = "https://tako.shiroha.tech/support";
export const TAKO_RELEASES_URL = "https://github.com/tako-dev/tako-switch/releases/latest";

export interface InstallProgressEvent {
  appId: AppId;
  stage: string;
  percent: number;
  message: string;
}

export interface UiPatchProgressEvent {
  scope: "all" | AppId;
  action: "patch" | "restore";
  stage: "preparing" | "config" | "patching" | "restoring" | "finalizing" | "done" | "error";
  percent: number;
  message: string;
  currentApp?: AppId | null;
}

export interface InstallOutcome {
  appId: AppId;
  modeReapplied: AppMode;
  snapshot: AppSnapshot;
  downloadRoute?: string | null;
  downloadBytes?: number | null;
  downloadDurationMs?: number | null;
  downloadSpeedKbps?: number | null;
}

export interface SelfUpdateCheckResult {
  available: boolean;
  version: string | null;
  notes: string | null;
  source: "gateway" | "oss" | "github" | string;
}

export interface SelfUpdateProgressEvent {
  stage: string;
  downloaded: number;
  total: number | null;
}

export interface SettingsPatch {
  baseUrl?: string;
  agyApiKey?: string;
  manifestUrl?: string;
  fallbackManifestUrl?: string;
  releaseChannel?: ReleaseChannel;
  autoCheckUpdates?: boolean;
  codexDefaultPureView?: boolean;
  gatewayDisplayName?: string;
  gatewayDisplaySubtitle?: string;
  preferChineseUi?: boolean;
  agyFeedbackPreset?: boolean;
  showTrayBalance?: boolean;
  bypassSystemProxy?: boolean;
  proxyMode?: ProxyMode;
  telemetryEnabled?: boolean;
  autoLaunchAtLogin?: boolean;
  uiDensity?: UiDensity;
  themePref?: ThemePref;
  mcp?: McpToolsConfig;
  hiddenApps?: AppId[];
  workbuddyDefaultModel?: string;
  claudeWorkspaceMode?: ClaudeWorkspaceMode;
  claudePermissionMode?: ClaudePermissionMode;
  hideGrowthCard?: boolean;
  homeEntryView?: HomeEntryView;
  homeEntryOrder?: HomeEntryGroup[];
  desktopAppOrder?: AppId[];
  idePluginOrder?: IdePluginId[];
  selectedIdeEditor?: IdeEditorId | null;
  uiMode?: UiMode;
  uiModeSelected?: boolean;
  preferredTerminal?: string | null;
  cliWorkDir?: string | null;
  readAnnouncementIds?: string[];
  maxContextWindow?: number | null;
  seriesOverrides?: Partial<Record<ContextSeries, number>>;
  modelOverrides?: Record<string, number>;
}

export interface UsageAccount {
  remainQuota: number;
  usedQuota: number;
  remainUsd: number;
  usedUsd: number;
  planName: string;
}

export interface UsageWindow {
  name: string;
  periodUnit: string;
  periodValue: number;
  limitUsd: number;
  usedUsd: number;
  percent: number;
  resetTime: number;
  exceeded: boolean;
}

export interface UsageMainQuota {
  limitUsd: number;
  usedUsd: number;
  percent: number;
  resetTime: number;
}

export interface UsageRange {
  days: number;
  start: number;
  end: number;
  dayBucket: string;
}

export interface UsageDaily {
  date: string;
  consumeUsd: number;
  creditUsd: number;
}

export interface UsageSummary {
  totalConsumeUsd: number;
  requests: number;
}

export interface UsageModel {
  model: string;
  requests: number;
  promptTokens: number;
  completionTokens: number;
  costUsd: number;
  share: number;
}

export interface UsageToken {
  id: number;
  name: string;
  unlimitedQuota: boolean;
  remainQuota: number;
  usedQuota: number;
  remainUsd: number;
  usedUsd: number;
  expiredTime: number;
}

export interface DesktopUsage {
  schemaVersion: number;
  accountMode?: AccountMode | string;
  usageScope?: UsageScope | string;
  generatedAt: number;
  quotaPerUnit: number;
  account: UsageAccount;
  token?: UsageToken | null;
  windows: UsageWindow[];
  mainQuota: UsageMainQuota | null;
  range: UsageRange;
  todayConsumeUsd: number;
  daily: UsageDaily[];
  summary: UsageSummary;
  topModels: UsageModel[];
  topModelsTruncated: boolean;
}

export interface ReferralProgram {
  trialActive: boolean;
  trialUsd: string;
  rebateRateBps: number;
  seniorInviter?: boolean;
  seniorRebateRateBps?: number;
  availableSlots: number;
  slotExpiringAt: number;
  rewardedInviteLimit: number;
  rewardedInvitesUsed: number;
}

export interface ReferralStats {
  inviteeTotal: number;
  indirectInviteeTotal?: number;
  currentMonthRebateQuota: number;
  currentMonthRebateUsd: number;
  currentMonthSeniorRebateUsd?: number;
  totalRebateQuota: number;
  totalRebateUsd: number;
  totalSeniorRebateUsd?: number;
}

export interface ReferralInvite {
  inviteeKey: string;
  maskedUsername: string;
  registeredAt: number;
  trialUsd: number;
  rewardEligible: boolean;
  ineligibleReason: string;
  paid: boolean;
  subscriptionActive: boolean;
  netRebateUsd: number;
}

export interface RegisterRequirements {
  registerEnabled: boolean;
  passwordRegisterEnabled: boolean;
  emailVerification: boolean;
  turnstileCheck?: boolean;
  turnstileSiteKey?: string;
}

export interface RegisterAccountInput {
  username?: string | null;
  password: string;
  email: string;
  verificationCode?: string | null;
  affCode?: string | null;
  turnstileToken?: string | null;
}

export interface InviteHint {
  matched: boolean;
  code: string;
  source: string;
  autoApply: boolean;
  trialUsd: string;
  commandToken: string;
}

export interface DesktopReferral {
  schemaVersion: number;
  restricted?: boolean;
  code: string;
  signUpPath: string;
  rewardsFrozen: boolean;
  inviterBound: boolean;
  canClaimLateTrial?: boolean;
  program: ReferralProgram;
  stats: ReferralStats;
  invites: ReferralInvite[];
  hasMore: boolean;
}

export interface GrowthSnapshot {
  supported: boolean;
  accountKey: string | null;
  accountMode?: AccountMode | null;
  usageScope?: UsageScope | null;
  fetchedAtUnix: number;
  stale: boolean;
  usage: DesktopUsage | null;
  referral: DesktopReferral | null;
  lastBindTrialUsd?: string | null;
  error: string | null;
}

export type GrowthShareMedium =
  | "copy_link"
  | "copy_text"
  | "qr"
  | "poster_copy"
  | "poster_save";

export interface FrontendErrorInput {
  source: "frontend_error" | "unhandled_rejection" | "tauri_invoke";
  category?: string;
  errorType: string;
  message: string;
  location?: string;
  stack?: string;
  context?: Record<string, unknown>;
}

export type FrontendUiEventName = "feedback_open";

export type FeedbackOpenEntry = "status_bar" | "general_settings";

export type AnalyticsUiMode = "simple" | "pro";

export interface FrontendUiEventInput {
  eventName: FrontendUiEventName;
  entry?: FeedbackOpenEntry;
  uiMode?: AnalyticsUiMode;
}

export type FeedbackCategory =
  | "bug"
  | "install"
  | "i18n"
  | "mcp"
  | "feature"
  | "other";

export interface FeedbackScreenshotInput {
  filename: string;
  mimeType: string;
  contentBase64: string;
}

export interface FeedbackSubmission {
  category: FeedbackCategory;
  title?: string;
  description: string;
  contact?: string;
  includeDiagnostics: boolean;
  includeRuntimeLogs?: boolean;
  screenshots?: FeedbackScreenshotInput[];
  logText?: string;
  logFilename?: string;
}

export interface FeedbackReceipt {
  ok: boolean;
  id: number;
  ticketSyncStatus?: "synced" | "pending" | "skipped" | "failed" | string | null;
  ticketNo?: string | null;
  ticketUrl?: string | null;
  attachmentsCount?: number | null;
}

export interface RuntimeLogPreview {
  filename: string;
  content: string;
  byteSize: number;
  lineCount: number;
  sourceCount: number;
  sources: string[];
  truncated: boolean;
}

export interface LiveDemoRequest {
  tool: "image" | "video" | "audio" | "search" | "consult";
  prompt: string;
  model?: string;
  voice?: string;
  instructions?: string;
  aspectRatio?: string;
  provider?: string;
  resumeTaskId?: string;
}

export interface LiveDemoCitation {
  title: string;
  url: string;
  snippet: string;
  domain: string;
}

export interface LiveDemoResult {
  tool: "image" | "video" | "audio" | "search" | "consult";
  status: "completed" | "pending";
  model: string;
  elapsedMs: number;
  savedPath: string | null;
  previewDataUrl: string | null;
  textOutput: string | null;
  taskId: string | null;
  citations: LiveDemoCitation[];
}

export type ExtPlatform = "claude" | "codex" | "antigravity";
export type SkillSyncMethod = "auto" | "symlink" | "copy";
export type SkillLinkMode = "symlink" | "copy";
export type SkillSource = "local" | "adopted" | "zip" | "github" | "shared";
export type SkillOrigin = "user" | "system";
export type NoteSource = "manual" | "ai";
export type NoteKeyKind = "skill" | "mcp";

export type PluginCliSource = "builtin" | "path";

export interface PluginEntry {
  id: string;
  name: string;
  displayName: string;
  version: string | null;
  description: string;
  category: string | null;
  marketplace: string | null;
  installPath: string | null;
  dirName: string | null;
  scope: string | null;
  enabled: boolean;
  manageable: boolean;
  removable: boolean;
  needsConfiguration: boolean;
}

export interface PluginMarketplace {
  name: string;
  source: string;
  installLocation: string | null;
  manageable: boolean;
}

export interface PluginsHubSnapshot {
  platform: ExtPlatform;
  cliAvailable: boolean;
  cliPath: string | null;
  cliSource: PluginCliSource | null;
  marketplacesSupported: boolean;
  installed: PluginEntry[];
  available: PluginEntry[];
  marketplaces: PluginMarketplace[];
  catalogFromCache: boolean;
  warnings: string[];
}

export interface PluginActionOutcome {
  platform: ExtPlatform;
  pluginId: string;
  needsConfiguration: boolean;
  message: string;
}

export interface PluginError {
  errorCode: string;
  message: string;
  detail: string | null;
}

export function parsePluginError(error: unknown): PluginError {
  if (typeof error === "object" && error !== null && "errorCode" in error && "message" in error) {
    return {
      errorCode: String(error.errorCode),
      message: String(error.message),
      detail: "detail" in error && typeof error.detail === "string" ? error.detail : null,
    };
  }
  return { errorCode: "PLUGIN_UNKNOWN_ERROR", message: String(error), detail: null };
}

export interface SkillRepo {
  owner: string;
  name: string;
  branch: string;
  enabled: boolean;
  archiveUrlOverride?: string | null;
}

export interface SkillRecord {
  id: string;
  name: string;
  description: string;
  source: SkillSource;
  repoOwner: string | null;
  repoName: string | null;
  repoBranch: string | null;
  repoSubdir: string | null;
  installedHash: string;
  remoteHash: string | null;
  updateAvailable: boolean;
  enabledPlatforms: ExtPlatform[];
  origin?: SkillOrigin;
  client?: ExtPlatform | null;
  readOnly?: boolean;
}

export interface SkillTargetStatus {
  path: string;
  actualMethod: SkillLinkMode | null;
  hasDiff: boolean;
}

export interface SkillPlatformStatus {
  enabled: boolean;
  actualMethod: SkillLinkMode | null;
  hasDiff: boolean;
  targets: SkillTargetStatus[];
}

export interface ManagedSkill {
  skill: SkillRecord;
  masterPath: string;
  platforms: Record<ExtPlatform, SkillPlatformStatus>;
  locallyModified: boolean;
}

export interface ReadonlySkill {
  skill: SkillRecord;
  path: string;
  sourceDir: string;
}

export interface SkillsHubSnapshot {
  syncMethod: SkillSyncMethod;
  defaultTargets: ExtPlatform[];
  masterDir: string;
  skills: ManagedSkill[];
  systemSkills?: ReadonlySkill[];
  sharedSkills?: ReadonlySkill[];
  repos: SkillRepo[];
  warnings?: string[];
}

export interface DiscoverableSkill {
  id: string;
  name: string;
  description: string;
  repoOwner: string;
  repoName: string;
  repoBranch: string;
  repoSubdir: string;
  remoteHash: string;
  installedId: string | null;
  updateAvailable: boolean;
}

export interface ImportLocalSkillRequest {
  path?: string | null;
  zipBase64?: string | null;
  uploadId?: string | null;
  targets?: ExtPlatform[];
}

export interface ExtensionsSummary {
  mcpCount: number;
  skillsCount: number;
  skillsUpdatableCount?: number;
  systemSkillsCount?: number;
  pluginsCount: number;
  promptsCount: number;
}

export interface McpSpec {
  transport: "stdio" | "http";
  command: string | null;
  args: string[];
  env: Record<string, string>;
  url: string | null;
  headers: Record<string, string>;
  extra: Record<string, unknown>;
}

export interface McpEntry {
  id: string;
  name: string;
  spec: McpSpec;
  platforms: ExtPlatform[];
  variants: Partial<Record<ExtPlatform, McpSpec>>;
  hasDiff: boolean;
}

export interface McpHubSnapshot {
  entries: McpEntry[];
  platformPaths: Record<ExtPlatform, string[]>;
  warnings: string[];
}

export interface PromptPreset {
  id: string;
  name: string;
  content: string;
}

export interface PromptPlatformSnapshot {
  presets: PromptPreset[];
  activeId: string | null;
  path: string;
  liveBytes: number;
  hasChineseBlock: boolean;
}

export interface PromptsHubSnapshot {
  platforms: Record<ExtPlatform, PromptPlatformSnapshot>;
}

export interface NotesSnapshot {
  entries: Record<string, NoteRecord>;
  canUndo: boolean;
}

export interface NoteRecord {
  note: string;
  category: string;
  locked: boolean;
  source: NoteSource;
  updatedAt: string;
}

export interface SaveNoteInput {
  key: string;
  note: string;
  category: string;
  locked: boolean;
  source: NoteSource;
}

export interface NoteTarget {
  key: string;
  kind: NoteKeyKind;
  name: string;
  description: string;
  origin: string;
}

export interface OrganizeRequest {
  targets?: NoteTarget[];
  rewriteAi?: boolean;
  includeSystemSkills?: boolean;
  includeMcp?: boolean;
}

export type OrganizeAction = "add" | "rewrite" | "skipLocked" | "unchanged";

export interface OrganizeProposal {
  key: string;
  kind: string;
  name: string;
  origin: string;
  action: OrganizeAction;
  currentNote: string;
  suggestedNote: string;
  currentCategory: string;
  suggestedCategory: string;
  reason: string;
}

export interface OrganizePreview {
  proposals: OrganizeProposal[];
  added: number;
  rewritten: number;
  skippedLocked: number;
  unchanged: number;
  categories: string[];
}

export interface OrganizeApplyRequest {
  proposals: OrganizeProposal[];
  lock: boolean;
}

export interface OrganizeFailure {
  code: string;
  message: string;
  diagnostic: string;
  partial: OrganizeProposal[];
}

export function parseOrganizeFailure(error: unknown): OrganizeFailure {
  if (typeof error === "object" && error !== null && "code" in error && "message" in error) {
    const value = error as Partial<OrganizeFailure>;
    return {
      code: String(value.code),
      message: String(value.message),
      diagnostic: typeof value.diagnostic === "string" ? value.diagnostic : String(error),
      partial: Array.isArray(value.partial) ? value.partial : [],
    };
  }
  return {
    code: "UNKNOWN",
    message: "AI 整理失败，未写入任何备注",
    diagnostic: String(error),
    partial: [],
  };
}


export interface CloudSeatUser {
  userId: number;
  username: string;
  group: string;
  remainCny: number;
}

export interface CloudSeatLease {
  id: number;
  provider: string;
  accountCode: string;
  slotNo: number;
  autoSwitch: boolean;
  clientKind: string;
  status: string;
  expiresAt: string;
}

export interface CloudSeatSlot {
  slotNo: number;
  occupied: boolean;
  reserved: boolean;
  isMine: boolean;
  memberBadge: string;
}

export interface CloudSeatVehicle {
  accountCode: string;
  provider: string;
  tier: string;
  tierLabel: string;
  status: string;
  visibility: string;
  isExclusiveLocked: boolean;
  isPinnedByMe: boolean;
  isCurrentLease: boolean;
  totalUnits: number;
  soldUnits: number;
  availableUnits: number;
  minPurchaseUnits: number;
  unitSeatPriceCny: number;
  packagePriceCny: number;
  maxCarpoolers: number;
  activeCarpoolers: number;
  myPurchasedUnits: number;
  maxDevices: number;
  quotaKnown: boolean;
  window5hPct: number;
  window5hResetAt: string;
  window7dPct: number;
  window7dResetAt: string;
  claude5hPct?: number | null;
  claude7dPct?: number | null;
  mySharePct?: number | null;
  myUsable5hPct?: number | null;
  myUsable7dPct?: number | null;
  slots: CloudSeatSlot[];
}

export interface CloudSeatSubscription {
  id: number;
  orderNo: string;
  provider: string;
  planCode: string;
  seatsPurchased: number;
  proUnitsEquiv: number;
  pinnedAccountCode: string;
  exclusiveLock: boolean;
  priceCny: number;
  expiresAt: string;
}

export interface CloudSeatAssignedAccount {
  index: number;
  accountTag: string;
  provider: string;
  tierLabel: string;
  assignedSeats: number;
  totalSeats: number;
  reservedPct: number;
  exclusive: boolean;
  status: string;
  quotaKnown: boolean;
  myUsable5hPct: number;
  myUsable7dPct: number;
  window5hResetAt?: string;
  window7dResetAt?: string;
}

export interface CloudSeatCombinedQuota {
  accountCount: number;
  quotaKnown: boolean;
  myUsable5hPct: number;
  myUsable7dPct: number;
  next5hResetAt?: string;
  next7dResetAt?: string;
}

export interface CloudSeatBoundDevice {
  deviceTag: string;
  deviceName: string;
  deviceOs: string;
  deviceOsVersion?: string;
  clientKinds?: string[];
  firstSeenAt?: string;
  lastActiveAt?: string;
  lockedUntil?: string;
  isOnline: boolean;
  locked: boolean;
}

export interface CloudSeatMySummary {
  totalSeats: number;
  equivalentProCount: number;
  monthlyDevicesUsed: number;
  monthlyDevicesLimit: number;
  activeDevicesUsed?: number;
  activeDevicesLimit?: number;
  unbindsRemaining?: number;
  deviceCycleUnlockAt?: string;
  usable5hPct: number;
  usable7dPct: number;
  hasActiveLease: boolean;
  autoSwitchEnabled: boolean;
  cycleExpiresAt?: string;
  cycleDaysLeft: number;
  cycleUsedCny: number;
  combinedQuota?: CloudSeatCombinedQuota | null;
  assignedAccounts: CloudSeatAssignedAccount[];
  boundDevices: CloudSeatBoundDevice[];
}

export interface CloudSeatUsageTelemetry {
  cycleCostCny: number;
  window5hCny: number;
  todayCostCny: number;
  last7dCostCny: number;
  todayRequests: number;
}

export interface CloudSeatsSnapshot {
  allowed: boolean;
  gatewayUrl: string;
  seatsWebUrl: string;
  takoCliInstalled: boolean;
  takoCliVersion: string | null;
  user: CloudSeatUser | null;
  activeLeases: CloudSeatLease[];
  vehicles: CloudSeatVehicle[];
  activeSubscriptions: CloudSeatSubscription[];
  mySummary?: CloudSeatMySummary | null;
  usageTelemetry?: CloudSeatUsageTelemetry | null;
}

export type CloudSeatLaunchTarget = "hub" | "cli" | "tui";
export type CloudSeatActionKind = "switch" | "release";

export const api = {
  getSkillsHubSnapshot: () => invoke<SkillsHubSnapshot>("get_skills_hub_snapshot"),
  toggleSkillPlatform: (id: string, platform: ExtPlatform, enabled: boolean) =>
    invoke<SkillsHubSnapshot>("toggle_skill_platform", { id, platform, enabled }),
  alignSkillPlatforms: (id: string, targets: ExtPlatform[]) =>
    invoke<SkillsHubSnapshot>("align_skill_platforms", { id, targets }),
  uninstallSkill: (id: string) => invoke<SkillsHubSnapshot>("uninstall_skill", { id }),
  setSkillSyncMethod: (method: SkillSyncMethod) =>
    invoke<SkillsHubSnapshot>("set_skill_sync_method", { method }),
  setSkillDefaultTargets: (targets: ExtPlatform[]) =>
    invoke<SkillsHubSnapshot>("set_skill_default_targets", { targets }),
  stageSkillZipChunk: (uploadId: string | null, chunkBase64: string) =>
    invoke<string>("stage_skill_zip_chunk", { uploadId, chunkBase64 }),
  discardSkillZipUpload: (uploadId: string) =>
    invoke<void>("discard_skill_zip_upload", { uploadId }),
  importLocalSkill: (input: ImportLocalSkillRequest) =>
    invoke<SkillsHubSnapshot>("import_local_skill", { input }),
  scanAdoptLocalSkills: () => invoke<SkillsHubSnapshot>("scan_adopt_local_skills"),
  upsertSkillRepo: (repo: SkillRepo) =>
    invoke<SkillsHubSnapshot>("upsert_skill_repo", { repo }),
  removeSkillRepo: (owner: string, name: string) =>
    invoke<SkillsHubSnapshot>("remove_skill_repo", { owner, name }),
  discoverRepoSkills: (owner: string, name: string) =>
    invoke<DiscoverableSkill[]>("discover_repo_skills", { owner, name }),
  installDiscoveredSkill: (
    owner: string,
    name: string,
    subdir: string,
    targets: ExtPlatform[],
  ) => invoke<SkillsHubSnapshot>("install_discovered_skill", { owner, name, subdir, targets }),
  updateInstalledSkill: (id: string) =>
    invoke<SkillsHubSnapshot>("update_installed_skill", { id }),
  getExtensionNotes: () => invoke<NotesSnapshot>("get_extension_notes"),
  saveExtensionNote: (input: SaveNoteInput) =>
    invoke<NotesSnapshot>("save_extension_note", {
      key: input.key,
      note: input.note,
      category: input.category,
      locked: input.locked,
      source: input.source,
    }),
  deleteExtensionNote: (key: string) =>
    invoke<NotesSnapshot>("delete_extension_note", { key }),
  previewExtensionNotes: (request: OrganizeRequest) =>
    invoke<OrganizePreview>("preview_extension_notes", { request }),
  applyExtensionNotes: (request: OrganizeApplyRequest) =>
    invoke<NotesSnapshot>("apply_extension_notes", { request }),
  undoExtensionNotes: () => invoke<NotesSnapshot>("undo_extension_notes"),
  getDashboard: (refreshAccount: boolean) =>
    invoke<DashboardPayload>("get_dashboard", { refreshAccount }),
  getRunningStates: () =>
    invoke<Record<AppId, boolean>>("get_running_states"),
  loginOAuth: () => invoke<AccountStatus>("login_oauth"),
  loginWithKey: (key: string) => invoke<AccountStatus>("login_with_key", { key }),
  getInstallInviteCode: () => invoke<string | null>("get_install_invite_code"),
  detectInviteHint: (inspectClipboard = true) =>
    invoke<InviteHint>("detect_invite_hint", { inspectClipboard }),
  readClipboardInviteCode: () =>
    invoke<string | null>("read_clipboard_invite_code"),
  getRegisterRequirements: () =>
    invoke<RegisterRequirements>("get_register_requirements"),
  sendRegisterVerificationCode: (
    email: string,
    turnstileToken?: string | null,
  ) =>
    invoke<void>("send_register_verification_code", {
      email,
      turnstileToken: turnstileToken ?? null,
    }),
  registerAccount: (input: RegisterAccountInput) =>
    invoke<AccountStatus>("register_account", { ...input }),
  addSavedKey: (key: string, alias?: string | null, activate = true) =>
    invoke<AccountStatus>("add_saved_key", {
      key,
      alias: alias ?? null,
      activate,
    }),
  switchSavedKey: (keyId: string) =>
    invoke<AccountStatus>("switch_saved_key", { keyId }),
  removeSavedKey: (keyId: string) =>
    invoke<AccountStatus>("remove_saved_key", { keyId }),
  renameSavedKeyAlias: (keyId: string, alias?: string | null) =>
    invoke<AccountStatus>("rename_saved_key_alias", {
      keyId,
      alias: alias ?? null,
    }),
  logoutAccount: () => invoke<AccountStatus>("logout_account"),
  openUrl: (url: string) => invoke<void>("open_url", { url }),
  saveSettings: (input: SettingsPatch) =>
    invoke<SwitchState & { contextSync?: ContextSync }>("save_settings", { input }),
  syncWindowTheme: (themePref: ThemePref, isDark: boolean) =>
    invoke<void>("sync_window_theme", { themePref, isDark }),
  showWindowSystemMenu: () => invoke<void>("show_window_system_menu"),
  setPreferChineseUi: (
    enable: boolean,
    patchAntigravity: boolean,
    autoRestart: boolean,
  ) =>
    invoke<DashboardPayload>("set_prefer_chinese_ui", {
      enable,
      patchAntigravity,
      autoRestart,
    }),
  patchAppUi: (appId: AppId, autoRestart: boolean) =>
    invoke<AppSnapshot>("patch_app_ui", { appId, autoRestart }),
  restoreAppUi: (appId: AppId, autoRestart: boolean) =>
    invoke<AppSnapshot>("restore_app_ui", { appId, autoRestart }),
  patchAntigravityUi: (autoRestart: boolean) =>
    invoke<AppSnapshot>("patch_antigravity_ui", { autoRestart }),
  restoreAntigravityUi: (autoRestart: boolean) =>
    invoke<AppSnapshot>("restore_antigravity_ui", { autoRestart }),
  openMacosAppManagementSettings: () =>
    invoke<void>("open_macos_app_management_settings"),
  runElevatedUiPatchWorker: (appId: AppId, action: "patch" | "restore") =>
    invoke<AppSnapshot>("run_elevated_ui_patch_worker", { appId, action }),
  setAppMode: (appId: AppId, mode: AppMode, autoRestart: boolean) =>
    invoke<AppSnapshot>("set_app_mode", { appId, mode, autoRestart }),
  restartApp: (appId: AppId) => invoke<AppSnapshot>("restart_app", { appId }),
  closeApp: (appId: AppId) => invoke<AppSnapshot>("close_app", { appId }),
  antigravityRecoveryStart: () => invoke<number | null>("antigravity_recovery_start"),
  launchApp: (appId: AppId, recoverAgySince?: number) =>
    invoke<AppSnapshot>("launch_app", { appId, recoverAgySince }),
  diagnoseApp: (appId: AppId) => invoke<DiagnosticResult>("diagnose_app", { appId }),
  listClientModels: (appId: AppId, forceRefresh = false) =>
    invoke<ClientModelsResponse>("list_client_models", { appId, forceRefresh }),
  listContextModels: () => invoke<ContextModel[]>("list_context_models"),
  listPlazaModels: (forceRefresh = false) =>
    invoke<ClientModelsResponse>("list_plaza_models", { forceRefresh }),
  saveClientModelFilter: (appId: AppId, filter: ClientModelFilter) =>
    invoke<SwitchState>("save_client_model_filter", { appId, filter }),
  fetchTakoAnnouncements: (forceRefresh = false) =>
    invoke<TakoAnnouncement[]>("fetch_tako_announcements", { forceRefresh }),
  markAnnouncementsRead: (ids: string[]) =>
    invoke<SwitchState>("mark_announcements_read", { ids }),
  checkAppUpdates: () => invoke<ManifestCheckResult>("check_app_updates"),
  installOrUpgradeApp: (appId: AppId) =>
    invoke<InstallOutcome>("install_or_upgrade_app", { appId }),
  cancelAppInstall: (appId: AppId) =>
    invoke<void>("cancel_app_install", { appId }),
  ensureLocalGateway: () => invoke<boolean>("ensure_local_gateway"),
  codexLoginProbe: () => invoke<CodexLoginProbe>("codex_login_probe"),
  codexRefreshFusionCatalog: () =>
    invoke<CodexCatalogRefresh>("codex_refresh_fusion_catalog"),
  codexRecoverOfficialAuth: () => invoke<AppSnapshot>("codex_recover_official_auth"),
  checkSelfUpdateSmart: () => invoke<SelfUpdateCheckResult>("check_self_update_smart"),
  installSelfUpdate: () => invoke<void>("install_self_update"),
  runMcpLiveDemo: (input: LiveDemoRequest) =>
    invoke<LiveDemoResult>("run_mcp_live_demo", { input }),
  checkNodeRuntime: () => invoke<NodeRuntimeInfo>("check_node_runtime"),
  getEdgeOneStatus: (refreshAccount = true, cacheOnly = false) =>
    invoke<EdgeOneStatus>("get_edgeone_status", { refreshAccount, cacheOnly }),
  installEdgeOneRuntime: (forceUpgrade = false) =>
    invoke<EdgeOneStatus>("install_edgeone_runtime", { forceUpgrade }),
  loginEdgeOne: (site: "china" | "global" = "china") =>
    invoke<EdgeOneStatus>("login_edgeone", { site }),
  cancelEdgeOneLogin: () => invoke<boolean>("cancel_edgeone_login"),
  switchEdgeOneWorkspace: (workspace: string) =>
    invoke<EdgeOneStatus>("switch_edgeone_workspace", { workspace }),
  logoutEdgeOne: () => invoke<EdgeOneStatus>("logout_edgeone"),
  listEdgeOneSites: () => invoke<EdgeOneSiteRecord[]>("list_edgeone_sites"),
  inspectEdgeOneSource: (path: string) =>
    invoke<EdgeOneSourceInspection>("inspect_edgeone_source", { path }),
  pickEdgeOneSource: (kind: "folder" | "file" = "folder") =>
    invoke<string | null>("pick_edgeone_source", { kind }),
  createEdgeOneSampleSite: () =>
    invoke<EdgeOneSourceInspection>("create_edgeone_sample_site"),
  deployEdgeOneWebsite: (req: EdgeOneDeployRequest) =>
    invoke<EdgeOneDeployResult>("deploy_edgeone_website", { req }),
  cancelEdgeOneDeploy: () => invoke<boolean>("cancel_edgeone_deploy"),
  updateEdgeOneSiteMeta: (patch: EdgeOneSiteMetaPatch) =>
    invoke<EdgeOneSiteRecord[]>("update_edgeone_site_meta", { patch }),
  removeEdgeOneSiteRecord: (id: string) =>
    invoke<EdgeOneSiteRecord[]>("remove_edgeone_site_record", { id }),
  checkEdgeOneSitesHealth: (urls: string[]) =>
    invoke<EdgeOneSiteHealth[]>("check_edgeone_sites_health", { urls }),
  openLocalPath: (path: string) => invoke<void>("open_local_path", { path }),
  edgeoneEnvList: (
    projectPath: string,
    projectName?: string | null,
    environment: "production" | "preview" = "production",
  ) =>
    invoke<EdgeOneEnvVar[]>("edgeone_env_list", {
      projectPath,
      projectName: projectName ?? null,
      environment,
    }),
  edgeoneEnvSet: (
    projectPath: string,
    projectName: string | null | undefined,
    key: string,
    value: string,
    environment: "production" | "preview" = "production",
  ) =>
    invoke<EdgeOneEnvVar[]>("edgeone_env_set", {
      projectPath,
      projectName: projectName ?? null,
      key,
      value,
      environment,
    }),
  edgeoneEnvRemove: (
    projectPath: string,
    projectName: string | null | undefined,
    key: string,
    environment: "production" | "preview" = "production",
  ) =>
    invoke<EdgeOneEnvVar[]>("edgeone_env_remove", {
      projectPath,
      projectName: projectName ?? null,
      key,
      environment,
    }),
  edgeoneEnvPull: (
    projectPath: string,
    projectName: string | null | undefined,
    environment: "production" | "preview" = "production",
  ) =>
    invoke<string>("edgeone_env_pull", {
      projectPath,
      projectName: projectName ?? null,
      environment,
    }),
  getExtensionsSummary: () => invoke<ExtensionsSummary>("get_extensions_summary"),
  getMcpHubSnapshot: () => invoke<McpHubSnapshot>("get_mcp_hub_snapshot"),
  upsertMcpEntry: (entry: McpEntry) => invoke<McpHubSnapshot>("upsert_mcp_entry", { entry }),
  toggleMcpPlatform: (id: string, platform: ExtPlatform, enabled: boolean) =>
    invoke<McpHubSnapshot>("toggle_mcp_platform", { id, platform, enabled }),
  deleteMcpEntry: (id: string) => invoke<McpHubSnapshot>("delete_mcp_entry", { id }),
  alignMcpEntry: (id: string, source: ExtPlatform | null = null) =>
    invoke<McpHubSnapshot>("align_mcp_entry", { id, source }),
  alignAllMcpEntries: () => invoke<McpHubSnapshot>("align_all_mcp_entries"),
  parseMcpSnippet: (snippet: string) => invoke<McpEntry[]>("parse_mcp_snippet", { snippet }),
  exportMcpBackup: () => invoke<string>("export_mcp_backup"),
  importMcpBackup: (backup: string) => invoke<McpHubSnapshot>("import_mcp_backup", { backup }),
  getPromptsHubSnapshot: () => invoke<PromptsHubSnapshot>("get_prompts_hub_snapshot"),
  upsertPromptPreset: (platform: ExtPlatform, preset: PromptPreset) =>
    invoke<PromptsHubSnapshot>("upsert_prompt_preset", { platform, preset }),
  activatePromptPreset: (platform: ExtPlatform, id: string | null) =>
    invoke<PromptsHubSnapshot>("activate_prompt_preset", { platform, id }),
  deletePromptPreset: (platform: ExtPlatform, id: string) =>
    invoke<PromptsHubSnapshot>("delete_prompt_preset", { platform, id }),
  syncPromptToPlatforms: (source: ExtPlatform, id: string, targets: ExtPlatform[], activate: boolean) =>
    invoke<PromptsHubSnapshot>("sync_prompt_to_platforms", { source, id, targets, activate }),
  exportPromptsBackup: () => invoke<string>("export_prompts_backup"),
  importPromptsBackup: (backup: string) => invoke<PromptsHubSnapshot>("import_prompts_backup", { backup }),
  getPluginsHubSnapshot: (platform: ExtPlatform, includeAvailable = true) =>
    invoke<PluginsHubSnapshot>("get_plugins_hub_snapshot", { platform, includeAvailable }),
  togglePluginEnabled: (platform: ExtPlatform, id: string, enabled: boolean) =>
    invoke<PluginActionOutcome>("toggle_plugin_enabled", { platform, id, enabled }),
  installPluginEntry: (platform: ExtPlatform, id: string) =>
    invoke<PluginActionOutcome>("install_plugin_entry", { platform, id }),
  updatePluginEntry: (platform: ExtPlatform, id: string) =>
    invoke<PluginActionOutcome>("update_plugin_entry", { platform, id }),
  uninstallPluginEntry: (platform: ExtPlatform, id: string) =>
    invoke<PluginActionOutcome>("uninstall_plugin_entry", { platform, id }),
  addPluginMarketplace: (platform: ExtPlatform, source: string) =>
    invoke<PluginActionOutcome>("add_plugin_marketplace", { platform, source }),
  removePluginMarketplace: (platform: ExtPlatform, name: string) =>
    invoke<PluginActionOutcome>("remove_plugin_marketplace", { platform, name }),
  reportFrontendError: (input: FrontendErrorInput) =>
    invoke<void>("report_frontend_error", { input }).catch(() => {
      // Telemetry error capture must never disrupt the UI.
    }),
  trackFrontendUiEvent: (input: FrontendUiEventInput) =>
    invoke<void>("track_frontend_ui_event", { input }).catch(() => {
      // Telemetry UI tracking must never disrupt user flows.
    }),
  submitUserFeedback: (input: FeedbackSubmission) =>
    invoke<FeedbackReceipt>("submit_user_feedback", { input }),
  getSanitizedDiagnosticsPreview: () =>
    invoke<Record<string, unknown>>("get_sanitized_diagnostics_preview"),
  getSanitizedRuntimeLogPreview: () =>
    invoke<RuntimeLogPreview>("get_sanitized_runtime_log_preview"),
  runNetworkDiagnostics: () =>
    invoke<NetworkDiagnosticsReport>("run_network_diagnostics"),
  getNetworkRuntimeStatus: () =>
    invoke<NetworkRuntimeStatus>("get_network_runtime_status"),
  getGrowthSnapshot: (refresh: boolean, days: 7 | 30 = 7) =>
    invoke<GrowthSnapshot>("get_growth_snapshot", { refresh, days }),
  getGrowthSummary: () =>
    invoke<GrowthSnapshot>("get_growth_summary"),
  bindReferralInviter: (code: string) =>
    invoke<GrowthSnapshot>("bind_referral_inviter", { code }),
  saveSharePoster: (pngBase64: string) =>
    invoke<string>("save_share_poster", { pngBase64 }),
  revealPath: (path: string) =>
    invoke<void>("reveal_path", { path }),
  trackGrowthShare: (medium: GrowthShareMedium) =>
    invoke<void>("track_growth_share", { medium }).catch(() => {
      // Telemetry share tracking must never disrupt user flows.
    }),
  getIdePluginsSnapshot: () =>
    invoke<IdePluginsSnapshot>("get_ide_plugins_snapshot"),
  setIdePluginMode: (
    editorId: IdeEditorId,
    pluginId: IdePluginId,
    mode: AppMode,
  ) =>
    invoke<IdeActionOutcome>("set_ide_plugin_mode", {
      editorId,
      pluginId,
      mode,
    }),
  applyIdeClaudeCodeAllEditors: (mode: AppMode) =>
    invoke<IdeBatchApplyResult>("apply_ide_claude_code_all_editors", { mode }),
  installIdePlugin: (editorId: IdeEditorId, pluginId: IdePluginId) =>
    invoke<IdeActionOutcome>("install_ide_plugin", { editorId, pluginId }),
  uninstallIdePlugin: (editorId: IdeEditorId, pluginId: IdePluginId) =>
    invoke<IdeActionOutcome>("uninstall_ide_plugin", { editorId, pluginId }),
  launchIdeEditor: (editorId: IdeEditorId) =>
    invoke<IdeActionOutcome>("launch_ide_editor", { editorId }),
  restartIdeEditor: (editorId: IdeEditorId) =>
    invoke<IdeActionOutcome>("restart_ide_editor", { editorId }),
  restoreIdeEditorBackup: (editorId: IdeEditorId) =>
    invoke<IdeActionOutcome>("restore_ide_editor_backup", { editorId }),
  getCliToolsSnapshot: () => invoke<CliToolsSnapshot>("get_cli_tools_snapshot"),
  setCliToolMode: (toolId: CliToolId, mode: AppMode) =>
    invoke<CliActionOutcome>("set_cli_tool_mode", { toolId, mode }),
  updateCliToolConfig: (
    toolId: CliToolId,
    model?: string | null,
    effort?: string | null,
    skipPermissions?: boolean | null,
  ) =>
    invoke<CliActionOutcome>("update_cli_tool_config", {
      toolId,
      model: model ?? null,
      effort: effort ?? null,
      skipPermissions: skipPermissions ?? null,
    }),
  installOrUpdateTakoCli: () =>
    invoke<CliActionOutcome>("install_or_update_tako_cli"),
  installOrUpdateCliTool: (toolId: CliToolId) =>
    invoke<CliActionOutcome>("install_or_update_cli_tool", { toolId }),
  checkCliUpdates: () => invoke<CliUpdatesCheckResult>("check_cli_updates"),
  updateAllCliTools: () => invoke<CliToolsUpdateAllResult>("update_all_cli_tools"),
  syncTakoCliAuth: () => invoke<CliActionOutcome>("sync_tako_cli_auth"),
  launchCliInTerminal: (
    toolId: CliToolId,
    terminalId?: string | null,
    workDir?: string | null,
    overrideModel?: string | null,
    useSecondary?: boolean | null,
  ) =>
    invoke<CliActionOutcome>("launch_cli_in_terminal", {
      toolId,
      terminalId: terminalId ?? null,
      workDir: workDir ?? null,
      overrideModel: overrideModel ?? null,
      useSecondary: useSecondary ?? null,
    }),
  getCloudSeatsSnapshot: () =>
    invoke<CloudSeatsSnapshot>("get_cloud_seats_snapshot"),
  launchCloudSeatSession: (
    target: CloudSeatLaunchTarget,
    accountCode?: string | null,
  ) =>
    invoke<string>("launch_cloud_seat_session", {
      target,
      accountCode: accountCode ?? null,
    }),
  runCloudSeatAction: (
    action: CloudSeatActionKind,
    accountCode?: string | null,
  ) =>
    invoke<string>("run_cloud_seat_action", {
      action,
      accountCode: accountCode ?? null,
    }),
};
