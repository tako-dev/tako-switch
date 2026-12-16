import assert from "node:assert/strict";
import test from "node:test";
import {
  isExternalInstallerHandoffError,
  isTerminalInstallStage,
  resolveSimpleLaunchTargetMode,
  shouldApplyInstallProgressEvent,
} from "../src/lib/install-progress.ts";

test("isTerminalInstallStage classifies terminal and active stages", () => {
  assert.equal(isTerminalInstallStage("done"), true);
  assert.equal(isTerminalInstallStage("error"), true);
  assert.equal(isTerminalInstallStage("cancelled"), true);
  assert.equal(isTerminalInstallStage("downloading"), false);
  assert.equal(isTerminalInstallStage("verifying"), false);
  assert.equal(isTerminalInstallStage("installing"), false);
  assert.equal(isTerminalInstallStage("configuring"), false);
});

test("shouldApplyInstallProgressEvent drops late non-terminal heartbeat events", () => {
  const installing94 = {
    appId: "codex",
    stage: "installing",
    percent: 94,
    message: "正在解压并注册 MSIX 安装包（已耗时约 64s）...",
  };
  const done100 = {
    appId: "codex",
    stage: "done",
    percent: 100,
    message: "安装升级完成",
  };
  const error0 = {
    appId: "codex",
    stage: "error",
    percent: 0,
    message: "安装失败",
  };

  // Normal active install accepts non-terminal events
  assert.equal(shouldApplyInstallProgressEvent(undefined, installing94, true), true);
  assert.equal(shouldApplyInstallProgressEvent(installing94, done100, true), true);

  // Late heartbeat arriving AFTER done/error must NEVER overwrite terminal state
  assert.equal(shouldApplyInstallProgressEvent(done100, installing94, true), false);
  assert.equal(shouldApplyInstallProgressEvent(error0, installing94, true), false);

  // Late heartbeat arriving AFTER invoke already settled (isAppBusy = false) must be dropped
  assert.equal(shouldApplyInstallProgressEvent(undefined, installing94, false), false);
  assert.equal(shouldApplyInstallProgressEvent(done100, installing94, false), false);

  // Terminal events are always accepted even if invoke already flipped busy=false
  assert.equal(shouldApplyInstallProgressEvent(installing94, done100, false), true);
  assert.equal(shouldApplyInstallProgressEvent(installing94, error0, false), true);
});

test("resolveSimpleLaunchTargetMode defaults Codex to full-managed tako without touching existing configs", () => {
  // Fresh/unconfigured clients in Simple Mode switch to full-managed tako
  assert.equal(resolveSimpleLaunchTargetMode("codex", "official"), "tako");
  assert.equal(resolveSimpleLaunchTargetMode("claude", "official"), "tako");
  assert.equal(resolveSimpleLaunchTargetMode("antigravity", "official"), "tako");

  // Existing Fusion or Tako configs are preserved untouched
  assert.equal(resolveSimpleLaunchTargetMode("codex", "fusion"), null);
  assert.equal(resolveSimpleLaunchTargetMode("codex", "tako"), null);
  assert.equal(resolveSimpleLaunchTargetMode("claude", "tako"), null);

  // DSH Tako does not need mode switching
  assert.equal(resolveSimpleLaunchTargetMode("dsh-tako", "official"), null);
});

test("isExternalInstallerHandoffError detects Windows App Installer fallback messages", () => {
  assert.equal(
    isExternalInstallerHandoffError(
      "自动静默安装 MSIX 失败：缺少管理员权限。已保留下载好的安装包并为你自动打开 Windows 原生安装窗口",
    ),
    true,
  );
  assert.equal(
    isExternalInstallerHandoffError("安装 MSIX 失败：可双击手动安装：C:\\foo\\ChatGPT-x64.msix"),
    true,
  );
  assert.equal(
    isExternalInstallerHandoffError("MSIX 安装等待超时，系统部署进程未正常返回"),
    true,
  );
  assert.equal(isExternalInstallerHandoffError("网络超时"), false);
});
