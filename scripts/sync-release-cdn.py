#!/usr/bin/env python3
"""Upload Tako Switch release binaries + China latest.json to the origins behind dl.lven.asia.

Two upload targets run when configured:
- Cloudflare R2   (R2_BUCKET / R2_ENDPOINT_URL + ambient AWS_* credentials)
- DogeCloud OSS   (DOGE_ACCESS_KEY / DOGE_SECRET_KEY / DOGE_OSS_BUCKET, exchanged for STS creds)

After uploading `tako-switch/latest.json` to DogeCloud OSS, this script submits a DogeCloud
CDN URL refresh task (`POST /cdn/refresh/add.json`, `rtype=url`) for
`https://dl.lven.asia/tako-switch/latest.json` because DogeCloud/Tencent CDN edge nodes can
cache the bare path for hours despite origin `Cache-Control: public, max-age=120`.

release.yml uses this in two places:
- normal publish: binaries come from the fresh build artifacts in release-files/
- `resync_tag` repair mode: binaries are re-downloaded from an existing GitHub Release
  and re-pushed to both buckets (also refreshes dl.lven.asia/tako-switch/latest.json).
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass, field
import importlib.util
import json
import os
from pathlib import Path
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

SCRIPTS_DIR = Path(__file__).resolve().parent
MIRROR_MOD_PATH = SCRIPTS_DIR / "mirror-to-r2.py"
DOGE_API_MOD_PATH = SCRIPTS_DIR / "dogecloud_api.py"

RELEASES_PREFIX = "tako-switch/releases"
LATEST_JSON_KEY = "tako-switch/latest.json"
VERSIONED_LATEST_FILENAME = "latest-cn.json"
DEFAULT_LATEST_CDN_URL = "https://dl.lven.asia/tako-switch/latest.json"
BINARY_CACHE_CONTROL = "public, max-age=31536000, immutable"
LATEST_CACHE_CONTROL = "public, max-age=120"
LATEST_CONTENT_TYPE = "application/json; charset=utf-8"
DIAGNOSTIC_HEADERS = ("last-modified", "x-cache-lookup", "cache-control", "date", "etag")


def versioned_latest_key(tag: str) -> str:
    return f"{RELEASES_PREFIX}/{tag}/{VERSIONED_LATEST_FILENAME}"


def _load_sibling_module(name: str, path: Path):
    existing = sys.modules.get(name)
    if existing is not None:
        return existing
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    try:
        spec.loader.exec_module(mod)
    except Exception:
        sys.modules.pop(name, None)
        raise
    return mod


_DOGE_API = _load_sibling_module("dogecloud_api", DOGE_API_MOD_PATH)
CdnRefreshResult = _DOGE_API.CdnRefreshResult
refresh_dogecloud_cdn_urls = _DOGE_API.refresh_dogecloud_cdn_urls
query_dogecloud_refresh_task = _DOGE_API.query_dogecloud_refresh_task


@dataclass
class LatestVerifyResult:
    expected_version: str
    origin_url: str
    origin_version: str
    edge_url: str
    edge_version: str | None
    edge_fresh: bool
    edge_headers: dict[str, str] = field(default_factory=dict)
    refresh_status: str | None = None
    refresh_percent: int | None = None


def load_mirror_module():
    return _load_sibling_module("mirror_to_r2", MIRROR_MOD_PATH)


def emit_warning(message: str) -> None:
    """Print warning to stderr and emit a GitHub Actions annotation when running in CI."""
    print(f"[warn] {message}", file=sys.stderr)
    if os.environ.get("GITHUB_ACTIONS", "").lower() == "true":
        print(f"::warning::{message}")


def derive_latest_cdn_url(latest_cn: Path, override_url: str | None = None) -> str:
    """Return the public CDN URL for latest.json (explicit override, or derived from latest-cn.json)."""
    if override_url and override_url.strip():
        return override_url.strip()
    try:
        data = json.loads(latest_cn.read_text(encoding="utf-8"))
        for plat in (data.get("platforms") or {}).values():
            url = str(plat.get("url") or "").strip()
            if not url:
                continue
            parsed = urllib.parse.urlparse(url)
            if parsed.scheme in ("http", "https") and parsed.netloc:
                return f"{parsed.scheme}://{parsed.netloc}/{LATEST_JSON_KEY}"
    except Exception:
        pass
    return DEFAULT_LATEST_CDN_URL


def derive_versioned_latest_cdn_url(
    latest_cn: Path,
    tag: str,
    override_root_url: str | None = None,
) -> str:
    """Return the public CDN URL for `tako-switch/releases/<tag>/latest-cn.json`."""
    root_url = derive_latest_cdn_url(latest_cn, override_root_url)
    parsed = urllib.parse.urlparse(root_url)
    if parsed.scheme in ("http", "https") and parsed.netloc:
        return f"{parsed.scheme}://{parsed.netloc}/{versioned_latest_key(tag)}"
    return f"https://dl.lven.asia/{versioned_latest_key(tag)}"


def iter_release_files(release_dir: Path) -> list[Path]:
    """All files to ship under tako-switch/releases/<tag>/ (latest.json excluded —
    it is the mutable pointer and is uploaded to LATEST_JSON_KEY separately)."""
    files = [
        p
        for p in sorted(release_dir.iterdir(), key=lambda path: path.name)
        if p.is_file() and p.name != "latest.json"
    ]
    if not files:
        raise RuntimeError(f"no release files found in {release_dir}")
    return files


def sync_release_to_bucket(
    s3,
    *,
    tag: str,
    files: list[Path],
    latest_cn: Path,
    binary_optional: bool = False,
    skip_root_latest: bool = False,
    promote_only: bool = False,
) -> list[str]:
    """Upload release binaries FIRST, then per-version `releases/<tag>/latest-cn.json`,
    and finally root `latest.json` (unless `skip_root_latest=True`) so clients never see
    a pointer to 404 artifacts. In `promote_only=True` mode, binary uploads are skipped
    and only the per-version + root latest manifests are published. Returns keys now present."""
    if promote_only and skip_root_latest:
        raise ValueError("promote_only and skip_root_latest cannot both be True")

    uploaded: list[str] = []
    if not promote_only:
        for local in files:
            key = f"{RELEASES_PREFIX}/{tag}/{local.name}"
            local_size = local.stat().st_size
            head = s3.head_object(key)
            if head is not None and head.get("ContentLength") == local_size:
                print(f"  [skip] {key} already present ({local_size} bytes)")
                uploaded.append(key)
                continue
            try:
                s3.upload_file(local, key, cache_control=BINARY_CACHE_CONTROL)
            except Exception as exc:
                if not binary_optional:
                    raise
                print(f"[warn] binary upload failed for {key}: {exc}", file=sys.stderr)
                continue
            uploaded.append(key)

    ver_latest_key = versioned_latest_key(tag)
    s3.upload_file(
        latest_cn,
        ver_latest_key,
        cache_control=LATEST_CACHE_CONTROL,
        content_type=LATEST_CONTENT_TYPE,
    )
    uploaded.append(ver_latest_key)

    if not skip_root_latest:
        s3.upload_file(
            latest_cn,
            LATEST_JSON_KEY,
            cache_control=LATEST_CACHE_CONTROL,
            content_type=LATEST_CONTENT_TYPE,
        )
        uploaded.append(LATEST_JSON_KEY)
    return uploaded


def verify_platform_urls(
    latest_cn: Path,
    *,
    retries: int = 6,
    delay: float = 30.0,
    opener=urllib.request.urlopen,
) -> list[str]:
    """HEAD every platform url in latest-cn.json until all return 2xx (retries absorb
    negative-cache TTLs on the CDN edge). Raises RuntimeError on final failure."""
    data = json.loads(latest_cn.read_text(encoding="utf-8"))
    urls = [
        str(plat["url"])
        for plat in (data.get("platforms") or {}).values()
        if plat.get("url")
    ]
    if not urls:
        raise RuntimeError(f"no platform urls found in {latest_cn}")

    bad = list(urls)
    for attempt in range(1, max(1, retries) + 1):
        still_bad: list[str] = []
        for url in bad:
            ok = False
            try:
                req = urllib.request.Request(url, method="HEAD")
                with opener(req, timeout=30) as resp:
                    ok = 200 <= resp.status < 300
            except Exception:
                ok = False
            if not ok:
                still_bad.append(url)
        bad = still_bad
        if not bad:
            return urls
        if attempt < max(1, retries):
            print(
                f"[verify] {len(bad)}/{len(urls)} urls not ready; retry in {delay:.0f}s "
                f"(attempt {attempt}/{retries})",
                file=sys.stderr,
            )
            time.sleep(delay)
    raise RuntimeError("CDN verification failed for: " + ", ".join(sorted(bad)))


def verify_platform_urls_range_206(
    latest_cn: Path,
    *,
    retries: int = 6,
    delay: float = 30.0,
    opener=urllib.request.urlopen,
) -> list[str]:
    """GET `Range: bytes=0-0` on every platform url in latest-cn.json until all return HTTP 206
    with a non-empty payload byte. Used as a strict pre-promotion gate before switching root latest.json."""
    data = json.loads(latest_cn.read_text(encoding="utf-8"))
    urls = [
        str(plat["url"])
        for plat in (data.get("platforms") or {}).values()
        if isinstance(plat, dict) and plat.get("url")
    ]
    if not urls:
        raise RuntimeError(f"no platform urls found in {latest_cn}")

    bad = list(urls)
    for attempt in range(1, max(1, retries) + 1):
        still_bad: list[str] = []
        for url in bad:
            ok = False
            try:
                req = urllib.request.Request(
                    url,
                    headers={
                        "User-Agent": "tako-switch-cdn-sync/1.0",
                        "Range": "bytes=0-0",
                    },
                    method="GET",
                )
                with opener(req, timeout=30) as resp:
                    chunk = resp.read(1)
                    ok = getattr(resp, "status", 0) == 206 and len(chunk) == 1
            except Exception:
                ok = False
            if not ok:
                still_bad.append(url)
        bad = still_bad
        if not bad:
            return urls
        if attempt < max(1, retries):
            print(
                f"[verify-206] {len(bad)}/{len(urls)} urls did not return HTTP 206; retry in {delay:.0f}s "
                f"(attempt {attempt}/{retries})",
                file=sys.stderr,
            )
            time.sleep(delay)
    raise RuntimeError("CDN 206 range verification failed for: " + ", ".join(sorted(bad)))


def _append_query_param(url: str, key: str, value: str) -> str:
    parsed = urllib.parse.urlsplit(url)
    pairs = urllib.parse.parse_qsl(parsed.query, keep_blank_values=True)
    pairs.append((key, value))
    return urllib.parse.urlunsplit((
        parsed.scheme,
        parsed.netloc,
        parsed.path,
        urllib.parse.urlencode(pairs),
        parsed.fragment,
    ))


def _extract_diagnostic_headers(resp) -> dict[str, str]:
    headers_obj = getattr(resp, "headers", None)
    if headers_obj is None:
        return {}
    found: dict[str, str] = {}
    for name in DIAGNOSTIC_HEADERS:
        val = headers_obj.get(name)
        if val:
            found[name] = str(val)
    return found


def _fetch_latest_json(
    url: str,
    *,
    opener=urllib.request.urlopen,
    timeout: float = 30.0,
) -> tuple[int | None, dict | None, dict[str, str], str | None]:
    req = urllib.request.Request(
        url,
        headers={
            "User-Agent": "tako-switch-cdn-sync/1.0",
            "Cache-Control": "no-cache",
        },
        method="GET",
    )
    try:
        with opener(req, timeout=timeout) as resp:
            status = getattr(resp, "status", 200)
            headers = _extract_diagnostic_headers(resp)
            raw = resp.read().decode("utf-8")
        data = json.loads(raw)
        if not isinstance(data, dict):
            return status, None, headers, "response JSON is not an object"
        return status, data, headers, None
    except urllib.error.HTTPError as exc:
        try:
            return exc.code, None, _extract_diagnostic_headers(exc), f"HTTP {exc.code}"
        finally:
            exc.close()
    except Exception as exc:
        return None, None, {}, str(exc)


def _matches_expected_manifest(
    remote: dict | None,
    expected_version: str,
    expected_platforms: dict[str, str],
) -> tuple[bool, str | None]:
    if not isinstance(remote, dict):
        return False, None
    version = str(remote.get("version") or "").strip() or None
    if version != expected_version:
        return False, version
    remote_platforms = remote.get("platforms")
    if not isinstance(remote_platforms, dict):
        return False, version
    for plat_key, expected_url in expected_platforms.items():
        plat_obj = remote_platforms.get(plat_key)
        if not isinstance(plat_obj, dict):
            return False, version
        actual_url = str(plat_obj.get("url") or "").strip()
        if actual_url != expected_url:
            return False, version
    return True, version


def _format_headers_summary(headers: dict[str, str]) -> str:
    if not headers:
        return "no diagnostic headers"
    return ", ".join(f"{k}={v}" for k, v in headers.items())


def verify_latest_json(
    latest_cn: Path,
    *,
    latest_url: str | None = None,
    retries: int = 6,
    delay: float = 30.0,
    opener=urllib.request.urlopen,
    refresh_status_fn=None,
    strict_edge: bool = False,
) -> LatestVerifyResult:
    """Verify `latest.json` consistency on both origin (cache-busted) and bare CDN URL.

    - Origin (`?cb=...`) MUST serve HTTP 200 JSON matching `latest-cn.json`'s `version`
      and platform URLs; failure raises RuntimeError.
    - Bare CDN URL (`https://dl.lven.asia/tako-switch/latest.json`) is checked on every
      attempt to confirm the DogeCloud CDN refresh took effect. If origin is verified
      but the bare edge URL still serves a stale version after retries, emits a clear
      diagnostic warning (or raises RuntimeError when `strict_edge=True`).
    """
    local_data = json.loads(latest_cn.read_text(encoding="utf-8"))
    expected_version = str(local_data.get("version") or "").strip()
    if not expected_version:
        raise RuntimeError(f"latest-cn.json missing version: {latest_cn}")
    expected_platforms = {
        str(k): str(v["url"])
        for k, v in (local_data.get("platforms") or {}).items()
        if isinstance(v, dict) and v.get("url")
    }
    if not expected_platforms:
        raise RuntimeError(f"no platform urls found in {latest_cn}")
    edge_url = derive_latest_cdn_url(latest_cn, latest_url)

    origin_ok = False
    origin_url = edge_url
    origin_version: str | None = None
    origin_err: str | None = None
    edge_fresh = False
    edge_version: str | None = None
    edge_headers: dict[str, str] = {}
    edge_err: str | None = None
    refresh_status: str | None = None
    refresh_percent: int | None = None

    total_attempts = max(1, retries)
    for attempt in range(1, total_attempts + 1):
        origin_url = _append_query_param(
            edge_url, "cb", f"{expected_version}-{int(time.time())}-{attempt}"
        )
        o_status, o_data, _, o_err = _fetch_latest_json(origin_url, opener=opener)
        if o_status is not None and 200 <= o_status < 300 and o_err is None:
            origin_ok, origin_version = _matches_expected_manifest(
                o_data, expected_version, expected_platforms
            )
            origin_err = None if origin_ok else f"version={origin_version!r} or platform urls mismatch"
        else:
            origin_ok, origin_err = False, o_err or f"HTTP {o_status}"

        e_status, e_data, edge_headers, e_err = _fetch_latest_json(edge_url, opener=opener)
        if e_status is not None and 200 <= e_status < 300 and e_err is None:
            edge_fresh, edge_version = _matches_expected_manifest(
                e_data, expected_version, expected_platforms
            )
            edge_err = None if edge_fresh else f"version={edge_version!r} or platform urls mismatch"
        else:
            edge_fresh, edge_version, edge_err = False, None, e_err or f"HTTP {e_status}"

        if origin_ok and edge_fresh:
            return LatestVerifyResult(
                expected_version=expected_version,
                origin_url=origin_url,
                origin_version=origin_version or expected_version,
                edge_url=edge_url,
                edge_version=edge_version,
                edge_fresh=True,
                edge_headers=edge_headers,
                refresh_status=refresh_status,
                refresh_percent=refresh_percent,
            )

        if refresh_status_fn is not None:
            task_info = refresh_status_fn()
            if isinstance(task_info, dict):
                refresh_status = str(task_info.get("status") or "").strip() or None
                raw_pct = task_info.get("percent")
                refresh_percent = (
                    int(raw_pct)
                    if isinstance(raw_pct, int) and not isinstance(raw_pct, bool)
                    else None
                )

        if attempt < total_attempts:
            refresh_note = ""
            if refresh_status is not None:
                pct = f" ({refresh_percent}%)" if refresh_percent is not None else ""
                refresh_note = f", refresh={refresh_status}{pct}"
            print(
                f"[verify] latest.json not fully fresh yet "
                f"(origin_ok={origin_ok} [{origin_err or 'ok'}], "
                f"edge_fresh={edge_fresh} [{edge_err or 'ok'}; {_format_headers_summary(edge_headers)}]"
                f"{refresh_note}); retry in {delay:.0f}s (attempt {attempt}/{total_attempts})",
                file=sys.stderr,
            )
            time.sleep(delay)

    if not origin_ok:
        raise RuntimeError(
            f"latest.json origin verification failed for {origin_url}: "
            f"expected version {expected_version}, got {origin_version!r} ({origin_err})"
        )

    refresh_diag = ""
    if refresh_status is not None:
        pct = f" ({refresh_percent}%)" if refresh_percent is not None else ""
        refresh_diag = f", refresh_task={refresh_status}{pct}"
    warn_msg = (
        f"latest.json origin verified (version={expected_version}) but bare CDN URL {edge_url} "
        f"still returned version={edge_version!r} after {total_attempts} attempt(s) "
        f"({edge_err or 'stale'}; {_format_headers_summary(edge_headers)}{refresh_diag})."
    )
    emit_warning(warn_msg)
    if strict_edge:
        raise RuntimeError(warn_msg)

    return LatestVerifyResult(
        expected_version=expected_version,
        origin_url=origin_url,
        origin_version=origin_version or expected_version,
        edge_url=edge_url,
        edge_version=edge_version,
        edge_fresh=False,
        edge_headers=edge_headers,
        refresh_status=refresh_status,
        refresh_percent=refresh_percent,
    )


def build_targets(mod, required: set[str]) -> list[tuple[str, object]]:
    targets: list[tuple[str, object]] = []

    r2_bucket = os.environ.get("R2_BUCKET", "").strip()
    r2_endpoint = os.environ.get("R2_ENDPOINT_URL", "").strip()
    if r2_bucket and r2_endpoint:
        region = mod.infer_s3_region(r2_endpoint, os.environ.get("AWS_DEFAULT_REGION"))
        targets.append(("r2", mod.S3Client(bucket=r2_bucket, endpoint_url=r2_endpoint, region=region)))
    elif "r2" in required:
        raise RuntimeError("R2 target required but R2_BUCKET/R2_ENDPOINT_URL are not configured")

    doge_ak = os.environ.get("DOGE_ACCESS_KEY", "").strip()
    doge_sk = os.environ.get("DOGE_SECRET_KEY", "").strip()
    doge_bucket = os.environ.get("DOGE_OSS_BUCKET", "").strip()
    if doge_ak and doge_sk and doge_bucket:
        print(f"[auth] exchanging DogeCloud STS token for OSS space '{doge_bucket}'")
        sb, ep, reg, env = mod.fetch_dogecloud_s3_credentials(doge_ak, doge_sk, doge_bucket)
        print(f"[auth] DogeCloud S3 target: s3://{sb} ({ep}, region={reg})")
        # Cross-border runner -> Shanghai COS aborts multipart UploadPart calls with
        # UserNetworkTooSlow; release assets are ~10 MB so a single PUT is more reliable.
        targets.append(("dogecloud", mod.S3Client(
            bucket=sb,
            endpoint_url=ep,
            region=reg,
            env_overrides=env,
            multipart_threshold_mb=64,
            max_concurrency=1,
        )))
    elif "doge" in required:
        raise RuntimeError(
            "DogeCloud target required but DOGE_ACCESS_KEY/DOGE_SECRET_KEY/DOGE_OSS_BUCKET are not configured"
        )
    elif r2_bucket and r2_endpoint:
        print(
            "[warn] DOGE_* secrets not configured; skipping direct DogeCloud OSS upload "
            "(dl.lven.asia release objects may 404 without origin-pull)",
            file=sys.stderr,
        )
    return targets


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True, help="Release tag, e.g. v2.2.7")
    parser.add_argument("--release-dir", default="release-files", help="Directory holding release binaries")
    parser.add_argument("--latest-cn", default="latest-cn.json", help="China latest.json pointing at dl.lven.asia")
    parser.add_argument(
        "--latest-url",
        default="",
        help=f"Override public CDN URL for latest.json refresh/verify (default: derived or {DEFAULT_LATEST_CDN_URL})",
    )
    parser.add_argument(
        "--require",
        action="append",
        choices=["r2", "doge"],
        default=[],
        help="Fail if the given target's credentials are not configured (repeatable)",
    )
    parser.add_argument("--verify", action="store_true", help="Verify platform urls and latest.json after upload")
    parser.add_argument("--verify-retries", type=int, default=6)
    parser.add_argument("--verify-delay", type=float, default=30.0)
    parser.add_argument("--skip-cdn-refresh", action="store_true", help="Skip DogeCloud CDN URL refresh after upload")
    parser.add_argument("--strict-cdn-refresh", action="store_true", help="Fail if DogeCloud CDN refresh returns an error")
    parser.add_argument("--strict-edge-verify", action="store_true", help="Fail --verify if bare CDN latest.json stays stale")
    parser.add_argument(
        "--skip-root-latest",
        action="store_true",
        help="Upload binaries + releases/<tag>/latest-cn.json only; do NOT overwrite root tako-switch/latest.json",
    )
    parser.add_argument(
        "--promote-only",
        action="store_true",
        help="Atomic promotion mode: verify HTTP 206 on CDN binaries first, then publish versioned + root latest.json without re-uploading binaries",
    )
    args = parser.parse_args(argv)

    if args.promote_only and args.skip_root_latest:
        raise RuntimeError("--promote-only and --skip-root-latest are mutually exclusive")

    release_dir = Path(args.release_dir)
    latest_cn = Path(args.latest_cn)
    if not latest_cn.is_file():
        raise RuntimeError(f"{latest_cn} does not exist")
    files = [] if args.promote_only else iter_release_files(release_dir)

    mod = load_mirror_module()
    targets = build_targets(mod, set(args.require))
    if not targets:
        print("No CDN targets configured (R2_* / DOGE_*); skipping sync.", file=sys.stderr)
        return 0

    if args.promote_only:
        urls_206 = verify_platform_urls_range_206(
            latest_cn, retries=args.verify_retries, delay=args.verify_delay
        )
        print(f"[promote] pre-flight HTTP 206 passed for all {len(urls_206)} platform urls")
        for url in urls_206:
            print(f"  [206 ok] {url}")

    synced_targets: set[str] = set()
    for name, s3 in targets:
        if args.promote_only:
            print(f"=== [{name}] promoting {args.tag} latest manifests on s3://{s3.bucket}")
        else:
            print(f"=== [{name}] uploading {len(files)} release files for {args.tag} to s3://{s3.bucket}")
        synced = sync_release_to_bucket(
            s3,
            tag=args.tag,
            files=files,
            latest_cn=latest_cn,
            binary_optional=False,
            skip_root_latest=args.skip_root_latest,
            promote_only=args.promote_only,
        )
        for key in synced:
            print(f"  [{name}] synced {key}")
        synced_targets.add(name)

    latest_url = derive_latest_cdn_url(latest_cn, args.latest_url or None)
    versioned_latest_url = derive_versioned_latest_cdn_url(latest_cn, args.tag, args.latest_url or None)
    refresh_urls = [versioned_latest_url] if args.skip_root_latest else [latest_url, versioned_latest_url]
    doge_ak = os.environ.get("DOGE_ACCESS_KEY", "").strip()
    doge_sk = os.environ.get("DOGE_SECRET_KEY", "").strip()
    refresh_result: CdnRefreshResult | None = None

    if "dogecloud" in synced_targets and not args.skip_cdn_refresh:
        if doge_ak and doge_sk:
            print(f"=== [cdn-refresh] requesting DogeCloud CDN URL refresh for {refresh_urls}")
            refresh_result = refresh_dogecloud_cdn_urls(doge_ak, doge_sk, refresh_urls, rtype="url")
            if refresh_result.ok:
                print(
                    f"[cdn-refresh] DogeCloud CDN URL refresh submitted for {refresh_urls} "
                    f"(task_id={refresh_result.task_id or 'unknown'}, count={refresh_result.count})"
                )
            else:
                emit_warning(refresh_result.error or f"DogeCloud CDN refresh failed for {refresh_urls}")
                if args.strict_cdn_refresh:
                    raise RuntimeError(refresh_result.error or "DogeCloud CDN refresh failed")
        else:
            emit_warning(
                "DogeCloud OSS synced but DOGE_ACCESS_KEY/DOGE_SECRET_KEY unavailable; "
                f"skipped CDN URL refresh for {refresh_urls}"
            )

    if args.verify:
        if not args.promote_only:
            urls = verify_platform_urls(latest_cn, retries=args.verify_retries, delay=args.verify_delay)
            print(f"[verify] all {len(urls)} platform urls reachable")
            for url in urls:
                print(f"  [ok] {url}")

        refresh_status_fn = None
        if refresh_result and refresh_result.ok and refresh_result.task_id and doge_ak and doge_sk:
            task_id = refresh_result.task_id
            refresh_status_fn = lambda: query_dogecloud_refresh_task(doge_ak, doge_sk, task_id)  # noqa: E731

        ver_res = verify_latest_json(
            latest_cn,
            latest_url=versioned_latest_url,
            retries=args.verify_retries,
            delay=args.verify_delay,
            refresh_status_fn=refresh_status_fn,
            strict_edge=args.strict_edge_verify,
        )
        print(
            f"[verify] versioned latest-cn.json origin verified: version={ver_res.origin_version} "
            f"({ver_res.origin_url})"
        )

        if not args.skip_root_latest:
            latest_res = verify_latest_json(
                latest_cn,
                latest_url=latest_url,
                retries=args.verify_retries,
                delay=args.verify_delay,
                refresh_status_fn=refresh_status_fn,
                strict_edge=args.strict_edge_verify,
            )
            print(
                f"[verify] latest.json origin verified: version={latest_res.origin_version} "
                f"({latest_res.origin_url})"
            )
            if latest_res.edge_fresh:
                print(
                    f"[verify] latest.json bare CDN URL verified: version={latest_res.edge_version} "
                    f"({latest_res.edge_url}; {_format_headers_summary(latest_res.edge_headers)})"
                )
    return 0


if __name__ == "__main__":
    sys.exit(main())
