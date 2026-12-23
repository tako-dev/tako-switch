import type { AppId, AppMode, AppUpdateStatus, InstallProgressEvent } from "./api";

export function isTerminalInstallStage(stage: string): boolean {
  return stage === "done" || stage === "error" || stage === "cancelled";
}

/**
 * Guard the `install-progress` event stream against late/out-of-order
 * non-terminal heartbeat events (e.g. a 94% `installing` tick emitted while
 * the MSIX installer is finishing) that would otherwise cancel the terminal
 * clear timer and freeze the progress bar until Tako Switch restarts.
 */
export function shouldApplyInstallProgressEvent(
  current: InstallProgressEvent | undefined,
  incoming: InstallProgressEvent,
  isAppBusy: boolean,
): boolean {
  if (isTerminalInstallStage(incoming.stage)) {
    return true;
  }
  if (!isAppBusy) {
    return false;
  }
  if (current && isTerminalInstallStage(current.stage)) {
    return false;
  }
  return true;
}

/**
 * Simple Mode auto-configuration target when launching an unconfigured
 * (`official`) desktop client.
 *
 * Codex defaults to full-managed (`tako`) in Simple Mode so first launch works
 * out of the box without hitting the OpenAI login screen. Existing users who
 * already configured `fusion` or `tako` keep their current mode untouched.
 */
export function resolveSimpleLaunchTargetMode(
  appId: AppId,
  currentMode: AppMode,
  running = false,
): AppMode | null {
  if (running || appId === "dsh-tako" || currentMode !== "official") {
    return null;
  }
  return "tako";
}

/**
 * Detect Windows MSIX installer failures that automatically handed off to
 * Microsoft's native App Installer GUI (or retained the package for manual
 * install), so returning focus to Tako Switch refreshes install status.
 */
export function isExternalInstallerHandoffError(message: string): boolean {
  return (
    message.includes("Windows 原生安装窗口") ||
    message.includes("手动安装") ||
    message.includes("MSIX 安装等待超时")
  );
}

const PLATFORM_KEY_LABELS: Record<string, string> = {
  "macos-arm64": "Apple Silicon Mac (arm64)",
  "macos-x64": "Intel Mac (x86_64)",
  "macos-universal": "macOS 通用版",
  "windows-x64": "Windows (x64)",
  "windows-arm64": "Windows (arm64)",
};

export function formatHostPlatformLabel(os?: string, arch?: string): string {
  if (os === "macos" && arch === "x86_64") return "Intel Mac (x86_64)";
  if (os === "macos" && arch === "aarch64") return "Apple Silicon Mac (arm64)";
  if (os === "windows" && arch === "x86_64") return "Windows (x64)";
  if (os === "windows" && arch === "aarch64") return "Windows (arm64)";
  if (os && arch) return `${os}/${arch}`;
  return os || "当前系统架构";
}

export function formatUnsupportedPlatformMessage(
  appName: string,
  update?: Pick<AppUpdateStatus, "platformSupported" | "supportedPlatforms">,
  os?: string,
  arch?: string,
): string {
  const hostLabel = formatHostPlatformLabel(os, arch);
  const supported = (update?.supportedPlatforms ?? []).map(
    (key) => PLATFORM_KEY_LABELS[key] ?? key,
  );
  if (supported.length > 0) {
    return `${hostLabel} 暂不支持安装 ${appName}（当前仅提供：${supported.join("、")}）`;
  }
  return `${hostLabel} 暂不支持安装 ${appName}`;
}
