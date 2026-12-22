# ADR: Antigravity discovers gateway models once per launch

## External behavior

With the `genai` gateway environment present, the Antigravity 2.41.1 language
server requests `GET /v1beta/models?pageSize=1000` at startup. If discovery
fails (including the `/v1/models` fallback), it selects the built-in Tier 4
catalog: Gemini 3.1 Pro, gemini-3-flash-preview and Gemini 3.1 Flash Lite.
Restoring connectivity did not change the picker or trigger a retry. Without
the gateway environment, the same logged-out client instead asked for login.

## Decision

Check the gateway and nonempty menu before a Simple Mode Tako launch. A
`client=agy` warmup or route lookup is **not** evidence that the language
server received the menu. Record successful client discovery separately from
the last usable expanded listing and its effort routes. Never substitute the
listing across credentials, endpoints, proxy policies or filters, or after an
explicit access denial.

## Why not just focus the window or restart the gateway?

In a loopback test the same language server still showed the three defaults
after the gateway recovered and preflight succeeded. Restarting the language
server with a persisted listing restored the same six model families and 21
variants as the healthy fixture, even with the upstream listing returning 503.
Offer a restart only after a startup grace period, with user consent, and
recheck the process start and discovery record before quitting. Switching or
terminating a running official session would fix a different condition.
