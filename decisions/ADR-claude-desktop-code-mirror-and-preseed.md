# ADR: Claude Desktop Code Mode China Mirror Redirect & Local Pre-Seeding

## Context

In Claude Desktop (verified empirically against `19.39161.7`, `.vite/build/index.chunk-*.js`), Code mode resolves its embedded Claude Code binary via `Bbo.prepareForTarget()` before spawning a local session:

1. **Dual `baseUrl` in `dr()` (`JSON.parse('...')`)**: The embedded manifest JSON contains **two** `"baseUrl"` keys — first inside `manifest.baseUrl`, then at top-level `baseUrl`. `Bbo`'s constructor assigns `this.baseUrl = dr().baseUrl` (the **second**, top-level occurrence). Replacing only the first match leaves `this.baseUrl` pointing directly to `https://downloads.claude.ai/claude-code-releases...`.
2. **Channel/commit subpath in `19.39161.7`**: Anthropic changed `baseUrl` from `https://downloads.claude.ai/claude-code-releases` to `https://downloads.claude.ai/claude-code-releases/rc/<40-hex-sha>`. `fileUrl()` appends `/{version}/{platform}/{archive}`, requesting `/claude-code-releases/rc/<sha>/2.1.354/<platform>/<file>`. Exact-string patching missed the suffix entirely, and `agy_proxy`'s `/claude-code-releases/` handler forwarded `rc/<sha>/2.1.354/...` verbatim to `dl.lven.asia/apps/claude-code/rc/...` (`404 NoSuchKey`), falling back to blocked `downloads.claude.ai`.
3. **Unpatched / English UI / Windows MSIX installs**: `patch_claude_code_mirror_base_url` only executes inside `patch_claude_ui_for_paths` (`prefer_chinese_ui == true`). Users keeping English UI (`prefer_chinese_ui == false`), users on read-only Windows MSIX (`WindowsApps`), or users whose auto-patch was deferred while Claude Desktop was running never get `app.asar` patched.
4. **Native disk-cache short-circuit**: Before any network request, `Bbo.prepareForTarget()` calls `binaryExistsForTarget()`, checking `<userData>/claude-code/<version>/<first12LowerHexOfChecksum>/{claude.app/Contents/MacOS/claude | claude.exe}` alongside `.verified` (containing the exact 64-hex SHA-256 of the `.zst`/`.tar.zst` archive) and `.payload` (on Windows). When valid, Claude Desktop launches immediately with zero `downloads.claude.ai` requests.

## Decision

Implement a three-layer defense so mainland China users without VPN never hit `Couldn't reach downloads.claude.ai`:

1. **Patch all `baseUrl` occurrences & preserve subpaths (`claude_i18n.rs`)**: Rewrite every `"baseUrl":"https://downloads.claude.ai/claude-code-releases<suffix>"` inside single-quoted `JSON.parse('...')` (including `/rc/<sha>`), self-healing partially patched inputs, and bump `CLAUDE_UI_PATCH_ENGINE_REV` (`3 -> 4`) to force existing Chinese-UI installs to re-patch.
2. **Normalize RC/channel paths in local gateway proxy (`agy_proxy.rs`)**: In `/claude-code-releases/`, map `<channel>/<tag>/<semver>/<platform>/<file>` to canonical China CDN path `<semver>/<platform>/<file>` first (then exact mirror path, then exact original upstream path), and bump `GATEWAY_PROTOCOL_REV` (`8 -> 9`) so running daemons reload automatically.
3. **Native `<Claude-3p>/claude-code/` pre-seeding (`claude_code_seed.rs`)**: Read the exact expected version/checksum read-only from installed Claude Desktop's embedded manifest (including Windows MSIX) and hydrate `<Claude-3p>/claude-code/<version>/<hash12>/` asynchronously in the background from China CDN (`dl.lven.asia`, SHA-256 verified, atomic publish with `.verified` written last) on startup, mode switch, install/upgrade, and launch — zero `app.asar` mutation required.

## Why Not

- **Why not set `downloadsMirrorUrl` in the Claude-3p managed profile?**
  Empirically disproved in `19.39161.7`: `ZT()` validates `downloadsMirrorUrl` against a hardcoded Anthropic allowlist (`CYt(e)`) and logs `"the served downloadsMirrorUrl is not on this build's list, ignored; using Anthropic's hosts"` for any third-party mirror.
- **Why not patch `app.asar` even when `prefer_chinese_ui == false`?**
  Patching `app.asar` on macOS requires ad-hoc re-signing `Claude.app` (breaking Anthropic's Developer ID signature), and Windows MSIX `WindowsApps` directories are read-only anyway. Pre-seeding `<Claude-3p>/claude-code/` solves English UI, deferred patches, and MSIX without touching the app bundle.
- **Why not mirror duplicate copies under `apps/claude-code/rc/<sha>/...` on R2/DogeCloud?**
  Every RC commit hash produces a unique path for identical archive bytes. Normalizing `<channel>/<tag>/<semver>/...` -> `<semver>/...` in `agy_proxy` handles any current or future RC/beta/canary commit hash automatically with zero storage duplication.
