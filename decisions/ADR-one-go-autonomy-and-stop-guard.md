# ADR: Dual-Client One-Go Autonomy Preset & Bounded Stop-Hook Guard

## Context & Non-Obvious External Behaviors

1. **Antigravity (`agy` 1.6.4) `Stop` hook contract**:
   - Reads `~/.gemini/config/hooks.json` (and workspace `.agents/hooks.json`) and passes camelCase `protojson` on `stdin` (`conversationId`, `executionNum`, `terminationReason`, `fullyIdle`, `error`, `lastUserInput`, `transcriptPath`).
   - Returning `{"decision":"continue","reason":"..."}` injects `<SYSTEM_MESSAGE>` and re-enters the tool loop in the same user turn. Unknown JSON keys fail protojson deserialization and fail open.
   - Naming competing clients inside `~/.gemini/GEMINI.md` trips upstream false-positive `429` filters.
2. **Claude Code (`claude` 2.1.353) `Stop` hook transcript feedback trap**:
   - When a `Stop` hook returns `{"decision":"block","reason":"..."}`, Claude Code appends `"Stop hook feedback:\n<reason>"` into `~/.claude/projects/<slug>/<session>.jsonl` as a new `type: "user"` entry sharing the current `promptId`.
   - A transcript parser that slices from the last `type: "user"` entry without skipping `"Stop hook feedback:"` mistakes its own continuation prompt for a fresh user turn, resetting per-turn circuit-breaker counters (`replyHashes`, `zeroProgress`) and hiding prior tool calls from the Level-2 judge.
3. **Rule-quoting false positive on completion summaries**:
   - Once instructed that no per-turn tool limit exists, Gemini models frequently write `（当前环境无单轮工具调用上限）` in their final completion report. Matching `"单轮工具调用上限"` without a preceding-negation window (including single-char `"无"`, `"未设"`, `"不受"`, `"不存在"`, `"no "`) causes a false-positive continuation after all tests have already passed.

## Decision

1. **Bilingual structured `GEMINI.md` preset (`AGY_FEEDBACK_PRESET_BODY`)**:
   - Byte-identical across `tako-switch` and `tako-dev/cli`, free of competitor names, requiring progress updates to ship in the same response as tool calls, declaring zero tool-call/step limits, and countering stale `"continue"` history inertia.
2. **Two-tier fail-open Stop Guard (`stop_guard.rs` + `agy_stop_hook.rs`, each `<600` lines)**:
   - **Level-1 (0-LLM, `<5ms`)**: preceding-negation-aware `fabricated_limit` detector, non-blocked `ask_continue` & `announced_unfinished_next_step` detectors, and explicit exemptions for `readonly_intent` and `genuine_blocker`.
   - **Level-2 (`deepseek-v4.1-flash`, 5s timeout, strict fail-open)**: invoked only on ambiguous stops (`stopped_after_failed_tool` or `read_only_before_stop`).
   - **5 circuit breakers**: non-`NO_TOOL_CALL` / non-idle / errored exit bypass, `max_continuations` cap (default 3, hard cap 5), normalized reply-hash dedup, 2-streak zero-tool-progress breaker, and 2-streak identical error-signature breaker.
   - Expose both `tako-switch agy-stop-hook` (managed under `~/.gemini/config/hooks.json` key `tako-one-go-guard`) and `tako-switch claude-stop-hook` (skipping `"Stop hook feedback:"` user entries and fast-allowing native `claude-*` models without LLM calls).

## Why Not

- **Why not rely on prompt rules alone without a `Stop` hook?**
  In 200K+ token sessions already polluted by prior `"达到单轮工具调用上限 / 请回复继续"` turns or repository-local phased checklists, in-context few-shot inertia can still trigger an early stop; the deterministic `Stop` hook intercepts and rescues it in-place within the same user turn.
- **Why not invoke an LLM judge on every turn end?**
  90%+ of normal completions, read-only Q&A turns, and explicit `"请回复继续"` stops are decidable deterministically in `<5ms` at zero token cost; gating the fast judge strictly to ambiguous stops eliminates latency and cost overhead on normal turns.
- **Why not mutate `~/.claude/settings.json` globally from `tako-switch` to install a Claude Code `Stop` hook?**
  Global `~/.claude/settings.json` persists into Official-mode Claude Code sessions (`ADR-claude-desktop-3p-subagent-models.md`). `tako-dev/cli` instead attaches `tako claude stop-hook` via its ephemeral per-launch `--settings` overlay file, leaving `~/.claude/settings.json` untouched.
