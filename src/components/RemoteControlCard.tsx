import { useCallback, useEffect, useRef, useState } from "react";
import { ChevronDown, Coffee, History, KeyRound, Loader2, OctagonX, ShieldCheck } from "lucide-react";
import {
  emergencyDisconnectRemote, formatRelativeTime, getRemoteControlStatus, setRemoteControlPrefs,
  type RemoteAuditEntry, type RemoteControlPrefsPayload, type RemoteControlStatus,
} from "../lib/remoteApi";
import { StatusPill, ToggleSwitch } from "./UiPrimitives";

export interface RemoteControlCardProps { remoteEnabled: boolean; online: boolean; }

const DEFAULT_STATUS: RemoteControlStatus = {
  keepAwake: true, keepAwakeActive: false, keepAwakeBackend: "none",
  remoteControlEnabled: false, remoteControlRequireConfirm: true,
  remoteControlHasPin: false, activeRemoteOps: 0, auditLog: [],
};

const METHOD_LABELS: Record<string, string> = {
  "device.health": "电脑体检", "device.screenshot": "轻量截屏", "device.switch_fix": "Switch 自愈",
  "device.exec": "受控命令", "remote.emergency_disconnect": "紧急断开",
};

const CONTROL_CHAR_RE = /[\u0000-\u001f\u007f-\u009f\u00ad\u200b-\u200f\u202a-\u202e\u2060-\u206f\ufeff]/;
const errorMessage = (err: unknown): string => (err instanceof Error ? err.message : String(err));

function formatAuditTime(tsMs: number): string {
  if (!Number.isFinite(tsMs) || tsMs <= 0) return "--";
  const d = new Date(tsMs);
  const p = (n: number) => String(n).padStart(2, "0");
  if (d.toDateString() === new Date().toDateString()) return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function riskBadgeMeta(riskLevel: string): { label: string; tone: "warn" | "accent" | "neutral" } {
  const lv = riskLevel.trim().toLowerCase();
  if (lv === "blocked") return { label: "黑名单", tone: "warn" };
  if (lv === "high" || lv === "high_risk" || lv === "critical") return { label: "高风险", tone: "warn" };
  if (lv === "standard") return { label: "修改类", tone: "accent" };
  return { label: "只读", tone: "neutral" };
}

function keepAwakePillMeta(
  status: RemoteControlStatus,
  remoteEnabled: boolean,
): { label: string; tone: "ok" | "warn" | "neutral"; dotColor: string } {
  if (!status.keepAwake) return { label: "已关闭", tone: "neutral", dotColor: "var(--text-muted)" };
  if (!remoteEnabled) return { label: "未开启手机协作时自动暂停", tone: "neutral", dotColor: "var(--text-muted)" };
  if (status.keepAwakeActive) return { label: "防休眠生效中", tone: "ok", dotColor: "var(--success)" };
  return { label: "防休眠待就绪", tone: "warn", dotColor: "var(--warning)" };
}

export function RemoteControlCard({ remoteEnabled, online }: RemoteControlCardProps) {
  const [status, setStatus] = useState<RemoteControlStatus>(DEFAULT_STATUS);
  const [saving, setSaving] = useState(false);
  const [disconnecting, setDisconnecting] = useState(false);
  const [pinInput, setPinInput] = useState("");
  const [showAudit, setShowAudit] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const mountedRef = useRef(true);
  const reqSeqRef = useRef(0);
  const pendingWritesRef = useRef(0);
  const noticeTimerRef = useRef<number | null>(null);
  const statusRef = useRef(status);
  statusRef.current = status;

  const showNotice = useCallback((msg: string) => {
    setNotice(msg);
    if (noticeTimerRef.current !== null) window.clearTimeout(noticeTimerRef.current);
    noticeTimerRef.current = window.setTimeout(() => {
      if (mountedRef.current) setNotice(null);
      noticeTimerRef.current = null;
    }, 3000);
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (noticeTimerRef.current !== null) { window.clearTimeout(noticeTimerRef.current); noticeTimerRef.current = null; }
    };
  }, []);

  const fetchStatus = useCallback(async (silent = false) => {
    if (silent && pendingWritesRef.current > 0) return;
    const seq = ++reqSeqRef.current;
    try {
      const next = await getRemoteControlStatus();
      if (!mountedRef.current || seq !== reqSeqRef.current) return;
      setStatus(next);
      if (!silent) setError(null);
    } catch (err) {
      if (mountedRef.current && seq === reqSeqRef.current && !silent) setError(errorMessage(err));
    }
  }, []);

  useEffect(() => {
    void fetchStatus(false);
    const timer = window.setInterval(() => void fetchStatus(true), 10_000);
    return () => window.clearInterval(timer);
  }, [fetchStatus, remoteEnabled, online]);

  const runMutation = useCallback(
    async (
      action: () => Promise<RemoteControlStatus>,
      setBusy: (v: boolean) => void,
      successMsg?: string,
    ): Promise<boolean> => {
      const seq = ++reqSeqRef.current;
      pendingWritesRef.current += 1;
      setBusy(true);
      setError(null);
      try {
        const next = await action();
        if (!mountedRef.current || seq !== reqSeqRef.current) return false;
        setStatus(next);
        if (successMsg) showNotice(successMsg);
        return true;
      } catch (err) {
        if (mountedRef.current && seq === reqSeqRef.current) setError(errorMessage(err));
        return false;
      } finally {
        pendingWritesRef.current = Math.max(0, pendingWritesRef.current - 1);
        if (mountedRef.current) setBusy(false);
      }
    },
    [showNotice],
  );

  const applyPrefs = useCallback(
    (patch: RemoteControlPrefsPayload, successMsg?: string) => {
      if (saving || disconnecting) return Promise.resolve(false);
      return runMutation(
        () => setRemoteControlPrefs(patch),
        setSaving,
        successMsg,
      );
    },
    [disconnecting, runMutation, saving],
  );

  const handleSetPin = async () => {
    const trimmed = pinInput.trim();
    const len = [...trimmed].length;
    if (len < 4 || len > 32 || CONTROL_CHAR_RE.test(pinInput)) {
      setError("本地远控安全口令须为 4~32 位可见字符");
      return;
    }
    if ((await applyPrefs({ newPin: trimmed }, "本地远控安全口令已设置（仅存摘要不回显）")) && mountedRef.current) {
      setPinInput("");
    }
  };

  const handleClearPin = async () => {
    if (!status.remoteControlHasPin) return;
    if ((await applyPrefs({ clearPin: true }, "已清除本地远控安全口令")) && mountedRef.current) {
      setPinInput("");
    }
  };

  const handleEmergencyDisconnect = async () => {
    if (disconnecting) return;
    if ((await runMutation(() => emergencyDisconnectRemote(), setDisconnecting, "已立即断开远程操控并中止在途操作")) && mountedRef.current) {
      setPinInput("");
    }
  };

  const awakePill = keepAwakePillMeta(status, remoteEnabled);
  const busy = saving || disconnecting;
  const auditEntries = [...status.auditLog].sort((a, b) => b.tsMs - a.tsMs);
  const showAuditRow = status.remoteControlEnabled || auditEntries.length > 0;

  return (
    <section
      aria-label="防休眠与远程操控"
      data-testid="remote-control-card"
      className="overflow-hidden rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)]"
    >
      {error && <div role="alert" className="border-b border-[var(--danger-border)] bg-[var(--danger-soft)] px-5 py-2 text-[11.5px] text-[var(--danger)]">{error}</div>}
      {notice && !error && <div role="status" className="border-b border-[var(--success-border)] bg-[var(--success-soft)] px-5 py-2 text-[11.5px] text-[var(--success)]">{notice}</div>}

      <div className="divide-y divide-[var(--border)]">
        {/* 区块 A · 持续在线防休眠 */}
        <div className="flex items-start justify-between gap-4 px-5 py-3.5">
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-2">
              <Coffee className="h-3.5 w-3.5 shrink-0 text-[var(--accent)]" />
              <span className="text-[13px] font-semibold text-[var(--text-primary)]">防休眠持续在线</span>
              <StatusPill tone={awakePill.tone}>
                <span className="h-1.5 w-1.5 rounded-full" style={{ backgroundColor: awakePill.dotColor }} />
                <span title={status.keepAwakeBackend || undefined}>{awakePill.label}</span>
              </StatusPill>
            </div>
            <p className="mt-1 text-[11.5px] leading-relaxed text-[var(--text-secondary)]">
              开启手机协作时自动阻止电脑休眠断网（屏幕可正常息屏省电），外出也能随时连上
            </p>
          </div>
          <div className="pt-0.5"><ToggleSwitch checked={status.keepAwake} disabled={busy} ariaLabel="防休眠持续在线" data-testid="remote-keep-awake-toggle" onChange={(keepAwake) => void applyPrefs({ keepAwake })} /></div>
        </div>

        {/* 区块 B · 允许远程接入与 AI 操控（默认关闭） */}
        <div className="px-5 py-3.5">
          <div className="flex items-start justify-between gap-4">
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-2">
                <ShieldCheck className="h-3.5 w-3.5 shrink-0 text-[var(--accent)]" />
                <span className="text-[13px] font-semibold text-[var(--text-primary)]">允许远程接入与 AI 操控</span>
                <StatusPill tone={status.remoteControlEnabled ? (status.activeRemoteOps > 0 ? "accent" : "ok") : "neutral"}>
                  {status.remoteControlEnabled ? (status.activeRemoteOps > 0 ? `操控中 · ${status.activeRemoteOps}` : "已开启") : "默认关闭"}
                </StatusPill>
                {status.remoteControlEnabled && !online && (
                  <span className="text-[11px] text-[var(--text-muted)]">
                    {remoteEnabled ? "当前离线，连线后生效" : "开启手机远程连接后生效"}
                  </span>
                )}
              </div>
              <p className="mt-1 text-[11.5px] leading-relaxed text-[var(--text-secondary)]">
                开启后，你可以用手机/网页或 Super Agent 查看电脑卡顿诊断、轻量截屏、一键修复 Switch 或执行受控命令；所有指令均经 HMAC-SHA256 加密签名与防重放校验
              </p>
            </div>
            <div className="pt-0.5"><ToggleSwitch checked={status.remoteControlEnabled} disabled={busy} ariaLabel="允许远程接入与 AI 操控" data-testid="remote-control-enabled-toggle" onChange={(remoteControlEnabled) => void applyPrefs({ remoteControlEnabled })} /></div>
          </div>

          {status.remoteControlEnabled && (
            <div data-testid="remote-control-expanded" className="mt-3.5 flex flex-col gap-3 rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 p-3.5">
              <div className="flex items-center justify-between gap-3">
                <div className="min-w-0">
                  <div className="text-[12.5px] font-medium text-[var(--text-primary)]">执行修改类命令前需二次确认</div>
                  <div className="mt-0.5 text-[11px] text-[var(--text-muted)]">只读诊断直接放行；改文件或执行修改类高危命令前必须先显式确认</div>
                </div>
                <ToggleSwitch checked={status.remoteControlRequireConfirm} disabled={busy} ariaLabel="执行修改类命令前需二次确认" data-testid="remote-control-confirm-toggle" onChange={(remoteControlRequireConfirm) => void applyPrefs({ remoteControlRequireConfirm })} />
              </div>

              <div className="border-t border-[var(--border)] pt-3">
                <div className="flex flex-wrap items-center gap-2">
                  <KeyRound className="h-3.5 w-3.5 shrink-0 text-[var(--text-secondary)]" />
                  <span className="text-[12.5px] font-medium text-[var(--text-primary)]">本地远控安全口令（执行高危命令必需）</span>
                  <StatusPill tone={status.remoteControlHasPin ? "ok" : "neutral"}>
                    {status.remoteControlHasPin ? "已设本地口令" : "未设置"}
                  </StatusPill>
                </div>
                <div className="mt-2 flex flex-wrap items-center gap-2">
                  <input
                    type="password" value={pinInput} minLength={4} maxLength={32} autoComplete="new-password" disabled={busy}
                    data-testid="remote-control-pin-input" aria-label="本地远控安全口令" placeholder="输入 4~32 位口令（仅写不回显）"
                    onChange={(e) => setPinInput(e.target.value)}
                    onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); void handleSetPin(); } }}
                    className="h-[30px] min-w-[180px] flex-1 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 text-[12px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--accent)] focus:outline-none disabled:opacity-50"
                  />
                  <button type="button" data-testid="remote-control-set-pin-btn" disabled={busy || pinInput.trim().length === 0} onClick={() => void handleSetPin()} className="tako-btn-press inline-flex h-[30px] shrink-0 cursor-pointer items-center rounded-[7px] bg-[var(--accent)] px-3 text-[12px] font-medium text-[var(--on-accent)] transition-colors hover:bg-[var(--accent-hover)] disabled:cursor-not-allowed disabled:opacity-50">
                    设置口令
                  </button>
                  <button type="button" data-testid="remote-control-clear-pin-btn" disabled={busy || !status.remoteControlHasPin} onClick={() => void handleClearPin()} className="tako-btn-press inline-flex h-[30px] shrink-0 cursor-pointer items-center rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 text-[12px] font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-subtle)] hover:text-[var(--text-primary)] disabled:cursor-not-allowed disabled:opacity-50">
                    清除口令
                  </button>
                </div>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2.5 border-t border-[var(--border)] pt-3">
                <span className="text-[11.5px] text-[var(--text-secondary)]">遇异常可一键关闭远控开关并打断当前在途操作</span>
                <button type="button" data-testid="remote-control-emergency-btn" disabled={busy} onClick={() => void handleEmergencyDisconnect()} className="tako-btn-press inline-flex h-[32px] shrink-0 cursor-pointer items-center gap-1.5 whitespace-nowrap rounded-[8px] border border-[var(--danger)] bg-[var(--danger)] px-3.5 text-[12px] font-semibold text-white transition-opacity hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-55">
                  {disconnecting ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <OctagonX className="h-3.5 w-3.5" />}
                  <span>立即紧急断开远控</span>
                </button>
              </div>
            </div>
          )}

          {showAuditRow && (
            <div className="mt-3 overflow-hidden rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)]/35">
              <button type="button" data-testid="remote-control-audit-toggle" aria-expanded={showAudit} onClick={() => setShowAudit((prev) => !prev)} className="flex w-full cursor-pointer items-center justify-between px-3.5 py-2 text-[12px] font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-subtle)]/75">
                <span className="inline-flex items-center gap-1.5">
                  <History className="h-3.5 w-3.5 text-[var(--text-muted)]" />
                  <span>最近远程操作审计日志</span>
                  <span className="rounded-full bg-[var(--bg-card)] px-1.5 py-0.5 text-[10.5px] tabular-nums text-[var(--text-muted)]">{auditEntries.length}</span>
                </span>
                <ChevronDown className={`h-3.5 w-3.5 text-[var(--text-muted)] transition-transform duration-150 ${showAudit ? "rotate-180" : ""}`} />
              </button>

              {showAudit && (
                <div data-testid="remote-control-audit-list" className="max-h-48 divide-y divide-[var(--border)] overflow-y-auto border-t border-[var(--border)] bg-[var(--bg-card)]">
                  {auditEntries.length === 0 ? (
                    <div className="px-3.5 py-3 text-center text-[11.5px] text-[var(--text-muted)]">暂无远程操控记录</div>
                  ) : (
                    auditEntries.map((entry: RemoteAuditEntry) => {
                      const risk = riskBadgeMeta(entry.riskLevel);
                      return (
                        <div key={entry.id} className="flex items-center justify-between gap-2.5 px-3.5 py-2 text-[11.5px]">
                          <div className="flex min-w-0 flex-1 items-center gap-1.5">
                            <span className="shrink-0 font-mono text-[10.5px] tabular-nums text-[var(--text-muted)]" title={formatRelativeTime(entry.tsMs)}>{formatAuditTime(entry.tsMs)}</span>
                            <span className="shrink-0 font-medium text-[var(--text-primary)]" title={entry.method}>{METHOD_LABELS[entry.method] ?? (entry.method || "远程操作")}</span>
                            {entry.summary && <span className="min-w-0 truncate text-[var(--text-secondary)]" title={entry.summary}>{entry.summary}</span>}
                          </div>
                          <div className="flex shrink-0 items-center gap-1.5">
                            <StatusPill tone={risk.tone}>{risk.label}</StatusPill>
                            <span className={`rounded-full px-2 py-0.5 text-[10.5px] font-semibold ${entry.ok ? "bg-[var(--success-soft)] text-[var(--success)]" : "bg-[var(--danger-soft)] text-[var(--danger)]"}`}>
                              {entry.ok ? "成功" : "已拦截"}
                            </span>
                          </div>
                        </div>
                      );
                    })
                  )}
                </div>
              )}
            </div>
          )}
        </div>
      </div>
    </section>
  );
}
