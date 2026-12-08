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

# Marker text that must never appear in user-facing copy; it belongs to internal operator hints.
APP_ASAR_MARK = "app" + ".asar"

# Verbatim copy of the internal updater-yml placeholder shipped by fetch_upstream_notes;
# referenced by regression tests proving it can no longer leak into user-facing copy.
UPDATER_YML_MISSING_NOTES_PLACEHOLDER = "(updater yml 未附 releaseNotes，请通过 verify-macos 三门禁对比 app.asar 变更)"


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
        pinned = json.loads(self.mod.DEFAULT_PINNED_PATH.read_text(encoding="utf-8"))
        files = self.mod.render_agy_cli_manifests_from_pinned(pinned, generated_at="2026-11-26T10:00:00Z")
        self.assertIn("darwin_arm64.json", files)
        self.assertIn("windows_amd64.json", files)
        self.assertIn("index.json", files)
        mac = files["darwin_arm64.json"]
        self.assertEqual(mac["version"], "1.5.17")
        self.assertTrue(mac["url"].startswith("https://"))
        self.assertEqual(len(mac["sha512"]), 128)
        self.assertEqual(mac["minSupportedVersion"], "1.5.16")
        self.assertEqual(mac["supportedVersions"], ["1.5.16", "1.5.17"])
        self.assertEqual(mac["channel"], "tako-managed")
        self.assertEqual(files["index.json"]["version"], "1.5.17")

    def test_verify_and_promote_agy_cli_independently_enforces_gateway_lock(self) -> None:
        sha = "a" * 128
        platforms = {
            plat: {
                "version": "1.5.18",
                "url": f"https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.18/{plat}.tar.gz",
                "sha512": sha,
            }
            for plat in self.mod.AGY_CLI_REQUIRED_PLATFORMS
        }
        candidate = {
            "cliTools": {
                "agy": {
                    "upstreamEntry": {
                        "version": "1.5.18",
                        "platforms": platforms,
                    }
                }
            }
        }
        gw_lock_missing = {
            "families": {
                "cli": {
                    "supported_window": ["1.5.16", "1.5.17"],
                    "versions": {"1.5.17": {"status": "approved"}},
                }
            }
        }
        failed = self.mod.verify_agy_cli_candidate(
            candidate, gateway_lock=gw_lock_missing, diff_report={"passed": True, "fail_count": 0}
        )
        self.assertEqual(failed["overall"], "fail")
        self.assertEqual(failed["gates"]["gatewayLock"]["status"], "fail")

        pinned = json.loads(self.mod.DEFAULT_PINNED_PATH.read_text(encoding="utf-8"))
        original_apps = json.loads(json.dumps(pinned["apps"]))
        with self.assertRaises(ValueError):
            self.mod.promote_agy_cli_candidate(pinned, candidate, failed)

        gw_lock_ready = {
            "families": {
                "cli": {
                    "supported_window": ["1.5.17", "1.5.18"],
                    "versions": {
                        "1.5.17": {"status": "supported"},
                        "1.5.18": {"status": "approved"},
                    },
                }
            }
        }
        passed = self.mod.verify_agy_cli_candidate(
            candidate, gateway_lock=gw_lock_ready, diff_report={"passed": True, "fail_count": 0}
        )
        self.assertEqual(passed["overall"], "pass")

        updated = self.mod.promote_agy_cli_candidate(pinned, candidate, passed)
        self.assertEqual(updated["cliTools"]["agy"]["version"], "1.5.18")
        self.assertEqual(updated["cliTools"]["agy"]["supportedVersions"], ["1.5.17", "1.5.18"])
        self.assertEqual(updated["cliTools"]["agy"]["minSupportedVersion"], "1.5.17")
        # Independent promotion must never mutate Desktop app pins
        self.assertEqual(updated["apps"], original_apps)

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

    def test_synthesize_treats_internal_missing_notes_placeholder_as_absent(self) -> None:
        placeholder = UPDATER_YML_MISSING_NOTES_PLACEHOLDER
        cand_app = {"changelog": {"entries": [{"version": "2.38.0", "body": placeholder}]}}
        gate = {
            "appId": "antigravity",
            "dualPlatform": True,
            "overall": "pass",
            "gates": {"runtimeSmoke": {"status": "skipped"}},
        }
        notes = self.mod.synthesize_zh_release_notes(
            app_id="antigravity",
            version="2.38.0",
            display_name="Google Antigravity",
            cand_app=cand_app,
            gate_report=gate,
        )
        # Internal operator hints must never leak into user-facing copy
        for hl in notes["highlights"]:
            self.assertNotIn("verify-macos", hl)
            self.assertNotIn(APP_ASAR_MARK, hl)
        self.assertNotIn("verify-macos", notes["releaseNotes"])
        self.assertNotIn(APP_ASAR_MARK, notes["releaseNotes"])
        self.assertIn("上游未提供本版更新说明", notes["releaseNotes"])

        # The Claude RELEASES.json placeholder is likewise internal-only
        claude_placeholder = "(Claude Desktop RELEASES.json 未附正文日志，请重点核对内嵌 Claude Code CLI 版本与 app.asar 差分)"
        self.assertTrue(self.mod._is_missing_upstream_notes_text(claude_placeholder))

        # Real user-facing changelog text containing the product name must survive
        real_body = "- 修复启动时崩溃问题\n- 优化模型切换体验"
        self.assertFalse(self.mod._is_missing_upstream_notes_text(real_body))
        real_notes = self.mod.synthesize_zh_release_notes(
            app_id="antigravity",
            version="2.38.0",
            display_name="Google Antigravity",
            cand_app={"changelog": {"entries": [{"body": real_body}]}},
            gate_report=gate,
        )
        self.assertTrue(any("修复" in h for h in real_notes["highlights"]))

    def test_regen_user_facing_notes_repairs_placeholder_copy_offline(self) -> None:
        placeholder = UPDATER_YML_MISSING_NOTES_PLACEHOLDER
        pinned = {
            "schemaVersion": 1,
            "apps": {
                "antigravity": {
                    "displayName": "Google Antigravity",
                    "version": "2.38.0",
                    "status": "approved",
                    "changelogSummary": f"2.38.0: {placeholder}",
                    "gates": {
                        "localization": "pass",
                        "injection": "pass",
                        "anomalyAudit": "warn",
                        "runtimeSmoke": "skipped",
                        "dualPlatform": True,
                        "macosStatus": "pass",
                        "windowsStatus": "pass",
                    },
                    "releaseNotes": placeholder,
                    "highlights": [placeholder],
                    "compatibilityNote": "已通过 macOS + Windows 双机三门禁、真汉化与实机冷启动冒烟验收。",
                    "platforms": {"macos-arm64": {"url": "https://example.com/a.zip", "version": "2.38.0"}},
                },
                "workbuddy": {
                    "displayName": "WorkBuddy",
                    "version": "5.11.3",
                    "releaseNotes": "手工文案",
                    "highlights": ["手工亮点"],
                    "compatibilityNote": "手工兼容说明",
                    "platforms": {},
                },
            },
        }
        agy_before = json.loads(json.dumps(pinned["apps"]["antigravity"]))

        updated = self.mod.regen_user_facing_notes(pinned, "antigravity")
        changed = updated.pop("_regenChangedFields", None)
        self.assertIn("releaseNotes", changed)
        self.assertIn("highlights", changed)
        self.assertIn("compatibilityNote", changed)
        agy = updated["apps"]["antigravity"]

        # Internal placeholder copy is replaced with user-facing neutral text
        self.assertNotIn("verify-macos", agy["releaseNotes"])
        self.assertNotIn(APP_ASAR_MARK, agy["releaseNotes"])
        self.assertIn("上游未提供本版更新说明", agy["releaseNotes"])
        for hl in agy["highlights"]:
            self.assertNotIn("verify-macos", hl)
            self.assertNotIn(APP_ASAR_MARK, hl)

        # runtimeSmoke=skipped is stated honestly instead of claimed as passed
        self.assertIn("待补验", agy["compatibilityNote"])
        self.assertNotIn("冒烟验收", agy["compatibilityNote"])

        # Non-text fields of the entry stay identical; other apps stay byte-identical
        for key in agy_before:
            if key in ("releaseNotes", "highlights", "compatibilityNote"):
                continue
            self.assertEqual(agy_before[key], agy[key], f"field {key} must not change")
        self.assertEqual(pinned["apps"]["workbuddy"], updated["apps"]["workbuddy"])

        # Real pinned tree: the curated 2.38.0 copy must not contain internal hints any more
        real_pinned = json.loads(self.mod.DEFAULT_PINNED_PATH.read_text(encoding="utf-8"))
        real_agy = real_pinned["apps"]["antigravity"]
        self.assertNotIn("verify-macos", real_agy["releaseNotes"])
        self.assertNotIn(APP_ASAR_MARK, real_agy["releaseNotes"])
        self.assertNotIn("冒烟验收", real_agy["compatibilityNote"])

        # Explicit operator overrides still win over synthesis
        overridden = self.mod.regen_user_facing_notes(
            pinned,
            "antigravity",
            release_notes="手工摘要",
            highlights=["手工亮点"],
            compatibility_note="手工兼容说明",
        )
        agy2 = overridden["apps"]["antigravity"]
        self.assertEqual(agy2["releaseNotes"], "手工摘要")
        self.assertEqual(agy2["highlights"], ["手工亮点"])
        self.assertEqual(agy2["compatibilityNote"], "手工兼容说明")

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
        self.assertIn("双机", with_canary["canaryApps"]["claude"]["compatibilityNote"])

        stable_mf = self.mod.render_manifest_from_pinned(with_canary)
        canary_mf = self.mod.render_canary_manifest_from_pinned(with_canary)
        self.assertEqual(stable_mf["apps"]["claude"]["version"], orig_stable_ver)
        self.assertEqual(canary_mf["channel"], "canary")
        self.assertEqual(canary_mf["apps"]["claude"]["version"], "18.19841.1")

        # Promote to stable: updates stable apps and automatically clears canaryApps[claude]
        promoted_stable = self.mod.promote_candidate(with_canary, "claude", cand, dual_gate, channel="stable")
        self.assertEqual(promoted_stable["apps"]["claude"]["version"], "18.19841.1")
        self.assertNotIn("canaryApps", promoted_stable)

        # Failing dual gate must refuse both canary and stable promotion
        failed_gate = {**dual_gate, "overall": "fail"}
        with self.assertRaises(ValueError):
            self.mod.promote_candidate(pinned, "claude", cand, failed_gate, channel="canary")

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
        self.assertIn("冒烟", note_pass)

        smoke_skipped = {**base_gate, "gates": {**base_gate["gates"], "runtimeSmoke": {"status": "skipped"}}}
        notes_skipped = synth(smoke_skipped)
        self.assertNotIn("冒烟验收", notes_skipped["compatibilityNote"])
        self.assertIn("待补验", notes_skipped["compatibilityNote"])

        # runtimeSmoke absent entirely (legacy single-platform gate reports) must not claim smoke verification
        notes_missing = synth(base_gate)
        self.assertNotIn("冒烟验收", notes_missing["compatibilityNote"])

        # Fallback release notes must not invent feature claims when upstream ships no changelog
        self.assertIn("未随版本发布更新说明", notes_skipped["releaseNotes"])
        self.assertNotIn("稳定性修复", notes_skipped["releaseNotes"])


if __name__ == "__main__":
    unittest.main()
