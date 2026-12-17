import { useEffect, useRef, useState } from "react";
import { AlertCircle, AlertTriangle, Check, Loader2 } from "lucide-react";
import type { SettingsPatch } from "../lib/api";

export const CONTEXT_WINDOW_MIN_TOKENS = 32_000;
export const CONTEXT_WINDOW_MAX_TOKENS = 1_000_000;
export const CONTEXT_WINDOW_WARN_THRESHOLD = 400_000;

export type ContextLengthOption =
  | "auto"
  | "128000"
  | "200000"
  | "400000"
  | "600000"
  | "1000000"
  | "custom";

export type ContextInputUnit = "k" | "tokens";

export interface ParsedCustomContext {
  valid: boolean;
  tokens: number | null;
  error: string | null;
  fixTo: number | null;
  fixLabel: string | null;
}

const PRESET_OPTIONS: {
  id: ContextLengthOption;
  label: string;
  tokens?: number;
  high?: boolean;
}[] = [
  { id: "auto", label: "自动(400K)" },
  { id: "128000", label: "128K", tokens: 128_000 },
  { id: "200000", label: "200K", tokens: 200_000 },
  { id: "400000", label: "400K", tokens: 400_000 },
  { id: "600000", label: "600K", tokens: 600_000, high: true },
  { id: "1000000", label: "1M", tokens: 1_000_000, high: true },
  { id: "custom", label: "自定义" },
];

const PRESET_TOKEN_SET = new Set<number>([128_000, 200_000, 400_000, 600_000, 1_000_000]);

export function parseCustomContextInput(
  rawInput: string,
  unit: ContextInputUnit,
): ParsedCustomContext {
  const raw = rawInput.trim().replace(/,/g, "");
  if (!raw) {
    return {
      valid: false,
      tokens: null,
      error: "请输入正整数数值（范围 32K – 1,000K）。",
      fixTo: 400_000,
      fixLabel: "设为 400K",
    };
  }
  if (!/^\d+$/.test(raw)) {
    return {
      valid: false,
      tokens: null,
      error: "格式无效：仅支持输入正整数，请移除符号或小数点。",
      fixTo: 400_000,
      fixLabel: "设为 400K",
    };
  }
  const num = Number(raw);
  const tokens = unit === "k" ? num * 1000 : num;
  if (!Number.isFinite(tokens) || tokens < CONTEXT_WINDOW_MIN_TOKENS) {
    return {
      valid: false,
      tokens,
      error: "低于允许下限：最小支持 32K（32,000 tokens），请调高后重试。",
      fixTo: CONTEXT_WINDOW_MIN_TOKENS,
      fixLabel: "设为 32K",
    };
  }
  if (tokens > CONTEXT_WINDOW_MAX_TOKENS) {
    return {
      valid: false,
      tokens,
      error: "超出允许上限：最大支持 1,000K（1,000,000 tokens），请调低后重试。",
      fixTo: CONTEXT_WINDOW_MAX_TOKENS,
      fixLabel: "设为 1M",
    };
  }
  return { valid: true, tokens, error: null, fixTo: null, fixLabel: null };
}

export function formatContextLengthLabel(
  option: ContextLengthOption,
  customTokens?: number | null,
): string {
  if (option === "auto") return "自动(400K)";
  if (option === "custom") {
    if (!customTokens) return "自定义";
    if (customTokens === 1_000_000) return "1M";
    if (customTokens % 1000 === 0) return `${customTokens / 1000}K`;
    return `${customTokens.toLocaleString("en-US")} tokens`;
  }
  const n = Number(option);
  return n === 1_000_000 ? "1M" : `${n / 1000}K`;
}

function resolveOptionFromSaved(saved: number | null | undefined): ContextLengthOption {
  if (saved == null) return "auto";
  if (PRESET_TOKEN_SET.has(saved)) {
    return String(saved) as ContextLengthOption;
  }
  return "custom";
}

function resolveDraftFromSaved(saved: number | null | undefined): {
  unit: ContextInputUnit;
  raw: string;
} {
  if (saved == null) {
    return { unit: "k", raw: "300" };
  }
  if (saved % 1000 === 0) {
    return { unit: "k", raw: String(saved / 1000) };
  }
  return { unit: "tokens", raw: String(saved) };
}

interface MaxContextLengthCardProps {
  savedMaxContextWindow: number | null | undefined;
  disabled: boolean;
  onSavePatch: (patch: SettingsPatch, note?: string) => Promise<void>;
}

export function MaxContextLengthCard({
  savedMaxContextWindow,
  disabled,
  onSavePatch,
}: MaxContextLengthCardProps) {
  const initialDraft = resolveDraftFromSaved(savedMaxContextWindow);
  const [option, setOption] = useState<ContextLengthOption>(() =>
    resolveOptionFromSaved(savedMaxContextWindow),
  );
  const [customUnit, setCustomUnit] = useState<ContextInputUnit>(initialDraft.unit);
  const [customRaw, setCustomRaw] = useState<string>(initialDraft.raw);
  const [localSaving, setLocalSaving] = useState(false);
  const [savedFlash, setSavedFlash] = useState(false);

  const inputRef = useRef<HTMLInputElement | null>(null);
  const flashTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const prevSavedRef = useRef<number | null | undefined>(savedMaxContextWindow);

  useEffect(() => {
    if (prevSavedRef.current === savedMaxContextWindow) return;
    prevSavedRef.current = savedMaxContextWindow;
    const nextOpt = resolveOptionFromSaved(savedMaxContextWindow);
    setOption(nextOpt);
    if (nextOpt === "custom") {
      const nextDraft = resolveDraftFromSaved(savedMaxContextWindow);
      setCustomUnit(nextDraft.unit);
      setCustomRaw(nextDraft.raw);
    }
  }, [savedMaxContextWindow]);

  useEffect(() => {
    return () => {
      if (flashTimerRef.current) clearTimeout(flashTimerRef.current);
    };
  }, []);

  const isBusy = disabled || localSaving;
  const isCustom = option === "custom";
  const parsed = isCustom ? parseCustomContextInput(customRaw, customUnit) : null;
  const customInvalid = isCustom && parsed != null && !parsed.valid;

  const activeTokens = isCustom
    ? parsed?.valid && parsed.tokens != null
      ? parsed.tokens
      : 0
    : option === "auto"
      ? 400_000
      : Number(option);

  const showHighWarn = !customInvalid && activeTokens > CONTEXT_WINDOW_WARN_THRESHOLD;

  const commitSave = async (nextTokens: number | null, label: string) => {
    if (isBusy) return;
    if (flashTimerRef.current) {
      clearTimeout(flashTimerRef.current);
      flashTimerRef.current = null;
    }
    setLocalSaving(true);
    setSavedFlash(false);
    try {
      await onSavePatch({ maxContextWindow: nextTokens }, `已更新最大上下文长度为 ${label}`);
      setSavedFlash(true);
      flashTimerRef.current = setTimeout(() => {
        setSavedFlash(false);
        flashTimerRef.current = null;
      }, 1800);
    } finally {
      setLocalSaving(false);
    }
  };

  const handleSelectOption = (nextOpt: ContextLengthOption, tokens?: number) => {
    if (isBusy) return;
    setOption(nextOpt);
    if (nextOpt === "custom") {
      setSavedFlash(false);
      if (savedMaxContextWindow != null && !PRESET_TOKEN_SET.has(savedMaxContextWindow)) {
        const draft = resolveDraftFromSaved(savedMaxContextWindow);
        setCustomUnit(draft.unit);
        setCustomRaw(draft.raw);
      }
      setTimeout(() => inputRef.current?.focus(), 20);
      return;
    }
    const nextVal = nextOpt === "auto" ? null : (tokens ?? Number(nextOpt));
    void commitSave(nextVal, formatContextLengthLabel(nextOpt));
  };

  const handleSwitchUnit = (nextUnit: ContextInputUnit) => {
    if (customUnit === nextUnit) return;
    const rawNum = Number(customRaw.trim().replace(/,/g, ""));
    setCustomUnit(nextUnit);
    if (nextUnit === "k") {
      if (Number.isFinite(rawNum) && rawNum >= 1000) {
        setCustomRaw(String(Math.round(rawNum / 1000)));
      }
    } else if (Number.isFinite(rawNum) && rawNum > 0 && rawNum < 10_000) {
      setCustomRaw(String(rawNum * 1000));
    }
  };

  const handleQuickFix = () => {
    const fixTokens = parsed?.fixTo ?? CONTEXT_WINDOW_MAX_TOKENS;
    setCustomRaw(
      customUnit === "k" ? String(Math.round(fixTokens / 1000)) : String(fixTokens),
    );
  };

  const handleApplyCustom = () => {
    if (!parsed?.valid || parsed.tokens == null || isBusy) return;
    const nextOpt = resolveOptionFromSaved(parsed.tokens);
    setOption(nextOpt);
    void commitSave(parsed.tokens, formatContextLengthLabel("custom", parsed.tokens));
  };

  return (
    <section
      data-testid="settings-max-context-card"
      aria-label="最大上下文长度"
      className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] px-[var(--density-panel-px)] pt-[13px] pb-[12px] flex flex-col"
    >
      {/* Compact Single Row: Title + Inline Feedback + Capsule Segmented Options */}
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-3">
        <div className="inline-flex items-center gap-2 min-w-0">
          <h2 className="text-[13.5px] font-semibold tracking-[-0.01em] text-[var(--text-primary)]">
            最大上下文长度
          </h2>
          {localSaving && (
            <span
              data-testid="ctx-inline-saving"
              className="inline-flex items-center gap-1 text-[11.5px] font-medium text-[var(--accent)] whitespace-nowrap"
            >
              <Loader2 className="h-3 w-3 animate-spin" />
              <span>同步中…</span>
            </span>
          )}
          {!localSaving && savedFlash && (
            <span
              data-testid="ctx-inline-saved"
              className="inline-flex items-center gap-1 text-[11.5px] font-medium text-[var(--success)] whitespace-nowrap"
            >
              <Check className="h-3 w-3" />
              <span>已生效</span>
            </span>
          )}
        </div>

        <div
          role="radiogroup"
          aria-label="最大上下文长度档位"
          className="inline-flex items-center p-[3px] rounded-[9px] bg-[var(--bg-pill)] border border-[var(--border)] shrink-0 gap-[2px] max-w-full flex-wrap"
        >
          {PRESET_OPTIONS.map((opt) => {
            const active = option === opt.id;
            const highActive = active && Boolean(opt.high);
            return (
              <button
                key={opt.id}
                type="button"
                role="radio"
                aria-checked={active}
                data-testid={`ctx-option-${opt.id}`}
                data-active={String(active)}
                data-high={opt.high ? "true" : undefined}
                disabled={isBusy}
                onClick={() => handleSelectOption(opt.id, opt.tokens)}
                className={`h-[28px] px-[11px] rounded-[7px] border-none text-[12px] tracking-[-0.005em] whitespace-nowrap inline-flex items-center justify-center gap-[5px] transition-[background-color,color,box-shadow] duration-150 tabular-nums cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed ${
                  active
                    ? highActive
                      ? "bg-[var(--bg-card)] text-[var(--warning)] font-semibold [box-shadow:var(--shadow-segment),inset_0_0_0_1px_var(--warning-border)]"
                      : "bg-[var(--bg-card)] text-[var(--text-primary)] font-semibold [box-shadow:var(--shadow-segment)]"
                    : "bg-transparent text-[var(--text-secondary)] hover:text-[var(--text-primary)] font-medium"
                }`}
              >
                {highActive && (
                  <span
                    aria-hidden="true"
                    className="w-[5px] h-[5px] rounded-full bg-[var(--warning)] shrink-0"
                  />
                )}
                <span>{opt.label}</span>
              </button>
            );
          })}
        </div>
      </div>

      {/* Lightweight Expandable Custom Input Row (only when 自定义 is active) */}
      {isCustom && parsed && (
        <div
          data-testid="ctx-custom-drawer"
          className="mt-[10px] pt-[10px] border-t border-[var(--border)] flex flex-col gap-[7px]"
        >
          <div className="flex flex-wrap items-center gap-[10px]">
            <span className="text-[12px] font-medium text-[var(--text-secondary)] whitespace-nowrap">
              自定义数值
            </span>

            <div
              className={`inline-flex items-center w-[214px] h-[32px] rounded-[8px] border pl-[10px] pr-[3px] gap-[6px] transition-[border-color,box-shadow] duration-150 ${
                customInvalid
                  ? "border-[var(--danger)] bg-[var(--danger-soft)] [box-shadow:0_0_0_3px_var(--danger-soft)]"
                  : "border-[var(--border-strong)] bg-[var(--bg-canvas)] focus-within:border-[var(--accent)] focus-within:[box-shadow:0_0_0_3px_var(--accent-soft)]"
              }`}
            >
              <input
                ref={inputRef}
                type="text"
                inputMode="numeric"
                data-testid="ctx-custom-input"
                value={customRaw}
                disabled={isBusy}
                placeholder={customUnit === "k" ? "32 – 1000" : "32000 – 1000000"}
                aria-label="自定义最大上下文数值"
                onChange={(e) => setCustomRaw(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && parsed.valid && !isBusy) {
                    handleApplyCustom();
                  }
                }}
                className={`flex-1 min-w-0 w-full border-none outline-none bg-transparent text-[13px] font-semibold font-mono tabular-nums disabled:opacity-55 disabled:cursor-not-allowed ${
                  customInvalid ? "text-[var(--danger)]" : "text-[var(--text-primary)]"
                }`}
              />
              <div
                role="group"
                aria-label="输入单位"
                className="inline-flex items-center p-[2px] rounded-[6px] bg-[var(--bg-pill)] gap-[1px] shrink-0"
              >
                <button
                  type="button"
                  data-testid="ctx-unit-k"
                  data-active={String(customUnit === "k")}
                  disabled={isBusy}
                  onClick={() => handleSwitchUnit("k")}
                  className={`h-[22px] px-[7px] rounded-[4.5px] border-none text-[11px] transition-all duration-120 cursor-pointer ${
                    customUnit === "k"
                      ? "bg-[var(--bg-card)] text-[var(--text-primary)] font-semibold [box-shadow:var(--shadow-segment)]"
                      : "bg-transparent text-[var(--text-muted)] font-medium hover:text-[var(--text-primary)]"
                  }`}
                >
                  K
                </button>
                <button
                  type="button"
                  data-testid="ctx-unit-tokens"
                  data-active={String(customUnit === "tokens")}
                  disabled={isBusy}
                  onClick={() => handleSwitchUnit("tokens")}
                  className={`h-[22px] px-[7px] rounded-[4.5px] border-none text-[11px] transition-all duration-120 cursor-pointer ${
                    customUnit === "tokens"
                      ? "bg-[var(--bg-card)] text-[var(--text-primary)] font-semibold [box-shadow:var(--shadow-segment)]"
                      : "bg-transparent text-[var(--text-muted)] font-medium hover:text-[var(--text-primary)]"
                  }`}
                >
                  tokens
                </button>
              </div>
            </div>

            <span
              data-testid="ctx-custom-conversion"
              className="text-[12px] text-[var(--text-secondary)] whitespace-nowrap tabular-nums"
            >
              {parsed.valid && parsed.tokens != null ? (
                customUnit === "k" ? (
                  <>
                    ={" "}
                    <strong className="font-mono font-semibold text-[var(--text-primary)]">
                      {parsed.tokens.toLocaleString("en-US")}
                    </strong>{" "}
                    tokens
                  </>
                ) : (
                  <>
                    ≈{" "}
                    <strong className="font-mono font-semibold text-[var(--text-primary)]">
                      {parsed.tokens % 1000 === 0
                        ? `${parsed.tokens / 1000}K`
                        : `${(parsed.tokens / 1000).toFixed(1)}K`}
                    </strong>
                  </>
                )
              ) : parsed.tokens != null ? (
                <>
                  ={" "}
                  <strong className="font-mono font-semibold text-[var(--danger)]">
                    {parsed.tokens.toLocaleString("en-US")}
                  </strong>{" "}
                  tokens
                </>
              ) : (
                <span className="text-[var(--text-muted)]">请输入有效整数</span>
              )}
            </span>

            <span className="text-[11.5px] text-[var(--text-muted)] ml-auto whitespace-nowrap tabular-nums">
              支持 32K – 1M
            </span>

            <button
              type="button"
              data-testid="ctx-apply-custom"
              disabled={isBusy || customInvalid}
              onClick={handleApplyCustom}
              className="h-[32px] px-[14px] rounded-[8px] border-none bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold inline-flex items-center justify-center gap-[5px] transition-[background-color,opacity] duration-150 shrink-0 cursor-pointer disabled:opacity-42 disabled:cursor-not-allowed"
            >
              应用
            </button>
          </div>

          {customInvalid && parsed.error && (
            <div
              role="alert"
              data-testid="ctx-custom-error"
              className="flex flex-wrap items-center justify-between gap-[10px] text-[11.5px] text-[var(--danger)]"
            >
              <span className="inline-flex items-center gap-[6px] font-medium">
                <AlertCircle className="h-[13.5px] w-[13.5px] shrink-0" />
                <span>{parsed.error}</span>
              </span>
              <button
                type="button"
                data-testid="ctx-quick-fix"
                onClick={handleQuickFix}
                className="h-[23px] px-[9px] rounded-[6px] border border-[var(--danger-border)] bg-[var(--danger-soft)] text-[var(--danger)] text-[11px] font-semibold whitespace-nowrap cursor-pointer hover:brightness-95 transition-[filter] duration-120"
              >
                {parsed.fixLabel ?? "设为 1M"}
              </button>
            </div>
          )}
        </div>
      )}

      {/* Thin High-Consumption Warning Strip (ONLY when valid & > 400K) */}
      {showHighWarn && (
        <div
          role="status"
          data-testid="ctx-high-warn-strip"
          className="mt-[10px] py-[7px] px-[11px] rounded-[8px] border border-[var(--warning-border)] bg-[var(--warning-soft)] flex items-center gap-[7px] text-[11.5px] leading-[1.45] text-[var(--text-secondary)]"
        >
          <AlertTriangle className="h-[14px] w-[14px] text-[var(--warning)] shrink-0" />
          <span>
            <span className="text-[var(--warning)] font-semibold">高消耗提醒：</span>
            超过 400K 将显著增加 Token 消耗与响应耗时，部分模型在超长区间存在阶梯计费，建议按需开启。
          </span>
        </div>
      )}

      {/* Single Restrained Gray Caption */}
      <p className="mt-[9px] text-[11.5px] text-[var(--text-muted)] leading-[1.45]">
        实际按模型与平台支持上限自动适配，同步至 Claude、Codex、WorkBuddy
      </p>
    </section>
  );
}
