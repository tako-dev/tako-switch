import {
  Blocks,
  Globe,
  Languages,
  Monitor,
  Rocket,
  ShieldCheck,
  Smartphone,
  Sparkles,
  Terminal,
} from "lucide-react";
import type { AppId, CliToolId, IdeEditorId } from "../../lib/api";
import type { PackId, PlanKind, ProtocolDialect } from "../../lib/planLedgerApi";
import {
  AppBrandIcon,
  CliToolIcon,
  IdeEditorIcon,
  TakoBrandMark,
} from "../BrandIcons";
import { CloudSeatBrandMark } from "../CloudSeatBrandMark";
import { ModelFamilyIcon } from "../ModelIcons";

export type IconSize = "xs" | "sm" | "md" | "lg";

const SIZE_CLASSES: Record<IconSize, string> = {
  xs: "h-4 w-4 rounded-[4px]",
  sm: "h-5 w-5 rounded-[6px]",
  md: "h-7 w-7 rounded-[8px]",
  lg: "h-9 w-9 rounded-[10px]",
};

const INNER_ICON_CLASSES: Record<IconSize, string> = {
  xs: "h-2.5 w-2.5",
  sm: "h-3 w-3",
  md: "h-4 w-4",
  lg: "h-4.5 w-4.5",
};

const DESKTOP_APP_IDS = new Set<AppId>([
  "antigravity",
  "claude",
  "codex",
  "workbuddy",
  "dsh-tako",
]);

const CLI_TOOL_IDS = new Set<CliToolId>([
  "claude-cli",
  "codex-cli",
  "agy-cli",
  "traex",
  "pi-cli",
  "grok-cli",
]);

const IDE_EDITOR_IDS = new Set<IdeEditorId>([
  "vscode",
  "vscode-insiders",
  "cursor",
  "windsurf",
  "trae-cn",
]);

const CLIENT_ALIASES: Record<string, string> = {
  "claude-desktop": "claude",
  "codex-desktop": "codex",
  "claude-code": "claude-cli",
  agy: "antigravity",
};

const FRIENDLY_CLIENT_LABELS: Record<string, string> = {
  claude: "Claude Desktop",
  codex: "Codex",
  antigravity: "Antigravity",
  workbuddy: "WorkBuddy",
  "dsh-tako": "DSH Tako",
  "claude-cli": "Claude Code",
  "claude-code": "Claude 插件",
  "codex-cli": "Codex CLI",
  "agy-cli": "AGY CLI",
  traex: "TraeX",
  "pi-cli": "Pi CLI",
  "grok-cli": "Grok CLI",
  vscode: "VS Code",
  "vscode-insiders": "VS Code Insiders",
  cursor: "Cursor",
  windsurf: "Windsurf",
  "trae-cn": "Trae CN",
};

export function friendlyClientLabel(clientId: string): string {
  const key = clientId.toLowerCase().trim();
  if (FRIENDLY_CLIENT_LABELS[key]) return FRIENDLY_CLIENT_LABELS[key];
  const normalized = CLIENT_ALIASES[key] ?? key;
  return FRIENDLY_CLIENT_LABELS[normalized] ?? clientId;
}

export function ClientTargetIcon({
  clientId,
  size = "md",
  showCliBadge,
}: {
  clientId: string;
  size?: IconSize;
  showCliBadge?: boolean;
}) {
  const raw = clientId.toLowerCase().trim();
  const cls = SIZE_CLASSES[size];

  if (raw === "claude-code") {
    return (
      <span className="inline-flex items-center -space-x-1 shrink-0" aria-hidden="true">
        <IdeEditorIcon editorId="vscode" className={cls} />
        <AppBrandIcon
          appId="claude"
          className="h-3.5 w-3.5 rounded-[4px] ring-1 ring-[var(--bg-card)] shrink-0"
        />
      </span>
    );
  }

  const id = CLIENT_ALIASES[raw] ?? raw;

  if (DESKTOP_APP_IDS.has(id as AppId)) {
    return <AppBrandIcon appId={id as AppId} className={cls} />;
  }
  if (CLI_TOOL_IDS.has(id as CliToolId)) {
    return (
      <CliToolIcon
        toolId={id as CliToolId}
        className={cls}
        showBadge={showCliBadge ?? size !== "xs"}
      />
    );
  }
  if (IDE_EDITOR_IDS.has(id as IdeEditorId)) {
    return <IdeEditorIcon editorId={id as IdeEditorId} className={cls} />;
  }

  const FallbackIcon = id.includes("cli") ? Terminal : Monitor;
  return (
    <span
      className={`${cls} shrink-0 inline-flex items-center justify-center bg-[var(--accent-soft)] border border-[var(--accent-border)] text-[var(--accent)]`}
      aria-hidden="true"
    >
      <FallbackIcon className={INNER_ICON_CLASSES[size]} />
    </span>
  );
}

export function inferModelFamily(
  hint: string,
  protocol?: ProtocolDialect | null,
): string {
  const s = hint.toLowerCase();
  if (s.includes("deepseek")) return "DeepSeek";
  if (s.includes("moonshot") || s.includes("kimi")) return "Kimi";
  if (s.includes("glm") || s.includes("bigmodel") || s.includes("zhipu")) return "GLM";
  if (s.includes("minimax") || s.includes("abab")) return "MiniMax";
  if (s.includes("mimo")) return "MiMo";
  if (s.includes("grok") || s.includes("x.ai") || s.includes("xai")) return "Grok";
  if (s.includes("opus")) return "Opus";
  if (s.includes("haiku")) return "Haiku";
  if (s.includes("claude") || s.includes("anthropic") || s.includes("sonnet")) return "Claude";
  if (s.includes("gemini") || s.includes("googleapis") || s.includes("neon")) return "Gemini";
  if (s.includes("swe")) return "SWE";
  if (s.includes("openai") || s.includes("gpt") || s.includes("codex") || /\bo[134]\b/.test(s)) return "GPT";

  if (protocol === "anthropic_messages") return "Claude";
  if (protocol === "gemini_native") return "Gemini";
  if (protocol === "open_ai_chat" || protocol === "open_ai_responses") return "GPT";
  return "Other";
}

export function ModelNameIcon({
  model,
  size = "sm",
}: {
  model: string;
  size?: "sm" | "md";
}) {
  return <ModelFamilyIcon family={inferModelFamily(model)} size={size} />;
}

export function ComputePlanBrandIcon({
  kind,
  protocol,
  name,
  baseUrl,
  size = "md",
}: {
  kind?: PlanKind | null;
  protocol?: ProtocolDialect | null;
  name?: string | null;
  baseUrl?: string | null;
  size?: IconSize;
}) {
  const cls = SIZE_CLASSES[size];

  if (kind === "tako_payg") {
    return <TakoBrandMark className={`${cls} shrink-0`} />;
  }
  if (kind === "cloud_seats") {
    return <CloudSeatBrandMark className={`${cls} shrink-0`} />;
  }
  if (kind === "official") {
    const OfficialIcon = size === "xs" ? Globe : ShieldCheck;
    return (
      <span
        className={`${cls} shrink-0 inline-flex items-center justify-center bg-[var(--success-soft)] border border-[var(--success-border)] text-[var(--success)]`}
        aria-hidden="true"
      >
        <OfficialIcon className={INNER_ICON_CLASSES[size]} />
      </span>
    );
  }

  const family = inferModelFamily(`${name ?? ""} ${baseUrl ?? ""}`, protocol);
  if (size === "lg") {
    return (
      <span className="h-9 w-9 rounded-[10px] shrink-0 inline-flex items-center justify-center bg-[var(--bg-card)] border border-[var(--border)] shadow-[var(--shadow-card)]">
        <ModelFamilyIcon family={family} size="md" />
      </span>
    );
  }
  if (size === "xs") {
    return (
      <span className="h-4 w-4 shrink-0 inline-flex items-center justify-center overflow-hidden">
        <span className="scale-[0.8] inline-flex">
          <ModelFamilyIcon family={family} size="sm" />
        </span>
      </span>
    );
  }
  return <ModelFamilyIcon family={family} size={size === "sm" ? "sm" : "md"} />;
}

export function DynamicPackIconTile({ packId }: { packId: PackId }) {
  switch (packId) {
    case "cloud-seats":
      return <CloudSeatBrandMark className="h-7 w-7 shrink-0 rounded-[7px]" />;
    case "tako-cli":
      return (
        <span className="h-7 w-7 rounded-[7px] shrink-0 inline-flex items-center justify-center bg-[var(--accent-soft)] text-[var(--accent)]">
          <Terminal className="h-4 w-4" />
        </span>
      );
    case "client-harness":
      return (
        <span className="h-7 w-7 rounded-[7px] shrink-0 inline-flex items-center justify-center bg-[var(--coral-soft)] text-[var(--coral)]">
          <Languages className="h-4 w-4" />
        </span>
      );
    case "doctor-harness":
      return (
        <span className="relative h-7 w-7 shrink-0 inline-flex">
          <TakoBrandMark className="h-7 w-7 rounded-[7px]" />
          <span className="absolute -bottom-0.5 -right-0.5 h-3.5 w-3.5 rounded-full bg-[var(--accent)] text-[var(--on-accent)] ring-1 ring-[var(--bg-card)] inline-flex items-center justify-center">
            <Sparkles className="h-2 w-2" />
          </span>
        </span>
      );
    case "web-deploy":
      return (
        <span className="h-7 w-7 rounded-[7px] shrink-0 inline-flex items-center justify-center bg-[var(--note-tone-4-soft)] text-[var(--note-tone-4)]">
          <Globe className="h-4 w-4" />
        </span>
      );
    case "remote-and-hub":
      return (
        <span className="h-7 w-7 rounded-[7px] shrink-0 inline-flex items-center justify-center bg-[var(--warning-soft)] text-[var(--warning)]">
          <Smartphone className="h-4 w-4" />
        </span>
      );
  }
}

export function PackEcosystemBadges({ packId }: { packId: PackId }) {
  switch (packId) {
    case "cloud-seats":
      return (
        <div className="inline-flex items-center gap-1">
          <ModelFamilyIcon family="Gemini" size="sm" />
          <ModelFamilyIcon family="Claude" size="sm" />
        </div>
      );
    case "tako-cli":
      return (
        <div className="inline-flex items-center gap-1">
          <CliToolIcon toolId="claude-cli" className="h-4 w-4 rounded-[4px]" showBadge={false} />
          <CliToolIcon toolId="codex-cli" className="h-4 w-4 rounded-[4px]" showBadge={false} />
          <CliToolIcon toolId="agy-cli" className="h-4 w-4 rounded-[4px]" showBadge={false} />
        </div>
      );
    case "client-harness":
      return (
        <div className="inline-flex items-center gap-1">
          <IdeEditorIcon editorId="vscode" className="h-4 w-4" />
          <IdeEditorIcon editorId="cursor" className="h-4 w-4" />
          <IdeEditorIcon editorId="trae-cn" className="h-4 w-4" />
        </div>
      );
    case "doctor-harness":
      return (
        <div className="inline-flex items-center gap-1">
          <AppBrandIcon appId="claude" className="h-4 w-4 rounded-[4px]" />
          <AppBrandIcon appId="codex" className="h-4 w-4 rounded-[4px]" />
          <AppBrandIcon appId="antigravity" className="h-4 w-4 rounded-[4px]" />
        </div>
      );
    case "web-deploy":
      return (
        <span className="inline-flex items-center gap-1 text-[10px] px-1.5 py-0.5 rounded-[5px] bg-[var(--bg-card)] border border-[var(--border)] text-[var(--text-muted)]">
          <Rocket className="h-3 w-3 text-[var(--note-tone-4)]" />
          <span>EdgeOne</span>
        </span>
      );
    case "remote-and-hub":
      return (
        <span className="inline-flex items-center gap-1 text-[10px] px-1.5 py-0.5 rounded-[5px] bg-[var(--bg-card)] border border-[var(--border)] text-[var(--text-muted)]">
          <Blocks className="h-3 w-3 text-[var(--warning)]" />
          <span>MCP &amp; Skills</span>
        </span>
      );
  }
}
