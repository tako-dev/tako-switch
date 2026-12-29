# ADR: UI localization progress must always terminate with done/error

## Observed symptom

A user reported that repeated "更新汉化" attempts left the progress card stuck at
40%. The visual 40% is not a backend milestone: the background auto-sync emits
18% when it starts patching the first client, and the frontend smoothly climbs
to `min(94, floor + 22)` = 40% between backend events.

## Root cause

`auto_sync_pending_ui_patches_for_paths_with_progress` emitted the 18% start
event, then silently dropped any `Err` from the patch (`if ...is_ok()`), emitted
no terminal event, and was retried every 20 seconds by the idle loop. A panic in
the `spawn_blocking` closure was swallowed by `unwrap_or_default()`, a poisoned
global patch mutex made `try_lock()` skip auto-sync forever, and `codesign` /
`plutil` / `osascript` child processes plus the blocking patch lock had no
timeout. The card therefore stayed at 40% indefinitely with no readable error.

## Decision

1. Every auto-sync attempt that reaches a target emits a terminal progress event:
   `done` (100%) on success or `error` (100%, readable per-app message) on
   failure. Panics are caught per app and converted to errors; a poisoned lock is
   recovered.
2. Non-permission failures in the manual toggle also return `Err` instead of
   reporting success; the frontend catch path always closes the progress card.
   Identical repeated auto-sync failures are deduped by suppressing the whole
   round (including its initial 18% start event), never by dropping only the
   terminal event — so the progress card is never reopened without a matching
   end state.
3. The global UI patch lock has a bounded wait (180 s) returning a readable busy
   error, and macOS child processes have hard timeouts with kill-on-timeout.
4. Stale `.tako-tmp.*` / `.tako-perm-probe.*` / `.entitlements.*.plist` /
   atomic-write temps from interrupted runs are cleaned up under the patch lock.
5. The frontend keeps creeping past the `floor + 22` ceiling toward 92% during
   long repack/codesign phases, and treats a new non-terminal event as a new run
   even while the previous terminal card is still visible.

## Why not only lower/raise the progress percentage?

Changing 18% to another number would only move the frozen value. The bug is the
missing terminal event and unbounded waits; a percentage tweak would leave the
card stuck at a different number whenever a patch fails or a subprocess hangs.
