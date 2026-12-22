import type { AppId, AppMode, InstallProgressEvent } from "./api";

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
