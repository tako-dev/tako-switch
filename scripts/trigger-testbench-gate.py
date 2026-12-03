#!/usr/bin/env python3
"""Dispatch & verify Tako Switch dual-platform gates via TestBench Hub.

Designed to run from an internal fleet GitHub Actions runner (e.g. `hk4-cdn-sync`
on 172.17.66.4) calling TestBench Hub (172.17.66.26:18797) over Mesh directly,
driving `win11-sandbox` (.6) and `macos-sandbox` (.3) in parallel while enforcing:
  - 0B self-hosted CDN traffic by default (never passes --allow-cdn unless opted in)
  - Zero-residual sandbox cleanup receipt (`cleanup.cleaned == true`)
  - Structured GitHub Actions Step Summary with clickable TestBench report links
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import shlex
import sys
import time
from typing import Any
import urllib.error
import urllib.parse
import urllib.request


DEFAULT_HUB_URL = "http://172.17.66.26:18797"
DEFAULT_PUBLIC_URL = "https://hq.shiroha.tech/testbench"
TERMINAL_STATUSES = {"passed", "failed", "released", "expired", "error"}
PLATFORM_ENV_MAP = {
    "windows": "win11-sandbox",
    "macos": "macos-sandbox",
}
ONLINE_ENV_STATUSES = {"idle", "busy"}


def _utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _ps_quote(value: str) -> str:
    """Single-quote a string safely for PowerShell scripts."""
    return "'" + value.replace("'", "''") + "'"


def _quote_for_platform(platform: str, value: str) -> str:
    if platform == "windows":
        return _ps_quote(value)
    return shlex.quote(value)


def resolve_platforms(platform_arg: str) -> list[str]:
    val = (platform_arg or "both").strip().lower()
    if val == "both":
        return ["windows", "macos"]
    if val in ("windows", "win"):
        return ["windows"]
    if val in ("macos", "mac", "darwin"):
        return ["macos"]
    raise ValueError(f"unsupported platform: {platform_arg}")


def build_gate_command(
    *,
    platform: str,
    app: str,
    mode: str,
    candidate_url: str = "",
    version: str = "",
    strict_warn: bool = False,
    allow_cdn: bool = False,
) -> str:
    py = "python" if platform == "windows" else "python3"
    tokens = [
        py,
        "scripts/testbench-run-gate.py",
        "--platform",
        platform,
        "--mode",
        mode,
        "--app",
        app,
    ]
    if version:
        tokens.extend(["--version", _quote_for_platform(platform, version)])
    if candidate_url:
        tokens.extend(["--candidate-url", _quote_for_platform(platform, candidate_url)])
    if strict_warn:
        tokens.append("--strict-warn")
    if allow_cdn:
        tokens.append("--allow-cdn")
    return " ".join(tokens)


class HubClient:
    """Direct (no-proxy) HTTP JSON client for TestBench Hub on fleet Mesh."""

    def __init__(self, base_url: str, *, timeout: float = 30.0) -> None:
        self.base_url = base_url.rstrip("/")
        self.timeout = timeout
        # Always bypass HTTP_PROXY/HTTPS_PROXY when speaking to Mesh Hub.
        self._opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def request_json(
        self,
        method: str,
        path: str,
        payload: dict[str, Any] | None = None,
        *,
        timeout: float | None = None,
    ) -> Any:
        url = self.base_url + path
        data = None
        headers = {"Accept": "application/json"}
        if payload is not None:
            data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with self._opener.open(req, timeout=timeout or self.timeout) as resp:
                raw = resp.read().decode("utf-8", "replace")
                return json.loads(raw) if raw.strip() else {}
        except urllib.error.HTTPError as exc:
            err_body = exc.read().decode("utf-8", "replace")
            raise RuntimeError(f"TestBench Hub {method} {path} -> HTTP {exc.code}: {err_body[:400]}") from exc
        except urllib.error.URLError as exc:
            raise RuntimeError(f"TestBench Hub {method} {path} unreachable ({self.base_url}): {exc}") from exc

    def request_text(self, path: str, *, timeout: float | None = None) -> str:
        url = self.base_url + path
        req = urllib.request.Request(url, method="GET")
        try:
            with self._opener.open(req, timeout=timeout or self.timeout) as resp:
                return resp.read().decode("utf-8", "replace")
        except Exception:
            return ""

    def list_envs(self) -> dict[str, dict[str, Any]]:
        data = self.request_json("GET", "/api/envs")
        envs = data.get("envs") if isinstance(data, dict) else []
        return {str(e.get("env_id")): e for e in (envs or []) if isinstance(e, dict) and e.get("env_id")}

    def create_run(self, payload: dict[str, Any]) -> dict[str, Any]:
        rec = self.request_json("POST", "/api/runs", payload)
        if not isinstance(rec, dict) or not rec.get("record_id"):
            raise RuntimeError(f"Unexpected POST /api/runs response: {rec!r}")
        return rec

    def get_record(self, record_id: str) -> dict[str, Any]:
        return self.request_json("GET", f"/api/records/{urllib.parse.quote(record_id)}")

    def force_destroy(self, record_id: str) -> None:
        try:
            self.request_json("POST", f"/api/records/{urllib.parse.quote(record_id)}/force-destroy", {})
        except Exception:
            pass

    def fetch_run_log(self, record: dict[str, Any]) -> str:
        for art in record.get("artifacts") or []:
            if isinstance(art, dict) and art.get("name") == "run.log" and art.get("artifact_id"):
                return self.request_text(f"/api/artifacts/{urllib.parse.quote(str(art['artifact_id']))}")
        return ""


def summarize_network_from_log(run_log: str) -> str:
    """Classify download / cache / CDN usage from run.log lines."""
    if not run_log:
        return "log unavailable"
    lines = [ln.strip() for ln in run_log.splitlines() if ln.strip()]
    zero_net = [ln for ln in lines if "0b network" in ln.lower() or "reusing persistent artifact" in ln.lower()]
    cdn_blocked = [ln for ln in lines if "已拦截自建 cdn" in ln.lower() or "cdn-guard" in ln.lower()]
    downloads = [ln for ln in lines if "downloading " in ln.lower() or "downloaded " in ln.lower()]
    if zero_net and not downloads:
        return "0B network (persistent $LAB_CACHE hit)"
    if cdn_blocked and not downloads:
        return "0B self-hosted CDN (guard active)"
    if downloads:
        return f"upstream download ({len(downloads)} event(s), 0B self-hosted CDN)"
    return "0B self-hosted CDN (default guard active)"


def evaluate_run(
    *,
    platform: str,
    record: dict[str, Any],
    run_log: str,
    public_url: str,
    require_clean: bool = True,
) -> dict[str, Any]:
    rid = str(record.get("record_id") or "")
    status = str(record.get("status") or "unknown")
    exit_code = record.get("exit_code")
    cleanup = record.get("cleanup") if isinstance(record.get("cleanup"), dict) else {}
    cleaned = bool(cleanup.get("cleaned"))
    checks = [c for c in (record.get("checks") or []) if isinstance(c, dict)]
    checks_passed = sum(1 for c in checks if c.get("ok"))
    net_summary = summarize_network_from_log(run_log)
    ok = status == "passed" and (exit_code in (0, None)) and (cleaned or not require_clean)
    return {
        "platform": platform,
        "env_id": str(record.get("env_id") or PLATFORM_ENV_MAP.get(platform, "")),
        "record_id": rid,
        "status": status,
        "exit_code": exit_code,
        "duration_ms": record.get("duration_ms"),
        "cleaned": cleaned,
        "cleanup_action": str(cleanup.get("action") or ""),
        "cleanup_duration_ms": cleanup.get("duration_ms"),
        "checks": checks,
        "checks_passed": checks_passed,
        "checks_total": len(checks),
        "network_summary": net_summary,
        "report_url": f"{public_url.rstrip('/')}?record={urllib.parse.quote(rid)}",
        "ok": ok,
    }


def render_markdown_summary(
    *,
    results: list[dict[str, Any]],
    app: str,
    mode: str,
    ref: str,
    public_url: str,
) -> str:
    all_ok = all(r["ok"] for r in results)
    badge = "PASS" if all_ok else "FAIL"
    lines = [
        f"## TestBench Dual-Platform Gate — {badge}",
        "",
        f"- **App**: `{app}` | **Mode**: `{mode}` | **Ref**: `{ref}` | **Dashboard**: [{public_url}]({public_url}?project=tako-switch)",
        "",
        "| Platform | Env | Record | Status | Checks | Duration | Cleanup | Network / CDN |",
        "|---|---|---|---|---|---|---|---|",
    ]
    for r in results:
        dur = f"{r['duration_ms'] / 1000:.1f}s" if isinstance(r.get("duration_ms"), (int, float)) else "-"
        clean_cell = f"CLEAN ({r.get('cleanup_duration_ms') or 0}ms)" if r["cleaned"] else "DIRTY"
        rec_link = f"[`{r['record_id']}`]({r['report_url']})"
        lines.append(
            f"| `{r['platform']}` | `{r['env_id']}` | {rec_link} | **{r['status']}** | "
            f"{r['checks_passed']}/{r['checks_total']} | {dur} | {clean_cell} | {r['network_summary']} |"
        )
    lines.append("")
    for r in results:
        if not r["checks"]:
            continue
        lines.append(f"### `{r['platform']}` (`{r['record_id']}`) Checks")
        for chk in r["checks"]:
            icon = "PASS" if chk.get("ok") else "FAIL"
            detail = str(chk.get("detail") or "").replace("\n", " ").strip()
            lines.append(f"- [{icon}] **{chk.get('name', 'check')}** — {detail}")
        lines.append("")
    return "\n".join(lines).rstrip() + "\n"


def run_gate(args: argparse.Namespace) -> int:
    platforms = resolve_platforms(args.platform)
    if args.candidate_url and (len(platforms) > 1 or args.app == "all"):
        raise SystemExit("--candidate-url requires a single --platform and a single --app")

    client = HubClient(args.hub, timeout=30.0)
    envs = client.list_envs()
    missing_or_offline: list[str] = []
    for plat in platforms:
        env_id = PLATFORM_ENV_MAP[plat]
        info = envs.get(env_id)
        if not info:
            missing_or_offline.append(f"{env_id} (not registered)")
        elif str(info.get("status") or "").lower() not in ONLINE_ENV_STATUSES:
            missing_or_offline.append(f"{env_id} (status={info.get('status')})")
    if missing_or_offline:
        print(
            f"[{_utc_now()}] [testbench-gate] target environment(s) unavailable: {', '.join(missing_or_offline)}",
            file=sys.stderr,
            flush=True,
        )
        return 2

    # Dispatch all requested platforms in parallel so .6 and .3 execute concurrently.
    active: dict[str, dict[str, Any]] = {}
    for plat in platforms:
        env_id = PLATFORM_ENV_MAP[plat]
        cmd = build_gate_command(
            platform=plat,
            app=args.app,
            mode=args.mode,
            candidate_url=args.candidate_url,
            version=args.version,
            strict_warn=args.strict_warn,
            allow_cdn=args.allow_cdn,
        )
        run_name = f"{args.name_prefix} · {args.app} · {plat} ({args.mode})"
        payload: dict[str, Any] = {
            "env_id": env_id,
            "project": args.project,
            "name": run_name,
            "repo": args.repo,
            "ref": args.ref,
            "cmd": cmd,
            "ttl_min": args.ttl_min,
            "trigger_source": args.trigger_source,
            "actor": args.actor,
        }
        if args.candidate_url:
            payload["artifact_url"] = args.candidate_url
        if args.allow_cdn:
            payload["env_vars"] = {"TESTBENCH_ALLOW_PAID_CDN": "1"}
        rec = client.create_run(payload)
        rid = str(rec["record_id"])
        active[plat] = {"record_id": rid, "record": rec, "last_status": rec.get("status")}
        print(
            f"[{_utc_now()}] [dispatch] platform={plat} env={env_id} record_id={rid} "
            f"status={rec.get('status')} ref={args.ref} cmd={cmd}",
            flush=True,
        )

    deadline = time.monotonic() + max(30.0, float(args.timeout_sec))
    while True:
        pending = [p for p, st in active.items() if str(st["record"].get("status")) not in TERMINAL_STATUSES]
        if not pending:
            break
        if time.monotonic() >= deadline:
            for plat in pending:
                rid = active[plat]["record_id"]
                print(
                    f"[{_utc_now()}] [timeout] forcing destroy of unfinished run {rid} ({plat})",
                    file=sys.stderr,
                    flush=True,
                )
                client.force_destroy(rid)
                try:
                    active[plat]["record"] = client.get_record(rid)
                except Exception:
                    pass
            break
        time.sleep(max(0.2, float(args.poll_interval)))
        for plat in pending:
            rid = active[plat]["record_id"]
            rec = client.get_record(rid)
            active[plat]["record"] = rec
            cur_status = rec.get("status")
            if cur_status != active[plat]["last_status"]:
                active[plat]["last_status"] = cur_status
                print(
                    f"[{_utc_now()}] [poll] platform={plat} record_id={rid} status={cur_status}",
                    flush=True,
                )

    results: list[dict[str, Any]] = []
    for plat in platforms:
        rec = active[plat]["record"]
        run_log = client.fetch_run_log(rec)
        ev = evaluate_run(
            platform=plat,
            record=rec,
            run_log=run_log,
            public_url=args.public_url,
            require_clean=not args.no_require_clean,
        )
        results.append(ev)
        print(
            f"\n=== [{plat}] {ev['record_id']} -> status={ev['status']} exit_code={ev['exit_code']} "
            f"checks={ev['checks_passed']}/{ev['checks_total']} cleaned={ev['cleaned']} "
            f"network={ev['network_summary']} ===",
            flush=True,
        )
        print(f"Report: {ev['report_url']}", flush=True)
        for chk in ev["checks"]:
            print(f"  - [{'PASS' if chk.get('ok') else 'FAIL'}] {chk.get('name')}: {chk.get('detail')}", flush=True)
        if run_log:
            tail = run_log.splitlines()[-25:]
            print("--- run.log (tail) ---", flush=True)
            for ln in tail:
                print(f"  {ln}", flush=True)

    summary_md = render_markdown_summary(
        results=results,
        app=args.app,
        mode=args.mode,
        ref=args.ref,
        public_url=args.public_url,
    )
    if args.summary_out:
        summary_path = Path(args.summary_out)
        summary_path.parent.mkdir(parents=True, exist_ok=True)
        with summary_path.open("a", encoding="utf-8") as fh:
            fh.write(summary_md)
    if args.json_out:
        json_path = Path(args.json_out)
        json_path.parent.mkdir(parents=True, exist_ok=True)
        json_path.write_text(
            json.dumps({"ok": all(r["ok"] for r in results), "results": results}, ensure_ascii=False, indent=2),
            encoding="utf-8",
        )

    return 0 if all(r["ok"] for r in results) else 1


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Trigger & verify Tako Switch TestBench gates via Hub API")
    parser.add_argument("--hub", default=os.environ.get("TESTBENCH_HUB_URL") or DEFAULT_HUB_URL)
    parser.add_argument("--public-url", default=os.environ.get("TESTBENCH_PUBLIC_URL") or DEFAULT_PUBLIC_URL)
    parser.add_argument("--project", default="tako-switch")
    parser.add_argument("--platform", default="both", choices=["both", "windows", "macos"])
    parser.add_argument("--app", default="claude", choices=["claude", "codex", "antigravity", "dsh-tako", "workbuddy", "all"])
    parser.add_argument("--mode", default="gate", choices=["gate", "smoke", "both"])
    parser.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY") or "tako-dev/tako-switch")
    parser.add_argument("--ref", default=os.environ.get("GITHUB_REF_NAME") or "main")
    parser.add_argument("--candidate-url", default="")
    parser.add_argument("--version", default="")
    parser.add_argument("--strict-warn", action="store_true")
    parser.add_argument("--allow-cdn", action="store_true", help="Explicitly allow self-hosted CDN downloads (default blocked)")
    parser.add_argument("--ttl-min", type=int, default=20)
    parser.add_argument("--timeout-sec", type=int, default=900)
    parser.add_argument("--poll-interval", type=float, default=3.0)
    parser.add_argument("--trigger-source", default="ci")
    parser.add_argument("--actor", default=os.environ.get("GITHUB_ACTOR") or "github-actions")
    parser.add_argument("--name-prefix", default="ci-gate")
    parser.add_argument("--summary-out", default=os.environ.get("GITHUB_STEP_SUMMARY") or "")
    parser.add_argument("--json-out", default="")
    parser.add_argument("--no-require-clean", action="store_true")
    args = parser.parse_args(argv)
    return run_gate(args)


if __name__ == "__main__":
    raise SystemExit(main())
