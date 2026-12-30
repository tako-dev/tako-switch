# ADR: Windows Claude Desktop ASAR Integrity Self-Heal & Transactional Bundle Commit

## Context

Windows Claude Desktop `20.3155.2` (`claude.exe`, Electron fuse `EnableEmbeddedAsarIntegrityValidation = 1`) embeds the SHA-256 hashes of both `resources\app.asar` and `resources\ion-dist.asar` headers in its `ELECTRONASARINTEGRITY` PE resource. When Tako Switch rewrote both ASARs but left `claude.exe` untouched, Electron aborted at startup with `0x80000003` (`ImmediateCrash`). Two code defects allowed that state to persist:

1. **Non-atomic multi-file commit**: the patcher wrote `app.asar` and `ion-dist.asar` before `claude.exe`. If the exe write failed (running/locked client, AV lock, sharing violation) the bundle stayed half-patched, and `execute_ui_patch_action_for_paths` still relaunched the client on failure.
2. **No Windows integrity verification**: unlike macOS (`macos_electron_framework_digest_matches_plist`), `inspect_claude_ui_patch` and the `both_marked` early-return in `patch_claude_ui_for_paths` only checked ASAR markers, so a half-patched install reported `Patched` forever and re-patching never repaired `claude.exe`.

## Decision

1. **Verify embedded PE integrity hashes on Windows**: parse the `ELECTRONASARINTEGRITY` JSON resource (streaming for the ~250 MB exe, scanning every candidate occurrence per chunk/carry window so decoy `[{"file":` strings or malformed fuse sentinels cannot hide the real payload) and compare it with the live ASAR header SHA-256 values. `inspect_claude_ui_patch` reports `OutdatedAfterUpgrade` (UI「需重打」, auto-sync eligible) when the exe does not match; the `patch` early-return is skipped so re-patching repairs the exe from the on-disk clean executable or the `.orig` backup (whichever carries the clean header hashes). `patch_windows_pe_asar_integrity` also post-checks that new hashes replaced the old ones (excluding the no-op `old == new` case).
2. **Stage-then-commit with rollback**: every patched file is written to hidden temp siblings first, then committed (`claude.exe` first on Windows so a locked exe fails before ASARs are touched). On Windows a failed direct rename falls back to a non-destructive swap (`target -> .tako-old`, then temp `-> target`, restoring `.tako-old` if the second rename fails); the target is never deleted before a replacement has landed. Any commit failure rolls every already-committed target back to its pre-operation bytes (removing targets that did not exist before) and restores the failed target if it vanished; after commit the on-disk exe is re-verified against the patched ASAR headers and rolled back on mismatch. Restore uses the same staged transaction with the same exe-first commit order.
3. **Backup freshness**: when a re-patch records `originalWinExeSha256` in `patch-meta.json`, `Claude.exe.orig` is atomically refreshed whenever it is missing or its SHA-256 differs from that clean base, so a stale backup from another app version can never break restore or a later re-patch.
4. **Relaunch on failure stays acceptable**: `execute_ui_patch_action_for_paths` still relaunches the client after a failed patch, which is safe because a failed commit is fully rolled back to the consistent pre-operation bundle before the error is returned.

## Why Not

- **Why not simply reorder writes (exe first, ASARs last)?** Either order has a window where one side is updated and the other is not; only staging + rollback guarantees the bundle is never left inconsistent.
- **Why not delete the target before retrying `fs::rename` on Windows?** A failed retry (e.g. AV scanner holding the freshly written temp exe) would leave the user's `claude.exe` permanently deleted; the `.tako-old` swap keeps the original recoverable.
- **Why not disable the Electron integrity fuse in `claude.exe`?** Toggling the fuse byte changes Electron's security posture and still requires rewriting/validating the PE; syncing the embedded header hashes matches Electron's intended contract and preserves Authenticode stripping already in place.
- **Why not rely on `patch-meta.json` hashes instead of reading the exe?** The meta file can be stale after manual file edits or interrupted runs; the executable's embedded payload is the single source of truth Electron actually validates.
