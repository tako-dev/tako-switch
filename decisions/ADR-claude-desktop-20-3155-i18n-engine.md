# ADR: Dual-Generation Claude Desktop `20.3155.1+` i18n Catalog & Frame-Shell Engine

## Context

Empirical unpack diffing and TestBench verification between Claude Desktop `19.39161.7` and `20.3155.1` exposed two breaking bundle layout changes that caused `tako-switch <= v2.4.31` UI patching to abort:

1. **`ion-dist.asar/i18n/en-US.json` removed**: Upstream removed the 62,240-key `i18n/en-US.json` file while retaining 10 non-English locale catalogs (`i18n/{de-DE,fr-FR,ja-JP,...}.json`, 43,566 keys each) and `i18n/dynamic/en-US.json` (42 keys). In `assets/v1/*.js`, ~74% of FormatJS messages are compiled into positional helper calls (`fn(intl, "<en>", "<id>")`) or React Compiler hoisted variable pairs (`, c="<en>", w="<id>"`), so scanning `{ id, defaultMessage }` objects alone only recovers 25.9% (11,262 / 43,566) of keys.
2. **`frame-shell.html` migrated from `app.asar` to `ion-dist.asar`**: `resources/frame/shell/frame-shell.html` was removed from `app.asar` and relocated to `ion-dist.asar` (`frame-shell.html` + `i18n/frame-shell/*.json`, 3,206 keys), with 8-char SHA-256 prefixes in `<meta name="frame-shell-i18n" data-catalogs="...">` (vs 12-char previously) and `<locale>:<base12>.<dyn12>` entries in `index.html` `<meta name="i18n-catalogs">`.

## Decision

1. **Dual-generation `IonResolvedCatalog` (`claude_i18n_catalog.rs`)**:
   - Accept `ion-dist.asar` bundles that contain either `i18n/en-US.json` (`<= 19.39161.7`) or a shipped reference locale catalog (`i18n/de-DE.json`, etc., `20.3155.1+`).
   - When `i18n/en-US.json` is absent, collect target FormatJS IDs from the reference catalog + `i18n/frame-shell/*.json` and run a single-pass O(N) anchor-based JS/HTML scanner across three priority tiers: (1) brace-depth-aware `{ defaultMessage, id }` descriptors, (2) non-array positional calls `(..., "<en>", "<id>")`, and (3) React Compiler hoisted variable pairs `, v1="<en>", v2="<id>"`, backed by 5 non-inlined server key fallbacks (`KNOWN_ION_FALLBACK_EN`). Cross-validated on `20.3155.1`: 43,566/43,566 (100%) main keys + 3,206/3,206 (100%) frame-shell keys recovered, with 41,511/41,511 (100.000%) exact byte match against `19.39161.7` `en-US.json`.
   - Never copy non-English reference strings into `zh-Hans.json`; any hypothetical future key lacking an extracted English source is omitted so FormatJS falls back to its inline English default at runtime. If fewer than 90% of reference catalog keys recover an English source, abort the patch instead of shipping a mostly empty `zh-Hans.json`.
2. **Dual-location `frame-shell` + `index.html` catalog registration**:
   - Patch `resources/frame/shell/frame-shell.html` in `app.asar` when present (`<= 19.39161.7`) and `frame-shell.html` + `i18n/frame-shell/zh-Hans.json` in `ion-dist.asar` when present (`20.3155.1+`), matching the existing `data-catalogs` SHA-256 prefix length (8 or 12 hex chars) and registering `zh-Hans:<base12>.<dyn12>` in `ion-dist.asar/index.html`.
   - Bump `CLAUDE_UI_PATCH_ENGINE_REV` (`4 -> 5`).
3. **Two-step release sequence**: Ship the upgraded Tako Switch client binary first while keeping `manifest/pinned-versions.json` pinned to `19.39161.7`; promote `claude` to `20.3155.1+` only after the new Tako Switch release is live so existing users on older patcher engines are not broken.

## Why Not

- **Why not embed a static 62,240-entry historical `en-US.json` ID table in the binary?**
  It bloats the binary by several MiB and still misses the 2,053 brand-new FormatJS IDs already introduced in `20.3155.1` (plus every future upstream build), whereas the anchor-based JS scanner extracts both existing and newly added IDs dynamically with zero table bloat.
- **Why not promote `manifest/pinned-versions.json` to `20.3155.1` in the same PR?**
  Installed `tako-switch <= v2.4.31` clients read `manifest.json` dynamically; promoting `20.3155.1` before the upgraded patcher ships would break one-click Chinese UI patching for existing users who upgrade Claude Desktop first.
