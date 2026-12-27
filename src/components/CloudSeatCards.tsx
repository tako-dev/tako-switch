import {
  ArrowRightLeft,
  CheckCircle2,
  Terminal,
  Users,
  Laptop,
} from "lucide-react";
import type { CloudSeatActionKind, CloudSeatLaunchTarget, CloudSeatVehicle } from "../lib/api";
import { ProviderBadgeMark } from "./CloudSeatsPanel";
import { clampPct, quotaToneClass, formatResetShort } from "./cloud-seat-format";

export function QuotaMeter({
  label,
  pct,
  resetHint,
  known,
}: {
  label: string;
  pct: number | null | undefined;
  resetHint?: string | null;
  known: boolean;
}) {
  const safe = clampPct(pct);
  const tone = quotaToneClass(safe);
  return (
    <div className="flex flex-col gap-1 min-w-0">
      <div className="flex items-baseline justify-between gap-2 min-w-0">
        <span className="text-[11px] text-[var(--text-secondary)] truncate">{label}</span>
        <div className="flex items-baseline gap-1.5 shrink-0 tabular-nums">
          {resetHint && (
            <span className="text-[10px] text-[var(--text-muted)]">{resetHint}</span>
          )}
          <span className={`text-[11.5px] font-semibold ${known ? tone.text : "text-[var(--text-muted)]"}`}>
            {known ? `${safe}%` : "--"}
          </span>
        </div>
      </div>
      <div className="h-1.5 w-full rounded-full bg-[var(--bg-pill)] overflow-hidden">
        <div
          className={`h-full rounded-full transition-all duration-300 ${known ? tone.bar : "bg-[var(--border-strong)]"}`}
          style={{ width: known ? `${safe}%` : "0%" }}
        />
      </div>
    </div>
  );
}


export function VehicleCard({
  vehicle,
  busyKey,
  takoCliInstalled,
  onLaunch,
  onAction,
}: {
  vehicle: CloudSeatVehicle;
  busyKey: string | null;
  takoCliInstalled: boolean;
  onLaunch: (target: CloudSeatLaunchTarget, accountCode?: string | null) => void;
  onAction: (action: CloudSeatActionKind, accountCode?: string | null) => void;
}) {
  const isBusy = busyKey !== null;
  const isMine = vehicle.myPurchasedUnits > 0 || vehicle.isPinnedByMe;
  const my5h = vehicle.myUsable5hPct ?? null;
  const my7d = vehicle.myUsable7dPct ?? null;
  const hasMyQuota = my5h !== null || my7d !== null;
  const reset5h = formatResetShort(vehicle.window5hResetAt);
  const reset7d = formatResetShort(vehicle.window7dResetAt);
  const slots = vehicle.slots.length > 0
    ? vehicle.slots.slice(0, Math.max(vehicle.maxCarpoolers, 3))
    : Array.from({ length: Math.max(vehicle.maxCarpoolers, 3) }, (_, idx) => ({
        slotNo: idx + 1,
        occupied: idx < vehicle.activeCarpoolers,
        reserved: false,
        isMine: idx === 0 && isMine,
        memberBadge: "",
      }));

  return (
    <article
      data-testid={`cloud-seat-vehicle-${vehicle.accountCode}`}
      className={`tako-card-surface border bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-3 min-w-0 transition-colors ${
        vehicle.isCurrentLease
          ? "border-[var(--accent)] ring-1 ring-[var(--accent-border)]"
          : "border-[var(--border)] hover:border-[var(--border-strong)]"
      }`}
    >
      {/* Header */}
      <div className="flex items-start justify-between gap-2.5 min-w-0">
        <div className="flex items-center gap-2.5 min-w-0">
          <ProviderBadgeMark provider={vehicle.provider} className="h-8 w-8 shrink-0" />
          <div className="min-w-0">
            <div className="flex items-center gap-1.5 flex-wrap">
              <span className="text-[13.5px] font-semibold text-[var(--text-primary)] font-mono truncate">
                {vehicle.accountCode}
              </span>
              <span className="text-[10.5px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent-border)] shrink-0">
                {vehicle.tierLabel || vehicle.tier}
              </span>
              {vehicle.isCurrentLease && (
                <span className="inline-flex items-center gap-1 text-[10.5px] font-semibold px-1.5 py-0.5 rounded bg-[var(--success-soft)] text-[var(--success)] border border-[var(--success-border)] shrink-0">
                  <CheckCircle2 className="h-3 w-3" />
                  <span>当前在线</span>
                </span>
              )}
              {vehicle.visibility === "invite_only" && (
                <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-secondary)] border border-[var(--border)] shrink-0">
                  白名单专享
                </span>
              )}
            </div>
            <div className="text-[11.5px] text-[var(--text-muted)] mt-0.5 flex items-center gap-1.5 flex-wrap tabular-nums">
              <span>剩 {vehicle.availableUnits}/{vehicle.totalUnits} 席</span>
              <span>·</span>
              <span>¥{vehicle.unitSeatPriceCny}/席</span>
              <span>·</span>
              <span>最低 {vehicle.minPurchaseUnits} 席</span>
            </div>
          </div>
        </div>
        {vehicle.myPurchasedUnits > 0 && (
          <span className="text-[11px] font-semibold px-2 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)] border border-[var(--success-border)] shrink-0 tabular-nums whitespace-nowrap">
            已购 {vehicle.myPurchasedUnits} 席
          </span>
        )}
      </div>

      {/* Quota Breakdown: Account Total vs Personal Usable */}
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
        <div className="rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)]/70 px-2.5 py-2 flex flex-col gap-2 min-w-0">
          <div className="flex items-center justify-between gap-1">
            <span className="text-[11px] font-semibold text-[var(--text-primary)]">
              账号总余量
            </span>
            <span className="text-[10px] text-[var(--text-muted)]">全车实时</span>
          </div>
          <QuotaMeter
            label="5 小时窗口"
            pct={vehicle.window5hPct}
            resetHint={reset5h}
            known={vehicle.quotaKnown}
          />
          <QuotaMeter
            label="周窗口 (7d)"
            pct={vehicle.window7dPct}
            resetHint={reset7d}
            known={vehicle.quotaKnown}
          />
        </div>

        <div className="rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)]/70 px-2.5 py-2 flex flex-col gap-2 min-w-0">
          <div className="flex items-center justify-between gap-1">
            <span className="text-[11px] font-semibold text-[var(--text-primary)]">
              我的可用额度
            </span>
            <span className="text-[10px] text-[var(--text-muted)] tabular-nums">
              {vehicle.mySharePct != null ? `占比 ${Math.round(vehicle.mySharePct)}%` : "按席位分配"}
            </span>
          </div>
          {hasMyQuota ? (
            <>
              <QuotaMeter
                label="我的 5h 可用"
                pct={my5h}
                known={vehicle.quotaKnown && my5h !== null}
              />
              <QuotaMeter
                label="我的周可用"
                pct={my7d}
                known={vehicle.quotaKnown && my7d !== null}
              />
            </>
          ) : (
            <div className="flex-1 flex flex-col justify-center py-1 text-[11px] text-[var(--text-muted)] leading-relaxed">
              <span>未单独绑车席位，可直接热切体验或在主站按需购席。</span>
            </div>
          )}
        </div>
      </div>

      {/* Optional Claude sub-quota chips */}
      {(vehicle.claude5hPct != null || vehicle.claude7dPct != null) && (
        <div className="flex items-center flex-wrap gap-1.5 text-[11px] text-[var(--text-secondary)] tabular-nums">
          <span className="px-2 py-0.5 rounded bg-[var(--bg-subtle)] border border-[var(--border)]">
            Claude 5h: <strong className="text-[var(--text-primary)]">{clampPct(vehicle.claude5hPct)}%</strong>
          </span>
          <span className="px-2 py-0.5 rounded bg-[var(--bg-subtle)] border border-[var(--border)]">
            Claude 7d: <strong className="text-[var(--text-primary)]">{clampPct(vehicle.claude7dPct)}%</strong>
          </span>
        </div>
      )}

      {/* 3-Carpooler Pod Strip + 8-device cap */}
      <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
        <div className="flex items-center gap-1.5 flex-wrap">
          {slots.map((slot) => (
            <span
              key={slot.slotNo}
              className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[10.5px] font-medium border whitespace-nowrap ${
                slot.isMine
                  ? "bg-[var(--accent-soft)] text-[var(--accent)] border-[var(--accent-border)]"
                  : slot.occupied || slot.reserved
                    ? "bg-[var(--bg-subtle)] text-[var(--text-secondary)] border-[var(--border)]"
                    : "bg-transparent text-[var(--text-muted)] border-dashed border-[var(--border-strong)]"
              }`}
            >
              <span
                className={`h-1.5 w-1.5 rounded-full ${
                  slot.isMine
                    ? "bg-[var(--accent)]"
                    : slot.occupied || slot.reserved
                      ? "bg-[var(--text-muted)]"
                      : "bg-[var(--success)]"
                }`}
              />
              <span>
                #{slot.slotNo} {slot.isMine ? "我" : slot.occupied ? slot.memberBadge || "已拼" : "空位"}
              </span>
            </span>
          ))}
        </div>
        <span className="text-[11px] text-[var(--text-muted)] inline-flex items-center gap-1 tabular-nums whitespace-nowrap">
          <Users className="h-3 w-3 shrink-0" />
          <span>
            已拼 {vehicle.activeCarpoolers}/{vehicle.maxCarpoolers} 人 · 限 {vehicle.maxDevices} 台设备
          </span>
        </span>
      </div>

      {/* Per-Vehicle Actions */}
      <div className="flex flex-wrap items-center gap-2 pt-2 border-t border-[var(--border)]">
        <button
          type="button"
          data-testid={`seat-launch-hub-${vehicle.accountCode}`}
          disabled={isBusy || !takoCliInstalled}
          onClick={() => onLaunch("hub", vehicle.accountCode)}
          className="tako-btn-press flex-1 min-w-[104px] h-[30px] px-2.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
        >
          <Laptop className="h-3.5 w-3.5 shrink-0" />
          <span>{busyKey === `hub:${vehicle.accountCode}` ? "启动中..." : "桌面坐席"}</span>
        </button>
        <button
          type="button"
          data-testid={`seat-launch-cli-${vehicle.accountCode}`}
          disabled={isBusy || !takoCliInstalled}
          onClick={() => onLaunch("cli", vehicle.accountCode)}
          className="tako-btn-press h-[30px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
        >
          <Terminal className="h-3.5 w-3.5 text-[var(--text-secondary)] shrink-0" />
          <span>CLI 启动</span>
        </button>
        <button
          type="button"
          data-testid={`seat-switch-${vehicle.accountCode}`}
          disabled={isBusy || !takoCliInstalled || vehicle.isCurrentLease}
          onClick={() => onAction("switch", vehicle.accountCode)}
          className="tako-btn-press h-[30px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
        >
          <ArrowRightLeft className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
          <span>{vehicle.isCurrentLease ? "已在当前车舱" : "热切此车"}</span>
        </button>
      </div>
    </article>
  );
}

