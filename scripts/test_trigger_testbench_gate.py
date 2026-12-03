#!/usr/bin/env python3
"""Unit tests for scripts/trigger-testbench-gate.py."""

from __future__ import annotations

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import json
from pathlib import Path
import tempfile
import threading
from typing import Any
import unittest


SCRIPT_PATH = Path(__file__).resolve().with_name("trigger-testbench-gate.py")
SPEC = importlib.util.spec_from_file_location("trigger_testbench_gate", SCRIPT_PATH)
assert SPEC and SPEC.loader
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


class _FakeHubState:
    def __init__(self) -> None:
        self.envs: list[dict[str, Any]] = [
            {"env_id": "win11-sandbox", "status": "idle"},
            {"env_id": "macos-sandbox", "status": "idle"},
        ]
        self.created_runs: list[dict[str, Any]] = []
        self.records: dict[str, dict[str, Any]] = {}
        self.poll_counts: dict[str, int] = {}
        self.force_destroyed: list[str] = []
        self.logs: dict[str, str] = {}
        self.final_status_by_env: dict[str, str] = {}
        self.cleaned_by_env: dict[str, bool] = {}
        self.stay_running: bool = False


def _start_fake_hub(state: _FakeHubState) -> tuple[ThreadingHTTPServer, str]:
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, fmt: str, *args: Any) -> None:
            return

        def _send_json(self, code: int, obj: Any) -> None:
            raw = json.dumps(obj, ensure_ascii=False).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self) -> None:
            if self.path == "/api/envs":
                self._send_json(200, {"envs": state.envs})
                return
            if self.path.startswith("/api/records/"):
                rid = self.path.split("/api/records/", 1)[1]
                rec = state.records.get(rid)
                if not rec:
                    self._send_json(404, {"error": "not found"})
                    return
                cnt = state.poll_counts.get(rid, 0) + 1
                state.poll_counts[rid] = cnt
                if not state.stay_running and cnt >= 2:
                    env_id = rec["env_id"]
                    final_st = state.final_status_by_env.get(env_id, "passed")
                    cleaned = state.cleaned_by_env.get(env_id, True)
                    rec["status"] = final_st
                    rec["exit_code"] = 0 if final_st == "passed" else 1
                    rec["duration_ms"] = 12345
                    rec["cleanup"] = {"cleaned": cleaned, "action": f"rm -rf /tmp/{rid}", "duration_ms": 15}
                    rec["checks"] = [
                        {"name": f"claude · {env_id} 汉化门禁", "ok": final_st == "passed", "detail": "[PASS] ok"},
                    ]
                    rec["artifacts"] = [{"artifact_id": f"art-{rid}", "name": "run.log"}]
                self._send_json(200, rec)
                return
            if self.path.startswith("/api/artifacts/"):
                aid = self.path.split("/api/artifacts/", 1)[1]
                body = state.logs.get(aid, "[cache] reusing persistent artifact foo (0B network)\n").encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "text/plain; charset=utf-8")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            self._send_json(404, {"error": "unknown"})

        def do_POST(self) -> None:
            length = int(self.headers.get("Content-Length") or "0")
            body = json.loads(self.rfile.read(length).decode("utf-8")) if length else {}
            if self.path == "/api/runs":
                idx = len(state.created_runs) + 1
                rid = f"run-test-{idx:03d}"
                state.created_runs.append(body)
                rec = {
                    "record_id": rid,
                    "env_id": body["env_id"],
                    "status": "queued",
                    "params": body,
                    "checks": [],
                    "cleanup": {},
                    "artifacts": [],
                }
                state.records[rid] = rec
                self._send_json(201, rec)
                return
            if self.path.endswith("/force-destroy"):
                rid = self.path.split("/api/records/", 1)[1].rsplit("/force-destroy", 1)[0]
                state.force_destroyed.append(rid)
                if rid in state.records:
                    state.records[rid]["status"] = "error"
                    state.records[rid]["cleanup"] = {"cleaned": True, "action": "forced", "duration_ms": 5}
                self._send_json(200, state.records.get(rid, {}))
                return
            self._send_json(404, {"error": "unknown"})

    srv = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    host, port = srv.server_address
    return srv, f"http://{host}:{port}"


class TestTriggerTestbenchGate(unittest.TestCase):
    def test_build_gate_command_defaults_zero_cdn(self) -> None:
        win_cmd = MOD.build_gate_command(platform="windows", app="claude", mode="gate")
        self.assertEqual(win_cmd, "python scripts/testbench-run-gate.py --platform windows --mode gate --app claude")
        self.assertNotIn("--allow-cdn", win_cmd)

        mac_cmd = MOD.build_gate_command(
            platform="macos",
            app="codex",
            mode="both",
            version="26.1123",
            candidate_url="https://example.com/a b&c.zip",
            strict_warn=True,
        )
        self.assertIn("python3 scripts/testbench-run-gate.py --platform macos --mode both --app codex", mac_cmd)
        self.assertIn("--strict-warn", mac_cmd)
        self.assertIn("'https://example.com/a b&c.zip'", mac_cmd)

    def test_dual_platform_pass_and_summary(self) -> None:
        state = _FakeHubState()
        srv, url = _start_fake_hub(state)
        try:
            with tempfile.TemporaryDirectory() as td:
                summary_file = Path(td) / "summary.md"
                json_file = Path(td) / "out.json"
                rc = MOD.main(
                    [
                        "--hub",
                        url,
                        "--platform",
                        "both",
                        "--app",
                        "claude",
                        "--mode",
                        "gate",
                        "--ref",
                        "main",
                        "--poll-interval",
                        "0.05",
                        "--summary-out",
                        str(summary_file),
                        "--json-out",
                        str(json_file),
                    ]
                )
                self.assertEqual(rc, 0)
                self.assertEqual([r["env_id"] for r in state.created_runs], ["win11-sandbox", "macos-sandbox"])
                self.assertTrue(all(r["trigger_source"] == "ci" for r in state.created_runs))
                self.assertTrue(all("--allow-cdn" not in r["cmd"] for r in state.created_runs))
                md = summary_file.read_text(encoding="utf-8")
                self.assertIn("TestBench Dual-Platform Gate — PASS", md)
                self.assertIn("0B network (persistent $LAB_CACHE hit)", md)
                self.assertIn("CLEAN (15ms)", md)
                data = json.loads(json_file.read_text(encoding="utf-8"))
                self.assertTrue(data["ok"])
                self.assertEqual(len(data["results"]), 2)
        finally:
            srv.shutdown()
            srv.server_close()

    def test_fails_when_cleanup_not_verified(self) -> None:
        state = _FakeHubState()
        state.cleaned_by_env["macos-sandbox"] = False
        srv, url = _start_fake_hub(state)
        try:
            rc = MOD.main(
                [
                    "--hub",
                    url,
                    "--platform",
                    "macos",
                    "--app",
                    "claude",
                    "--poll-interval",
                    "0.05",
                    "--summary-out",
                    "",
                ]
            )
            self.assertEqual(rc, 1)
        finally:
            srv.shutdown()
            srv.server_close()

    def test_fails_when_env_offline(self) -> None:
        state = _FakeHubState()
        state.envs[0]["status"] = "degraded"
        srv, url = _start_fake_hub(state)
        try:
            rc = MOD.main(
                [
                    "--hub",
                    url,
                    "--platform",
                    "both",
                    "--app",
                    "claude",
                    "--poll-interval",
                    "0.05",
                    "--summary-out",
                    "",
                ]
            )
            self.assertEqual(rc, 2)
            self.assertEqual(state.created_runs, [])
        finally:
            srv.shutdown()
            srv.server_close()

    def test_fails_when_single_platform_fails(self) -> None:
        state = _FakeHubState()
        state.final_status_by_env["win11-sandbox"] = "failed"
        srv, url = _start_fake_hub(state)
        try:
            rc = MOD.main(
                [
                    "--hub",
                    url,
                    "--platform",
                    "both",
                    "--app",
                    "claude",
                    "--poll-interval",
                    "0.05",
                    "--summary-out",
                    "",
                ]
            )
            self.assertEqual(rc, 1)
        finally:
            srv.shutdown()
            srv.server_close()


if __name__ == "__main__":
    unittest.main()
