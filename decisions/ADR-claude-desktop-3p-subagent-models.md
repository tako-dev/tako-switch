# ADR: Claude Desktop 3p Subagent Tier & Non-Claude Model Routing

## Context

In Claude Desktop 3p (`deploymentMode: "3p"` with `inferenceProvider: "gateway"`), Claude Desktop launches Claude Code (`claude.exe`) with three external behaviors that break subagents if unaccounted for:

1. **`sessionEnvVars()` zeroes all tier defaults before reading `inferenceModels`**: Claude Desktop sets `ANTHROPIC_DEFAULT_{OPUS,SONNET,HAIKU,FABLE}_MODEL=""` and backfills each tier strictly from `inferenceModels[].anthropicFamilyTier` (`isFamilyDefault`). Omitting a `claude-haiku-*` model leaves `ANTHROPIC_DEFAULT_HAIKU_MODEL=""` and omits Haiku from `availableModels`, causing `model: "haiku"` / Explore subagents to silently fall back to the main session model (e.g. Opus).
2. **`WAr()` enforces `availableModelsMatch: "exact"` over `inferenceModels[].name`**: Non-Claude models (e.g. `deepseek-v4.1-flash`, `glm-5.4`) only pass Claude Desktop's `inferenceModels` validator as `claude-tako-<safe-base16>` wire aliases, so raw non-Claude model IDs fail exact-match validation and fall back to the main model.
3. **`CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST="1"` strips model env keys from `~/.claude/settings.json`**: Inside `claude.exe`, host-managed provider mode runs `Xb()` over user/project `settings.json` layers, stripping `env.CLAUDE_CODE_SUBAGENT_MODEL`, `env.CLAUDE_CODE_WORKFLOW_SUBAGENT_MODEL`, `env.CLAUDE_CODE_SUBAGENT_MODEL_FORCE`, and `env.ANTHROPIC_DEFAULT_*_MODEL` — even when set to valid native `claude-*` or `claude-tako-*` IDs. However, `claude.exe` **does** honor `process.env.CLAUDE_CODE_SUBAGENT_MODEL` inherited from Claude Desktop's process environment when the value matches `availableModels`.

## Decision

1. **Guarantee a Haiku tier in Claude Desktop Recommended & Simple rosters**:
   - Add `claude-haiku-5-5` to `DEFAULT_CLAUDE_RECOMMENDED_MODELS` and `SIMPLE_MODE_CLAUDE_MODELS`.
   - Backfill the latest available `claude-haiku-*` from the catalog in `derive_simple_roster_with_presets` and `filter_claude_models_catalog_with_options` (when `ensure_haiku_tier` or Recommended mode is active), and persist the full catalog in `claude-catalog.json` so upgrades/filter changes resolve without waiting for network I/O.
2. **Non-destructively support local subagent & tier models from `~/.claude/settings.json`**:
   - Read `~/.claude/settings.json` `env.*` strictly read-only (`ClaudeAdapter::read_claude_local_subagent_config`).
   - Always include referenced models in 3p `inferenceModels` (wire-encoded via `claude-tako-<safe-base16>`, synthesizing an entry if absent from an offline cache) and in `/claude/v1/models`.
   - Wire explicit `ANTHROPIC_DEFAULT_{OPUS,SONNET,HAIKU,FABLE}_MODEL` (and `ANTHROPIC_SMALL_FAST_MODEL` as Haiku fallback) into `inferenceModels[].anthropicFamilyTier` + `isFamilyDefault: true` (without stealing a native Claude model's own different family tier).
   - Forward wire-encoded `CLAUDE_CODE_SUBAGENT_MODEL`, `CLAUDE_CODE_WORKFLOW_SUBAGENT_MODEL`, and `CLAUDE_CODE_SUBAGENT_MODEL_FORCE` per-launch in `ClaudeAdapter::launch_app` (`open --env` on macOS, `Command::env` on Windows).

## Why Not

- **Why not rewrite `~/.claude/settings.json` `env.CLAUDE_CODE_SUBAGENT_MODEL` to `claude-tako-<base16>`?**
  Empirically disproved against `claude` 2.1.353: with `CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST="1"`, `claude.exe` strips `env.CLAUDE_CODE_SUBAGENT_MODEL` from `~/.claude/settings.json` regardless of value (even `claude-sonnet-5-5` or `claude-tako-*`). Mutating `settings.json` would also leak Tako wire IDs into Official Claude Code CLI sessions.
- **Why not set `CLAUDE_CODE_SUBAGENT_MODEL` globally via macOS `launchctl setenv` or Windows `HKCU\Environment`?**
  Global user environment variables inherit into Terminal / IDE shells and would override an Official-mode Claude Code CLI session, sending `claude-tako-<base16>` to `api.anthropic.com` (404).
- **Why not inject `modelOverrides` into `~/.claude/settings.json` or `managedSettings`?**
  Empirically disproved against `claude` 2.1.353: `availableModelsMatch: "exact"` rejects raw non-Claude model IDs before `modelOverrides` takes effect, and `CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST="1"` deletes user `modelOverrides`.
- **Why not patch Claude Desktop's `app.asar` JS to disable `availableModelsMatch` or `CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST`?**
  Upstream Claude Desktop ships weekly with obfuscated bundle hashes; hooking internal runtime logic is fragile and forbidden outside the controlled `*_i18n.rs` dictionary/backup flow.
