import { useId } from "react";
import antigravityIcon from "../assets/icons/antigravity.png";
import workbuddyIcon from "../assets/icons/workbuddy.png";
import type { AppId, CliToolId, IdeEditorId, IdePluginId } from "../lib/api";

export function TakoBrandMark({ className = "h-7 w-7" }: { className?: string }) {
  return (
    <svg
      viewBox="0 0 1024 1024"
      fill="none"
      className={className}
      role="img"
      aria-label="Tako"
    >
      <rect width="1024" height="1024" rx="240" fill="#EF6B5A" />
      <rect x="295" y="570" width="56" height="180" rx="28" fill="#FFBCB5" />
      <rect x="381" y="570" width="56" height="210" rx="28" fill="#FFBCB5" />
      <rect x="484" y="570" width="56" height="230" rx="28" fill="#FFBCB5" />
      <rect x="587" y="570" width="56" height="210" rx="28" fill="#FFBCB5" />
      <rect x="673" y="570" width="56" height="180" rx="28" fill="#FFBCB5" />
      <ellipse cx="512" cy="400" rx="260" ry="240" fill="#FFBCB5" />
      <ellipse cx="420" cy="410" rx="50" ry="54" fill="white" />
      <ellipse cx="430" cy="420" rx="28" ry="30" fill="#2D3436" />
      <circle cx="416" cy="400" r="12" fill="white" />
      <ellipse cx="604" cy="410" rx="50" ry="54" fill="white" />
      <ellipse cx="614" cy="420" rx="28" ry="30" fill="#2D3436" />
      <circle cx="600" cy="400" r="12" fill="white" />
      <path
        d="M 470 480 Q 512 516 554 480"
        stroke="#E07060"
        strokeWidth="12"
        fill="none"
        strokeLinecap="round"
      />
      <ellipse cx="348" cy="460" rx="34" ry="22" fill="#F09088" opacity="0.6" />
      <ellipse cx="676" cy="460" rx="34" ry="22" fill="#F09088" opacity="0.6" />
    </svg>
  );
}

/**
 * Clean, single-layer brand icon without redundant white/border/shadow tile wrappers.
 * Default size is 20px (`h-5 w-5`) for sidebar navigation; pass `h-7 w-7` for headers.
 */
export function AppBrandIcon({
  appId,
  className = "h-5 w-5",
}: {
  appId: AppId;
  className?: string;
}) {
  const codexGradId = useId();
  const radiusClass = /\brounded(?:-[^\s]+)?\b/.test(className) ? "" : "rounded-[6px]";

  if (appId === "dsh-tako") {
    return (
      <span
        className={`${className} ${radiusClass} shrink-0 overflow-hidden inline-flex items-center justify-center`}
      >
        <TakoBrandMark className="h-full w-full" />
      </span>
    );
  }

  if (appId === "codex") {
    return (
      <span
        className={`${className} ${radiusClass} shrink-0 overflow-hidden inline-flex items-center justify-center bg-[#eef0ff] dark:bg-[#232846]`}
      >
        <svg viewBox="0 0 24 24" className="h-[88%] w-[88%]" aria-hidden="true">
          <defs>
            <linearGradient
              id={codexGradId}
              gradientUnits="userSpaceOnUse"
              x1="12"
              x2="12"
              y1="3"
              y2="21"
            >
              <stop stopColor="#9E93FF" />
              <stop offset="0.5" stopColor="#6B8CFF" />
              <stop offset="1" stopColor="#434CE6" />
            </linearGradient>
          </defs>
          <path
            d="M9.064 3.344a4.578 4.578 0 012.285-.312c1 .115 1.891.54 2.673 1.275.01.01.024.017.037.021a.09.09 0 00.043 0 4.55 4.55 0 013.046.275l.047.022.116.057a4.581 4.581 0 012.188 2.399c.209.51.313 1.041.315 1.595a4.24 4.24 0 01-.134 1.223.123.123 0 00.03.115c.594.607.988 1.33 1.183 2.17.289 1.425-.007 2.71-.887 3.854l-.136.166a4.548 4.548 0 01-2.201 1.388.123.123 0 00-.081.076c-.191.551-.383 1.023-.74 1.494-.9 1.187-2.222 1.846-3.711 1.838-1.187-.006-2.239-.44-3.157-1.302a.107.107 0 00-.105-.024c-.388.125-.78.143-1.204.138a4.441 4.441 0 01-1.945-.466 4.544 4.544 0 01-1.61-1.335c-.152-.202-.303-.392-.414-.617a5.81 5.81 0 01-.37-.961 4.582 4.582 0 01-.014-2.298.124.124 0 00.006-.056.085.085 0 00-.027-.048 4.467 4.467 0 01-1.034-1.651 3.896 3.896 0 01-.251-1.192 5.189 5.189 0 01.141-1.6c.337-1.112.982-1.985 1.933-2.618.212-.141.413-.251.601-.33.215-.089.43-.164.646-.227a.098.098 0 00.065-.066 4.51 4.51 0 01.829-1.615 4.535 4.535 0 011.837-1.388zm3.482 10.565a.637.637 0 000 1.272h3.636a.637.637 0 100-1.272h-3.636zM8.462 9.23a.637.637 0 00-1.106.631l1.272 2.224-1.266 2.136a.636.636 0 101.095.649l1.454-2.455a.636.636 0 00.005-.64L8.462 9.23z"
            fill={`url(#${codexGradId})`}
          />
        </svg>
      </span>
    );
  }

  if (appId === "claude") {
    return (
      <span
        className={`${className} ${radiusClass} shrink-0 overflow-hidden inline-flex items-center justify-center bg-[#D97757]`}
      >
        <svg viewBox="0 0 24 24" className="h-[68%] w-[68%]" aria-hidden="true">
          <path
            d="M4.709 15.955l4.72-2.647.08-.23-.08-.128H9.2l-.79-.048-2.698-.073-2.339-.097-2.266-.122-.571-.121L0 11.784l.055-.352.48-.321.686.06 1.52.103 2.278.158 1.652.097 2.449.255h.389l.055-.157-.134-.098-.103-.097-2.358-1.596-2.552-1.688-1.336-.972-.724-.491-.364-.462-.158-1.008.656-.722.881.06.225.061.893.686 1.908 1.476 2.491 1.833.365.304.145-.103.019-.073-.164-.274-1.355-2.446-1.446-2.49-.644-1.032-.17-.619a2.97 2.97 0 01-.104-.729L6.283.134 6.696 0l.996.134.42.364.62 1.414 1.002 2.229 1.555 3.03.456.898.243.832.091.255h.158V9.01l.128-1.706.237-2.095.23-2.695.08-.76.376-.91.747-.492.584.28.48.685-.067.444-.286 1.851-.559 2.903-.364 1.942h.212l.243-.242.985-1.306 1.652-2.064.73-.82.85-.904.547-.431h1.033l.76 1.129-.34 1.166-1.064 1.347-.881 1.142-1.264 1.7-.79 1.36.073.11.188-.02 2.856-.606 1.543-.28 1.841-.315.833.388.091.395-.328.807-1.969.486-2.309.462-3.439.813-.042.03.049.061 1.549.146.662.036h1.622l3.02.225.79.522.474.638-.079.485-1.215.62-1.64-.389-3.829-.91-1.312-.329h-.182v.11l1.093 1.068 2.006 1.81 2.509 2.33.127.578-.322.455-.34-.049-2.205-1.657-.851-.747-1.926-1.62h-.128v.17l.444.649 2.345 3.521.122 1.08-.17.353-.608.213-.668-.122-1.374-1.925-1.415-2.167-1.143-1.943-.14.08-.674 7.254-.316.37-.729.28-.607-.461-.322-.747.322-1.476.389-1.924.315-1.53.286-1.9.17-.632-.012-.042-.14.018-1.434 1.967-2.18 2.945-1.726 1.845-.414.164-.717-.37.067-.662.401-.589 2.388-3.036 1.44-1.882.93-1.086-.006-.158h-.055L4.132 18.56l-1.13.146-.487-.456.061-.746.231-.243 1.908-1.312-.006.006z"
            fill="#FFFFFF"
            fillRule="nonzero"
          />
        </svg>
      </span>
    );
  }

  if (appId === "workbuddy") {
    return (
      <span
        className={`${className} ${radiusClass} shrink-0 overflow-hidden inline-flex items-center justify-center bg-[#f8f9fc] ring-1 ring-inset ring-black/[0.11] dark:bg-[#1e2433] dark:ring-white/14`}
      >
        <img
          src={workbuddyIcon}
          alt="WorkBuddy"
          className="h-full w-full object-cover"
          draggable={false}
        />
      </span>
    );
  }

  return (
    <span
      className={`${className} ${radiusClass} shrink-0 overflow-hidden inline-flex items-center justify-center bg-[#f8f9fc] ring-1 ring-inset ring-black/[0.11] dark:bg-[#f8fafc] dark:ring-white/14`}
    >
      <img
        src={antigravityIcon}
        alt="Google Antigravity"
        className="h-full w-full object-cover"
        draggable={false}
      />
    </span>
  );
}

export function IdePluginIcon({
  pluginId,
  className = "h-5 w-5",
}: {
  pluginId: IdePluginId;
  className?: string;
}) {
  const mapped: AppId =
    pluginId === "claude-code"
      ? "claude"
      : pluginId === "codex"
        ? "codex"
        : "antigravity";
  return <AppBrandIcon appId={mapped} className={className} />;
}

export function IdeEditorIcon({
  editorId,
  className = "h-4 w-4",
}: {
  editorId: IdeEditorId;
  className?: string;
}) {
  if (editorId === "trae-cn") {
    return (
      <span
        className={`${className} shrink-0 rounded-[5px] inline-flex items-center justify-center bg-[#148563]/15 text-[#148563]`}
        aria-hidden="true"
      >
        <svg viewBox="0 0 24 24" className="h-[74%] w-[74%]" aria-hidden="true">
          <path
            d="M5 6.5h14v3.2h-5.3V19h-3.4V9.7H5V6.5z"
            fill="currentColor"
          />
        </svg>
      </span>
    );
  }

  if (editorId === "vscode" || editorId === "vscode-insiders") {
    const primary = editorId === "vscode-insiders" ? "#24BFA5" : "#007ACC";
    const accent = editorId === "vscode-insiders" ? "#169B84" : "#1F9CF0";
    return (
      <span
        className={`${className} shrink-0 rounded-[5px] inline-flex items-center justify-center`}
        style={{ backgroundColor: `${primary}1A` }}
      >
        <svg viewBox="0 0 24 24" className="h-[78%] w-[78%]" aria-hidden="true">
          <path
            d="M17.5 2.5L21 4.2v15.6l-3.5 1.7-8.7-8-4.1 3.1-1.7-.9V8.3l1.7-.9 4.1 3.1 8.7-8zM17 7.1l-5.2 4.9 5.2 4.9V7.1z"
            fill={accent}
          />
        </svg>
      </span>
    );
  }

  if (editorId === "cursor") {
    return (
      <span
        className={`${className} shrink-0 rounded-[5px] inline-flex items-center justify-center bg-black/85 dark:bg-white/15 text-white`}
      >
        <svg viewBox="0 0 24 24" className="h-[74%] w-[74%]" aria-hidden="true">
          <path
            d="M12 2.5L20.5 7.4v9.2L12 21.5 3.5 16.6V7.4L12 2.5zm0 2.4L6.2 8.2l5.8 3.3 5.8-3.3L12 4.9zm6.2 5.1L12.9 13v6l5.3-3.1V10z"
            fill="currentColor"
          />
        </svg>
      </span>
    );
  }

  // Windsurf
  return (
    <span
      className={`${className} shrink-0 rounded-[5px] inline-flex items-center justify-center bg-[#09B6A2]/15 text-[#09B6A2]`}
    >
      <svg viewBox="0 0 24 24" className="h-[78%] w-[78%]" aria-hidden="true">
        <path
          d="M4 17.5C6.5 12 9.2 7 12.2 6.5c2-.3 2.5 2.4 4.1 2.2 1.3-.2 2.4-1.5 3.7-3.2-1.4 5.2-3.9 9.5-7 10.2-2 .5-2.6-2-4.3-1.8-1.4.2-2.7 1.6-4.7 3.6z"
          fill="currentColor"
        />
      </svg>
    </span>
  );
}

export function CliToolIcon({
  toolId,
  className = "h-8 w-8",
  showBadge,
}: {
  toolId: CliToolId;
  className?: string;
  showBadge?: boolean;
}) {
  const isCompactSize = /\bh-(3|3\.5|4|5|6)\b/.test(className);
  const renderTerminalBadge = showBadge ?? !isCompactSize;
  const hasRadius = /\brounded(?:-[^\s]+)?\b/.test(className);
  const iconClassName = hasRadius
    ? className
    : `${className} ${isCompactSize ? "rounded-[5px]" : "rounded-[8px]"}`;

  const terminalCornerBadge = renderTerminalBadge ? (
    <span
      aria-hidden="true"
      data-cli-terminal-badge="true"
      className="absolute -bottom-[2px] -right-[2px] h-[12px] w-[16px] rounded-[4px] bg-[#18181b] dark:bg-[#0f172a] text-white inline-flex items-center justify-center ring-[1.5px] ring-[var(--bg-card)] shadow-[0_1px_2px_rgba(0,0,0,0.22)] dark:shadow-[inset_0_0_0_0.5px_rgba(255,255,255,0.22),0_1px_2px_rgba(0,0,0,0.4)] pointer-events-none"
    >
      <svg
        viewBox="0 0 12 8"
        className="h-[8px] w-[12px]"
        fill="none"
        aria-hidden="true"
      >
        <path
          d="M1.75 1.5L4.75 4L1.75 6.5"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
        <path
          d="M6.75 6.5H10.25"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeLinecap="round"
        />
      </svg>
    </span>
  ) : null;

  if (toolId === "claude-cli") {
    return (
      <span className="relative inline-flex shrink-0">
        <AppBrandIcon appId="claude" className={iconClassName} />
        {terminalCornerBadge}
      </span>
    );
  }
  if (toolId === "codex-cli") {
    return (
      <span className="relative inline-flex shrink-0">
        <AppBrandIcon appId="codex" className={iconClassName} />
        {terminalCornerBadge}
      </span>
    );
  }
  if (toolId === "agy-cli") {
    return (
      <span className="relative inline-flex shrink-0">
        <AppBrandIcon appId="antigravity" className={iconClassName} />
        {terminalCornerBadge}
      </span>
    );
  }
  if (toolId === "traex") {
    return (
      <span className="relative inline-flex shrink-0">
        <span
          className={`${iconClassName} shrink-0 inline-flex items-center justify-center text-white shadow-xs`}
          style={{
            background: "linear-gradient(135deg, #0d9488 0%, #059669 100%)",
          }}
          aria-hidden="true"
        >
          <svg viewBox="0 0 24 24" className="h-[68%] w-[68%]" aria-hidden="true">
            <path
              d="M3.5 6.8h8.6v2.4H9v8H6.5v-8H3.5V6.8zm9.6 0h2.8l1.9 3.3 1.9-3.3h2.8l-3.2 5.1 3.4 5.3h-2.8l-2.1-3.5-2.1 3.5h-2.8l3.4-5.3-3.2-5.1z"
              fill="currentColor"
            />
          </svg>
        </span>
        {terminalCornerBadge}
      </span>
    );
  }
  if (toolId === "pi-cli") {
    return (
      <span className="relative inline-flex shrink-0">
        <span
          className={`${iconClassName} shrink-0 inline-flex items-center justify-center text-white shadow-xs`}
          style={{
            background: "linear-gradient(135deg, #4f46e5 0%, #7c3aed 100%)",
          }}
          aria-hidden="true"
        >
          <svg viewBox="0 0 24 24" className="h-[64%] w-[64%]" aria-hidden="true">
            <path
              d="M5 7.2h14v2.3h-2.6v6.3c0 .9.3 1.3 1 1.3.4 0 .8-.1 1.2-.3l.5 2c-.7.3-1.5.5-2.4.5-1.9 0-2.9-1.1-2.9-3.2V9.5h-3.6v9.5H7.7V9.5H5V7.2z"
              fill="currentColor"
            />
          </svg>
        </span>
        {terminalCornerBadge}
      </span>
    );
  }
  // grok-cli
  return (
    <span className="relative inline-flex shrink-0">
      <span
        className={`${iconClassName} shrink-0 inline-flex items-center justify-center text-white ring-1 ring-inset ring-white/15 shadow-xs`}
        style={{
          background: "linear-gradient(135deg, #18181b 0%, #3f3f46 100%)",
        }}
        aria-hidden="true"
      >
        <svg viewBox="0 0 24 24" className="h-[68%] w-[68%]" aria-hidden="true">
          <circle
            cx="12"
            cy="12"
            r="7.4"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            strokeDasharray="34 10"
            strokeLinecap="round"
          />
          <path
            d="M7 17L17.4 6.6"
            fill="none"
            stroke="currentColor"
            strokeWidth="2.3"
            strokeLinecap="round"
          />
        </svg>
      </span>
      {terminalCornerBadge}
    </span>
  );
}
