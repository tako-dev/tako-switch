#!/usr/bin/env python3
"""Unit tests for scripts/manage-releases.py."""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import plistlib
import struct
import tempfile
import unittest


def load_module():
    path = Path(__file__).resolve().parent / "manage-releases.py"
    spec = importlib.util.spec_from_file_location("manage_releases", path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def build_minimal_asar(files: dict[str, bytes]) -> bytes:
    """Create a valid Electron ASAR archive in memory for tests."""
    header_files: dict = {}
    blobs: list[bytes] = []
    offset = 0
    for rel, content in files.items():
        parts = rel.split("/")
        cur = header_files
        for part in parts[:-1]:
            cur = cur.setdefault(part, {"files": {}})["files"]
        cur[parts[-1]] = {"size": len(content), "offset": str(offset)}
        blobs.append(content)
        offset += len(content)
    header_json = json.dumps({"files": header_files}, separators=(",", ":")).encode("utf-8")
    pad = (4 - (len(header_json) % 4)) % 4
    padded_json = header_json + (b"\x00" * pad)
    header_pickle_size = 4 + 4 + len(padded_json)
    return (
        struct.pack("<IIII", 4, header_pickle_size, len(padded_json) + 4, len(header_json))
        + padded_json
        + b"".join(blobs)
    )


class ManageReleasesTests(unittest.TestCase):
    def setUp(self) -> None:
        self.mod = load_module()

    def test_render_manifest_from_pinned_preserves_schema(self) -> None:
        pinned = json.loads(self.mod.DEFAULT_PINNED_PATH.read_text(encoding="utf-8"))
        rendered = self.mod.render_manifest_from_pinned(pinned, generated_at="2026-11-25T12:00:00Z")
        self.assertEqual(rendered["schemaVersion"], 1)
        self.assertEqual(rendered["generatedAt"], "2026-11-25T12:00:00Z")
        self.assertEqual(
            set(rendered["apps"].keys()),
            {"dsh-tako", "codex", "claude", "antigravity", "workbuddy"},
        )
        # Companion metadata must not leak into public manifest apps schema
        self.assertNotIn("companionArtifacts", rendered["apps"]["claude"])
        self.assertNotIn("gates", rendered["apps"]["claude"])
        self.assertNotIn("changelogSummary", rendered["apps"]["claude"])
        # User-facing release notes metadata must be forwarded cleanly
        self.assertTrue(rendered["apps"]["claude"].get("releaseNotes"))
        self.assertTrue(rendered["apps"]["claude"].get("highlights"))
        self.assertTrue(rendered["apps"]["claude"].get("publishedAt"))
        self.assertTrue(rendered["apps"]["claude"].get("compatibilityNote"))

    def test_analyze_changelog_risks_flags_breaking_and_auth_keywords(self) -> None:
        risks = self.mod.analyze_changelog_risks(
            "Breaking change: Electron 45 asar integrity enabled; OAuth login required for MCP."
        )
        cats = {r["category"] for r in risks}
        self.assertIn("breaking", cats)
        self.assertIn("auth_region", cats)
        self.assertIn("packaging_runtime", cats)
        self.assertIn("config_mcp", cats)

    def test_build_check_report_detects_version_diff(self) -> None:
        pinned = {
            "schemaVersion": 1,
            "apps": {
                "claude": {
                    "displayName": "Claude Desktop",
                    "version": "7.37095.0",
                    "status": "approved",
                    "platforms": {"macos-universal": {"version": "7.37095.0", "size": 100}},
                }
            },
        }
        upstream = {
            "apps": {
                "claude": {
                    "displayName": "Claude Desktop",
                    "version": "7.38000.0",
                    "platforms": {"macos-universal": {"version": "7.38000.0", "size": 120}},
                }
            }
        }
        changelogs = {
            "claude": {
                "entries": [{"version": "7.38000.0", "publishedAt": "2026-11-26", "body": "Electron update"}],
                "riskHints": [{"category": "packaging_runtime", "keywords": ["electron"]}],
            }
        }
        report, md = self.mod.build_check_report(pinned, upstream, changelogs)
        self.assertTrue(report["hasAnyUpstreamUpdate"])
        self.assertTrue(report["apps"]["claude"]["hasUpstreamUpdate"])
        self.assertIn("7.38000.0", md)
        self.assertIn("禁止自动盲跟上游", md)

    def test_verify_macos_bundle_claude_three_gates_and_baseline_diff(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app_dir = root / "Claude.app"
            res_dir = app_dir / "Contents" / "Resources"
            macos_dir = app_dir / "Contents" / "MacOS"
            res_dir.mkdir(parents=True)
            macos_dir.mkdir(parents=True)
            (macos_dir / "Claude").write_bytes(b"mach-o")
            with (app_dir / "Contents" / "Info.plist").open("wb") as f:
                plistlib.dump(
                    {
                        "CFBundleIdentifier": "com.anthropic.claudefordesktop",
                        "CFBundleShortVersionString": "7.37095.0",
                        "CFBundleVersion": "7.37095.0",
                        "CFBundleURLTypes": [{"CFBundleURLSchemes": ["claude"]}],
                    },
                    f,
                )
            ccd_json = json.dumps(
                {
                    "version": "2.1.331",
                    "manifest": {"version": "2.1.331", "platforms": {}},
                    "baseUrl": "https://downloads.claude.ai/claude-code-releases",
                },
                separators=(",", ":"),
            )
            build_js = (
                'const loc={en:"en-US",ja:"ja-JP",id:"id-ID"};const re=/[a-z]{2}-[A-Z]{2}/;'
                'const keys=["inferenceGatewayBaseUrl","managedMcpServers","inferenceModels",'
                '"disableAutoUpdates","disableNonessentialTelemetry"];'
                f"function nc(){{return JSON.parse('{ccd_json}')}}"
            ).encode("utf-8")
            en_i18n = json.dumps({"k1": "New chat", "k2": "Settings"}).encode("utf-8")
            (res_dir / "app.asar").write_bytes(
                build_minimal_asar(
                    {
                        "resources/i18n/en-US.json": en_i18n,
                        ".vite/build/index.js": build_js,
                    }
                )
            )
            (res_dir / "ion-dist.asar").write_bytes(
                build_minimal_asar({"chunk.js": b'const locales=["en-US","ja-JP"];'})
            )

            baselines_dir = root / "baselines"
            first = self.mod.verify_macos_bundle(
                "claude", app_dir, baselines_dir=baselines_dir, update_baseline=True
            )
            self.assertEqual(first["overall"], "pass")
            self.assertEqual(first["extraAudit"]["claudeCodeVersion"], "2.1.331")

            # Adding an unexpected Helper triggers Gate 3 warning
            (app_dir / "Contents" / "Frameworks" / "WeirdHelper.app").mkdir(parents=True)
            second = self.mod.verify_macos_bundle(
                "claude", app_dir, baselines_dir=baselines_dir, update_baseline=False
            )
            self.assertEqual(second["gates"]["anomalyAudit"]["status"], "warn")
            self.assertEqual(second["overall"], "warn")

    def test_extract_claude_code_manifest_handles_dual_rc_base_url_patched_and_unpatched(self) -> None:
        rc_url = "https://downloads.claude.ai/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823"
        unpatched = (
            "function dr(){return JSON.parse('"
            + json.dumps(
                {
                    "version": "2.1.354",
                    "manifest": {"version": "2.1.354", "platforms": {}, "baseUrl": rc_url},
                    "baseUrl": rc_url,
                    "sdkWrapperVersion": "0.3.354-rc.20261221",
                },
                separators=(",", ":"),
            )
            + "')}"
        )
        patched_prop = (
            '"baseUrl":"\'+((()=>{try{return require("electron").app.getPath("userData")'
            '.endsWith("/claude-3p")?"http://127.0.0.1:18419/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823"'
            ':"' + rc_url + '"}catch{return"' + rc_url + '"}})())+\'"'
        )
        patched = unpatched.replace(f'"baseUrl":"{rc_url}"', patched_prop)
        for sample in (unpatched, patched):
            parsed = self.mod.extract_claude_code_manifest_from_bytes(sample.encode("utf-8"))
            self.assertIsNotNone(parsed)
            self.assertEqual(parsed["version"], "2.1.354")
            self.assertEqual(parsed["baseUrl"], rc_url)
            self.assertEqual(parsed["manifest"]["baseUrl"], rc_url)

    def test_promote_blocks_failed_gate_and_accepts_passing_gate(self) -> None:
        pinned = {"schemaVersion": 1, "apps": {}}
        candidate = {
            "apps": {
                "antigravity": {
                    "upstreamEntry": {
                        "displayName": "Google Antigravity",
                        "version": "2.36.0",
                        "platforms": {"macos-arm64": {"url": "https://example.com/a.zip", "version": "2.36.0"}},
                    },
                    "changelog": {"entries": [{"version": "2.36.0", "body": "Bug fixes"}]},
                }
            }
        }
        failed_gate = {"appId": "antigravity", "overall": "fail", "gates": {}}
        with self.assertRaises(ValueError):
            self.mod.promote_candidate(pinned, "antigravity", candidate, failed_gate)

        passing_gate = {
            "appId": "antigravity",
            "overall": "pass",
            "gates": {
                "localization": {"status": "pass"},
                "injection": {"status": "pass"},
                "anomalyAudit": {"status": "pass"},
            },
        }
        updated = self.mod.promote_candidate(pinned, "antigravity", candidate, passing_gate)
        self.assertEqual(updated["apps"]["antigravity"]["version"], "2.36.0")
        self.assertEqual(updated["apps"]["antigravity"]["gates"]["localization"], "pass")

    def test_verify_windows_cli_dispatches_and_polls_remote_lab(self) -> None:
        from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
        import threading

        calls: list[str] = []

        class MockLab(BaseHTTPRequestHandler):
            def log_message(self, *_args):
                pass

            def do_POST(self):  # noqa: N802
                calls.append(f"POST {self.path}")
                raw = json.dumps({"ok": True, "data": {"runs": [{"id": "run_test1"}]}}).encode("utf-8")
                self.send_response(202)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def do_GET(self):  # noqa: N802
                calls.append(f"GET {self.path}")
                raw = json.dumps(
                    {
                        "ok": True,
                        "data": {
                            "id": "run_test1",
                            "app_id": "codex",
                            "kind": "gate",
                            "target_version": "26.1120.6357.0",
                            "status": "pass",
                            "summary": "all passed",
                            "gates": {
                                "localization": {"status": "pass", "details": ["ok"]},
                                "injection": {"status": "pass", "details": ["ok"]},
                                "anomalyAudit": {"status": "pass", "details": ["ok"]},
                            },
                        },
                    }
                ).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

        srv = ThreadingHTTPServer(("127.0.0.1", 0), MockLab)
        port = srv.server_address[1]
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        try:
            with tempfile.TemporaryDirectory() as td:
                out_p = Path(td) / "win-out.json"
                rc = self.mod.main(
                    [
                        "verify-windows",
                        "--app",
                        "codex",
                        "--lab-url",
                        f"http://127.0.0.1:{port}",
                        "--out-json",
                        str(out_p),
                    ]
                )
                self.assertEqual(rc, 0)
                saved = json.loads(out_p.read_text(encoding="utf-8"))
                self.assertEqual(saved["id"], "run_test1")
                self.assertIn("POST /api/runs/gate", calls)
                self.assertIn("GET /api/runs/run_test1", calls)
        finally:
            srv.shutdown()
            srv.server_close()

    def test_render_agy_cli_manifests_from_pinned_compatible_with_official_schema(self) -> None:
        sha = "b" * 128
        fixture_pinned = {
            "schemaVersion": 1,
            "cliTools": {
                "agy": {
                    "displayName": "Antigravity CLI (agy)",
                    "version": "1.6.2",
                    "status": "approved",
                    "approvedAt": "2026-12-22T17:00:00Z",
                    "minSupportedVersion": "1.5.17",
                    "supportedVersions": ["1.5.17", "1.6.2"],
                    "channel": "tako-managed",
                    "platforms": {
                        "darwin_arm64": {
                            "url": "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.6.2/darwin-arm/cli_mac_arm64.tar.gz",
                            "sha512": sha,
                            "size": 85000000,
                        },
                        "windows_amd64": {
                            "url": "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.6.2/windows-x64/cli_windows_x64.exe",
                            "sha512": sha,
                            "size": 240000000,
                        },
                        "windows_arm64": {
                            "url": "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.6.2/windows-arm/cli_windows_arm64.exe",
                            "sha512": sha,
                            "size": 230000000,
                        },
                    },
                }
            },
        }
        files = self.mod.render_agy_cli_manifests_from_pinned(fixture_pinned, generated_at="2026-12-22T17:00:00Z")
        self.assertIn("darwin_arm64.json", files)
        self.assertIn("windows_amd64.json", files)
        self.assertIn("windows_arm64.json", files)
        self.assertIn("index.json", files)
        mac = files["darwin_arm64.json"]
        self.assertEqual(mac["version"], "1.6.2")
        self.assertTrue(mac["url"].startswith("https://"))
        self.assertEqual(len(mac["sha512"]), 128)
        self.assertEqual(mac["minSupportedVersion"], "1.5.17")
        self.assertEqual(mac["supportedVersions"], ["1.5.17", "1.6.2"])
        self.assertEqual(mac["channel"], "tako-managed")
        self.assertEqual(files["index.json"]["version"], "1.6.2")
        self.assertIn("windows_arm64", files["index.json"]["platforms"])

    def test_verify_and_promote_agy_cli_independently_enforces_cli_smoke(self) -> None:
        sha = "a" * 128
        platforms = {
            plat: {
                "version": "1.6.2",
                "url": f"https://storage.googleapis.com/antigravity-public/antigravity-cli/1.6.2/{plat}.tar.gz",
                "sha512": sha,
            }
            for plat in (*self.mod.AGY_CLI_REQUIRED_PLATFORMS, "windows_arm64")
        }
        candidate = {
            "cliTools": {
                "agy": {
                    "upstreamEntry": {
                        "version": "1.6.2",
                        "platforms": platforms,
                    }
                }
            }
        }
        # Missing smoke report fails when require_smoke_report=True
        missing_smoke = self.mod.verify_agy_cli_candidate(
            candidate, smoke_report=None, require_smoke_report=True
        )
        self.assertEqual(missing_smoke["overall"], "fail")
        self.assertEqual(missing_smoke["gates"]["cliSmoke"]["status"], "fail")

        # Failed active path blocks promotion
        smoke_failed = {
            "toolId": "agy",
            "version": "1.6.2",
            "overall": "fail",
            "platforms": {
                "macos": {
                    "runId": "run-mac-1",
                    "overall": "pass",
                    "activePath1Gateway": {"ok": True},
                    "activePath2SeatBridge": {"ok": True},
                },
                "windows": {
                    "runId": "run-win-1",
                    "overall": "fail",
                    "activePath1Gateway": {"ok": True},
                    "activePath2SeatBridge": {"ok": False},
                },
            },
        }
        failed = self.mod.verify_agy_cli_candidate(
            candidate, smoke_report=smoke_failed, require_smoke_report=True
        )
        self.assertEqual(failed["overall"], "fail")
        self.assertEqual(failed["gates"]["cliSmoke"]["status"], "fail")

        mac_only = {
            "toolId": "agy",
            "version": "1.6.2",
            "overall": "pass",
            "platforms": {
                "macos": smoke_failed["platforms"]["macos"],
            },
        }
        mac_only_result = self.mod.verify_agy_cli_candidate(
            candidate, smoke_report=mac_only, require_smoke_report=True
        )
        self.assertEqual(mac_only_result["overall"], "fail")
        self.assertEqual(mac_only_result["gates"]["cliSmoke"]["status"], "fail")

        pinned = {
            "schemaVersion": 1,
            "updatedAt": "2026-12-22T00:00:00Z",
            "apps": {
                "claude": {"version": "19.39161.7", "status": "approved"},
            },
            "cliTools": {
                "agy": {
                    "displayName": "Antigravity CLI (agy)",
                    "version": "1.5.17",
                    "status": "approved",
                    "minSupportedVersion": "1.5.16",
                    "supportedVersions": ["1.5.16", "1.5.17"],
                    "channel": "tako-managed",
                    "platforms": {},
                }
            },
        }
        original_apps = json.loads(json.dumps(pinned["apps"]))
        with self.assertRaises(ValueError):
            self.mod.promote_agy_cli_candidate(pinned, candidate, failed)
        with self.assertRaises(ValueError):
            self.mod.promote_agy_cli_candidate(pinned, candidate, mac_only_result)

        # Dual-platform passing active-path smoke report passes and promotes cleanly
        smoke_ready = {
            "toolId": "agy",
            "version": "1.6.2",
            "overall": "pass",
            "platforms": {
                "macos": {
                    "runId": "run-mac-2",
                    "overall": "pass",
                    "activePath1Gateway": {"ok": True},
                    "activePath2SeatBridge": {"ok": True},
                },
                "windows": {
                    "runId": "run-win-2",
                    "overall": "pass",
                    "activePath1Gateway": {"ok": True},
                    "activePath2SeatBridge": {"ok": True},
                },
            },
        }

        # Missing toolId, missing version, or non-pass overall must fail verification
        missing_tool = json.loads(json.dumps(smoke_ready))
        missing_tool.pop("toolId")
        missing_tool_res = self.mod.verify_agy_cli_candidate(
            candidate, smoke_report=missing_tool, require_smoke_report=True
        )
        self.assertEqual(missing_tool_res["overall"], "fail")
        self.assertEqual(missing_tool_res["gates"]["cliSmoke"]["status"], "fail")

        missing_version = json.loads(json.dumps(smoke_ready))
        missing_version.pop("version")
        missing_version_res = self.mod.verify_agy_cli_candidate(
            candidate, smoke_report=missing_version, require_smoke_report=True
        )
        self.assertEqual(missing_version_res["overall"], "fail")
        self.assertEqual(missing_version_res["gates"]["cliSmoke"]["status"], "fail")

        warn_overall = json.loads(json.dumps(smoke_ready))
        warn_overall["overall"] = "warn"
        warn_overall_res = self.mod.verify_agy_cli_candidate(
            candidate, smoke_report=warn_overall, require_smoke_report=True
        )
        self.assertEqual(warn_overall_res["overall"], "fail")
        self.assertEqual(warn_overall_res["gates"]["cliSmoke"]["status"], "fail")

        unknown_plat_overall = json.loads(json.dumps(smoke_ready))
        unknown_plat_overall["platforms"]["windows"]["overall"] = "unknown"
        unknown_plat_res = self.mod.verify_agy_cli_candidate(
            candidate, smoke_report=unknown_plat_overall, require_smoke_report=True
        )
        self.assertEqual(unknown_plat_res["overall"], "fail")
        self.assertEqual(unknown_plat_res["gates"]["cliSmoke"]["status"], "fail")

        passed = self.mod.verify_agy_cli_candidate(
            candidate, smoke_report=smoke_ready, require_smoke_report=True
        )
        self.assertEqual(passed["overall"], "pass")
        self.assertEqual(passed["gates"]["checksumVerify"]["status"], "pass")
        self.assertEqual(passed["gates"]["cliSmoke"]["status"], "pass")

        updated = self.mod.promote_agy_cli_candidate(pinned, candidate, passed)
        self.assertEqual(updated["cliTools"]["agy"]["version"], "1.6.2")
        self.assertEqual(updated["cliTools"]["agy"]["supportedVersions"], ["1.5.17", "1.6.2"])
        self.assertEqual(updated["cliTools"]["agy"]["minSupportedVersion"], "1.5.17")
        self.assertIn("windows_arm64", updated["cliTools"]["agy"]["platforms"])
        # Independent promotion must never mutate Desktop app pins
        self.assertEqual(updated["apps"], original_apps)

        # build_check_report cites active-path TestBench smoke instead of retired agy-gateway Gate 5
        report_json, md = self.mod.build_check_report(
            pinned={"schemaVersion": 1, "apps": {}, "cliTools": {"agy": {"version": "1.5.17", "status": "approved"}}},
            upstream_manifest={"apps": {}},
            changelogs={},
            upstream_cli_tools={"agy": {"displayName": "Antigravity CLI (agy)", "version": "1.6.2", "platforms": platforms}},
        )
        self.assertTrue(report_json["cliTools"]["agy"]["hasUpstreamUpdate"])
        self.assertIn("现役双链路", md)
        self.assertNotIn("Gate 5", md)

    def test_verify_dual_concurrent_orchestration_markdown_and_hq(self) -> None:
        calls: list[tuple[str, str, str]] = []

        def fake_req(base: str, method: str, path: str, body: dict | None = None) -> dict:
            calls.append((base, method, path))
            is_mac = "18796" in base
            is_hq = "8789" in base
            if is_hq:
                self.assertEqual(path, "/v1/events")
                self.assertEqual((body or {}).get("event_type"), "releaselab.dual_verify_ready")
                return {"ok": True, "ticket_id": "t_dual_001"}
            if method == "POST" and path == "/api/runs/gate":
                rid = "mac_g1" if is_mac else "win_g1"
                return {"ok": True, "data": {"runs": [{"id": rid}]}}
            if method == "POST" and path == "/api/runs/smoke":
                rid = "mac_s1" if is_mac else "win_s1"
                return {"ok": True, "data": {"run": {"id": rid}}}
            if method == "GET" and path.endswith("g1"):
                return {
                    "ok": True,
                    "data": {
                        "id": "mac_g1" if is_mac else "win_g1",
                        "app_id": "claude",
                        "target_version": "18.19841.1",
                        "status": "pass",
                        "summary": "gate pass",
                        "gates": {
                            "localization": {"status": "pass", "details": ["98.5% covered"]},
                            "injection": {"status": "pass", "details": ["5/5 anchors"]},
                            "anomalyAudit": {"status": "pass", "details": ["ok"]},
                        },
                        "artifacts": {
                            "extraAudit": {"claudeCodeVersion": "2.1.334"},
                            "i18nDiff": {
                                "totalKeys": 200,
                                "coveredKeys": 197,
                                "missingCount": 3,
                                "newlyAddedMissingCount": 1,
                                "coveragePct": 98.5,
                                "artifactFile": "missing_i18n.json",
                            },
                            "realPatch": {
                                "executed": True,
                                "ok": True,
                                "engine": "tako-switch-ui-patch-worker",
                                "codesignOk": True,
                            },
                        },
                    },
                }
            if method == "GET" and path.endswith("s1"):
                return {
                    "ok": True,
                    "data": {
                        "id": "mac_s1" if is_mac else "win_s1",
                        "app_id": "claude",
                        "target_version": "18.19841.1",
                        "status": "pass",
                        "summary": "冷启动(已真汉化) pass: 存活 15s",
                        "smoke": {"screenshotFile": "smoke.png", "patched": True},
                    },
                }
            raise AssertionError(f"Unexpected call: {base} {method} {path}")

        cand = {
            "apps": {
                "claude": {
                    "displayName": "Claude Desktop",
                    "upstreamEntry": {
                        "displayName": "Claude Desktop",
                        "version": "18.19841.1",
                        "platforms": {
                            "macos-universal": {"url": "https://example.com/Claude.zip", "version": "18.19841.1"},
                            "windows-x64": {"url": "https://example.com/Claude.exe", "version": "18.19841.1"},
                        },
                    },
                    "changelog": {
                        "entries": [
                            {
                                "body": "- Fix startup crash on macOS\n- Improve MCP tool response latency",
                                "publishedAt": "2026-12-01T10:00:00Z",
                            }
                        ]
                    },
                }
            }
        }
        report = self.mod.run_dual_platform_verify(
            app_id="claude",
            mac_lab_url="http://172.17.66.26:18796",
            win_lab_url="http://172.17.66.6:18795",
            candidate_report=cand,
            poll_interval_sec=0.01,
            request_fn=fake_req,
        )
        self.assertEqual(report["overall"], "pass")
        self.assertTrue(report["dualPlatform"])
        self.assertEqual(report["gates"]["runtimeSmoke"]["status"], "pass")
        self.assertEqual(report["i18nSummary"]["macos"]["coveragePct"], 98.5)
        self.assertIn("missing_i18n.json", report["i18nSummary"]["windows"]["diffArtifactUrl"])
        self.assertIn("smoke.png", report["screenshots"]["macos"])
        self.assertIn("smoke.png", report["screenshots"]["windows"])
        self.assertIn("2.1.334", report["suggestedReleaseNotes"])
        self.assertTrue(any("修复" in h for h in report["suggestedHighlights"]))

        md = self.mod.format_dual_verify_markdown(report)
        self.assertIn("双机发布验收报告", md)
        self.assertIn("missing_i18n.json", md)
        self.assertIn("smoke.png", md)

        hq = self.mod.push_dual_verify_hq_event(report, hq_url="http://172.17.66.26:8789", request_fn=fake_req)
        self.assertEqual(hq["ticket_id"], "t_dual_001")

    def test_canary_promote_render_and_auto_clear_on_stable_promote(self) -> None:
        pinned = json.loads(self.mod.DEFAULT_PINNED_PATH.read_text(encoding="utf-8"))
        orig_stable_ver = pinned["apps"]["claude"]["version"]
        cand = {
            "apps": {
                "claude": {
                    "displayName": "Claude Desktop",
                    "upstreamEntry": {
                        "displayName": "Claude Desktop",
                        "version": "18.19841.1",
                        "platforms": {
                            "macos-universal": {"url": "https://example.com/Claude.zip", "version": "18.19841.1"},
                            "windows-x64": {"url": "https://example.com/Claude.exe", "version": "18.19841.1"},
                        },
                    },
                    "changelog": {"entries": [{"body": "- Add dark theme polish\n- Fix crash when opening settings"}]},
                }
            }
        }
        dual_gate = {
            "appId": "claude",
            "version": "18.19841.1",
            "dualPlatform": True,
            "overall": "pass",
            "platforms": {"macos": {"status": "pass"}, "windows": {"status": "pass"}},
            "gates": {
                "localization": {"status": "pass"},
                "injection": {"status": "pass"},
                "anomalyAudit": {"status": "pass"},
                "runtimeSmoke": {"status": "pass"},
            },
            "i18nSummary": {"macos": {"coveragePct": 99.1}, "windows": {"coveragePct": 99.1}},
        }

        # Promote to canary: stable apps untouched, canaryApps populated with auto Chinese notes
        with_canary = self.mod.promote_candidate(pinned, "claude", cand, dual_gate, channel="canary")
        self.assertEqual(with_canary["apps"]["claude"]["version"], orig_stable_ver)
        self.assertEqual(with_canary["canaryApps"]["claude"]["version"], "18.19841.1")
        self.assertEqual(with_canary["canaryApps"]["claude"]["status"], "canary")
        self.assertTrue(with_canary["canaryApps"]["claude"]["releaseNotes"])
        self.assertTrue(len(with_canary["canaryApps"]["claude"]["highlights"]) >= 1)
        self.assertIn("macOS 与 Windows 双端", with_canary["canaryApps"]["claude"]["compatibilityNote"])
        self.assertTrue(with_canary["canaryApps"]["claude"].get("verificationAudit"))

        stable_mf = self.mod.render_manifest_from_pinned(with_canary)
        canary_mf = self.mod.render_canary_manifest_from_pinned(with_canary)
        self.assertEqual(stable_mf["apps"]["claude"]["version"], orig_stable_ver)
        self.assertEqual(canary_mf["channel"], "canary")
        self.assertEqual(canary_mf["apps"]["claude"]["version"], "18.19841.1")
        self.assertNotIn("verificationAudit", canary_mf["apps"]["claude"])

        # Promote to stable: updates stable apps and automatically clears canaryApps[claude]
        promoted_stable = self.mod.promote_candidate(with_canary, "claude", cand, dual_gate, channel="stable")
        self.assertEqual(promoted_stable["apps"]["claude"]["version"], "18.19841.1")
        self.assertNotIn("canaryApps", promoted_stable)

        # Failing dual gate must refuse both canary and stable promotion
        failed_gate = {**dual_gate, "overall": "fail"}
        with self.assertRaises(ValueError):
            self.mod.promote_candidate(pinned, "claude", cand, failed_gate, channel="canary")

    def test_fetch_changelogs_never_injects_internal_placeholder_bodies(self) -> None:
        # Upstream sources that ship no release notes must yield empty bodies —
        # internal pipeline jargon (e.g. "请通过 verify-macos 三门禁对比 app.asar 变更")
        # must never land in entries, since synthesize/promote consume bodies downstream.
        def fake_json(url: str, timeout: int = 15):
            if "dsh-tako-desktop" in url or "claude-code" in url or "openai/codex" in url:
                return []
            if "downloads.claude.ai" in url:
                return {"releases": [{"version": "1.0.0", "updateTo": {"version": "1.0.0", "pub_date": "2026-12-01", "notes": ""}}]}
            raise AssertionError(f"unexpected url {url}")

        def fake_text(url: str, timeout: int = 15, headers=None) -> str:
            if "appcast.xml" in url:
                return (
                    "<rss><channel>"
                    "<item><title>1.2.3</title><pubDate>Mon, 01 Dec 2026</pubDate></item>"
                    "</channel></rss>"
                )
            if "antigravity-hub-auto-updater" in url:
                return "version: 2.38.0\nreleaseDate: '2026-12-01'\nsha512: abc\n"
            if "workbuddy.cn" in url:
                return "<html><body>2.0.1 版本发布（2026-12-01）</body></html>"
            raise AssertionError(f"unexpected url {url}")

        orig_json, orig_text = self.mod.http_get_json, self.mod.http_get_text
        self.mod.http_get_json = fake_json
        self.mod.http_get_text = fake_text
        try:
            notes = self.mod.fetch_changelogs({})
        finally:
            self.mod.http_get_json, self.mod.http_get_text = orig_json, orig_text

        for app_id, info in notes.items():
            for entry in info.get("entries") or []:
                body = str(entry.get("body") or "")
                self.assertFalse(
                    self.mod._is_internal_placeholder_body(body),
                    f"{app_id} entry body contains internal placeholder jargon: {body[:80]}",
                )
        # Sources without notes carry version/date but an empty body
        self.assertIn("antigravity", notes)
        agy_entries = notes["antigravity"]["entries"]
        self.assertEqual(len(agy_entries), 1)
        self.assertEqual(agy_entries[0]["version"], "2.38.0")
        self.assertEqual(agy_entries[0]["body"], "")

    def test_synthesize_never_copies_internal_placeholder_into_user_copy(self) -> None:
        placeholder = "(updater yml 未附 releaseNotes，请通过 verify-macos 三门禁对比 app.asar 变更)"
        cand = {
            "displayName": "Google Antigravity",
            "upstreamEntry": {"version": "2.38.0"},
            "changelog": {"entries": [{"version": "2.38.0", "body": placeholder}]},
        }
        out = self.mod.synthesize_zh_release_notes(
            app_id="antigravity",
            version="2.38.0",
            display_name="Google Antigravity",
            cand_app=cand,
            gate_report=None,
        )
        # Placeholder-shaped bodies route to the empty-upstream fallback, never verbatim copy
        self.assertIn("未随版本发布更新说明", out["releaseNotes"])
        self.assertNotIn("verify-macos", out["releaseNotes"])
        self.assertNotIn("app.asar", out["releaseNotes"])
        for h in out["highlights"]:
            self.assertNotIn("verify-macos", h)
            self.assertNotIn("app.asar", h)

        # Legitimate mostly-Chinese upstream notes keep the verbatim first-line copy path
        legit = {
            "changelog": {
                "entries": [{"version": "2.0.1", "body": "全新多任务并行的智能体工作台，支持批量自动化处理"}]
            }
        }
        out2 = self.mod.synthesize_zh_release_notes(
            app_id="workbuddy",
            version="2.0.1",
            display_name="WorkBuddy",
            cand_app=legit,
            gate_report=None,
        )
        self.assertIn("智能体工作台", out2["releaseNotes"])

        # Entries present but all bodies empty must not claim invented feature fixes
        empty_body_cand = {"changelog": {"entries": [{"version": "2.38.0", "body": ""}]}}
        out3 = self.mod.synthesize_zh_release_notes(
            app_id="antigravity",
            version="2.38.0",
            display_name="Google Antigravity",
            cand_app=empty_body_cand,
            gate_report=None,
        )
        self.assertIn("未随版本发布更新说明", out3["releaseNotes"])
        self.assertNotIn("稳定性修复", out3["releaseNotes"])

    def test_internal_placeholder_catchall_covers_codex_appcast_variant(self) -> None:
        # The codex Sparkle appcast placeholder shape uses "无正文更新日志…请核对" —
        # it must be caught even if the marker literals (差分 / openai/codex CLI 变更)
        # were reworded away, purely by the "更新日志 + 请核对/请通过" shape.
        codex_variant = "(Sparkle appcast 无正文更新日志，请核对 openai/codex CLI 变更与本地包差分)"
        self.assertTrue(self.mod._is_internal_placeholder_body(codex_variant))

        # Marker-independent reworded variants of the same operator-instruction shape
        reworded = "(appcast 未附更新日志，请核对上游发布记录后手工补写)"
        self.assertTrue(self.mod._is_internal_placeholder_body(reworded))
        self.assertTrue(
            self.mod._is_internal_placeholder_body(
                "(updater yml 未附 releaseNotes，请通过三门禁对比安装包变更)"
            )
        )

        # Real upstream notes must not be misclassified: no operator instruction
        self.assertFalse(
            self.mod._is_internal_placeholder_body("全新多任务并行的智能体工作台，支持批量自动化处理")
        )
        self.assertFalse(self.mod._is_internal_placeholder_body(""))

        # The codex variant body routes to the honest empty-upstream fallback in synthesis
        cand = {
            "displayName": "Codex",
            "upstreamEntry": {"version": "26.1123.91003"},
            "changelog": {"entries": [{"version": "26.1123.91003", "body": codex_variant}]},
        }
        out = self.mod.synthesize_zh_release_notes(
            app_id="codex",
            version="26.1123.91003",
            display_name="Codex",
            cand_app=cand,
            gate_report=None,
        )
        self.assertIn("未随版本发布更新说明", out["releaseNotes"])
        self.assertNotIn("请核对", out["releaseNotes"])
        for h in out["highlights"]:
            self.assertNotIn("请核对", h)
            self.assertNotIn("appcast", h)

        # Placeholder first entry must not shadow a real changelog body behind it
        mixed = {
            "changelog": {
                "entries": [
                    {"version": "26.1123.91003", "body": codex_variant},
                    {"version": "26.1123.91003", "body": "本次发布包含若干问题修复与体验改进"},
                ]
            }
        }
        out2 = self.mod.synthesize_zh_release_notes(
            app_id="codex",
            version="26.1123.91003",
            display_name="Codex",
            cand_app=mixed,
            gate_report=None,
        )
        self.assertNotIn("请核对", out2["releaseNotes"])
        self.assertIn("问题修复", out2["releaseNotes"])

    def test_compatibility_note_follows_runtime_smoke_status(self) -> None:
        base_gate = {
            "appId": "antigravity",
            "version": "2.38.0",
            "dualPlatform": True,
            "overall": "pass",
            "platforms": {"macos": {"status": "pass"}, "windows": {"status": "pass"}},
            "gates": {
                "localization": {"status": "pass"},
                "injection": {"status": "pass"},
                "anomalyAudit": {"status": "warn"},
            },
        }
        cand = {
            "apps": {
                "antigravity": {
                    "displayName": "Google Antigravity",
                    "upstreamEntry": {"version": "2.38.0"},
                    "changelog": {"entries": []},
                }
            }
        }

        def synth(gate: dict) -> dict:
            return self.mod.synthesize_zh_release_notes(
                app_id="antigravity",
                version="2.38.0",
                display_name="Google Antigravity",
                cand_app=cand["apps"]["antigravity"],
                gate_report=gate,
            )

        smoke_pass = {**base_gate, "gates": {**base_gate["gates"], "runtimeSmoke": {"status": "pass"}}}
        note_pass = synth(smoke_pass)["compatibilityNote"]
        self.assertIn("macOS 与 Windows 双端", note_pass)
        self.assertEqual(self.mod.find_user_facing_jargon_violations(note_pass, "compatibilityNote"), [])

        smoke_skipped = {**base_gate, "gates": {**base_gate["gates"], "runtimeSmoke": {"status": "skipped"}}}
        notes_skipped = synth(smoke_skipped)
        self.assertEqual(
            self.mod.find_user_facing_jargon_violations(notes_skipped["compatibilityNote"], "compatibilityNote"),
            [],
        )
        self.assertNotIn("冒烟", notes_skipped["compatibilityNote"])
        self.assertNotIn("待补验", notes_skipped["compatibilityNote"])

        smoke_failed = {**base_gate, "gates": {**base_gate["gates"], "runtimeSmoke": {"status": "fail"}}}
        note_failed = synth(smoke_failed)["compatibilityNote"]
        self.assertIn("暂缓升级", note_failed)
        self.assertEqual(self.mod.find_user_facing_jargon_violations(note_failed, "compatibilityNote"), [])

        # Fallback release notes must not invent feature claims when upstream ships no changelog
        self.assertIn("未随版本发布更新说明", notes_skipped["releaseNotes"])
        self.assertNotIn("稳定性修复", notes_skipped["releaseNotes"])

    def test_user_copy_linter_blocks_internal_engineering_jargon(self) -> None:
        asar_token = "app" + ".asar"
        leaked_workbuddy_note = (
            "已通过 macOS arm64 与 Windows 双端沙盒三门禁验收（TestBench run-20261222-026 / "
            "run-20261222-027，2026-12-22T16:02Z，6/6 PASS，cleaned=true）。双端 "
            f"{asar_token}.unpacked/cli/product.json 均确认 CustomModelsJSON=true，models.json / "
            "custom-local: / mcp.json / cb-newtask:model 四项锚点 4/4 完整，原厂腾讯签名校验有效。"
            "双端 anomalyAudit 仅因尚无 workbuddy 基线档案提示 warn，属首次建档空缺不阻塞放行；"
            "WorkBuddy 原生简体中文且走腾讯官方国内 COS 直链，无需额外汉化补丁或海外镜像转发。"
        )
        violations = self.mod.find_user_facing_jargon_violations(leaked_workbuddy_note, "compatibilityNote")
        joined = "\n".join(violations)
        for expected in (
            "TestBench",
            "TestBench run ID",
            "ISO timestamp",
            "ASAR archive path",
            "internal JSON filename",
            "CustomModelsJSON",
            "anomalyAudit",
            "COS",
            "too long",
        ):
            self.assertIn(expected, joined)

        clean_note = (
            "已通过 macOS 与 Windows 双端兼容性及官方签名验证，原生简体中文并采用官方高速直链下载，"
            "安装后可直接使用 Tako 模型。"
        )
        self.assertEqual(self.mod.find_user_facing_jargon_violations(clean_note, "compatibilityNote"), [])

    def test_promote_rejects_jargon_in_user_fields_and_isolates_verification_audit(self) -> None:
        pinned = json.loads(self.mod.DEFAULT_PINNED_PATH.read_text(encoding="utf-8"))
        cand = {
            "apps": {
                "workbuddy": {
                    "displayName": "WorkBuddy",
                    "upstreamEntry": {
                        "displayName": "WorkBuddy",
                        "version": "5.14.0",
                        "platforms": pinned["apps"]["workbuddy"]["platforms"],
                    },
                    "changelog": {"entries": []},
                }
            }
        }
        gate = {
            "appId": "workbuddy",
            "version": "5.14.0",
            "dualPlatform": True,
            "overall": "pass",
            "platforms": {"macos": {"status": "pass"}, "windows": {"status": "pass"}},
            "gates": {
                "localization": {"status": "pass"},
                "injection": {"status": "pass"},
                "anomalyAudit": {"status": "warn"},
            },
        }
        # Passing internal jargon into user-facing compatibility_note must be blocked
        with self.assertRaises(ValueError) as ctx:
            self.mod.promote_candidate(
                pinned,
                "workbuddy",
                cand,
                gate,
                compatibility_note="已通过 TestBench run-20261223-010 6/6 PASS，cleaned=true。",
            )
        self.assertIn("verification-audit", str(ctx.exception))

        # Passing internal audit details via verification_audit succeeds and never leaks into manifest.json
        audit_log = (
            "TestBench run-20261223-010 / run-20261223-011, 2026-12-23T03:00Z, 6/6 PASS, "
            "cleaned=true, CustomModelsJSON=true, anomalyAudit warn."
        )
        updated = self.mod.promote_candidate(
            pinned,
            "workbuddy",
            cand,
            gate,
            verification_audit=audit_log,
        )
        self.assertEqual(updated["apps"]["workbuddy"]["verificationAudit"], audit_log)
        rendered = self.mod.render_manifest_from_pinned(updated)
        wb_rendered = rendered["apps"]["workbuddy"]
        self.assertNotIn("verificationAudit", wb_rendered)
        self.assertNotIn("changelogSummary", wb_rendered)
        self.assertNotIn("gates", wb_rendered)
        self.assertEqual(self.mod.validate_manifest_user_copy(rendered), [])

    def test_repo_manifest_and_pinned_pass_user_copy_validation(self) -> None:
        manifest = json.loads(self.mod.DEFAULT_MANIFEST_PATH.read_text(encoding="utf-8"))
        pinned = json.loads(self.mod.DEFAULT_PINNED_PATH.read_text(encoding="utf-8"))
        self.assertEqual(self.mod.validate_manifest_user_copy(manifest), [])
        self.assertEqual(self.mod.validate_pinned_user_copy(pinned), [])
        for app_id in ("dsh-tako", "codex", "claude", "antigravity", "workbuddy"):
            self.assertTrue(pinned["apps"][app_id].get("verificationAudit"))
            self.assertNotIn("verificationAudit", manifest["apps"][app_id])


if __name__ == "__main__":
    unittest.main()
