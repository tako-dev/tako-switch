"""Unit & black-box tests for tako-win-lab (cross-platform, zero external deps)."""

from __future__ import annotations

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import stat
import struct
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock
import urllib.error
import urllib.request
import zipfile
import shutil

WIN_LAB_ROOT = Path(__file__).resolve().parents[1]
if str(WIN_LAB_ROOT) not in sys.path:
    sys.path.insert(0, str(WIN_LAB_ROOT))

from win_lab.config import LabConfig  # noqa: E402
from win_lab import gates  # noqa: E402
from win_lab.gates import (  # noqa: E402
    ELECTRON_FUSE_SENTINEL,
    ELECTRON_INTEGRITY_SLOT,
    _extract_windows_installer_sandbox,
    _extract_zip_longpath,
    _recursive_7z_extract,
    _rglob_any,
    _zip_entry_target,
    detect_installer_type,
    verify_windows_artifact,
)
from win_lab.hq_reporter import HqReporter, scrub_text  # noqa: E402
from win_lab.runner import LabRunner  # noqa: E402
from win_lab.server import WinLabServer, is_private_or_mesh_addr  # noqa: E402
from win_lab.storage import LabStore  # noqa: E402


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


def build_fake_codex_msix(path: Path, version: str = "26.1120.6357.0") -> None:
    manifest = f"""<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
         xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10">
  <Identity Name="OpenAI.Codex" Publisher="CN=OpenAI" Version="{version}" ProcessorArchitecture="x64" />
  <Applications>
    <Application Id="App" Executable="app\\ChatGPT.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="Codex" />
      <Extensions>
        <uap:Extension Category="windows.protocol">
          <uap:Protocol Name="codex" />
        </uap:Extension>
      </Extensions>
    </Application>
    <Application Id="Helper" Executable="app\\Helper.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="Helper" AppListEntry="none" />
    </Application>
  </Applications>
  <Capabilities>
    <Capability Name="internetClient" />
  </Capabilities>
</Package>
"""
    asar_bytes = build_fake_asar(
        {
            "main.js": b"localeOverride model_catalog_url default_tools_approval_mode approval_mode",
        }
    )
    with zipfile.ZipFile(path, "w") as zf:
        zf.writestr("AppxManifest.xml", manifest)
        zf.writestr("app/resources/app.asar", asar_bytes)
        zf.writestr("app/locales/zh-CN.pak", b"zh-CN")
        zf.writestr("app/resources/owl-app.ini", "[Owl]\nUserDataDirectoryName=Codex\n")
        zf.writestr("app/resources/codex-cli/codex-package.json", json.dumps({"version": "0.172.0"}))
        zf.writestr("app/ChatGPT.exe", b"MZ" + ELECTRON_FUSE_SENTINEL + ELECTRON_INTEGRITY_SLOT)


def build_fake_claude_squirrel_exe(path: Path) -> None:
    app_asar = build_fake_asar(
        {
            "resources/i18n/en-US.json": json.dumps({"k1": "Settings", "k2": "Help"}).encode("utf-8"),
            "resources/i18n/zh-Hans.json": json.dumps({"k1": "设置", "k2": "帮助"}).encode("utf-8"),
            ".vite/build/index.js": (
                b'const locales=["en-US","ja-JP","id-ID"];const re=/[a-z]{2}-[A-Z]{2}/;'
                b'const cfg={inferenceGatewayBaseUrl:1,managedMcpServers:1,inferenceModels:1,'
                b'disableAutoUpdates:1,disableNonessentialTelemetry:1};'
                b'const ccd={baseUrl:"https://downloads.claude.ai/claude-code-releases",version:"2.1.331"};'
            ),
        }
    )
    ion_asar = build_fake_asar({"chunk.js": b'const wl=["en-US","ja-JP","fr-FR"];'})

    nupkg_path = path.parent / "AnthropicClaude-7.37095.0-full.nupkg"
    with zipfile.ZipFile(nupkg_path, "w") as nf:
        nf.writestr("lib/net45/resources/app.asar", app_asar)
        nf.writestr("lib/net45/resources/ion-dist.asar", ion_asar)
        nf.writestr("lib/net45/Claude.exe", b"MZ" + ELECTRON_FUSE_SENTINEL + ELECTRON_INTEGRITY_SLOT)

    # Simulate Squirrel Setup.exe: PE stub prefix + embedded zip archive containing .nupkg
    outer_zip = path.parent / "outer.zip"
    with zipfile.ZipFile(outer_zip, "w") as oz:
        oz.write(nupkg_path, arcname=nupkg_path.name)
    path.write_bytes(b"MZ_FAKE_PE_STUB_HEADER____" + outer_zip.read_bytes())


class TestWinLabCore(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = Path(self._tmp.name)
        self.repo_root = WIN_LAB_ROOT.parent.parent
        self.cfg = LabConfig.from_env(repo_root_override=self.repo_root, data_dir_override=self.tmp / "data")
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
        raw = "Authorization: Bearer supersecretvalue12345678 sk-abcdef1234567890 ghp_1234567890abcdef1234"
        cleaned = scrub_text(raw)
        self.assertNotIn("supersecretvalue12345678", cleaned)
        self.assertNotIn("sk-abcdef1234567890", cleaned)
        self.assertNotIn("ghp_1234567890abcdef1234", cleaned)

        self.assertTrue(is_private_or_mesh_addr("127.0.0.1"))
        self.assertTrue(is_private_or_mesh_addr("172.17.66.26"))
        self.assertTrue(is_private_or_mesh_addr("100.64.1.2"))
        self.assertFalse(is_private_or_mesh_addr("8.8.8.8"))

    def test_bsdtar_extraction_is_attempted_before_sandbox_install(self) -> None:
        # Fabricate a "tar" binary that drops resources/app.asar into the -C target dir;
        # verifies the bsdtar stage is wired before any installer execution.
        installer = self.tmp / "Antigravity-x64.exe"
        installer.write_bytes(b"MZ" + b"\x00" * 90000 + b"\xef\xbe\xad\xdeNullsoftInst" + b"\x00" * 4096)

        fake_tar = self.tmp / "faketar.sh"
        fake_tar.write_text(
            "#!/bin/sh\n"
            "out=\"\"\n"
            "prev=\"\"\n"
            "for a in \"$@\"; do\n"
            "  if [ \"$prev\" = \"-C\" ]; then out=\"$a\"; fi\n"
            "  prev=\"$a\"\n"
            "done\n"
            "mkdir -p \"$out/resources\"\n"
            "printf fake > \"$out/resources/app.asar\"\n"
            "exit 0\n",
            encoding="utf-8",
        )
        fake_tar.chmod(fake_tar.stat().st_mode | stat.S_IXUSR)

        def fake_which(name):
            return str(fake_tar) if name == "tar" else None

        with mock.patch.object(gates.shutil, "which", side_effect=fake_which):
            work = self.tmp / "work_tar"
            work.mkdir()
            unpack_dir, method = _extract_windows_installer_sandbox("antigravity", installer, work)
            self.assertEqual(method, "bsdtar")
            self.assertTrue(any(unpack_dir.rglob("app.asar")))

    def test_detect_installer_type_sniffs_pe_stub(self) -> None:
        nsis_exe = self.tmp / "nsis.exe"
        nsis_exe.write_bytes(b"MZ" + b"\x00" * 90000 + b"\xef\xbe\xad\xdeNullsoftInst" + b"\x00" * 64)
        self.assertEqual(detect_installer_type(nsis_exe), "nsis")

        inno_exe = self.tmp / "inno.exe"
        inno_exe.write_bytes(b"MZ" + b"\x00" * 90000 + b"Inno Setup Setup Data (6.4.3)" + b"\x00" * 64)
        self.assertEqual(detect_installer_type(inno_exe), "inno")

        plain_exe = self.tmp / "plain.exe"
        plain_exe.write_bytes(b"MZ" + b"\x00" * 4096)
        self.assertEqual(detect_installer_type(plain_exe), "unknown")

    def test_long_path_zip_extract_and_rglob_find_deep_asar(self) -> None:
        tail = "resources/app.asar"
        dest = self.tmp / "out"
        dest.mkdir()
        # Keep the assertion independent of how deep the temp directory is.
        pad = max(1, 280 - len(str(dest)) - len(tail) - 2)
        deep = ("p" * pad) + "/" + tail
        archive = self.tmp / "deep.zip"
        with zipfile.ZipFile(archive, "w") as zf:
            zf.writestr(deep, b"asar-bytes")
            zf.writestr("../escape.txt", b"nope")
            zf.writestr("/tmp/abs.txt", b"nope")
        target = _zip_entry_target(dest, deep)
        self.assertIsNotNone(target)
        self.assertGreater(len(str(target)), 260)
        self.assertTrue(str(target).endswith(deep.replace("/", os.sep)))
        self.assertIsNone(_zip_entry_target(dest, "../escape.txt"))
        self.assertIsNone(_zip_entry_target(dest, "/tmp/abs.txt"))
        self.assertIsNone(_zip_entry_target(dest, "C:/Windows/abs.txt"))

        with zipfile.ZipFile(archive) as zf:
            _extract_zip_longpath(zf, dest)
        created = list(dest.rglob("app.asar"))
        self.assertEqual([p.name for p in created], ["app.asar"])
        self.assertFalse((self.tmp / "escape.txt").exists())

        def fake_walk(start: str):
            yield str(created[0].parent), [], [created[0].name]

        with mock.patch.object(gates, "_is_windows", return_value=True), mock.patch.object(
            gates.os, "walk", side_effect=fake_walk
        ):
            found = _rglob_any(dest, "app.asar")
        self.assertEqual([p.name for p in found], ["app.asar"])
        self.assertFalse(str(found[0]).startswith("\\\\?\\"))

    def test_zip_entry_target_rejects_colon_nul_and_dotdot_segments(self) -> None:
        dest = self.tmp / "dest_colon"
        dest.mkdir()
        # Legit relative entries still pass and stay inside dest.
        ok = _zip_entry_target(dest, "a/b/c.txt")
        self.assertIsNotNone(ok)
        base_abs = os.path.abspath(dest)
        self.assertTrue(str(ok).startswith(base_abs))

        # Drive-relative / drive-absolute prefixes behind leading dots or dirs:
        # os.path.join on Windows resets the path on `C:` segments, so these
        # used to slip past the leading-only regex check.
        for evil in (
            "./C:../evil.txt",
            "a/C:../evil.txt",
            "./D:/evil.txt",
            "a/D:../evil.txt",
            "C:drive-relative.txt",
            "C:/abs.txt",
        ):
            self.assertIsNone(_zip_entry_target(dest, evil), evil)

        # Colon inside any segment (NTFS ADS included) and NUL bytes.
        for evil in (
            "stream.txt:hidden",
            "dir/file\x00.txt",
            "dir\x00/file.txt",
            "\x00evil.txt",
        ):
            self.assertIsNone(_zip_entry_target(dest, evil), evil)

        # `..` escapes and absolute entries are still rejected; no filesystem
        # escapes may appear next to dest.
        self.assertIsNone(_zip_entry_target(dest, "a/../../evil.txt"))
        self.assertIsNone(_zip_entry_target(dest, "/etc/passwd"))
        self.assertFalse((self.tmp / "evil.txt").exists())

    def test_windows_mocked_zip_extract_and_rglob_long_prefix(self) -> None:
        # Forces the Windows-only branches (long-path extraction loop in
        # _extract_zip_longpath and the \\?\ stripping in _rglob_any) to run on
        # any host by mocking _is_windows()=True and pass-through _win_long_path.
        tail = "resources/app.asar"
        dest = self.tmp / "win_out"
        dest.mkdir()
        pad = max(1, 280 - len(str(dest)) - len(tail) - 2)
        deep = ("p" * pad) + "/" + tail
        archive = self.tmp / "win_deep.zip"
        with zipfile.ZipFile(archive, "w") as zf:
            zf.writestr(deep, b"win-asar-bytes")
            zf.writestr("./C:../escape.txt", b"evil")
            zf.writestr("a/D:/escape.txt", b"evil")
            zf.writestr("stream.txt:hidden", b"evil")
            zf.writestr("dir/file\x00.txt", b"evil")
            zf.writestr("../escape.txt", b"evil")

        long_calls: list[str] = []

        def passthrough_long_path(p: str) -> str:
            long_calls.append(p)
            return p

        with zipfile.ZipFile(archive) as zf, mock.patch.object(
            gates, "_is_windows", return_value=True
        ), mock.patch.object(gates, "_win_long_path", side_effect=passthrough_long_path):
            # gates.py:694-701 must really execute per-entry extraction now.
            _extract_zip_longpath(zf, dest)

        # Only the deep entry plus the NUL-truncated entry are routed through
        # _win_long_path — every colon/drive/dotdot entry must be filtered.
        # (zipfile itself truncates the NUL filename to `dir/file` on the way
        # in, so that one survives as a benign relative path; direct NUL
        # rejection of untruncated names is covered in the unit test above.)
        deep_target = os.path.abspath(dest) + os.sep + deep.replace("/", os.sep)
        self.assertIn(deep_target, long_calls)
        self.assertTrue(any(len(c) > 260 for c in long_calls))
        self.assertEqual(len(long_calls), 2, f"malicious entries must be filtered: {long_calls}")
        self.assertTrue(all(c.startswith(os.path.abspath(dest) + os.sep) for c in long_calls))

        # Only the deep entry exists; nothing leaked outside dest.
        created = list(dest.rglob("app.asar"))
        self.assertEqual(len(created), 1)
        self.assertEqual(created[0].read_bytes(), b"win-asar-bytes")
        self.assertFalse((self.tmp / "escape.txt").exists())
        self.assertFalse((dest / "escape.txt").exists())
        self.assertFalse((dest / "stream.txt").exists())

        # _rglob_any on Windows walks the \\?\ prefixed start and strips the
        # prefix from both regular and UNC \\?\UNC\ forms.
        entries = ["app.asar"]
        walk_calls: list[str] = []

        def fake_walk(start: str):
            walk_calls.append(start)
            assert start.startswith("\\\\?\\"), f"walk start missing extended prefix: {start!r}"
            yield "\\\\?\\C:\\deep\\x", [], entries
            yield "\\\\?\\UNC\\server\\share\\deep", [], entries

        with mock.patch.object(gates, "_is_windows", return_value=True), mock.patch.object(
            gates.os, "walk", side_effect=fake_walk
        ):
            found = _rglob_any(dest, "app.asar")

        self.assertTrue(walk_calls and walk_calls[0].startswith("\\\\?\\"))
        self.assertEqual(len(found), 2)
        strs = [str(p) for p in found]
        self.assertTrue(any("C:\\deep\\x" in s for s in strs), strs)
        self.assertTrue(any("server" in s and "share" in s for s in strs), strs)
        self.assertFalse(any(s.startswith("\\\\?\\") for s in strs))

    def test_recursive_7z_extract_unwraps_nested_archives(self) -> None:
        # Fake 7z binary: a shell script that copies the archive into a zip-extracted form.
        # We simulate electron-builder NSIS layout: outer dir contains app-64.7z which itself is
        # a zip in disguise; the fake extractor "extracts" it as a real zip.
        inner_zip = self.tmp / "inner_payload.zip"
        with zipfile.ZipFile(inner_zip, "w") as zf:
            zf.writestr("resources/app.asar", b"fake-asar")

        outer = self.tmp / "7z_unpacked"
        plugins = outer / "$PLUGINSDIR"
        plugins.mkdir(parents=True)
        (plugins / "app-64.7z").write_bytes(inner_zip.read_bytes())

        fake_7z = self.tmp / "fake7z.sh"
        fake_7z.write_text(
            "#!/bin/sh\n"
            "# fake7z x -y -o<out> <arc> -> python unzip arc into out\n"
            "out=\"\"\n"
            "arc=\"\"\n"
            "for a in \"$@\"; do\n"
            "  case \"$a\" in\n"
            "    -o*) out=\"${a#-o}\" ;;\n"
            "    x|-y) ;;\n"
            "    *) arc=\"$a\" ;;\n"
            "  esac\n"
            "done\n"
            "exec python3 -c \"import sys,zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])\" \"$arc\" \"$out\"\n",
            encoding="utf-8",
        )
        fake_7z.chmod(fake_7z.stat().st_mode | stat.S_IXUSR)

        logs: list[str] = []
        _recursive_7z_extract(str(fake_7z), outer, log=logs.append)
        extracted = outer / "$PLUGINSDIR" / "app-64_7z" / "resources" / "app.asar"
        self.assertTrue(extracted.is_file(), f"missing {extracted}; logs={logs}")

    def test_nsis_sandbox_install_routes_by_sniffed_type(self) -> None:
        # Fake NSIS installer: embedded zip scan must fail, 7z absent, so the flow falls
        # through to the sandbox install. Mock subprocess.run to emulate a silent NSIS install
        # that honors /D=<dir> by dropping resources/app.asar into the target dir.
        installer = self.tmp / "Antigravity-x64.exe"
        installer.write_bytes(b"MZ" + b"\x00" * 90000 + b"\xef\xbe\xad\xdeNullsoftInst" + b"\x00" * 4096)

        asar_bytes = build_fake_asar({"main.js": b"localization anchor"})

        def fake_run(cmd, capture_output=False, timeout=None, shell=False, **kwargs):
            cmd_str = cmd if isinstance(cmd, str) else " ".join(str(c) for c in cmd)
            if shell and "/S /D=" in cmd_str:
                target = cmd_str.split("/D=", 1)[1].strip()
                dest = Path(target) / "resources"
                dest.mkdir(parents=True, exist_ok=True)
                (dest / "app.asar").write_bytes(asar_bytes)
                return subprocess.CompletedProcess(cmd, 0)
            return subprocess.CompletedProcess(cmd, 1)

        with mock.patch.object(gates.platform, "system", return_value="Windows"), mock.patch.object(
            gates.shutil, "which", return_value=None
        ), mock.patch.object(gates.subprocess, "run", side_effect=fake_run):
            work = self.tmp / "work_nsis"
            work.mkdir()
            unpack_dir, method = _extract_windows_installer_sandbox("antigravity", installer, work)
            self.assertEqual(method, "nsis_sandbox")
            self.assertTrue(any(unpack_dir.rglob("app.asar")))

    def test_inno_sandbox_still_used_for_inno_installers(self) -> None:
        installer = self.tmp / "legacy-inno.exe"
        installer.write_bytes(b"MZ" + b"\x00" * 90000 + b"Inno Setup Setup Data (6.4.3)" + b"\x00" * 4096)

        def fake_run(cmd, capture_output=False, timeout=None, shell=False, **kwargs):
            if isinstance(cmd, list) and any(str(c).startswith("/DIR=") for c in cmd):
                target = [str(c) for c in cmd if str(c).startswith("/DIR=")][0].split("=", 1)[1]
                dest = Path(target) / "resources"
                dest.mkdir(parents=True, exist_ok=True)
                (dest / "app.asar").write_bytes(build_fake_asar({"main.js": b"x"}))
                return subprocess.CompletedProcess(cmd, 0)
            return subprocess.CompletedProcess(cmd, 1)

        with mock.patch.object(gates.platform, "system", return_value="Windows"), mock.patch.object(
            gates.shutil, "which", return_value=None
        ), mock.patch.object(gates.subprocess, "run", side_effect=fake_run):
            work = self.tmp / "work_inno"
            work.mkdir()
            unpack_dir, method = _extract_windows_installer_sandbox("antigravity", installer, work)
            self.assertEqual(method, "inno_sandbox")
            self.assertTrue(any(unpack_dir.rglob("app.asar")))

    def test_nsis_install_timeout_does_not_raise(self) -> None:
        installer = self.tmp / "hanging-nsis.exe"
        installer.write_bytes(b"MZ" + b"\x00" * 90000 + b"\xef\xbe\xad\xdeNullsoftInst" + b"\x00" * 4096)

        def fake_run(cmd, capture_output=False, timeout=None, shell=False, **kwargs):
            cmd_str = cmd if isinstance(cmd, str) else " ".join(str(c) for c in cmd)
            if shell and "/S /D=" in cmd_str:
                raise subprocess.TimeoutExpired(cmd_str, timeout or 0)
            return subprocess.CompletedProcess(cmd, 1)

        with mock.patch.object(gates.platform, "system", return_value="Windows"), mock.patch.object(
            gates.shutil, "which", return_value=None
        ), mock.patch.object(gates.subprocess, "run", side_effect=fake_run):
            work = self.tmp / "work_hang"
            work.mkdir()
            unpack_dir, method = _extract_windows_installer_sandbox("antigravity", installer, work)
            # Falls back gracefully instead of raising/crashing the gate run
            self.assertEqual(method, "raw_exe_only")

    def test_verify_codex_msix_3_gates_and_baseline(self) -> None:
        msix = self.tmp / "ChatGPT-x64.msix"
        build_fake_codex_msix(msix)

        # Use isolated baselines dir inside tmp so we never touch repo baselines in unit tests
        fake_repo = self.tmp / "repo"
        (fake_repo / "manifest" / "baselines").mkdir(parents=True)
        cfg_iso = LabConfig(**{**self.cfg.__dict__, "repo_root": fake_repo})

        res1 = verify_windows_artifact(
            cfg_iso, app_id="codex", artifact_path=msix, update_baseline=True, check_remote_mirrors=False
        )
        self.assertEqual(res1["overall"], "pass")
        self.assertEqual(res1["gates"]["localization"]["status"], "pass")
        self.assertEqual(res1["gates"]["injection"]["status"], "pass")
        self.assertEqual(res1["gates"]["anomalyAudit"]["status"], "pass")
        self.assertEqual(res1["profile"]["packageName"], "OpenAI.Codex")
        self.assertTrue((fake_repo / "manifest" / "baselines" / "codex.windows.json").is_file())

        # Re-run against captured baseline -> still pass
        res2 = verify_windows_artifact(
            cfg_iso, app_id="codex", artifact_path=msix, update_baseline=False, check_remote_mirrors=False
        )
        self.assertEqual(res2["overall"], "pass")

    def test_verify_claude_squirrel_embedded_exe(self) -> None:
        exe = self.tmp / "Claude-test.exe"
        build_fake_claude_squirrel_exe(exe)
        fake_repo = self.tmp / "repo_claude"
        (fake_repo / "manifest" / "baselines").mkdir(parents=True)
        cfg_iso = LabConfig(**{**self.cfg.__dict__, "repo_root": fake_repo})

        res = verify_windows_artifact(
            cfg_iso,
            app_id="claude",
            artifact_path=exe,
            update_baseline=True,
            apply_real_patch=False,
            check_remote_mirrors=False,
        )
        self.assertEqual(res["overall"], "pass")
        self.assertEqual(res["extraAudit"]["claudeCodeVersion"], "2.1.331")
        self.assertTrue(res["extraAudit"]["pe_Claude.exe"]["hasElectronFuse"])

    def test_verify_claude_warns_when_patcher_missing(self) -> None:
        exe = self.tmp / "Claude-warn.exe"
        build_fake_claude_squirrel_exe(exe)
        fake_repo = self.tmp / "repo_claude_warn"
        (fake_repo / "manifest" / "baselines").mkdir(parents=True)
        cfg_iso = LabConfig(**{**self.cfg.__dict__, "repo_root": fake_repo, "patcher_bin": ""})

        res = verify_windows_artifact(
            cfg_iso,
            app_id="claude",
            artifact_path=exe,
            update_baseline=True,
            apply_real_patch=True,
            check_remote_mirrors=False,
        )
        self.assertEqual(res["gates"]["localization"]["status"], "warn")
        self.assertEqual(res["overall"], "warn")
        self.assertTrue(
            any("WIN_LAB_PATCHER_BIN" in d for d in res["gates"]["localization"]["details"])
        )

    def test_download_artifact_prefers_egress_proxy_for_overseas(self) -> None:
        seen_proxies: list[str | None] = []
        dest = self.tmp / "cache" / "overseas.exe"

        def ok_dl(curl_bin: str | None, candidate: str, tmp: Path, proxy: str | None) -> None:
            seen_proxies.append(proxy)
            tmp.parent.mkdir(parents=True, exist_ok=True)
            tmp.write_bytes(b"ok-payload")

        with mock.patch.dict(os.environ, {"WIN_LAB_EGRESS_PROXY": "http://172.17.66.30:3128"}), mock.patch.object(
            gates, "_download_once", side_effect=ok_dl
        ):
            gates.download_artifact("https://downloads.claude.ai/releases/Claude.exe", dest, log=lambda _m: None)
        self.assertEqual(seen_proxies, ["http://172.17.66.30:3128"])

        seen_proxies.clear()
        cn_dest = self.tmp / "cache" / "cn.exe"
        with mock.patch.dict(os.environ, {"WIN_LAB_EGRESS_PROXY": "http://172.17.66.30:3128"}), mock.patch.object(
            gates, "_download_once", side_effect=ok_dl
        ):
            gates.download_artifact("https://acc.cos.accelerate.myqcloud.com/WorkBuddy.exe", cn_dest, log=lambda _m: None)
        self.assertEqual(seen_proxies, [None])

    def test_download_artifact_resumes_partial_and_keeps_it_on_stall(self) -> None:
        body = b"HEAD" + b"x" * 200_000 + b"-TAIL-ok"
        state = {"calls": 0, "ranges": []}

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self) -> None:  # noqa: N802
                state["calls"] += 1
                rng = self.headers.get("Range")
                state["ranges"].append(rng)
                start = 0
                if rng and rng.startswith("bytes="):
                    start = int(rng.split("=", 1)[1].split("-", 1)[0] or "0")
                chunk = body[start:]
                self.send_response(206 if start else 200)
                self.send_header("Content-Length", str(len(chunk)))
                if start:
                    self.send_header("Content-Range", f"bytes {start}-{len(body) - 1}/{len(body)}")
                self.end_headers()
                self.wfile.write(chunk)

            def log_message(self, *_args: object) -> None:
                return

        class ShortRead(Exception):
            pass

        real_copy = shutil.copyfileobj

        def copy_then_die(src, dst, length=0):  # noqa: ANN001
            if state["calls"] == 1:
                dst.write(src.read(80_000))
                raise ShortRead("connection dropped mid-body")
            real_copy(src, dst, length)

        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        dest = self.tmp / "cache" / "pkg.msix"
        try:
            with mock.patch.object(gates.shutil, "which", return_value=None), mock.patch.object(
                gates.shutil, "copyfileobj", side_effect=copy_then_die
            ), mock.patch.object(gates, "_DOWNLOAD_MIN_PROGRESS", 1024):
                res = gates.download_artifact(
                    f"http://127.0.0.1:{server.server_address[1]}/pkg.msix",
                    dest,
                    log=lambda _m: None,
                )
        finally:
            server.shutdown()

        self.assertEqual(dest.read_bytes(), body)
        self.assertFalse(dest.with_suffix(dest.suffix + ".part").exists())
        self.assertGreaterEqual(state["calls"], 2)
        self.assertTrue(any(r and r.startswith("bytes=") for r in state["ranges"]))
        self.assertEqual(res["size"], len(body))
        self.assertFalse(res["cached"])

        # A later run reuses the verified file instead of downloading again.
        calls_after = state["calls"]
        again = gates.download_artifact(
            "http://127.0.0.1:1/unused", dest, expected_sha256=res["sha256"], log=lambda _m: None
        )
        self.assertTrue(again["cached"])
        self.assertEqual(state["calls"], calls_after)

    def test_download_artifact_keeps_partial_when_transfer_fails(self) -> None:
        dest = self.tmp / "cache" / "pkg.msix"
        partial = b"y" * 80_000

        def boom(curl_bin: str | None, candidate: str, tmp: Path, proxy: str | None) -> None:
            tmp.parent.mkdir(parents=True, exist_ok=True)
            with tmp.open("ab") as out:
                out.write(partial)
            raise TimeoutError("stalled")

        with mock.patch.object(gates, "_download_once", side_effect=boom), mock.patch.object(
            gates, "_DOWNLOAD_ATTEMPTS", 2
        ), mock.patch.object(gates, "_DOWNLOAD_MIN_PROGRESS", 1024):
            with self.assertRaises(RuntimeError) as ctx:
                gates.download_artifact("https://example.invalid/pkg.msix", dest, log=lambda _m: None)
        self.assertIn("stalled", str(ctx.exception))

        kept = dest.with_suffix(dest.suffix + ".part")
        self.assertTrue(kept.is_file())
        # Both attempts appended; nothing was unlinked between them.
        self.assertEqual(kept.stat().st_size, len(partial) * 2)

    def test_download_once_curl_error_keeps_stderr_tail_with_status_code(self) -> None:
        warnings = "".join(
            f"Warning: Problem : HTTP error. Will retry in 3 seconds. {n} retries left.\n" for n in range(5, 0, -1)
        )
        stderr = warnings + "curl: (22) The requested URL returned error: 403\n"
        self.assertGreater(len(stderr.strip()), 300)
        fake = subprocess.CompletedProcess(args=[], returncode=22, stdout="", stderr=stderr)
        with mock.patch.object(gates.subprocess, "run", return_value=fake) as run_mock:
            with self.assertRaises(RuntimeError) as ctx:
                gates._download_once("curl", "https://example.invalid/pkg.msix", self.tmp / "pkg.part", None)
        cmd = run_mock.call_args.args[0]
        self.assertIn("--no-progress-meter", cmd)
        self.assertIn("curl: (22) The requested URL returned error: 403", str(ctx.exception))

    def test_hq_reporter_delivery_and_cooldown_dedupe(self) -> None:
        sent_calls: list[tuple[str, dict]] = []

        def fake_post(url: str, payload: dict, _timeout: float) -> tuple[int, str]:
            sent_calls.append((url, payload))
            return 201, json.dumps({"ok": True, "ticket_id": "abcd1234"})

        reporter = HqReporter(self.cfg, self.store, post_fn=fake_post)
        run = self.store.create_run(kind="smoke", app_id="codex", target_version="26.1120.6357.0")
        run = self.store.update_run(
            run["id"],
            status="fail",
            overall_gate="fail",
            summary="Codex 启动闪退 sk-secret1234567890",
            smoke_json={"launched": True, "survived_sec": 2.0, "crash_events": [{"id": 1000, "message": "0xc0000005"}]},
        )

        ev1 = reporter.report_completed_run(run)
        self.assertIsNotNone(ev1)
        self.assertEqual(ev1["status"], "sent")
        self.assertEqual(ev1["ticket_id"], "abcd1234")
        self.assertEqual(len(sent_calls), 1)
        self.assertTrue(sent_calls[0][1]["create_ticket"])
        self.assertNotIn("sk-secret1234567890", sent_calls[0][1]["body"])

        # Second identical failure within cooldown should be deduped
        ev2 = reporter.report_completed_run(run)
        self.assertEqual(ev2["status"], "deduped")
        self.assertEqual(len(sent_calls), 1)

    def test_http_server_plugin_manifest_mesh_guard_and_hq_endpoint(self) -> None:
        # Spin up a tiny mock HQ server on localhost
        received_hq: list[dict] = []

        class MockHQ(BaseHTTPRequestHandler):
            def log_message(self, *_args):
                pass

            def do_GET(self):  # noqa: N802
                self.send_response(200)
                self.end_headers()
                self.wfile.write(b'{"ok":true}')

            def do_POST(self):  # noqa: N802
                n = int(self.headers.get("Content-Length") or 0)
                received_hq.append(json.loads(self.rfile.read(n).decode("utf-8")))
                raw = json.dumps({"ok": True, "event_type": "test", "ticket_id": "t99887766"}).encode("utf-8")
                self.send_response(201)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

        hq_srv = ThreadingHTTPServer(("127.0.0.1", 0), MockHQ)
        hq_port = hq_srv.server_address[1]
        threading.Thread(target=hq_srv.serve_forever, daemon=True).start()

        cfg = LabConfig(
            **{
                **self.cfg.__dict__,
                "host": "127.0.0.1",
                "port": 0,
                "hq_url": f"http://127.0.0.1:{hq_port}",
            }
        )
        reporter = HqReporter(cfg, self.store)
        runner = LabRunner(cfg, self.store, reporter)
        runner.start()
        app = WinLabServer(cfg, self.store, reporter, runner)
        httpd = app.create_http_server()
        port = httpd.server_address[1]
        threading.Thread(target=httpd.serve_forever, daemon=True).start()
        try:
            # 1. /healthz
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/healthz", timeout=5) as r:
                h = json.loads(r.read().decode("utf-8"))
                self.assertTrue(h["ok"])
                self.assertEqual(h["service"], "tako-win-lab")

            # 2. /api/plugin/manifest
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/api/plugin/manifest", timeout=5) as r:
                m = json.loads(r.read().decode("utf-8"))
                self.assertEqual(m["id"], "win-lab")
                self.assertEqual(m["route"], "/win-lab")
                self.assertIn("badge", m)

            # 3. Mesh guard rejects X-Forwarded-For
            req_forb = urllib.request.Request(
                f"http://127.0.0.1:{port}/api/overview",
                headers={"X-Forwarded-For": "1.2.3.4"},
            )
            with self.assertRaises(urllib.error.HTTPError) as ctx:
                urllib.request.urlopen(req_forb, timeout=5)
            self.assertEqual(ctx.exception.code, 403)

            # 4. Manual HQ report ping
            req_hq = urllib.request.Request(
                f"http://127.0.0.1:{port}/api/hq/report",
                data=json.dumps({"title": "自检探活", "create_ticket": False}).encode("utf-8"),
                headers={"Content-Type": "application/json"},
                method="POST",
            )
            with urllib.request.urlopen(req_hq, timeout=5) as r:
                res = json.loads(r.read().decode("utf-8"))
                self.assertTrue(res["ok"])
                self.assertEqual(res["data"]["event"]["status"], "sent")
            self.assertEqual(len(received_hq), 1)
            self.assertEqual(received_hq[0]["create_ticket"], False)
        finally:
            runner.stop()
            httpd.shutdown()
            httpd.server_close()
            hq_srv.shutdown()
            hq_srv.server_close()

    def test_load_freshest_pinned_prefers_origin_main_over_stale_worktree(self) -> None:
        """Regression: .6 working tree can lag promote commits; upstream candidate
        detection must compare against origin/main pinned-versions.json."""
        if shutil.which("git") is None:
            self.skipTest("git not available")

        with tempfile.TemporaryDirectory() as td:
            base = Path(td)
            origin_dir = base / "origin.git"

            def run_git(*args: str, cwd: Path | None = None) -> None:
                subprocess.run(
                    ["git", *args],
                    cwd=cwd,
                    check=True,
                    capture_output=True,
                    timeout=30,
                )

            def write_pinned(target_repo: Path, version: str) -> None:
                mf_dir = target_repo / "manifest"
                mf_dir.mkdir(parents=True, exist_ok=True)
                payload = {
                    "schemaVersion": 1,
                    "apps": {
                        "antigravity": {
                            "version": version,
                            "status": "approved",
                            "platforms": {"windows-x64": {"version": version, "url": "https://example.com/a.exe"}},
                        }
                    },
                }
                (mf_dir / "pinned-versions.json").write_text(json.dumps(payload), encoding="utf-8")

            run_git("init", "--bare", str(origin_dir))
            seed = base / "seed"
            run_git("clone", str(origin_dir), str(seed))
            run_git("config", "user.email", "t@t", cwd=seed)
            run_git("config", "user.name", "t", cwd=seed)
            write_pinned(seed, "2.35.2")
            run_git("add", "-A", cwd=seed)
            run_git("commit", "-m", "pin 2.35.2", cwd=seed)
            run_git("push", "origin", "HEAD:main", cwd=seed)

            # Clone the consumer repo while pinned is still 2.35.2 (stale working tree).
            consumer = base / "consumer"
            run_git("clone", str(origin_dir), str(consumer))

            # Advance origin/main to 2.36.0 — consumer working tree intentionally left stale.
            write_pinned(seed, "2.36.0")
            run_git("add", "-A", cwd=seed)
            run_git("commit", "-m", "pin 2.36.0", cwd=seed)
            run_git("push", "origin", "HEAD:main", cwd=seed)

            cfg = LabConfig(
                **{
                    **self.cfg.__dict__,
                    "repo_root": consumer,
                }
            )
            pinned, source = gates.load_freshest_pinned_versions(cfg)
            self.assertEqual(source, "origin/main")
            self.assertEqual(pinned["apps"]["antigravity"]["version"], "2.36.0")

    def test_load_freshest_pinned_falls_back_to_worktree_without_git(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            (repo / "manifest").mkdir(parents=True)
            payload = {"schemaVersion": 1, "apps": {"claude": {"version": "9.9.9", "status": "approved"}}}
            (repo / "manifest" / "pinned-versions.json").write_text(json.dumps(payload), encoding="utf-8")
            cfg = LabConfig(**{**self.cfg.__dict__, "repo_root": repo})
            pinned, source = gates.load_freshest_pinned_versions(cfg)
            self.assertEqual(source, "working-tree")
            self.assertEqual(pinned["apps"]["claude"]["version"], "9.9.9")

    def test_permanent_candidate_dedupe_ignores_cooldown_window(self) -> None:
        # A sent record from far outside any cooldown window must still suppress
        # re-emission when permanent dedupe is requested.
        ev = self.store.record_hq_event(
            run_id="",
            event_type="winlab.upstream_candidate",
            channel="hq_v1_events",
            dedupe_key="winlab.upstream_candidate:antigravity:2.36.0",
            priority="P2",
            title="上游发现新版待验收：antigravity 2.35.2 -> 2.36.0",
            create_ticket=True,
            payload={},
            status="sent",
            http_status=201,
            ticket_id="abc12345",
        )
        # Backdate the record far beyond the 24h candidate cooldown.
        with self.store._lock, self.store._connect() as conn:
            conn.execute(
                "UPDATE hq_events SET created_at='2020-01-01T00:00:00Z' WHERE id=?",
                (ev["id"],),
            )
        # Positive cooldown: outside window -> no match (old behavior would re-ticket).
        self.assertIsNone(self.store.find_recent_sent_event("winlab.upstream_candidate:antigravity:2.36.0", 24 * 3600))
        # Permanent (-1): matches regardless of age.
        prev = self.store.find_recent_sent_event("winlab.upstream_candidate:antigravity:2.36.0", -1)
        self.assertIsNotNone(prev)
        self.assertEqual(prev["ticket_id"], "abc12345")

        sent_calls: list[tuple[str, dict]] = []

        def fake_post(url: str, payload: dict, _timeout: float) -> tuple[int, str]:
            sent_calls.append((url, payload))
            return 201, json.dumps({"ok": True, "ticket_id": "zzzz9999"})

        reporter = HqReporter(self.cfg, self.store, post_fn=fake_post)
        report_json = {
            "apps": {
                "antigravity": {
                    "hasUpstreamUpdate": True,
                    "pinnedVersion": "2.35.2",
                    "upstreamVersion": "2.36.0",
                    "changelog": {"riskHints": [], "entries": []},
                }
            }
        }
        recs = reporter.report_upstream_candidates(report_json)
        self.assertEqual(len(recs), 1)
        self.assertEqual(recs[0]["status"], "deduped")
        self.assertEqual(recs[0]["ticket_id"], "abc12345")
        self.assertEqual(len(sent_calls), 0)

    def test_windows_real_patch_helper_and_missing_i18n_artifact_export(self) -> None:
        # Non-patchable app short-circuits cleanly
        res_np = gates.run_windows_real_ui_patch_sandbox(
            "",
            app_id="codex",
            target_app_dir=self.tmp,
            sandbox_home=self.tmp / "home",
        )
        self.assertTrue(res_np["ok"])
        self.assertEqual(res_np["engine"], "not_applicable")

        # Fake patcher script returning structured JSON on stdout
        fake_patcher = self.tmp / "fake-patcher.sh"
        fake_patcher.write_text(
            '#!/bin/sh\necho \'{"ok": true, "status": "patched", "patchVersion": "claude-zh-v2"}\'\n',
            encoding="utf-8",
        )
        fake_patcher.chmod(0o755)
        res_ok = gates.run_windows_real_ui_patch_sandbox(
            str(fake_patcher),
            app_id="claude",
            target_app_dir=self.tmp,
            sandbox_home=self.tmp / "sandbox-home",
        )
        self.assertTrue(res_ok["executed"])
        self.assertTrue(res_ok["ok"])
        self.assertEqual(res_ok["patchVersion"], "claude-zh-v2")

        # Verify Claude gate exports missing_i18n.json and records realPatch when patcher_bin is configured
        asar_bytes = build_fake_asar(
            {
                ".vite/build/index.js": (
                    b'const locales = ["en-US","ja-JP","id-ID"]; const re = /[a-z]{2}-[A-Z]{2}/; '
                    b'const cfg = {inferenceGatewayBaseUrl:1,managedMcpServers:1,inferenceModels:1,'
                    b'disableAutoUpdates:1,disableNonessentialTelemetry:1};'
                ),
                "resources/i18n/en-US.json": json.dumps(
                    {
                        "k1": "Settings",
                        "k2": "Brand New Untranslated Label 2026",
                    }
                ).encode("utf-8"),
                "resources/i18n/zh-Hans.json": json.dumps({"k1": "设置"}).encode("utf-8"),
            }
        )
        ion_bytes = build_fake_asar({"index.js": b'const whitelist = ["en-US", "ja-JP"];'})
        unpacked = self.tmp / "claude-unpacked"
        (unpacked / "resources").mkdir(parents=True)
        (unpacked / "resources" / "app.asar").write_bytes(asar_bytes)
        (unpacked / "resources" / "ion-dist.asar").write_bytes(ion_bytes)
        (unpacked / "Claude.exe").write_bytes(b"MZ" + b"\x00" * 64)

        art_dir = self.tmp / "run-arts"
        cfg = LabConfig(**{**self.cfg.__dict__, "patcher_bin": str(fake_patcher)})
        res = gates.verify_windows_artifact(
            cfg,
            app_id="claude",
            artifact_path=unpacked,
            version_hint="18.19841.1",
            apply_real_patch=True,
            check_remote_mirrors=False,
            artifacts_out_dir=art_dir,
        )
        self.assertEqual(res["gates"]["localization"]["status"], "warn")  # 50% < 60%
        self.assertEqual(res["i18nDiff"]["missingCount"], 1)
        self.assertTrue((art_dir / "missing_i18n.json").is_file())
        diff_doc = json.loads((art_dir / "missing_i18n.json").read_text(encoding="utf-8"))
        self.assertEqual(diff_doc["missingItems"][0]["key"], "k2")
        self.assertTrue(res["realPatch"]["ok"])
        self.assertIn("missing_i18n.json", res["artifactFiles"])

        # Verify /api/runs/<id>/artifacts/<name> serves the file cleanly
        run = self.store.create_run(kind="gate", app_id="claude", target_version="18.19841.1")
        run_art = cfg.run_artifacts_dir(run["id"])
        (run_art / "missing_i18n.json").write_text('{"ok": true}\n', encoding="utf-8")
        reporter = HqReporter(cfg, self.store)
        runner = LabRunner(cfg, self.store, reporter)
        srv = WinLabServer(cfg, self.store, reporter, runner)
        httpd = srv.create_http_server()
        port = httpd.server_address[1]
        threading.Thread(target=httpd.serve_forever, daemon=True).start()
        try:
            with urllib.request.urlopen(
                f"http://127.0.0.1:{port}/api/runs/{run['id']}/artifacts/missing_i18n.json", timeout=5
            ) as resp:
                self.assertEqual(resp.status, 200)
                self.assertEqual(json.loads(resp.read().decode("utf-8"))["ok"], True)
        finally:
            httpd.shutdown()
            httpd.server_close()

    def test_claude_18x_long_manifest_extraction(self) -> None:
        padding = "x" * 2200
        js = (
            "function Qr(){return JSON.parse('{\"version\":\"2.1.334\",\"manifest\":{\"padding\":\""
            + padding
            + "\"},\"baseUrl\":\"https://downloads.claude.ai/claude-code-releases\"}')}"
            "function eve(){return JSON.parse('{\"version\":\"edb2ad3a\"}')}"
        ).encode("utf-8")
        parsed = gates.extract_claude_code_manifest_from_bytes(js)
        self.assertIsNotNone(parsed)
        self.assertEqual(parsed["version"], "2.1.334")

    def test_workbuddy_windows_config_dryrun(self) -> None:
        dry_dir = self.tmp / "wb_dry"
        dry_dir.mkdir(parents=True, exist_ok=True)
        ok, details = gates._dry_run_config_injection("workbuddy", dry_dir)
        self.assertTrue(ok)
        self.assertTrue(any("WorkBuddy models.json" in d for d in details))
        self.assertTrue((dry_dir / "models.json").is_file())


if __name__ == "__main__":
    unittest.main()
