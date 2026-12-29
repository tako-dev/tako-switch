from __future__ import annotations

import importlib.util
from pathlib import Path
import sys
import unittest

SPEC = importlib.util.spec_from_file_location(
    "mirror_to_r2",
    Path(__file__).resolve().parent / "mirror-to-r2.py",
)
assert SPEC and SPEC.loader
mod = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = mod
SPEC.loader.exec_module(mod)


class FakeS3:
    def __init__(self, existing: dict[str, dict] | None = None, listed: dict[str, list[dict]] | None = None):
        self.bucket = "tako-apps-mirror"
        self.existing = existing or {}
        self.listed = listed or {}
        self.uploaded: list[tuple[str, str, dict | None]] = []
        self.deleted: list[str] = []

    def head_object(self, key: str) -> dict | None:
        return self.existing.get(key)

    def upload_file(self, local_path: Path, key: str, *, cache_control: str, content_type=None, metadata=None) -> None:
        self.uploaded.append((key, cache_control, metadata))

    def list_objects(self, prefix: str) -> list[dict]:
        return self.listed.get(prefix, [])

    def delete_object(self, key: str) -> None:
        self.deleted.append(key)


class MirrorToR2Tests(unittest.TestCase):
    def test_build_object_key_and_mirror_url(self) -> None:
        url = "https://downloads.claude.ai/releases/darwin/universal/6.28899.6/Claude-abc123.zip"
        key = mod.build_object_key("apps", "claude", "macos-universal", "6.28899.6", url)
        self.assertEqual(key, "apps/claude/macos-universal/6.28899.6/Claude-abc123.zip")

        murl = mod.build_mirror_url("https://dl.lven.asia/apps/", "claude", "macos-universal", "6.28899.6", url)
        self.assertEqual(murl, "https://dl.lven.asia/apps/claude/macos-universal/6.28899.6/Claude-abc123.zip")

    def test_select_keys_to_prune_keeps_current_and_newest_previous(self) -> None:
        objs = [
            {"Key": "apps/claude/macos-universal/6.1.0/Claude-1.zip", "LastModified": "2026-10-01T00:00:00Z"},
            {"Key": "apps/claude/macos-universal/6.2.0/Claude-2.zip", "LastModified": "2026-10-15T00:00:00Z"},
            {"Key": "apps/claude/macos-universal/6.3.0/Claude-3.zip", "LastModified": "2026-11-01T00:00:00Z"},
        ]
        stale = mod.select_keys_to_prune(objs, current_version="6.3.0", keep_versions=2)
        self.assertEqual(stale, ["apps/claude/macos-universal/6.1.0/Claude-1.zip"])

        # Even if current_version has an older timestamp, it must never be pruned.
        stale_pinned = mod.select_keys_to_prune(objs, current_version="6.1.0", keep_versions=2)
        self.assertEqual(stale_pinned, ["apps/claude/macos-universal/6.2.0/Claude-2.zip"])

    def test_mirror_skips_existing_and_rewrites_url_only_for_selected_apps(self) -> None:
        manifest = {
            "schemaVersion": 1,
            "generatedAt": "2026-11-22T00:00:00Z",
            "apps": {
                "claude": {
                    "displayName": "Claude Desktop",
                    "version": "6.28899.6",
                    "platforms": {
                        "macos-universal": {
                            "url": "https://downloads.claude.ai/releases/darwin/universal/6.28899.6/Claude-2f5fc5.zip",
                            "version": "6.28899.6",
                            "installType": "zip",
                            "size": 12345,
                        }
                    },
                },
                "codex": {
                    "displayName": "Codex Desktop",
                    "version": "26.1117.41037",
                    "platforms": {
                        "macos-arm64": {
                            "url": "https://persistent.oaistatic.com/codex-app-prod/ChatGPT.zip",
                            "version": "26.1117.41037",
                            "installType": "zip",
                            "size": 99999,
                        }
                    },
                },
            },
        }
        key = "apps/claude/macos-universal/6.28899.6/Claude-2f5fc5.zip"
        fake = FakeS3(
            existing={key: {"ContentLength": 12345, "Metadata": {"sha256": "deadbeef"}}},
            listed={
                "apps/claude/macos-universal/": [
                    {"Key": "apps/claude/macos-universal/6.0.0/old.zip", "LastModified": "2026-09-01T00:00:00Z"},
                    {"Key": "apps/claude/macos-universal/6.1.0/prev.zip", "LastModified": "2026-10-01T00:00:00Z"},
                    {"Key": key, "LastModified": "2026-11-22T00:00:00Z"},
                ]
            },
        )
        out = mod.mirror_manifest_to_r2(
            manifest,
            fake,
            mirror_base="https://dl.lven.asia/apps",
            apps_to_mirror={"claude", "antigravity"},
            keep_versions=2,
        )
        claude_mac = out["apps"]["claude"]["platforms"]["macos-universal"]
        self.assertEqual(
            claude_mac["url"],
            "https://dl.lven.asia/apps/claude/macos-universal/6.28899.6/Claude-2f5fc5.zip",
        )
        self.assertEqual(
            claude_mac["fallbackUrl"],
            "https://downloads.claude.ai/releases/darwin/universal/6.28899.6/Claude-2f5fc5.zip",
        )
        self.assertEqual(claude_mac["sha256"], "deadbeef")
        self.assertEqual(fake.deleted, ["apps/claude/macos-universal/6.0.0/old.zip"])

        # Codex untouched when not in apps_to_mirror
        codex_mac = out["apps"]["codex"]["platforms"]["macos-arm64"]
        self.assertEqual(codex_mac["url"], "https://persistent.oaistatic.com/codex-app-prod/ChatGPT.zip")
        self.assertNotIn("fallbackUrl", codex_mac)

    def test_dsh_tako_preserves_oss_as_fallback_when_mirrored(self) -> None:
        manifest = {
            "schemaVersion": 1,
            "generatedAt": "2026-11-22T00:00:00Z",
            "apps": {
                "dsh-tako": {
                    "displayName": "DSH Tako",
                    "version": "0.1.57",
                    "platforms": {
                        "macos-arm64": {
                            "url": "https://dsh-tako-dl.oss-cn-shanghai.aliyuncs.com/releases/v0.1.57/DSH-Tako-0.1.57-mac-arm64.dmg",
                            "fallbackUrl": "https://github.com/tako-dev/dsh-tako-desktop/releases/download/v0.1.57/DSH-Tako-0.1.57-mac-arm64.dmg",
                            "version": "0.1.57",
                            "installType": "dmg",
                            "sha256": "d44e4293",
                            "size": 270914084,
                        }
                    },
                }
            },
        }
        key = "apps/dsh-tako/macos-arm64/0.1.57/DSH-Tako-0.1.57-mac-arm64.dmg"
        fake = FakeS3(existing={key: {"ContentLength": 270914084, "Metadata": {"sha256": "d44e4293"}}})
        out = mod.mirror_manifest_to_r2(
            manifest,
            fake,
            mirror_base="https://dl.lven.asia/apps",
            apps_to_mirror=mod.parse_app_filter(None),
            keep_versions=2,
        )
        dsh_mac = out["apps"]["dsh-tako"]["platforms"]["macos-arm64"]
        self.assertEqual(
            dsh_mac["url"],
            "https://dl.lven.asia/apps/dsh-tako/macos-arm64/0.1.57/DSH-Tako-0.1.57-mac-arm64.dmg",
        )
        self.assertEqual(
            dsh_mac["fallbackUrl"],
            "https://dsh-tako-dl.oss-cn-shanghai.aliyuncs.com/releases/v0.1.57/DSH-Tako-0.1.57-mac-arm64.dmg",
        )


class TimeoutRetryTests(unittest.TestCase):
    def _client(self) -> object:
        return mod.S3Client(bucket="b", endpoint_url="https://ep.example.com", region="auto")

    def test_head_object_passes_timeout_to_subprocess(self) -> None:
        import subprocess as sp
        from unittest import mock

        client = self._client()
        fake_res = sp.CompletedProcess(args=[], returncode=0, stdout="{}", stderr="")
        with mock.patch.object(mod.subprocess, "run", return_value=fake_res) as run_mock:
            self.assertEqual(client.head_object("apps/k"), {})
        self.assertEqual(run_mock.call_count, 1)
        self.assertEqual(run_mock.call_args.kwargs.get("timeout"), mod.API_TIMEOUT_SECONDS)

    def test_head_object_timeout_retried_then_raises_with_key(self) -> None:
        import subprocess as sp
        from unittest import mock

        client = self._client()

        def always_timeout(*args, **kwargs):
            raise sp.TimeoutExpired(cmd=args[0], timeout=kwargs.get("timeout"))

        with mock.patch.object(mod.subprocess, "run", side_effect=always_timeout) as run_mock:
            with self.assertRaises(RuntimeError) as ctx:
                client.head_object("apps/stuck-key")
        self.assertEqual(run_mock.call_count, mod.AWS_MAX_ATTEMPTS)
        self.assertIn("apps/stuck-key", str(ctx.exception))
        self.assertIn("timed out", str(ctx.exception))

    def test_list_objects_single_timeout_recovers(self) -> None:
        import subprocess as sp
        from unittest import mock

        client = self._client()
        fake_res = sp.CompletedProcess(args=[], returncode=0, stdout='{"Contents": []}', stderr="")
        calls = []

        def flaky(*args, **kwargs):
            calls.append(1)
            if len(calls) == 1:
                raise sp.TimeoutExpired(cmd=args[0], timeout=kwargs.get("timeout"))
            return fake_res

        with mock.patch.object(mod.subprocess, "run", side_effect=flaky) as run_mock:
            self.assertEqual(client.list_objects("apps/claude/"), [])
        self.assertEqual(run_mock.call_count, 2)

    def test_upload_timeout_scales_with_file_size(self) -> None:
        import subprocess as sp
        import tempfile
        from unittest import mock

        client = self._client()
        with tempfile.TemporaryDirectory() as td:
            big = Path(td) / "big.bin"
            big.write_bytes(b"x" * 16)
            fake_res = sp.CompletedProcess(args=[], returncode=0)
            with mock.patch.object(mod.subprocess, "run", return_value=fake_res) as run_mock:
                client.upload_file(big, "apps/small.bin", cache_control="x")
            small_timeout = run_mock.call_args.kwargs.get("timeout")
            self.assertEqual(small_timeout, mod.UPLOAD_TIMEOUT_SECONDS)

            # Simulate a huge file by monkeypatching stat size.
            real_stat = Path.stat

            def fake_stat(self, *a, **k):
                if self == big:
                    import os
                    st = real_stat(self, *a, **k)
                    return os.stat_result((st[0], st[1], st[2], st[3], st[4], st[5], 512 * 1024 * 1024, st[7], st[8], st[9]))
                return real_stat(self, *a, **k)

            with mock.patch.object(Path, "stat", fake_stat):
                with mock.patch.object(mod.subprocess, "run", return_value=fake_res) as run_mock:
                    client.upload_file(big, "apps/huge.bin", cache_control="x")
                huge_timeout = run_mock.call_args.kwargs.get("timeout")
            self.assertGreater(huge_timeout, mod.UPLOAD_TIMEOUT_SECONDS)

    def test_upload_timeout_error_mentions_key_and_elapsed(self) -> None:
        import subprocess as sp
        import tempfile
        from unittest import mock

        client = self._client()
        with tempfile.TemporaryDirectory() as td:
            f = Path(td) / "x.bin"
            f.write_bytes(b"x")

            def always_timeout(*args, **kwargs):
                raise sp.TimeoutExpired(cmd=args[0], timeout=kwargs.get("timeout"))

            with mock.patch.object(mod.subprocess, "run", side_effect=always_timeout) as run_mock:
                with self.assertRaises(RuntimeError) as ctx:
                    client.upload_file(f, "apps/timeout.bin", cache_control="x")
        self.assertEqual(run_mock.call_count, mod.AWS_MAX_ATTEMPTS)
        msg = str(ctx.exception)
        self.assertIn("apps/timeout.bin", msg)
        self.assertIn("attempts", msg)

    def test_mirror_companion_artifacts_uploads_verifies_and_prunes(self) -> None:
        payload = b"fake-zst-claude-code"
        import hashlib
        sha = hashlib.sha256(payload).hexdigest()
        pinned = {
            "apps": {
                "claude": {
                    "companionArtifacts": {
                        "claude-code": {
                            "version": "2.1.331",
                            "platforms": {
                                "win32-x64": {
                                    "url": "https://downloads.claude.ai/claude-code-releases/2.1.331/win32-x64/claude.exe.zst",
                                    "sha256": sha,
                                    "size": len(payload),
                                }
                            },
                        }
                    }
                }
            }
        }
        uploaded: list[str] = []
        deleted: list[str] = []

        class FakeS3:
            bucket = "tako-apps-mirror"
            def head_object(self, key: str):
                return None
            def upload_file(self, local_path: Path, key: str, *, cache_control: str, content_type: str | None = None):
                assert cache_control
                uploaded.append(key)
            def list_objects(self, prefix: str):
                return [
                    {"Key": "apps/claude-code/2.1.331/win32-x64/claude.exe.zst", "LastModified": "2026-11-25T00:00:00Z"},
                    {"Key": "apps/claude-code/2.1.300/win32-x64/claude.exe.zst", "LastModified": "2026-11-20T00:00:00Z"},
                    {"Key": "apps/claude-code/2.1.200/win32-x64/claude.exe.zst", "LastModified": "2026-11-10T00:00:00Z"},
                ]
            def delete_object(self, key: str):
                deleted.append(key)

        def fake_download(url: str, dest: Path, expected_size: int | None = None):
            dest.write_bytes(payload)

        with unittest.mock.patch.object(mod, "download_file", side_effect=fake_download) as dl_mock:
            keys = mod.mirror_companion_artifacts_to_r2(pinned, FakeS3(), keep_versions=2)

        self.assertEqual(dl_mock.call_args.kwargs.get("expected_size"), len(payload))
        self.assertEqual(keys, ["apps/claude-code/2.1.331/win32-x64/claude.exe.zst"])
        self.assertEqual(uploaded, ["apps/claude-code/2.1.331/win32-x64/claude.exe.zst"])
        self.assertEqual(deleted, ["apps/claude-code/2.1.200/win32-x64/claude.exe.zst"])

    def test_mirror_agy_cli_manifests_verifies_sha512_rewrites_urls_and_syncs_doge(self) -> None:
        import hashlib
        import json
        import tempfile
        import unittest.mock

        payload = b"fake-agy-cli-tarball-content"
        sha512 = hashlib.sha512(payload).hexdigest()

        with tempfile.TemporaryDirectory() as tmp:
            mf_dir = Path(tmp) / "manifests"
            mf_dir.mkdir(parents=True)
            official_url = (
                "https://storage.googleapis.com/antigravity-public/antigravity-cli/"
                "1.5.17-4823843970351104/darwin-arm/cli_mac_arm64.tar.gz"
            )
            (mf_dir / "darwin_arm64.json").write_text(
                json.dumps(
                    {
                        "version": "1.5.17",
                        "url": official_url,
                        "sha512": sha512,
                        "size": len(payload),
                        "minSupportedVersion": "1.5.16",
                        "supportedVersions": ["1.5.16", "1.5.17"],
                    }
                ),
                encoding="utf-8",
            )
            (mf_dir / "index.json").write_text(
                json.dumps(
                    {
                        "schemaVersion": 1,
                        "tool": "agy",
                        "version": "1.5.17",
                        "platforms": {"darwin_arm64": {"url": official_url, "sha512": sha512, "size": len(payload)}},
                    }
                ),
                encoding="utf-8",
            )

            fake_r2 = FakeS3(
                listed={
                    "apps/agy-cli/darwin_arm64/": [
                        {"Key": "apps/agy-cli/darwin_arm64/1.5.15/cli_mac_arm64.tar.gz", "LastModified": "2026-11-20T00:00:00Z"},
                        {"Key": "apps/agy-cli/darwin_arm64/1.5.16/cli_mac_arm64.tar.gz", "LastModified": "2026-11-23T00:00:00Z"},
                        {"Key": "apps/agy-cli/darwin_arm64/1.5.17/cli_mac_arm64.tar.gz", "LastModified": "2026-11-26T00:00:00Z"},
                    ]
                }
            )
            fake_doge = FakeS3()

            def fake_download(url: str, dest: Path, expected_size: int | None = None) -> None:
                dest.write_bytes(payload)

            with unittest.mock.patch.object(mod, "download_file", side_effect=fake_download):
                mirrored = mod.mirror_agy_cli_manifests_to_r2(
                    manifests_dir=mf_dir,
                    s3=fake_r2,
                    mirror_base="https://dl.lven.asia/apps",
                    key_prefix="apps",
                    manifest_s3_prefix="tako-switch/agy-cli/manifests",
                    keep_versions=2,
                    doge_s3=fake_doge,
                )

            self.assertEqual(mirrored, ["apps/agy-cli/darwin_arm64/1.5.17/cli_mac_arm64.tar.gz"])
            updated_plat = json.loads((mf_dir / "darwin_arm64.json").read_text(encoding="utf-8"))
            self.assertEqual(
                updated_plat["url"],
                "https://dl.lven.asia/apps/agy-cli/darwin_arm64/1.5.17/cli_mac_arm64.tar.gz",
            )
            self.assertEqual(updated_plat["fallbackUrl"], official_url)
            updated_idx = json.loads((mf_dir / "index.json").read_text(encoding="utf-8"))
            self.assertEqual(updated_idx["platforms"]["darwin_arm64"]["url"], updated_plat["url"])
            self.assertEqual(updated_idx["platforms"]["darwin_arm64"]["fallbackUrl"], official_url)
            self.assertEqual(fake_r2.deleted, ["apps/agy-cli/darwin_arm64/1.5.15/cli_mac_arm64.tar.gz"])
            doge_keys = [k for k, _, _ in fake_doge.uploaded]
            self.assertEqual(
                doge_keys,
                [
                    "apps/agy-cli/darwin_arm64/1.5.17/cli_mac_arm64.tar.gz",
                    "tako-switch/agy-cli/manifests/darwin_arm64.json",
                    "tako-switch/agy-cli/manifests/index.json",
                ],
            )

    def test_mirror_agy_cli_uploads_to_doge_when_r2_already_has_archive(self) -> None:
        import hashlib
        import json
        import tempfile
        import unittest.mock

        payload = b"fake-agy-cli-tarball-content"
        sha512 = hashlib.sha512(payload).hexdigest()
        archive_key = "apps/agy-cli/darwin_arm64/1.5.17/cli_mac_arm64.tar.gz"
        official_url = (
            "https://storage.googleapis.com/antigravity-public/antigravity-cli/"
            "1.5.17-4823843970351104/darwin-arm/cli_mac_arm64.tar.gz"
        )

        with tempfile.TemporaryDirectory() as tmp:
            mf_dir = Path(tmp) / "manifests"
            mf_dir.mkdir(parents=True)
            (mf_dir / "darwin_arm64.json").write_text(
                json.dumps(
                    {
                        "version": "1.5.17",
                        "url": f"https://dl.lven.asia/{archive_key}",
                        "fallbackUrl": official_url,
                        "sha512": sha512,
                        "size": len(payload),
                    }
                ),
                encoding="utf-8",
            )
            (mf_dir / "index.json").write_text(
                json.dumps(
                    {
                        "schemaVersion": 1,
                        "tool": "agy",
                        "version": "1.5.17",
                        "platforms": {
                            "darwin_arm64": {
                                "url": f"https://dl.lven.asia/{archive_key}",
                                "fallbackUrl": official_url,
                                "sha512": sha512,
                                "size": len(payload),
                            }
                        },
                    }
                ),
                encoding="utf-8",
            )

            # R2 already has the archive, but DogeCloud OSS is missing it.
            fake_r2 = FakeS3(existing={archive_key: {"ContentLength": len(payload)}})
            fake_doge = FakeS3()

            def fake_download(url: str, dest: Path, expected_size: int | None = None) -> None:
                dest.write_bytes(payload)

            with unittest.mock.patch.object(mod, "download_file", side_effect=fake_download) as dl_mock:
                mirrored = mod.mirror_agy_cli_manifests_to_r2(
                    manifests_dir=mf_dir,
                    s3=fake_r2,
                    mirror_base="https://dl.lven.asia/apps",
                    key_prefix="apps",
                    manifest_s3_prefix="tako-switch/agy-cli/manifests",
                    keep_versions=2,
                    doge_s3=fake_doge,
                )

            self.assertEqual(mirrored, [archive_key])
            self.assertEqual(dl_mock.call_count, 1)
            self.assertEqual(dl_mock.call_args.kwargs.get("expected_size"), len(payload))
            self.assertEqual([k for k, _, _ in fake_r2.uploaded], [
                "tako-switch/agy-cli/manifests/darwin_arm64.json",
                "tako-switch/agy-cli/manifests/index.json",
            ])
            self.assertEqual(
                [k for k, _, _ in fake_doge.uploaded],
                [
                    archive_key,
                    "tako-switch/agy-cli/manifests/darwin_arm64.json",
                    "tako-switch/agy-cli/manifests/index.json",
                ],
            )

    def test_mirror_canary_skips_pruning_stable_objects(self) -> None:
        payload = b"canary-installer-bytes"
        stable_key = "apps/claude/macos-universal/7.37095.0/Claude-old.zip"
        canary_key = "apps/claude/macos-universal/18.19841.1/Claude-new.zip"
        manifest = {
            "schemaVersion": 1,
            "channel": "canary",
            "apps": {
                "claude": {
                    "displayName": "Claude Desktop",
                    "version": "18.19841.1",
                    "platforms": {
                        "macos-universal": {
                            "url": "https://downloads.claude.ai/releases/darwin/universal/18.19841.1/Claude-new.zip",
                            "version": "18.19841.1",
                        }
                    },
                }
            },
        }
        fake_s3 = FakeS3(
            existing={
                stable_key: {"ContentLength": 100},
                "apps/claude/macos-universal/6.0.0/Claude-older.zip": {"ContentLength": 100},
            }
        )

        def fake_download(_url: str, dest: Path, expected_size: int | None = None) -> None:
            dest.write_bytes(payload)

        with unittest.mock.patch.object(mod, "download_file", side_effect=fake_download):
            updated = mod.mirror_manifest_to_r2(
                manifest=manifest,
                s3=fake_s3,
                mirror_base="https://dl.lven.asia/apps",
                apps_to_mirror={"claude"},
                keep_versions=1,
                skip_prune=True,
            )

        self.assertEqual(fake_s3.deleted, [])
        self.assertEqual([k for k, _, _ in fake_s3.uploaded], [canary_key])
        self.assertEqual(
            updated["apps"]["claude"]["platforms"]["macos-universal"]["url"],
            f"https://dl.lven.asia/{canary_key}",
        )


    def test_dogecloud_api_request_signs_json_form_and_get(self) -> None:
        import hashlib
        import hmac
        import json
        import urllib.parse

        captured = []

        class FakeResp:
            def __init__(self, payload: dict):
                self._raw = json.dumps(payload).encode("utf-8")

            def read(self) -> bytes:
                return self._raw

            def __enter__(self):
                return self

            def __exit__(self, *exc):
                return False

        def fake_opener(req, timeout=None):
            captured.append((req, timeout))
            return FakeResp({"code": 200, "msg": "OK", "data": {"ok": True}})

        # 1. JSON POST
        res_json = mod.dogecloud_api_request(
            "ak_test",
            "sk_test",
            "/auth/tmp_token.json",
            {"channel": "OSS_FULL", "scopes": ["b:*"]},
            json_mode=True,
            opener=fake_opener,
        )
        self.assertEqual(res_json["code"], 200)
        req1, _ = captured[0]
        expected_body1 = '{"channel":"OSS_FULL","scopes":["b:*"]}'
        expected_sig1 = hmac.new(
            b"sk_test", f"/auth/tmp_token.json\n{expected_body1}".encode("utf-8"), hashlib.sha1
        ).hexdigest()
        self.assertEqual(req1.get_method(), "POST")
        self.assertEqual(req1.get_header("Content-type"), "application/json")
        self.assertEqual(req1.get_header("Authorization"), f"TOKEN ak_test:{expected_sig1}")
        self.assertEqual(req1.data, expected_body1.encode("utf-8"))

        # 2. Form POST (used by /cdn/refresh/add.json)
        res_form = mod.dogecloud_api_request(
            "ak_test",
            "sk_test",
            "/cdn/refresh/add.json",
            {"rtype": "url", "urls": '["https://dl.lven.asia/tako-switch/latest.json"]'},
            json_mode=False,
            opener=fake_opener,
        )
        self.assertEqual(res_form["code"], 200)
        req2, _ = captured[1]
        expected_body2 = urllib.parse.urlencode(
            {"rtype": "url", "urls": '["https://dl.lven.asia/tako-switch/latest.json"]'}
        )
        expected_sig2 = hmac.new(
            b"sk_test", f"/cdn/refresh/add.json\n{expected_body2}".encode("utf-8"), hashlib.sha1
        ).hexdigest()
        self.assertEqual(req2.get_method(), "POST")
        self.assertEqual(req2.get_header("Content-type"), "application/x-www-form-urlencoded")
        self.assertEqual(req2.get_header("Authorization"), f"TOKEN ak_test:{expected_sig2}")
        self.assertEqual(req2.data, expected_body2.encode("utf-8"))

        # 3. GET (used by /cdn/refresh/query.json)
        res_get = mod.dogecloud_api_request(
            "ak_test",
            "sk_test",
            "/cdn/refresh/query.json?id=TASK.1",
            None,
            opener=fake_opener,
        )
        self.assertEqual(res_get["code"], 200)
        req3, _ = captured[2]
        expected_sig3 = hmac.new(
            b"sk_test", b"/cdn/refresh/query.json?id=TASK.1\n", hashlib.sha1
        ).hexdigest()
        self.assertEqual(req3.get_method(), "GET")
        self.assertIsNone(req3.data)
        self.assertEqual(req3.get_header("Authorization"), f"TOKEN ak_test:{expected_sig3}")



class DownloadFileTests(unittest.TestCase):
    def test_download_timeout_scales_with_expected_size(self) -> None:
        import subprocess as sp
        import tempfile
        from unittest import mock

        with tempfile.TemporaryDirectory() as td:
            dest = Path(td) / "installer.msix"
            ok = sp.CompletedProcess(args=[], returncode=0, stdout="", stderr="")
            with mock.patch.object(mod.subprocess, "run", return_value=ok) as run_mock:
                mod.download_file("https://example.com/big.msix", dest, expected_size=855_231_348)

        cmd = run_mock.call_args.args[0]
        max_time = int(cmd[cmd.index("--max-time") + 1])
        expected_attempt_timeout = mod.download_timeout_for_size(855_231_348)
        self.assertGreater(max_time, 600)
        self.assertEqual(max_time, expected_attempt_timeout)
        self.assertEqual(run_mock.call_args.kwargs.get("timeout"), expected_attempt_timeout + 30)
        self.assertEqual(cmd[cmd.index("--speed-limit") + 1], str(mod.DOWNLOAD_STALL_SPEED_LIMIT_BPS))
        self.assertEqual(cmd[cmd.index("--speed-time") + 1], str(mod.DOWNLOAD_STALL_SPEED_TIME_SECONDS))
        self.assertNotIn("-C", cmd)
        self.assertEqual(cmd[-1], "https://example.com/big.msix")
        self.assertEqual(mod.download_timeout_for_size(None), mod.DOWNLOAD_UNKNOWN_SIZE_TIMEOUT_SECONDS)
        self.assertGreater(mod.DOWNLOAD_UNKNOWN_SIZE_TIMEOUT_SECONDS, mod.DOWNLOAD_TIMEOUT_SECONDS)
        self.assertEqual(mod.download_timeout_for_size(1024), mod.DOWNLOAD_TIMEOUT_SECONDS)

    def test_download_resumes_partial_file_after_timeout(self) -> None:
        import subprocess as sp
        import tempfile
        from unittest import mock

        url = "https://example.com/Codex.zip"
        full = b"a" * 100
        calls: list[list[str]] = []

        def fake_run(cmd, **kwargs):
            calls.append(cmd)
            dest = Path(cmd[cmd.index("-o") + 1])
            if len(calls) == 1:
                self.assertNotIn("-C", cmd)
                dest.write_bytes(full[:40])
                raise sp.TimeoutExpired(cmd=cmd, timeout=kwargs.get("timeout"))
            self.assertIn("-C", cmd)
            self.assertEqual(cmd[cmd.index("-C") + 1], "-")
            with dest.open("ab") as fh:
                fh.write(full[40:])
            return sp.CompletedProcess(args=cmd, returncode=0, stdout="", stderr="")

        with tempfile.TemporaryDirectory() as td:
            dest = Path(td) / "Codex.zip"
            with mock.patch.object(mod.subprocess, "run", side_effect=fake_run), \
                mock.patch.object(mod.time, "sleep") as sleep_mock:
                mod.download_file(url, dest, expected_size=len(full))
            self.assertEqual(dest.read_bytes(), full)

        self.assertEqual(len(calls), 2)
        self.assertEqual(calls[1][-1], url)
        sleep_mock.assert_called_once()

    def test_download_restarts_from_zero_when_range_resume_unsupported(self) -> None:
        import subprocess as sp
        import tempfile
        from unittest import mock

        url = "https://example.com/big.msix"
        full = b"b" * 80
        calls: list[list[str]] = []

        def fake_run(cmd, **kwargs):
            calls.append(cmd)
            dest = Path(cmd[cmd.index("-o") + 1])
            if len(calls) == 1:
                self.assertIn("-C", cmd)
                raise sp.CalledProcessError(
                    returncode=33,
                    cmd=cmd,
                    stderr="curl: (33) HTTP server doesn't seem to support byte ranges.",
                )
            self.assertNotIn("-C", cmd)
            self.assertFalse(dest.exists())
            dest.write_bytes(full)
            return sp.CompletedProcess(args=cmd, returncode=0, stdout="", stderr="")

        with tempfile.TemporaryDirectory() as td:
            dest = Path(td) / "big.msix"
            dest.write_bytes(full[:30])  # leftover partial file from an earlier run
            with mock.patch.object(mod.subprocess, "run", side_effect=fake_run), \
                mock.patch.object(mod.time, "sleep"):
                mod.download_file(url, dest, expected_size=len(full))
            self.assertEqual(dest.read_bytes(), full)
        self.assertEqual(len(calls), 2)

    def test_download_discards_oversized_leftover_before_first_attempt(self) -> None:
        import subprocess as sp
        import tempfile
        from unittest import mock

        calls: list[list[str]] = []

        def fake_run(cmd, **kwargs):
            calls.append(cmd)
            dest = Path(cmd[cmd.index("-o") + 1])
            self.assertFalse(dest.exists())
            dest.write_bytes(b"fresh")
            return sp.CompletedProcess(args=cmd, returncode=0, stdout="", stderr="")

        with tempfile.TemporaryDirectory() as td:
            dest = Path(td) / "big.msix"
            dest.write_bytes(b"stale-complete-bytes")
            with mock.patch.object(mod.subprocess, "run", side_effect=fake_run):
                mod.download_file("https://example.com/big.msix", dest, expected_size=5)
            self.assertEqual(dest.read_bytes(), b"fresh")
        self.assertEqual(len(calls), 1)
        self.assertNotIn("-C", calls[0])

    def test_download_failure_reports_attempts_url_and_bytes(self) -> None:
        import subprocess as sp
        import tempfile
        from unittest import mock

        url = "https://example.com/stuck.msix"

        def always_fail(cmd, **kwargs):
            dest = Path(cmd[cmd.index("-o") + 1])
            with dest.open("ab") as fh:
                fh.write(b"x" * 10)
            raise sp.CalledProcessError(returncode=28, cmd=cmd, stderr="curl: (28) Operation timed out")

        with tempfile.TemporaryDirectory() as td:
            dest = Path(td) / "stuck.msix"
            with mock.patch.object(mod.subprocess, "run", side_effect=always_fail) as run_mock, \
                mock.patch.object(mod.time, "sleep"):
                with self.assertRaises(RuntimeError) as ctx:
                    mod.download_file(url, dest, expected_size=10_000)
        self.assertEqual(run_mock.call_count, mod.DOWNLOAD_MAX_ATTEMPTS)
        msg = str(ctx.exception)
        self.assertIn(url, msg)
        self.assertIn(f"{mod.DOWNLOAD_MAX_ATTEMPTS} attempts", msg)
        self.assertIn(f"{10 * mod.DOWNLOAD_MAX_ATTEMPTS} bytes downloaded", msg)
        self.assertIn("28", msg)

    def test_mirror_manifest_passes_expected_size_to_download(self) -> None:
        from unittest import mock

        payload = b"windows-msix-bytes"
        size = 855_231_348
        url = "https://persistent.oaistatic.com/codex-app-prod/Codex.msix"
        manifest = {
            "schemaVersion": 1,
            "apps": {
                "codex": {
                    "displayName": "Codex Desktop",
                    "version": "26.1218.102019",
                    "platforms": {
                        "windows-x64": {
                            "url": url,
                            "version": "26.1218.102019",
                            "installType": "msix",
                            "size": size,
                        }
                    },
                }
            },
        }
        fake_s3 = FakeS3()

        def fake_download(_url: str, dest: Path, expected_size: int | None = None) -> None:
            dest.write_bytes(payload)

        with mock.patch.object(mod, "download_file", side_effect=fake_download) as dl_mock:
            mod.mirror_manifest_to_r2(
                manifest=manifest,
                s3=fake_s3,
                mirror_base="https://dl.lven.asia/apps",
                apps_to_mirror={"codex"},
            )
        self.assertEqual(dl_mock.call_count, 1)
        self.assertEqual(dl_mock.call_args.args[0], url)
        self.assertEqual(dl_mock.call_args.kwargs.get("expected_size"), size)
        self.assertEqual(fake_s3.uploaded[0][0], "apps/codex/windows-x64/26.1218.102019/Codex.msix")



class DesktopDogeMirrorTests(unittest.TestCase):
    OFFICIAL_URL = (
        "https://persistent.oaistatic.com/codex-app-prod/26.1218.6710.0/ChatGPT-x64.msix"
    )
    KEY = "apps/codex/windows-x64/26.1218.6710.0/ChatGPT-x64.msix"

    def _manifest(self, payload_size: int) -> dict:
        return {
            "schemaVersion": 1,
            "generatedAt": "2026-12-29T00:00:00Z",
            "apps": {
                "codex": {
                    "displayName": "Codex Desktop",
                    "version": "26.1218.6710.0",
                    "platforms": {
                        "windows-x64": {
                            "url": self.OFFICIAL_URL,
                            "version": "26.1218.6710.0",
                            "installType": "msix",
                            "size": payload_size,
                        }
                    },
                }
            },
        }

    def test_desktop_uploads_to_doge_when_primary_already_has_artifact(self) -> None:
        import hashlib
        import unittest.mock

        payload = b"fake-codex-msix-payload"
        sha256 = hashlib.sha256(payload).hexdigest()
        fake_r2 = FakeS3(
            existing={self.KEY: {"ContentLength": len(payload), "Metadata": {"sha256": sha256}}}
        )
        fake_doge = FakeS3()

        def fake_download(url: str, dest: Path, expected_size: int | None = None) -> None:
            dest.write_bytes(payload)

        with unittest.mock.patch.object(mod, "download_file", side_effect=fake_download) as dl_mock:
            out = mod.mirror_manifest_to_r2(
                manifest=self._manifest(len(payload)),
                s3=fake_r2,
                mirror_base="https://dl.lven.asia/apps",
                apps_to_mirror={"codex"},
                keep_versions=2,
                doge_s3=fake_doge,
            )

        # Primary hit must not skip the missing China bucket: re-download and backfill Doge only.
        self.assertEqual(dl_mock.call_count, 1)
        self.assertEqual(fake_r2.uploaded, [])
        self.assertEqual([k for k, _, _ in fake_doge.uploaded], [self.KEY])
        self.assertEqual(fake_doge.uploaded[0][2], {"sha256": sha256})
        art = out["apps"]["codex"]["platforms"]["windows-x64"]
        self.assertEqual(art["url"], f"https://dl.lven.asia/{self.KEY}")
        self.assertEqual(art["fallbackUrl"], self.OFFICIAL_URL)
        self.assertEqual(art["sha256"], sha256)

    def test_desktop_uploads_to_doge_when_doge_size_mismatches(self) -> None:
        import hashlib
        import unittest.mock

        payload = b"fake-codex-msix-payload"
        sha256 = hashlib.sha256(payload).hexdigest()
        fake_r2 = FakeS3(
            existing={self.KEY: {"ContentLength": len(payload), "Metadata": {"sha256": sha256}}}
        )
        # DogeCloud has the key but with a truncated/wrong object size.
        fake_doge = FakeS3(existing={self.KEY: {"ContentLength": len(payload) - 7}})

        def fake_download(url: str, dest: Path, expected_size: int | None = None) -> None:
            dest.write_bytes(payload)

        with unittest.mock.patch.object(mod, "download_file", side_effect=fake_download) as dl_mock:
            out = mod.mirror_manifest_to_r2(
                manifest=self._manifest(len(payload)),
                s3=fake_r2,
                mirror_base="https://dl.lven.asia/apps",
                apps_to_mirror={"codex"},
                keep_versions=2,
                doge_s3=fake_doge,
            )

        self.assertEqual(dl_mock.call_count, 1)
        self.assertEqual(fake_r2.uploaded, [])
        self.assertEqual([k for k, _, _ in fake_doge.uploaded], [self.KEY])
        art = out["apps"]["codex"]["platforms"]["windows-x64"]
        self.assertEqual(art["url"], f"https://dl.lven.asia/{self.KEY}")

    def test_desktop_skips_when_both_buckets_have_matching_artifact(self) -> None:
        import unittest.mock

        payload = b"fake-codex-msix-payload"
        fake_r2 = FakeS3(
            existing={
                self.KEY: {
                    "ContentLength": len(payload),
                    "Metadata": {"sha256": "deadbeef"},
                }
            }
        )
        fake_doge = FakeS3(existing={self.KEY: {"ContentLength": len(payload)}})

        with unittest.mock.patch.object(mod, "download_file") as dl_mock:
            out = mod.mirror_manifest_to_r2(
                manifest=self._manifest(len(payload)),
                s3=fake_r2,
                mirror_base="https://dl.lven.asia/apps",
                apps_to_mirror={"codex"},
                keep_versions=2,
                doge_s3=fake_doge,
            )

        dl_mock.assert_not_called()
        self.assertEqual(fake_r2.uploaded, [])
        self.assertEqual(fake_doge.uploaded, [])
        art = out["apps"]["codex"]["platforms"]["windows-x64"]
        self.assertEqual(art["url"], f"https://dl.lven.asia/{self.KEY}")
        self.assertEqual(art["sha256"], "deadbeef")

    def test_desktop_uploads_both_buckets_when_neither_has_artifact(self) -> None:
        import unittest.mock

        payload = b"fake-codex-msix-payload"
        fake_r2 = FakeS3()
        fake_doge = FakeS3()

        def fake_download(url: str, dest: Path, expected_size: int | None = None) -> None:
            dest.write_bytes(payload)

        with unittest.mock.patch.object(mod, "download_file", side_effect=fake_download) as dl_mock:
            out = mod.mirror_manifest_to_r2(
                manifest=self._manifest(len(payload)),
                s3=fake_r2,
                mirror_base="https://dl.lven.asia/apps",
                apps_to_mirror={"codex"},
                keep_versions=2,
                doge_s3=fake_doge,
            )

        self.assertEqual(dl_mock.call_count, 1)
        self.assertEqual([k for k, _, _ in fake_r2.uploaded], [self.KEY])
        self.assertEqual([k for k, _, _ in fake_doge.uploaded], [self.KEY])
        art = out["apps"]["codex"]["platforms"]["windows-x64"]
        self.assertEqual(art["url"], f"https://dl.lven.asia/{self.KEY}")

    def test_main_backfills_doge_when_primary_has_desktop_artifact(self) -> None:
        import json
        import os
        import tempfile
        from unittest import mock

        payload = b"fake-codex-msix-payload"
        with tempfile.TemporaryDirectory() as tmp:
            mf_path = Path(tmp) / "manifest.json"
            mf_path.write_text(
                json.dumps(self._manifest(len(payload))),
                encoding="utf-8",
            )

            fake_r2 = FakeS3(existing={self.KEY: {"ContentLength": len(payload)}})
            fake_doge = FakeS3()

            def make_s3(bucket, endpoint_url, region="auto", env_overrides=None, **kwargs):
                return fake_doge if bucket == "doge-bucket" else fake_r2

            def fake_download(url: str, dest: Path, expected_size: int | None = None) -> None:
                dest.write_bytes(payload)

            env_patch = {
                "R2_BUCKET": "r2-bucket",
                "R2_ENDPOINT_URL": "https://r2.example.com",
                "DOGE_ACCESS_KEY": "doge_ak",
                "DOGE_SECRET_KEY": "doge_sk",
                "DOGE_OSS_BUCKET": "tako-oss",
                "MIRROR_APPS_BASE": "https://dl.lven.asia/apps",
            }
            with mock.patch.dict(os.environ, env_patch, clear=False), \
                mock.patch.object(
                    mod,
                    "fetch_dogecloud_s3_credentials",
                    return_value=("doge-bucket", "https://cos.ap-shanghai.myqcloud.com", "ap-shanghai", {}),
                ), \
                mock.patch.object(mod, "S3Client", side_effect=make_s3), \
                mock.patch.object(mod, "download_file", side_effect=fake_download), \
                mock.patch.object(mod, "refresh_dogecloud_cdn_urls") as refresh_mock:
                rc = mod.main(["--manifest", str(mf_path)])

            self.assertEqual(rc, 0)
            doge_keys = [k for k, _, _ in fake_doge.uploaded]
            self.assertIn(self.KEY, doge_keys)
            self.assertIn("tako-switch/manifest.json", doge_keys)
            self.assertEqual(fake_r2.uploaded[0][0], "tako-switch/manifest.json")
            self.assertEqual(len(fake_r2.uploaded), 1)
            updated = json.loads(mf_path.read_text(encoding="utf-8"))
            self.assertEqual(
                updated["apps"]["codex"]["platforms"]["windows-x64"]["url"],
                f"https://dl.lven.asia/{self.KEY}",
            )
            refresh_mock.assert_called_once_with(
                "doge_ak",
                "doge_sk",
                ["https://dl.lven.asia/tako-switch/manifest.json"],
                rtype="url",
            )

    def test_main_fails_fast_when_doge_configured_but_client_unavailable(self) -> None:
        import json
        import os
        import tempfile
        from unittest import mock

        payload = b"fake-codex-msix-payload"
        with tempfile.TemporaryDirectory() as tmp:
            mf_path = Path(tmp) / "manifest.json"
            original = json.dumps(self._manifest(len(payload)))
            mf_path.write_text(original, encoding="utf-8")

            fake_r2 = FakeS3(existing={self.KEY: {"ContentLength": len(payload)}})

            env_patch = {
                "R2_BUCKET": "r2-bucket",
                "R2_ENDPOINT_URL": "https://r2.example.com",
                "DOGE_ACCESS_KEY": "doge_ak",
                "DOGE_SECRET_KEY": "doge_sk",
                "DOGE_OSS_BUCKET": "tako-oss",
                "MIRROR_APPS_BASE": "https://dl.lven.asia/apps",
            }
            with mock.patch.dict(os.environ, env_patch, clear=False), \
                mock.patch.object(
                    mod,
                    "fetch_dogecloud_s3_credentials",
                    side_effect=RuntimeError("tmp_token down"),
                ), \
                mock.patch.object(mod, "S3Client", return_value=fake_r2), \
                mock.patch.object(mod, "download_file") as dl_mock:
                rc = mod.main(["--manifest", str(mf_path)])

            self.assertEqual(rc, 1)
            dl_mock.assert_not_called()
            self.assertEqual(fake_r2.uploaded, [])
            # Manifest must stay untouched (no dl.lven.asia URL published without a verified
            # domestic object).
            self.assertEqual(mf_path.read_text(encoding="utf-8"), original)


class ManifestCdnRefreshTests(unittest.TestCase):
    def test_derive_cdn_origin(self) -> None:
        self.assertEqual(mod.derive_cdn_origin("https://dl.lven.asia/apps"), "https://dl.lven.asia")
        self.assertEqual(mod.derive_cdn_origin("https://cdn.example.com/prefix/"), "https://cdn.example.com")
        self.assertEqual(mod.derive_cdn_origin(""), mod.DEFAULT_CDN_ORIGIN)
        self.assertEqual(mod.derive_cdn_origin(None), mod.DEFAULT_CDN_ORIGIN)

    def test_refresh_dogecloud_manifest_urls_deduplicates_and_submits(self) -> None:
        from unittest import mock

        res_ok = mod._DOGECLOUD_API.CdnRefreshResult(
            ok=True,
            urls=[
                "https://dl.lven.asia/tako-switch/manifest.json",
                "https://dl.lven.asia/tako-switch/agy-cli/manifests/index.json",
            ],
            task_id="URL.TX.123",
            count=2,
            code=200,
        )
        with mock.patch.object(mod, "refresh_dogecloud_cdn_urls", return_value=res_ok) as refresh_mock:
            ok = mod.refresh_dogecloud_manifest_urls(
                "ak",
                "sk",
                [
                    "/tako-switch/manifest.json",
                    "tako-switch/agy-cli/manifests/index.json",
                    "tako-switch/manifest.json",
                    "",
                ],
                mirror_base="https://dl.lven.asia/apps",
            )
        self.assertTrue(ok)
        refresh_mock.assert_called_once_with(
            "ak",
            "sk",
            [
                "https://dl.lven.asia/tako-switch/manifest.json",
                "https://dl.lven.asia/tako-switch/agy-cli/manifests/index.json",
            ],
            rtype="url",
        )

    def test_refresh_dogecloud_manifest_urls_is_best_effort_on_error_and_exception(self) -> None:
        from unittest import mock

        res_fail = mod._DOGECLOUD_API.CdnRefreshResult(
            ok=False,
            urls=["https://dl.lven.asia/tako-switch/manifest.json"],
            error="permission denied",
        )
        with mock.patch.object(mod, "refresh_dogecloud_cdn_urls", return_value=res_fail):
            self.assertFalse(
                mod.refresh_dogecloud_manifest_urls(
                    "ak", "sk", ["tako-switch/manifest.json"], mirror_base="https://dl.lven.asia/apps"
                )
            )
        with mock.patch.object(mod, "refresh_dogecloud_cdn_urls", side_effect=RuntimeError("boom")):
            self.assertFalse(
                mod.refresh_dogecloud_manifest_urls(
                    "ak", "sk", ["tako-switch/manifest.json"], mirror_base="https://dl.lven.asia/apps"
                )
            )
        with mock.patch.object(mod, "refresh_dogecloud_cdn_urls") as unused_mock:
            self.assertFalse(mod.refresh_dogecloud_manifest_urls("", "sk", ["tako-switch/manifest.json"]))
            self.assertFalse(mod.refresh_dogecloud_manifest_urls("ak", "sk", []))
        unused_mock.assert_not_called()

    def test_main_refreshes_agy_cli_manifests_on_doge_sync_best_effort(self) -> None:
        import hashlib
        import json
        import os
        import tempfile
        from unittest import mock

        payload = b"fake-agy-cli-1.6.3"
        sha512 = hashlib.sha512(payload).hexdigest()
        archive_key = "apps/agy-cli/darwin_arm64/1.6.3/cli_mac_arm64.tar.gz"
        official_url = (
            "https://storage.googleapis.com/antigravity-public/antigravity-cli/"
            "1.6.3-6436761342181376/darwin-arm/cli_mac_arm64.tar.gz"
        )

        with tempfile.TemporaryDirectory() as tmp:
            mf_dir = Path(tmp) / "manifests"
            mf_dir.mkdir(parents=True)
            (mf_dir / "darwin_arm64.json").write_text(
                json.dumps(
                    {
                        "version": "1.6.3",
                        "url": official_url,
                        "sha512": sha512,
                        "size": len(payload),
                    }
                ),
                encoding="utf-8",
            )
            (mf_dir / "index.json").write_text(
                json.dumps(
                    {
                        "schemaVersion": 1,
                        "tool": "agy",
                        "version": "1.6.3",
                        "platforms": {
                            "darwin_arm64": {"url": official_url, "sha512": sha512, "size": len(payload)}
                        },
                    }
                ),
                encoding="utf-8",
            )

            fake_r2 = FakeS3(existing={archive_key: {"ContentLength": len(payload)}})
            fake_doge = FakeS3(existing={archive_key: {"ContentLength": len(payload)}})

            def make_s3(bucket, endpoint_url, region="auto", env_overrides=None, **kwargs):
                return fake_doge if bucket == "doge-bucket" else fake_r2

            env_patch = {
                "R2_BUCKET": "r2-bucket",
                "R2_ENDPOINT_URL": "https://r2.example.com",
                "DOGE_ACCESS_KEY": "doge_ak",
                "DOGE_SECRET_KEY": "doge_sk",
                "DOGE_OSS_BUCKET": "tako-oss",
                "MIRROR_APPS_BASE": "https://dl.lven.asia/apps",
            }
            fail_res = mod._DOGECLOUD_API.CdnRefreshResult(
                ok=False,
                urls=[],
                error="simulated refresh failure",
            )
            with mock.patch.dict(os.environ, env_patch, clear=False), \
                mock.patch.object(
                    mod,
                    "fetch_dogecloud_s3_credentials",
                    return_value=("doge-bucket", "https://cos.ap-shanghai.myqcloud.com", "ap-shanghai", {}),
                ), \
                mock.patch.object(mod, "S3Client", side_effect=make_s3), \
                mock.patch.object(mod, "refresh_dogecloud_cdn_urls", return_value=fail_res) as refresh_mock:
                rc = mod.main([
                    "--only-agy-cli",
                    "--agy-cli-manifests-dir",
                    str(mf_dir),
                ])

            # Refresh failure is best-effort and must not fail main().
            self.assertEqual(rc, 0)
            refresh_mock.assert_called_once_with(
                "doge_ak",
                "doge_sk",
                [
                    "https://dl.lven.asia/tako-switch/agy-cli/manifests/darwin_arm64.json",
                    "https://dl.lven.asia/tako-switch/agy-cli/manifests/index.json",
                ],
                rtype="url",
            )

    def test_main_refreshes_desktop_and_agy_cli_manifests_together(self) -> None:
        import json
        import os
        import tempfile
        from unittest import mock

        with tempfile.TemporaryDirectory() as tmp:
            mf_path = Path(tmp) / "manifest.json"
            mf_path.write_text(
                json.dumps(
                    {
                        "schemaVersion": 1,
                        "generatedAt": "2026-12-23T00:00:00Z",
                        "apps": {},
                    }
                ),
                encoding="utf-8",
            )
            agy_dir = Path(tmp) / "agy-manifests"
            agy_dir.mkdir(parents=True)
            (agy_dir / "index.json").write_text(
                json.dumps({"schemaVersion": 1, "tool": "agy", "version": "1.6.3", "platforms": {}}),
                encoding="utf-8",
            )

            fake_r2 = FakeS3()
            fake_doge = FakeS3()

            def make_s3(bucket, endpoint_url, region="auto", env_overrides=None, **kwargs):
                return fake_doge if bucket == "doge-bucket" else fake_r2

            env_patch = {
                "R2_BUCKET": "r2-bucket",
                "R2_ENDPOINT_URL": "https://r2.example.com",
                "DOGE_ACCESS_KEY": "doge_ak",
                "DOGE_SECRET_KEY": "doge_sk",
                "DOGE_OSS_BUCKET": "tako-oss",
                "MIRROR_APPS_BASE": "https://dl.lven.asia/apps",
            }
            ok_res = mod._DOGECLOUD_API.CdnRefreshResult(
                ok=True,
                urls=[],
                task_id="URL.TX.999",
                count=2,
                code=200,
            )
            with mock.patch.dict(os.environ, env_patch, clear=False), \
                mock.patch.object(
                    mod,
                    "fetch_dogecloud_s3_credentials",
                    return_value=("doge-bucket", "https://cos.ap-shanghai.myqcloud.com", "ap-shanghai", {}),
                ), \
                mock.patch.object(mod, "S3Client", side_effect=make_s3), \
                mock.patch.object(mod, "refresh_dogecloud_cdn_urls", return_value=ok_res) as refresh_mock:
                rc = mod.main([
                    "--manifest",
                    str(mf_path),
                    "--agy-cli-manifests-dir",
                    str(agy_dir),
                ])

            self.assertEqual(rc, 0)
            refresh_mock.assert_called_once_with(
                "doge_ak",
                "doge_sk",
                [
                    "https://dl.lven.asia/tako-switch/manifest.json",
                    "https://dl.lven.asia/tako-switch/agy-cli/manifests/index.json",
                ],
                rtype="url",
            )


class SyncManifestWorkflowTests(unittest.TestCase):
    def test_china_oss_mirror_jobs_use_cdn_sync_runner_and_sufficient_timeout(self) -> None:
        workflow_path = (
            Path(__file__).resolve().parent.parent
            / ".github"
            / "workflows"
            / "sync-manifest.yml"
        )
        lines = workflow_path.read_text(encoding="utf-8").splitlines()
        job_runs_on: dict[str, str] = {}
        job_timeouts: dict[str, int] = {}
        job_blocks: dict[str, list[str]] = {}
        current_job: str | None = None
        in_jobs = False
        for line in lines:
            if line == "jobs:":
                in_jobs = True
                continue
            if not in_jobs:
                continue
            if line and not line.startswith(" "):
                break
            if line.startswith("  ") and not line.startswith("    ") and line.rstrip().endswith(":"):
                current_job = line.strip()[:-1]
                job_blocks[current_job] = []
                continue
            if current_job:
                job_blocks[current_job].append(line)
            if current_job and line.startswith("    runs-on:"):
                job_runs_on[current_job] = line.split(":", 1)[1].strip()
            elif current_job and line.startswith("    timeout-minutes:"):
                job_timeouts[current_job] = int(line.split(":", 1)[1].strip())

        expected_runner = "${{ vars.CDN_SYNC_RUNNER || 'tako-cdn-sync' }}"
        expected_timeouts = {
            # Full desktop installers are ~700-800 MiB each and can take ~36 min per macOS
            # package alone; 240m leaves room for all platforms plus manifest commit/sync.
            "mirror-pinned": 240,
            "mirror-canary": 240,
            "mirror-agy-cli": 90,
            "approve-agy-cli": 90,
            "approve-antigravity-desktop": 240,
            "approve-all": 240,
        }
        for job_name, min_timeout in expected_timeouts.items():
            self.assertEqual(
                job_runs_on.get(job_name),
                expected_runner,
                f"job {job_name!r} uploads to China OSS and must run on {expected_runner}",
            )
            timeout = job_timeouts.get(job_name, 0)
            if min_timeout == 240:
                self.assertGreaterEqual(
                    timeout,
                    240,
                    f"job {job_name!r} needs >=240m for full multi-platform R2+COS desktop mirroring",
                )
            else:
                self.assertEqual(
                    timeout,
                    min_timeout,
                    f"job {job_name!r} (agy-cli only) should keep the 90m timeout",
                )
            block = "\n".join(job_blocks.get(job_name, []))
            self.assertIn(
                "python3 scripts/mirror-to-r2.py",
                block,
                f"job {job_name!r} should run the mirror script",
            )
            self.assertIn(
                'PYTHONUNBUFFERED: "1"',
                block,
                f"job {job_name!r} must run the mirror script unbuffered so download/skip/upload logs stream live",
            )


class LineBufferedOutputTests(unittest.TestCase):
    def test_configure_line_buffered_output_reconfigures_streams_and_skips_plain_streams(self) -> None:
        import io
        from unittest import mock

        class FakeStream:
            def __init__(self) -> None:
                self.calls: list[dict] = []

            def reconfigure(self, **kwargs) -> None:
                self.calls.append(kwargs)

        out = FakeStream()
        err = FakeStream()
        with mock.patch.object(sys, "stdout", out), mock.patch.object(sys, "stderr", err):
            mod.configure_line_buffered_output()
        self.assertEqual(out.calls, [{"line_buffering": True}])
        self.assertEqual(err.calls, [{"line_buffering": True}])

        with mock.patch.object(sys, "stdout", io.StringIO()), mock.patch.object(sys, "stderr", io.StringIO()):
            mod.configure_line_buffered_output()

    def test_main_enables_line_buffered_output(self) -> None:
        from unittest import mock

        with mock.patch.object(mod, "configure_line_buffered_output") as configure_mock:
            with self.assertRaises(SystemExit) as ctx:
                mod.main(["--help"])
        self.assertEqual(ctx.exception.code, 0)
        configure_mock.assert_called_once_with()


class DogeCloudStsRefreshTests(unittest.TestCase):
    def _ok_run(self, stdout: str = "{}"):
        import subprocess as sp

        return sp.CompletedProcess(args=[], returncode=0, stdout=stdout, stderr="")

    def test_fetch_dogecloud_s3_credentials_parses_expired_time_and_records_timestamp(self) -> None:
        from unittest import mock

        payload = {
            "code": 200,
            "msg": "OK",
            "data": {
                "Credentials": {
                    "accessKeyId": "sts-ak",
                    "secretAccessKey": "sts-sk",
                    "sessionToken": "sts-token",
                    "expiredTime": "2026-12-29T09:00:00Z",
                },
                "Buckets": [
                    {
                        "name": "tako-oss",
                        "s3Bucket": "doge-bucket",
                        "s3Endpoint": "https://cos.ap-shanghai.myqcloud.com",
                    }
                ],
            },
        }
        meta: dict[str, object] = {}
        with mock.patch.object(mod, "dogecloud_api_request", return_value=payload), \
            mock.patch.object(mod.time, "time", return_value=1_790_000_000.0):
            bucket, endpoint, region, env = mod.fetch_dogecloud_s3_credentials(
                "doge_ak", "doge_sk", "tako-oss", metadata=meta
            )
        self.assertEqual(bucket, "doge-bucket")
        self.assertEqual(endpoint, "https://cos.ap-shanghai.myqcloud.com")
        self.assertEqual(region, "ap-shanghai")
        self.assertEqual(env["AWS_ACCESS_KEY_ID"], "sts-ak")
        self.assertEqual(meta["fetched_at"], 1_790_000_000.0)
        # 2026-12-29T09:00:00Z in epoch seconds
        self.assertEqual(meta["expires_at"], 1_798_534_800.0)

        # Missing ExpiredTime still records fetched_at and leaves expires_at unset.
        payload_no_expiry = {
            "code": 200,
            "msg": "OK",
            "data": {
                "Credentials": {
                    "accessKeyId": "sts-ak",
                    "secretAccessKey": "sts-sk",
                    "sessionToken": "sts-token",
                },
                "Buckets": payload["data"]["Buckets"],
            },
        }
        meta2: dict[str, object] = {}
        with mock.patch.object(mod, "dogecloud_api_request", return_value=payload_no_expiry), \
            mock.patch.object(mod.time, "time", return_value=1_790_000_100.0):
            mod.fetch_dogecloud_s3_credentials("doge_ak", "doge_sk", "tako-oss", metadata=meta2)
        self.assertEqual(meta2["fetched_at"], 1_790_000_100.0)
        self.assertIsNone(meta2["expires_at"])

        # DogeCloud production shape: top-level data.ExpiredAt (unix seconds).
        payload_expired_at = {
            "code": 200,
            "msg": "OK",
            "data": {
                "Credentials": {
                    "accessKeyId": "sts-ak",
                    "secretAccessKey": "sts-sk",
                    "sessionToken": "sts-token",
                },
                "ExpiredAt": 1_798_534_800,
                "Buckets": payload["data"]["Buckets"],
            },
        }
        meta3: dict[str, object] = {}
        with mock.patch.object(mod, "dogecloud_api_request", return_value=payload_expired_at), \
            mock.patch.object(mod.time, "time", return_value=1_790_000_200.0):
            mod.fetch_dogecloud_s3_credentials("doge_ak", "doge_sk", "tako-oss", metadata=meta3)
        self.assertEqual(meta3["fetched_at"], 1_790_000_200.0)
        self.assertEqual(meta3["expires_at"], 1_798_534_800.0)

        # Accepts epoch seconds / milliseconds / invalid values defensively.
        self.assertEqual(mod._parse_dogecloud_expired_time(1_798_534_800), 1_798_534_800.0)
        self.assertEqual(mod._parse_dogecloud_expired_time(1_798_534_800_000), 1_798_534_800.0)
        self.assertIsNone(mod._parse_dogecloud_expired_time("not-a-time"))
        self.assertIsNone(mod._parse_dogecloud_expired_time(None))

    def test_s3client_proactively_refreshes_after_elapsed_threshold(self) -> None:
        from unittest import mock

        now = [1000.0]
        refreshes: list[int] = []

        def refresher():
            refreshes.append(1)
            return mod.CredentialsRefreshResult(
                env_overrides={
                    "AWS_ACCESS_KEY_ID": "fresh-ak",
                    "AWS_SECRET_ACCESS_KEY": "fresh-sk",
                    "AWS_SESSION_TOKEN": "fresh-token",
                },
                expires_at=1_000_000.0 + 7200,
            )

        with mock.patch.object(mod.time, "monotonic", side_effect=lambda: now[0]):
            client = mod.S3Client(
                bucket="b",
                endpoint_url="https://ep.example.com",
                region="auto",
                env_overrides={"AWS_ACCESS_KEY_ID": "stale-ak"},
                credentials_refresher=refresher,
            )
            with mock.patch.object(mod.subprocess, "run", return_value=self._ok_run()) as run_mock:
                now[0] += 600  # well below the 50-minute threshold
                client.head_object("apps/k")
                self.assertEqual(refreshes, [])
                self.assertEqual(run_mock.call_args.kwargs["env"]["AWS_ACCESS_KEY_ID"], "stale-ak")

                now[0] += mod.DOGE_STS_REFRESH_AFTER_SECONDS
                client.head_object("apps/k")
                self.assertEqual(refreshes, [1])
                self.assertEqual(run_mock.call_args.kwargs["env"]["AWS_ACCESS_KEY_ID"], "fresh-ak")
                self.assertEqual(run_mock.call_args.kwargs["env"]["AWS_SESSION_TOKEN"], "fresh-token")

    def test_s3client_proactively_refreshes_when_close_to_expired_time(self) -> None:
        from unittest import mock

        refreshes: list[int] = []

        def refresher():
            refreshes.append(1)
            return {"AWS_ACCESS_KEY_ID": "fresh-ak"}

        with mock.patch.object(mod.time, "monotonic", return_value=100.0), \
            mock.patch.object(mod.time, "time", return_value=2_000_000.0):
            near_expiry = mod.S3Client(
                bucket="b",
                endpoint_url="https://ep.example.com",
                region="auto",
                env_overrides={"AWS_ACCESS_KEY_ID": "stale-ak"},
                credentials_refresher=refresher,
                credentials_expires_at=2_000_000.0 + 5 * 60,
            )
            with mock.patch.object(
                mod.subprocess, "run", return_value=self._ok_run('{"Contents": []}')
            ) as run_mock:
                near_expiry.list_objects("apps/codex/")
            self.assertEqual(refreshes, [1])
            self.assertEqual(run_mock.call_args.kwargs["env"]["AWS_ACCESS_KEY_ID"], "fresh-ak")

            far_from_expiry = mod.S3Client(
                bucket="b",
                endpoint_url="https://ep.example.com",
                region="auto",
                env_overrides={"AWS_ACCESS_KEY_ID": "stale-ak"},
                credentials_refresher=refresher,
                credentials_expires_at=2_000_000.0 + 3600,
            )
            with mock.patch.object(
                mod.subprocess, "run", return_value=self._ok_run('{"Contents": []}')
            ) as run_mock:
                far_from_expiry.list_objects("apps/codex/")
            self.assertEqual(refreshes, [1])
            self.assertEqual(run_mock.call_args.kwargs["env"]["AWS_ACCESS_KEY_ID"], "stale-ak")

    def test_s3client_head_object_refreshes_and_retries_on_invalid_access_key(self) -> None:
        import subprocess as sp
        from unittest import mock

        refreshes: list[int] = []

        def refresher():
            refreshes.append(1)
            return {"AWS_ACCESS_KEY_ID": "fresh-ak", "AWS_SESSION_TOKEN": "fresh-token"}

        expired = sp.CompletedProcess(
            args=[],
            returncode=255,
            stdout="",
            stderr=(
                "An error occurred (InvalidAccessKeyId) when calling the HeadObject operation: "
                "The Access Key Id you provided does not exist in our records."
            ),
        )
        calls: list[dict] = []

        def fake_run(cmd, **kwargs):
            snapshot = dict(kwargs)
            snapshot["env"] = dict(kwargs.get("env") or {})
            calls.append(snapshot)
            return expired if len(calls) == 1 else self._ok_run("{}")

        client = mod.S3Client(
            bucket="b",
            endpoint_url="https://ep.example.com",
            region="auto",
            env_overrides={"AWS_ACCESS_KEY_ID": "stale-ak"},
            credentials_refresher=refresher,
        )
        with mock.patch.object(mod.subprocess, "run", side_effect=fake_run):
            self.assertEqual(client.head_object("apps/k"), {})
        self.assertEqual(len(calls), 2)
        self.assertEqual(refreshes, [1])
        self.assertEqual(calls[0]["env"]["AWS_ACCESS_KEY_ID"], "stale-ak")
        self.assertEqual(calls[1]["env"]["AWS_ACCESS_KEY_ID"], "fresh-ak")

    def test_s3client_upload_file_refreshes_and_retries_on_expired_token(self) -> None:
        import subprocess as sp
        import tempfile
        from unittest import mock

        refreshes: list[int] = []

        def refresher():
            refreshes.append(1)
            return mod.CredentialsRefreshResult(
                env_overrides={"AWS_ACCESS_KEY_ID": "fresh-ak"},
                expires_at=None,
            )

        expired = sp.CompletedProcess(
            args=[],
            returncode=1,
            stdout="",
            stderr=(
                "An error occurred (ExpiredToken) when calling the PutObject operation: "
                "The provided token has expired."
            ),
        )
        calls: list[dict] = []

        def fake_run(cmd, **kwargs):
            snapshot = dict(kwargs)
            snapshot["env"] = dict(kwargs.get("env") or {})
            calls.append(snapshot)
            return expired if len(calls) == 1 else self._ok_run("")

        import io

        with tempfile.TemporaryDirectory() as td:
            f = Path(td) / "x.msix"
            f.write_bytes(b"payload")
            client = mod.S3Client(
                bucket="b",
                endpoint_url="https://ep.example.com",
                region="auto",
                env_overrides={"AWS_ACCESS_KEY_ID": "stale-ak"},
                credentials_refresher=refresher,
            )
            err_buf = io.StringIO()
            with mock.patch.object(mod.subprocess, "run", side_effect=fake_run), \
                mock.patch.object(mod.sys, "stderr", err_buf):
                client.upload_file(f, "apps/x.msix", cache_control="x")
        self.assertEqual(len(calls), 2)
        self.assertEqual(refreshes, [1])
        self.assertEqual(calls[1]["env"]["AWS_ACCESS_KEY_ID"], "fresh-ak")
        # stdout stays inherited so aws s3 cp progress streams live; only stderr is captured.
        self.assertEqual(calls[0].get("stderr"), sp.PIPE)
        self.assertNotIn("capture_output", calls[0])
        self.assertNotIn("stdout", calls[0])
        self.assertIn("ExpiredToken", err_buf.getvalue())

    def test_error_output_text_extracts_timeout_expired_stderr(self) -> None:
        import subprocess as sp

        exc = sp.TimeoutExpired(cmd="aws", timeout=1, stderr=b"ExpiredToken: token expired")
        self.assertIn("ExpiredToken", mod._error_output_text(exc))
        self.assertTrue(mod._is_expired_credentials_error(exc))

    def test_s3client_list_and_delete_refresh_and_retry_on_token_refresh_required(self) -> None:
        import subprocess as sp
        from unittest import mock

        for method_name, ok_stdout in (("list_objects", '{"Contents": []}'), ("delete_object", "")):
            with self.subTest(method=method_name):
                refreshes: list[int] = []

                def refresher():
                    refreshes.append(1)
                    return {"AWS_ACCESS_KEY_ID": "fresh-ak"}

                expired = sp.CompletedProcess(
                    args=[],
                    returncode=1,
                    stdout="",
                    stderr="An error occurred (TokenRefreshRequired) when calling the operation.",
                )
                calls: list[dict] = []

                def fake_run(cmd, **kwargs):
                    snapshot = dict(kwargs)
                    snapshot["env"] = dict(kwargs.get("env") or {})
                    calls.append(snapshot)
                    if len(calls) == 1:
                        if kwargs.get("check"):
                            raise sp.CalledProcessError(1, cmd, output="", stderr=expired.stderr)
                        return expired
                    return self._ok_run(ok_stdout)

                client = mod.S3Client(
                    bucket="b",
                    endpoint_url="https://ep.example.com",
                    region="auto",
                    env_overrides={"AWS_ACCESS_KEY_ID": "stale-ak"},
                    credentials_refresher=refresher,
                )
                with mock.patch.object(mod.subprocess, "run", side_effect=fake_run):
                    if method_name == "list_objects":
                        self.assertEqual(client.list_objects("apps/codex/"), [])
                    else:
                        self.assertIsNone(client.delete_object("apps/k"))
                self.assertEqual(len(calls), 2)
                self.assertEqual(refreshes, [1])
                self.assertEqual(calls[1]["env"]["AWS_ACCESS_KEY_ID"], "fresh-ak")

    def test_main_wires_credentials_refresher_for_doge_sync_and_prefer_doge_paths(self) -> None:
        import json
        import os
        import tempfile
        from unittest import mock

        fetched: list[dict] = []

        def fake_fetch(access_key, secret_key, bucket_name, *, metadata=None):
            fetched.append({"access_key": access_key, "bucket_name": bucket_name})
            if metadata is not None:
                metadata["fetched_at"] = 1_790_000_000.0
                metadata["expires_at"] = 1_790_007_200.0
            return (
                "doge-bucket",
                "https://cos.ap-shanghai.myqcloud.com",
                "ap-shanghai",
                {"AWS_ACCESS_KEY_ID": f"sts-{len(fetched)}"},
            )

        with tempfile.TemporaryDirectory() as tmp:
            mf_path = Path(tmp) / "manifest.json"
            mf_path.write_text(
                json.dumps({"schemaVersion": 1, "generatedAt": "2026-12-29T00:00:00Z", "apps": {}}),
                encoding="utf-8",
            )
            r2_env = {
                "R2_BUCKET": "r2-bucket",
                "R2_ENDPOINT_URL": "https://r2.example.com",
                "DOGE_ACCESS_KEY": "doge_ak",
                "DOGE_SECRET_KEY": "doge_sk",
                "DOGE_OSS_BUCKET": "tako-oss",
            }
            created: list[dict] = []

            def make_s3(**kwargs):
                created.append(kwargs)
                return FakeS3()

            with mock.patch.dict(os.environ, r2_env, clear=False), \
                mock.patch.object(mod, "fetch_dogecloud_s3_credentials", side_effect=fake_fetch), \
                mock.patch.object(mod, "S3Client", side_effect=make_s3), \
                mock.patch.object(mod, "refresh_dogecloud_cdn_urls") as refresh_mock:
                rc = mod.main(["--manifest", str(mf_path)])
                self.assertEqual(rc, 0)
                self.assertEqual(len(created), 2)
                primary_kwargs, doge_kwargs = created[0], created[1]
                self.assertIsNone(primary_kwargs["credentials_refresher"])
                self.assertIsNotNone(doge_kwargs["credentials_refresher"])
                self.assertEqual(doge_kwargs["credentials_expires_at"], 1_790_007_200.0)
                # Refresher re-exchanges STS credentials on demand.
                refreshed = doge_kwargs["credentials_refresher"]()
            self.assertEqual(refresh_mock.call_count, 1)
            self.assertEqual(refreshed.env_overrides["AWS_ACCESS_KEY_ID"], "sts-2")
            self.assertEqual(refreshed.expires_at, 1_790_007_200.0)
            self.assertEqual(len(fetched), 2)

        with tempfile.TemporaryDirectory() as tmp:
            mf_path = Path(tmp) / "manifest.json"
            mf_path.write_text(
                json.dumps({"schemaVersion": 1, "generatedAt": "2026-12-29T00:00:00Z", "apps": {}}),
                encoding="utf-8",
            )
            doge_only_env = {
                "R2_BUCKET": "",
                "R2_ENDPOINT_URL": "",
                "DOGE_ACCESS_KEY": "doge_ak",
                "DOGE_SECRET_KEY": "doge_sk",
                "DOGE_OSS_BUCKET": "tako-oss",
            }
            created = []

            def make_s3(**kwargs):
                created.append(kwargs)
                return FakeS3()

            with mock.patch.dict(os.environ, doge_only_env, clear=False), \
                mock.patch.object(mod, "fetch_dogecloud_s3_credentials", side_effect=fake_fetch), \
                mock.patch.object(mod, "S3Client", side_effect=make_s3), \
                mock.patch.object(mod, "refresh_dogecloud_cdn_urls") as refresh_mock:
                rc = mod.main(["--manifest", str(mf_path)])
                self.assertEqual(rc, 0)
                self.assertEqual(len(created), 1)
                self.assertIsNotNone(created[0]["credentials_refresher"])
                self.assertEqual(created[0]["credentials_expires_at"], 1_790_007_200.0)
                self.assertIsInstance(
                    created[0]["credentials_refresher"](), mod.CredentialsRefreshResult
                )


class PinnedManifestConsistencyTests(unittest.TestCase):
    def _load_manifests(self):
        import json

        root = Path(__file__).resolve().parent.parent
        pinned = json.loads((root / "manifest" / "pinned-versions.json").read_text(encoding="utf-8"))
        manifest = json.loads((root / "manifest" / "manifest.json").read_text(encoding="utf-8"))
        return pinned, manifest

    def test_pinned_and_manifest_platform_metadata_stay_aligned(self) -> None:
        pinned, manifest = self._load_manifests()
        pinned_apps = pinned.get("apps") or {}
        manifest_apps = manifest.get("apps") or {}
        checked = 0
        for app_id, m_entry in manifest_apps.items():
            p_entry = pinned_apps.get(app_id)
            self.assertIsNotNone(p_entry, f"{app_id} missing from pinned-versions.json")
            p_plats = p_entry.get("platforms") or {}
            m_plats = m_entry.get("platforms") or {}
            self.assertEqual(
                set(p_plats.keys()),
                set(m_plats.keys()),
                f"{app_id} platform set drifted between pinned-versions.json and manifest.json",
            )
            for plat, m_art in m_plats.items():
                p_art = p_plats[plat]
                self.assertEqual(
                    m_art.get("version"),
                    p_art.get("version"),
                    f"{app_id}/{plat} version drifted between pinned and rendered manifest",
                )
                self.assertEqual(
                    m_art.get("size"),
                    p_art.get("size"),
                    f"{app_id}/{plat} size drifted between pinned and rendered manifest",
                )
                if p_art.get("sha256"):
                    self.assertEqual(
                        str(m_art.get("sha256") or "").lower(),
                        str(p_art["sha256"]).lower(),
                        f"{app_id}/{plat} sha256 drifted between pinned and rendered manifest",
                    )
                checked += 1
        self.assertGreater(checked, 0)
        self.assertIn("codex", manifest_apps)

    def test_mirror_manifest_skips_all_artifacts_when_remote_sizes_match(self) -> None:
        import json
        from unittest import mock

        _, manifest = self._load_manifests()
        apps_to_mirror = {
            app_id for app_id in mod.DEFAULT_MIRROR_APPS if app_id in (manifest.get("apps") or {})
        }
        existing: dict[str, dict] = {}
        for app_id in apps_to_mirror:
            m_entry = manifest["apps"][app_id]
            for plat, art in (m_entry.get("platforms") or {}).items():
                official_url = str(art.get("fallbackUrl") or art.get("url") or "").strip()
                version = str(art.get("version") or m_entry.get("version") or "").strip()
                if not official_url or not version:
                    continue
                key = mod.build_object_key(
                    mod.DEFAULT_KEY_PREFIX, app_id, plat, version, official_url
                )
                size = art.get("size")
                existing[key] = {
                    "ContentLength": size if isinstance(size, int) and not isinstance(size, bool) else 1
                }
        self.assertTrue(existing)
        fake_r2 = FakeS3(existing=dict(existing))
        fake_doge = FakeS3(existing=dict(existing))
        with mock.patch.object(mod, "download_file") as dl_mock:
            mod.mirror_manifest_to_r2(
                manifest=json.loads(json.dumps(manifest)),
                s3=fake_r2,
                mirror_base="https://dl.lven.asia/apps",
                apps_to_mirror=apps_to_mirror,
                keep_versions=mod.DEFAULT_KEEP_VERSIONS,
                doge_s3=fake_doge,
            )
        dl_mock.assert_not_called()
        self.assertEqual(fake_r2.uploaded, [])
        self.assertEqual(fake_doge.uploaded, [])

if __name__ == "__main__":
    unittest.main()
