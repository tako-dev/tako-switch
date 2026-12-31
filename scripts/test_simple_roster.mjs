import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { foldCodexSeries } from "../src/lib/codex-series.ts";
import { resolveSimpleLaunchTargetMode } from "../src/lib/install-progress.ts";
import { traexEfforts, traexModelPatch } from "../src/lib/traex-efforts.ts";
import {
  SIMPLE_MODE_MODELS_BY_APP,
  extractServerSimpleIdsByApp,
  isSimpleNoiseModelId,
  resolveSimpleModeUnionIds,
} from "../src/lib/model-curated-filter.ts";

const root = fileURLToPath(new URL("../", import.meta.url));

test("retired duplicate SimpleOverviewPanel, UpdatePreviewModal, and simple-roster files are deleted", () => {
  assert.equal(
    existsSync(path.join(root, "src/components/SimpleOverviewPanel.tsx")),
    false,
    "SimpleOverviewPanel.tsx must be deleted (single unified OverviewPanel tree)",
  );
  assert.equal(
    existsSync(path.join(root, "src/components/UpdatePreviewModal.tsx")),
    false,
    "UpdatePreviewModal.tsx must be deleted (replaced by direct execution / silent hot-swap)",
  );
  assert.equal(
    existsSync(path.join(root, "src/lib/simple-roster.ts")),
    false,
    "simple-roster.ts must be deleted (curated filter lives in model-curated-filter.ts)",
  );

  const overviewSrc = readFileSync(path.join(root, "src/components/OverviewPanel.tsx"), "utf8");
  assert.ok(
    overviewSrc.includes('data-ui-mode={uiMode}'),
    "OverviewPanel must expose data-ui-mode for single-tree CSS subset projection",
  );
  assert.ok(
    overviewSrc.includes("tako-pro-only"),
    "OverviewPanel must mark pro-only controls with tako-pro-only",
  );
});

test("unknown Codex generations fold numerically without hiding model variants", () => {
  const result = foldCodexSeries(["gpt-9.2-orbit", "gpt-9.10-orbit", "gpt-10-mini", "gpt-9.2-orbit-pro"]);
  assert.deepEqual(result.latestIds, ["gpt-9.10-orbit"]);
  assert.deepEqual(result.foldedIds, ["gpt-9.2-orbit"]);
});

test("TraeX follows newly published levels, defaults and withdrawal", () => {
  const model = {
    id: "future-traex",
    reasoningDeclared: true,
    effortLevels: ["off", "none", "minimal", "high", "max"],
    defaultReasoningLevel: "minimal",
  };
  assert.deepEqual(traexEfforts(model).map((option) => option.id), ["none", "minimal", "high", "max"]);
  assert.deepEqual(traexModelPatch(model, "medium"), { model: model.id, effort: "minimal" });
  assert.deepEqual(traexEfforts({ ...model, effortLevels: [] }), []);
  assert.equal(traexEfforts().length, 4);
});

test("Simple Mode never auto-switches a running official session", () => {
  for (const id of ["antigravity", "codex", "claude", "workbuddy"]) {
    assert.equal(resolveSimpleLaunchTargetMode(id, "official", true), null);
    assert.equal(resolveSimpleLaunchTargetMode(id, "official", false), "tako");
    assert.equal(resolveSimpleLaunchTargetMode(id, "tako", true), null);
  }
});

test("extractServerSimpleIdsByApp prioritizes server recommended_models over featured_models and keeps cost-effective models", () => {
  const presets = {
    desktop: {
      antigravity: {
        featured_models: ["gemini-4-neon", "gemini-4-hydrogen", "gemini-4-carbon"],
        recommended_models: [
          "gemini-4-neon",
          "gemini-4-hydrogen",
          "gemini-4-carbon",
          "gemini-helium",
          "gemini-3.8-flash",
          "claude-opus-5-5",
          "claude-sonnet-5-5",
          "gpt-4o-mini-tts",
        ],
      },
      claude: {
        featured_models: ["claude-opus-5-5", "claude-sonnet-5-5"],
        recommended_models: [
          "claude-opus-5-5",
          "claude-sonnet-5-5",
          "claude-fable-5-2",
          "gpt-6.3-astra",
          "gemini-4-neon",
          "gpt-6.2-sol",
          "swe-2-1",
          "deepseek-v4.1-flash",
          "glm-5.4",
          "minimax-m4",
          "kimi-k3.1-pro",
          "whisper-1",
        ],
      },
      codex: {
        featured_models: ["gpt-6.3-astra", "gpt-6.2-astra", "gpt-6.2-sol"],
        recommended_models: [
          "gpt-6.3-astra",
          "gpt-6.2-sol",
          "gpt-6.2-astra",
          "claude-opus-5-5",
          "gemini-4-neon",
          "swe-2-1",
          "deepseek-v4.1-flash",
          "glm-5.4",
          "minimax-m4",
          "lyria-3.5",
        ],
      },
      workbuddy: {
        featured_models: ["gemini-4-neon", "gpt-6.3-astra"],
        recommended_models: [
          "gemini-4-neon",
          "claude-opus-5-5",
          "gpt-6.3-astra",
          "glm-5.4",
          "minimax-m4",
          "deepseek-v4.1-flash",
          "swe-2-1",
          "grok-imagine-video-1.5",
        ],
      },
    },
  };

  const result = extractServerSimpleIdsByApp(presets);
  assert.ok(result);

  assert.deepEqual(result.antigravity, [
    "gemini-4-neon",
    "gemini-4-hydrogen",
    "gemini-4-carbon",
    "gemini-helium",
    "gemini-3.8-flash",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
  ]);
  assert.deepEqual(result.claude, [
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "claude-fable-5-2",
    "gpt-6.3-astra",
    "gpt-6.2-sol",
    "gemini-4-neon",
    "swe-2-1",
    "deepseek-v4.1-flash",
    "glm-5.4",
    "minimax-m4",
    "kimi-k3.1-pro",
  ]);
  assert.deepEqual(result.codex, [
    "gpt-6.3-astra",
    "gpt-6.2-sol",
    "claude-opus-5-5",
    "gemini-4-neon",
    "swe-2-1",
    "deepseek-v4.1-flash",
    "glm-5.4",
    "minimax-m4",
  ]);
  assert.deepEqual(result.workbuddy, [
    "gemini-4-neon",
    "gpt-6.3-astra",
    "claude-opus-5-5",
    "glm-5.4",
    "minimax-m4",
    "deepseek-v4.1-flash",
    "swe-2-1",
  ]);

  const union = resolveSimpleModeUnionIds(result);
  assert.equal(union.has("deepseek-v4.1-flash"), true);
  assert.equal(union.has("glm-5.4"), true);
  assert.equal(union.has("minimax-m4"), true);
  assert.equal(union.has("kimi-k3.1-pro"), true);
  assert.equal(union.has("gemini-3.8-flash"), true);
  assert.equal(union.has("whisper-1"), false);
  assert.equal(union.has("lyria-3.5"), false);
});

test("extractServerSimpleIdsByApp falls back to featured_models when recommended_models is absent and honors pinned_models", () => {
  const presets = {
    desktop: {
      claude: {
        pinned_models: ["deepseek-v5-flash"],
        featured_models: ["claude-opus-5-5", "claude-sonnet-5-5"],
      },
    },
  };
  const result = extractServerSimpleIdsByApp(presets);
  assert.deepEqual(result?.claude, [
    "deepseek-v5-flash",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
  ]);
});

test("offline SIMPLE_MODE_MODELS_BY_APP retains DeepSeek Flash and Gemini 3.8 Flash", () => {
  assert.equal(SIMPLE_MODE_MODELS_BY_APP.antigravity?.includes("gemini-3.8-flash"), true);
  assert.equal(SIMPLE_MODE_MODELS_BY_APP.antigravity?.includes("gemini-helium"), true);
  assert.equal(SIMPLE_MODE_MODELS_BY_APP.claude?.includes("deepseek-v4.1-flash"), true);
  assert.equal(SIMPLE_MODE_MODELS_BY_APP.codex?.includes("deepseek-v4.1-flash"), true);
  assert.equal(SIMPLE_MODE_MODELS_BY_APP.workbuddy?.includes("deepseek-v4.1-flash"), true);

  assert.equal(isSimpleNoiseModelId("gpt-4o-mini-tts"), true);
  assert.equal(isSimpleNoiseModelId("hy4flash-free"), true);
  assert.equal(isSimpleNoiseModelId("jev-preview"), true);
  assert.equal(isSimpleNoiseModelId("deepseek-v4.1-flash"), false);
  assert.equal(isSimpleNoiseModelId("glm-5.4"), false);
});
