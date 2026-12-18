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

export const PRESET_OPTIONS: {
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

export const PRESET_TOKEN_SET = new Set<number>([128_000, 200_000, 400_000, 600_000, 1_000_000]);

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

export function resolveOptionFromSaved(saved: number | null | undefined): ContextLengthOption {
  if (saved == null) return "auto";
  if (PRESET_TOKEN_SET.has(saved)) {
    return String(saved) as ContextLengthOption;
  }
  return "custom";
}

export function resolveDraftFromSaved(saved: number | null | undefined): {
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
