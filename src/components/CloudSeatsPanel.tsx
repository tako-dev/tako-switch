import { useId, useMemo } from "react";
import {
  ArrowRightLeft,
  CheckCircle2,
  Clock,
  ExternalLink,
  Laptop,
  Lock,
  LogOut,
  RefreshCw,
  Server,
  ShieldCheck,
  Terminal,
  Users,
  Wallet,
} from "lucide-react";
import type {
  CloudSeatActionKind,
  CloudSeatLaunchTarget,
  CloudSeatVehicle,
  CloudSeatsSnapshot,
} from "../lib/api";

interface CloudSeatsPanelProps {
  snapshot: CloudSeatsSnapshot;
  loading: boolean;
  busyKey: string | null;
  onRefresh: () => void;
  onLaunch: (target: CloudSeatLaunchTarget, accountCode?: string | null) => void;
  onAction: (action: CloudSeatActionKind, accountCode?: string | null) => void;
  onOpenWebSeats: (url: string) => void;
  onGoCliSetup: () => void;
}

export function CloudSeatBrandMark({ className = "h-5 w-5" }: { className?: string }) {
  const uid = useId().replace(/:/g, "");
  const gradId = `tako-seat-grad-${uid}`;
  return (
    <svg viewBox="0 0 28 28" fill="none" className={className} aria-hidden="true">
      <defs>
        <linearGradient id={gradId} x1="2" y1="2" x2="26" y2="26" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#6366F1" />
          <stop offset="55%" stopColor="#8B5CF6" />
          <stop offset="100%" stopColor="#0EA5E9" />
        </linearGradient>
      </defs>
      <rect x="2" y="2" width="24" height="24" rx="7" fill={`url(#${gradId})`} />
      <path
        d="M9.4 17.8h8.9a3.1 3.1 0 0 0 .5-6.16A4.7 4.7 0 0 0 9.6 10.6a3.5 3.5 0 0 0-.2 7.2Z"
        fill="white"
        fillOpacity="0.95"
      />
      <path
        d="M14 9.5l.85 2.05L16.9 12.4l-2.05.85L14 15.3l-.85-2.05-2.05-.85 2.05-.85L14 9.5Z"
        fill={`url(#${gradId})`}
      />
    </svg>
  );
}

function ProviderBadgeMark({ provider, className = "h-7 w-7" }: { provider: string; className?: string }) {
  const uid = useId().replace(/:/g, "");
  const gradId = `seat-provider-${uid}`;
  const isGpt = provider.toLowerCase().includes("gpt") || provider.toLowerCase().includes("codex");
  if (isGpt) {
    return (
      <svg viewBox="0 0 28 28" fill="none" className={className} aria-hidden="true">
        <defs>
          <linearGradient id={gradId} x1="3" y1="3" x2="25" y2="25" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#10B981" />
            <stop offset="100%" stopColor="#059669" />
          </linearGradient>
        </defs>
        <rect x="2" y="2" width="24" height="24" rx="8" fill={`url(#${gradId})`} fillOpacity="0.14" />
        <rect x="2.5" y="2.5" width="23" height="23" rx="7.5" stroke={`url(#${gradId})`} strokeOpacity="0.38" />
        <circle cx="14" cy="14" r="5.5" stroke={`url(#${gradId})`} strokeWidth="2.1" />
        <circle cx="14" cy="14" r="2" fill={`url(#${gradId})`} />
      </svg>
    );
  }
  return (
    <svg viewBox="0 0 28 28" fill="none" className={className} aria-hidden="true">
      <defs>
        <linearGradient id={gradId} x1="3" y1="3" x2="25" y2="25" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#4F46E5" />
          <stop offset="55%" stopColor="#7C3AED" />
          <stop offset="100%" stopColor="#06B6D4" />
        </linearGradient>
      </defs>
      <rect x="2" y="2" width="24" height="24" rx="8" fill={`url(#${gradId})`} fillOpacity="0.14" />
      <rect x="2.5" y="2.5" width="23" height="23" rx="7.5" stroke={`url(#${gradId})`} strokeOpacity="0.38" />
      <path
        d="M14 6.6c.48 3.65 2.75 5.92 6.4 6.4-3.65.48-5.92 2.75-6.4 6.4-.48-3.65-2.75-5.92-6.4-6.4 3.65-.48 5.92-2.75 6.4-6.4Z"
        fill={`url(#${gradId})`}
      />
    </svg>
  );
}

function clampPct(value: number | null | undefined): number {
  if (typeof value !== "number" || Number.isNaN(value)) return 0;
  return Math.max(0, Math.min(100, Math.round(value)));
}

function quotaToneClass(pct: number): { bar: string; text: string } {
  if (pct >= 55) {
    return { bar: "bg-[var(--success)]", text: "text-[var(--success)]" };
  }
  if (pct >= 25) {
    return { bar: "bg-[var(--warning)]", text: "text-[var(--warning)]" };
  }
  return { bar: "bg-[var(--danger)]", text: "text-[var(--danger)]" };
}

function formatResetShort(iso: string | null | undefined): string | null {
  if (!iso) return null;
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return null;
  const diffMin = Math.round((ts - Date.now()) / 60000);
  if (diffMin <= 0) return "即将刷新";
  if (diffMin < 60) return `${diffMin}m 后刷新`;
  const hours = Math.floor(diffMin / 60);
  const mins = diffMin % 60;
  if (hours < 24) return mins > 0 ? `${hours}h${mins}m 后刷新` : `${hours}h 后刷新`;
  const days = Math.floor(hours / 24);
  const remH = hours % 24;
  return remH > 0 ? `${days}d${remH}h 后刷新` : `${days}d 后刷新`;
}

function formatExpiryDate(iso: string | null | undefined): string {
  if (!iso) return "长期有效";
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return iso;
  const d = new Date(ts);
  const yyyy = d.getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  return `${yyyy}-${mm}-${dd}`;
}

function QuotaMeter({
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

function VehicleCard({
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

export function CloudSeatsPanel({
  snapshot,
  loading,
  busyKey,
  onRefresh,
  onLaunch,
  onAction,
  onOpenWebSeats,
  onGoCliSetup,
}: CloudSeatsPanelProps) {
  const activeLease = snapshot.activeLeases[0] ?? null;
  const mySummary = snapshot.mySummary ?? null;
  const usageTelemetry = snapshot.usageTelemetry ?? null;
  const totalPurchasedSeats = useMemo(() => {
    if (mySummary && mySummary.totalSeats > 0) return mySummary.totalSeats;
    return snapshot.activeSubscriptions.reduce((acc, s) => acc + s.seatsPurchased, 0);
  }, [mySummary, snapshot.activeSubscriptions]);

  const equivalentPro = mySummary?.equivalentProCount && mySummary.equivalentProCount > 0
    ? mySummary.equivalentProCount
    : totalPurchasedSeats;
  const cycleUsedCny = mySummary?.cycleUsedCny ?? usageTelemetry?.cycleCostCny ?? usageTelemetry?.last7dCostCny ?? 0;
  const devicesUsed = mySummary?.monthlyDevicesUsed ?? mySummary?.boundDevices?.length ?? 0;
  const devicesLimit = mySummary?.monthlyDevicesLimit && mySummary.monthlyDevicesLimit > 0 ? mySummary.monthlyDevicesLimit : 3;
  const assignedAccounts = mySummary?.assignedAccounts ?? [];
  const boundDevices = mySummary?.boundDevices ?? [];
  const combinedQuota = mySummary?.combinedQuota ?? null;

  const sortedVehicles = useMemo(() => {
    return [...snapshot.vehicles].sort((a, b) => {
      if (a.isCurrentLease !== b.isCurrentLease) return a.isCurrentLease ? -1 : 1;
      return b.window5hPct - a.window5hPct;
    });
  }, [snapshot.vehicles]);

  const isBusy = busyKey !== null;
  const multiAccounts = (combinedQuota?.accountCount ?? assignedAccounts.length) > 1;
  const reset5h = formatResetShort(combinedQuota?.next5hResetAt);
  const reset7d = formatResetShort(combinedQuota?.next7dResetAt);

  return (
    <div
      data-testid="cloud-seats-panel"
      className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] py-[var(--density-subpage-py)] flex flex-col gap-3.5"
    >
      {/* Top Header Strip */}
      <section className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2.5 min-w-0">
          <CloudSeatBrandMark className="h-8 w-8 shrink-0" />
          <div className="min-w-0">
            <div className="flex items-center gap-2 flex-wrap">
              <h1 className="text-[16px] font-semibold text-[var(--text-primary)] tracking-tight">
                Antigravity 云端坐席
              </h1>
              <span className="inline-flex items-center gap-1 text-[10.5px] font-semibold px-2 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent-border)]">
                <ShieldCheck className="h-3 w-3" />
                <span>白名单内测</span>
              </span>
            </div>
            <p className="text-[12px] text-[var(--text-secondary)] mt-0.5">
              自动高额度：当前节点耗尽或冷却时自动无感切高额度节点，无需手动换号，退出自动还原个人账号。
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {snapshot.user && (
            <span className="hidden sm:inline-flex items-center gap-1.5 h-[32px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] text-[12px] font-medium text-[var(--text-secondary)] tabular-nums">
              <Wallet className="h-3.5 w-3.5 text-[var(--success)]" />
              <span>钱包 ¥{snapshot.user.remainCny.toFixed(2)}</span>
            </span>
          )}
          <button
            type="button"
            data-testid="cloud-seats-open-web"
            onClick={() => onOpenWebSeats(snapshot.seatsWebUrl)}
            className="tako-btn-press h-[32px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer whitespace-nowrap"
          >
            <ExternalLink className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
            <span>前往主站管理</span>
          </button>
          <button
            type="button"
            data-testid="cloud-seats-refresh"
            disabled={loading}
            onClick={onRefresh}
            className="tako-btn-press h-[32px] px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50 whitespace-nowrap"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
            <span>刷新</span>
          </button>
        </div>
      </section>

      {/* v3 Hero Summary Card: Seat Protagonist + Cycle CNY + Reserved 5h/7d Bars */}
      <section className="tako-card-surface border border-[var(--success-border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden grid grid-cols-1 lg:grid-cols-2">
        {/* Left: Seat Protagonist + Cycle Usage CNY + Device Quota */}
        <div className="px-[var(--density-card-px)] py-4 flex flex-col justify-between gap-3">
          <div>
            <div className="flex items-center gap-2 text-[12px] font-semibold text-[var(--success)]">
              <ShieldCheck className="h-3.5 w-3.5" />
              <span>我的坐席</span>
              <span className="text-[10.5px] px-2 py-0.5 rounded-full border border-[var(--success-border)] bg-[var(--success-soft)]">
                {totalPurchasedSeats > 0 ? "生效中" : "未开通"}
              </span>
              {activeLease && (
                <span className="text-[10.5px] px-2 py-0.5 rounded-full border border-[var(--accent-border)] bg-[var(--accent-soft)] text-[var(--accent)]">
                  本机在线
                </span>
              )}
            </div>
            <div className="mt-2 flex items-baseline gap-2 tabular-nums">
              <span className="text-[48px] font-extrabold leading-none tracking-tight text-[var(--text-primary)]">
                {totalPurchasedSeats}
              </span>
              <span className="text-[20px] font-bold text-[var(--text-secondary)]">席</span>
              {totalPurchasedSeats > 0 && (
                <span className="ml-1 text-[13px] font-semibold text-[var(--success)]">
                  ≈ {equivalentPro} 个 Google Pro 账号
                </span>
              )}
            </div>
            {mySummary?.cycleExpiresAt && (
              <div className="mt-1 text-[11.5px] text-[var(--text-muted)] tabular-nums">
                固定 1 个月周期 · 剩余 {mySummary.cycleDaysLeft} 天（{formatExpiryDate(mySummary.cycleExpiresAt)} 到期）
              </div>
            )}
          </div>

          <div className="grid grid-cols-2 gap-3 pt-3 border-t border-[var(--border)]">
            <div data-testid="cloud-seats-kpi-usage">
              <div className="text-[11px] text-[var(--text-secondary)]">本周期已用参考</div>
              <div className="text-[18px] font-bold text-[var(--text-primary)] tabular-nums mt-0.5">
                ¥{cycleUsedCny.toFixed(2)}
              </div>
              <div className="text-[10.5px] text-[var(--text-muted)] mt-0.5">
                按 Tako 按量价折算参考 · 含在月费内，不扣钱包
              </div>
            </div>
            <div className="pl-3 border-l border-[var(--border)]" data-testid="cloud-seats-kpi-devices">
              <div className="text-[11px] text-[var(--text-secondary)]">已绑定设备</div>
              <div className="text-[18px] font-bold text-[var(--text-primary)] tabular-nums mt-0.5">
                {devicesUsed}
                <span className="text-[12px] font-normal text-[var(--text-muted)] ml-1">/ {devicesLimit} 台</span>
              </div>
              <div className="text-[10.5px] text-[var(--text-muted)] mt-0.5">
                每月 {devicesLimit} 台当月锁定 · 同机多开算 1 台
              </div>
            </div>
          </div>
        </div>

        {/* Right: Whole-Account Quota with Green Reserved Segment */}
        <div className="px-[var(--density-card-px)] py-4 border-t lg:border-t-0 lg:border-l border-[var(--border)] bg-[var(--bg-subtle)]/40 flex flex-col justify-between gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2 pb-2 border-b border-[var(--border)]">
            <span className="text-[12.5px] font-semibold text-[var(--text-primary)] inline-flex items-center gap-1.5">
              <Clock className="h-3.5 w-3.5 text-[var(--success)]" />
              <span>{multiAccounts ? `整号余量 · ${combinedQuota?.accountCount ?? assignedAccounts.length} 个号合计` : "整号余量"}</span>
            </span>
            <div className="flex items-center gap-2.5 text-[10.5px] text-[var(--text-muted)]">
              <span className="inline-flex items-center gap-1">
                <i className="inline-block h-2 w-2 rounded-sm bg-[var(--success)]" />专属于你
              </span>
              <span className="inline-flex items-center gap-1">
                <i className="inline-block h-2 w-2 rounded-sm bg-[var(--border-strong)]" />同车共享
              </span>
            </div>
          </div>

          {combinedQuota && combinedQuota.quotaKnown ? (
            <div className="flex flex-col gap-3.5">
              {[
                {
                  label: "5 小时余量",
                  acct: combinedQuota.account5hPct,
                  mine: combinedQuota.myReservedRem5hPct,
                  shared: combinedQuota.sharedRem5hPct,
                  reset: reset5h,
                },
                {
                  label: "本周余量",
                  acct: combinedQuota.account7dPct,
                  mine: combinedQuota.myReservedRem7dPct,
                  shared: combinedQuota.sharedRem7dPct,
                  reset: reset7d,
                },
              ].map((row) => (
                <div key={row.label} className="flex flex-col gap-1.5">
                  <div className="flex items-center justify-between text-[11.5px]">
                    <span className="font-semibold text-[var(--text-primary)]">{row.label}</span>
                    <span className="text-[11px] text-[var(--success)] font-medium">{row.reset || "实时监测中"}</span>
                  </div>
                  <div className="flex items-baseline gap-2 tabular-nums">
                    <span className="text-[26px] font-bold leading-none text-[var(--text-primary)]">
                      {Math.round(row.acct)}%
                    </span>
                    <span className="text-[11px] text-[var(--text-muted)]">{multiAccounts ? "合计剩余" : "整号剩余"}</span>
                    <span className="ml-auto inline-flex items-center gap-1 text-[11px] font-semibold px-2 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)] border border-[var(--success-border)]">
                      <Lock className="h-2.5 w-2.5" />
                      含你专属 {Number(row.mine.toFixed(1))}%
                    </span>
                  </div>
                  <div className="h-2.5 w-full rounded-md bg-[var(--bg-pill)] overflow-hidden flex gap-0.5">
                    <span className="block h-full bg-[var(--success)]" style={{ width: `${clampPct(row.mine)}%` }} />
                    <span className="block h-full bg-[var(--border-strong)]" style={{ width: `${clampPct(row.shared)}%` }} />
                  </div>
                </div>
              ))}
            </div>
          ) : (
            <div className="py-4 text-center text-[12px] text-[var(--text-muted)]">
              {totalPurchasedSeats > 0 ? "正在同步所分配云端账号的实时余量…" : "开通坐席后自动分配云端账号并锁定绿色专属份额"}
            </div>
          )}
        </div>
      </section>

      {/* Quick Action Bar */}
      <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-3 flex flex-col gap-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="cloud-seats-launch-hub"
              disabled={isBusy || !snapshot.takoCliInstalled}
              onClick={() => onLaunch("hub")}
              className="tako-btn-press h-[32px] px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
            >
              <Laptop className="h-3.5 w-3.5 shrink-0" />
              <span>{busyKey === "hub:auto" ? "正在启动桌面版..." : "启动桌面版（自动高额度）"}</span>
            </button>

            <button
              type="button"
              data-testid="cloud-seats-launch-tui"
              disabled={isBusy || !snapshot.takoCliInstalled}
              onClick={() => onLaunch("tui")}
              className="tako-btn-press h-[32px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
            >
              <Terminal className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
              <span>{busyKey === "tui:auto" ? "正在打开终端..." : "打开终端选车 TUI"}</span>
            </button>

            <button
              type="button"
              data-testid="cloud-seats-launch-cli"
              disabled={isBusy || !snapshot.takoCliInstalled}
              onClick={() => onLaunch("cli")}
              className="tako-btn-press h-[32px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
            >
              <Terminal className="h-3.5 w-3.5 text-[var(--text-secondary)] shrink-0" />
              <span>CLI 坐席启动</span>
            </button>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="cloud-seats-hot-switch"
              disabled={isBusy || !snapshot.takoCliInstalled}
              onClick={() => onAction("switch")}
              className="tako-btn-press h-[32px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
            >
              <ArrowRightLeft className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
              <span>{busyKey === "switch:auto" ? "热切中..." : "零重启热切高额度"}</span>
            </button>

            {activeLease && (
              <button
                type="button"
                data-testid="cloud-seats-release"
                disabled={isBusy || !snapshot.takoCliInstalled}
                onClick={() => onAction("release")}
                className="tako-btn-press h-[32px] px-3 rounded-[8px] border border-[var(--danger-border)] bg-[var(--danger-soft)] hover:brightness-95 text-[12px] font-medium text-[var(--danger)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
              >
                <LogOut className="h-3.5 w-3.5 shrink-0" />
                <span>{busyKey === "release:auto" ? "归还中..." : "归还并还原个人号"}</span>
              </button>
            )}
          </div>
        </div>

        {!snapshot.takoCliInstalled && (
          <div className="rounded-[8px] border border-[var(--warning-border)] bg-[var(--warning-soft)] px-3 py-2 flex flex-wrap items-center justify-between gap-2 text-[12px] text-[var(--warning)]">
            <span>尚未检测到 Tako CLI（云端坐席启动依赖 Tako CLI v0.3.84+），请先一键安装后再启动。</span>
            <button
              type="button"
              onClick={onGoCliSetup}
              className="h-6 px-2.5 rounded-[6px] bg-[var(--bg-card)] border border-[var(--warning-border)] text-[11.5px] font-medium text-[var(--warning)] cursor-pointer whitespace-nowrap"
            >
              去安装 Tako CLI →
            </button>
          </div>
        )}
      </section>

      {/* Compact Assigned Cloud Accounts List */}
      {assignedAccounts.length > 0 && (
        <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden">
          <div className="px-[var(--density-card-px)] py-2.5 flex flex-wrap items-baseline justify-between gap-2 border-b border-[var(--border)]">
            <h2 className="text-[13px] font-semibold text-[var(--text-primary)]">
              已分配云端账号 ({assignedAccounts.length})
            </h2>
            <span className="text-[11px] text-[var(--text-muted)]">
              系统自动分配 · 耗尽自动无缝切高额度节点
            </span>
          </div>
          <div className="divide-y divide-[var(--border)]">
            {assignedAccounts.map((acc) => (
              <div
                key={`${acc.index}-${acc.accountTag}`}
                className="px-[var(--density-card-px)] py-2.5 flex flex-wrap items-center justify-between gap-3 text-[12px]"
              >
                <div className="flex items-center gap-2 min-w-0">
                  <Server className="h-3.5 w-3.5 text-[var(--text-secondary)] shrink-0" />
                  <strong className="text-[var(--text-primary)]">账号 #{acc.index}</strong>
                  <code className="text-[11px] text-[var(--text-muted)] font-mono">· {acc.accountTag}</code>
                  <span className="px-1.5 py-0.5 rounded text-[10.5px] font-semibold bg-[var(--success-soft)] text-[var(--success)] border border-[var(--success-border)]">
                    {acc.assignedSeats}/{acc.totalSeats} 席 · {acc.exclusive ? "100% 独享" : `${Math.round(acc.reservedPct)}% 绿色保底`}
                  </span>
                </div>
                <div className="flex items-center gap-3 text-[11.5px] tabular-nums text-[var(--text-secondary)]">
                  <span>5h: <strong className="text-[var(--text-primary)]">{acc.quotaKnown ? `${Math.round(acc.account5hPct)}%` : "--"}</strong></span>
                  <span>周: <strong className="text-[var(--text-primary)]">{acc.quotaKnown ? `${Math.round(acc.account7dPct)}%` : "--"}</strong></span>
                </div>
              </div>
            ))}
          </div>
        </section>
      )}

      {/* Compact Bound Devices List (X/3) */}
      <section className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] overflow-hidden">
        <div className="px-[var(--density-card-px)] py-2.5 flex flex-wrap items-baseline justify-between gap-2 border-b border-[var(--border)]">
          <h2 className="text-[13px] font-semibold text-[var(--text-primary)]">
            已绑定设备 ({devicesUsed}/{devicesLimit} 台)
          </h2>
          <span className="text-[11px] text-[var(--text-muted)]">
            每月 {devicesLimit} 台当月锁定 · 同机多开算 1 台
          </span>
        </div>
        {boundDevices.length === 0 ? (
          <div className="px-[var(--density-card-px)] py-3 text-[11.5px] text-[var(--text-muted)]">
            暂未绑定设备 · 启动云端坐席后自动按本机硬件指纹绑定（CLI / Tako Switch / 多窗口共用 1 个名额）。
          </div>
        ) : (
          <div className="divide-y divide-[var(--border)]">
            {boundDevices.map((dev) => (
              <div
                key={dev.deviceTag}
                className="px-[var(--density-card-px)] py-2.5 flex flex-wrap items-center justify-between gap-2 text-[12px]"
              >
                <div className="flex items-center gap-2 min-w-0">
                  <Laptop className="h-3.5 w-3.5 text-[var(--text-secondary)] shrink-0" />
                  <span className="font-semibold text-[var(--text-primary)] truncate">{dev.deviceName || "云端坐席终端"}</span>
                  <code className="text-[11px] text-[var(--text-muted)] font-mono">· {dev.deviceTag}</code>
                  <span className="text-[11px] text-[var(--text-muted)]">{dev.deviceOsVersion || dev.deviceOs}</span>
                </div>
                <div className="flex items-center gap-2 text-[11px] tabular-nums">
                  {dev.isOnline ? (
                    <span className="text-[var(--success)] font-semibold">● 在线 · 当月锁定</span>
                  ) : (
                    <span className="text-[var(--text-muted)]">当月锁定 · {formatExpiryDate(dev.lockedUntil)} 可换绑</span>
                  )}
                </div>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* Legacy Vehicle Grid fallback only when vehicles array is explicitly populated */}
      {assignedAccounts.length === 0 && sortedVehicles.length > 0 && (
        <section className="flex flex-col gap-2.5">
          <div className="flex items-center justify-between gap-2">
            <h2 className="text-[13px] font-semibold text-[var(--text-primary)]">
              可用车舱池 ({sortedVehicles.length})
            </h2>
          </div>
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-3">
            {sortedVehicles.map((vehicle) => (
              <VehicleCard
                key={vehicle.accountCode}
                vehicle={vehicle}
                busyKey={busyKey}
                takoCliInstalled={snapshot.takoCliInstalled}
                onLaunch={onLaunch}
                onAction={onAction}
              />
            ))}
          </div>
        </section>
      )}
    </div>
  );
}
