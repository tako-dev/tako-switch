import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  AlertTriangle,
  Cloud,
  ExternalLink,
  Loader2,
  Play,
  RotateCcw,
  ShieldCheck,
  Square,
} from "lucide-react";
import {
  api,
  type SeatAlertPayload,
  type SeatStatusSnapshot,
} from "../lib/api";
import { StatusPill } from "./UiPrimitives";

interface AgySeatCardProps {
  installed: boolean;
  loggedIn: boolean;
  savedGatewayUrl?: string | null;
  takoBaseUrl: string;
  onSaveGatewayUrl?: (url: string) => Promise<void>;
  onOpenExternalUrl?: (url: string) => void;
}

export function AgySeatCard({
  installed,
  loggedIn,
  savedGatewayUrl,
  takoBaseUrl,
  onSaveGatewayUrl,
  onOpenExternalUrl,
}: AgySeatCardProps) {
  const [status, setStatus] = useState<SeatStatusSnapshot | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [clientKind, setClientKind] = useState<"hub" | "ide">("hub");
  const [restoreOnExit, setRestoreOnExit] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [alert, setAlert] = useState<SeatAlertPayload | null>(null);
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [gatewayDraft, setGatewayDraft] = useState(
    savedGatewayUrl || "https://seat.shiroha.tech",
  );

  useEffect(() => {
    setGatewayDraft(savedGatewayUrl || "https://seat.shiroha.tech");
  }, [savedGatewayUrl]);

  const refreshStatus = useCallback(async () => {
    try {
      const snap = await api.agySeatStatus();
      setStatus(snap);
      if (snap.lastAlert) {
        setAlert(snap.lastAlert);
      }
      if (snap.lease?.clientKind === "ide" || snap.lease?.clientKind === "hub") {
        setClientKind(snap.lease.clientKind);
      }
    } catch {
      // Browser preview / non-Tauri environment fallback
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refreshStatus();
  }, [refreshStatus, loggedIn]);

  useEffect(() => {
    let unlistenStatus: (() => void) | undefined;
    let unlistenAlert: (() => void) | undefined;
    let cancelled = false;

    void (async () => {
      try {
        const u1 = await listen<SeatStatusSnapshot>("agy-seat-status", (ev) => {
          if (!cancelled) setStatus(ev.payload);
        });
        const u2 = await listen<SeatAlertPayload>("agy-seat-alert", (ev) => {
          if (!cancelled) setAlert(ev.payload);
        });
        if (cancelled) {
          u1();
          u2();
        } else {
          unlistenStatus = u1;
          unlistenAlert = u2;
        }
      } catch {
        // Non-Tauri browser preview
      }
    })();

    return () => {
      cancelled = true;
      unlistenStatus?.();
      unlistenAlert?.();
    };
  }, []);

  const handleStart = async (launchApp: boolean) => {
    setBusy(true);
    setError(null);
    setNote(null);
    setAlert(null);
    try {
      const trimmedGw = gatewayDraft.trim();
      const snap = await api.agySeatStart({
        clientKind,
        launchApp,
        restoreOnExit,
        gatewayUrl: trimmedGw || null,
      });
      setStatus(snap);
      setNote(
        launchApp
          ? `已分配席位 ${snap.lease?.accountCode ?? ""}（槽位 #${snap.lease?.slotNo ?? 1}），正在拉起 Antigravity`
          : `本地席位桥已就绪（${snap.proxyUrl ?? ""}）`,
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleStop = async () => {
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const snap = await api.agySeatStop({
        releaseRemote: true,
        restorePersonal: restoreOnExit,
      });
      setStatus(snap);
      setAlert(null);
      setNote(
        restoreOnExit
          ? "已停止席位桥、归还云端席位并恢复个人登录态"
          : "已停止席位桥并归还云端席位",
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleRestorePersonal = async () => {
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const res = await api.agySeatRestorePersonal();
      await refreshStatus();
      if (res.restoredCli || res.restoredHub) {
        setNote("已无损恢复原有个人 Google 登录态");
      } else if (res.clearedPlaceholders > 0) {
        setNote(`已清理 ${res.clearedPlaceholders} 个云端席位占位凭证`);
      } else {
        setNote("当前无个人备份或占位凭证需要恢复");
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleSaveGateway = async () => {
    if (!onSaveGatewayUrl) return;
    setBusy(true);
    setError(null);
    try {
      await onSaveGatewayUrl(gatewayDraft.trim());
      await refreshStatus();
      setNote("已保存云端席位网关地址");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const running = status?.running ?? false;
  const lease = status?.lease ?? null;
  const pa = status?.personalAuth;
  const hasRecoverable = Boolean(
    pa && (pa.hasBackupCliToken || pa.hasBackupHubToken || pa.hasLivePlaceholder),
  );
  const canStart = installed && (loggedIn || Boolean(status?.hasTakoCredential));

  return (
    <div
      data-testid="agy-seat-card"
      className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] tako-panel-pad flex flex-col gap-3"
    >
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex items-start gap-3 min-w-0 flex-1">
          <div className="h-[34px] w-[34px] rounded-[10px] bg-[var(--accent)]/12 text-[var(--accent)] inline-flex items-center justify-center shrink-0">
            <Cloud className="h-[18px] w-[18px]" />
          </div>
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2 flex-wrap">
              <span className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                云端席位模式（企业共享账号）
              </span>
              {running && lease ? (
                <StatusPill tone="ok">
                  <span className="tako-live-dot mr-1.5" />
                  运行中 · 槽位 #{lease.slotNo}
                </StatusPill>
              ) : (
                <StatusPill tone="neutral">
                  {loading ? "检测中..." : "按需分配"}
                </StatusPill>
              )}
              {lease?.personalBackedUp && (
                <StatusPill tone="accent">
                  <ShieldCheck className="h-3 w-3 mr-1 inline" />
                  个人账号已备份
                </StatusPill>
              )}
            </div>
            <p className="text-[11.5px] text-[var(--text-secondary)] mt-0.5 leading-snug">
              通过 Tako 余额实时计量与防封隔离桥按需分配 Google 官方席位，不触碰个人账号且零真凭据落盘。
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0 flex-wrap">
          {!running ? (
            <button
              type="button"
              data-testid="agy-seat-start-btn"
              disabled={busy || !canStart}
              onClick={() => void handleStart(true)}
              className="h-8 px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50"
            >
              {busy ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Play className="h-3.5 w-3.5" />
              )}
              <span>{busy ? "分配席位中..." : "云端席位启动"}</span>
            </button>
          ) : (
            <>
              <button
                type="button"
                data-testid="agy-seat-relaunch-btn"
                disabled={busy || !installed}
                onClick={() => void handleStart(true)}
                className="h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/60 hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50"
              >
                <ExternalLink className="h-3.5 w-3.5" />
                <span>打开窗口</span>
              </button>
              <button
                type="button"
                data-testid="agy-seat-stop-btn"
                disabled={busy}
                onClick={() => void handleStop()}
                className="h-8 px-3 rounded-[8px] bg-[var(--danger)]/12 hover:bg-[var(--danger)]/20 text-[var(--danger)] text-[12px] font-semibold inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50"
              >
                {busy ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Square className="h-3 w-3 fill-current" />
                )}
                <span>停止并归还</span>
              </button>
            </>
          )}
        </div>
      </div>

      {/* Live Quota Exhausted / Reauth Alert */}
      {alert && (
        <div className="rounded-[9px] border border-[var(--danger)]/35 bg-[var(--danger)]/8 px-3 py-2 flex flex-wrap items-center justify-between gap-2 text-[12px]">
          <div className="flex items-center gap-2 text-[var(--danger)] min-w-0">
            <AlertTriangle className="h-4 w-4 shrink-0" />
            <span className="font-medium">
              {alert.event === "quota_exhausted"
                ? "Tako 余额不足已实时熔断（403），充值后即可继续对话。"
                : "席位租约已失效（401），请停止并重新获取席位。"}
            </span>
          </div>
          {alert.event === "quota_exhausted" && onOpenExternalUrl && (
            <button
              type="button"
              onClick={() => onOpenExternalUrl(takoBaseUrl || "https://tako.shiroha.tech")}
              className="h-7 px-2.5 rounded-[7px] bg-[var(--danger)] text-white text-[11.5px] font-semibold cursor-pointer shrink-0"
            >
              前往充值
            </button>
          )}
        </div>
      )}

      {/* Active Lease Telemetry Strip */}
      {running && lease && (
        <div className="rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 px-3 py-2 grid grid-cols-2 sm:grid-cols-4 gap-2 text-[11.5px]">
          <div>
            <div className="text-[var(--text-muted)]">分配账号</div>
            <div className="font-semibold text-[var(--text-primary)] truncate" title={lease.accountEmail}>
              {lease.accountCode}
            </div>
          </div>
          <div>
            <div className="text-[var(--text-muted)]">邮箱</div>
            <div className="font-medium text-[var(--text-primary)] truncate" title={lease.accountEmail}>
              {lease.accountEmail}
            </div>
          </div>
          <div>
            <div className="text-[var(--text-muted)]">剩余余额</div>
            <div className="font-semibold text-[var(--success)] tabular-nums">
              ¥{lease.remainCny.toFixed(2)}
            </div>
          </div>
          <div>
            <div className="text-[var(--text-muted)]">本地桥地址</div>
            <div className="font-mono text-[11px] text-[var(--text-secondary)] truncate">
              {status?.proxyUrl?.replace("http://", "") ?? "-"}
            </div>
          </div>
        </div>
      )}

      {/* Launch Options & Recovery Row */}
      <div className="flex flex-wrap items-center justify-between gap-2 pt-1 border-t border-[var(--border)]/60 text-[12px]">
        <div className="flex items-center gap-3 flex-wrap">
          <div className="inline-flex rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/50 p-0.5">
            {(["hub", "ide"] as const).map((k) => (
              <button
                key={k}
                type="button"
                disabled={busy || running}
                onClick={() => setClientKind(k)}
                className={`h-6 px-2.5 rounded-[6px] text-[11.5px] font-medium transition cursor-pointer disabled:opacity-60 ${
                  clientKind === k
                    ? "bg-[var(--bg-card)] text-[var(--text-primary)] shadow-xs"
                    : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
              >
                {k === "hub" ? "Hub 桌面端" : "IDE 编辑器"}
              </button>
            ))}
          </div>

          <label className="inline-flex items-center gap-1.5 text-[var(--text-secondary)] cursor-pointer select-none">
            <input
              type="checkbox"
              checked={restoreOnExit}
              onChange={(e) => setRestoreOnExit(e.target.checked)}
              className="rounded border-[var(--border)] accent-[var(--accent)]"
            />
            <span>停止时恢复原个人登录态</span>
          </label>
        </div>

        <div className="flex items-center gap-2.5">
          {!running && hasRecoverable && (
            <button
              type="button"
              data-testid="agy-seat-restore-btn"
              disabled={busy}
              onClick={() => void handleRestorePersonal()}
              className="text-[11.5px] font-medium text-[var(--accent)] hover:underline inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
            >
              <RotateCcw className="h-3 w-3" />
              <span>无损恢复个人账号</span>
            </button>
          )}
          <button
            type="button"
            onClick={() => setShowAdvanced((v) => !v)}
            className="text-[11.5px] text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"
          >
            {showAdvanced ? "收起网关设置" : "席位网关设置"}
          </button>
        </div>
      </div>

      {showAdvanced && (
        <div className="flex flex-wrap items-center gap-2 pt-1">
          <input
            type="text"
            value={gatewayDraft}
            onChange={(e) => setGatewayDraft(e.target.value)}
            placeholder="https://seat.shiroha.tech"
            className="flex-1 min-w-[200px] h-8 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/40 text-[12px] text-[var(--text-primary)] font-mono focus:outline-none focus:border-[var(--accent)]"
          />
          {onSaveGatewayUrl && (
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleSaveGateway()}
              className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] cursor-pointer disabled:opacity-50"
            >
              保存地址
            </button>
          )}
        </div>
      )}

      {!loggedIn && !status?.hasTakoCredential && (
        <div className="text-[11.5px] text-[var(--text-muted)]">
          请先在右上角登录 Tako 账号后即可一键使用云端席位。
        </div>
      )}
      {error && (
        <div className="text-[12px] text-[var(--danger)] break-words">
          {error}
        </div>
      )}
      {note && !error && (
        <div className="text-[12px] text-[var(--success)]">
          {note}
        </div>
      )}
    </div>
  );
}
