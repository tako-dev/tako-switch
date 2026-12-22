"""Unit & black-box tests for tako-mac-lab (Python 3.9+, zero external deps)."""

from __future__ import annotations

import json
import os
from pathlib import Path
import plistlib
import stat
import struct
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock
import urllib.error
import urllib.request
import zipfile

MAC_LAB_ROOT = Path(__file__).resolve().parents[1]
if str(MAC_LAB_ROOT) not in sys.path:
    sys.path.insert(0, str(MAC_LAB_ROOT))

from mac_lab.config import LabConfig  # noqa: E402
from mac_lab.gates import (  # noqa: E402
    ELECTRON_FUSE_SENTINEL,
    ELECTRON_INTEGRITY_SLOT,
    verify_macos_artifact,
)
from mac_lab.hq_reporter import HqReporter, scrub_text  # noqa: E402
from mac_lab.i18n_audit import (  # noqa: E402
    compute_claude_i18n_diff,
    run_real_ui_patch_sandbox,
)
from mac_lab.runner import LabRunner  # noqa: E402
from mac_lab.server import MacLabServer, is_private_or_mesh_addr  # noqa: E402
from mac_lab.smoke import collect_macos_crash_reports  # noqa: E402
from mac_lab.storage import LabStore  # noqa: E402


def build_fake_asar(files: dict[str, bytes]) -> bytes:
    tree: dict[str, dict] = {"files": {}}
    body = bytearray()
    for rel, raw in sorted(files.items()):
        parts = rel.split("/")
        cur = tree["files"]
        for p in parts[:-1]:
            cur = cur.setdefault(p, {"files": {}})["files"]
        cur[parts[-1]] = {"size": len(raw), "offset": str(len(body))}
        body.extend(raw)
    hdr_json = json.dumps(tree, separators=(",", ":")).encode("utf-8")
    pad = (4 - (len(hdr_json) % 4)) % 4
    hdr_padded = hdr_json + (b"\x00" * pad)
    inner_pickle = struct.pack("<II", 4 + len(hdr_padded), len(hdr_json)) + hdr_padded
    outer_pickle = struct.pack("<II", 4, len(inner_pickle)) + inner_pickle
    return outer_pickle + bytes(body)


def build_fake_claude_macos_zip(zip_path: Path, version: str = "18.19841.1") -> None:
    app_asar = build_fake_asar(
        {
            "resources/i18n/en-US.json": json.dumps(
                {
                    "k1": "Settings",
                    "k2": "Help",
                    "k_untranslated": "Brand New Experimental Agent Toggle",
                }
            ).encode("utf-8"),
            "resources/i18n/zh-Hans.json": json.dumps({"k1": "设置", "k2": "帮助"}).encode("utf-8"),
            ".vite/build/index.js": (
                b'const locales=["en-US","ja-JP","id-ID"];const re=/[a-z]{2}-[A-Z]{2}/;'
                b'const cfg={inferenceGatewayBaseUrl:1,managedMcpServers:1,inferenceModels:1,'
                b'disableAutoUpdates:1,disableNonessentialTelemetry:1};'
                b'const ccd={baseUrl:"https://downloads.claude.ai/claude-code-releases",version:"2.1.334"};'
            ),
        }
    )
    ion_asar = build_fake_asar({"chunk.js": b'const wl=["en-US","ja-JP","fr-FR"];'})
    plist_bytes = plistlib.dumps(
        {
            "CFBundleIdentifier": "com.anthropic.claudefordesktop",
            "CFBundleShortVersionString": version,
            "CFBundleVersion": version,
            "CFBundleExecutable": "Claude",
            "LSMinimumSystemVersion": "12.0",
        }
    )
    with zipfile.ZipFile(zip_path, "w") as zf:
        zf.writestr("Claude.app/Contents/Info.plist", plist_bytes)
        zf.writestr("Claude.app/Contents/MacOS/Claude", b"#!/bin/sh\nsleep 20\n")
        zf.writestr("Claude.app/Contents/Resources/app.asar", app_asar)
        zf.writestr("Claude.app/Contents/Resources/ion-dist.asar", ion_asar)


def build_fake_antigravity_macos_app(root: Path, version: str = "2.37.0") -> Path:
    bundle = root / "Antigravity.app"
    (bundle / "Contents" / "MacOS").mkdir(parents=True)
    (bundle / "Contents" / "Resources").mkdir(parents=True)
    plist_bytes = plistlib.dumps(
        {
            "CFBundleIdentifier": "com.google.antigravity",
            "CFBundleShortVersionString": version,
            "CFBundleVersion": version,
            "CFBundleExecutable": "Antigravity",
        }
    )
    (bundle / "Contents" / "Info.plist").write_bytes(plist_bytes)
    (bundle / "Contents" / "MacOS" / "Antigravity").write_bytes(
        b"\xcf\xfa\xed\xfe" + ELECTRON_FUSE_SENTINEL + ELECTRON_INTEGRITY_SLOT
    )
    asar_bytes = build_fake_asar(
        {
            "package.json": json.dumps({"version": version}).encode("utf-8"),
            "dist/menu.js": b"console.log('menu');",
            "dist/tray.js": b"console.log('tray');",
            "dist/updater.js": b"console.log('updater');",
            "dist/preload.js": b"console.log('preload');",
        }
    )
    (bundle / "Contents" / "Resources" / "app.asar").write_bytes(asar_bytes)
    return bundle


def make_fake_patcher_script(path: Path, *, should_fail: bool = False) -> Path:
    if should_fail:
        script = (
            "#!/bin/sh\n"
            "echo '{\"ok\":false,\"error\":\"simulated patch failure\"}'\n"
            "exit 1\n"
        )
    else:
        script = (
            "#!/bin/sh\n"
            "echo '{\"status\":\"patched\",\"patchVersion\":\"test-v1\",\"note\":\"ok\"}'\n"
            "exit 0\n"
        )
    path.write_text(script, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return path


class TestMacLabCore(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = Path(self._tmp.name)
        self.repo_root = MAC_LAB_ROOT.parent.parent
        self.patcher_ok = make_fake_patcher_script(self.tmp / "fake-tako-switch-ok.sh", should_fail=False)
        self.cfg = LabConfig.from_env(
            repo_root_override=self.repo_root,
            data_dir_override=self.tmp / "data",
            patcher_bin_override=str(self.patcher_ok),
        )
        self.cfg = LabConfig(
            **{
                **self.cfg.__dict__,
                "schedule_enabled": False,
                "hq_url": "http://127.0.0.1:1",
                "telemetry_url": "",
                "hq_cooldown_sec": 3600,
            }
        )
        self.cfg.ensure_dirs()
        self.store = LabStore(self.cfg.db_path)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_secret_scrubber_and_mesh_guard(self) -> None:
        cleaned = scrub_text("Authorization: Bearer secret1234567890 sk-abcdefghijklmno")
        self.assertNotIn("secret1234567890", cleaned)
        self.assertNotIn("sk-abcdefghijklmno", cleaned)
        self.assertTrue(is_private_or_mesh_addr("127.0.0.1"))
        self.assertTrue(is_private_or_mesh_addr("172.17.66.26"))
        self.assertFalse(is_private_or_mesh_addr("1.1.1.1"))

    def test_claude_missing_i18n_diff_and_gate_with_real_patcher(self) -> None:
        zpath = self.tmp / "Claude-18.19841.1.zip"
        build_fake_claude_macos_zip(zpath)
        art_dir = self.tmp / "run_art"
        art_dir.mkdir()

        # Mock codesign so synthetic script bundle does not need real Apple signature
        fake_cs = mock.Mock(returncode=0, stdout="", stderr="valid on disk")
        real_run = __import__("subprocess").run

        def _side_effect(cmd, *args, **kwargs):
            if cmd and str(cmd[0]) == "codesign":
                return fake_cs
            return real_run(cmd, *args, **kwargs)

        with mock.patch("mac_lab.i18n_audit.subprocess.run", side_effect=_side_effect):
            res = verify_macos_artifact(
                self.cfg,
                app_id="claude",
                artifact_path=zpath,
                check_remote_mirrors=False,
                artifacts_out_dir=art_dir,
            )

        self.assertEqual(res["appId"], "claude")
        self.assertEqual(res["gates"]["localization"]["status"], "pass")
        self.assertEqual(res["gates"]["injection"]["status"], "pass")
        self.assertEqual(res["i18nDiff"]["totalKeys"], 3)
        self.assertEqual(res["i18nDiff"]["coveredKeys"], 2)
        self.assertEqual(res["i18nDiff"]["missingCount"], 1)
        self.assertEqual(res["i18nDiff"]["missingSample"][0]["key"], "k_untranslated")
        self.assertTrue(res["realPatch"]["executed"])
        self.assertTrue(res["realPatch"]["ok"])
        self.assertTrue((art_dir / "missing_i18n.json").is_file())
        exported = json.loads((art_dir / "missing_i18n.json").read_text(encoding="utf-8"))
        self.assertEqual(exported["missingCount"], 1)

    def test_real_patch_failure_fails_localization_gate(self) -> None:
        fail_patcher = make_fake_patcher_script(self.tmp / "fake-fail.sh", should_fail=True)
        cfg_fail = LabConfig(**{**self.cfg.__dict__, "patcher_bin": str(fail_patcher)})
        agy_app = build_fake_antigravity_macos_app(self.tmp)
        res = verify_macos_artifact(
            cfg_fail,
            app_id="antigravity",
            artifact_path=agy_app,
            check_remote_mirrors=False,
        )
        self.assertEqual(res["gates"]["localization"]["status"], "fail")
        self.assertEqual(res["overall"], "fail")
        self.assertIn("simulated patch failure", res["realPatch"]["error"])

    def test_compute_claude_i18n_diff_tracks_newly_added_missing(self) -> None:
        asar_p = self.tmp / "app.asar"
        asar_p.write_bytes(
            build_fake_asar(
                {
                    "resources/i18n/en-US.json": json.dumps(
                        {"a": "Settings", "b": "Old Missing", "c": "Brand New String"}
                    ).encode("utf-8"),
                }
            )
        )
        dict_p = self.tmp / "dict.json"
        dict_p.write_text(json.dumps({"Settings": "设置"}), encoding="utf-8")
        diff = compute_claude_i18n_diff(asar_p, dict_p, previous_missing_keys={"b"})
        self.assertEqual(diff["missingCount"], 2)
        self.assertEqual(diff["newlyAddedMissingCount"], 1)
        self.assertEqual(diff["newlyAddedSample"][0]["key"], "c")

    def test_crash_report_scanner_picks_recent_matching_ips(self) -> None:
        fake_home = self.tmp / "fake_home"
        diag = fake_home / "Library" / "Logs" / "DiagnosticReports"
        diag.mkdir(parents=True)
        now = time.time()
        ips = diag / "Claude-2026-12-02-120000.ips"
        ips.write_text("{\"exception\":\"EXC_BAD_ACCESS\",\"token\":\"sk-1234567890abcdef\"}", encoding="utf-8")
        os.utime(ips, (now, now))
        with mock.patch("mac_lab.smoke.Path.home", return_value=fake_home):
            hits = collect_macos_crash_reports(now - 5.0, ["claude"])
        self.assertEqual(len(hits), 1)
        self.assertNotIn("sk-1234567890abcdef", hits[0]["excerpt"])

    def test_http_server_manifest_health_and_artifact_endpoint(self) -> None:
        os.environ["MAC_LAB_QUIET_LOG"] = "1"
        reporter = HqReporter(self.cfg, self.store, post_fn=lambda _u, _p, _t: (200, '{"ok":true}'))
        runner = LabRunner(self.cfg, self.store, reporter)
        srv = MacLabServer(self.cfg, self.store, reporter, runner)
        httpd = srv.create_http_server()
        port = httpd.server_address[1]
        t = threading.Thread(target=httpd.serve_forever, daemon=True)
        t.start()
        try:
            # Health check
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/healthz", timeout=5) as r:
                health = json.loads(r.read().decode("utf-8"))
            self.assertTrue(health["ok"])
            self.assertEqual(health["service"], "tako-mac-lab")
            self.assertTrue(health["patcher_ready"])

            # Plugin manifest
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/api/plugin/manifest", timeout=5) as r:
                mf = json.loads(r.read().decode("utf-8"))
            self.assertEqual(mf["id"], "mac-lab")
            self.assertIn("real-localization-patch", mf["capabilities"])

            # Reject X-Forwarded-For proxy headers
            req = urllib.request.Request(
                f"http://127.0.0.1:{port}/api/overview",
                headers={"X-Forwarded-For": "8.8.8.8"},
            )
            with self.assertRaises(urllib.error.HTTPError) as ctx:
                urllib.request.urlopen(req, timeout=5)
            self.assertEqual(ctx.exception.code, 403)

            # Artifact serving
            art_dir = self.cfg.run_artifacts_dir("mrun_demo1")
            (art_dir / "missing_i18n.json").write_text('{"missingCount":2}', encoding="utf-8")
            with urllib.request.urlopen(
                f"http://127.0.0.1:{port}/api/runs/mrun_demo1/artifacts/missing_i18n.json", timeout=5
            ) as r:
                art_data = json.loads(r.read().decode("utf-8"))
            self.assertEqual(art_data["missingCount"], 2)
        finally:
            httpd.shutdown()
            httpd.server_close()

    def test_patcher_sandbox_helper_handles_non_patchable_app(self) -> None:
        res = run_real_ui_patch_sandbox(
            "",
            app_id="codex",
            target_app_dir=self.tmp,
            sandbox_home=self.tmp / "sb",
        )
        self.assertTrue(res["ok"])
        self.assertEqual(res["engine"], "not_applicable")

    def test_claude_18x_manifest_extraction_and_legacy_baseline_compat(self) -> None:
        from mac_lab.gates import _compare_macos_baseline, extract_claude_code_manifest_from_bytes

        # Claude 18.x puts "version" ~2KB before "baseUrl":"https://downloads.claude.ai/claude-code-releases"
        padding = "x" * 2200
        js = (
            "function Qr(){return JSON.parse('{\"version\":\"2.1.334\",\"manifest\":{\"padding\":\""
            + padding
            + "\"},\"baseUrl\":\"https://downloads.claude.ai/claude-code-releases\"}')}"
            "function eve(){return JSON.parse('{\"version\":\"edb2ad3a\"}')}"
        ).encode("utf-8")
        parsed = extract_claude_code_manifest_from_bytes(js)
        self.assertIsNotNone(parsed)
        self.assertEqual(parsed["version"], "2.1.334")

        # Legacy macOS baseline uses usageDescriptions (list) and omits entitlements
        bdir = self.tmp / "legacy_baselines"
        bdir.mkdir(parents=True, exist_ok=True)
        (bdir / "claude.macos.json").write_text(
            json.dumps(
                {
                    "appId": "claude",
                    "profile": {
                        "bundleId": "com.anthropic.claudefordesktop",
                        "usageDescriptions": ["NSCameraUsageDescription"],
                        "executables": ["Claude"],
                    },
                    "extraAudit": {},
                }
            ),
            encoding="utf-8",
        )
        status, findings = _compare_macos_baseline(
            "claude",
            {
                "bundleId": "com.anthropic.claudefordesktop",
                "privacyUsageKeys": ["NSCameraUsageDescription"],
                "entitlements": ["com.apple.security.cs.allow-jit"],
                "executables": ["Claude"],
            },
            {},
            bdir,
        )
        self.assertEqual(status, "pass")
        self.assertIn("无异常新增项", findings[0])

    def test_workbuddy_bundle_id_matches_adapter(self) -> None:
        from mac_lab.gates import EXPECTED_BUNDLE_IDS

        self.assertEqual(EXPECTED_BUNDLE_IDS["workbuddy"], "com.tencent.workbuddy.mac")


if __name__ == "__main__":
    unittest.main()
