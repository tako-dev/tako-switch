import { useCallback, useEffect, useRef, useState } from "react";
import { ChevronRight, ExternalLink, RefreshCw, Smartphone } from "lucide-react";
import { api } from "../lib/api";
import {
  buildRemoteAuthorizeUrl,
  formatRelativeTime,
  getCachedRemoteState,
  isRemoteStateStaleError,
  refreshRemoteState,
  setRemotePrefs,
  subscribeRemoteState,
  type RemoteDeviceState,
} from "../lib/remoteApi";
import { ToggleSwitch } from "./UiPrimitives";

export interface RemoteSyncStripProps {
  onOpenManage: () => void;
  refreshNonce?: number;
  onNotify?: (message: string) => void;
  onAccessRevoked?: () => void;
}

function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function RemoteSyncStrip({
  onOpenManage,
  refreshNonce,
  onNotify,
  onAccessRevoked,
}: RemoteSyncStripProps) {
  const [state, setState] = useState<RemoteDeviceState | null>(() =>
    getCachedRemoteState(),
  );
  const [loadError, setLoadError] = useState<string | null>(null);
  const [toggleError, setToggleError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [retrying, setRetrying] = useState(false);
  const mountedRef = useRef(true);
  const seqRef = useRef(0);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    return subscribeRemoteState((next) => {
      if (!mountedRef.current) return;
      if (!next) {
        setState(null);
        return;
      }
      if (!next.hubAllowed) {
        onAccessRevoked?.();
        return;
      }
      setState(next);
      setLoadError(null);
    });
  }, [onAccessRevoked]);

  const refresh = useCallback(async (manual = false) => {
    const seq = ++seqRef.current;
    if (manual && mountedRef.current) setRetrying(true);
    try {
      const next = await refreshRemoteState({
        force: manual,
        silent: !manual,
      });
      if (!mountedRef.current || seq !== seqRef.current) return;
      if (!next.hubAllowed) {
        onAccessRevoked?.();
        return;
      }
      setState(next);
      setLoadError(null);
    } catch (err) {
      if (isRemoteStateStaleError(err)) return;
      if (!mountedRef.current || seq !== seqRef.current) return;
      setLoadError(errorMessage(err));
    } finally {
      if (manual && mountedRef.current) setRetrying(false);
    }
  }, [onAccessRevoked]);

  useEffect(() => {
    void refresh(false);
    const timer = window.setInterval(() => {
      void refresh(false);
    }, 15_000);
    return () => {
      window.clearInterval(timer);
    };
  }, [refresh, refreshNonce]);

  const handleToggle = async (nextEnabled: boolean) => {
    if (!state || saving || state.bindStatus === "enterprise_not_supported") {
      return;
    }
    const seq = ++seqRef.current;
    setSaving(true);
    setToggleError(null);
    try {
      const updated = await setRemotePrefs(nextEnabled, state.requireConfirm);
      if (!mountedRef.current || seq !== seqRef.current) return;
      if (!updated.hubAllowed) {
        onAccessRevoked?.();
        return;
      }
      setState(updated);
      setLoadError(null);
    } catch (err) {
      const msg = errorMessage(err);
      if (!mountedRef.current || seq !== seqRef.current) return;
      const hint = `切换手机协同失败：${msg}`;
      setToggleError(hint);
      onNotify?.(hint);
    } finally {
      if (mountedRef.current) setSaving(false);
    }
  };

  const pendingApprovalTasks =
    state?.activeTasks.filter((t) => t.status === "awaiting_approval").length ??
    0;
  const needsAuthorize = state?.bindStatus === "pending_approval";
  const enterpriseBlocked = state?.bindStatus === "enterprise_not_supported";
  const revoked = state?.bindStatus === "revoked";
  const hasLoadFailure = Boolean(loadError && !state);
  const hasHighlight =
    pendingApprovalTasks > 0 || needsAuthorize || hasLoadFailure || revoked;

  const badgeText = hasLoadFailure
    ? "状态异常"
    : !state
      ? "读取中"
      : enterpriseBlocked
        ? "不支持"
        : revoked
          ? "已吊销"
          : pendingApprovalTasks > 0
            ? `待确认 ${pendingApprovalTasks}`
            : needsAuthorize
              ? "待网页/手机授权"
              : !state.remoteEnabled
                ? "已关闭"
                : state.online
                  ? "已连接"
                  : "待连接";

  const badgeClass =
    hasLoadFailure || revoked
      ? "bg-[var(--danger-soft)] text-[var(--danger)]"
      : pendingApprovalTasks > 0 || needsAuthorize
        ? "bg-[var(--warning-soft)] text-[var(--warning)]"
        : enterpriseBlocked
          ? "bg-[var(--system-soft)] text-[var(--system)]"
          : state?.remoteEnabled && state.online
            ? "bg-[var(--success-soft)] text-[var(--success)]"
            : state?.remoteEnabled
              ? "bg-[var(--bg-card)] text-[var(--text-secondary)]"
              : "bg-[var(--bg-card)] text-[var(--text-muted)]";

  const syncSummary = hasLoadFailure
    ? loadError || "无法读取手机协同状态"
    : !state
      ? "同账号自动直连 · 原件仅留本机"
      : enterpriseBlocked
        ? "企业账号暂不支持手机协同"
        : revoked
          ? "该设备已在手机端吊销，请重新开启绑定"
          : pendingApprovalTasks > 0
            ? "手机端有待确认的本机修改"
            : needsAuthorize
              ? "请在网页工作台或手机端点一次授权"
              : state.syncSources.length > 0
                ? state.syncSources
                    .slice(0, 2)
                    .map((s) => `${s.name} ${formatRelativeTime(s.last_sync_at)}`)
                    .join(" / ")
                : "同账号自动直连 · 原件仅留本机";

  const inlineNotice = toggleError || (loadError && state ? loadError : null);

  return (
    <section
      data-testid="simple-remote-strip"
      aria-label="手机协同"
      className={`rounded-[10px] border px-3 py-2 flex flex-col gap-1.5 min-w-0 transition-colors ${
        hasHighlight
          ? hasLoadFailure || revoked
            ? "border-[var(--danger-border)] bg-[var(--danger-soft)]/55"
            : "border-[var(--accent-border)] bg-[var(--accent-soft)]/45 hover:border-[var(--accent)]"
          : "border-[var(--border)]/80 bg-[var(--bg-subtle)]/75 hover:border-[var(--border-strong)]"
      }`}
    >
      <div className="flex flex-wrap items-center justify-between gap-2 min-w-0">
        <div className="flex items-center gap-2 min-w-0 flex-1">
          <Smartphone
            className="h-3.5 w-3.5 text-[var(--accent)] shrink-0"
            strokeWidth={1.9}
          />
          <span className="text-[12px] font-medium text-[var(--text-primary)] shrink-0">
            手机协同
          </span>
          <span
            className={`text-[10.5px] font-semibold px-1.5 py-0.5 rounded tabular-nums shrink-0 ${badgeClass}`}
          >
            {badgeText}
          </span>
          <span
            className="hidden min-[560px]:inline text-[11.5px] text-[var(--text-muted)] truncate"
            title={syncSummary}
          >
            · {syncSummary}
          </span>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {needsAuthorize && !hasLoadFailure && (
            <button
              type="button"
              data-testid="simple-remote-authorize-web-btn"
              onClick={() =>
                void api.openUrl(buildRemoteAuthorizeUrl(state?.baseUrl))
              }
              className="tako-btn-press h-6 px-2 rounded-[6px] border border-[var(--accent-border)] bg-[var(--bg-card)] text-[11px] font-medium text-[var(--accent)] hover:bg-[var(--accent-soft)] inline-flex items-center gap-1 cursor-pointer whitespace-nowrap shrink-0"
            >
              <span>打开网页授权</span>
              <ExternalLink className="h-3 w-3" />
            </button>
          )}
          {hasLoadFailure ? (
            <button
              type="button"
              data-testid="simple-remote-retry-btn"
              disabled={retrying}
              onClick={() => void refresh(true)}
              className="tako-btn-press h-6 px-2 rounded-[6px] border border-[var(--danger-border)] bg-[var(--bg-card)] text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center gap-1 disabled:opacity-50 cursor-pointer whitespace-nowrap shrink-0"
            >
              <RefreshCw
                className={`h-3 w-3 ${retrying ? "animate-spin" : ""}`}
              />
              <span>{retrying ? "重试中" : "重试"}</span>
            </button>
          ) : (
            <ToggleSwitch
              checked={Boolean(state?.remoteEnabled)}
              disabled={saving || !state || enterpriseBlocked}
              onChange={(next) => void handleToggle(next)}
              ariaLabel="一键开关手机协同"
              data-testid="simple-remote-toggle"
            />
          )}
          <button
            type="button"
            data-testid="simple-open-remote-btn"
            onClick={onOpenManage}
            className="tako-btn-press h-6 min-w-[82px] justify-end px-2 rounded-[6px] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-card)] inline-flex items-center gap-0.5 transition-colors cursor-pointer whitespace-nowrap shrink-0"
          >
            <span>管理</span>
            <ChevronRight className="h-3.5 w-3.5 text-[var(--text-muted)]" />
          </button>
        </div>
      </div>

      {inlineNotice && (
        <div
          role="alert"
          data-testid="simple-remote-error"
          className="flex items-center justify-between gap-2 text-[11px] text-[var(--danger)]"
        >
          <span className="min-w-0 truncate" title={inlineNotice}>
            {inlineNotice}
          </span>
          <button
            type="button"
            onClick={() => {
              setToggleError(null);
              void refresh(true);
            }}
            className="shrink-0 text-[11px] font-medium underline underline-offset-2 cursor-pointer"
          >
            刷新
          </button>
        </div>
      )}
    </section>
  );
}
