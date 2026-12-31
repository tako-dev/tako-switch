import { Laptop, Server } from "lucide-react";
import {
  clampPct,
  formatExpiryDate,
  formatResetShort,
  maskAccountCode,
} from "./cloud-seat-format";
import { ModelFamilyIcon } from "./ModelIcons";
import type {
  CloudSeatAssignedAccount,
  CloudSeatBoundDevice,
  CloudSeatCombinedQuota,
} from "../lib/api";

function DualTrackBarRow({
  label,
  pct,
  known,
  resetText,
  accentColor,
}: {
  label: string;
  pct: number | null | undefined;
  known: boolean;
  resetText: string | null;
  accentColor: "gemini" | "claude";
}) {
  const safe = clampPct(pct);
  const rounded = Math.round(safe);
  const barStyle =
    accentColor === "claude"
      ? { width: known ? `${safe}%` : "0%", backgroundColor: "#8B5CF6" }
      : { width: known ? `${safe}%` : "0%" };
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-baseline justify-between gap-2 tabular-nums">
        <div className="flex items-baseline gap-2">
          <span className="text-[12px] font-medium text-[var(--text-secondary)]">
            {label}
          </span>
          <span className="text-[18px] font-extrabold leading-none text-[var(--text-primary)]">
            {known ? `${rounded}%` : "--"}
          </span>
        </div>
        <span
          className={`text-[11px] font-medium ${
            accentColor === "gemini" ? "text-[var(--success)]" : ""
          }`}
          style={accentColor === "claude" ? { color: "#8B5CF6" } : undefined}
        >
          {resetText || "实时同步"}
        </span>
      </div>
      <div className="h-2 w-full rounded-full bg-[var(--bg-pill)] overflow-hidden">
        <span
          data-quota-bar={accentColor}
          data-quota-pct={known ? String(rounded) : ""}
          className={`block h-full rounded-full transition-all duration-300 ${
            accentColor === "gemini" ? "bg-[var(--success)]" : ""
          }`}
          style={barStyle}
        />
      </div>
    </div>
  );
}

function is5hCappedByWeekly(
  pct5h: number | null | undefined,
  pct7d: number | null | undefined,
  raw5hIso: string | undefined,
  raw7dIso: string | undefined,
): boolean {
  if (typeof pct5h !== "number" || typeof pct7d !== "number" || pct7d >= 99.5) return false;
  if (Math.abs(pct5h - pct7d) > 0.2 || !raw5hIso || !raw7dIso) return false;
  if (raw5hIso.trim() !== raw7dIso.trim()) return false;
  const ms = Date.parse(raw5hIso);
  return Number.isFinite(ms) && ms - Date.now() > 6 * 3600 * 1000;
}

export function DualTrackQuotaGrid({
  combinedQuota,
  fallback5hPct,
  fallback7dPct,
}: {
  combinedQuota: CloudSeatCombinedQuota | null;
  fallback5hPct: number;
  fallback7dPct: number;
}) {
  const gemini5hPct =
    combinedQuota?.geminiUsable5hPct ?? combinedQuota?.myUsable5hPct ?? fallback5hPct;
  const gemini7dPct =
    combinedQuota?.geminiUsable7dPct ?? combinedQuota?.myUsable7dPct ?? fallback7dPct;
  const rawGem5hReset = formatResetShort(combinedQuota?.next5hResetAt);
  const gemini7dReset = formatResetShort(combinedQuota?.next7dResetAt);
  const gemini5hCapped = is5hCappedByWeekly(
    gemini5hPct,
    gemini7dPct,
    combinedQuota?.next5hResetAt,
    combinedQuota?.next7dResetAt,
  );
  const gemini5hReset =
    gemini5hCapped && rawGem5hReset ? `受本周余量封顶 · ${rawGem5hReset}` : rawGem5hReset;

  const hasClaude5h =
    combinedQuota?.claudeUsable5hPct != null && combinedQuota.claudeUsable5hPct >= 0;
  const hasClaude7d =
    combinedQuota?.claudeUsable7dPct != null && combinedQuota.claudeUsable7dPct >= 0;
  const hasClaudeQuota = Boolean(combinedQuota?.quotaKnown && (hasClaude5h || hasClaude7d));
  const rawCla5hIso = combinedQuota?.claude5hResetAt || combinedQuota?.next5hResetAt;
  const rawCla7dIso = combinedQuota?.claude7dResetAt || combinedQuota?.next7dResetAt;
  const rawCla5hReset = formatResetShort(rawCla5hIso);
  const claude7dReset = formatResetShort(rawCla7dIso);
  const claude5hCapped = is5hCappedByWeekly(
    combinedQuota?.claudeUsable5hPct,
    combinedQuota?.claudeUsable7dPct,
    rawCla5hIso,
    rawCla7dIso,
  );
  const claude5hReset =
    claude5hCapped && rawCla5hReset ? `受本周余量封顶 · ${rawCla5hReset}` : rawCla5hReset;

  return (
    <section className="grid grid-cols-1 md:grid-cols-2 gap-3">
      {/* Gemini Track */}
      <div
        data-testid="cloud-seats-track-gemini"
        className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-3 flex flex-col justify-between gap-2.5"
      >
        <div className="flex flex-wrap items-center justify-between gap-2 pb-2 border-b border-[var(--border)]">
          <div className="flex items-center gap-2">
            <ModelFamilyIcon family="Gemini" size="sm" />
            <span className="text-[13px] font-semibold text-[var(--text-primary)]">Gemini 轨</span>
            <span className="text-[11px] text-[var(--text-muted)]">Gemini 4 · Neon · Helium</span>
          </div>
          <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded bg-[var(--success-soft)] text-[var(--success)]">
            按席位折算 100%
          </span>
        </div>

        {combinedQuota?.quotaKnown ? (
          <div className="flex flex-col gap-2.5">
            <DualTrackBarRow
              label="5 小时窗口"
              pct={gemini5hPct}
              known
              resetText={gemini5hReset}
              accentColor="gemini"
            />
            <DualTrackBarRow
              label="本周窗口"
              pct={gemini7dPct}
              known
              resetText={gemini7dReset}
              accentColor="gemini"
            />
          </div>
        ) : (
          <div className="py-4 text-center text-[12px] text-[var(--text-muted)]">
            正在同步云端节点 Gemini 实时余量…
          </div>
        )}
      </div>

      {/* Claude Independent Track (3P) */}
      <div
        data-testid="cloud-seats-track-claude"
        className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-3 flex flex-col justify-between gap-2.5"
      >
        <div className="flex flex-wrap items-center justify-between gap-2 pb-2 border-b border-[var(--border)]">
          <div className="flex items-center gap-2">
            <ModelFamilyIcon family="Claude" size="sm" />
            <span className="text-[13px] font-semibold text-[var(--text-primary)]">
              Claude 独立轨 (3P)
            </span>
            <span className="text-[11px] text-[var(--text-muted)]">Claude Opus · Sonnet</span>
          </div>
          <span
            className="text-[10.5px] font-medium px-1.5 py-0.5 rounded"
            style={{ backgroundColor: "rgba(139, 92, 246, 0.14)", color: "#8B5CF6" }}
          >
            独立 3P 额度池
          </span>
        </div>

        {hasClaudeQuota ? (
          <div className="flex flex-col gap-2.5">
            <DualTrackBarRow
              label="5 小时窗口"
              pct={combinedQuota?.claudeUsable5hPct}
              known={hasClaude5h}
              resetText={claude5hReset}
              accentColor="claude"
            />
            <DualTrackBarRow
              label="本周窗口"
              pct={combinedQuota?.claudeUsable7dPct}
              known={hasClaude7d}
              resetText={claude7dReset}
              accentColor="claude"
            />
          </div>
        ) : (
          <div className="flex-1 rounded-[10px] border border-dashed border-[var(--border-strong)] bg-[var(--bg-subtle)]/55 px-3 py-3 flex flex-col justify-center items-center text-center gap-1">
            <span className="text-[12px] font-semibold" style={{ color: "#8B5CF6" }}>
              双轨独立计量 · 随调用实时同步
            </span>
            <p className="text-[11px] text-[var(--text-muted)]">
              独立 5 小时与周额度池，与 Gemini 轨互不挤占。
            </p>
          </div>
        )}
      </div>
    </section>
  );
}

export function AssignedNodesCard({
  assignedAccounts,
}: {
  assignedAccounts: CloudSeatAssignedAccount[];
}) {
  if (assignedAccounts.length === 0) return null;
  return (
    <section
      data-testid="cloud-seats-assigned-nodes"
      className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden"
    >
      <div className="px-[var(--density-card-px)] py-2 flex flex-wrap items-baseline justify-between gap-2 border-b border-[var(--border)]">
        <h2 className="text-[13px] font-semibold text-[var(--text-primary)]">
          已分配云端节点 ({assignedAccounts.length})
        </h2>
        <span className="text-[11px] text-[var(--text-muted)]">
          自动分配 · 耗尽无感热切
        </span>
      </div>
      <div className="divide-y divide-[var(--border)]">
        {assignedAccounts.map((acc) => {
          const maskedTag = maskAccountCode(acc.accountTag);
          const gem5h = acc.geminiUsable5hPct ?? acc.myUsable5hPct;
          const gem7d = acc.geminiUsable7dPct ?? acc.myUsable7dPct;
          const accHasCl5h = acc.claudeUsable5hPct != null && acc.claudeUsable5hPct >= 0;
          const accHasCl7d = acc.claudeUsable7dPct != null && acc.claudeUsable7dPct >= 0;
          return (
            <div
              key={`${acc.index}-${maskedTag}`}
              className="px-[var(--density-card-px)] py-2 flex flex-wrap items-center justify-between gap-3 text-[12px]"
            >
              <div className="flex items-center gap-2 flex-wrap min-w-0">
                <Server className="h-3.5 w-3.5 text-[var(--text-secondary)] shrink-0" />
                <code className="text-[12px] font-semibold text-[var(--text-primary)] font-mono">
                  {maskedTag}
                </code>
                <span className="px-1.5 py-0.5 rounded text-[10.5px] font-semibold bg-[var(--success-soft)] text-[var(--success)] border border-[var(--success-border)]">
                  {acc.assignedSeats} 席{acc.exclusive ? " · 独享" : ""}
                </span>
                {acc.inUse && (
                  <span className="px-1.5 py-0.5 rounded text-[10.5px] font-semibold bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent-border)]">
                    ★ 使用中
                  </span>
                )}
              </div>
              <div className="flex flex-wrap items-center gap-3 text-[11.5px] tabular-nums text-[var(--text-secondary)]">
                <span>
                  Gemini 5h / 周:{" "}
                  <strong className="text-[var(--text-primary)]">
                    {acc.quotaKnown ? `${Math.round(gem5h)}% / ${Math.round(gem7d)}%` : "-- / --"}
                  </strong>
                </span>
                <span className="text-[var(--border-strong)]">|</span>
                <span>
                  Claude 5h / 周:{" "}
                  <strong style={{ color: accHasCl5h || accHasCl7d ? "#8B5CF6" : undefined }}>
                    {acc.quotaKnown && (accHasCl5h || accHasCl7d)
                      ? `${accHasCl5h ? `${Math.round(acc.claudeUsable5hPct!)}%` : "--"} / ${
                          accHasCl7d ? `${Math.round(acc.claudeUsable7dPct!)}%` : "--"
                        }`
                      : "实时同步"}
                  </strong>
                </span>
              </div>
            </div>
          );
        })}
      </div>
    </section>
  );
}

export function BoundDevicesCard({
  boundDevices,
  devicesUsedActive,
  devicesLimit,
  totalPurchasedSeats,
  unbindsRemaining,
  canUnbind,
  deviceCycleUnlockAt,
  onOpenWeb,
}: {
  boundDevices: CloudSeatBoundDevice[];
  devicesUsedActive: number;
  devicesLimit: number;
  totalPurchasedSeats: number;
  unbindsRemaining: number;
  canUnbind: boolean;
  deviceCycleUnlockAt?: string;
  onOpenWeb?: () => void;
}) {
  const atLimit = devicesUsedActive >= devicesLimit;
  const fallbackUnlockRaw =
    deviceCycleUnlockAt || boundDevices.find((d) => d.lockedUntil)?.lockedUntil;
  const cycleUnlockDate = fallbackUnlockRaw ? formatExpiryDate(fallbackUnlockRaw) : null;

  return (
    <section
      data-testid="cloud-seats-bound-devices"
      className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden"
    >
      <div className="px-[var(--density-card-px)] py-2 flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border)]">
        <div className="flex items-baseline gap-1.5">
          <h2 className="text-[13px] font-semibold text-[var(--text-primary)]">
            已绑定设备
          </h2>
          <span className="text-[12px] font-semibold text-[var(--text-secondary)] tabular-nums">
            {devicesUsedActive} / {devicesLimit} 台
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-2 text-[11px] text-[var(--text-muted)] tabular-nums">
          <span>
            {totalPurchasedSeats > 0
              ? canUnbind
                ? `本月剩余 ${unbindsRemaining}/1 次换绑`
                : `本月剩余 0/1 次换绑${cycleUnlockDate ? `（${cycleUnlockDate} 恢复）` : ""}`
              : "每月可换绑 1 次"}
            {" · 同机多开算 1 台"}
          </span>
          {atLimit && canUnbind && onOpenWeb && (
            <button
              type="button"
              onClick={onOpenWeb}
              className="text-[11px] font-semibold text-[var(--accent)] hover:underline cursor-pointer"
            >
              前往主站换绑 →
            </button>
          )}
        </div>
      </div>

      {boundDevices.length === 0 ? (
        <div className="px-[var(--density-card-px)] py-2.5 text-[11.5px] text-[var(--text-muted)]">
          启动坐席后自动按本机硬件指纹绑定，同机多开仅占 1 台。
        </div>
      ) : (
        <div className="divide-y divide-[var(--border)]">
          {boundDevices.map((dev) => {
            const devUnlockDate = formatExpiryDate(dev.lockedUntil || deviceCycleUnlockAt);
            return (
              <div
                key={dev.deviceTag}
                className="px-[var(--density-card-px)] py-2 flex flex-wrap items-center justify-between gap-2 text-[12px]"
              >
                <div className="flex items-center gap-2 min-w-0">
                  <Laptop className="h-3.5 w-3.5 text-[var(--text-secondary)] shrink-0" />
                  <span className="font-semibold text-[var(--text-primary)] truncate">
                    {dev.deviceName || "云端坐席终端"}
                  </span>
                  <code className="text-[11px] text-[var(--text-muted)] font-mono">
                    · {dev.deviceTag}
                  </code>
                  <span className="text-[11px] text-[var(--text-muted)]">
                    {dev.deviceOsVersion || dev.deviceOs}
                  </span>
                </div>
                <div className="flex items-center gap-2 text-[11px] tabular-nums">
                  {dev.isOnline ? (
                    <span className="text-[var(--success)] font-semibold">● 在线</span>
                  ) : (
                    <span className="text-[var(--text-muted)]">离线</span>
                  )}
                  {(!dev.isOnline || atLimit) && (
                    <span className="text-[var(--text-muted)]">
                      · {canUnbind ? "支持主站换绑" : `${devUnlockDate} 后开放换绑`}
                    </span>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}
