import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import {
  AlertTriangle,
  ArrowUpRight,
  Building2,
  Check,
  ChevronDown,
  Copy,
  ExternalLink,
  Folder,
  FolderOpen,
  GitBranch,
  Info,
  Laptop,
  Loader2,
  MessageSquare,
  Plus,
  QrCode,
  RefreshCw,
  ShieldCheck,
  Smartphone,
  Square,
  Trash2,
} from "lucide-react";
import { api } from "../lib/api";
import {
  MESH_CLIENT_LABELS,
  buildRemoteAuthorizeUrl,
  buildRemoteHubUrl,
  cancelRemoteTask,
  extractProjectFolderName,
  formatRelativeTime,
  getCachedRemoteState,
  isRemoteStateStaleError,
  isTaskActive,
  pickAndAddSyncDir,
  refreshRemoteState,
  removeSyncDir,
  setRemotePrefs,
  subscribeRemoteState,
  triggerLocalSync,
  type DeviceTaskStatus,
  type MeshSessionBrief,
  type MeshSessionStatus,
  type RemoteDeviceState,
} from "../lib/remoteApi";
import { QrSvg } from "./growth/QrSvg";
import { RemoteControlCard } from "./RemoteControlCard";
import { StatusPill, ToggleSwitch } from "./UiPrimitives";

export interface RemoteSyncPanelProps {
  uiMode?: "simple" | "developer";
  refreshNonce?: number;
  onAccessRevoked?: () => void;
}

function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function compactDisplayPath(raw?: string | null): string {
  if (!raw) return "";
  return raw
    .replace(/^\/Users\/[^/]+/, "~")
    .replace(/^\/home\/[^/]+/, "~")
    .replace(/^C:\\Users\\[^\\]+/i, "~");
}

async function openExternalUrl(url: string): Promise<void> {
  if (!/^https?:\/\//i.test(url)) {
    throw new Error("无效的外部链接");
  }
  if (isTauri()) {
    await api.openUrl(url);
    return;
  }
  window.open(url, "_blank", "noopener,noreferrer");
}

async function copyTextToClipboard(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // fallback below
  }
  const prevActive =
    document.activeElement instanceof HTMLElement ? document.activeElement : null;
  let textarea: HTMLTextAreaElement | null = null;
  try {
    textarea = document.createElement("textarea");
    textarea.value = text;
    textarea.setAttribute("readonly", "true");
    textarea.style.position = "fixed";
    textarea.style.opacity = "0";
    document.body.appendChild(textarea);
    textarea.select();
    return document.execCommand("copy");
  } catch {
    return false;
  } finally {
    textarea?.remove();
    prevActive?.focus({ preventScroll: true });
  }
}

function sessionStatusMeta(status: MeshSessionStatus): {
  label: string;
  tone: "ok" | "warn" | "accent" | "neutral";
  dotColor: string;
  pulse?: boolean;
} {
  switch (status) {
    case "running":
      return {
        label: "运行中",
        tone: "ok",
        dotColor: "var(--success)",
        pulse: true,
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
      return { label: "待手机审批", tone: "warn", dotColor: "var(--warning)" };
    case "running":
      return { label: "执行中", tone: "ok", dotColor: "var(--success)" };
    case "queued":
      return { label: "排队中", tone: "accent", dotColor: "var(--accent)" };
    case "done":
      return { label: "已完成", tone: "ok", dotColor: "var(--success)" };
    case "rejected":
      return { label: "已拒绝", tone: "neutral", dotColor: "var(--text-muted)" };
    case "cancelled":
      return { label: "已停止", tone: "neutral", dotColor: "var(--text-muted)" };
    case "failed":
      return { label: "失败", tone: "warn", dotColor: "var(--danger)" };
  }
}

function deviceConnectionMeta(state: RemoteDeviceState): {
  label: string;
  tone: "ok" | "warn" | "accent" | "neutral" | "system";
  connected: boolean;
} {
  if (state.bindStatus === "enterprise_not_supported") {
    return { label: "企业模式暂不支持", tone: "system", connected: false };
  }
  if (state.bindStatus === "revoked") {
    return { label: "已吊销", tone: "warn", connected: false };
  }
  if (state.bindStatus === "pending_approval") {
    return { label: "待手机授权", tone: "warn", connected: false };
  }
  if (!state.remoteEnabled) {
    return { label: "未开启", tone: "neutral", connected: false };
  }
  if (state.online) {
    return { label: "在线直连", tone: "ok", connected: true };
  }
  return { label: "等待连接", tone: "neutral", connected: false };
}

export function RemoteSyncPanel({
  uiMode = "simple",
  refreshNonce,
  onAccessRevoked,
}: RemoteSyncPanelProps) {
  const [state, setState] = useState<RemoteDeviceState | null>(() =>
    getCachedRemoteState(),
  );
  const [loading, setLoading] = useState<boolean>(
    () => getCachedRemoteState() === null,
  );
  const [refreshing, setRefreshing] = useState(false);
  const [savingPrefs, setSavingPrefs] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [managingDir, setManagingDir] = useState(false);
  const [cancellingTaskId, setCancellingTaskId] = useState<string | null>(null);
  const [showResumableSessions, setShowResumableSessions] = useState(false);
  const [showQr, setShowQr] = useState(false);
  const [showDevMeta, setShowDevMeta] = useState(false);
  const [copiedHubUrl, setCopiedHubUrl] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const mountedRef = useRef(true);
  const seqRef = useRef(0);
  const pendingWritesRef = useRef(0);
  const copyTimerRef = useRef<number | null>(null);
  const prevRefreshNonceRef = useRef(refreshNonce);

  const isDev = uiMode === "developer";

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
        copyTimerRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    return subscribeRemoteState((next) => {
      if (!mountedRef.current || pendingWritesRef.current > 0) return;
      if (!next) {
        setState(null);
        return;
      }
      if (!next.hubAllowed) {
        onAccessRevoked?.();
        return;
      }
      setState(next);
      setLoading(false);
      setError(null);
    });
  }, [onAccessRevoked]);

  const loadState = useCallback(
    async (mode: "initial" | "manual" | "poll" = "poll") => {
      // 写操作进行中跳过自动轮询，防止旧快照覆盖刚提交的状态
      if (mode === "poll" && pendingWritesRef.current > 0) return;
      const seq = ++seqRef.current;
      const hasCached = getCachedRemoteState() !== null;
      if (mode === "initial" && !hasCached && mountedRef.current) setLoading(true);
      if (mode === "manual" && mountedRef.current) setRefreshing(true);
      try {
        const next = await refreshRemoteState({
          force: mode === "manual",
          silent: mode === "poll" || (mode === "initial" && hasCached),
        });
        if (!mountedRef.current || seq !== seqRef.current) return;
        if (!next.hubAllowed) {
          onAccessRevoked?.();
          return;
        }
        setState(next);
        setError(null);
      } catch (err) {
        if (isRemoteStateStaleError(err)) return;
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
    if (refreshNonce === undefined || refreshNonce === prevRefreshNonceRef.current) {
      prevRefreshNonceRef.current = refreshNonce;
      return;
    }
    prevRefreshNonceRef.current = refreshNonce;
    void loadState("manual");
  }, [refreshNonce, loadState]);

  const runWrite = useCallback(
    async (
      action: () => Promise<RemoteDeviceState>,
      setBusy: (busy: boolean) => void,
    ) => {
      const seq = ++seqRef.current;
      pendingWritesRef.current += 1;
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
        pendingWritesRef.current = Math.max(0, pendingWritesRef.current - 1);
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
    if (!remoteEnabled) {
      setShowQr(false);
      setShowDevMeta(false);
    }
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
    pendingWritesRef.current += 1;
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
      pendingWritesRef.current = Math.max(0, pendingWritesRef.current - 1);
      if (mountedRef.current) {
        setCancellingTaskId(null);
      }
    }
  };

  const hubUrl = useMemo(
    () => buildRemoteHubUrl(state?.baseUrl),
    [state?.baseUrl],
  );
  const authorizeUrl = useMemo(
    () => buildRemoteAuthorizeUrl(state?.baseUrl),
    [state?.baseUrl],
  );

  const handleOpenExternalUrl = useCallback(async (url: string) => {
    try {
      await openExternalUrl(url);
    } catch (err) {
      if (mountedRef.current) {
        setError(errorMessage(err));
      }
    }
  }, []);

  const handleCopyHubUrl = async () => {
    const ok = await copyTextToClipboard(hubUrl);
    if (!mountedRef.current) return;
    if (!ok) {
      setShowQr(true);
      setError("自动复制失败，已展开链接卡片供手动复制");
      return;
    }
    setCopiedHubUrl(true);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => {
      if (mountedRef.current) {
        setCopiedHubUrl(false);
      }
      copyTimerRef.current = null;
    }, 1500);
  };

  if (loading && !state) {
    return (
      <div
        data-testid="remote-sync-panel"
        className="mx-auto flex w-full max-w-[720px] flex-col gap-4 px-5 py-5"
      >
        <div className="flex items-center justify-center gap-2 rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] p-8 text-[13px] text-[var(--text-secondary)] shadow-[var(--shadow-card)]">
          <Loader2 className="h-4 w-4 animate-spin text-[var(--accent)]" />
          <span>正在读取手机远程协同状态...</span>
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
  const taskSortRank = (status: DeviceTaskStatus): number => {
    if (status === "awaiting_approval") return 0;
    if (status === "running") return 1;
    if (status === "queued") return 2;
    return 3;
  };
  const sortedTasks = [...tasks].sort((a, b) => {
    const rankDiff = taskSortRank(a.status) - taskSortRank(b.status);
    if (rankDiff !== 0) return rankDiff;
    return b.updated_at - a.updated_at;
  });
  const activeTaskCount = tasks.filter((t) => isTaskActive(t.status)).length;
  const hasAwaitingTask = tasks.some((t) => t.status === "awaiting_approval");

  const syncDirs = state?.syncDirs ?? [];
  const syncSources = state?.syncSources ?? [];
  const isBusySync = syncing || Boolean(state?.syncing);
  const enterpriseBlocked = state?.bindStatus === "enterprise_not_supported";
  const revoked = state?.bindStatus === "revoked";
  const pendingApproval = state?.bindStatus === "pending_approval";
  const connMeta = state ? deviceConnectionMeta(state) : null;
  const remoteDisabled = !state?.remoteEnabled;

  return (
    <div
      data-testid="remote-sync-panel"
      className="mx-auto flex w-full max-w-[720px] flex-col gap-4 px-5 py-4 text-[var(--text-primary)]"
    >
      {error && (
        <div
          role="alert"
          className="flex items-center justify-between gap-3 rounded-[10px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3.5 py-2.5 text-[12px] text-[var(--danger)]"
        >
          <span className="min-w-0 break-words">{error}</span>
          <button
            type="button"
            disabled={refreshing}
            onClick={() => void loadState("manual")}
            className="shrink-0 cursor-pointer rounded-[6px] border border-[var(--danger-border)] bg-[var(--bg-card)] px-2.5 py-1 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] disabled:opacity-50"
          >
            重试
          </button>
        </div>
      )}

      {/* 板块 1：顶部「手机操控台」Hero 卡片 */}
      <section aria-label="手机操控台">
        <div className="overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)]">
          {/* Hero 顶部区：桥接状态 + 核心价值 + 直接行动按钮 */}
          <div
            className="px-5 py-4"
            style={{ background: "var(--hero-grad)" }}
          >
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex min-w-0 flex-wrap items-center gap-2.5">
                {/* 电脑 <-> 手机 桥接微图示 */}
                <div
                  aria-hidden="true"
                  className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)]/90 px-2.5 shadow-2xs"
                >
                  <Laptop className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                  <span className="flex items-center gap-0.5">
                    <span
                      className="h-1 w-1 rounded-full"
                      style={{
                        backgroundColor: connMeta?.connected
                          ? "var(--success)"
                          : "var(--text-muted)",
                        opacity: connMeta?.connected ? 0.55 : 0.45,
                      }}
                    />
                    <span
                      className="h-1.5 w-1.5 rounded-full"
                      style={{
                        backgroundColor: connMeta?.connected
                          ? "var(--success)"
                          : "var(--text-muted)",
                      }}
                    />
                    <span
                      className="h-1 w-1 rounded-full"
                      style={{
                        backgroundColor: connMeta?.connected
                          ? "var(--success)"
                          : "var(--text-muted)",
                        opacity: connMeta?.connected ? 0.55 : 0.45,
                      }}
                    />
                  </span>
                  <Smartphone className="h-3.5 w-3.5 text-[var(--accent)]" />
                </div>

                <h1 className="text-[15.5px] font-semibold tracking-[-0.015em] text-[var(--text-primary)]">
                  手机远程协同
                </h1>

                {connMeta && (
                  <StatusPill tone={connMeta.tone}>
                    {connMeta.connected && (
                      <span
                        className="h-1.5 w-1.5 rounded-full"
                        style={{ backgroundColor: "var(--success)" }}
                      />
                    )}
                    <span>{connMeta.label}</span>
                  </StatusPill>
                )}
              </div>

              {state && (
                <div className="flex min-w-0 items-center gap-1.5 text-[11.5px] text-[var(--text-muted)]">
                  <span className="max-w-[160px] truncate" title={state.deviceName}>
                    {state.deviceName}
                  </span>
                  {isDev && state.deviceId && (
                    <span
                      className="max-w-[112px] truncate rounded-[5px] border border-[var(--border)] bg-[var(--bg-card)]/80 px-1.5 py-0.5 font-mono text-[10.5px] text-[var(--text-muted)]"
                      title={`设备码：${state.deviceId}`}
                    >
                      {state.deviceId}
                    </span>
                  )}
                </div>
              )}
            </div>

            <p className="mt-2.5 text-[12.5px] leading-relaxed text-[var(--text-secondary)]">
              用手机或浏览器打开 Tako Hub，出门随时看进度、审批改动或继续对话
            </p>

            {/* 直接行动按钮组（仅开启远程连接且非企业阻断态时展示） */}
            {!enterpriseBlocked && !remoteDisabled && (
              <div className="mt-3.5 flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  data-testid="remote-open-hub-btn"
                  onClick={() => void handleOpenExternalUrl(hubUrl)}
                  className="tako-btn-press inline-flex h-[32px] shrink-0 cursor-pointer items-center gap-1.5 whitespace-nowrap rounded-[8px] bg-[var(--accent)] px-3.5 text-[12.5px] font-medium text-[var(--on-accent)] shadow-[var(--simple-shadow-primary)] transition-colors hover:bg-[var(--accent-hover)]"
                >
                  <span>打开 Tako Hub</span>
                  <ExternalLink className="h-3.5 w-3.5 opacity-90" />
                </button>

                <button
                  type="button"
                  data-testid="remote-qr-toggle-btn"
                  aria-expanded={showQr}
                  aria-controls="remote-qr-panel"
                  onClick={() => setShowQr((prev) => !prev)}
                  className={`tako-btn-press inline-flex h-[32px] shrink-0 cursor-pointer items-center gap-1.5 whitespace-nowrap rounded-[8px] border px-3 text-[12.5px] font-medium transition-colors ${
                    showQr
                      ? "border-[var(--accent-border)] bg-[var(--accent-soft)] text-[var(--accent)]"
                      : "border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]"
                  }`}
                >
                  <QrCode className="h-3.5 w-3.5" />
                  <span>{showQr ? "收起二维码" : "手机扫码"}</span>
                </button>

                <button
                  type="button"
                  data-testid="remote-copy-hub-btn"
                  title={`复制链接：${hubUrl}`}
                  onClick={() => void handleCopyHubUrl()}
                  className="tako-btn-press inline-flex h-[32px] shrink-0 cursor-pointer items-center gap-1.5 whitespace-nowrap rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)]/85 px-2.5 text-[12px] font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-subtle)] hover:text-[var(--text-primary)]"
                >
                  {copiedHubUrl ? (
                    <>
                      <Check className="h-3.5 w-3.5 text-[var(--success)]" />
                      <span className="text-[var(--success)]">已复制</span>
                    </>
                  ) : (
                    <>
                      <Copy className="h-3.5 w-3.5" />
                      <span>复制链接</span>
                    </>
                  )}
                </button>
              </div>
            )}

            {/* 可折叠手机扫码卡片（纯本地零依赖 ISO/IEC 18004 QR Code SVG） */}
            {showQr && !enterpriseBlocked && !remoteDisabled && (
              <div
                id="remote-qr-panel"
                data-testid="remote-qr-panel"
                className="mt-3.5 flex flex-wrap items-center gap-4 rounded-[11px] border border-[var(--border)] bg-[var(--bg-card)]/95 p-3.5 shadow-2xs sm:flex-nowrap"
              >
                <div className="shrink-0 rounded-[10px] bg-white p-2 ring-1 ring-black/8 shadow-2xs">
                  <QrSvg
                    url={hubUrl}
                    size={112}
                    quietZone={3}
                    testId="remote-qr-svg"
                    ariaLabel={`手机扫码打开 Tako Hub (${hubUrl})`}
                    className="block rounded-[4px] bg-white"
                  />
                </div>
                <div className="min-w-0 flex-1">
                  <div className="text-[12.5px] font-semibold text-[var(--text-primary)]">
                    用手机扫一扫，随时接管本机任务
                  </div>
                  <p className="mt-1 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                    微信或相机扫码打开，添加到主屏幕可收锁屏推送
                  </p>
                  <div className="mt-2.5 flex items-center gap-2">
                    <span
                      className="min-w-0 flex-1 truncate rounded-[6px] border border-[var(--border)] bg-[var(--bg-subtle)] px-2.5 py-1 font-mono text-[11px] text-[var(--text-secondary)]"
                      title={hubUrl}
                    >
                      {hubUrl}
                    </span>
                  </div>
                </div>
              </div>
            )}
          </div>

          {/* 特殊状态提醒条（优雅内嵌） */}
          {enterpriseBlocked && (
            <div
              data-testid="remote-enterprise-blocked-banner"
              role="status"
              className="flex items-start gap-2.5 border-t border-[var(--system-border)] bg-[var(--system-soft)] px-5 py-3 text-[12px] leading-relaxed text-[var(--system)]"
            >
              <Building2 className="mt-0.5 h-4 w-4 shrink-0" />
              <span>
                当前为企业模式账号，暂不支持个人手机远程协同，切回个人账号后即可使用
              </span>
            </div>
          )}

          {revoked && (
            <div
              data-testid="remote-revoked-banner"
              role="status"
              className="flex items-start gap-2.5 border-t border-[var(--danger-border)] bg-[var(--danger-soft)] px-5 py-3 text-[12px] leading-relaxed text-[var(--danger)]"
            >
              <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
              <span>此电脑授权已被取消，重新开启下方开关即可恢复连接</span>
            </div>
          )}

          {pendingApproval && (
            <div
              data-testid="remote-pending-approval-banner"
              role="status"
              className="flex flex-wrap items-center justify-between gap-2.5 border-t border-[var(--warning-border)] bg-[var(--warning-soft)] px-5 py-3 text-[12px] leading-relaxed text-[var(--warning)]"
            >
              <div className="flex min-w-0 items-start gap-2">
                <Info className="mt-0.5 h-4 w-4 shrink-0" />
                <span>
                  首次连接需确认归属：在手机或网页端确认授权这台电脑后即可直连
                </span>
              </div>
              <button
                type="button"
                data-testid="remote-open-web-authorize-btn"
                onClick={() => void handleOpenExternalUrl(authorizeUrl)}
                className="inline-flex shrink-0 cursor-pointer items-center gap-1 whitespace-nowrap rounded-[7px] border border-[var(--warning-border)] bg-[var(--bg-card)] px-2.5 py-1 text-[11.5px] font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-subtle)]"
              >
                <span>去网页授权这台电脑</span>
                <ExternalLink className="h-3 w-3" />
              </button>
            </div>
          )}

          {state?.lastError && (
            <div className="border-t border-[var(--border)] bg-[var(--bg-subtle)]/70 px-5 py-2 text-[11.5px] text-[var(--text-secondary)]">
              {state.lastError}
            </div>
          )}

          {/* 主开关与按需展开的审批策略 */}
          <div className="divide-y divide-[var(--border)] border-t border-[var(--border)]">
            <div className="flex items-center justify-between gap-4 px-5 py-3.5">
              <div className="min-w-0">
                <div className="text-[13px] font-medium text-[var(--text-primary)]">
                  开启手机远程连接
                </div>
                <div className="mt-0.5 text-[11.5px] leading-relaxed text-[var(--text-secondary)]">
                  {remoteDisabled ? (
                    <span data-testid="remote-zero-overhead-hint">
                      关闭时零后台连接、零内存占用
                    </span>
                  ) : (
                    "同账号加密直连，代码与私密文件仅在本机运行"
                  )}
                </div>
              </div>
              <ToggleSwitch
                checked={Boolean(state?.remoteEnabled)}
                disabled={savingPrefs || !state || enterpriseBlocked}
                onChange={(next) =>
                  state && void handlePrefsChange(next, state.requireConfirm)
                }
                ariaLabel="开启手机远程连接"
                data-testid="remote-enabled-toggle"
              />
            </div>

            {!remoteDisabled && !enterpriseBlocked && (
              <div className="flex items-center justify-between gap-4 px-5 py-3.5">
                <div className="min-w-0">
                  <div className="text-[13px] font-medium text-[var(--text-primary)]">
                    修改代码 / 执行命令前需手机确认
                  </div>
                  <div className="mt-0.5 text-[11.5px] leading-relaxed text-[var(--text-secondary)]">
                    只读操作直接放行，改文件或跑终端命令前发审批卡
                  </div>
                </div>
                <ToggleSwitch
                  checked={Boolean(state?.requireConfirm)}
                  disabled={savingPrefs || !state || enterpriseBlocked}
                  onChange={(next) =>
                    state && void handlePrefsChange(state.remoteEnabled, next)
                  }
                  ariaLabel="修改代码或执行命令前需手机确认"
                  data-testid="remote-confirm-toggle"
                />
              </div>
            )}

            {remoteDisabled && !enterpriseBlocked && (
              <div className="flex items-center gap-1.5 bg-[var(--bg-subtle)]/40 px-5 py-2.5 text-[11.5px] text-[var(--text-muted)]">
                <ShieldCheck className="h-3.5 w-3.5 shrink-0 text-[var(--success)]" />
                <span>端到端签名校验，所有代码与文档仅在本机运行，不托管源码</span>
              </div>
            )}
          </div>
        </div>
      </section>

      {!enterpriseBlocked && !remoteDisabled && (
        <>
          <RemoteControlCard
            remoteEnabled={Boolean(state?.remoteEnabled)}
            online={Boolean(state?.online)}
          />

          {/* 板块 2：当前可供手机接管的会话（含条件置顶的运行中远程任务刹车卡） */}
          <section className="flex flex-col gap-3" aria-label="可供手机接管的会话">
        {/* 置顶「正在执行的远程任务」（仅 activeTasks.length > 0 时渲染，0 条彻底隐藏） */}
        {sortedTasks.length > 0 && (
          <div
            data-testid="remote-active-tasks-card"
            className={`overflow-hidden rounded-[12px] border bg-[var(--bg-card)] shadow-[var(--shadow-card)] ${
              hasAwaitingTask
                ? "border-[var(--warning-border)]"
                : activeTaskCount > 0
                  ? "border-[var(--accent-border)]"
                  : "border-[var(--border)]"
            }`}
          >
            <div
              className={`flex items-center justify-between gap-2 border-b px-4 py-2.5 ${
                hasAwaitingTask
                  ? "border-[var(--warning-border)] bg-[var(--warning-soft)]/70"
                  : activeTaskCount > 0
                    ? "border-[var(--accent-border)]/60 bg-[var(--accent-soft)]/60"
                    : "border-[var(--border)] bg-[var(--bg-subtle)]/60"
              }`}
            >
              <div className="flex min-w-0 items-center gap-2">
                <span
                  className="h-2 w-2 shrink-0 rounded-full"
                  style={{
                    backgroundColor: hasAwaitingTask
                      ? "var(--warning)"
                      : activeTaskCount > 0
                        ? "var(--success)"
                        : "var(--text-muted)",
                  }}
                />
                <span className="text-[12.5px] font-semibold text-[var(--text-primary)]">
                  {activeTaskCount > 0 ? "正在执行的远程任务" : "最近远程任务"}
                </span>
                {activeTaskCount > 0 && (
                  <span className="rounded-full bg-[var(--bg-card)] px-2 py-0.5 text-[10.5px] font-semibold text-[var(--text-secondary)] tabular-nums">
                    {activeTaskCount} 进行中
                  </span>
                )}
              </div>
              {activeTaskCount > 0 && (
                <span className="shrink-0 text-[11px] text-[var(--text-muted)]">
                  可随时点击右侧停止按钮中止
                </span>
              )}
            </div>

            <div className="divide-y divide-[var(--border)]">
              {sortedTasks.map((task) => {
                const meta = taskStatusMeta(task.status);
                const active = isTaskActive(task.status);
                const stopping = cancellingTaskId === task.id;
                const originLabel =
                  task.origin === "mobile_text" ? "手机发起" : "本机发起";
                const clientLabel = task.target_client
                  ? MESH_CLIENT_LABELS[task.target_client] ?? task.target_client
                  : null;
                const changedCount =
                  task.approval_payload?.changed_files?.length ?? 0;

                return (
                  <div
                    key={task.id}
                    data-testid={`remote-task-${task.id}`}
                    className="flex items-center justify-between gap-3 px-4 py-3"
                  >
                    <div className="flex min-w-0 items-start gap-2.5">
                      <span
                        className="mt-1.5 h-2 w-2 shrink-0 rounded-full"
                        style={{ backgroundColor: meta.dotColor }}
                      />
                      <div className="min-w-0">
                        <div
                          className="truncate text-[13px] font-medium text-[var(--text-primary)]"
                          title={task.instruction}
                        >
                          {task.instruction}
                        </div>
                        <div className="mt-0.5 flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[11.5px] text-[var(--text-secondary)]">
                          <span>{originLabel}</span>
                          {clientLabel && (
                            <>
                              <span className="text-[var(--text-muted)]">·</span>
                              <span className="rounded bg-[var(--bg-subtle)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--text-secondary)]">
                                {clientLabel}
                              </span>
                            </>
                          )}
                          <span className="text-[var(--text-muted)]">·</span>
                          <span className="tabular-nums text-[var(--text-muted)]">
                            {formatRelativeTime(task.updated_at)}
                          </span>
                          {changedCount > 0 && (
                            <>
                              <span className="text-[var(--text-muted)]">·</span>
                              <span className="font-medium text-[var(--warning)]">
                                {changedCount} 个文件待确认
                              </span>
                            </>
                          )}
                        </div>
                      </div>
                    </div>

                    <div className="flex shrink-0 items-center gap-2">
                      <StatusPill tone={meta.tone}>{meta.label}</StatusPill>
                      {active && (
                        <button
                          type="button"
                          data-testid={`remote-task-stop-${task.id}`}
                          aria-label={`停止远程任务：${task.instruction}`}
                          disabled={Boolean(cancellingTaskId)}
                          onClick={() => void handleCancelTask(task.id)}
                          className="tako-btn-press inline-flex h-[28px] shrink-0 cursor-pointer items-center gap-1.5 whitespace-nowrap rounded-[7px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-2.5 text-[12px] font-semibold text-[var(--danger)] transition-colors hover:border-[var(--danger)] hover:bg-[var(--danger)]/20 disabled:opacity-50"
                        >
                          {stopping ? (
                            <Loader2 className="h-3 w-3 animate-spin" />
                          ) : (
                            <Square className="h-2.5 w-2.5 fill-current" />
                          )}
                          <span>停止</span>
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        )}

        {/* 本机可接管会话卡片 */}
        <div className="overflow-hidden rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)]">
          <div className="flex items-start justify-between gap-3 border-b border-[var(--border)] px-5 py-3.5">
            <div className="min-w-0">
              <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                可供手机接管的本机会话
              </h2>
              <p className="mt-0.5 text-[11.5px] text-[var(--text-muted)]">
                在手机 Tako Hub →「远程」里就能实时查看或继续这些对话
              </p>
            </div>
            <div className="flex shrink-0 items-center gap-2 pt-0.5">
              <span className="rounded-full bg-[var(--bg-subtle)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--text-secondary)] tabular-nums">
                {onlineSessions.length > 0
                  ? `${onlineSessions.length} 个活跃`
                  : "暂无活跃"}
              </span>
              <button
                type="button"
                data-testid="remote-refresh-btn"
                disabled={refreshing}
                onClick={() => void loadState("manual")}
                aria-label="刷新本机会话"
                title="刷新"
                className="inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-subtle)] hover:text-[var(--text-primary)] disabled:opacity-50"
              >
                <RefreshCw
                  className={`h-3.5 w-3.5 ${refreshing ? "animate-spin" : ""}`}
                />
              </button>
            </div>
          </div>

          {onlineSessions.length > 0 ? (
            <div className="divide-y divide-[var(--border)]">
              {onlineSessions.map((session: MeshSessionBrief) => {
                const meta = sessionStatusMeta(session.status);
                const clientName =
                  MESH_CLIENT_LABELS[session.client] ?? session.client;
                const projectFolder = extractProjectFolderName(session.cwd);
                return (
                  <div
                    key={session.session_id}
                    className="group flex items-center justify-between gap-3 px-5 py-3 transition-colors hover:bg-[var(--bg-subtle)]/55"
                  >
                    <div className="flex min-w-0 items-center gap-3">
                      <span
                        className="h-2 w-2 shrink-0 rounded-full"
                        style={{
                          backgroundColor: meta.dotColor,
                          boxShadow: meta.pulse
                            ? "0 0 0 3px var(--success-soft)"
                            : undefined,
                        }}
                      />
                      <div className="min-w-0">
                        <div className="flex min-w-0 items-center gap-2">
                          <span className="shrink-0 rounded-[5px] border border-[var(--border)] bg-[var(--bg-subtle)] px-1.5 py-0.5 text-[10.5px] font-semibold text-[var(--text-secondary)]">
                            {clientName}
                          </span>
                          <span
                            className="truncate text-[13px] font-semibold text-[var(--text-primary)]"
                            title={session.title}
                          >
                            {session.title}
                          </span>
                        </div>
                        {(projectFolder || session.git_branch) && (
                          <div className="mt-1 flex min-w-0 items-center gap-2 text-[11px] text-[var(--text-muted)]">
                            {projectFolder && (
                              <span
                                className="inline-flex min-w-0 items-center gap-1 truncate font-mono"
                                title={session.cwd}
                              >
                                <Folder className="h-3 w-3 shrink-0 opacity-70" />
                                <span className="truncate">{projectFolder}</span>
                              </span>
                            )}
                            {session.git_branch && (
                              <span className="inline-flex shrink-0 items-center gap-0.5 truncate font-mono opacity-80">
                                <GitBranch className="h-3 w-3 shrink-0" />
                                <span className="max-w-[120px] truncate">
                                  {session.git_branch}
                                </span>
                              </span>
                            )}
                          </div>
                        )}
                      </div>
                    </div>

                    <div className="flex shrink-0 items-center gap-2">
                      <StatusPill tone={meta.tone}>{meta.label}</StatusPill>
                      {!enterpriseBlocked && (
                        <button
                          type="button"
                          data-testid={`remote-session-open-${session.session_id}`}
                          aria-label={`在 Tako Hub 打开会话：${session.title}`}
                          onClick={() => void handleOpenExternalUrl(hubUrl)}
                          title="在 Tako Hub 中查看或继续对话"
                          className="inline-flex h-[26px] shrink-0 cursor-pointer items-center gap-0.5 whitespace-nowrap rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] px-2 text-[11.5px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent-border)] hover:bg-[var(--accent-soft)] hover:text-[var(--accent)]"
                        >
                          <span>打开</span>
                          <ArrowUpRight className="h-3 w-3" />
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          ) : (
            <div className="flex items-center gap-2.5 px-5 py-4 text-[12px] leading-relaxed text-[var(--text-muted)]">
              <MessageSquare className="h-4 w-4 shrink-0 opacity-65" />
              <span>
                目前没有运行中的 AI 对话，在电脑打开 Claude Code / Antigravity 或直接从手机新建即可
              </span>
            </div>
          )}

          {/* 历史可恢复会话折叠行 */}
          {resumableSessions.length > 0 && (
            <div className="border-t border-[var(--border)]">
              <button
                type="button"
                data-testid="remote-resumable-toggle-btn"
                aria-expanded={showResumableSessions}
                onClick={() => setShowResumableSessions((prev) => !prev)}
                className="flex w-full cursor-pointer items-center justify-between bg-[var(--bg-subtle)]/35 px-5 py-2.5 text-[12px] font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-subtle)]/75"
              >
                <span>查看历史可恢复会话 ({resumableSessions.length})</span>
                <ChevronDown
                  className={`h-3.5 w-3.5 text-[var(--text-muted)] transition-transform duration-150 ${
                    showResumableSessions ? "rotate-180" : ""
                  }`}
                />
              </button>

              {showResumableSessions && (
                <div className="max-h-56 divide-y divide-[var(--border)] overflow-y-auto border-t border-[var(--border)]">
                  {resumableSessions.map((session: MeshSessionBrief) => {
                    const clientName =
                      MESH_CLIENT_LABELS[session.client] ?? session.client;
                    const projectFolder = extractProjectFolderName(session.cwd);
                    return (
                      <div
                        key={session.session_id}
                        className="flex items-center justify-between gap-3 px-5 py-2.5 transition-colors hover:bg-[var(--bg-subtle)]/45"
                      >
                        <div className="flex min-w-0 items-center gap-2.5">
                          <span
                            className="h-1.5 w-1.5 shrink-0 rounded-full"
                            style={{ backgroundColor: "var(--text-muted)" }}
                          />
                          <div className="min-w-0">
                            <div className="flex min-w-0 items-center gap-1.5">
                              <span className="shrink-0 rounded bg-[var(--bg-subtle)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--text-secondary)]">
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
                                className="mt-0.5 truncate font-mono text-[10.5px] text-[var(--text-muted)]"
                                title={session.cwd}
                              >
                                {projectFolder}
                              </div>
                            )}
                          </div>
                        </div>

                        {!enterpriseBlocked && (
                          <button
                            type="button"
                            data-testid={`remote-session-open-${session.session_id}`}
                            aria-label={`在 Tako Hub 打开会话：${session.title}`}
                            title="在 Tako Hub 中查看或继续对话"
                            onClick={() => void handleOpenExternalUrl(hubUrl)}
                            className="inline-flex h-[24px] shrink-0 cursor-pointer items-center gap-0.5 whitespace-nowrap rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] px-2 text-[11px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent-border)] hover:bg-[var(--accent-soft)] hover:text-[var(--accent)]"
                          >
                            <span>打开</span>
                            <ArrowUpRight className="h-3 w-3" />
                          </button>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          )}
        </div>
      </section>

      {/* 板块 3：共享给手机的本地文档 */}
      <section className="flex flex-col gap-3" aria-label="共享给手机的本地文档">
        <div className="overflow-hidden rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)]">
          <div className="flex flex-wrap items-start justify-between gap-3 border-b border-[var(--border)] px-5 py-3.5">
            <div className="min-w-0 flex-1">
              <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                共享给手机的本地文档
              </h2>
              <p className="mt-0.5 text-[11.5px] leading-relaxed text-[var(--text-muted)]">
                仅索引 .md / .txt 供手机检索，原文件留在本机
              </p>
            </div>

            <div className="flex shrink-0 items-center gap-2 pt-0.5">
              {syncDirs.length > 0 && (
                <button
                  type="button"
                  data-testid="remote-sync-now-btn"
                  disabled={isBusySync || !state || enterpriseBlocked}
                  onClick={() => void handleSync()}
                  title="立即增量索引共享文件夹"
                  className="tako-btn-press inline-flex h-[28px] shrink-0 cursor-pointer items-center gap-1 whitespace-nowrap rounded-[7px] border border-[var(--accent-border)] bg-[var(--accent-soft)] px-2.5 text-[11.5px] font-medium text-[var(--accent)] transition-colors hover:bg-[var(--accent)] hover:text-[var(--on-accent)] disabled:opacity-50"
                >
                  <RefreshCw
                    className={`h-3 w-3 ${isBusySync ? "animate-spin" : ""}`}
                  />
                  <span>{isBusySync ? "同步中..." : "立即同步"}</span>
                </button>
              )}

              <button
                type="button"
                data-testid="remote-add-dir-btn"
                disabled={managingDir || !state || enterpriseBlocked}
                onClick={() => void handleAddDir()}
                className="tako-btn-press inline-flex h-[28px] shrink-0 cursor-pointer items-center gap-1 whitespace-nowrap rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 text-[11.5px] font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-subtle)] disabled:opacity-50"
              >
                <Plus className="h-3.5 w-3.5" />
                <span>添加文件夹</span>
              </button>
            </div>
          </div>

          {syncDirs.length === 0 ? (
            <div
              data-testid="remote-sync-dirs-empty"
              className="flex items-center gap-2.5 px-5 py-4 text-[12px] leading-relaxed text-[var(--text-muted)]"
            >
              <FolderOpen className="h-4 w-4 shrink-0 opacity-65" />
              <span>
                暂未共享本地目录，点击右上角「添加文件夹」即可让手机检索本机笔记或 docs
              </span>
            </div>
          ) : (
            <>
              <div className="divide-y divide-[var(--border)]">
                {syncDirs.map((dir) => {
                  const folderName = extractProjectFolderName(dir) || dir;
                  const shortPath = compactDisplayPath(dir);
                  return (
                    <div
                      key={dir}
                      className="flex items-center justify-between gap-3 px-5 py-3 transition-colors hover:bg-[var(--bg-subtle)]/45"
                    >
                      <div className="flex min-w-0 items-center gap-3">
                        <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)] text-[var(--text-secondary)]">
                          <FolderOpen className="h-4 w-4" />
                        </span>
                        <div className="min-w-0">
                          <div
                            className="truncate text-[13px] font-semibold text-[var(--text-primary)]"
                            title={folderName}
                          >
                            {folderName}
                          </div>
                          <div
                            className="mt-0.5 truncate font-mono text-[11px] text-[var(--text-muted)]"
                            title={dir}
                          >
                            {shortPath}
                          </div>
                        </div>
                      </div>

                      <button
                        type="button"
                        disabled={managingDir}
                        onClick={() => void handleRemoveDir(dir)}
                        aria-label={`移除文件夹 ${dir}`}
                        title="停止共享此文件夹"
                        className="inline-flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-[7px] text-[var(--text-muted)] transition-colors hover:bg-[var(--danger-soft)] hover:text-[var(--danger)] disabled:opacity-50"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  );
                })}
              </div>

              {/* 同步条数与上次同步时间紧凑摘要条 */}
              {(syncSources.length > 0 || state?.lastSyncAt) && (
                <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5 border-t border-[var(--border)] bg-[var(--bg-subtle)]/45 px-5 py-2.5 text-[11.5px] text-[var(--text-secondary)]">
                  <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                    {syncSources.length > 0 ? (
                      syncSources.map((source) => (
                        <span
                          key={source.id}
                          className="inline-flex items-center gap-1.5"
                          title={source.local_info}
                        >
                          <span
                            className="h-1.5 w-1.5 rounded-full"
                            style={{ backgroundColor: "var(--success)" }}
                          />
                          <span className="font-medium text-[var(--text-primary)]">
                            {source.name}
                          </span>
                          <span className="text-[var(--text-muted)]">
                            {source.count_text}
                          </span>
                        </span>
                      ))
                    ) : (
                      <span>已选 {syncDirs.length} 个文件夹</span>
                    )}
                  </div>
                  <span className="shrink-0 text-[11px] text-[var(--text-muted)] tabular-nums">
                    上次同步：{formatRelativeTime(state?.lastSyncAt)}
                  </span>
                </div>
              )}
            </>
          )}
        </div>

        {/* 底部简洁隐私摘要 + 开发者模式按需折叠元信息 */}
        <div className="flex flex-col gap-2 px-1">
          <div className="flex flex-wrap items-center justify-between gap-2 text-[11.5px] text-[var(--text-muted)]">
            <div className="flex items-center gap-1.5">
              <ShieldCheck className="h-3.5 w-3.5 shrink-0 text-[var(--success)]" />
              <span>端到端签名校验，所有代码与私密文件仅在本机运行，不托管源码</span>
            </div>
            {isDev && state && (
              <button
                type="button"
                data-testid="remote-dev-meta-toggle"
                aria-expanded={showDevMeta}
                onClick={() => setShowDevMeta((prev) => !prev)}
                className="inline-flex cursor-pointer items-center gap-1 rounded-[6px] px-1.5 py-0.5 text-[11px] text-[var(--text-muted)] transition-colors hover:bg-[var(--bg-subtle)] hover:text-[var(--text-secondary)]"
              >
                <span>调试信息</span>
                <ChevronDown
                  className={`h-3 w-3 transition-transform duration-150 ${
                    showDevMeta ? "rotate-180" : ""
                  }`}
                />
              </button>
            )}
          </div>

          {isDev && state && showDevMeta && (
            <div
              data-testid="remote-dev-meta"
              className="grid grid-cols-1 gap-x-4 gap-y-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 px-3.5 py-2.5 text-[11px] text-[var(--text-secondary)] sm:grid-cols-2"
            >
              <div className="flex min-w-0 items-center gap-1.5">
                <span className="shrink-0 text-[var(--text-muted)]">设备 ID:</span>
                <span className="truncate font-mono" title={state.deviceId}>
                  {state.deviceId || "-"}
                </span>
              </div>
              <div className="flex min-w-0 items-center gap-1.5">
                <span className="shrink-0 text-[var(--text-muted)]">Hub 地址:</span>
                <span className="truncate font-mono" title={hubUrl}>
                  {hubUrl}
                </span>
              </div>
              {state.defaultWorkspace && (
                <div className="flex min-w-0 items-center gap-1.5 sm:col-span-2">
                  <span className="shrink-0 text-[var(--text-muted)]">默认工作区:</span>
                  <span
                    className="truncate font-mono"
                    title={state.defaultWorkspace}
                  >
                    {compactDisplayPath(state.defaultWorkspace)}
                  </span>
                </div>
              )}
              {state.vectorEngineSummary && (
                <div className="flex min-w-0 items-center gap-1.5 sm:col-span-2">
                  <span className="shrink-0 text-[var(--text-muted)]">索引引擎:</span>
                  <span className="truncate" title={state.vectorEngineSummary}>
                    {state.vectorEngineSummary}
                  </span>
                </div>
              )}
            </div>
          )}
        </div>
      </section>
        </>
      )}
    </div>
  );
}
