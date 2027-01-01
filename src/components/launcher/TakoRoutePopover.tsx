import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Check, ChevronDown, Laptop, Plus, Star, Terminal } from "lucide-react";
import type { AppMode } from "../../lib/api";
import type { ComputePlan, PlanRegistry } from "../../lib/planLedgerApi";
import { TakoBrandMark } from "../BrandIcons";
import { CloudSeatBrandMark } from "../CloudSeatBrandMark";
import { CleanProviderLogo } from "../plans/vendorPresets";

export interface TakoRoutePopoverProps {
  clientKey: string;
  clientLabel: string;
  isCli?: boolean;
  appMode?: AppMode;
  isOfficialMode: boolean;
  isCodexFusion?: boolean;
  supportsCloudSeats?: boolean;
  hasSeatAccess?: boolean;
  activeSeatTag?: string | null;
  purchasedSeats?: number;
  walletBalanceText?: string | null;
  disabled?: boolean;
  planRegistry: PlanRegistry | null;
  onSelectPlan: (planId: string) => void;
  onSelectAppMode?: (mode: AppMode) => void;
  onLaunchCloudSeatHub?: () => void;
  onLaunchCloudSeatTui?: () => void;
  onOpenCloudSeatsPanel?: () => void;
  onOpenPlansPage?: () => void;
}

export function countAppendedByokModels(reg?: PlanRegistry | null): {
  modelCount: number;
  vendorNames: string[];
} {
  if (!reg) return { modelCount: 0, vendorNames: [] };
  let count = 0;
  const vendors: string[] = [];
  for (const p of reg.plans) {
    if (
      p.enabled &&
      p.kind === "third_party_token_plan" &&
      p.appendToMenus !== false &&
      p.secretHandle
    ) {
      const mList = Array.from(
        new Set(
          [
            ...(p.models ?? []),
            p.sonnetModel,
            p.opusModel,
            p.haikuModel,
            p.defaultUpstreamModel,
          ]
            .map((s) => s?.trim())
            .filter((s): s is string => Boolean(s)),
        ),
      );
      if (mList.length > 0) {
        count += mList.length;
        vendors.push(p.name);
      }
    }
  }
  return { modelCount: count, vendorNames: vendors };
}

export function TakoRoutePopover({
  clientKey,
  clientLabel,
  isCli = false,
  appMode,
  isOfficialMode,
  isCodexFusion = false,
  supportsCloudSeats = false,
  hasSeatAccess = false,
  activeSeatTag = null,
  purchasedSeats = 0,
  walletBalanceText = null,
  disabled = false,
  planRegistry,
  onSelectPlan,
  onSelectAppMode,
  onLaunchCloudSeatHub,
  onLaunchCloudSeatTui,
  onOpenCloudSeatsPanel,
  onOpenPlansPage,
}: TakoRoutePopoverProps) {
  const [open, setOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const popRef = useRef<HTMLDivElement | null>(null);
  const [coords, setCoords] = useState<{ top: number; left: number; placeAbove: boolean }>({
    top: 0,
    left: 0,
    placeAbove: false,
  });

  const enabledPlans = useMemo(
    () => (planRegistry?.plans ?? []).filter((p) => p.enabled && p.kind !== "official"),
    [planRegistry],
  );
  const takoPlan = useMemo(
    () => enabledPlans.find((p) => p.kind === "tako_payg") ?? null,
    [enabledPlans],
  );
  const thirdPartyPlans = useMemo(
    () => enabledPlans.filter((p) => p.kind === "third_party_token_plan"),
    [enabledPlans],
  );

  const defaultPlan =
    enabledPlans.find((p) => p.id === planRegistry?.defaultPlanId) ??
    takoPlan ??
    enabledPlans[0] ??
    null;
  const explicitBoundId = isCli
    ? planRegistry?.cliBindings?.[clientKey] ?? null
    : planRegistry?.clientBindings?.[clientKey] ?? null;

  const activePlan: ComputePlan | null = isOfficialMode
    ? null
    : enabledPlans.find((p) => p.id === explicitBoundId) ?? defaultPlan;

  const appendedSummary = useMemo(
    () => countAppendedByokModels(planRegistry),
    [planRegistry],
  );

  const updatePosition = () => {
    const el = triggerRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const popWidth = Math.min(344, window.innerWidth - 24);
    const estHeight = 310;
    const placeAbove =
      rect.bottom + estHeight > window.innerHeight - 12 && rect.top > estHeight;
    const left = Math.max(
      12,
      Math.min(rect.right - popWidth, window.innerWidth - popWidth - 12),
    );
    const top = placeAbove ? rect.top - 6 : rect.bottom + 6;
    setCoords({ top, left, placeAbove });
  };

  useLayoutEffect(() => {
    if (!open) return;
    updatePosition();
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      const t = e.target as Node;
      if (triggerRef.current?.contains(t) || popRef.current?.contains(t)) return;
      setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    const onScrollOrResize = () => updatePosition();
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    window.addEventListener("resize", onScrollOrResize);
    window.addEventListener("scroll", onScrollOrResize, true);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("resize", onScrollOrResize);
      window.removeEventListener("scroll", onScrollOrResize, true);
    };
  }, [open]);

  const pillLabel = (() => {
    if (isOfficialMode) return "官方原版直连";
    if (!activePlan || activePlan.kind === "tako_payg") {
      if (clientKey === "codex") {
        return isCodexFusion ? "Tako 融合模式" : "Tako 全托管";
      }
      return "Tako 全模型畅用";
    }
    if (activePlan.kind === "cloud_seats") {
      return purchasedSeats > 0 ? `Tako 云端坐席 (${purchasedSeats}x)` : "Tako 云端坐席";
    }
    return `自带 · ${activePlan.name}`;
  })();

  const pillToneCls = open
    ? "border-[var(--accent)] bg-[var(--bg-card)] text-[var(--text-primary)] ring-2 ring-[var(--accent)]/15"
    : isOfficialMode
      ? "border-[var(--border)] bg-[var(--bg-subtle)]/55 text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:border-[var(--border-strong)]"
      : "border-[var(--border)] bg-[var(--bg-subtle)]/75 text-[var(--text-primary)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]";

  const pick = (planId: string) => {
    setOpen(false);
    onSelectPlan(planId);
  };

  const isCodexDesktop = clientKey === "codex" && !isCli && Boolean(onSelectAppMode);
  const isTakoActive = !isOfficialMode && (!activePlan || activePlan.kind === "tako_payg");

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        data-testid={`launcher-plan-select-${clientKey}`}
        aria-label={`${clientLabel} 算力路由`}
        aria-expanded={open}
        disabled={disabled}
        onClick={(e) => {
          e.stopPropagation();
          setOpen((v) => !v);
        }}
        className={`tako-pro-only inline-flex items-center justify-between gap-1.5 h-[30px] ${
          isCli ? "w-[144px]" : "w-[152px]"
        } px-2.5 rounded-[8px] border text-[11.5px] font-semibold transition cursor-pointer shrink-0 disabled:opacity-55 ${pillToneCls}`}
      >
        <span className="inline-flex items-center gap-1.5 min-w-0 truncate">
          {isOfficialMode ? (
            <CleanProviderLogo kind="official" className="h-3.5 w-3.5" />
          ) : !activePlan || activePlan.kind === "tako_payg" ? (
            <TakoBrandMark className="h-4 w-4 rounded-[4px] shrink-0" />
          ) : activePlan.kind === "cloud_seats" ? (
            <CloudSeatBrandMark className="h-4 w-4 shrink-0" />
          ) : (
            <CleanProviderLogo
              kind={activePlan.kind}
              name={activePlan.name}
              baseUrl={activePlan.baseUrl}
              protocol={activePlan.protocol}
              className="h-3.5 w-3.5"
            />
          )}
          <span className="truncate">{pillLabel}</span>
        </span>
        <ChevronDown className="h-3 w-3 opacity-70 shrink-0" />
      </button>

      {open &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            ref={popRef}
            data-testid={`launcher-plan-popover-${clientKey}`}
            onClick={(e) => e.stopPropagation()}
            style={{
              position: "fixed",
              top: coords.top,
              left: coords.left,
              transform: coords.placeAbove ? "translateY(-100%)" : undefined,
              width: "min(344px, calc(100vw - 24px))",
              zIndex: 80,
            }}
            className="rounded-[14px] border border-[var(--border-strong)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] p-2 flex flex-col gap-1 select-none"
          >
            {/* Crown Group Header: TAKO #1 PRIORITY */}
            <div className="px-2 pt-1 pb-0.5 flex items-center justify-between text-[10.5px] font-bold">
              <span className="inline-flex items-center gap-1 text-[var(--accent)]">
                <Star className="h-3 w-3 fill-current" />
                <span>TAKO 官方算力（最优先推荐）</span>
              </span>
              <span className="text-[var(--text-muted)] font-medium">毫秒无感切换</span>
            </div>

            {isCodexDesktop ? (
              <>
                <button
                  type="button"
                  data-testid="popover-opt-codex-fusion"
                  onClick={() => {
                    setOpen(false);
                    if (takoPlan && explicitBoundId && explicitBoundId !== takoPlan.id) {
                      onSelectPlan("__default__");
                    }
                    onSelectAppMode?.("fusion");
                  }}
                  className={`w-full px-2.5 py-2 rounded-[9.5px] border text-left flex items-center justify-between gap-2.5 transition cursor-pointer ${
                    isTakoActive && appMode === "fusion"
                      ? "border-[var(--accent-border)] bg-[var(--accent-soft)]/60"
                      : "border-transparent hover:bg-[var(--bg-subtle)]"
                  }`}
                >
                  <div className="flex items-center gap-2.5 min-w-0">
                    <TakoBrandMark className="h-5 w-5 rounded-[5px] shrink-0" />
                    <div className="min-w-0">
                      <div className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                        Tako 融合模式（推荐）
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)] truncate">
                        保留原有 ChatGPT 登录，同时注入 Tako 全模型
                      </div>
                    </div>
                  </div>
                  {isTakoActive && appMode === "fusion" && (
                    <Check className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
                  )}
                </button>

                <button
                  type="button"
                  data-testid="popover-opt-codex-tako"
                  onClick={() => {
                    setOpen(false);
                    if (takoPlan && explicitBoundId && explicitBoundId !== takoPlan.id) {
                      onSelectPlan("__default__");
                    }
                    onSelectAppMode?.("tako");
                  }}
                  className={`w-full px-2.5 py-2 rounded-[9.5px] border text-left flex items-center justify-between gap-2.5 transition cursor-pointer ${
                    isTakoActive && appMode === "tako"
                      ? "border-[var(--accent-border)] bg-[var(--accent-soft)]/60"
                      : "border-transparent hover:bg-[var(--bg-subtle)]"
                  }`}
                >
                  <div className="flex items-center gap-2.5 min-w-0">
                    <TakoBrandMark className="h-5 w-5 rounded-[5px] shrink-0" />
                    <div className="min-w-0">
                      <div className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                        Tako 全托管模式
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)] truncate">
                        无需官方账号，全部请求走 Tako 钱包
                      </div>
                    </div>
                  </div>
                  {isTakoActive && appMode === "tako" && (
                    <Check className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
                  )}
                </button>
              </>
            ) : (
              <button
                type="button"
                data-testid={`popover-opt-tako-${clientKey}`}
                onClick={() =>
                  pick(
                    takoPlan && planRegistry?.defaultPlanId !== takoPlan.id
                      ? takoPlan.id
                      : "__default__",
                  )
                }
                className={`w-full px-2.5 py-2 rounded-[9.5px] border text-left flex items-center justify-between gap-2.5 transition cursor-pointer ${
                  isTakoActive
                    ? "border-[var(--accent-border)] bg-[var(--accent-soft)]/60"
                    : "border-transparent hover:bg-[var(--bg-subtle)]"
                }`}
              >
                <div className="flex items-center gap-2.5 min-w-0">
                  <TakoBrandMark className="h-5 w-5 rounded-[5px] shrink-0" />
                  <div className="min-w-0">
                    <div className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                      Tako 全模型畅用
                    </div>
                    <div className="text-[11px] text-[var(--text-muted)] truncate">
                      {walletBalanceText ? `余额 ${walletBalanceText} · ` : ""}
                      Claude Opus / GPT / Gemini 顶配
                    </div>
                  </div>
                </div>
                {isTakoActive && <Check className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />}
              </button>
            )}

            {/* Option 2: Tako Cloud Monthly Seats (integrated cleanly without a separate homepage banner!) */}
            {supportsCloudSeats && (
              <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 p-2 flex flex-col gap-1.5">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2 min-w-0">
                    <CloudSeatBrandMark className="h-5 w-5 shrink-0" />
                    <div className="min-w-0">
                      <div className="text-[12px] font-semibold text-[var(--text-primary)] truncate">
                        Tako 云端包月坐席
                      </div>
                      <div className="text-[10.5px] text-[var(--text-muted)] truncate">
                        {activeSeatTag
                          ? `在线 ${activeSeatTag} · 双轨独立额度`
                          : purchasedSeats > 0
                            ? `已开通 ${purchasedSeats}x 席位 · 不扣钱包`
                            : "Gemini + Claude 双轨包月"}
                      </div>
                    </div>
                  </div>
                  {onOpenCloudSeatsPanel && (
                    <button
                      type="button"
                      data-testid="popover-open-seats-panel"
                      onClick={() => {
                        setOpen(false);
                        onOpenCloudSeatsPanel();
                      }}
                      className="text-[11px] font-semibold text-[var(--accent)] hover:underline shrink-0 cursor-pointer"
                    >
                      {hasSeatAccess ? "坐席面板 ›" : "去开通 ›"}
                    </button>
                  )}
                </div>

                {hasSeatAccess && (onLaunchCloudSeatHub || onLaunchCloudSeatTui) && (
                  <div className="grid grid-cols-2 gap-1.5">
                    {onLaunchCloudSeatHub && (
                      <button
                        type="button"
                        data-testid="popover-launch-seat-hub"
                        onClick={() => {
                          setOpen(false);
                          onLaunchCloudSeatHub();
                        }}
                        className="h-[26px] px-2 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11px] font-medium inline-flex items-center justify-center gap-1 cursor-pointer"
                      >
                        <Laptop className="h-3 w-3" />
                        <span>启动桌面坐席</span>
                      </button>
                    )}
                    {onLaunchCloudSeatTui && (
                      <button
                        type="button"
                        data-testid="popover-launch-seat-tui"
                        onClick={() => {
                          setOpen(false);
                          onLaunchCloudSeatTui();
                        }}
                        className="h-[26px] px-2 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] text-[11px] font-medium inline-flex items-center justify-center gap-1 cursor-pointer"
                      >
                        <Terminal className="h-3 w-3 text-[var(--accent)]" />
                        <span>终端坐席 TUI</span>
                      </button>
                    )}
                  </div>
                )}
              </div>
            )}

            {/* Smart Appended-Menu Banner */}
            {!isCli && appendedSummary.modelCount > 0 && (
              <div className="mx-0.5 my-0.5 px-2.5 py-1.5 rounded-[8.5px] border border-[var(--border)] bg-[var(--bg-subtle)]/70 text-[11px] leading-snug text-[var(--text-secondary)]">
                <span className="text-[var(--accent)] font-bold">✓</span> 你添加的{" "}
                <b className="text-[var(--text-primary)]">
                  {appendedSummary.vendorNames.slice(0, 2).join(" / ")}
                </b>
                （共 {appendedSummary.modelCount} 个模型）已自动注入软件下拉框，无需切走 Tako 也能随时点选。
              </div>
            )}

            {/* Subordinate BYOK Section */}
            {thirdPartyPlans.length > 0 && (
              <>
                <div className="px-2 pt-1.5 pb-0.5 border-t border-[var(--border)] text-[10.5px] font-semibold text-[var(--text-muted)]">
                  或将默认主力切为自带密钥
                </div>
                {thirdPartyPlans.map((p) => {
                  const selected = !isOfficialMode && activePlan?.id === p.id;
                  const modelHint =
                    p.sonnetModel || p.defaultUpstreamModel || p.models?.[0] || "";
                  return (
                    <button
                      key={p.id}
                      type="button"
                      data-testid={`popover-opt-plan-${clientKey}-${p.id}`}
                      onClick={() => pick(p.id)}
                      className={`w-full px-2.5 py-1.5 rounded-[8.5px] border text-left flex items-center justify-between gap-2 transition cursor-pointer ${
                        selected
                          ? "border-[var(--accent-border)] bg-[var(--accent-soft)]/60"
                          : "border-transparent hover:bg-[var(--bg-subtle)]"
                      }`}
                    >
                      <span className="inline-flex items-center gap-2 min-w-0">
                        <CleanProviderLogo
                          kind={p.kind}
                          name={p.name}
                          baseUrl={p.baseUrl}
                          protocol={p.protocol}
                          className="h-4 w-4"
                        />
                        <span className="text-[12px] font-medium text-[var(--text-primary)] truncate">
                          {p.name}
                        </span>
                      </span>
                      <span className="inline-flex items-center gap-1.5 shrink-0">
                        {modelHint && (
                          <span className="font-mono text-[10.5px] text-[var(--text-muted)] max-w-[96px] truncate">
                            {modelHint}
                          </span>
                        )}
                        {selected && (
                          <Check className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
                        )}
                      </span>
                    </button>
                  );
                })}
              </>
            )}

            {/* Footer: Pause Takeover + Manage Keys */}
            <div className="mt-0.5 pt-1 border-t border-[var(--border)] flex items-center justify-between gap-2 px-1">
              <button
                type="button"
                data-testid={`popover-opt-official-${clientKey}`}
                onClick={() => pick("__official__")}
                className="px-1.5 py-1 rounded-[6px] text-[11px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] transition cursor-pointer"
              >
                {isOfficialMode ? "✓ 当前为官方原版直连" : "暂停接管（恢复官方原版）"}
              </button>

              {onOpenPlansPage && (
                <button
                  type="button"
                  onClick={() => {
                    setOpen(false);
                    onOpenPlansPage();
                  }}
                  className="px-1.5 py-1 rounded-[6px] text-[11px] font-semibold text-[var(--accent)] hover:underline inline-flex items-center gap-0.5 cursor-pointer shrink-0"
                >
                  <Plus className="h-3 w-3" />
                  <span>管理密钥</span>
                </button>
              )}
            </div>
          </div>,
          document.body,
        )}
    </>
  );
}
