from __future__ import annotations

import hashlib
import hmac
import importlib.util
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock
import urllib.error
import urllib.parse

SPEC = importlib.util.spec_from_file_location(
    "sync_release_cdn",
    Path(__file__).resolve().parent / "sync-release-cdn.py",
)
assert SPEC and SPEC.loader
mod = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = mod
SPEC.loader.exec_module(mod)


class FakeHeaders(dict):
    def get(self, key: str, default=None):
        lower = key.lower()
        for k, v in self.items():
            if k.lower() == lower:
                return v
        return default


class FakeResp:
    def __init__(self, status: int = 200, body: bytes | str = b"", headers: dict[str, str] | None = None):
        self.status = status
        self._body = body.encode("utf-8") if isinstance(body, str) else body
        self.headers = FakeHeaders(headers or {})

    def read(self, n: int = -1) -> bytes:
        return self._body if n < 0 else self._body[:n]

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


class FakeS3:
    def __init__(self, bucket: str = "bucket-x"):
        self.bucket = bucket
        self.uploaded: list[tuple[str, str, str | None]] = []
        self.heads: dict[str, dict] = {}
        self.fail_on: set[str] = set()

    def head_object(self, key: str) -> dict | None:
        return self.heads.get(key)

    def upload_file(self, local_path: Path, key: str, *, cache_control: str, content_type=None, metadata=None) -> None:
        if key in self.fail_on:
            raise RuntimeError(f"boom {key}")
        self.uploaded.append((key, cache_control, content_type))


def make_release_dir(tmp: Path, names: list[str]) -> Path:
    d = tmp / "release-files"
    d.mkdir()
    for name in names:
        (d / name).write_text("blob-" + name, encoding="utf-8")
    return d


def write_latest_cn(tmp: Path, urls: list[str], *, version: str = "2.2.7") -> Path:
    p = tmp / "latest-cn.json"
    platforms = {f"plat-{i}": {"signature": "sig", "url": u} for i, u in enumerate(urls)}
    p.write_text(
        json.dumps({"version": version, "notes": "n", "pub_date": "t", "platforms": platforms}),
        encoding="utf-8",
    )
    return p


class SyncReleaseCdnTests(unittest.TestCase):
    def test_iter_release_files_excludes_latest_json(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            d = make_release_dir(
                Path(td), ["a.dmg", "b.exe", "SHA256SUMS.txt", "latest.json", "x.sig"]
            )
            names = [p.name for p in mod.iter_release_files(d)]
            self.assertEqual(names, ["SHA256SUMS.txt", "a.dmg", "b.exe", "x.sig"])

    def test_iter_release_files_requires_nonempty(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            d = make_release_dir(Path(td), ["latest.json"])
            with self.assertRaises(RuntimeError):
                mod.iter_release_files(d)

    def test_sync_release_to_bucket_keys_and_cache(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            d = make_release_dir(tmp, ["latest.json", "app.dmg", "SHA256SUMS.txt"])
            files = mod.iter_release_files(d)
            latest = write_latest_cn(tmp, ["https://dl.lven.asia/tako-switch/releases/v9.9.9/app.dmg"])
            fake = FakeS3("mybucket")
            keys = mod.sync_release_to_bucket(fake, tag="v9.9.9", files=files, latest_cn=latest)
            # Binaries land before per-version latest-cn.json and root latest.json so clients never see 404 artifacts.
            self.assertEqual(
                keys,
                [
                    "tako-switch/releases/v9.9.9/SHA256SUMS.txt",
                    "tako-switch/releases/v9.9.9/app.dmg",
                    "tako-switch/releases/v9.9.9/latest-cn.json",
                    "tako-switch/latest.json",
                ],
            )
            by_key = {k: (cc, ct) for k, cc, ct in fake.uploaded}
            self.assertEqual(by_key["tako-switch/releases/v9.9.9/app.dmg"], (mod.BINARY_CACHE_CONTROL, None))
            self.assertEqual(
                by_key["tako-switch/releases/v9.9.9/latest-cn.json"],
                (mod.LATEST_CACHE_CONTROL, mod.LATEST_CONTENT_TYPE),
            )
            self.assertEqual(
                by_key["tako-switch/latest.json"],
                (mod.LATEST_CACHE_CONTROL, mod.LATEST_CONTENT_TYPE),
            )

    def test_sync_release_to_bucket_skips_existing_binary(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            d = make_release_dir(tmp, ["app.dmg"])
            files = mod.iter_release_files(d)
            latest = write_latest_cn(tmp, ["https://dl.lven.asia/tako-switch/releases/v9.9.9/app.dmg"])
            fake = FakeS3("mybucket")
            key = "tako-switch/releases/v9.9.9/app.dmg"
            fake.heads[key] = {"ContentLength": len("blob-app.dmg")}
            keys = mod.sync_release_to_bucket(fake, tag="v9.9.9", files=files, latest_cn=latest)
            self.assertEqual(keys, [key, "tako-switch/releases/v9.9.9/latest-cn.json", "tako-switch/latest.json"])
            self.assertEqual(
                [k for k, _, _ in fake.uploaded],
                ["tako-switch/releases/v9.9.9/latest-cn.json", "tako-switch/latest.json"],
            )

    def test_sync_release_to_bucket_optional_binary_warns(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            d = make_release_dir(tmp, ["app.dmg", "app2.dmg"])
            files = mod.iter_release_files(d)
            latest = write_latest_cn(tmp, ["https://dl.lven.asia/tako-switch/releases/v9.9.9/app.dmg"])
            fake = FakeS3("mybucket")
            fake.fail_on.add("tako-switch/releases/v9.9.9/app.dmg")
            keys = mod.sync_release_to_bucket(
                fake, tag="v9.9.9", files=files, latest_cn=latest, binary_optional=True
            )
            self.assertEqual(
                keys,
                [
                    "tako-switch/releases/v9.9.9/app2.dmg",
                    "tako-switch/releases/v9.9.9/latest-cn.json",
                    "tako-switch/latest.json",
                ],
            )

    def test_sync_release_to_bucket_binary_failure_raises(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            d = make_release_dir(tmp, ["app.dmg"])
            files = mod.iter_release_files(d)
            latest = write_latest_cn(tmp, ["https://dl.lven.asia/tako-switch/releases/v9.9.9/app.dmg"])
            fake = FakeS3("mybucket")
            fake.fail_on.add("tako-switch/releases/v9.9.9/app.dmg")
            with self.assertRaises(RuntimeError):
                mod.sync_release_to_bucket(fake, tag="v9.9.9", files=files, latest_cn=latest)
            # Pointer must not be published when a required binary fails to upload.
            self.assertEqual(fake.uploaded, [])

    def test_verify_platform_urls_retries_then_succeeds(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            latest = write_latest_cn(
                Path(td), ["https://dl.lven.asia/tako-switch/releases/v1/a", "https://dl.lven.asia/tako-switch/releases/v1/b"]
            )
            statuses = iter([404, 200, 200])  # a:404,b:200 on pass1; a:200 on pass2
            methods: list[str] = []

            def opener(req, timeout=None):
                methods.append(req.get_method())
                status = next(statuses)
                if status != 200:
                    raise OSError(f"HTTP {status}")
                return FakeResp(200)

            urls = mod.verify_platform_urls(latest, retries=3, delay=0, opener=opener)
            self.assertEqual(len(urls), 2)
            self.assertEqual(methods, ["HEAD", "HEAD", "HEAD"])  # retry only re-checks failing urls

    def test_verify_platform_urls_raises_after_retries(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            latest = write_latest_cn(Path(td), ["https://dl.lven.asia/x/never"])

            def opener(req, timeout=None):
                raise OSError("HTTP 404")

            with self.assertRaises(RuntimeError):
                mod.verify_platform_urls(latest, retries=2, delay=0, opener=opener)

    def test_verify_platform_urls_requires_platforms(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            p = Path(td) / "latest-cn.json"
            p.write_text(json.dumps({"version": "1", "platforms": {}}), encoding="utf-8")
            with self.assertRaises(RuntimeError):
                mod.verify_platform_urls(p, retries=1, delay=0)

    def test_build_targets_require_missing_doge_fails(self) -> None:
        mirror = mod.load_mirror_module()
        env = {
            "DOGE_ACCESS_KEY": "",
            "DOGE_SECRET_KEY": "",
            "DOGE_OSS_BUCKET": "",
            "R2_BUCKET": "",
            "R2_ENDPOINT_URL": "",
        }
        with mock.patch.dict("os.environ", env, clear=False):
            with self.assertRaises(RuntimeError):
                mod.build_targets(mirror, {"doge"})

    def test_build_targets_none_configured_returns_empty(self) -> None:
        mirror = mod.load_mirror_module()
        env = {
            "DOGE_ACCESS_KEY": "",
            "DOGE_SECRET_KEY": "",
            "DOGE_OSS_BUCKET": "",
            "R2_BUCKET": "",
            "R2_ENDPOINT_URL": "",
        }
        with mock.patch.dict("os.environ", env, clear=False):
            self.assertEqual(mod.build_targets(mirror, set()), [])

    def test_main_exits_zero_when_nothing_configured(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            make_release_dir(tmp, ["a.dmg"])
            write_latest_cn(tmp, ["https://dl.lven.asia/x"])
            env = {
                "DOGE_ACCESS_KEY": "",
                "DOGE_SECRET_KEY": "",
                "DOGE_OSS_BUCKET": "",
                "R2_BUCKET": "",
                "R2_ENDPOINT_URL": "",
            }
            with mock.patch.dict("os.environ", env, clear=False):
                rc = mod.main(
                    ["--tag", "v0.0.0", "--release-dir", str(tmp / "release-files"), "--latest-cn", str(tmp / "latest-cn.json")]
                )
            self.assertEqual(rc, 0)

    def test_s3client_writes_multipart_tuning_for_cos(self) -> None:
        mirror = mod.load_mirror_module()
        s3 = mirror.S3Client(
            bucket="b",
            endpoint_url="https://cos.ap-shanghai.myqcloud.com",
            region="ap-shanghai",
            multipart_threshold_mb=64,
            max_concurrency=1,
        )
        cfg = Path(s3.env["AWS_CONFIG_FILE"]).read_text(encoding="utf-8")
        self.assertIn("multipart_threshold = 64MB", cfg)
        self.assertIn("max_concurrent_requests = 1", cfg)
        self.assertIn("multipart_chunksize = 5MB", cfg)

    def test_derive_latest_cdn_url_uses_override_then_platforms_then_default(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            latest = write_latest_cn(tmp, ["https://cdn.example.com/tako-switch/releases/v2.4.27/app.dmg"])
            self.assertEqual(
                mod.derive_latest_cdn_url(latest, "https://override.example.com/custom/latest.json"),
                "https://override.example.com/custom/latest.json",
            )
            self.assertEqual(
                mod.derive_latest_cdn_url(latest),
                "https://cdn.example.com/tako-switch/latest.json",
            )
            self.assertEqual(
                mod.derive_latest_cdn_url(tmp / "missing.json"),
                mod.DEFAULT_LATEST_CDN_URL,
            )

    def test_refresh_dogecloud_cdn_urls_submits_signed_form_request(self) -> None:
        captured: list[tuple[object, float | None]] = []

        def fake_opener(req, timeout=None):
            captured.append((req, timeout))
            return FakeResp(
                200,
                json.dumps({
                    "code": 200,
                    "msg": "OK",
                    "data": {"count": 1, "task_id": "REFRESH.TX.123456"},
                }),
            )

        res = mod.refresh_dogecloud_cdn_urls(
            "ak_demo",
            "sk_demo",
            ["https://dl.lven.asia/tako-switch/latest.json"],
            opener=fake_opener,
        )
        self.assertTrue(res.ok)
        self.assertEqual(res.task_id, "REFRESH.TX.123456")
        self.assertEqual(res.count, 1)
        self.assertFalse(res.permission_issue)

        req, _ = captured[0]
        expected_body = urllib.parse.urlencode({
            "rtype": "url",
            "urls": '["https://dl.lven.asia/tako-switch/latest.json"]',
        })
        expected_sig = hmac.new(
            b"sk_demo",
            f"/cdn/refresh/add.json\n{expected_body}".encode("utf-8"),
            hashlib.sha1,
        ).hexdigest()
        self.assertEqual(req.full_url, "https://api.dogecloud.com/cdn/refresh/add.json")
        self.assertEqual(req.get_method(), "POST")
        self.assertEqual(req.get_header("Content-type"), "application/x-www-form-urlencoded")
        self.assertEqual(req.get_header("Authorization"), f"TOKEN ak_demo:{expected_sig}")
        self.assertEqual(req.data, expected_body.encode("utf-8"))

    def test_refresh_dogecloud_cdn_urls_diagnoses_permission_denied(self) -> None:
        def api_denied_opener(req, timeout=None):
            return FakeResp(
                200,
                json.dumps({
                    "code": 403,
                    "err_code": "ERROR_PERMISSION_DENIED",
                    "msg": "子账号无权执行 CDN 刷新操作",
                }),
            )

        res = mod.refresh_dogecloud_cdn_urls(
            "ak_demo",
            "sk_demo",
            ["https://dl.lven.asia/tako-switch/latest.json"],
            opener=api_denied_opener,
        )
        self.assertFalse(res.ok)
        self.assertTrue(res.permission_issue)
        self.assertEqual(res.code, 403)
        self.assertEqual(res.err_code, "ERROR_PERMISSION_DENIED")
        self.assertIn("DOGE_ACCESS_KEY/DOGE_SECRET_KEY", res.error or "")

        def http_401_opener(req, timeout=None):
            raise urllib.error.HTTPError(
                req.full_url,
                401,
                "Unauthorized",
                hdrs={},
                fp=io.BytesIO(
                    json.dumps({
                        "code": 401,
                        "err_code": "ERROR_UNAUTHORIZED",
                        "msg": "invalid token",
                    }).encode("utf-8")
                ),
            )

        res_http = mod.refresh_dogecloud_cdn_urls(
            "ak_demo",
            "sk_demo",
            ["https://dl.lven.asia/tako-switch/latest.json"],
            opener=http_401_opener,
        )
        self.assertFalse(res_http.ok)
        self.assertTrue(res_http.permission_issue)
        self.assertEqual(res_http.code, 401)
        self.assertEqual(res_http.err_code, "ERROR_UNAUTHORIZED")
        self.assertIn("CDN refresh permissions", res_http.error or "")

    def test_refresh_dogecloud_cdn_urls_handles_generic_api_and_network_errors(self) -> None:
        with self.assertRaises(ValueError):
            mod.refresh_dogecloud_cdn_urls("ak", "sk", ["  "])

        def api_err_opener(req, timeout=None):
            return FakeResp(200, json.dumps({"code": 500, "msg": "daily quota exceeded"}))

        res_api = mod.refresh_dogecloud_cdn_urls(
            "ak",
            "sk",
            ["https://dl.lven.asia/tako-switch/latest.json"],
            opener=api_err_opener,
        )
        self.assertFalse(res_api.ok)
        self.assertFalse(res_api.permission_issue)
        self.assertIn("daily quota exceeded", res_api.error or "")

        def net_err_opener(req, timeout=None):
            raise OSError("connection timed out")

        res_net = mod.refresh_dogecloud_cdn_urls(
            "ak",
            "sk",
            ["https://dl.lven.asia/tako-switch/latest.json"],
            opener=net_err_opener,
        )
        self.assertFalse(res_net.ok)
        self.assertFalse(res_net.permission_issue)
        self.assertIn("connection timed out", res_net.error or "")

        # Non-object JSON response and boolean count handling.
        res_list = mod.refresh_dogecloud_cdn_urls(
            "ak",
            "sk",
            ["https://dl.lven.asia/tako-switch/latest.json"],
            opener=lambda req, timeout=None: FakeResp(200, "[]"),
        )
        self.assertFalse(res_list.ok)
        self.assertIn("non-object JSON", res_list.error or "")

        res_bool_count = mod.refresh_dogecloud_cdn_urls(
            "ak",
            "sk",
            ["https://dl.lven.asia/tako-switch/latest.json"],
            opener=lambda req, timeout=None: FakeResp(
                200, json.dumps({"code": 200, "msg": "OK", "data": {"task_id": "T1", "count": True}})
            ),
        )
        self.assertTrue(res_bool_count.ok)
        self.assertIsNone(res_bool_count.count)

    def test_query_dogecloud_refresh_task_parses_task_and_handles_errors(self) -> None:
        captured: list[object] = []

        def ok_opener(req, timeout=None):
            captured.append(req)
            return FakeResp(
                200,
                json.dumps({
                    "code": 200,
                    "msg": "OK",
                    "data": {
                        "count": 1,
                        "tasks": [
                            {
                                "rtype": "url",
                                "url": "https://dl.lven.asia/tako-switch/latest.json",
                                "status": "done",
                                "percent": 100,
                            }
                        ],
                    },
                }),
            )

        task = mod.query_dogecloud_refresh_task(
            "ak_demo", "sk_demo", "REFRESH.TX.999", opener=ok_opener
        )
        self.assertIsNotNone(task)
        assert task is not None
        self.assertEqual(task["status"], "done")
        self.assertEqual(task["percent"], 100)
        req = captured[0]
        expected_sig = hmac.new(
            b"sk_demo",
            b"/cdn/refresh/query.json?id=REFRESH.TX.999\n",
            hashlib.sha1,
        ).hexdigest()
        self.assertEqual(req.full_url, "https://api.dogecloud.com/cdn/refresh/query.json?id=REFRESH.TX.999")
        self.assertEqual(req.get_method(), "GET")
        self.assertEqual(req.get_header("Authorization"), f"TOKEN ak_demo:{expected_sig}")

        self.assertIsNone(mod.query_dogecloud_refresh_task("ak", "sk", "", opener=ok_opener))
        self.assertIsNone(
            mod.query_dogecloud_refresh_task(
                "ak",
                "sk",
                "REFRESH.TX.1",
                opener=lambda req, timeout=None: FakeResp(200, json.dumps({"code": 500, "msg": "err"})),
            )
        )
        self.assertIsNone(
            mod.query_dogecloud_refresh_task(
                "ak",
                "sk",
                "REFRESH.TX.1",
                opener=lambda req, timeout=None: (_ for _ in ()).throw(OSError("network down")),
            )
        )
        self.assertIsNone(
            mod.query_dogecloud_refresh_task(
                "ak",
                "sk",
                "REFRESH.TX.1",
                opener=lambda req, timeout=None: FakeResp(200, "[]"),
            )
        )

    def test_verify_latest_json_succeeds_when_origin_and_edge_fresh(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            url = "https://dl.lven.asia/tako-switch/releases/v2.4.27/app.dmg"
            latest = write_latest_cn(Path(td), [url], version="2.4.27")
            expected_body = latest.read_text(encoding="utf-8")
            seen_urls: list[str] = []

            def opener(req, timeout=None):
                seen_urls.append(req.full_url)
                self.assertEqual(req.get_header("Cache-control"), "no-cache")
                return FakeResp(
                    200,
                    expected_body,
                    headers={"x-cache-lookup": "Cache Miss", "last-modified": "Wed, 23 Dec 2026 04:54:41 GMT"},
                )

            res = mod.verify_latest_json(latest, retries=2, delay=0, opener=opener)
            self.assertTrue(res.edge_fresh)
            self.assertEqual(res.origin_version, "2.4.27")
            self.assertEqual(res.edge_version, "2.4.27")
            self.assertEqual(res.edge_url, "https://dl.lven.asia/tako-switch/latest.json")
            self.assertIn("?cb=", seen_urls[0])
            self.assertEqual(seen_urls[1], "https://dl.lven.asia/tako-switch/latest.json")

    def test_verify_latest_json_retries_until_edge_catches_up_with_refresh_status(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            url = "https://dl.lven.asia/tako-switch/releases/v2.4.27/app.dmg"
            latest = write_latest_cn(Path(td), [url], version="2.4.27")
            fresh_body = latest.read_text(encoding="utf-8")
            stale_body = json.dumps({
                "version": "2.4.26",
                "platforms": {"plat-0": {"signature": "sig", "url": "https://dl.lven.asia/tako-switch/releases/v2.4.26/app.dmg"}},
            })
            edge_calls = {"n": 0}

            def opener(req, timeout=None):
                if "?cb=" in req.full_url:
                    return FakeResp(200, fresh_body, headers={"x-cache-lookup": "Cache Miss"})
                edge_calls["n"] += 1
                if edge_calls["n"] == 1:
                    return FakeResp(200, stale_body, headers={"x-cache-lookup": "Cache Hit"})
                return FakeResp(200, fresh_body, headers={"x-cache-lookup": "Cache Refresh Hit"})

            res = mod.verify_latest_json(
                latest,
                retries=3,
                delay=0,
                opener=opener,
                refresh_status_fn=lambda: {"status": "process", "percent": 50},
            )
            self.assertTrue(res.edge_fresh)
            self.assertEqual(edge_calls["n"], 2)
            self.assertEqual(res.refresh_status, "process")
            self.assertEqual(res.refresh_percent, 50)
            self.assertEqual(res.edge_headers.get("x-cache-lookup"), "Cache Refresh Hit")

    def test_verify_latest_json_warns_when_edge_stale_and_fails_when_strict(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            url = "https://dl.lven.asia/tako-switch/releases/v2.4.27/app.dmg"
            latest = write_latest_cn(Path(td), [url], version="2.4.27")
            fresh_body = latest.read_text(encoding="utf-8")
            stale_body = json.dumps({
                "version": "2.4.26",
                "platforms": {"plat-0": {"signature": "sig", "url": "https://dl.lven.asia/tako-switch/releases/v2.4.26/app.dmg"}},
            })

            def opener(req, timeout=None):
                if "?cb=" in req.full_url:
                    return FakeResp(200, fresh_body, headers={"x-cache-lookup": "Cache Miss"})
                return FakeResp(200, stale_body, headers={"x-cache-lookup": "Cache Hit"})

            stdout_buf = io.StringIO()
            with mock.patch.dict("os.environ", {"GITHUB_ACTIONS": "true"}, clear=False):
                with mock.patch("sys.stdout", stdout_buf):
                    res = mod.verify_latest_json(
                        latest,
                        retries=2,
                        delay=0,
                        opener=opener,
                        refresh_status_fn=lambda: {"status": "process", "percent": 20},
                        strict_edge=False,
                    )
            self.assertFalse(res.edge_fresh)
            self.assertEqual(res.origin_version, "2.4.27")
            self.assertEqual(res.edge_version, "2.4.26")
            self.assertIn("::warning::", stdout_buf.getvalue())
            self.assertIn("refresh_task=process (20%)", stdout_buf.getvalue())

            with self.assertRaises(RuntimeError):
                mod.verify_latest_json(latest, retries=1, delay=0, opener=opener, strict_edge=True)

    def test_verify_latest_json_raises_when_origin_stale_or_platform_mismatch(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            url = "https://dl.lven.asia/tako-switch/releases/v2.4.27/app.dmg"
            latest = write_latest_cn(Path(td), [url], version="2.4.27")

            stale_body = json.dumps({
                "version": "2.4.26",
                "platforms": {"plat-0": {"signature": "sig", "url": url}},
            })
            with self.assertRaises(RuntimeError):
                mod.verify_latest_json(
                    latest,
                    retries=1,
                    delay=0,
                    opener=lambda req, timeout=None: FakeResp(200, stale_body),
                )

            wrong_url_body = json.dumps({
                "version": "2.4.27",
                "platforms": {"plat-0": {"signature": "sig", "url": "https://github.com/wrong/app.dmg"}},
            })
            with self.assertRaises(RuntimeError):
                mod.verify_latest_json(
                    latest,
                    retries=1,
                    delay=0,
                    opener=lambda req, timeout=None: FakeResp(200, wrong_url_body),
                )

            # Malformed platforms payloads must return False instead of crashing with AttributeError.
            malformed_list_platforms = json.dumps({"version": "2.4.27", "platforms": []})
            with self.assertRaises(RuntimeError):
                mod.verify_latest_json(
                    latest,
                    retries=1,
                    delay=0,
                    opener=lambda req, timeout=None: FakeResp(200, malformed_list_platforms),
                )

            malformed_entry = json.dumps({"version": "2.4.27", "platforms": {"plat-0": "not-a-dict"}})
            with self.assertRaises(RuntimeError):
                mod.verify_latest_json(
                    latest,
                    retries=1,
                    delay=0,
                    opener=lambda req, timeout=None: FakeResp(200, malformed_entry),
                )

            # Empty platforms in local latest-cn.json must fail loudly.
            empty_latest = Path(td) / "empty-latest.json"
            empty_latest.write_text(json.dumps({"version": "2.4.27", "platforms": {}}), encoding="utf-8")
            with self.assertRaises(RuntimeError):
                mod.verify_latest_json(empty_latest, retries=1, delay=0)

    def test_main_runs_dogecloud_refresh_and_verify_after_upload(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            make_release_dir(tmp, ["app.dmg"])
            latest = write_latest_cn(
                tmp,
                ["https://dl.lven.asia/tako-switch/releases/v2.4.27/app.dmg"],
                version="2.4.27",
            )
            fake_s3 = FakeS3("doge-bucket")
            events: list[str] = []

            def fake_refresh(ak, sk, urls, *, rtype="url", **kwargs):
                # Must happen AFTER latest.json was uploaded to DogeCloud OSS.
                self.assertIn("tako-switch/latest.json", [k for k, _, _ in fake_s3.uploaded])
                events.append(f"refresh:{rtype}:{urls}")
                return mod.CdnRefreshResult(ok=True, urls=urls, task_id="REFRESH.TX.1", count=1, code=200)

            def fake_verify_platforms(path, **kwargs):
                events.append("verify_platforms")
                return ["https://dl.lven.asia/tako-switch/releases/v2.4.27/app.dmg"]

            def fake_verify_latest(path, **kwargs):
                events.append(f"verify_latest:{kwargs.get('latest_url')}:{kwargs.get('refresh_status_fn') is not None}")
                return mod.LatestVerifyResult(
                    expected_version="2.4.27",
                    origin_url="https://dl.lven.asia/tako-switch/latest.json?cb=1",
                    origin_version="2.4.27",
                    edge_url="https://dl.lven.asia/tako-switch/latest.json",
                    edge_version="2.4.27",
                    edge_fresh=True,
                )

            env = {
                "DOGE_ACCESS_KEY": "ak_test",
                "DOGE_SECRET_KEY": "sk_test",
                "DOGE_OSS_BUCKET": "doge-bucket",
                "R2_BUCKET": "",
                "R2_ENDPOINT_URL": "",
            }
            with mock.patch.dict("os.environ", env, clear=False):
                with mock.patch.object(mod, "build_targets", return_value=[("dogecloud", fake_s3)]):
                    with mock.patch.object(mod, "refresh_dogecloud_cdn_urls", side_effect=fake_refresh):
                        with mock.patch.object(mod, "verify_platform_urls", side_effect=fake_verify_platforms):
                            with mock.patch.object(mod, "verify_latest_json", side_effect=fake_verify_latest):
                                rc = mod.main([
                                    "--tag", "v2.4.27",
                                    "--release-dir", str(tmp / "release-files"),
                                    "--latest-cn", str(latest),
                                    "--verify",
                                ])
            self.assertEqual(rc, 0)
            self.assertEqual(
                events,
                [
                    "refresh:url:['https://dl.lven.asia/tako-switch/latest.json', 'https://dl.lven.asia/tako-switch/releases/v2.4.27/latest-cn.json']",
                    "verify_platforms",
                    "verify_latest:https://dl.lven.asia/tako-switch/releases/v2.4.27/latest-cn.json:True",
                    "verify_latest:https://dl.lven.asia/tako-switch/latest.json:True",
                ],
            )

    def test_skip_root_latest_uploads_versioned_manifest_without_touching_root(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            make_release_dir(tmp, ["app.dmg"])
            latest = write_latest_cn(
                tmp,
                ["https://dl.lven.asia/tako-switch/releases/v2.4.28/app.dmg"],
                version="2.4.28",
            )
            fake_s3 = FakeS3("doge-bucket")
            refreshed: list[list[str]] = []
            verified_urls: list[str] = []

            def fake_refresh(ak, sk, urls, *, rtype="url", **kwargs):
                refreshed.append(list(urls))
                return mod.CdnRefreshResult(ok=True, urls=urls, task_id="REFRESH.TX.2", count=len(urls), code=200)

            def fake_verify_latest(path, **kwargs):
                verified_urls.append(str(kwargs.get("latest_url")))
                return mod.LatestVerifyResult(
                    expected_version="2.4.28",
                    origin_url=str(kwargs.get("latest_url")) + "?cb=1",
                    origin_version="2.4.28",
                    edge_url=str(kwargs.get("latest_url")),
                    edge_version="2.4.28",
                    edge_fresh=True,
                )

            env = {
                "DOGE_ACCESS_KEY": "ak_test",
                "DOGE_SECRET_KEY": "sk_test",
                "DOGE_OSS_BUCKET": "doge-bucket",
                "R2_BUCKET": "",
                "R2_ENDPOINT_URL": "",
            }
            with mock.patch.dict("os.environ", env, clear=False):
                with mock.patch.object(mod, "build_targets", return_value=[("dogecloud", fake_s3)]):
                    with mock.patch.object(mod, "refresh_dogecloud_cdn_urls", side_effect=fake_refresh):
                        with mock.patch.object(mod, "verify_platform_urls", return_value=["https://dl.lven.asia/tako-switch/releases/v2.4.28/app.dmg"]):
                            with mock.patch.object(mod, "verify_latest_json", side_effect=fake_verify_latest):
                                rc = mod.main([
                                    "--tag", "v2.4.28",
                                    "--release-dir", str(tmp / "release-files"),
                                    "--latest-cn", str(latest),
                                    "--skip-root-latest",
                                    "--verify",
                                ])
            self.assertEqual(rc, 0)
            uploaded_keys = [k for k, _, _ in fake_s3.uploaded]
            self.assertEqual(
                uploaded_keys,
                [
                    "tako-switch/releases/v2.4.28/app.dmg",
                    "tako-switch/releases/v2.4.28/latest-cn.json",
                ],
            )
            self.assertNotIn("tako-switch/latest.json", uploaded_keys)
            self.assertEqual(
                refreshed,
                [["https://dl.lven.asia/tako-switch/releases/v2.4.28/latest-cn.json"]],
            )
            self.assertEqual(
                verified_urls,
                ["https://dl.lven.asia/tako-switch/releases/v2.4.28/latest-cn.json"],
            )

    def test_promote_only_verifies_206_before_switching_root_latest(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            # Notice: no release-files/ directory at all in promote-only mode!
            latest = write_latest_cn(
                tmp,
                ["https://dl.lven.asia/tako-switch/releases/v2.4.28/app.dmg"],
                version="2.4.28",
            )
            fake_s3 = FakeS3("doge-bucket")
            events: list[str] = []

            def fake_206(path, **kwargs):
                # Must execute BEFORE any upload to S3.
                self.assertEqual(fake_s3.uploaded, [])
                events.append("verify_206")
                return ["https://dl.lven.asia/tako-switch/releases/v2.4.28/app.dmg"]

            def fake_refresh(ak, sk, urls, *, rtype="url", **kwargs):
                events.append(f"refresh:{urls}")
                return mod.CdnRefreshResult(ok=True, urls=urls, task_id="REFRESH.TX.3", count=len(urls), code=200)

            def fake_verify_latest(path, **kwargs):
                events.append(f"verify_latest:{kwargs.get('latest_url')}")
                return mod.LatestVerifyResult(
                    expected_version="2.4.28",
                    origin_url=str(kwargs.get("latest_url")) + "?cb=1",
                    origin_version="2.4.28",
                    edge_url=str(kwargs.get("latest_url")),
                    edge_version="2.4.28",
                    edge_fresh=True,
                )

            env = {
                "DOGE_ACCESS_KEY": "ak_test",
                "DOGE_SECRET_KEY": "sk_test",
                "DOGE_OSS_BUCKET": "doge-bucket",
                "R2_BUCKET": "",
                "R2_ENDPOINT_URL": "",
            }
            with mock.patch.dict("os.environ", env, clear=False):
                with mock.patch.object(mod, "build_targets", return_value=[("dogecloud", fake_s3)]):
                    with mock.patch.object(mod, "verify_platform_urls_range_206", side_effect=fake_206):
                        with mock.patch.object(mod, "refresh_dogecloud_cdn_urls", side_effect=fake_refresh):
                            with mock.patch.object(mod, "verify_latest_json", side_effect=fake_verify_latest):
                                rc = mod.main([
                                    "--tag", "v2.4.28",
                                    "--release-dir", str(tmp / "nonexistent-dir"),
                                    "--latest-cn", str(latest),
                                    "--promote-only",
                                    "--verify",
                                ])
            self.assertEqual(rc, 0)
            self.assertEqual(
                [k for k, _, _ in fake_s3.uploaded],
                [
                    "tako-switch/releases/v2.4.28/latest-cn.json",
                    "tako-switch/latest.json",
                ],
            )
            self.assertEqual(
                events,
                [
                    "verify_206",
                    "refresh:['https://dl.lven.asia/tako-switch/latest.json', 'https://dl.lven.asia/tako-switch/releases/v2.4.28/latest-cn.json']",
                    "verify_latest:https://dl.lven.asia/tako-switch/releases/v2.4.28/latest-cn.json",
                    "verify_latest:https://dl.lven.asia/tako-switch/latest.json",
                ],
            )

    def test_promote_only_aborts_if_206_check_fails_and_rejects_flag_conflict(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            latest = write_latest_cn(
                tmp,
                ["https://dl.lven.asia/tako-switch/releases/v2.4.28/app.dmg"],
                version="2.4.28",
            )
            fake_s3 = FakeS3("doge-bucket")
            with mock.patch.object(mod, "build_targets", return_value=[("dogecloud", fake_s3)]):
                with mock.patch.object(
                    mod,
                    "verify_platform_urls_range_206",
                    side_effect=RuntimeError("CDN 206 range verification failed"),
                ):
                    with self.assertRaises(RuntimeError):
                        mod.main([
                            "--tag", "v2.4.28",
                            "--latest-cn", str(latest),
                            "--promote-only",
                        ])
            self.assertEqual(fake_s3.uploaded, [])

            with self.assertRaises(RuntimeError):
                mod.main([
                    "--tag", "v2.4.28",
                    "--latest-cn", str(latest),
                    "--promote-only",
                    "--skip-root-latest",
                ])

    def test_verify_platform_urls_range_206_checks_range_header_and_status(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            latest = write_latest_cn(
                Path(td),
                ["https://dl.lven.asia/tako-switch/releases/v2.4.28/app.dmg"],
                version="2.4.28",
            )
            seen_ranges: list[str | None] = []
            responses = iter([FakeResp(200, b"x"), FakeResp(206, b"x")])

            def opener(req, timeout=None):
                seen_ranges.append(req.get_header("Range"))
                return next(responses)

            urls = mod.verify_platform_urls_range_206(latest, retries=2, delay=0, opener=opener)
            self.assertEqual(urls, ["https://dl.lven.asia/tako-switch/releases/v2.4.28/app.dmg"])
            self.assertEqual(seen_ranges, ["bytes=0-0", "bytes=0-0"])

            with self.assertRaises(RuntimeError):
                mod.verify_platform_urls_range_206(
                    latest,
                    retries=1,
                    delay=0,
                    opener=lambda req, timeout=None: FakeResp(404, b""),
                )

    def test_main_skip_and_strict_cdn_refresh_flags(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            make_release_dir(tmp, ["app.dmg"])
            latest = write_latest_cn(
                tmp,
                ["https://dl.lven.asia/tako-switch/releases/v2.4.27/app.dmg"],
                version="2.4.27",
            )
            env = {
                "DOGE_ACCESS_KEY": "ak_test",
                "DOGE_SECRET_KEY": "sk_test",
                "DOGE_OSS_BUCKET": "doge-bucket",
            }
            with mock.patch.dict("os.environ", env, clear=False):
                # 1. --skip-cdn-refresh skips refresh API call.
                with mock.patch.object(mod, "build_targets", return_value=[("dogecloud", FakeS3("b"))]):
                    with mock.patch.object(mod, "refresh_dogecloud_cdn_urls") as refresh_mock:
                        rc = mod.main([
                            "--tag", "v2.4.27",
                            "--release-dir", str(tmp / "release-files"),
                            "--latest-cn", str(latest),
                            "--skip-cdn-refresh",
                        ])
                        self.assertEqual(rc, 0)
                        refresh_mock.assert_not_called()

                # 2. Default tolerates refresh failure with warning; --strict-cdn-refresh raises.
                failed = mod.CdnRefreshResult(
                    ok=False,
                    urls=["https://dl.lven.asia/tako-switch/latest.json"],
                    code=403,
                    permission_issue=True,
                    error="DogeCloud CDN refresh denied",
                )
                with mock.patch.object(mod, "build_targets", return_value=[("dogecloud", FakeS3("b"))]):
                    with mock.patch.object(mod, "refresh_dogecloud_cdn_urls", return_value=failed):
                        rc = mod.main([
                            "--tag", "v2.4.27",
                            "--release-dir", str(tmp / "release-files"),
                            "--latest-cn", str(latest),
                        ])
                        self.assertEqual(rc, 0)

                with mock.patch.object(mod, "build_targets", return_value=[("dogecloud", FakeS3("b"))]):
                    with mock.patch.object(mod, "refresh_dogecloud_cdn_urls", return_value=failed):
                        with self.assertRaises(RuntimeError):
                            mod.main([
                                "--tag", "v2.4.27",
                                "--release-dir", str(tmp / "release-files"),
                                "--latest-cn", str(latest),
                                "--strict-cdn-refresh",
                            ])


if __name__ == "__main__":
    unittest.main()
