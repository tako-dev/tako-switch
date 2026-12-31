import assert from "node:assert/strict";
import test from "node:test";
import { foldCodexSeries } from "../src/lib/codex-series.ts";
import { resolveSimpleLaunchTargetMode } from "../src/lib/install-progress.ts";
import { traexEfforts, traexModelPatch } from "../src/lib/traex-efforts.ts";
import {
  SIMPLE_MODE_MODELS_BY_APP,
  buildSimpleDynamicSubtitles,
  buildSimpleModelGuideItems,
  extractServerSimpleIdsByApp,
  isSimpleNoiseModelId,
  isSimpleTierLaunchable,
  resolveEffectiveHiddenApps,
  resolveVisibleSimpleAppIds,
  resolveSimpleModeUnionIds,
} from "../src/lib/simple-roster.ts";

test("unknown Codex generations fold numerically without hiding model variants", () => {
  const result = foldCodexSeries(["gpt-9.2-orbit", "gpt-9.10-orbit", "gpt-10-mini", "gpt-9.2-orbit-pro"]);
  assert.deepEqual(result.latestIds, ["gpt-9.10-orbit"]);
  assert.deepEqual(result.foldedIds, ["gpt-9.2-orbit"]);
});

test("TraeX follows newly published levels, defaults and withdrawal", () => {
  const model = { id: "future-traex", reasoningDeclared: true, effortLevels: ["off", "none", "minimal", "high", "max"], defaultReasoningLevel: "minimal" };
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

  // Antigravity retains Gemini 3.8 Flash and filters TTS noise
  assert.deepEqual(result.antigravity, [
    "gemini-4-neon",
    "gemini-4-hydrogen",
    "gemini-4-carbon",
    "gemini-helium",
    "gemini-3.8-flash",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
  ]);

  // Claude keeps native family order (Claude -> GPT -> Gemini -> cost-effective in server order) and strips noise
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

  // Codex preserves #84 series folding (gpt-6.2-astra folded behind gpt-6.3-astra) while keeping budget models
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

  // WorkBuddy keeps Gemini -> GPT -> Claude -> cost-effective in server order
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

test("buildSimpleDynamicSubtitles and buildSimpleModelGuideItems keep objective role copy without hardcoded model stuffing", () => {
  const labels = {
    antigravity: ["Gemini 4 Neon", "Gemini 4 Hydrogen", "Gemini 4 Carbon", "Gemini Helium", "Gemini 3.8 Flash", "Claude Opus 5.5"],
    workbuddy: ["Gemini 4 Neon", "GPT-6.3 Astra", "Claude Opus 5.5", "DeepSeek V4.1 Flash", "GLM 5.4"],
    claude: ["Claude Opus 5.5", "Claude Sonnet 5.5", "DeepSeek V4.1 Flash", "GLM 5.4"],
    codex: ["GPT-6.3 Astra", "GPT-6.2 Sol", "DeepSeek V4.1 Flash"],
  };

  const subtitles = buildSimpleDynamicSubtitles(labels);
  for (const val of Object.values(subtitles).filter(Boolean)) {
    assert.ok(!val.includes("另含"), `Subtitle must not splice '另含 ...': ${val}`);
    assert.ok(!val.includes("内置 Gemini"), `Subtitle must not claim '内置 Gemini ...': ${val}`);
    assert.ok(!val.includes("硬核数学推导"), `Subtitle must not contain opinionated blurb: ${val}`);
  }

  const guide = buildSimpleModelGuideItems(labels);
  const agy = guide.find((item) => item.appId === "antigravity");
  const wb = guide.find((item) => item.appId === "workbuddy");
  const claude = guide.find((item) => item.appId === "claude");
  const codex = guide.find((item) => item.appId === "codex");

  assert.equal(agy?.models.includes("Gemini 3.8 Flash"), true);
  assert.equal(agy?.models.includes("Gemini Helium"), true);
  assert.equal(wb?.models.includes("DeepSeek V4.1 Flash"), true);
  assert.equal(wb?.models.includes("GLM 5.4"), true);
  assert.equal(claude?.models.includes("DeepSeek V4.1 Flash"), true);
  assert.equal(codex?.models.includes("DeepSeek V4.1 Flash"), true);
  for (const item of guide) {
    assert.ok(!item.title.includes("仅科研"), `Guide title must not say '仅科研': ${item.title}`);
    assert.ok(!item.price.includes("约 ¥0."), `Guide price must not fabricate per-turn price: ${item.price}`);
  }

  // Offline empty labels preserve version-agnostic fallbacks without throwing
  const offlineSubtitles = buildSimpleDynamicSubtitles({});
  assert.deepEqual(offlineSubtitles, {});
  const offlineGuide = buildSimpleModelGuideItems({});
  assert.equal(
    offlineGuide.find((item) => item.appId === "workbuddy")?.models.includes("DeepSeek V4.1 Flash"),
    true,
  );
});

test("resolveEffectiveHiddenApps mirrors the never-hide-everything normalization", () => {
  const all = ["antigravity", "workbuddy", "dsh-tako", "claude", "codex"];
  assert.deepEqual([...resolveEffectiveHiddenApps(undefined, all)], []);
  assert.deepEqual([...resolveEffectiveHiddenApps(null, all)], []);
  assert.deepEqual([...resolveEffectiveHiddenApps(["workbuddy"], all)], ["workbuddy"]);
  // Hiding every present client is treated as "nothing hidden" (blank home is worse)
  assert.deepEqual([...resolveEffectiveHiddenApps(all, all)], []);
  // A subset of present clients still applies normally
  assert.deepEqual(
    [...resolveEffectiveHiddenApps(["workbuddy", "claude"], all)],
    ["workbuddy", "claude"],
  );
  // Unknown ids in hiddenApps must not trick the guard: when every present
  // client is hidden the normalization still fires regardless of stale entries
  assert.deepEqual(
    [...resolveEffectiveHiddenApps(["workbuddy", "bogus"], ["workbuddy"])],
    [],
  );
});

test("resolveVisibleSimpleAppIds honors hiddenApps and never returns an empty list", () => {
  const rows = ["antigravity", "workbuddy", "dsh-tako", "claude", "codex"];
  const hidden = (ids) => new Set(ids);

  // Normal case: hidden apps drop out, others stay in row order
  assert.deepEqual(
    resolveVisibleSimpleAppIds(rows, hidden(["workbuddy", "claude"]), true),
    ["antigravity", "dsh-tako", "codex"],
  );
  // Regression: hidden WorkBuddy must not reappear even when installed
  assert.equal(
    resolveVisibleSimpleAppIds(rows, hidden(["workbuddy"]), true).includes("workbuddy"),
    false,
  );
  // Uninstalled WorkBuddy drops out of a non-empty list
  assert.deepEqual(
    resolveVisibleSimpleAppIds(rows, hidden([]), false),
    ["antigravity", "dsh-tako", "claude", "codex"],
  );
  // Edge: hiding everything except an uninstalled WorkBuddy must not blank the
  // list — the installed-only rule yields and the install card stays as a way forward
  assert.deepEqual(
    resolveVisibleSimpleAppIds(rows, hidden(["antigravity", "dsh-tako", "claude", "codex"]), false),
    ["workbuddy"],
  );
  // All-hidden input normalized upstream still renders the full list
  assert.deepEqual(
    resolveVisibleSimpleAppIds(rows, new Set(), true),
    rows,
  );
});

test("isSimpleTierLaunchable blocks shortcuts for hidden clients only", () => {
  assert.equal(isSimpleTierLaunchable("gemini", new Set(["antigravity"])), false);
  assert.equal(isSimpleTierLaunchable("gemini", new Set()), true);
  assert.equal(isSimpleTierLaunchable("claude", new Set(["claude"])), false);
  assert.equal(isSimpleTierLaunchable("gpt", new Set(["codex"])), false);
  // Hiding an unrelated client (or WorkBuddy, which has no tier) never blocks tiers
  assert.equal(isSimpleTierLaunchable("gemini", new Set(["workbuddy", "claude"])), true);
  assert.equal(isSimpleTierLaunchable("gpt", new Set(["workbuddy"])), true);
  assert.equal(isSimpleTierLaunchable("claude", new Set()), true);
});
