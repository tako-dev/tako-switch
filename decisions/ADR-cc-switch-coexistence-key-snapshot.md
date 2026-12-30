# ADR: Non-destructive coexistence with CC Switch (per-key snapshots, ownership-scoped restore)

## External behavior

CC Switch (and similar provider switchers) manages the same live files as Tako
Switch: `~/.claude/settings.json`, `~/.codex/config.toml`, `~/.codex/auth.json`,
the Claude Desktop `configLibrary/_meta.json`, and the VS Code/Cursor Claude Code
`claudeCode.environmentVariables`. CC Switch uses minimal-intrusion patching: it
replaces only the key fields (endpoint, key, model, protocol) and leaves other
keys such as plugins, hooks, permissions and Tako's residual fields in place.

Before this change Tako Switch restored from a first-ever full-file backup
(`backup_file_once`) and, for Claude Code CLI, deleted `ANTHROPIC_BASE_URL` /
`ANTHROPIC_AUTH_TOKEN` / `ANTHROPIC_MODEL` outright when switching to Official.
Consequences observed in the field:

- Switching Tako -> Official wiped CC Switch's active Claude Code provider env.
- Switching Tako -> Official restored a stale `model_provider` / `model` /
  `auth.json` from the first backup, breaking whichever provider CC Switch had
  switched to later.
- If CC Switch switched provider while Tako was still "active", Tako's residual
  `model_catalog_json` / `mcp_servers.tako` / `cli_auth_credentials_store`
  remained and made Codex read Tako's catalog under the third-party provider.
- Updating the CLI model preference in Official mode still wrote
  `ANTHROPIC_MODEL` into CC Switch's `settings.json`.

## Decision

1. **Per-key snapshots, refreshed on every fresh takeover.** Before Tako writes
   its managed keys, snapshot the displaced values (present vs absent) and the
   exact values Tako is about to write. A repeat Tako apply keeps the earlier
   snapshot; a fresh value written by CC Switch or the user refreshes it. This
   replaces relying on the immutable first-write backup for ownership restore
   (the first-write backup is kept for legacy fallback).
   - Claude Code CLI: `settings.env.snapshot.json` under `backups/claude-cli/`.
   - Codex: `provider.snapshot.json` under `backups/codex/` captures provider
     fields plus the pre-takeover `auth.json` (or its absence) and the SHA-256 of
     the Tako-written auth file, so key rotation/logout still recognises Tako's
     own key and a keyring login (no file) never resurrects a stale stash.
   - Claude Code CLI / IDE plugin: `ANTHROPIC_API_KEY` is stashed and removed on
     takeover (mutual exclusion with `ANTHROPIC_AUTH_TOKEN`) and restored only
     while Tako still owns the provider group; external provider switches never
     receive old credentials or model values back-filled.
   - Claude Desktop: `3p_meta_applied.snapshot.json` records the `appliedId`
     replaced by Tako so a CC Switch profile selected later is restored.
   - IDE Claude Code plugin: `claude_code_env.snapshot.json` per editor bucket.
2. **Ownership-scoped restore.** On Official, a key is restored/removed only
   when its live value is still Tako-owned (local gateway URL, placeholder token,
   or the exact value Tako wrote). Values written by CC Switch or the user win.
   Codex `model_provider` / `model` are restored only when the live config is
   still Tako-owned (`openai_base_url` Tako route + `model_provider = "openai"`);
   if CC Switch already switched provider, only Tako-owned residual keys are
   cleaned.
3. **Never write into CC Switch's data directory.** Coexistence is detected
   read-only (`~/.cc-switch` with `cc-switch.db` / `config.json` / `settings.json`)
   and surfaced only as diagnostic notes.
4. **Documentation covers the `/v1` trap.** Claude Code `ANTHROPIC_BASE_URL`
   must not end with `/v1` (the client appends `/v1/messages`); Codex /
   OpenAI-compatible `base_url` must include `/v1`. A connectivity check only
   probes reachability, so a missing `/v1` can pass the check and still fail
   real requests.

## Why not restore the whole file from backup on Official?

CC Switch patches only key fields and keeps everything else live; restoring an
old whole-file snapshot would revert the provider/model/auth to whatever existed
on Tako's first takeover, destroying any provider the user switched to since.
Ownership-scoped per-key restore is the only way to undo exactly Tako's writes.

## Why not disable Tako writes when CC Switch is detected?

Both tools can legitimately be installed together; silently disabling Tako's
takeover would make Tako mode appear broken. Snapshot + ownership restore lets
either tool switch last without corrupting the other's provider state.
