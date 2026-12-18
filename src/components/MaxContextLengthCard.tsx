import { useEffect, useRef, useState } from "react";
import { AlertCircle, AlertTriangle, Check, Loader2 } from "lucide-react";
import { api, type ContextSync, type SettingsPatch } from "../lib/api";
import { CompactFloorHint, ContextOverrides } from "./ContextOverrides";

import {
  CONTEXT_WINDOW_MAX_TOKENS, CONTEXT_WINDOW_WARN_THRESHOLD, PRESET_OPTIONS, PRESET_TOKEN_SET,
  formatContextLengthLabel, parseCustomContextInput, resolveDraftFromSaved, resolveOptionFromSaved,
  type ContextInputUnit, type ContextLengthOption,
} from "../lib/context-length";

export * from "../lib/context-length";

interface MaxContextLengthCardProps {
  seriesOverrides?: SettingsPatch["seriesOverrides"];
  modelOverrides?: SettingsPatch["modelOverrides"];
  savedMaxContextWindow: number | null | undefined;
  disabled: boolean;
  onSavePatch: (patch: SettingsPatch, note?: string) => Promise<ContextSync | undefined>;
}

export function MaxContextLengthCard({
  savedMaxContextWindow,
  seriesOverrides,
  modelOverrides,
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
  const [pending, setPending] = useState<{ patch: SettingsPatch; failures: ContextSync["failures"] } | null>(null);
  const [codexUpdated, setCodexUpdated] = useState(false);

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

  const save = async (patch: SettingsPatch, note: string) => {
    if (isBusy) return false;
    if (flashTimerRef.current) {
      clearTimeout(flashTimerRef.current);
      flashTimerRef.current = null;
    }
    setLocalSaving(true);
    setSavedFlash(false);
    try {
      if (pending?.failures.codex) {
        await api.listContextModels().catch(() => undefined);
      }
      const report = await onSavePatch(patch, note);
      if (!report) throw new Error("未收到客户端同步结果");
      setCodexUpdated(report.codexUpdated);
      if (Object.keys(report.failures).length) {
        setPending({ patch, failures: report.failures });
        return true;
      }
      setPending(null);
      setSavedFlash(true);
      flashTimerRef.current = setTimeout(() => {
        setSavedFlash(false);
        flashTimerRef.current = null;
      }, 1800);
      return true;
    } catch {
      if ("maxContextWindow" in patch) setOption(resolveOptionFromSaved(savedMaxContextWindow));
      return false;
    } finally {
      setLocalSaving(false);
    }
  };

  const commitSave = (nextTokens: number | null, label: string) =>
    save({ maxContextWindow: nextTokens }, `已更新最大上下文长度为 ${label}`);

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
              <span>已保存</span>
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

      {pending && (
        <div role="alert" className="mt-2 rounded-lg border border-[var(--warning-border)] bg-[var(--warning-soft)] p-2 text-xs text-[var(--text-secondary)] [overflow-wrap:anywhere]">
          <strong>设置已保存，部分客户端未同步</strong>
          {Object.entries(pending.failures).map(([id, reason]) => (
            <div key={id}>{({ claude: "Claude", codex: "Codex", workbuddy: "WorkBuddy" } as Record<string, string>)[id] ?? id}：{reason}</div>
          ))}
          <button type="button" className="mt-1 font-semibold text-[var(--accent)]" disabled={isBusy}
            onClick={() => void save(pending.patch, "已重新同步上下文设置")}>重试同步</button>
        </div>
      )}
      {codexUpdated && <p role="status" className="mt-2 text-xs text-[var(--text-secondary)]">Codex 目录已更新，重启 Codex 后生效。</p>}
      <CompactFloorHint tokens={activeTokens} />
      <p className="mt-[9px] text-[11.5px] text-[var(--text-muted)] leading-[1.45]">
        实际按模型与平台支持上限自动适配，同步至 Claude、Codex、WorkBuddy
      </p>
      <ContextOverrides
        globalWindow={savedMaxContextWindow}
        series={seriesOverrides ?? {}}
        models={modelOverrides ?? {}}
        disabled={isBusy}
        globalWarning={showHighWarn}
        save={save}
      />
    </section>
  );
}
