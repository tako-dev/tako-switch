import { useCallback, useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  Building2,
  ChevronDown,
  ExternalLink,
  FolderOpen,
  Info,
  Loader2,
  Plus,
  RefreshCw,
  Square,
  Trash2,
} from "lucide-react";
import { api } from "../lib/api";
import {
  MESH_CLIENT_LABELS,
  buildRemoteAuthorizeUrl,
  cancelRemoteTask,
  extractProjectFolderName,
  formatRelativeTime,
  getRemoteState,
  isTaskActive,
  pickAndAddSyncDir,
  removeSyncDir,
  setRemotePrefs,
  triggerLocalSync,
  type DeviceTaskStatus,
  type MeshSessionBrief,
  type MeshSessionStatus,
  type RemoteDeviceState,
} from "../lib/remoteApi";
import { StatusPill, ToggleSwitch } from "./UiPrimitives";

export interface RemoteSyncPanelProps {
  uiMode?: "simple" | "developer";
  refreshNonce?: number;
  onAccessRevoked?: () => void;
}

function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function sessionStatusMeta(status: MeshSessionStatus): {
  label: string;
  tone: "ok" | "warn" | "accent" | "neutral";
  dotColor: string;
} {
  switch (status) {
    case "running":
      return {
        label: "运行中",
        tone: "ok",
        dotColor: "var(--success)",
      };
    case "waiting_approval":
      return {
        label: "待确认",
        tone: "warn",
        dotColor: "var(--warning)",
      };
    case "idle_online":
      return {
        label: "在线待命",
        tone: "accent",
        dotColor: "var(--accent)",
      };
    default:
      return {
        label: "可恢复",
        tone: "neutral",
        dotColor: "var(--text-muted)",
      };
  }
}

function taskStatusMeta(status: DeviceTaskStatus): {
  label: string;
  tone: "ok" | "warn" | "accent" | "neutral";
  dotColor: string;
} {
  switch (status) {
    case "awaiting_approval":
      return { label: "待确认", tone: "warn", dotColor: "var(--warning)" };
    case "running":
      return { label: "运行中", tone: "ok", dotColor: "var(--success)" };
    case "queued":
      return { label: "排队中", tone: "accent", dotColor: "var(--accent)" };
    case "done":
      return { label: "已完成", tone: "ok", dotColor: "var(--success)" };
    case "rejected":
      return { label: "已拒绝", tone: "neutral", dotColor: "var(--text-muted)" };
    case "cancelled":
      return { label: "已终止", tone: "neutral", dotColor: "var(--text-muted)" };
    case "failed":
      return { label: "失败", tone: "warn", dotColor: "var(--danger)" };
  }
}

function deviceConnectionMeta(state: RemoteDeviceState): {
  label: string;
  tone: "ok" | "warn" | "accent" | "neutral" | "system";
} {
  if (state.bindStatus === "enterprise_not_supported") {
    return { label: "企业模式不支持", tone: "system" };
  }
  if (state.bindStatus === "revoked") {
    return { label: "已吊销", tone: "warn" };
  }
  if (state.bindStatus === "pending_approval") {
    return { label: "待网页/手机授权", tone: "warn" };
  }
  if (!state.remoteEnabled) {
    return { label: "已关闭", tone: "neutral" };
  }
  if (state.online) {
    return { label: "在线直连", tone: "ok" };
  }
  return { label: "待连接", tone: "neutral" };
}

export function RemoteSyncPanel({
  uiMode = "simple",
  refreshNonce,
  onAccessRevoked,
}: RemoteSyncPanelProps) {
  const [state, setState] = useState<RemoteDeviceState | null>(null);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [savingPrefs, setSavingPrefs] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [managingDir, setManagingDir] = useState(false);
  const [cancellingTaskId, setCancellingTaskId] = useState<string | null>(null);
  const [showResumableSessions, setShowResumableSessions] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const mountedRef = useRef(true);
  const seqRef = useRef(0);
  const writeActiveRef = useRef(false);

  const isDev = uiMode === "developer";

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const loadState = useCallback(
    async (mode: "initial" | "manual" | "poll" = "poll") => {
      // 写操作进行中跳过自动轮询，防止旧快照覆盖刚提交的状态
      if (mode === "poll" && writeActiveRef.current) return;
      const seq = ++seqRef.current;
      if (mode === "initial" && mountedRef.current) setLoading(true);
      if (mode === "manual" && mountedRef.current) setRefreshing(true);
      try {
        const next = await getRemoteState();
        if (!mountedRef.current || seq !== seqRef.current) return;
        if (!next.hubAllowed) {
          onAccessRevoked?.();
          return;
        }
        setState(next);
        setError(null);
      } catch (err) {
        if (!mountedRef.current || seq !== seqRef.current) return;
        setError(errorMessage(err));
      } finally {
        if (!mountedRef.current) return;
        if (mode === "initial") setLoading(false);
        if (mode === "manual") setRefreshing(false);
      }
    },
    [onAccessRevoked],
  );

  useEffect(() => {
    void loadState("initial");
    const timer = window.setInterval(() => {
      void loadState("poll");
    }, 10_000);
    return () => window.clearInterval(timer);
  }, [loadState]);

  useEffect(() => {
    if (refreshNonce === undefined) return;
    void loadState("manual");
  }, [refreshNonce, loadState]);

  const runWrite = useCallback(
    async (
      action: () => Promise<RemoteDeviceState>,
      setBusy: (busy: boolean) => void,
    ) => {
      const seq = ++seqRef.current;
      writeActiveRef.current = true;
      setBusy(true);
      setError(null);
      try {
        const next = await action();
        if (!mountedRef.current || seq !== seqRef.current) return;
        if (!next.hubAllowed) {
          onAccessRevoked?.();
          return;
        }
        setState(next);
      } catch (err) {
        if (!mountedRef.current || seq !== seqRef.current) return;
        setError(errorMessage(err));
      } finally {
        if (seq === seqRef.current) {
          writeActiveRef.current = false;
        }
        if (mountedRef.current) {
          setBusy(false);
        }
      }
    },
    [onAccessRevoked],
  );

  const handlePrefsChange = async (
    remoteEnabled: boolean,
    requireConfirm: boolean,
  ) => {
    if (savingPrefs || !state) return;
    await runWrite(
      () => setRemotePrefs(remoteEnabled, requireConfirm),
      setSavingPrefs,
    );
  };

  const handleAddDir = async () => {
    if (managingDir || !state) return;
    await runWrite(() => pickAndAddSyncDir(), setManagingDir);
  };

  const handleRemoveDir = async (path: string) => {
    if (managingDir || !state) return;
    await runWrite(() => removeSyncDir(path), setManagingDir);
  };

  const handleSync = async () => {
    if (syncing || !state || state.syncDirs.length === 0) return;
    await runWrite(() => triggerLocalSync(), setSyncing);
  };

  const handleCancelTask = async (taskId: string) => {
    if (cancellingTaskId) return;
    const seq = ++seqRef.current;
    writeActiveRef.current = true;
    setCancellingTaskId(taskId);
    setError(null);
    try {
      const next = await cancelRemoteTask(taskId);
      if (!mountedRef.current || seq !== seqRef.current) return;
      if (!next.hubAllowed) {
        onAccessRevoked?.();
        return;
      }
      setState(next);
    } catch (err) {
      if (!mountedRef.current || seq !== seqRef.current) return;
      setError(errorMessage(err));
    } finally {
      if (seq === seqRef.current) {
        writeActiveRef.current = false;
      }
      if (mountedRef.current) {
        setCancellingTaskId(null);
      }
    }
  };

  if (loading && !state) {
    return (
      <div
        data-testid="remote-sync-panel"
        className="mx-auto flex w-full max-w-[680px] flex-col gap-3.5 px-4 py-4"
      >
        <div className="rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] p-6 text-center text-[13px] text-[var(--text-secondary)]">
          正在读取手机协同状态...
        </div>
      </div>
    );
  }

  const sessions = state?.meshSessions ?? [];
  const onlineSessions = sessions.filter(
    (s) =>
      s.status === "running" ||
      s.status === "waiting_approval" ||
      s.status === "idle_online",
  );
  const resumableSessions = sessions.filter(
    (s) =>
      s.status !== "running" &&
      s.status !== "waiting_approval" &&
      s.status !== "idle_online",
  );
  const tasks = state?.activeTasks ?? [];
  const activeTaskCount = tasks.filter((t) => isTaskActive(t.status)).length;
  const syncDirs = state?.syncDirs ?? [];
  const syncSources = state?.syncSources ?? [];
  const isBusySync = syncing || Boolean(state?.syncing);
  const enterpriseBlocked = state?.bindStatus === "enterprise_not_supported";
  const revoked = state?.bindStatus === "revoked";
  const connMeta = state ? deviceConnectionMeta(state) : null;
  const syncGridColsClass =
    syncSources.length === 1
      ? "grid-cols-1"
      : syncSources.length === 2
        ? "grid-cols-1 sm:grid-cols-2 sm:divide-x divide-y sm:divide-y-0"
        : "grid-cols-1 sm:grid-cols-3 sm:divide-x divide-y sm:divide-y-0";
  const syncDisabledReason = !state
    ? "状态尚未加载完成"
    : enterpriseBlocked
      ? "企业账号暂不支持手机协同"
      : syncDirs.length === 0
        ? "请先添加至少一个受控同步目录"
        : undefined;

  return (
    <div
      data-testid="remote-sync-panel"
      className="mx-auto flex w-full max-w-[680px] flex-col gap-4 px-4 py-4 text-[var(--text-primary)]"
    >
      {error && (
        <div
          role="alert"
          className="rounded-[10px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3.5 py-2.5 flex items-center justify-between gap-3 text-[12px] text-[var(--danger)]"
        >
          <span className="min-w-0 break-words">{error}</span>
          <button
            type="button"
            disabled={refreshing}
            onClick={() => void loadState("manual")}
            className="shrink-0 rounded-[6px] border border-[var(--danger-border)] bg-[var(--bg-card)] px-2 py-1 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] disabled:opacity-50 cursor-pointer"
          >
            重试
          </button>
        </div>
      )}

      {/* 卡片 1：手机远程协同 */}
      <section className="flex flex-col gap-1.5" aria-label="手机远程协同">
        <div className="flex flex-wrap items-center justify-between gap-2 px-0.5">
          <div className="flex flex-wrap items-center gap-2 min-w-0">
            <h2 className="text-[13px] font-semibold text-[var(--text-primary)]">
              手机远程协同
            </h2>
            {state && (
              <span
                className="text-[11.5px] text-[var(--text-secondary)] truncate"
                title={state.deviceName}
              >
                {state.deviceName}
              </span>
            )}
            {connMeta && <StatusPill tone={connMeta.tone}>{connMeta.label}</StatusPill>}
          </div>
          <span className="text-[11.5px] text-[var(--text-muted)]">
            同账号自动发现 · 无需扫码
          </span>
        </div>

        <div className="rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden">
          {enterpriseBlocked && (
            <div
              data-testid="remote-enterprise-blocked-banner"
              role="status"
              className="flex items-start gap-2 border-b border-[var(--system-border)] bg-[var(--system-soft)] px-4 py-2.5 text-[12px] leading-relaxed text-[var(--system)]"
            >
              <Building2 className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span>
                当前为企业模式账号，暂不支持手机远程协同与本机目录同步；请切换个人账号后使用。
              </span>
            </div>
          )}

          {revoked && (
            <div
              data-testid="remote-revoked-banner"
              role="status"
              className="flex items-start gap-2 border-b border-[var(--danger-border)] bg-[var(--danger-soft)] px-4 py-2.5 text-[12px] leading-relaxed text-[var(--danger)]"
            >
              <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span>
                该电脑已在手机端「已登录设备」中被吊销，原有连接凭证已失效；重新开启「允许手机远程连接本机」可重新发起绑定授权。
              </span>
            </div>
          )}

          {state?.bindStatus === "pending_approval" && (
            <div
              data-testid="remote-pending-approval-banner"
              role="status"
              className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--warning-border)] bg-[var(--warning-soft)] px-4 py-2.5 text-[12px] leading-relaxed text-[var(--warning)]"
            >
              <div className="flex items-start gap-2 min-w-0">
                <Info className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                <span>请在网页工作台或手机端『已登录设备』点一次「授权此电脑」</span>
              </div>
              <button
                type="button"
                data-testid="remote-open-web-authorize-btn"
                onClick={() =>
                  void api.openUrl(buildRemoteAuthorizeUrl(state?.baseUrl))
                }
                className="inline-flex items-center gap-1 rounded-[7px] border border-[var(--warning-border)] bg-[var(--bg-card)] px-2.5 py-1 text-[11.5px] font-medium text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] cursor-pointer shrink-0"
              >
                <span>打开网页授权</span>
                <ExternalLink className="h-3 w-3" />
              </button>
            </div>
          )}

          {state?.lastError && (
            <div className="border-b border-[var(--border)] bg-[var(--bg-subtle)] px-4 py-2 text-[11.5px] text-[var(--text-secondary)]">
              {state.lastError}
            </div>
          )}

          <div className="flex items-center justify-between gap-3 border-b border-[var(--border)] px-4 py-3">
            <div className="min-w-0">
              <div className="text-[13px] font-medium text-[var(--text-primary)]">
                允许手机远程连接本机
              </div>
              <div className="mt-0.5 text-[11.5px] leading-relaxed text-[var(--text-secondary)]">
                手机登录同一 Tako 账号后自动加密直连，代码与私密文件均保留在本机执行
              </div>
            </div>
            <ToggleSwitch
              checked={Boolean(state?.remoteEnabled)}
              disabled={savingPrefs || !state || enterpriseBlocked}
              onChange={(next) =>
                state && void handlePrefsChange(next, state.requireConfirm)
              }
              ariaLabel="允许手机远程连接本机"
              data-testid="remote-enabled-toggle"
            />
          </div>

          <div className="flex items-center justify-between gap-3 px-4 py-3">
            <div className="min-w-0">
              <div className="text-[13px] font-medium text-[var(--text-primary)]">
                本机写入前在手机确认
              </div>
              <div className="mt-0.5 text-[11.5px] leading-relaxed text-[var(--text-secondary)]">
                查询状态与检索记忆免审直通；修改文件或运行命令前弹出确认卡
              </div>
            </div>
            <ToggleSwitch
              checked={Boolean(state?.requireConfirm)}
              disabled={savingPrefs || !state || enterpriseBlocked}
              onChange={(next) =>
                state && void handlePrefsChange(state.remoteEnabled, next)
              }
              ariaLabel="本机写入前在手机确认"
              data-testid="remote-confirm-toggle"
            />
          </div>
        </div>
      </section>

      {/* 卡片 2：本机活跃 IDE 与远程任务 */}
      <section
        className="flex flex-col gap-1.5"
        aria-label="本机活跃 IDE 与远程任务"
      >
        <div className="flex flex-wrap items-center justify-between gap-2 px-0.5">
          <h2 className="text-[13px] font-semibold text-[var(--text-primary)]">
            本机活跃 IDE 与远程任务
          </h2>
          <div className="flex items-center gap-2">
            <span className="text-[11.5px] text-[var(--text-muted)] tabular-nums">
              {onlineSessions.length} 个在线 · {resumableSessions.length} 个可恢复 · {activeTaskCount} 个活跃任务
            </span>
            <button
              type="button"
              data-testid="remote-refresh-btn"
              disabled={refreshing}
              onClick={() => void loadState("manual")}
              aria-label="刷新任务与会话"
              title="刷新"
              className="inline-flex h-6 w-6 items-center justify-center rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] hover:text-[var(--text-primary)] disabled:opacity-50 cursor-pointer transition-colors"
            >
              <RefreshCw
                className={`h-3 w-3 ${refreshing ? "animate-spin" : ""}`}
              />
            </button>
          </div>
        </div>

        <div className="rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden">
          {/* tako-mesh 活跃会话 */}
          <div className="border-b border-[var(--border)]">
            <div className="flex items-center justify-between bg-[var(--bg-subtle)]/60 px-4 py-2 text-[11px] font-semibold text-[var(--text-secondary)]">
              <span>本机活跃会话</span>
              <span className="font-normal text-[var(--text-muted)]">
                tako-mesh
              </span>
            </div>

            {sessions.length === 0 ? (
              <div className="px-4 py-3.5 text-[12px] text-[var(--text-muted)]">
                暂未检测到本机活跃 IDE 会话
              </div>
            ) : (
              <div>
                {onlineSessions.length > 0 ? (
                  <div className="divide-y divide-[var(--border)]">
                    {onlineSessions.map((session: MeshSessionBrief) => {
                      const meta = sessionStatusMeta(session.status);
                      const clientName =
                        MESH_CLIENT_LABELS[session.client] ?? session.client;
                      const projectFolder = extractProjectFolderName(
                        session.cwd,
                      );
                      return (
                        <div
                          key={session.session_id}
                          className="flex items-center justify-between gap-3 px-4 py-2.5"
                        >
                          <div className="flex min-w-0 items-center gap-2.5">
                            <span
                              className="h-1.5 w-1.5 shrink-0 rounded-full"
                              style={{ backgroundColor: meta.dotColor }}
                            />
                            <div className="min-w-0">
                              <div className="flex items-center gap-1.5 min-w-0">
                                <span className="rounded bg-[var(--bg-subtle)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--text-secondary)] shrink-0">
                                  {clientName}
                                </span>
                                <span
                                  className="truncate text-[12.5px] font-medium text-[var(--text-primary)]"
                                  title={session.title}
                                >
                                  {session.title}
                                </span>
                              </div>
                              {projectFolder && (
                                <div
                                  className="mt-0.5 truncate font-mono text-[11px] text-[var(--text-muted)]"
                                  title={session.cwd}
                                >
                                  {projectFolder}
                                </div>
                              )}
                            </div>
                          </div>
                          <StatusPill tone={meta.tone}>{meta.label}</StatusPill>
                        </div>
                      );
                    })}
                  </div>
                ) : (
                  <div className="px-4 py-3 text-[12px] text-[var(--text-muted)]">
                    当前暂无运行中的 IDE 会话
                  </div>
                )}

                {resumableSessions.length > 0 && (
                  <div className="border-t border-[var(--border)]">
                    <button
                      type="button"
                      onClick={() => setShowResumableSessions((prev) => !prev)}
                      className="flex w-full items-center justify-between px-4 py-2 text-[11.5px] font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]/70 cursor-pointer transition-colors"
                    >
                      <span>
                        最近可恢复会话（{resumableSessions.length}）
                      </span>
                      <ChevronDown
                        className={`h-3.5 w-3.5 transition-transform ${
                          showResumableSessions ? "rotate-180" : ""
                        }`}
                      />
                    </button>
                    {showResumableSessions && (
                      <div className="max-h-56 overflow-y-auto divide-y divide-[var(--border)] border-t border-[var(--border)]">
                        {resumableSessions.map((session: MeshSessionBrief) => {
                          const meta = sessionStatusMeta(session.status);
                          const clientName =
                            MESH_CLIENT_LABELS[session.client] ??
                            session.client;
                          const projectFolder = extractProjectFolderName(
                            session.cwd,
                          );
                          return (
                            <div
                              key={session.session_id}
                              className="flex items-center justify-between gap-3 px-4 py-2"
                            >
                              <div className="flex min-w-0 items-center gap-2.5">
                                <span
                                  className="h-1.5 w-1.5 shrink-0 rounded-full"
                                  style={{ backgroundColor: meta.dotColor }}
                                />
                                <div className="min-w-0">
                                  <div className="flex items-center gap-1.5 min-w-0">
                                    <span className="rounded bg-[var(--bg-subtle)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--text-secondary)] shrink-0">
                                      {clientName}
                                    </span>
                                    <span
                                      className="truncate text-[12px] font-medium text-[var(--text-primary)]"
                                      title={session.title}
                                    >
                                      {session.title}
                                    </span>
                                  </div>
                                  {projectFolder && (
                                    <div
                                      className="mt-0.5 truncate font-mono text-[10.5px] text-[var(--text-muted)]"
                                      title={session.cwd}
                                    >
                                      {projectFolder}
                                    </div>
                                  )}
                                </div>
                              </div>
                              <StatusPill tone={meta.tone}>
                                {meta.label}
                              </StatusPill>
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </div>
                )}
              </div>
            )}
          </div>

          {/* 手机发来的实时任务 */}
          <div>
            <div className="flex items-center justify-between bg-[var(--bg-subtle)]/60 px-4 py-2 text-[11px] font-semibold text-[var(--text-secondary)]">
              <span>远程实时任务</span>
              <span className="font-normal text-[var(--text-muted)] tabular-nums">
                {tasks.length} 条记录
              </span>
            </div>

            {tasks.length === 0 ? (
              <div className="px-4 py-3.5 text-[12px] text-[var(--text-muted)]">
                当前暂无远程执行任务
              </div>
            ) : (
              <div className="divide-y divide-[var(--border)]">
                {tasks.map((task) => {
                  const meta = taskStatusMeta(task.status);
                  const active = isTaskActive(task.status);
                  const stopping = cancellingTaskId === task.id;
                  const originLabel =
                    task.origin === "mobile_text" ? "手机发起" : "本机发起";
                  const clientLabel = task.target_client
                    ? MESH_CLIENT_LABELS[task.target_client] ??
                      task.target_client
                    : null;

                  return (
                    <div
                      key={task.id}
                      data-testid={`remote-task-${task.id}`}
                      className="flex items-center justify-between gap-3 px-4 py-3"
                    >
                      <div className="flex min-w-0 items-center gap-2.5">
                        <span
                          className="h-1.5 w-1.5 shrink-0 rounded-full"
                          style={{ backgroundColor: meta.dotColor }}
                        />
                        <div className="min-w-0">
                          <div
                            className="truncate text-[13px] font-medium text-[var(--text-primary)]"
                            title={task.instruction}
                          >
                            {task.instruction}
                          </div>
                          <div className="mt-0.5 truncate text-[11.5px] text-[var(--text-secondary)]">
                            {[
                              originLabel,
                              clientLabel,
                              formatRelativeTime(task.updated_at),
                              task.approval_payload?.changed_files?.length
                                ? `${task.approval_payload.changed_files.length} 个文件待确认`
                                : null,
                            ]
                              .filter(Boolean)
                              .join(" · ")}
                          </div>
                        </div>
                      </div>

                      <div className="flex shrink-0 items-center gap-2">
                        <StatusPill tone={meta.tone}>{meta.label}</StatusPill>
                        {active && (
                          <button
                            type="button"
                            data-testid={`remote-task-stop-${task.id}`}
                            disabled={stopping}
                            onClick={() => void handleCancelTask(task.id)}
                            className="inline-flex h-[26px] items-center gap-1 rounded-[7px] bg-[var(--danger-soft)] px-2.5 text-[11.5px] font-medium text-[var(--danger)] transition-opacity hover:opacity-85 disabled:opacity-50 cursor-pointer whitespace-nowrap"
                          >
                            {stopping ? (
                              <Loader2 className="h-3 w-3 animate-spin" />
                            ) : (
                              <Square className="h-2.5 w-2.5 fill-current" />
                            )}
                            <span>终止</span>
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>
      </section>

      {/* 卡片 3：本机内容存储与记忆同步 */}
      <section
        className="flex flex-col gap-1.5"
        aria-label="本机内容存储与记忆同步"
      >
        <div className="flex flex-wrap items-center justify-between gap-2 px-0.5">
          <h2 className="text-[13px] font-semibold text-[var(--text-primary)]">
            本机内容存储与记忆同步
          </h2>
          <button
            type="button"
            data-testid="remote-sync-now-btn"
            disabled={isBusySync || Boolean(syncDisabledReason)}
            title={syncDisabledReason || "立即增量同步受控目录"}
            onClick={() => void handleSync()}
            className="tako-btn-press inline-flex h-[26px] items-center gap-1 rounded-[7px] border border-[var(--accent-border)] bg-[var(--accent-soft)] px-2.5 text-[11.5px] font-medium text-[var(--accent)] transition-colors hover:bg-[var(--accent)] hover:text-[var(--on-accent)] disabled:opacity-50 cursor-pointer whitespace-nowrap"
          >
            <RefreshCw
              className={`h-3 w-3 ${isBusySync ? "animate-spin" : ""}`}
            />
            <span>{isBusySync ? "同步中..." : "立即同步"}</span>
          </button>
        </div>

        <div className="rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden">
          {/* 受控同步目录 */}
          <div className="border-b border-[var(--border)]">
            <div className="flex items-center justify-between gap-2 bg-[var(--bg-subtle)]/60 px-4 py-2">
              <span className="text-[11px] font-semibold text-[var(--text-secondary)]">
                受控同步目录
              </span>
              <button
                type="button"
                data-testid="remote-add-dir-btn"
                disabled={managingDir || !state || enterpriseBlocked}
                onClick={() => void handleAddDir()}
                className="inline-flex h-6 items-center gap-1 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] px-2 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] disabled:opacity-50 cursor-pointer whitespace-nowrap"
              >
                <Plus className="h-3 w-3" />
                <span>添加目录</span>
              </button>
            </div>

            {syncDirs.length === 0 ? (
              <div className="px-4 py-3 text-[12px] text-[var(--text-muted)]">
                尚未添加受控目录，请先添加至少一个受控同步目录（仅同步 .md / .txt 文件且原件保留在本机）
              </div>
            ) : (
              <div className="divide-y divide-[var(--border)]">
                {syncDirs.map((dir) => (
                  <div
                    key={dir}
                    className="flex items-center justify-between gap-3 px-4 py-2.5"
                  >
                    <div className="flex min-w-0 items-center gap-2 text-[12px] text-[var(--text-primary)]">
                      <FolderOpen className="h-3.5 w-3.5 shrink-0 text-[var(--text-secondary)]" />
                      <span
                        className="truncate font-mono text-[11.5px]"
                        title={dir}
                      >
                        {dir}
                      </span>
                    </div>
                    <button
                      type="button"
                      disabled={managingDir}
                      onClick={() => void handleRemoveDir(dir)}
                      aria-label={`移除目录 ${dir}`}
                      className="inline-flex h-6 shrink-0 items-center gap-1 rounded-[6px] px-2 text-[11px] text-[var(--text-muted)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)] disabled:opacity-50 cursor-pointer transition-colors"
                    >
                      <Trash2 className="h-3 w-3" />
                      <span>移除</span>
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>

          {/* 各同步源状态卡 */}
          {syncSources.length > 0 && (
            <div
              className={`grid ${syncGridColsClass} border-b border-[var(--border)] divide-[var(--border)]`}
            >
              {syncSources.map((source) => (
                <div
                  key={source.id}
                  className="flex flex-col gap-1 px-4 py-3"
                >
                  <div className="flex items-center justify-between gap-2 text-[12.5px] font-medium text-[var(--text-primary)]">
                    <span className="flex items-center gap-1.5 min-w-0 truncate">
                      <span
                        className="h-1.5 w-1.5 shrink-0 rounded-full"
                        style={{ backgroundColor: "var(--success)" }}
                      />
                      <span className="truncate">{source.name}</span>
                    </span>
                    <span className="shrink-0 text-[11px] text-[var(--success)] tabular-nums">
                      {formatRelativeTime(source.last_sync_at)}
                    </span>
                  </div>
                  <div className="text-[11.5px] text-[var(--text-secondary)]">
                    {source.count_text}
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)]">
                    {source.local_info}
                  </div>
                </div>
              ))}
            </div>
          )}

          {/* 底部单行状态（严禁放置引擎多选卡片） */}
          <div
            aria-label="云端加密记忆库 · 自动运行"
            className="flex flex-wrap items-center justify-between gap-2 px-4 py-3"
          >
            <div className="min-w-0 flex-1">
              <div className="text-[13px] font-medium text-[var(--text-primary)]">
                云端加密记忆库
              </div>
              <div className="mt-0.5 text-[11.5px] leading-relaxed text-[var(--text-secondary)]">
                {isDev
                  ? state?.vectorEngineSummary ||
                    "混合召回：SQL 精确 + WeMM-Omni 512d · pgvector HNSW"
                  : "原始文件仅留本机，仅精炼记忆加密同步至手机端"}
              </div>
            </div>
            <StatusPill tone="ok">
              <span
                className="h-1.5 w-1.5 rounded-full"
                style={{ backgroundColor: "var(--success)" }}
              />
              <span>自动运行</span>
            </StatusPill>
          </div>
        </div>
      </section>
    </div>
  );
}
