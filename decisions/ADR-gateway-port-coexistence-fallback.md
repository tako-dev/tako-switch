# ADR: Local gateway port coexistence with third-party loopback gateways

## External behavior

The local Tako Switch gateway has always listened on `127.0.0.1:18419`, and every
injected client configuration (Claude Desktop / Claude Code / Codex / Antigravity /
WorkBuddy / IDE plugins / CLI tools / Claude Code mirror) hard-coded that origin.
When another local gateway (for example magpie) already listens on `18419`, the
macOS LaunchAgent keeps respawning `gateway-proxy` on the occupied port, the
in-process fallback retries the same port and fails with `port_occupied`, and the
client mode switch aborts. If a stale Tako daemon is detected, the reclaim path
must not kill unrelated processes sharing the port.

## Decision

1. **Strict identity first.** Health checks parse the `/__tako_proxy_health` JSON
   and require `ok: true` plus `service` in `{tako-switch-gateway,
   tako-switch-agy-proxy}`. A port that accepts a connection but does not answer
   with Tako identity is classified as an external occupant (raw TCP probe with
   `bind` fallback distinguishes "free" from "occupied by non-HTTP listener").
2. **Never kill third-party listeners.** Stale-gateway reclaim remains gated on
   both the Tako health identity and the `tako-switch ... gateway-proxy|agy-proxy`
   command-line guard. External occupants are only avoided, never signaled.
3. **Auto-avoid, confirm health, then persist.** `ensure_gateway_service`
   probes the preferred port (default `18419`, optional
   `SwitchState.gateway_port` override), then `preferred+1..=preferred+32`, then
   an OS-assigned ephemeral port. The chosen port is only written to
   `~/.tako/switch/gateway-endpoint.json` and promoted to the active port after
   the gateway is confirmed healthy on it; failed attempts restore the previous
   plist and leave the endpoint/active port untouched. The LaunchAgent plist is
   pinned via `gateway-proxy --port <port>` (and reloaded via bootout/bootstrap
   when an already-running gateway's plist changed) so launchd cannot loop back
   onto the occupied port.
4. **Dynamic client injection + mismatch-driven resync.** All gateway URL
   builders resolve the active port from the persisted endpoint; detection
   helpers accept both the active port and legacy `18419`. Startup, manual
   gateway recovery and mode switches reconcile every gateway-backed desktop
   client, IDE Claude Code plugin and CLI tool whose injected base URL differs
   from the active port, so a failed write (e.g. client running/locked) is
   retried on the next round even when the port itself did not change again.
5. **Claude Code mirror port follows the gateway.** The patched Claude Desktop
   asar snippet stores the baked port in its patch marker; a marker whose baked
   port differs from the active port forces re-patch even when the i18n patch
   version is already current, and the mirror patcher also rewrites an
   already-baked snippet in place.

## Why not keep 18419 fixed and ask the user to close magpie?

A local magpie gateway is a legitimate coexisting tool; forcing users to stop one
gateway to use the other breaks the product promise and makes mode switches fail
in an opaque way. A fixed non-default port also cannot adapt to arbitrary
third-party occupancy.

## Why not reclaim whatever process listens on the port?

Killing an unidentified loopback listener risks terminating unrelated user
services and creates a port-grab fight with launchd `KeepAlive`. Reclaim is only
safe when the listener proves Tako identity and its command line matches the Tako
gateway subcommand.
