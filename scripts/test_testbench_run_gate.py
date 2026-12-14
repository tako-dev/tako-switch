#!/usr/bin/env python3
"""Unit tests for scripts/testbench-run-gate.py (LAB_CACHE reuse & CDN guard)."""

from __future__ import annotations

import importlib.util
import os
from pathlib import Path
import tempfile
import unittest

SCRIPT_PATH = Path(__file__).resolve().with_name("testbench-run-gate.py")
SPEC = importlib.util.spec_from_file_location("testbench_run_gate", SCRIPT_PATH)
assert SPEC and SPEC.loader
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


class TestTestbenchRunGate(unittest.TestCase):
    def test_blocked_cdn_detection(self) -> None:
        self.assertTrue(MOD._is_blocked_cdn_url("https://dl.lven.asia/apps/dsh-tako/a.exe"))
        self.assertTrue(MOD._is_blocked_cdn_url("https://dsh-tako-dl.oss-cn-shanghai.aliyuncs.com/releases/a.exe"))
        self.assertFalse(MOD._is_blocked_cdn_url("https://storage.googleapis.com/antigravity/a.exe"))
        self.assertFalse(MOD._is_blocked_cdn_url("https://downloads.claude.ai/releases/Claude.zip"))

    def test_blocks_self_hosted_cdn_on_cache_miss_by_default(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            cp = Path(td) / "DSH-Tako.exe"
            with self.assertRaises(RuntimeError) as ctx:
                MOD._acquire_artifact(
                    spec={
                        "url": "https://dl.lven.asia/apps/dsh-tako/DSH-Tako.exe",
                        "fallback_url": "https://dsh-tako-dl.oss-cn-shanghai.aliyuncs.com/DSH-Tako.exe",
                        "cache_path": cp,
                        "expected_sha256": "",
                    },
                    local_artifact=None,
                    allow_cdn=False,
                    download_fn=lambda *a, **kw: self.fail("should never invoke download for blocked CDN"),
                    sha256_fn=lambda _p: "deadbeef",
                    log=lambda _m: None,
                )
            self.assertIn("已拦截自建 CDN", str(ctx.exception))

    def test_reuses_persistent_cache_with_zero_network(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            cp = Path(td) / "DSH-Tako.exe"
            cp.write_bytes(b"cached-installer")
            got = MOD._acquire_artifact(
                spec={
                    "url": "https://dl.lven.asia/apps/dsh-tako/DSH-Tako.exe",
                    "fallback_url": "",
                    "cache_path": cp,
                    "expected_sha256": "deadbeef",
                },
                local_artifact=None,
                allow_cdn=False,
                download_fn=lambda *a, **kw: self.fail("should reuse cache without downloading"),
                sha256_fn=lambda _p: "deadbeef",
                log=lambda _m: None,
            )
            self.assertEqual(got, cp)

    def test_skips_cdn_primary_when_non_cdn_fallback_exists(self) -> None:
        seen: list[tuple[str, str]] = []
        with tempfile.TemporaryDirectory() as td:
            cp = Path(td) / "app.zip"

            def _fake_dl(url: str, dest: Path, *, expected_sha256: str = "", fallback_url: str = "", log=None):
                seen.append((url, fallback_url))
                dest.write_bytes(b"ok")
                return {"path": dest}

            got = MOD._acquire_artifact(
                spec={
                    "url": "https://dl.lven.asia/apps/foo/app.zip",
                    "fallback_url": "https://github.com/example/repo/releases/download/v1/app.zip",
                    "cache_path": cp,
                    "expected_sha256": "",
                },
                local_artifact=None,
                allow_cdn=False,
                download_fn=_fake_dl,
                sha256_fn=lambda _p: "abc",
                log=lambda _m: None,
            )
            self.assertEqual(got, cp)
            self.assertEqual(seen, [("https://github.com/example/repo/releases/download/v1/app.zip", "")])

    def test_configure_shared_cache_from_lab_cache(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            old_lab = os.environ.get("LAB_CACHE")
            old_win = os.environ.get("WIN_LAB_CACHE_DIR")
            try:
                os.environ["LAB_CACHE"] = td
                os.environ.pop("WIN_LAB_CACHE_DIR", None)
                got = MOD._configure_shared_cache("windows")
                self.assertEqual(got, Path(td).resolve() / "tako-switch")
                self.assertEqual(os.environ.get("WIN_LAB_CACHE_DIR"), str(Path(td).resolve() / "tako-switch"))
            finally:
                if old_lab is None:
                    os.environ.pop("LAB_CACHE", None)
                else:
                    os.environ["LAB_CACHE"] = old_lab
                if old_win is None:
                    os.environ.pop("WIN_LAB_CACHE_DIR", None)
                else:
                    os.environ["WIN_LAB_CACHE_DIR"] = old_win


    def test_resolve_lab_artifact_reuses_matching_candidate_url(self) -> None:
        url = "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix"
        with tempfile.TemporaryDirectory() as td:
            art = Path(td) / "ChatGPT-x64.msix"
            art.write_bytes(b"msix-bytes")

            # Exact LAB_ARTIFACT_URL match -> reuse even with --candidate-url
            got = MOD._resolve_lab_artifact(
                local_artifact_arg="",
                candidate_url=url,
                apps=["codex"],
                env={"LAB_ARTIFACT": str(art), "LAB_ARTIFACT_URL": url},
            )
            self.assertEqual(got, art)

            # Older runner without LAB_ARTIFACT_URL -> reuse when basename matches
            got_compat = MOD._resolve_lab_artifact(
                local_artifact_arg="",
                candidate_url=url,
                apps=["codex"],
                env={"LAB_ARTIFACT": str(art)},
            )
            self.assertEqual(got_compat, art)

            # Mismatched LAB_ARTIFACT_URL -> do not reuse wrong artifact
            got_diff = MOD._resolve_lab_artifact(
                local_artifact_arg="",
                candidate_url=url,
                apps=["codex"],
                env={
                    "LAB_ARTIFACT": str(art),
                    "LAB_ARTIFACT_URL": "https://downloads.claude.ai/releases/Claude.exe",
                },
            )
            self.assertIsNone(got_diff)

    def test_acquire_artifact_seeds_persistent_cache_from_local_artifact(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            art = Path(td) / "work" / "ChatGPT-x64.msix"
            art.parent.mkdir(parents=True, exist_ok=True)
            art.write_bytes(b"msix-payload-123")
            cp = Path(td) / "cache" / "codex" / "ChatGPT-x64.msix"

            got = MOD._acquire_artifact(
                spec={
                    "url": "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix",
                    "fallback_url": "",
                    "cache_path": cp,
                    "expected_sha256": "",
                },
                local_artifact=art,
                allow_cdn=False,
                download_fn=lambda *a, **kw: self.fail("should never download when LAB_ARTIFACT exists"),
                sha256_fn=lambda _p: "abc",
                log=lambda _m: None,
            )
            self.assertEqual(got, art)
            self.assertTrue(cp.is_file())
            self.assertEqual(cp.read_bytes(), b"msix-payload-123")

    def test_patcher_auto_sync_reuses_matching_host_binary(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            (root / "package.json").write_text('{"version":"2.4.6"}', encoding="utf-8")
            host_bin = root / "host" / "tako-switch.exe"
            host_bin.parent.mkdir(parents=True)
            host_bin.write_bytes(b"MZ")
            (host_bin.parent / "tako-switch.version").write_text("2.4.6\n", encoding="utf-8")
            cache = root / "cache"
            got = MOD._ensure_matching_patcher_bin(
                plat="windows",
                repo_root=root,
                shared_cache=cache,
                existing_bin=str(host_bin),
                log=lambda _m: None,
                download_fn=lambda *_a, **_kw: self.fail("should not download when host matches"),
            )
            self.assertEqual(got, str(host_bin))

    def test_patcher_auto_sync_reuses_cached_and_falls_back_on_404(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            (root / "package.json").write_text('{"version":"2.4.7"}', encoding="utf-8")
            host_bin = root / "host" / "tako-switch"
            host_bin.parent.mkdir(parents=True)
            host_bin.write_bytes(b"old")
            (host_bin.parent / "tako-switch.version").write_text("2.4.6\n", encoding="utf-8")
            cache = root / "cache"

            # 1. Unreleased 2.4.7 (download fails) -> cleanly falls back to host_bin
            got_fb = MOD._ensure_matching_patcher_bin(
                plat="macos",
                repo_root=root,
                shared_cache=cache,
                existing_bin=str(host_bin),
                log=lambda _m: None,
                download_fn=lambda *_a, **_kw: (_ for _ in ()).throw(RuntimeError("HTTP 404")),
            )
            self.assertEqual(got_fb, str(host_bin))

            # 2. Cached 2.4.7 bundle exists -> reuses with 0B network
            cached_bin = cache / "patcher" / "macos" / "2.4.7" / "Tako Switch.app" / "Contents" / "MacOS" / "tako-switch"
            cached_bin.parent.mkdir(parents=True)
            cached_bin.write_bytes(b"new-247")
            got_cached = MOD._ensure_matching_patcher_bin(
                plat="macos",
                repo_root=root,
                shared_cache=cache,
                existing_bin=str(host_bin),
                log=lambda _m: None,
                download_fn=lambda *_a, **_kw: self.fail("should reuse cached bundle"),
            )
            self.assertEqual(got_cached, str(cached_bin))

    def test_patcher_auto_sync_downloads_and_extracts_macos_tarball(self) -> None:
        import tarfile, io
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            (root / "package.json").write_text('{"version":"2.4.8"}', encoding="utf-8")
            cache = root / "cache"
            seen_urls: list[str] = []

            def fake_dl(url: str, dest: Path) -> None:
                seen_urls.append(url)
                with tarfile.open(dest, "w:gz") as tf:
                    data = b"macho-binary-248"
                    info = tarfile.TarInfo("Tako Switch.app/Contents/MacOS/tako-switch")
                    info.size = len(data)
                    tf.addfile(info, io.BytesIO(data))

            got = MOD._ensure_matching_patcher_bin(
                plat="macos",
                repo_root=root,
                shared_cache=cache,
                existing_bin="",
                log=lambda _m: None,
                download_fn=fake_dl,
            )
            self.assertTrue(got.endswith("Tako Switch.app/Contents/MacOS/tako-switch"))
            self.assertEqual(Path(got).read_bytes(), b"macho-binary-248")
            self.assertEqual(len(seen_urls), 1)
            self.assertIn("github.com/tako-dev/tako-switch/releases/download/v2.4.8/", seen_urls[0])

    def test_prepare_proxy_env_falls_back_to_testbench_proxy(self) -> None:
        keys = (
            "HTTPS_PROXY",
            "https_proxy",
            "TESTBENCH_PROXY",
            "WIN_LAB_EGRESS_PROXY",
            "MAC_LAB_EGRESS_PROXY",
            "NO_PROXY",
            "no_proxy",
        )
        saved = {k: os.environ.get(k) for k in keys}
        try:
            for k in keys:
                os.environ.pop(k, None)
            os.environ["TESTBENCH_PROXY"] = "http://172.17.66.30:3128"
            MOD._prepare_proxy_env("windows")
            self.assertEqual(os.environ.get("WIN_LAB_EGRESS_PROXY"), "http://172.17.66.30:3128")
            self.assertIsNone(os.environ.get("HTTPS_PROXY"))
            self.assertIn("dl.lven.asia", os.environ.get("NO_PROXY", ""))
        finally:
            for k, val in saved.items():
                if val is None:
                    os.environ.pop(k, None)
                else:
                    os.environ[k] = val

if __name__ == "__main__":
    unittest.main()
