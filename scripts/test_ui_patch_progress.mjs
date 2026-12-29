import assert from "node:assert/strict";
import test from "node:test";
import {
  advanceUiPatchProgress,
  applyUiPatchProgressEvent,
  formatUiPatchFailureNote,
} from "../src/lib/ui-patch-progress.ts";

function event(overrides = {}) {
  return {
    scope: "auto",
    action: "patch",
    stage: "patching",
    percent: 18,
    message: "检测到汉化版本更新，正在自动为 Claude Desktop 汉化中...",
    currentApp: "claude",
    ...overrides,
  };
}

test("auto-sync 18% milestone climbs to 40% then creeps instead of freezing forever", () => {
  const started = applyUiPatchProgressEvent(null, event({ percent: 18 }));
  assert.equal(started.progress.percent, 18);
  assert.equal(started.floor, 18);

  let progress = started.progress;
  for (let tick = 1; tick <= 20; tick += 1) {
    progress = advanceUiPatchProgress(progress, started.floor, tick);
  }
  assert.equal(progress.percent, 40, "smooth ceiling for an 18% milestone is 40%");

  // Long ASAR repack / codesign phases must keep moving slowly past 40% instead of looking stuck.
  for (let tick = 21; tick <= 240; tick += 1) {
    progress = advanceUiPatchProgress(progress, started.floor, tick);
  }
  assert.ok(progress.percent > 40, `expected creep past 40%, got ${progress.percent}`);
  assert.ok(progress.percent <= 92, `creep must stay below completion, got ${progress.percent}`);
});

test("terminal error event jumps to 100% so the progress card cannot stall at 40%", () => {
  const started = applyUiPatchProgressEvent(null, event({ percent: 18 }));
  const errored = applyUiPatchProgressEvent(started.progress, event({
    stage: "error",
    percent: 100,
    message: "自动更新汉化未完成：Claude Desktop：原始备份 SHA-256 校验不一致",
    currentApp: "claude",
  }));
  assert.equal(errored.progress.stage, "error");
  assert.equal(errored.progress.percent, 100);
  assert.equal(errored.floor, 100);

  // Terminal state must not be advanced further by the smooth timer.
  const afterTick = advanceUiPatchProgress(errored.progress, errored.floor, 12);
  assert.equal(afterTick.percent, 100);
  assert.equal(afterTick.stage, "error");
});

test("same-run non-terminal events never move backwards and new scopes reset progress", () => {
  const started = applyUiPatchProgressEvent(null, event({ percent: 24 }));
  const climbed = { ...started.progress, percent: 46 };
  const regressed = applyUiPatchProgressEvent(climbed, event({ percent: 24 }));
  assert.equal(regressed.progress.percent, 46, "same-run updates must stay monotonic");

  const manualRestart = applyUiPatchProgressEvent(regressed.progress, event({
    scope: "all",
    percent: 12,
    message: "正在同步 Codex / Claude / Antigravity 简体中文配置...",
    currentApp: null,
  }));
  assert.equal(manualRestart.progress.percent, 12, "new scope starts from its own percent");
  assert.equal(manualRestart.floor, 12);

  const done = applyUiPatchProgressEvent(manualRestart.progress, event({
    scope: "all",
    stage: "done",
    percent: 100,
    message: "三端简体中文汉化已完成",
    currentApp: null,
  }));
  assert.equal(done.progress.percent, 100);
  assert.equal(done.progress.stage, "done");

  // A new run with the same scope/action arriving while the previous terminal card is
  // still visible must restart from its own percent instead of being pinned at 100%.
  const rerun = applyUiPatchProgressEvent(done.progress, event({
    scope: "all",
    stage: "patching",
    percent: 24,
    message: "正在注入 Claude Desktop 简体中文词典并更新签名...",
    currentApp: "claude",
  }));
  assert.equal(rerun.progress.percent, 24);
  assert.equal(rerun.progress.stage, "patching");
});

test("formatUiPatchFailureNote surfaces readable per-app failure details", () => {
  const note = formatUiPatchFailureNote(
    [
      { appId: "claude", message: "原始备份 SHA-256 校验不一致" },
      { appId: "antigravity", message: "本地重签 Antigravity 超时（120 秒），已强制终止" },
    ],
    { claude: "Claude Desktop", antigravity: "Antigravity" },
  );
  assert.ok(note.startsWith("自动更新汉化未完成"));
  assert.ok(note.includes("Claude Desktop：原始备份 SHA-256 校验不一致"));
  assert.ok(note.includes("Antigravity：本地重签 Antigravity 超时"));
});
