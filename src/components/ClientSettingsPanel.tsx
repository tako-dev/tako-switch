import { useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  Copy,
  Download,
  ExternalLink,
  Info,
  Laptop,
  Loader2,
  Power,
  RefreshCw,
  RotateCw,
  ShieldCheck,
  SlidersHorizontal,
  Terminal,
} from "lucide-react";
import {
  api,
  type AppId,
  type AppMode,
  type AppSnapshot,
  type AppUpdateStatus,
  type ClientModelOption,
  type ClaudePermissionMode,
  type CloudSeatLaunchTarget,
  type CloudSeatsSnapshot,
  type CodexLoginProbe,
  type DashboardPayload,
  type InstallProgressEvent,
  type SettingsPatch,
  type UiPatchProgressEvent,
} from "../lib/api";
import { formatUnsupportedPlatformMessage } from "../lib/install-progress";
import { AppBrandIcon } from "./BrandIcons";
import { CloudSeatBrandMark } from "./CloudSeatBrandMark";
import {
  resolveActiveSeatTag,
  resolvePurchasedSeats,
  scrubCloudSeatText,
} from "./cloud-seat-format";
import { MaxContextLengthCard } from "./MaxContextLengthCard";
import {
  APP_DISPLAY_NAMES,
  APP_SUBTITLES,
  InfoTooltip,
  SegmentedControl,
  StatusPill,
  ToggleSwitch,
  clientModeLabel,
  formatBytes,
  formatModelFilterLabel,
  formatVersion,
  installStageLabel,
} from "./UiPrimitives";

interface ClientSettingsPanelProps {
  app: AppSnapshot;
  dashboard: DashboardPayload;
  update?: AppUpdateStatus;
  progress?: InstallProgressEvent;
  uiPatchProgress?: UiPatchProgressEvent | null;
  isBusy: boolean;
  cancelling: boolean;
  needsRestart: boolean;
  savingInlineSetting: boolean;
  onSetMode: (app: AppSnapshot, mode: AppMode) => void;
  onRecoverCodexAuth?: () => void;
  codexAuth?: CodexLoginProbe | null;
  codexAuthLoading?: boolean;
  codexSwitchError?: string | null;
  onDismissCodexSwitchError?: () => void;
  onLaunchApp: (appId: AppId) => void;
  onRestartApp: (appId: AppId) => void;
  onCloseApp: (appId: AppId) => void;
  onInstallOrUpgrade: (appId: AppId) => void;
  onCancelInstall: (appId: AppId) => void;
  onRediagnose: (appId: AppId) => void;
  onPatchAppUi: (app: AppSnapshot) => void;
  onRestoreAppUi: (app: AppSnapshot) => void;
  onOpenModelPicker: (appId: AppId) => void;
  onSaveInlineSettings: (patch: SettingsPatch, successMessage: string) => Promise<void>;
  cloudSeats?: CloudSeatsSnapshot | null;
  busyCloudSeatKey?: string | null;
  onOpenCloudSeats?: () => void;
  onLaunchCloudSeat?: (target: CloudSeatLaunchTarget, accountCode?: string | null) => void;
}

function getUiPatchPresentation(app: AppSnapshot): {
  title: string;
  desc: string;
  pillText: string;
  pillTone: "ok" | "warn" | "neutral";
  actionLabel: string;
  canRestore: boolean;
} {
  const isClaude = app.id === "claude";
  const scopeDesc = isClaude
    ? "Chat、Cowork 与 Code 界面均已汉化"
    : "系统菜单、托盘与工作台界面均已汉化";
  const unpatchedDesc = isClaude
    ? "一键注入简体中文界面词典，支持无损还原"
    : "一键注入简体中文界面词典，支持无损还原";

  switch (app.uiPatch.status) {
    case "patched":
      if (app.uiPatch.updateAvailable) {
        return {
          title: "简体中文词典可更新",
          desc: app.uiPatch.note ?? "检测到新版词典，关闭客户端自动同步或点击立即更新",
          pillText: "可更新",
          pillTone: "warn",
          actionLabel: "更新汉化",
          canRestore: true,
        };
      }
      return {
        title: "界面简体中文",
        desc: app.uiPatch.note ?? scopeDesc,
        pillText: "已生效",
        pillTone: "ok",
        actionLabel: "重新应用",
        canRestore: true,
      };
    case "outdated_after_upgrade":
      return {
        title: "升级后需重打汉化",
        desc: app.uiPatch.note ?? "客户端已升级，点击重新应用恢复简体中文界面",
        pillText: "需重打",
        pillTone: "warn",
        actionLabel: "重新应用",
        canRestore: app.uiPatch.hasValidBackup,
      };
    case "unsupported":
      return {
        title: "界面简体中文",
        desc: app.uiPatch.note ?? "当前安装包结构受限，配置级中文回复仍正常生效",
        pillText: "暂不支持",
        pillTone: "neutral",
        actionLabel: "尝试应用",
        canRestore: app.uiPatch.hasValidBackup,
      };
    default:
      return {
        title: "界面简体中文",
        desc: app.uiPatch.note ?? unpatchedDesc,
        pillText: app.install.installed ? "未开启" : "未安装",
        pillTone: "neutral",
        actionLabel: "开启界面汉化",
        canRestore: app.uiPatch.hasValidBackup,
      };
  }
}

function sanitizeDiagnosticNote(note: string): string {
  return scrubCloudSeatText(
    note
      .replace(/127\.0\.0\.1:\d+/g, "本地网关")
      .replace(/localhost:\d+/g, "本地网关")
      .replace(
        /\b(?:tako-managed-[a-z0-9-]+|sk-[a-z0-9_-]*placeholder[a-z0-9_-]*|placeholder[_-]?token[a-z0-9_-]*)\b/gi,
        "本地托管凭据",
      ),
  );
}

export function ClientSettingsPanel({
  app,
  dashboard,
  update,
  progress,
  uiPatchProgress,
  isBusy,
  cancelling,
  needsRestart,
  savingInlineSetting,
  onSetMode,
  onRecoverCodexAuth,
  codexAuth,
  codexAuthLoading = false,
  codexSwitchError,
  onDismissCodexSwitchError,
  onLaunchApp,
  onRestartApp,
  onCloseApp,
  onInstallOrUpgrade,
  onCancelInstall,
  onRediagnose,
  onPatchAppUi,
  onRestoreAppUi,
  onOpenModelPicker,
  onSaveInlineSettings,
  cloudSeats = null,
  busyCloudSeatKey = null,
  onOpenCloudSeats,
  onLaunchCloudSeat,
}: ClientSettingsPanelProps) {
  const [diagOpen, setDiagOpen] = useState(false);
  const [recoverDismissed, setRecoverDismissed] = useState(false);
  const [recoverOpen, setRecoverOpen] = useState(false);
  const [officialOpen, setOfficialOpen] = useState(false);
  const [emptyHintDismissed, setEmptyHintDismissed] = useState(false);
  const [claudeAdvancedOpen, setClaudeAdvancedOpen] = useState(false);
  const [agyKeyOpen, setAgyKeyOpen] = useState(() =>
    Boolean((dashboard.state.agyApiKey ?? "").trim()),
  );
  const [agyKeyDraft, setAgyKeyDraft] = useState(dashboard.state.agyApiKey ?? "");
  const [claudeSubtitleDraft, setClaudeSubtitleDraft] = useState(
    dashboard.state.gatewayDisplaySubtitle ?? "Tako AI Gateway",
  );
  const [workbuddyModels, setWorkbuddyModels] = useState<ClientModelOption[]>([]);
  const [loadingWorkbuddyModels, setLoadingWorkbuddyModels] = useState(false);

  useEffect(() => {
    setDiagOpen(false);
    setClaudeAdvancedOpen(false);
    setAgyKeyOpen(Boolean((dashboard.state.agyApiKey ?? "").trim()));
    setRecoverDismissed(false);
    setRecoverOpen(false);
    setOfficialOpen(false);
    setEmptyHintDismissed(false);
  }, [app.id]);

  useEffect(() => {
    if (app.id !== "workbuddy") return;
    let cancelled = false;
    setLoadingWorkbuddyModels(true);
    void api
      .listClientModels("workbuddy", false)
      .then((res) => {
        if (!cancelled) setWorkbuddyModels(res.models);
      })
      .catch(() => {
        // Fallback options rendered cleanly when offline or logged out.
      })
      .finally(() => {
        if (!cancelled) setLoadingWorkbuddyModels(false);
      });
    return () => {
      cancelled = true;
    };
  }, [
    app.id,
    dashboard.account.loggedIn,
    dashboard.state.modelFilters?.workbuddy?.mode,
    dashboard.state.modelFilters?.workbuddy?.enabledIds.join(","),
  ]);

  useEffect(() => {
    setAgyKeyDraft(dashboard.state.agyApiKey ?? "");
  }, [dashboard.state.agyApiKey]);

  useEffect(() => {
    setClaudeSubtitleDraft(dashboard.state.gatewayDisplaySubtitle ?? "Tako AI Gateway");
  }, [dashboard.state.gatewayDisplaySubtitle]);

  const isDsh = app.id === "dsh-tako";
  const isCodex = app.id === "codex";
  const unsupportedPlatform = Boolean(update && !update.platformSupported);
  const unsupportedReason = unsupportedPlatform
    ? formatUnsupportedPlatformMessage(
        APP_DISPLAY_NAMES[app.id] ?? app.name,
        update,
        dashboard.os,
        dashboard.arch,
      )
    : "";

  const pendingAutoTako =
    Boolean(dashboard.account.loggedIn) &&
    app.mode === "official" &&
    !isCodex &&
    !(dashboard.state.explicitOfficialApps ?? []).includes(app.id);
  const codexPendingAutoMode: AppMode | null =
    isCodex &&
    Boolean(dashboard.account.loggedIn) &&
    app.mode === "official" &&
    !(dashboard.state.explicitOfficialApps ?? []).includes(app.id)
      ? dashboard.state.uiMode === "simple"
        ? "tako"
        : "fusion"
      : null;
  const displayMode: AppMode = pendingAutoTako ? "tako" : app.mode;
  const codexDisplayMode: AppMode = codexPendingAutoMode ?? app.mode;

  const modelFilter =
    app.id === "claude"
      ? dashboard.state.modelFilters?.claude
      : app.id === "codex"
        ? dashboard.state.modelFilters?.codex
        : app.id === "antigravity"
          ? dashboard.state.modelFilters?.antigravity
          : app.id === "workbuddy"
            ? dashboard.state.modelFilters?.workbuddy
            : undefined;

  const codexOfficial =
    Boolean(codexAuth) &&
    (codexAuth?.officialActive ?? codexAuth?.uncertainKeyring ?? false);
  const codexRecoverable = Boolean(codexAuth?.recoverable) && !recoverDismissed;
  const codexNoBackup =
    Boolean(codexAuth) &&
    !codexAuthLoading &&
    !codexOfficial &&
    !codexAuth?.recoverable &&
    !emptyHintDismissed;
  const codexTakoCount = modelFilter?.enabledIds.length ?? 0;
  const codexCatalogEmpty = isCodex && codexDisplayMode === "fusion" && codexTakoCount === 0;

  const modeOptions: { id: "official" | "tako"; label: string }[] = isDsh
    ? [
        { id: "official", label: "独立登录" },
        { id: "tako", label: "同步密钥" },
      ]
    : [
        { id: "official", label: "官方" },
        { id: "tako", label: "Tako" },
      ];

  const modeHelp = pendingAutoTako
    ? isDsh
      ? app.running
        ? "默认同步 Tako 密钥；当前会话不中断，下次重启后生效。"
        : "默认同步 Tako 密钥，启动时自动写入。"
      : app.running
        ? "默认启用 Tako 模式；当前会话不中断，下次重启后自动切换。"
        : "默认启用 Tako 模式，启动时自动连接本地网关。"
    : app.id === "claude"
      ? "Tako 模式免官方登录，与官方个人会话数据隔离。"
      : app.id === "antigravity"
        ? "已选模型自动映射至 32 个槽位并连接本地网关。"
        : app.id === "workbuddy"
          ? "自动写入 Tako 模型并保留原有连接器，新建对话默认选中。"
          : "同步模式自动写入当前 Tako 密钥；独立模式保留应用内登录。";

  const patchInfo = getUiPatchPresentation(app);
  const artifactSize = formatBytes(update?.artifact?.size);
  const issueCount = app.diagnostic.issues.length;
  const sanitizedNotes = app.diagnostic.notes.map(sanitizeDiagnosticNote);
  const agyKeyDirty = agyKeyDraft.trim() !== (dashboard.state.agyApiKey ?? "").trim();
  const claudeSubtitleDirty =
    claudeSubtitleDraft.trim() !==
    (dashboard.state.gatewayDisplaySubtitle ?? "Tako AI Gateway").trim();
  const hasHarnessCard =
    app.id === "claude" || app.id === "antigravity" || app.id === "codex";

  return (
    <div
      data-testid={`client-settings-panel-${app.id}`}
      className="tako-page-sub flex flex-col"
    >
      {/* Page Header & Primary Action */}
      <div className="flex flex-wrap items-start justify-between gap-4">
        <div className="min-w-0 flex-1">
          <div className="text-[11px] font-bold tracking-[0.08em] uppercase text-[var(--accent)] mb-1">
            软件独立设置
          </div>
          <div className="flex items-center gap-2.5">
            <AppBrandIcon appId={app.id} className="h-7 w-7" />
            <h1 className="text-[20px] font-semibold tracking-[-0.025em] text-[var(--text-primary)] leading-tight truncate">
              {APP_DISPLAY_NAMES[app.id]}
            </h1>
          </div>
          <p className="text-[12.5px] text-[var(--text-secondary)] mt-1.5">
            {APP_SUBTITLES[app.id]}
          </p>
        </div>

        <div className="flex items-center gap-2 shrink-0 pt-1">
          {!app.install.installed ? (
            unsupportedPlatform ? (
              <span
                data-testid={`client-unsupported-${app.id}`}
                title={unsupportedReason}
                className="h-[34px] px-3.5 rounded-[9px] bg-[var(--bg-subtle)] text-[var(--text-muted)] text-[12.5px] font-semibold inline-flex items-center gap-1.5 cursor-not-allowed select-none"
              >
                当前架构暂不支持
              </span>
            ) : (
              <button
                type="button"
                data-testid="client-primary-install-btn"
                disabled={isBusy}
                onClick={() => onInstallOrUpgrade(app.id)}
                className="h-[34px] px-3.5 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12.5px] font-semibold inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-60"
              >
                <Download className="h-3.5 w-3.5" />
                <span>{isBusy ? "安装中..." : "一键安装"}</span>
              </button>
            )
          ) : app.running ? (
            <>
              <button
                type="button"
                data-testid="client-primary-restart-btn"
                disabled={isBusy}
                onClick={() => onRestartApp(app.id)}
                className={`h-[34px] px-3.5 rounded-[9px] text-[12.5px] font-semibold inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-60 ${
                  needsRestart
                    ? "bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white"
                    : "border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)]"
                }`}
              >
                <RotateCw className={`h-3.5 w-3.5 ${isBusy ? "animate-spin" : ""}`} />
                <span>{needsRestart ? "重启生效" : "重启应用"}</span>
              </button>
              <button
                type="button"
                data-testid="client-primary-launch-btn"
                disabled={isBusy}
                onClick={() => onLaunchApp(app.id)}
                className="h-[34px] px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-60"
              >
                <ExternalLink className="h-3.5 w-3.5" />
                <span>置前</span>
              </button>
            </>
          ) : (
            <button
              type="button"
              data-testid="client-primary-launch-btn"
              disabled={isBusy}
              onClick={() => onLaunchApp(app.id)}
              className="h-[34px] px-3.5 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12.5px] font-semibold inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-60"
            >
              <ExternalLink className="h-3.5 w-3.5" />
              <span>打开应用</span>
            </button>
          )}
        </div>
      </div>

      {/* State & Recovery Banners */}
      {isCodex && codexAuthLoading && (
        <CodexNotice
          testId="codex-auth-loading-banner"
          tone="info"
          title="正在只读检查 Codex 登录状态"
          body="不修改本地文件，检查完成后即可切换模式。"
        />
      )}
      {isCodex && codexSwitchError && (
        <CodexNotice
          testId="codex-switch-error-banner"
          tone="danger"
          title={`切换没有完成，仍是「${clientModeLabel(app)}」`}
          body={codexSwitchError}
          actions={
            <>
              <button
                type="button"
                onClick={() => void navigator.clipboard.writeText(codexSwitchError)}
                className="h-7 px-2.5 rounded-[7px] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
              >
                <Copy className="h-3 w-3 inline mr-1" />
                复制诊断信息
              </button>
              <button
                type="button"
                onClick={onDismissCodexSwitchError}
                className="h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] text-[12px] font-medium cursor-pointer"
              >
                知道了
              </button>
            </>
          }
        />
      )}
      {needsRestart && !(isCodex && codexSwitchError) && (
        <CodexNotice
          testId="client-restart-banner"
          tone="warn"
          title={
            isCodex
              ? `已切到${clientModeLabel(app)}，重开 Codex 后生效`
              : `${APP_DISPLAY_NAMES[app.id]} 配置已更新，重启后生效`
          }
          body={
            isCodex
              ? "Codex 仅在启动时读取模型目录，请彻底退出后重开（⌘Q / 托盘退出）。"
              : "当前客户端正在运行，点击右侧按钮即可安全重启并加载新配置。"
          }
          actions={
            <button
              type="button"
              data-testid="client-restart-banner-action"
              disabled={isBusy}
              onClick={() => (app.running ? onRestartApp(app.id) : onLaunchApp(app.id))}
              className="h-7 px-2.5 rounded-[7px] bg-[var(--text-primary)] text-[var(--bg-card)] text-[12px] font-semibold cursor-pointer disabled:opacity-50"
            >
              {isCodex
                ? app.running
                  ? "退出并重开 Codex"
                  : "打开 Codex"
                : app.running
                  ? "立即重启"
                  : "打开应用"}
            </button>
          }
        />
      )}
      {isCodex && codexRecoverable && (
        <CodexNotice
          testId="codex-recoverable-banner"
          tone="info"
          title="你的官方 ChatGPT 账号可以找回"
          body="检测到完整的官方登录备份，一键找回后即可进入融合模式，官方历史与 Tako 模型同屏可用。"
          actions={
            <>
              <button
                type="button"
                onClick={() => setRecoverDismissed(true)}
                className="h-7 px-2.5 rounded-[7px] text-[12px] font-medium text-[var(--text-secondary)] cursor-pointer"
              >
                暂不
              </button>
              <button
                type="button"
                data-testid="codex-recover-open-btn"
                onClick={() => setRecoverOpen(true)}
                className="h-7 px-2.5 rounded-[7px] bg-[var(--accent)] text-white text-[12px] font-semibold cursor-pointer"
              >
                找回官方账号
              </button>
            </>
          }
        />
      )}
      {isCodex && codexNoBackup && (
        <CodexNotice
          testId="codex-no-backup-banner"
          tone="warn"
          title="备份里没有可用的官方登录"
          body="切回官方模式后在 Codex 内重新登录即可，原有本地会话历史均完整保留。"
          actions={
            <>
              <button
                type="button"
                onClick={() => setEmptyHintDismissed(true)}
                className="h-7 px-2.5 rounded-[7px] text-[12px] font-medium text-[var(--text-secondary)] cursor-pointer"
              >
                知道了
              </button>
              <button
                type="button"
                onClick={() => {
                  setDiagOpen(true);
                  setOfficialOpen(true);
                }}
                className="h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] text-[12px] font-medium cursor-pointer"
              >
                如何切回官方
              </button>
            </>
          }
        />
      )}

      {/* 3-Card Status Strip */}
      <div className="grid grid-cols-3 tako-list-stack">
        <div className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] tako-panel-head">
          <div className="text-[11px] text-[var(--text-muted)] flex items-center justify-between gap-1">
            <span>安装状态</span>
            {app.running && (
              <span className="inline-flex items-center gap-1 text-[10.5px] text-[var(--success)] font-medium">
                <span className="tako-live-dot" />
                运行中
              </span>
            )}
          </div>
          <div className="mt-1.5 text-[14px] font-semibold text-[var(--text-primary)] tabular-nums truncate">
            {app.install.installed
              ? app.install.version
                ? `已安装 · ${formatVersion(app.install.version)}`
                : "已安装"
              : "未安装"}
          </div>
        </div>

        <div className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] tako-panel-head">
          <div className="text-[11px] text-[var(--text-muted)]">运行模式</div>
          <div
            data-testid="client-status-mode"
            className={`mt-1.5 text-[14px] font-semibold truncate ${
              app.mode === "official" ? "text-[var(--text-primary)]" : "text-[var(--success)]"
            }`}
          >
            {clientModeLabel(app)}
          </div>
        </div>

        <div className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] tako-panel-head">
          <div className="text-[11px] text-[var(--text-muted)]">更新状态</div>
          {update?.hasUpdate && update.remoteVersion ? (
            <button
              type="button"
              disabled={isBusy}
              onClick={() => onInstallOrUpgrade(app.id)}
              className="mt-1.5 text-[14px] font-semibold text-[var(--accent)] hover:underline cursor-pointer truncate block text-left tabular-nums disabled:opacity-50"
            >
              升级至 {formatVersion(update.remoteVersion)}
            </button>
          ) : (
            <div
              className="mt-1.5 text-[14px] font-semibold text-[var(--text-primary)] truncate"
              title={unsupportedPlatform ? unsupportedReason : undefined}
            >
              {unsupportedPlatform
                ? "当前架构暂不支持"
                : app.install.installed
                  ? "已是最新版"
                  : "等待安装"}
            </div>
          )}
        </div>
      </div>

      {/* Primary Card: Connection & Model (promoted to top for instant scan) */}
      <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] overflow-hidden">
        <div className="tako-panel-head border-b border-[var(--border)]">
          <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
            {isDsh ? "账号同步" : "连接与模型"}
          </h2>
        </div>

        <div className="divide-y divide-[var(--border)] tako-panel-body">
          {/* Mode Row */}
          {isCodex ? (
            <CodexModeSelector
              mode={codexDisplayMode}
              busy={isBusy}
              loading={codexAuthLoading}
              official={codexOfficial}
              onSelect={(next) => onSetMode(app, next)}
            />
          ) : (
            <div className="tako-setting-row flex flex-wrap items-center justify-between gap-4">
              <div className="min-w-0 flex-1">
                <div className="text-[13px] font-medium text-[var(--text-primary)]">
                  运行模式
                </div>
                <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5 leading-snug">
                  {modeHelp}
                </p>
              </div>
              <SegmentedControl
                testId="client-mode-segment"
                options={modeOptions}
                value={displayMode === "fusion" ? "fusion-pending-ui" : displayMode}
                disabled={isBusy}
                onChange={(next) => {
                  if (next === "official" || next === "tako") onSetMode(app, next);
                }}
              />
            </div>
          )}

          {/* Model Selection Row (non-DSH clients) */}
          {!isDsh && (
            <div className="tako-setting-row flex flex-wrap items-center justify-between gap-4">
              <div className="min-w-0 flex-1">
                <div className="text-[13px] font-medium text-[var(--text-primary)]">
                  可用模型列表
                </div>
                <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5 leading-snug">
                  {isCodex
                    ? codexDisplayMode === "tako"
                      ? "当前仅展示 Tako 模型，Codex 与 Work 均走 Tako 通道。"
                      : codexDisplayMode === "official"
                        ? "切至融合或 Tako 全托管后，所选模型目录将自动生效。"
                        : codexCatalogEmpty
                          ? "尚未勾选 Tako 模型，当前列表仅显示官方模型。"
                          : "官方模型与 [Tako] 模型同屏展示，按所选模型自动分流。"
                    : app.mode === "tako"
                      ? app.id === "antigravity"
                        ? "精简勾选主力模型，优先填入 32 个自定义槽位。"
                        : app.id === "workbuddy"
                          ? "勾选后实时同步至 WorkBuddy 模型目录，无需重启。"
                          : "自定义该客户端在 Tako 模式下展示的模型目录。"
                      : "切至 Tako 模式后，此处选择的模型目录自动生效。"}
                </p>
              </div>
              <button
                type="button"
                data-testid="client-open-model-picker"
                onClick={() => onOpenModelPicker(app.id)}
                className="h-[34px] px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-2 transition cursor-pointer shrink-0 tabular-nums"
              >
                <SlidersHorizontal className="h-3.5 w-3.5 text-[var(--accent)]" />
                <span>{formatModelFilterLabel(app.id, modelFilter)}</span>
              </button>
            </div>
          )}

          {/* WorkBuddy-only: Default Selected Model */}
          {app.id === "workbuddy" && (() => {
            const fallbackDefaults: { id: string; displayName: string }[] = [
              { id: "gemini-4-neon", displayName: "Gemini 4 Neon" },
              { id: "gemini-4-hydrogen", displayName: "Gemini 4 Hydrogen" },
              { id: "gemini-4-carbon", displayName: "Gemini 4 Carbon" },
              { id: "claude-opus-5-5", displayName: "Claude Opus 5.5" },
              { id: "claude-sonnet-5-5", displayName: "Claude Sonnet 5.5" },
              { id: "gpt-6.2-sol", displayName: "GPT-6.2 Sol" },
              { id: "gpt-6.2-astra", displayName: "GPT-6.2 Astra" },
              { id: "deepseek-v4.1-flash", displayName: "DeepSeek V4.1 Flash" },
              { id: "swe-2-1", displayName: "SWE-2.1" },
            ];
            const visibleOptions = workbuddyModels
              .filter((m) => m.visible)
              .map((m) => ({ id: m.id, displayName: m.displayName }));
            const options = visibleOptions.length > 0 ? visibleOptions : fallbackDefaults;
            const currentPref = (dashboard.state.workbuddyDefaultModel ?? "").trim();
            const hasPrefInOptions =
              !currentPref ||
              options.some((o) => o.id.toLowerCase() === currentPref.toLowerCase());
            const firstOption = options[0];

            return (
              <div className="tako-setting-row flex flex-wrap items-center justify-between gap-4">
                <div className="min-w-0 flex-1">
                  <div className="text-[13px] font-medium text-[var(--text-primary)]">
                    默认选中模型
                  </div>
                  <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5 leading-snug">
                    {app.mode === "tako" && app.running
                      ? "新建对话默认选中的模型，修改后重启生效。"
                      : "新建对话时自动默认选中的 Tako 模型。"}
                  </p>
                </div>
                <select
                  aria-label="WorkBuddy 默认选中模型"
                  data-testid="workbuddy-default-model-select"
                  value={currentPref}
                  disabled={savingInlineSetting || loadingWorkbuddyModels}
                  onChange={(e) => {
                    const nextVal = e.target.value;
                    const chosen = options.find((o) => o.id === nextVal);
                    const label = chosen
                      ? chosen.displayName
                      : `自动首选（${firstOption?.displayName ?? "Claude Opus 5.5"}）`;
                    const suffix =
                      app.mode === "tako" && app.running
                        ? "（重启 WorkBuddy 后生效）"
                        : "（下次打开自动选中）";
                    void onSaveInlineSettings(
                      { workbuddyDefaultModel: nextVal },
                      `WorkBuddy 默认模型已设为 ${label}${suffix}`,
                    );
                  }}
                  className="h-[34px] max-w-[230px] px-2.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)] cursor-pointer disabled:opacity-50 shrink-0"
                >
                  <option value="">
                    {`自动首选（${firstOption?.displayName ?? "Claude Opus 5.5"}）`}
                  </option>
                  {!hasPrefInOptions && currentPref && (
                    <option value={currentPref}>{currentPref}</option>
                  )}
                  {options.map((opt) => (
                    <option key={opt.id} value={opt.id}>
                      {opt.displayName}
                    </option>
                  ))}
                </select>
              </div>
            );
          })()}

          {/* Antigravity-only Cloud Seats Quick Card (ZERO DOM when not allowed) */}
          {app.id === "antigravity" && cloudSeats?.allowed === true && (() => {
            const activeLease = cloudSeats.activeLeases[0] ?? null;
            const activeSeatTag = resolveActiveSeatTag(cloudSeats);
            const purchasedSeats = resolvePurchasedSeats(cloudSeats);
            const hasSeatAccess =
              purchasedSeats > 0 ||
              Boolean(activeLease) ||
              Boolean(cloudSeats.mySummary?.hasActiveLease);
            const seatReady = cloudSeats.seatRuntimeReady ?? true;
            return (
              <div
                data-testid="agy-cloud-seats-card"
                className="tako-setting-row flex flex-col gap-2.5"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2 min-w-0">
                    <CloudSeatBrandMark className="h-6 w-6 shrink-0" />
                    <div className="min-w-0">
                      <div className="flex items-center gap-1.5 flex-wrap">
                        <span className="text-[13px] font-medium text-[var(--text-primary)]">
                          Antigravity 云端坐席
                        </span>
                        <span className="inline-flex items-center gap-1 text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent-border)]">
                          <ShieldCheck className="h-2.5 w-2.5" />
                          <span>双轨独立额度</span>
                        </span>
                        {(activeLease || cloudSeats.mySummary?.hasActiveLease) && activeSeatTag && (
                          <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded bg-[var(--success-soft)] text-[var(--success)] font-mono">
                            在线 · {activeSeatTag}
                          </span>
                        )}
                      </div>
                      <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5">
                        {activeLease && activeSeatTag
                          ? `当前在线节点 ${activeSeatTag}，支持零重启热切高额度节点，退出自动还原个人号。`
                          : purchasedSeats > 0
                            ? `已开通 ${purchasedSeats}x 云端坐席（Gemini + Claude 双轨独立额度），支持一键启动桌面端或终端坐席 TUI。`
                            : "5x 起购 · Gemini + Claude 双轨独立额度，自动切高额度节点，退出自动还原个人账号。"}
                      </p>
                    </div>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  {hasSeatAccess && onLaunchCloudSeat && (
                    <>
                      <button
                        type="button"
                        data-testid="agy-cloud-seats-launch-hub"
                        disabled={busyCloudSeatKey !== null || !seatReady}
                        onClick={() => onLaunchCloudSeat("hub")}
                        className="tako-btn-press h-[30px] px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
                      >
                        <Laptop className="h-3.5 w-3.5 shrink-0" />
                        <span>{busyCloudSeatKey === "hub:auto" ? "启动中..." : "启动桌面坐席"}</span>
                      </button>
                      <button
                        type="button"
                        data-testid="agy-cloud-seats-launch-tui"
                        disabled={busyCloudSeatKey !== null}
                        onClick={() => onLaunchCloudSeat("tui")}
                        className="tako-btn-press h-[30px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
                      >
                        <Terminal className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
                        <span>终端坐席 TUI</span>
                      </button>
                    </>
                  )}
                  {onOpenCloudSeats && (
                    <button
                      type="button"
                      data-testid="agy-open-cloud-seats-panel"
                      onClick={onOpenCloudSeats}
                      className={
                        hasSeatAccess
                          ? "tako-btn-press h-[30px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer whitespace-nowrap"
                          : "tako-btn-press h-[30px] px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer whitespace-nowrap"
                      }
                    >
                      <span>{hasSeatAccess ? "打开云端坐席面板 →" : "前往开通 →"}</span>
                    </button>
                  )}
                </div>
              </div>
            );
          })()}

          {/* Collapsible Low-Frequency Overrides */}
          {app.id === "antigravity" && (
            <div className="py-2.5">
              <button
                type="button"
                data-testid="agy-dedicated-key-toggle"
                onClick={() => setAgyKeyOpen((prev) => !prev)}
                className="w-full flex items-center justify-between text-[12px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
              >
                <span>
                  高级：专用反重力 Key（可选）
                  {(dashboard.state.agyApiKey ?? "").trim() ? " · 已配置" : ""}
                </span>
                <ChevronDown
                  className={`h-3.5 w-3.5 transition-transform ${
                    agyKeyOpen ? "rotate-180" : ""
                  }`}
                />
              </button>
              {agyKeyOpen && (
                <div className="mt-2 flex flex-col gap-1.5">
                  <p className="text-[11px] text-[var(--text-muted)]">
                    留空默认复用主账号密钥；仅在需单独隔离 Antigravity 计费时填写。
                  </p>
                  <div className="flex items-center gap-2">
                    <input
                      type="password"
                      value={agyKeyDraft}
                      onChange={(e) => setAgyKeyDraft(e.target.value)}
                      placeholder="留空则默认复用主账号 Key"
                      className="flex-1 h-[32px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12px] font-mono text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
                    />
                    <button
                      type="button"
                      disabled={!agyKeyDirty || savingInlineSetting}
                      onClick={() =>
                        void onSaveInlineSettings(
                          { agyApiKey: agyKeyDraft.trim() },
                          "Antigravity 专用 Key 已保存",
                        )
                      }
                      className="h-[32px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] cursor-pointer disabled:opacity-45 shrink-0"
                    >
                      保存
                    </button>
                  </div>
                </div>
              )}
            </div>
          )}

          {app.id === "claude" && (
            <div className="py-2.5">
              <button
                type="button"
                data-testid="claude-subtitle-toggle"
                onClick={() => setClaudeAdvancedOpen((prev) => !prev)}
                className="w-full flex items-center justify-between text-[12px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
              >
                <span>高级：Claude 网关副标题</span>
                <ChevronDown
                  className={`h-3.5 w-3.5 transition-transform ${
                    claudeAdvancedOpen ? "rotate-180" : ""
                  }`}
                />
              </button>
              {claudeAdvancedOpen && (
                <div className="mt-2 flex items-center gap-2">
                  <input
                    type="text"
                    maxLength={80}
                    value={claudeSubtitleDraft}
                    onChange={(e) => setClaudeSubtitleDraft(e.target.value)}
                    placeholder="Tako AI Gateway"
                    className="flex-1 h-[32px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12px] text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
                  />
                  <button
                    type="button"
                    disabled={!claudeSubtitleDirty || savingInlineSetting}
                    onClick={() =>
                      void onSaveInlineSettings(
                        {
                          gatewayDisplaySubtitle:
                            claudeSubtitleDraft.trim() || "Tako AI Gateway",
                        },
                        "Claude 网关副标题已保存",
                      )
                    }
                    className="h-[32px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] cursor-pointer disabled:opacity-45 shrink-0"
                  >
                    保存
                  </button>
                </div>
              )}
            </div>
          )}
        </div>
      </section>

      {/* Optional Client Harness Enhancements Card (grouped cleanly) */}
      {hasHarnessCard && (
        <section
          data-testid="client-harness-card"
          className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] overflow-hidden"
        >
          <div className="tako-panel-head border-b border-[var(--border)] flex items-center justify-between gap-2">
            <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
              客户端增强（可选）
            </h2>
          </div>

          <div className="divide-y divide-[var(--border)] tako-panel-body">
            {/* Simplified Chinese UI Patch (Claude & Antigravity) */}
            {(app.id === "claude" || app.id === "antigravity") && (
              <div className="tako-setting-row flex flex-col gap-2.5">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="flex items-center gap-2.5 min-w-0 flex-1">
                    <div className="h-[30px] w-[30px] rounded-[8px] bg-[var(--accent-soft)] border border-[var(--accent-border)] text-[var(--accent)] font-bold text-[13px] inline-flex items-center justify-center shrink-0">
                      中
                    </div>
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2 flex-wrap">
                        <span className="text-[13px] font-medium text-[var(--text-primary)]">
                          {patchInfo.title}
                        </span>
                        <StatusPill tone={patchInfo.pillTone}>{patchInfo.pillText}</StatusPill>
                      </div>
                      <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5 leading-snug">
                        {patchInfo.desc}
                      </p>
                    </div>
                  </div>

                  {/* Explicit literal data-testid attributes for static verifier compatibility */}
                  {app.id === "claude" ? (
                    <div className="flex items-center gap-2.5 shrink-0">
                      <button
                        type="button"
                        data-testid="claude-ui-patch-btn"
                        disabled={isBusy || !app.install.installed}
                        onClick={() => onPatchAppUi(app)}
                        className={`h-8 px-3 rounded-[8px] text-[12px] font-semibold transition cursor-pointer disabled:opacity-50 ${
                          app.uiPatch.status === "patched"
                            ? "border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)]"
                            : "bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white"
                        }`}
                      >
                        {isBusy
                          ? uiPatchProgress
                            ? `处理中 ${Math.round(uiPatchProgress.percent)}%`
                            : "处理中..."
                          : patchInfo.actionLabel}
                      </button>
                      {patchInfo.canRestore && (
                        <button
                          type="button"
                          data-testid="claude-ui-restore-btn"
                          disabled={isBusy}
                          onClick={() => onRestoreAppUi(app)}
                          className="text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:underline cursor-pointer disabled:opacity-50"
                        >
                          还原原版
                        </button>
                      )}
                    </div>
                  ) : (
                    <div className="flex items-center gap-2.5 shrink-0">
                      <button
                        type="button"
                        data-testid="agy-ui-patch-btn"
                        disabled={isBusy || !app.install.installed}
                        onClick={() => onPatchAppUi(app)}
                        className={`h-8 px-3 rounded-[8px] text-[12px] font-semibold transition cursor-pointer disabled:opacity-50 ${
                          app.uiPatch.status === "patched"
                            ? "border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)]"
                            : "bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white"
                        }`}
                      >
                        {isBusy
                          ? uiPatchProgress
                            ? `处理中 ${Math.round(uiPatchProgress.percent)}%`
                            : "处理中..."
                          : patchInfo.actionLabel}
                      </button>
                      {patchInfo.canRestore && (
                        <button
                          type="button"
                          data-testid="agy-ui-restore-btn"
                          disabled={isBusy}
                          onClick={() => onRestoreAppUi(app)}
                          className="text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:underline cursor-pointer disabled:opacity-50"
                        >
                          还原原版
                        </button>
                      )}
                    </div>
                  )}
                </div>

                {uiPatchProgress && (
                  <div className="pt-2 border-t border-[var(--border)] flex flex-col gap-1.5">
                    <div className="flex items-center justify-between gap-2 text-[11.5px]">
                      <span className="inline-flex items-center gap-1.5 text-[var(--text-primary)] font-medium truncate">
                        {uiPatchProgress.stage === "done" ? (
                          <CheckCircle2 className="h-3.5 w-3.5 text-[var(--success)] shrink-0" />
                        ) : (
                          <Loader2 className="h-3.5 w-3.5 text-[var(--accent)] animate-spin shrink-0" />
                        )}
                        <span className="truncate">{uiPatchProgress.message}</span>
                      </span>
                      <span
                        className="tabular-nums font-semibold shrink-0"
                        style={{
                          color:
                            uiPatchProgress.stage === "done"
                              ? "var(--success)"
                              : uiPatchProgress.stage === "error"
                                ? "var(--danger)"
                                : "var(--accent)",
                        }}
                      >
                        {Math.round(uiPatchProgress.percent)}%
                      </span>
                    </div>
                    <div className="h-1.5 w-full rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                      <div
                        className="h-full rounded-full transition-all duration-300 ease-out"
                        style={{
                          width: `${Math.max(4, Math.min(100, uiPatchProgress.percent))}%`,
                          backgroundColor:
                            uiPatchProgress.stage === "done"
                              ? "var(--success)"
                              : uiPatchProgress.stage === "error"
                                ? "var(--danger)"
                                : "var(--accent)",
                        }}
                      />
                    </div>
                  </div>
                )}
              </div>
            )}

            {/* Antigravity-only: One-Go Autonomy & Stop Guard Hook */}
            {app.id === "antigravity" && (
              <div className="tako-setting-row flex items-center justify-between gap-4">
                <div className="min-w-0 flex-1">
                  <div className="text-[13px] font-medium text-[var(--text-primary)]">
                    连续执行与防停顿守护（One-Go / Stop Guard）
                  </div>
                  <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5 leading-snug">
                    注入关键节点进展反馈与 Stop Hook 守护，自动拦截提前停顿，不覆盖自有规则。
                  </p>
                </div>
                <ToggleSwitch
                  checked={dashboard.state.agyFeedbackPreset ?? true}
                  disabled={savingInlineSetting}
                  ariaLabel="连续执行与防停顿守护"
                  testId="agy-feedback-preset-toggle"
                  onChange={(next) =>
                    void onSaveInlineSettings(
                      { agyFeedbackPreset: next },
                      next ? "已开启 One-Go 进展反馈与防停顿守护" : "已关闭 One-Go 进展反馈与防停顿守护",
                    )
                  }
                />
              </div>
            )}

            {/* Claude-only: Workspace Mode + Default Permission Mode */}
            {app.id === "claude" && (() => {
              const workspaceMode = dashboard.state.claudeWorkspaceMode ?? "agent_only";
              const permissionMode = dashboard.state.claudePermissionMode ?? "bypassPermissions";
              const permissionModeLabels: Record<string, string> = {
                bypassPermissions: "跳过全部确认（默认）",
                acceptEdits: "自动放行编辑",
                default: "逐项确认（官方默认）",
                plan: "计划模式（先审后做）",
                follow_local: "跟随本地配置",
              };
              return (
                <>
                  <div className="tako-setting-row flex flex-wrap items-center justify-between gap-4">
                    <div className="min-w-0 flex-1">
                      <div className="text-[13px] font-medium text-[var(--text-primary)]">
                        工作区模式
                      </div>
                      <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5 leading-snug">
                        {workspaceMode === "agent_only"
                          ? "默认直达纯 Agent（Code）模式，可直接读写本机目录。"
                          : "同时展示 Chat / Cowork / Code 标签页（Chat 受官方限制不读本机目录）。"}
                      </p>
                    </div>
                    <SegmentedControl
                      options={[
                        { id: "agent_only", label: "纯 Agent（推荐）" },
                        { id: "full", label: "完整模式" },
                      ]}
                      value={workspaceMode}
                      disabled={savingInlineSetting}
                      onChange={(next) => {
                        const label = next === "agent_only" ? "纯 Agent 模式" : "完整模式";
                        const suffix =
                          app.mode === "tako" && app.running
                            ? "（重启 Claude Desktop 后生效）"
                            : "（下次打开 Claude Desktop 生效）";
                        void onSaveInlineSettings(
                          { claudeWorkspaceMode: next },
                          `Claude Desktop 已设为${label}${suffix}`,
                        );
                      }}
                    />
                  </div>

                  <div className="tako-setting-row flex flex-wrap items-center justify-between gap-4">
                    <div className="min-w-0 flex-1">
                      <div className="text-[13px] font-medium text-[var(--text-primary)]">
                        默认权限模式
                      </div>
                      <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5 leading-snug">
                        {permissionMode === "follow_local"
                          ? "跟随本地配置：保留本地 settings.json 原有 defaultMode，不作覆盖。"
                          : permissionMode === "bypassPermissions"
                            ? "跳过全部确认：命令执行与文件修改不再逐项询问，请仅在你信任的工作目录中使用。"
                            : "Code 会话与命令行启动时的默认权限模式，重启或下次打开后生效。"}
                      </p>
                    </div>
                    <select
                      aria-label="Claude 默认权限模式"
                      data-testid="claude-permission-mode-select"
                      value={permissionMode}
                      disabled={savingInlineSetting}
                      onChange={(e) => {
                        const nextVal = e.target.value;
                        const label = permissionModeLabels[nextVal] ?? nextVal;
                        const suffix =
                          app.mode === "tako" && app.running
                            ? "（重启 Claude Desktop 后生效）"
                            : "（下次打开 Claude Desktop 生效）";
                        void onSaveInlineSettings(
                          { claudePermissionMode: nextVal as ClaudePermissionMode },
                          `Claude 默认权限模式已设为${label}${suffix}`,
                        );
                      }}
                      className="h-[34px] max-w-[230px] px-2.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)] cursor-pointer disabled:opacity-50 shrink-0"
                    >
                      <option value="bypassPermissions">跳过全部确认（默认）</option>
                      <option value="acceptEdits">自动放行编辑</option>
                      <option value="default">逐项确认（官方默认）</option>
                      <option value="plan">计划模式（先审后做）</option>
                      <option value="follow_local">跟随本地配置</option>
                    </select>
                  </div>
                </>
              );
            })()}

            {/* Codex-only: Chinese Reply Rule + Default Pure Codex View */}
            {isCodex && (
              <>
                <div className="tako-setting-row flex items-center justify-between gap-4">
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2 flex-wrap">
                      <span className="text-[13px] font-medium text-[var(--text-primary)]">
                        简体中文回复规则
                      </span>
                      <StatusPill tone={app.chineseConfigured ? "ok" : "neutral"}>
                        {app.chineseConfigured ? "已配置" : "未配置"}
                      </StatusPill>
                    </div>
                    <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5 leading-snug">
                      通过配置文件写入简体中文回复偏好，不修改 Codex 应用本体。
                    </p>
                  </div>
                  <ToggleSwitch
                    checked={dashboard.state.preferChineseUi ?? app.chineseConfigured}
                    disabled={savingInlineSetting}
                    ariaLabel="简体中文回复规则"
                    testId="codex-chinese-ui-toggle"
                    onChange={(next) =>
                      void onSaveInlineSettings(
                        { preferChineseUi: next },
                        next ? "已开启简体中文回复偏好" : "已关闭简体中文回复偏好",
                      )
                    }
                  />
                </div>

                <div className="tako-setting-row flex items-center justify-between gap-4">
                  <div className="min-w-0 flex-1">
                    <div className="text-[13px] font-medium text-[var(--text-primary)]">
                      默认打开纯 Codex 视图
                    </div>
                    <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5 leading-snug">
                      启动桌面端时默认进入 Codex 首页（保留左上角切换入口）。
                    </p>
                  </div>
                  <ToggleSwitch
                    checked={Boolean(dashboard.state.codexDefaultPureView)}
                    disabled={savingInlineSetting}
                    ariaLabel="默认打开纯 Codex 视图"
                    testId="codex-default-pure-view-toggle"
                    onChange={(next) => {
                      const msg = next
                        ? app.running
                          ? "已开启默认打开纯 Codex 视图（重启桌面端后生效）"
                          : "已开启默认打开纯 Codex 视图（下次启动生效）"
                        : app.running
                          ? "已恢复桌面端默认启动视图（重启桌面端后生效）"
                          : "已恢复桌面端默认启动视图";
                      void onSaveInlineSettings({ codexDefaultPureView: next }, msg);
                    }}
                  />
                </div>
              </>
            )}
          </div>
        </section>
      )}

      {/* Max Context Length Card (non-DSH clients) */}
      {!isDsh && (
        <MaxContextLengthCard
          savedMaxContextWindow={dashboard.state.maxContextWindow}
          seriesOverrides={dashboard.state.seriesOverrides}
          modelOverrides={dashboard.state.modelOverrides}
          disabled={savingInlineSetting}
          onSavePatch={async (patch, note) => {
            await onSaveInlineSettings(patch, note ?? "已更新最大上下文长度");
            return {
              failures: {},
              codexUpdated: app.id === "codex" && app.mode !== "official",
            };
          }}
        />
      )}

      {/* Install & Maintenance Card */}
      <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] overflow-hidden">
        <div className="tako-panel-head border-b border-[var(--border)]">
          <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
            安装与维护
          </h2>
        </div>

        <div className="divide-y divide-[var(--border)] tako-panel-body">
          {/* Install / Update + Inline Close Running App */}
          <div className="tako-setting-row flex flex-col gap-2.5">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[13px] font-medium text-[var(--text-primary)]">
                  {app.install.installed ? "安装位置与更新" : "安装客户端"}
                </div>
                <div className="text-[11.5px] text-[var(--text-muted)] mt-0.5 truncate selectable font-mono">
                  {unsupportedPlatform && !app.install.installed
                    ? unsupportedReason
                    : app.install.installPath ?? "尚未检测到安装路径"}
                </div>
              </div>

              <div className="flex items-center gap-2 shrink-0">
                {app.running && (
                  <button
                    type="button"
                    data-testid="client-close-app-btn"
                    disabled={isBusy}
                    onClick={() => onCloseApp(app.id)}
                    className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--danger-soft)] text-[12px] font-medium text-[var(--danger)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50"
                  >
                    <Power className="h-3.5 w-3.5" />
                    <span>关闭应用</span>
                  </button>
                )}
                {progress ? (
                  <button
                    type="button"
                    disabled={cancelling}
                    onClick={() => onCancelInstall(app.id)}
                    className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--danger)] cursor-pointer disabled:opacity-50"
                  >
                    {cancelling ? "取消中..." : "取消下载"}
                  </button>
                ) : unsupportedPlatform ? (
                  <span
                    title={unsupportedReason}
                    className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-muted)] inline-flex items-center cursor-not-allowed select-none"
                  >
                    当前架构暂不支持
                  </span>
                ) : (
                  <button
                    type="button"
                    disabled={isBusy}
                    onClick={() => onInstallOrUpgrade(app.id)}
                    className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
                  >
                    <Download className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                    <span>
                      {!app.install.installed
                        ? "下载安装"
                        : update?.hasUpdate && update.remoteVersion
                          ? `更新至 ${formatVersion(update.remoteVersion)}${artifactSize ? ` (${artifactSize})` : ""}`
                          : "重新安装"}
                    </span>
                  </button>
                )}
              </div>
            </div>

            {progress && (
              <div className="flex flex-col gap-1.5">
                <div className="flex items-center justify-between text-[11px] text-[var(--text-secondary)] tabular-nums">
                  <span className="truncate">
                    {installStageLabel(progress.stage)} · {progress.message}
                  </span>
                  <span className="font-semibold text-[var(--accent)] shrink-0 ml-2">
                    {Math.round(progress.percent)}%
                  </span>
                </div>
                <div className="h-1.5 w-full rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                  <div
                    className="h-full rounded-full bg-[var(--accent)] transition-all duration-150"
                    style={{ width: `${Math.max(3, Math.min(100, progress.percent))}%` }}
                  />
                </div>
              </div>
            )}
          </div>

          {/* Diagnostics (collapsed by default; raw technical notes nested in disclosure) */}
          <div className="tako-setting-row flex flex-col gap-2.5">
            <div className="flex items-center justify-between gap-3">
              <button
                type="button"
                data-testid="client-diag-toggle"
                aria-expanded={diagOpen}
                onClick={() => setDiagOpen((prev) => !prev)}
                className="flex items-center gap-2 text-left cursor-pointer min-w-0"
              >
                <span className="text-[13px] font-medium text-[var(--text-primary)]">
                  配置诊断
                </span>
                <StatusPill tone={app.diagnostic.ok ? "ok" : "warn"}>
                  {app.diagnostic.ok ? "配置正常" : `${issueCount} 项需检查`}
                </StatusPill>
                <ChevronDown
                  className={`h-3.5 w-3.5 shrink-0 text-[var(--text-muted)] transition-transform ${
                    diagOpen ? "rotate-180" : ""
                  }`}
                />
              </button>

              <button
                type="button"
                data-testid="client-rediagnose-btn"
                onClick={() => onRediagnose(app.id)}
                className="h-7 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer shrink-0"
              >
                <RefreshCw className="h-3 w-3" />
                <span>重新检测</span>
              </button>
            </div>

            {diagOpen && (
              <div
                data-testid="client-diag-panel"
                className="rounded-[10px] bg-[var(--bg-subtle)]/75 border border-[var(--border)] px-3.5 py-2.5 text-[11.5px] flex flex-col gap-2 selectable"
              >
                {isCodex && (
                  <button
                    type="button"
                    onClick={() => setOfficialOpen(true)}
                    className="self-start h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] text-[12px] font-medium text-[var(--text-primary)] cursor-pointer"
                  >
                    切回官方（无损回退）…
                  </button>
                )}

                {app.diagnostic.issues.length > 0 ? (
                  <ul className="space-y-1 text-[var(--warning)]">
                    {app.diagnostic.issues.map((issue, idx) => (
                      <li key={`issue-${idx}`}>• {sanitizeDiagnosticNote(issue)}</li>
                    ))}
                  </ul>
                ) : (
                  <div className="text-[var(--text-secondary)]">
                    连接配置与本地环境校验正常。
                  </div>
                )}

                {sanitizedNotes.length > 0 && (
                  <details
                    data-testid="client-diag-raw-notes"
                    className="group pt-1 border-t border-[var(--border)]"
                  >
                    <summary className="cursor-pointer select-none text-[11px] font-medium text-[var(--text-muted)] hover:text-[var(--text-primary)]">
                      底层检测明细（{sanitizedNotes.length} 项）
                    </summary>
                    <ul className="mt-1.5 space-y-1 text-[var(--text-secondary)]">
                      {sanitizedNotes.map((note, idx) => (
                        <li key={`note-${idx}`}>• {note}</li>
                      ))}
                    </ul>
                  </details>
                )}
              </div>
            )}
          </div>
        </div>
      </section>

      {isCodex && recoverOpen && (
        <ClientRestartConfirm
          title="找回官方 ChatGPT 账号"
          body="将备份的官方登录写回 Codex 并切换至融合模式，现有文件会先自动备份。"
          steps={[
            "先退出正在运行的 Codex。",
            "恢复 ~/.codex/auth.json 官方登录凭据。",
            "切至融合模式：官方历史与 Tako 模型同时可用。",
          ]}
          confirmLabel={app.running ? "退出 Codex 并找回" : "找回并进入融合"}
          busy={isBusy}
          onCancel={() => setRecoverOpen(false)}
          onConfirm={() => {
            setRecoverOpen(false);
            onRecoverCodexAuth?.();
          }}
        />
      )}
      {isCodex && officialOpen && (
        <ClientRestartConfirm
          title="切回官方 Codex？"
          body="恢复为纯 ChatGPT 官方账号模式，列表中不再展示 [Tako] 模型；随时可切回融合或 Tako 全托管。"
          steps={["需先退出 Codex。", "随时可再切回融合或 Tako 全托管。"]}
          confirmLabel={app.running ? "退出 Codex 并切回官方" : "切回官方"}
          busy={isBusy}
          onCancel={() => setOfficialOpen(false)}
          onConfirm={() => {
            setOfficialOpen(false);
            onSetMode(app, "official");
          }}
        />
      )}
    </div>
  );
}

function CodexModeSelector({
  mode,
  busy,
  loading,
  official,
  onSelect,
}: {
  mode: AppMode;
  busy: boolean;
  loading: boolean;
  official: boolean;
  onSelect: (mode: AppMode) => void;
}) {
  const options: {
    id: AppMode;
    title: string;
    shortTag?: string;
    tooltip?: string;
    recommended?: boolean;
  }[] = [
    {
      id: "official",
      title: "官方",
    },
    {
      id: "fusion",
      title: "融合",
      tooltip:
        "保留 OpenAI 官方登录与原生模型，将 [Tako] 模型挂到同一选择器：选官方模型扣官方额度，选 [Tako] 模型扣 Tako 余额。",
      recommended: official,
    },
    {
      id: "tako",
      title: "Tako 全托管",
      tooltip:
        "无需官方账号，所有模型与本机 Work 均走 Tako 通道；原官方登录自动备份，切回融合无损还原。",
      recommended: !official,
    },
  ];

  const activeSummary =
    mode === "fusion"
      ? "保留官方登录，官方模型与 [Tako] 模型同屏分流（本机 Work 需用 Tako 时可切全托管）。"
      : mode === "tako"
        ? "免官方登录，全部模型与本机 Work 走 Tako；原官方登录已自动备份，切回无损还原。"
        : "仅使用 ChatGPT 官方账号与额度，列表中不注入 [Tako] 模型。";

  return (
    <div className="tako-setting-row flex flex-col gap-2.5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2 flex-wrap">
            <span className="text-[13px] font-medium text-[var(--text-primary)]">
              连接模式
            </span>
            <span
              data-testid="codex-auth-probe-status"
              className="text-[11px] text-[var(--text-muted)]"
            >
              {loading
                ? "正在检查登录…"
                : official
                  ? "· 已检测到官方登录"
                  : "· 未检测到官方登录"}
            </span>
          </div>
        </div>

        <div
          role="radiogroup"
          aria-label="Codex 连接模式"
          className="inline-flex items-center p-[3px] rounded-[9px] bg-[var(--bg-pill)] border border-[var(--border)] gap-[2px] flex-wrap max-w-full"
        >
          {options.map((opt) => {
            const active = mode === opt.id;
            return (
              <button
                key={opt.id}
                type="button"
                role="radio"
                aria-checked={active}
                data-testid={`codex-mode-${opt.id}`}
                disabled={busy || loading}
                onClick={() => onSelect(opt.id)}
                className={`h-[30px] px-2.5 rounded-[7px] text-[12px] inline-flex items-center gap-1.5 transition cursor-pointer disabled:cursor-not-allowed ${
                  loading ? "opacity-45" : "disabled:opacity-60"
                } ${
                  active
                    ? "bg-[var(--bg-card)] text-[var(--text-primary)] font-semibold [box-shadow:var(--shadow-segment)]"
                    : "bg-transparent text-[var(--text-secondary)] hover:text-[var(--text-primary)] font-medium"
                }`}
              >
                <span>{opt.title}</span>
                {opt.recommended && (
                  <span className="text-[10px] font-semibold px-1 py-0.2 rounded bg-[var(--accent-soft)] text-[var(--accent)]">
                    推荐
                  </span>
                )}
                {opt.tooltip && (
                  <span
                    onClick={(event) => event.stopPropagation()}
                    data-testid={`codex-mode-tooltip-${opt.id}`}
                  >
                    <InfoTooltip
                      text={opt.tooltip}
                      align="right"
                    />
                  </span>
                )}
              </button>
            );
          })}
        </div>
      </div>

      <p className="text-[11.5px] text-[var(--text-muted)] leading-snug">
        {activeSummary}
      </p>
    </div>
  );
}

function CodexNotice({
  testId,
  tone,
  title,
  body,
  actions,
}: {
  testId?: string;
  tone: "info" | "warn" | "danger";
  title: string;
  body: string;
  actions?: React.ReactNode;
}) {
  const toneClass =
    tone === "danger"
      ? "border-[var(--danger)]/30 bg-[var(--danger-soft)]"
      : tone === "warn"
        ? "border-[var(--warning-border)] bg-[var(--warning-soft)]"
        : "border-[var(--accent-border)] bg-[var(--accent-soft)]";
  const Icon = tone === "info" ? Info : AlertTriangle;
  const iconClass =
    tone === "danger"
      ? "text-[var(--danger)]"
      : tone === "warn"
        ? "text-[var(--warning)]"
        : "text-[var(--accent)]";
  return (
    <div
      data-testid={testId}
      className={`rounded-[12px] border px-3.5 py-2.5 flex flex-wrap items-center gap-3 ${toneClass}`}
    >
      <Icon className={`h-4 w-4 shrink-0 ${iconClass}`} />
      <div className="min-w-0 flex-1">
        <div className="text-[12.5px] font-semibold text-[var(--text-primary)]">{title}</div>
        <p className="text-[11.5px] text-[var(--text-secondary)] mt-0.5 leading-snug">{body}</p>
      </div>
      {actions && <div className="flex items-center gap-1.5 shrink-0">{actions}</div>}
    </div>
  );
}

export function ClientRestartConfirm({
  title,
  body,
  steps,
  confirmLabel,
  busy,
  onCancel,
  onConfirm,
}: {
  title: string;
  body: string;
  steps: string[];
  confirmLabel: string;
  busy: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  return (
    <div className="fixed inset-0 z-50 modal-backdrop flex items-center justify-center p-4" onClick={onCancel}>
      <div
        className="w-full max-w-[440px] rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] p-5"
        onClick={(event) => event.stopPropagation()}
      >
        <h3 className="text-[16px] font-semibold text-[var(--text-primary)]">{title}</h3>
        <p className="text-[12.5px] text-[var(--text-secondary)] mt-2 leading-relaxed">{body}</p>
        <ol className="mt-3 space-y-1.5 text-[12.5px] text-[var(--text-secondary)] list-decimal pl-4">
          {steps.map((step) => (
            <li key={step}>{step}</li>
          ))}
        </ol>
        <div className="mt-4 flex justify-end gap-2">
          <button
            type="button"
            onClick={onCancel}
            className="h-8 px-3 rounded-[8px] text-[12.5px] font-medium text-[var(--text-secondary)] cursor-pointer"
          >
            取消
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={onConfirm}
            className="h-8 px-3 rounded-[8px] bg-[var(--text-primary)] text-[var(--bg-card)] text-[12.5px] font-semibold cursor-pointer disabled:opacity-50"
          >
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
