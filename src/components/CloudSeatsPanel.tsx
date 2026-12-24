import { useId, useMemo } from "react";
import {
  ArrowRightLeft,
  CheckCircle2,
  Cloud,
  ExternalLink,
  Laptop,
  LogOut,
  RefreshCw,
  ShieldCheck,
  Sparkles,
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
  const totalPurchasedSeats = useMemo(
    () => snapshot.activeSubscriptions.reduce((acc, s) => acc + s.seatsPurchased, 0),
    [snapshot.activeSubscriptions],
  );
  const sortedVehicles = useMemo(() => {
    return [...snapshot.vehicles].sort((a, b) => {
      if (a.isCurrentLease !== b.isCurrentLease) return a.isCurrentLease ? -1 : 1;
      return b.window5hPct - a.window5hPct;
    });
  }, [snapshot.vehicles]);

  const isBusy = busyKey !== null;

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
              一键借用高额度 Ultra 车舱，自动保活与零重启热切，退出自动还原你的个人账号。
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          <button
            type="button"
            data-testid="cloud-seats-open-web"
            onClick={() => onOpenWebSeats(snapshot.seatsWebUrl)}
            className="tako-btn-press h-[32px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer whitespace-nowrap"
          >
            <ExternalLink className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
            <span>前往主站购席</span>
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

      {/* 3 KPI Overview Cards */}
      <section className="grid grid-cols-1 sm:grid-cols-3 gap-3">
        {/* KPI 1: Active Lease */}
        <article
          data-testid="cloud-seats-kpi-lease"
          className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-3 flex flex-col gap-1.5 min-w-0"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="text-[11.5px] text-[var(--text-secondary)] inline-flex items-center gap-1.5">
              <Cloud className="h-3.5 w-3.5 text-[var(--accent)]" />
              <span>当前坐席状态</span>
            </span>
            <span
              className={`text-[10.5px] font-semibold px-1.5 py-0.5 rounded ${
                activeLease
                  ? "bg-[var(--success-soft)] text-[var(--success)]"
                  : "bg-[var(--bg-subtle)] text-[var(--text-muted)]"
              }`}
            >
              {activeLease ? "租约在线" : "待命"}
            </span>
          </div>
          <div className="text-[15px] font-semibold text-[var(--text-primary)] font-mono truncate">
            {activeLease ? activeLease.accountCode : "未占用车舱"}
          </div>
          <div className="text-[11px] text-[var(--text-muted)] truncate">
            {activeLease
              ? `槽位 #${activeLease.slotNo} · ${activeLease.autoSwitch ? "高额度自动切车已开启" : "手动选车"}`
              : `共 ${snapshot.vehicles.length} 辆车舱可用，启动即自动优选高额度`}
          </div>
        </article>

        {/* KPI 2: Tako Wallet Balance */}
        <article
          data-testid="cloud-seats-kpi-wallet"
          className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-3 flex flex-col gap-1.5 min-w-0"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="text-[11.5px] text-[var(--text-secondary)] inline-flex items-center gap-1.5">
              <Wallet className="h-3.5 w-3.5 text-[var(--success)]" />
              <span>Tako 余额与席位</span>
            </span>
            {snapshot.user?.username && (
              <span className="text-[10.5px] text-[var(--text-muted)] truncate max-w-[110px]">
                @{snapshot.user.username}
              </span>
            )}
          </div>
          <div className="text-[16px] font-semibold text-[var(--text-primary)] tabular-nums">
            {snapshot.user ? `¥${snapshot.user.remainCny.toFixed(2)}` : "--"}
          </div>
          <div className="text-[11px] text-[var(--text-muted)] truncate tabular-nums">
            {totalPurchasedSeats > 0
              ? `已持有 ${totalPurchasedSeats} 席（等效 ${totalPurchasedSeats}x Pro）`
              : "支持 Tako 余额在主站直接拼车购席"}
          </div>
        </article>

        {/* KPI 3: Pricing Spec */}
        <article
          data-testid="cloud-seats-kpi-pricing"
          className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-3 flex flex-col gap-1.5 min-w-0"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="text-[11.5px] text-[var(--text-secondary)] inline-flex items-center gap-1.5">
              <Sparkles className="h-3.5 w-3.5 text-[var(--warning)]" />
              <span>席位规格口径</span>
            </span>
            <span className="text-[10.5px] font-medium text-[var(--text-muted)]">Ultra 20 = 20 席</span>
          </div>
          <div className="text-[15px] font-semibold text-[var(--text-primary)] tabular-nums">
            ¥75 / 席 <span className="text-[11.5px] font-normal text-[var(--text-secondary)]">· 1x Pro 用量</span>
          </div>
          <div className="flex items-center gap-1.5 flex-wrap text-[10.5px] text-[var(--text-secondary)]">
            <span className="px-1.5 py-0.5 rounded bg-[var(--bg-subtle)]">最低 5 席起</span>
            <span className="px-1.5 py-0.5 rounded bg-[var(--bg-subtle)]">最多 3 人拼</span>
            <span className="px-1.5 py-0.5 rounded bg-[var(--bg-subtle)]">限 8 台设备</span>
          </div>
        </article>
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
              <span>{busyKey === "hub:auto" ? "正在启动桌面版..." : "启动桌面版（自动选高额度）"}</span>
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

      {/* Vehicle Pool Grid */}
      <section className="flex flex-col gap-2.5">
        <div className="flex items-center justify-between gap-2">
          <h2 className="text-[13px] font-semibold text-[var(--text-primary)]">
            可用车舱池 ({sortedVehicles.length})
          </h2>
          <span className="text-[11.5px] text-[var(--text-muted)]">
            默认按 5h 余量从高到低排序 · 优先借用高额度车舱
          </span>
        </div>

        {sortedVehicles.length === 0 ? (
          <div className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] px-4 py-8 text-center text-[12.5px] text-[var(--text-muted)]">
            暂无可用车舱，可点击右上角「前往主站购席」或稍后刷新。
          </div>
        ) : (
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
        )}
      </section>

      {/* Active Subscriptions (if any) */}
      {snapshot.activeSubscriptions.length > 0 && (
        <section className="flex flex-col gap-2">
          <h2 className="text-[13px] font-semibold text-[var(--text-primary)]">
            我的有效席位订阅 ({snapshot.activeSubscriptions.length})
          </h2>
          <div className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] divide-y divide-[var(--border)] overflow-hidden">
            {snapshot.activeSubscriptions.map((sub) => (
              <div
                key={sub.id}
                className="px-[var(--density-card-px)] py-2.5 flex flex-wrap items-center justify-between gap-2 text-[12px]"
              >
                <div className="flex items-center gap-2 min-w-0 flex-wrap">
                  <span className="font-semibold text-[var(--text-primary)]">
                    {sub.seatsPurchased} 席（{sub.proUnitsEquiv}x Pro）
                  </span>
                  {sub.pinnedAccountCode && (
                    <span className="font-mono text-[11px] px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-secondary)]">
                      车舱 {sub.pinnedAccountCode}
                    </span>
                  )}
                  {sub.exclusiveLock && (
                    <span className="text-[10.5px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)]">
                      包车独享
                    </span>
                  )}
                </div>
                <div className="flex items-center gap-3 text-[11.5px] text-[var(--text-muted)] tabular-nums shrink-0">
                  <span>¥{sub.priceCny.toFixed(0)}</span>
                  <span>有效期至 {formatExpiryDate(sub.expiresAt)}</span>
                </div>
              </div>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}
