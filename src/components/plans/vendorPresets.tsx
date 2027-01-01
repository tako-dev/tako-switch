import { useId } from "react";
import { ShieldCheck } from "lucide-react";
import type {
  PlanKind,
  ProtocolDialect,
  QuotaTrackerSpec,
} from "../../lib/planLedgerApi";
import { TakoBrandMark } from "../BrandIcons";
import { CloudSeatBrandMark } from "../CloudSeatBrandMark";

export interface VendorTierDefaults {
  opus: string;
  sonnet: string;
  haiku: string;
}

export interface VendorPresetItem {
  id: string;
  name: string;
  hostLabel: string;
  baseUrl: string;
  anthropicBaseUrl?: string;
  protocol: ProtocolDialect;
  category: "mainstream" | "relay";
  defaultModel?: string;
  models: string[];
  tierDefaults: VendorTierDefaults;
  quotaTracker?: QuotaTrackerSpec;
}

export const VENDOR_PRESETS: ReadonlyArray<VendorPresetItem> = [
  {
    id: "deepseek",
    name: "DeepSeek",
    hostLabel: "api.deepseek.com · 双通道",
    baseUrl: "https://api.deepseek.com",
    anthropicBaseUrl: "https://api.deepseek.com/anthropic",
    protocol: "open_ai_chat",
    category: "mainstream",
    defaultModel: "deepseek-chat",
    models: ["deepseek-chat", "deepseek-reasoner"],
    tierDefaults: {
      opus: "deepseek-reasoner",
      sonnet: "deepseek-chat",
      haiku: "deepseek-chat",
    },
    quotaTracker: {
      mode: "http_probe",
      endpoint_path: "/user/balance",
      remain_json_path: "balance_infos.0.total_balance",
      total_json_path: null,
      currency_label: "CNY",
    },
  },
  {
    id: "glm",
    name: "智谱 GLM Coding Plan",
    hostLabel: "open.bigmodel.cn · 双通道",
    baseUrl: "https://open.bigmodel.cn/api/paas/v4",
    anthropicBaseUrl: "https://open.bigmodel.cn/api/anthropic",
    protocol: "open_ai_chat",
    category: "mainstream",
    defaultModel: "glm-5",
    models: ["glm-5", "glm-4.7", "glm-4.5-air"],
    tierDefaults: {
      opus: "glm-5",
      sonnet: "glm-5",
      haiku: "glm-4.5-air",
    },
  },
  {
    id: "kimi",
    name: "Kimi (月之暗面)",
    hostLabel: "api.moonshot.cn · 双通道",
    baseUrl: "https://api.moonshot.cn",
    anthropicBaseUrl: "https://api.moonshot.cn/anthropic",
    protocol: "open_ai_chat",
    category: "mainstream",
    defaultModel: "kimi-k2.5",
    models: ["kimi-k2.5", "kimi-k2-thinking", "kimi-k2-turbo-preview"],
    tierDefaults: {
      opus: "kimi-k2-thinking",
      sonnet: "kimi-k2.5",
      haiku: "kimi-k2-turbo-preview",
    },
    quotaTracker: {
      mode: "http_probe",
      endpoint_path: "/v1/users/me/balance",
      remain_json_path: "data.available_balance",
      total_json_path: null,
      currency_label: "CNY",
    },
  },
  {
    id: "qwen",
    name: "通义千问 Qwen",
    hostLabel: "dashscope.aliyuncs.com · 双通道",
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    anthropicBaseUrl: "https://dashscope.aliyuncs.com/apps/anthropic",
    protocol: "open_ai_chat",
    category: "mainstream",
    defaultModel: "qwen3-coder-plus",
    models: ["qwen3-coder-plus", "qwen3-max", "qwen-turbo"],
    tierDefaults: {
      opus: "qwen3-max",
      sonnet: "qwen3-coder-plus",
      haiku: "qwen-turbo",
    },
  },
  {
    id: "minimax",
    name: "MiniMax",
    hostLabel: "api.minimaxi.com · 双通道",
    baseUrl: "https://api.minimaxi.com/v1",
    anthropicBaseUrl: "https://api.minimaxi.com/anthropic",
    protocol: "open_ai_chat",
    category: "mainstream",
    defaultModel: "MiniMax-M2.5",
    models: ["MiniMax-M2.5", "MiniMax-M2", "MiniMax-M2-highspeed"],
    tierDefaults: {
      opus: "MiniMax-M2.5",
      sonnet: "MiniMax-M2.5",
      haiku: "MiniMax-M2-highspeed",
    },
  },
  {
    id: "anthropic",
    name: "Anthropic API",
    hostLabel: "api.anthropic.com",
    baseUrl: "https://api.anthropic.com",
    protocol: "anthropic_messages",
    category: "mainstream",
    defaultModel: "claude-sonnet-4-6",
    models: ["claude-opus-4-6", "claude-sonnet-4-6", "claude-haiku-4-5"],
    tierDefaults: {
      opus: "claude-opus-4-6",
      sonnet: "claude-sonnet-4-6",
      haiku: "claude-haiku-4-5",
    },
  },
  {
    id: "openai",
    name: "OpenAI API",
    hostLabel: "api.openai.com",
    baseUrl: "https://api.openai.com",
    protocol: "open_ai_chat",
    category: "mainstream",
    defaultModel: "gpt-5.2",
    models: ["gpt-5.2", "gpt-5.1-codex", "gpt-5-mini"],
    tierDefaults: {
      opus: "gpt-5.2",
      sonnet: "gpt-5.1-codex",
      haiku: "gpt-5-mini",
    },
  },
  {
    id: "gemini",
    name: "Google Gemini",
    hostLabel: "Gemini Developer API",
    baseUrl: "https://generativelanguage.googleapis.com",
    protocol: "gemini_native",
    category: "mainstream",
    defaultModel: "gemini-2.5-pro",
    models: ["gemini-2.5-pro", "gemini-2.5-flash", "gemini-2.5-flash-lite"],
    tierDefaults: {
      opus: "gemini-2.5-pro",
      sonnet: "gemini-2.5-flash",
      haiku: "gemini-2.5-flash-lite",
    },
  },
  {
    id: "openrouter",
    name: "OpenRouter",
    hostLabel: "openrouter.ai",
    baseUrl: "https://openrouter.ai/api",
    protocol: "open_ai_chat",
    category: "relay",
    defaultModel: "anthropic/claude-sonnet-4.5",
    models: [
      "anthropic/claude-sonnet-4.5",
      "deepseek/deepseek-r1",
      "google/gemini-2.5-flash",
    ],
    tierDefaults: {
      opus: "deepseek/deepseek-r1",
      sonnet: "anthropic/claude-sonnet-4.5",
      haiku: "google/gemini-2.5-flash",
    },
  },
  {
    id: "siliconflow",
    name: "硅基流动 SiliconFlow",
    hostLabel: "api.siliconflow.cn",
    baseUrl: "https://api.siliconflow.cn",
    protocol: "open_ai_chat",
    category: "relay",
    defaultModel: "deepseek-ai/DeepSeek-V3",
    models: [
      "deepseek-ai/DeepSeek-V3",
      "deepseek-ai/DeepSeek-R1",
      "Qwen/Qwen2.5-Coder-32B-Instruct",
    ],
    tierDefaults: {
      opus: "deepseek-ai/DeepSeek-R1",
      sonnet: "deepseek-ai/DeepSeek-V3",
      haiku: "Qwen/Qwen2.5-Coder-32B-Instruct",
    },
  },
  {
    id: "grok",
    name: "xAI Grok",
    hostLabel: "api.x.ai",
    baseUrl: "https://api.x.ai",
    protocol: "open_ai_chat",
    category: "relay",
    defaultModel: "grok-4",
    models: ["grok-4", "grok-3", "grok-3-mini"],
    tierDefaults: {
      opus: "grok-4",
      sonnet: "grok-3",
      haiku: "grok-3-mini",
    },
  },
];

export interface AssignableClientItem {
  key: string;
  label: string;
  shortLabel: string;
  isCli: boolean;
  family: "cli" | "ide" | "desktop";
  secondary?: boolean;
}

export const ASSIGNABLE_CLIENTS: ReadonlyArray<AssignableClientItem> = [
  { key: "claude-cli", label: "Claude Code", shortLabel: "Claude Code", isCli: true, family: "cli" },
  { key: "codex-cli", label: "Codex CLI", shortLabel: "Codex CLI", isCli: true, family: "cli" },
  { key: "agy-cli", label: "AGY CLI", shortLabel: "AGY CLI", isCli: true, family: "cli" },
  { key: "traex", label: "TraeX", shortLabel: "TraeX", isCli: true, family: "cli" },
  { key: "pi-cli", label: "Pi CLI", shortLabel: "Pi CLI", isCli: true, family: "cli", secondary: true },
  { key: "grok-cli", label: "Grok CLI", shortLabel: "Grok CLI", isCli: true, family: "cli", secondary: true },
  {
    key: "claude-code",
    label: "VS Code / Cursor Claude 插件",
    shortLabel: "Claude 插件",
    isCli: true,
    family: "ide",
  },
  { key: "claude", label: "Claude 桌面版", shortLabel: "Claude 桌面版", isCli: false, family: "desktop" },
  { key: "codex", label: "Codex", shortLabel: "Codex", isCli: false, family: "desktop" },
  { key: "antigravity", label: "Antigravity", shortLabel: "Antigravity", isCli: false, family: "desktop" },
  { key: "workbuddy", label: "WorkBuddy", shortLabel: "WorkBuddy", isCli: false, family: "desktop" },
];

export function findPresetForPlan(
  name?: string | null,
  baseUrl?: string | null,
  protocol?: ProtocolDialect | null,
): VendorPresetItem | null {
  const slug = detectVendorSlug(name, baseUrl, protocol);
  return VENDOR_PRESETS.find((p) => p.id === slug) ?? null;
}

const ANTHROPIC_PATH =
  "M4.709 15.955l4.72-2.647.08-.23-.08-.128H9.2l-.79-.048-2.698-.073-2.339-.097-2.266-.122-.571-.121L0 11.784l.055-.352.48-.321.686.06 1.52.103 2.278.158 1.652.097 2.449.255h.389l.055-.157-.134-.098-.103-.097-2.358-1.596-2.552-1.688-1.336-.972-.724-.491-.364-.462-.158-1.008.656-.722.881.06.225.061.893.686 1.908 1.476 2.491 1.833.365.304.145-.103.019-.073-.164-.274-1.355-2.446-1.446-2.49-.644-1.032-.17-.619a2.97 2.97 0 01-.104-.729L6.283.134 6.696 0l.996.134.42.364.62 1.414 1.002 2.229 1.555 3.03.456.898.243.832.091.255h.158V9.01l.128-1.706.237-2.095.23-2.695.08-.76.376-.91.747-.492.584.28.48.685-.067.444-.286 1.851-.559 2.903-.364 1.942h.212l.243-.242.985-1.306 1.652-2.064.73-.82.85-.904.547-.431h1.033l.76 1.129-.34 1.166-1.064 1.347-.881 1.142-1.264 1.7-.79 1.36.073.11.188-.02 2.856-.606 1.543-.28 1.841-.315.833.388.091.395-.328.807-1.969.486-2.309.462-3.439.813-.042.03.049.061 1.549.146.662.036h1.622l3.02.225.79.522.474.638-.079.485-1.215.62-1.64-.389-3.829-.91-1.312-.329h-.182v.11l1.093 1.068 2.006 1.81 2.509 2.33.127.578-.322.455-.34-.049-2.205-1.657-.851-.747-1.926-1.62h-.128v.17l.444.649 2.345 3.521.122 1.08-.17.353-.608.213-.668-.122-1.374-1.925-1.415-2.167-1.143-1.943-.14.08-.674 7.254-.316.37-.729.28-.607-.461-.322-.747.322-1.476.389-1.924.315-1.53.286-1.9.17-.632-.012-.042-.14.018-1.434 1.967-2.18 2.945-1.726 1.845-.414.164-.717-.37.067-.662.401-.589 2.388-3.036 1.44-1.882.93-1.086-.006-.158h-.055L4.132 18.56l-1.13.146-.487-.456.061-.746.231-.243 1.908-1.312-.006.006z";

const OPENAI_PATH =
  "M22.282 9.821a5.985 5.985 0 0 0-.516-4.91 6.046 6.046 0 0 0-6.51-2.9A6.065 6.065 0 0 0 4.981 4.18a5.985 5.985 0 0 0-3.998 2.9 6.046 6.046 0 0 0 .743 7.097 5.98 5.98 0 0 0 .51 4.911 6.051 6.051 0 0 0 6.515 2.9A5.985 5.985 0 0 0 13.26 24a6.056 6.056 0 0 0 5.772-4.206 5.99 5.99 0 0 0 3.997-2.9 6.056 6.056 0 0 0-.747-7.073zM13.26 22.43a4.476 4.476 0 0 1-2.876-1.04l.141-.081 4.779-2.758a.795.795 0 0 0 .392-.681v-6.737l2.02 1.168a.071.071 0 0 1 .038.052v5.583a4.504 4.504 0 0 1-4.494 4.494zM3.6 18.304a4.47 4.47 0 0 1-.535-3.014l.142.085 4.783 2.759a.771.771 0 0 0 .78 0l5.843-3.369v2.332a.08.08 0 0 1-.033.062L9.74 19.95a4.5 4.5 0 0 1-6.14-1.646zM2.34 7.896a4.485 4.485 0 0 1 2.366-1.973V11.6a.766.766 0 0 0 .388.676l5.815 3.355-2.02 1.168a.076.076 0 0 1-.071 0l-4.83-2.786A4.504 4.504 0 0 1 2.34 7.872zm16.597 3.855l-5.833-3.387L15.119 7.2a.076.076 0 0 1 .071 0l4.83 2.791a4.494 4.494 0 0 1-.676 8.105v-5.678a.79.79 0 0 0-.407-.667zm2.01-3.023l-.141-.085-4.774-2.782a.776.776 0 0 0-.785 0L9.409 9.23V6.897a.066.066 0 0 1 .028-.061l4.83-2.787a4.5 4.5 0 0 1 6.68 4.66zm-12.64 4.135l-2.02-1.164a.08.08 0 0 1-.038-.057V6.075a4.5 4.5 0 0 1 7.375-3.453l-.142.08L8.704 5.46a.795.795 0 0 0-.393.681zm1.097-2.365l2.602-1.5 2.607 1.5v2.999l-2.597 1.5-2.607-1.5z";

export function detectVendorSlug(
  name?: string | null,
  baseUrl?: string | null,
  protocol?: ProtocolDialect | null,
): string {
  const s = `${name ?? ""} ${baseUrl ?? ""}`.toLowerCase();
  if (s.includes("deepseek")) return "deepseek";
  if (s.includes("moonshot") || s.includes("kimi")) return "kimi";
  if (s.includes("bigmodel") || s.includes("glm") || s.includes("智谱")) return "glm";
  if (s.includes("dashscope") || s.includes("qwen") || s.includes("千问")) return "qwen";
  if (s.includes("minimax")) return "minimax";
  if (s.includes("openrouter")) return "openrouter";
  if (s.includes("siliconflow") || s.includes("硅基")) return "siliconflow";
  if (s.includes("x.ai") || s.includes("grok")) return "grok";
  if (s.includes("anthropic") || s.includes("claude")) return "anthropic";
  if (s.includes("googleapis") || s.includes("gemini")) return "gemini";
  if (s.includes("openai") || s.includes("gpt")) return "openai";
  if (protocol === "anthropic_messages") return "anthropic";
  if (protocol === "gemini_native") return "gemini";
  return "openai";
}

/**
 * Magpie-style crisp unboxed vector vendor mark (no heavy square background boxes).
 */
export function CleanProviderLogo({
  kind,
  name,
  baseUrl,
  protocol,
  className = "h-6 w-6",
}: {
  kind?: PlanKind | null;
  name?: string | null;
  baseUrl?: string | null;
  protocol?: ProtocolDialect | null;
  className?: string;
}) {
  const gradId = useId();

  if (kind === "tako_payg") {
    return <TakoBrandMark className={`${className} rounded-[6px] shrink-0`} />;
  }
  if (kind === "cloud_seats") {
    return <CloudSeatBrandMark className={`${className} shrink-0`} />;
  }
  if (kind === "official") {
    return (
      <span
        className={`${className} rounded-[6px] shrink-0 inline-flex items-center justify-center bg-[var(--bg-subtle)] text-[var(--text-secondary)]`}
      >
        <ShieldCheck className="h-3.5 w-3.5" />
      </span>
    );
  }

  const slug = detectVendorSlug(name, baseUrl, protocol);

  switch (slug) {
    case "deepseek":
      return (
        <svg viewBox="0 0 24 24" className={`${className} shrink-0`} aria-hidden="true">
          <path
            d="M21.2 11.3c-.7 4.9-4.6 8.2-9.7 8.2-4.8 0-8.6-3.1-8.6-7.2 0-3.1 2.1-5.6 5.2-6.6-.8 1.6-.3 3.5 1.3 4.2 1.7.7 3.8 0 4.9-1.6.9-1.3 2.6-2.2 4.3-2.3-1.4 1.3-1.4 3.5.3 4.2 1 .4 1.8.8 2.3 1.1Z"
            fill="#3B66F5"
          />
          <circle cx="14.5" cy="11.6" r="1.05" fill="#ffffff" />
          <path
            d="M7.6 15.1c2.2 1.4 5.4 1.3 7.6-.3"
            stroke="#ffffff"
            strokeWidth="1.4"
            strokeLinecap="round"
            fill="none"
          />
        </svg>
      );
    case "kimi":
      return (
        <svg viewBox="0 0 24 24" className={`${className} shrink-0 text-[var(--text-primary)]`} aria-hidden="true">
          <path
            d="M5.2 5.2v13.6M5.2 12.2L14.4 5.2M8.8 9.6l6.4 9.2"
            stroke="currentColor"
            strokeWidth="2.4"
            strokeLinecap="round"
            strokeLinejoin="round"
            fill="none"
          />
          <circle cx="18.6" cy="5.8" r="2.1" fill="currentColor" />
        </svg>
      );
    case "glm":
      return (
        <svg viewBox="0 0 24 24" className={`${className} shrink-0`} aria-hidden="true">
          <circle cx="12" cy="12" r="2.1" fill="#2563EB" />
          <circle cx="12" cy="5.5" r="1.6" fill="#2563EB" />
          <circle cx="12" cy="18.5" r="1.6" fill="#2563EB" />
          <circle cx="5.5" cy="12" r="1.6" fill="#2563EB" />
          <circle cx="18.5" cy="12" r="1.6" fill="#2563EB" />
          <circle cx="7.4" cy="7.4" r="1.4" fill="#60A5FA" />
          <circle cx="16.6" cy="7.4" r="1.4" fill="#60A5FA" />
          <circle cx="7.4" cy="16.6" r="1.4" fill="#60A5FA" />
          <circle cx="16.6" cy="16.6" r="1.4" fill="#60A5FA" />
        </svg>
      );
    case "qwen":
      return (
        <svg viewBox="0 0 24 24" className={`${className} shrink-0`} aria-hidden="true">
          <rect x="2.5" y="2.5" width="19" height="19" rx="5.5" fill="var(--accent-soft)" />
          <circle cx="11.4" cy="11.4" r="4.6" fill="none" stroke="var(--accent)" strokeWidth="2.2" />
          <path d="M14.6 14.6L18 18" stroke="var(--accent)" strokeWidth="2.3" strokeLinecap="round" />
        </svg>
      );
    case "minimax":
      return (
        <svg viewBox="0 0 24 24" className={`${className} shrink-0`} aria-hidden="true">
          <path
            d="M3.5 13.5v-3M7 16.5v-9M10.5 18.5v-13M14 16.5v-9M17.5 19v-14M20.8 14v-4"
            stroke="#F43F5E"
            strokeWidth="2.1"
            strokeLinecap="round"
          />
        </svg>
      );
    case "anthropic":
      return (
        <svg viewBox="0 0 24 24" className={`${className} shrink-0`} aria-hidden="true">
          <path d={ANTHROPIC_PATH} fill="#D97757" />
        </svg>
      );
    case "gemini":
      return (
        <svg viewBox="0 0 24 24" className={`${className} shrink-0`} aria-hidden="true">
          <defs>
            <linearGradient id={gradId} x1="2" y1="2" x2="22" y2="22" gradientUnits="userSpaceOnUse">
              <stop offset="0%" stopColor="#4285F4" />
              <stop offset="55%" stopColor="#9B72CB" />
              <stop offset="100%" stopColor="#D96570" />
            </linearGradient>
          </defs>
          <path
            d="M12 2C12.6 7.4 16.6 11.4 22 12C16.6 12.6 12.6 16.6 12 22C11.4 16.6 7.4 12.6 2 12C7.4 11.4 11.4 7.4 12 2Z"
            fill={`url(#${gradId})`}
          />
        </svg>
      );
    case "openrouter":
      return (
        <svg viewBox="0 0 24 24" className={`${className} shrink-0 text-[var(--text-primary)]`} aria-hidden="true">
          <path
            d="M11 6.5a5.5 5.5 0 1 0 0 11h8.5M15.5 9.5l4-3-4-3M14.5 14.5l5 3-5 3"
            fill="none"
            stroke="currentColor"
            strokeWidth="2.2"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      );
    case "siliconflow":
      return (
        <svg viewBox="0 0 24 24" className={`${className} shrink-0`} aria-hidden="true">
          <rect x="3" y="13" width="11" height="5" rx="2" fill="#6D28D9" />
          <rect x="10" y="6" width="11" height="5" rx="2" fill="#8B5CF6" />
        </svg>
      );
    case "grok":
      return (
        <svg viewBox="0 0 24 24" className={`${className} shrink-0 text-[var(--text-primary)]`} aria-hidden="true">
          <circle
            cx="12"
            cy="12"
            r="7.5"
            fill="none"
            stroke="currentColor"
            strokeWidth="2.1"
            strokeDasharray="33 10"
            strokeLinecap="round"
          />
          <path d="M6.8 17.2L17.6 6.4" stroke="currentColor" strokeWidth="2.3" strokeLinecap="round" />
        </svg>
      );
    default:
      return (
        <svg viewBox="0 0 24 24" className={`${className} shrink-0 text-[var(--text-primary)]`} aria-hidden="true">
          <path d={OPENAI_PATH} fill="currentColor" />
        </svg>
      );
  }
}
