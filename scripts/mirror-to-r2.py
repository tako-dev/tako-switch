#!/usr/bin/env python3
"""Mirror upstream desktop installers referenced by manifest.json into an S3-compatible bucket (Cloudflare R2).

Design principles:
- Zero third-party Python dependencies (stdlib + `aws` CLI + `curl` preinstalled on GitHub-hosted runners).
- Idempotent & incremental: skips download/upload only when the exact object key already exists
  (with matching size) in every configured target bucket (R2 and, when configured, DogeCloud OSS).
- Safe manifest switching: only rewrites an artifact's `url` to the China CDN mirror (keeping the official
  URL as `fallbackUrl`) AFTER confirming the object exists in R2 and, when configured, DogeCloud OSS.
  Never publishes broken 404 mirror URLs.
- Automatic retention pruning: keeps only the newest N versions per (app, platform) prefix so storage stays
  well within Cloudflare R2's 10 GB free tier.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from datetime import datetime, timezone
import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
from typing import Callable
import urllib.parse
import urllib.request


DEFAULT_MIRROR_APPS = ("dsh-tako", "codex", "claude", "antigravity")
DEFAULT_KEY_PREFIX = "apps"
DEFAULT_KEEP_VERSIONS = 2
DEFAULT_CDN_ORIGIN = "https://dl.lven.asia"

# DogeCloud /auth/tmp_token.json STS credentials live for ~2 hours, while desktop mirror
# jobs can run up to 240 minutes. Refresh proactively well before expiry and also reactively
# whenever the aws CLI reports an expired/invalid temporary key.
DOGE_STS_REFRESH_AFTER_SECONDS = 50 * 60  # refresh after 50 min even without ExpiredTime
DOGE_STS_REFRESH_BEFORE_EXPIRY_SECONDS = 10 * 60  # refresh when <=10 min remain
STS_EXPIRED_ERROR_MARKERS = (
    "invalidaccesskeyid",
    "expiredtoken",
    "expiredtokenexception",
    "tokenrefreshrequired",
    "the security token included in the request is expired",
    "the access key id you provided does not exist in our records",
)

# Hard per-attempt timeouts for aws CLI subprocess calls. Cross-border half-open TCP
# connections can otherwise hang for hours with zero error output.
API_TIMEOUT_SECONDS = 60  # head-object / list-objects-v2 / delete-object
UPLOAD_TIMEOUT_SECONDS = 300  # baseline for a single PUT attempt
# Upload timeout scales with file size so large installers do not die spuriously:
# assume a worst-case sustained throughput floor of ~256 KiB/s across the Pacific.
UPLOAD_TIMEOUT_FLOOR_BPS = 256 * 1024
AWS_MAX_ATTEMPTS = 3  # 1 try + up to 2 retries for timed-out operations

# Download timeouts likewise scale with the declared artifact size: a fixed 600s cap kills
# multi-hundred-MB installers on slow runners (e.g. ~1 MB/s sustained -> ~12 min for 750 MB).
DOWNLOAD_TIMEOUT_SECONDS = 600  # baseline single-attempt cap
DOWNLOAD_TIMEOUT_FLOOR_BPS = 256 * 1024  # worst-case sustained throughput floor (~256 KiB/s)
DOWNLOAD_MAX_TIMEOUT_SECONDS = 3600  # upper bound for a single attempt
DOWNLOAD_UNKNOWN_SIZE_TIMEOUT_SECONDS = 1800  # generous cap when expected_size is unknown
DOWNLOAD_MAX_ATTEMPTS = 4  # 1 try + up to 3 retries in the Python loop
DOWNLOAD_RETRY_BACKOFF_SECONDS = 5
# Fail fast on stalled transfers (~32 KiB/s for 90s) instead of burning the whole attempt timeout.
DOWNLOAD_STALL_SPEED_LIMIT_BPS = 32768
DOWNLOAD_STALL_SPEED_TIME_SECONDS = 90
CURL_EXIT_RANGE_UNSUPPORTED = 33
CURL_EXIT_HTTP_ERROR = 22


def parse_app_filter(raw: str | None) -> set[str]:
    if not raw or not raw.strip():
        return set(DEFAULT_MIRROR_APPS)
    return {item.strip().lower() for item in raw.split(",") if item.strip()}


def build_object_key(prefix: str, app_id: str, plat: str, version: str, official_url: str) -> str:
    basename = os.path.basename(urllib.parse.urlparse(official_url).path)
    if not basename:
        raise ValueError(f"Cannot infer filename from URL: {official_url}")
    clean_prefix = prefix.strip("/")
    if clean_prefix:
        return f"{clean_prefix}/{app_id}/{plat}/{version}/{basename}"
    return f"{app_id}/{plat}/{version}/{basename}"


def build_mirror_url(mirror_base: str, app_id: str, plat: str, version: str, official_url: str) -> str:
    basename = os.path.basename(urllib.parse.urlparse(official_url).path)
    if not basename:
        raise ValueError(f"Cannot infer filename from URL: {official_url}")
    return f"{mirror_base.rstrip('/')}/{app_id}/{plat}/{version}/{basename}"


def select_keys_to_prune(
    objects: list[dict],
    current_version: str,
    keep_versions: int,
) -> list[str]:
    """Given S3 list-objects-v2 `Contents` under `<prefix>/<app>/<plat>/`, return keys to delete.

    Groups objects by their version directory segment immediately under `<prefix>/<app>/<plat>/`,
    always retaining `current_version` plus the most recently modified older versions up to `keep_versions`.
    """
    keep = max(1, keep_versions)
    by_version: dict[str, tuple[str, list[str]]] = {}
    for obj in objects:
        key = str(obj.get("Key") or "")
        if not key or key.endswith("/"):
            continue
        # Expected shape: .../<app>/<plat>/<version>/<filename>
        parts = key.split("/")
        if len(parts) < 2:
            continue
        ver = parts[-2]
        last_mod = str(obj.get("LastModified") or "")
        prev_mod, keys = by_version.get(ver, ("", []))
        keys.append(key)
        by_version[ver] = (max(prev_mod, last_mod), keys)

    if len(by_version) <= keep:
        return []

    retained: set[str] = set()
    if current_version in by_version:
        retained.add(current_version)

    others = sorted(
        ((ver, meta[0]) for ver, meta in by_version.items() if ver not in retained),
        key=lambda item: (item[1], item[0]),
        reverse=True,
    )
    for ver, _ in others:
        if len(retained) >= keep:
            break
        retained.add(ver)

    to_delete: list[str] = []
    for ver, (_, keys) in by_version.items():
        if ver not in retained:
            to_delete.extend(sorted(keys))
    return sorted(to_delete)


def compute_file_hashes(path: Path) -> tuple[int, str, str]:
    sha256 = hashlib.sha256()
    sha512 = hashlib.sha512()
    total = 0
    with path.open("rb") as f:
        while True:
            chunk = f.read(1024 * 1024)
            if not chunk:
                break
            total += len(chunk)
            sha256.update(chunk)
            sha512.update(chunk)
    return total, sha256.hexdigest(), sha512.hexdigest()


def infer_s3_region(endpoint_url: str, explicit_region: str | None = None) -> str:
    if explicit_region and explicit_region.strip():
        return explicit_region.strip()
    m = re.search(r"cos\.([a-z0-9-]+)\.myqcloud\.com", endpoint_url, re.IGNORECASE)
    if m:
        return m.group(1)
    m = re.search(r"oss-([a-z0-9-]+)\.aliyuncs\.com", endpoint_url, re.IGNORECASE)
    if m:
        return f"oss-{m.group(1)}"
    return "auto"


def _load_dogecloud_api_module():
    existing = sys.modules.get("dogecloud_api")
    if existing is not None:
        return existing
    path = Path(__file__).resolve().parent / "dogecloud_api.py"
    spec = importlib.util.spec_from_file_location("dogecloud_api", path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    sys.modules["dogecloud_api"] = mod
    try:
        spec.loader.exec_module(mod)
    except Exception:
        sys.modules.pop("dogecloud_api", None)
        raise
    return mod


_DOGECLOUD_API = _load_dogecloud_api_module()
DOGECLOUD_API_BASE = _DOGECLOUD_API.DOGECLOUD_API_BASE
dogecloud_api_request = _DOGECLOUD_API.dogecloud_api_request
refresh_dogecloud_cdn_urls = _DOGECLOUD_API.refresh_dogecloud_cdn_urls


def derive_cdn_origin(mirror_base: str | None) -> str:
    """Derive public CDN scheme://host from mirror_base (e.g. https://dl.lven.asia/apps)."""
    if mirror_base and mirror_base.strip():
        parsed = urllib.parse.urlparse(mirror_base.strip())
        if parsed.scheme in ("http", "https") and parsed.netloc:
            return f"{parsed.scheme}://{parsed.netloc}"
    return DEFAULT_CDN_ORIGIN


def refresh_dogecloud_manifest_urls(
    access_key: str,
    secret_key: str,
    manifest_keys: list[str],
    *,
    mirror_base: str | None = None,
) -> bool:
    """Best-effort DogeCloud CDN URL refresh for freshly synced mutable manifest JSON files."""
    if not access_key or not secret_key:
        return False
    origin = derive_cdn_origin(mirror_base)
    urls: list[str] = []
    seen: set[str] = set()
    for raw_key in manifest_keys:
        clean_key = str(raw_key or "").strip().lstrip("/")
        if not clean_key:
            continue
        url = f"{origin}/{clean_key}"
        if url not in seen:
            seen.add(url)
            urls.append(url)
    if not urls:
        return False
    try:
        result = refresh_dogecloud_cdn_urls(access_key, secret_key, urls, rtype="url")
    except Exception as exc:
        print(f"[warn] best-effort DogeCloud CDN manifest refresh failed: {exc}", file=sys.stderr)
        return False
    if result.ok:
        print(
            f"[cdn-refresh] DogeCloud CDN URL refresh submitted for {len(urls)} manifest URL(s) "
            f"(task_id={result.task_id or 'unknown'}, count={result.count})"
        )
        return True
    print(
        f"[warn] best-effort DogeCloud CDN manifest refresh failed: "
        f"{result.error or 'unknown error'}",
        file=sys.stderr,
    )
    return False


def _parse_dogecloud_expired_time(value: object) -> float | None:
    """Parse a DogeCloud STS ExpiredTime (epoch seconds/ms or ISO-8601) into epoch seconds."""
    if value is None or isinstance(value, bool):
        return None
    if isinstance(value, (int, float)):
        num = float(value)
        if not math.isfinite(num) or num <= 0:
            return None
        # Some providers return milliseconds since epoch.
        return num / 1000.0 if num > 1e12 else num
    text = str(value).strip()
    if not text:
        return None
    try:
        return _parse_dogecloud_expired_time(float(text))
    except ValueError:
        pass
    iso = text[:-1] + "+00:00" if text.endswith(("Z", "z")) else text
    try:
        parsed = datetime.fromisoformat(iso)
    except ValueError:
        return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=timezone.utc)
    return parsed.timestamp()


def _extract_dogecloud_expired_time(data: dict, creds: dict) -> float | None:
    for container in (creds, data):
        if not isinstance(container, dict):
            continue
        for key in (
            "ExpiredAt",
            "expiredAt",
            "ExpiredTime",
            "expiredTime",
            "ExpireTime",
            "expireTime",
            "ExpiresAt",
            "expiresAt",
            "Expiration",
            "expiration",
        ):
            if key in container:
                parsed = _parse_dogecloud_expired_time(container.get(key))
                if parsed is not None:
                    return parsed
    return None


@dataclass
class CredentialsRefreshResult:
    """Fresh AWS env overrides returned by an S3Client credentials_refresher callback."""

    env_overrides: dict[str, str]
    expires_at: float | None = None  # unix epoch seconds, when the provider reports one


def _normalize_credentials_refresh_result(result: object) -> CredentialsRefreshResult:
    if isinstance(result, CredentialsRefreshResult):
        return result
    if isinstance(result, dict):
        return CredentialsRefreshResult(env_overrides=result, expires_at=None)
    if (
        isinstance(result, (tuple, list))
        and len(result) == 2
        and isinstance(result[0], dict)
    ):
        raw_expires = result[1]
        expires_at = (
            float(raw_expires)
            if isinstance(raw_expires, (int, float)) and not isinstance(raw_expires, bool)
            else None
        )
        return CredentialsRefreshResult(env_overrides=result[0], expires_at=expires_at)
    raise TypeError(
        "credentials_refresher must return a dict of env overrides, "
        "(env_overrides, expires_at), or CredentialsRefreshResult"
    )


def _coerce_expires_at(value: object) -> float | None:
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return float(value)
    return None


def _error_output_text(value: object) -> str:
    if isinstance(value, bytes):
        return value.decode("utf-8", errors="replace")
    if isinstance(value, str):
        return value
    if isinstance(value, (subprocess.CalledProcessError, subprocess.TimeoutExpired)):
        parts: list[str] = []
        for part in (
            getattr(value, "stderr", None),
            getattr(value, "stdout", None),
            getattr(value, "output", None),
        ):
            if isinstance(part, bytes):
                part = part.decode("utf-8", errors="replace")
            if isinstance(part, str) and part.strip() and part not in parts:
                parts.append(part)
        return "\n".join(parts)
    return ""


def _is_expired_credentials_error(value: object) -> bool:
    text = _error_output_text(value).lower()
    return any(marker in text for marker in STS_EXPIRED_ERROR_MARKERS)


def fetch_dogecloud_s3_credentials(
    access_key: str,
    secret_key: str,
    bucket_name: str,
    *,
    metadata: dict[str, object] | None = None,
) -> tuple[str, str, str, dict[str, str]]:
    """Exchange DogeCloud master AK/SK for temporary S3-compatible STS credentials.

    When `metadata` is supplied, it receives `fetched_at` (unix epoch seconds) and
    `expires_at` (parsed from the response's ExpiredTime/expiredTime field when present,
    otherwise None so callers fall back to a conservative elapsed-time refresh threshold).
    """
    fetched_at = time.time()
    payload = dogecloud_api_request(
        access_key,
        secret_key,
        "/auth/tmp_token.json",
        {"channel": "OSS_FULL", "scopes": [f"{bucket_name}:*"]},
        json_mode=True,
        timeout=20.0,
    )
    if payload.get("code") != 200:
        raise RuntimeError(f"DogeCloud tmp_token failed: {payload.get('msg') or payload}")
    data = payload.get("data") or {}
    creds = data.get("Credentials") or {}
    buckets = data.get("Buckets") or []
    if not creds.get("accessKeyId") or not creds.get("secretAccessKey") or not buckets:
        raise RuntimeError("DogeCloud tmp_token response missing Credentials or Buckets")
    target = next((b for b in buckets if b.get("name") == bucket_name), buckets[0])
    s3_bucket = str(target.get("s3Bucket") or "").strip()
    s3_endpoint = str(target.get("s3Endpoint") or "").strip()
    if not s3_bucket or not s3_endpoint:
        raise RuntimeError(f"DogeCloud bucket metadata incomplete: {target}")
    region = infer_s3_region(s3_endpoint)
    env_overrides = {
        "AWS_ACCESS_KEY_ID": str(creds["accessKeyId"]),
        "AWS_SECRET_ACCESS_KEY": str(creds["secretAccessKey"]),
        "AWS_SESSION_TOKEN": str(creds.get("sessionToken") or ""),
        "AWS_DEFAULT_REGION": region,
        "AWS_REQUEST_CHECKSUM_CALCULATION": "when_required",
        "AWS_RESPONSE_CHECKSUM_VALIDATION": "when_required",
    }
    if metadata is not None:
        metadata["fetched_at"] = fetched_at
        metadata["expires_at"] = _extract_dogecloud_expired_time(data, creds)
    return s3_bucket, s3_endpoint, region, env_overrides


def make_dogecloud_credentials_refresher(
    access_key: str,
    secret_key: str,
    bucket_name: str,
) -> Callable[[], CredentialsRefreshResult]:
    """Build a credentials_refresher that re-exchanges DogeCloud STS credentials on demand."""

    def refresh() -> CredentialsRefreshResult:
        metadata: dict[str, object] = {}
        _, _, _, env_overrides = fetch_dogecloud_s3_credentials(
            access_key,
            secret_key,
            bucket_name,
            metadata=metadata,
        )
        return CredentialsRefreshResult(
            env_overrides=env_overrides,
            expires_at=_coerce_expires_at(metadata.get("expires_at")),
        )

    return refresh


class S3Client:
    def __init__(
        self,
        bucket: str,
        endpoint_url: str,
        region: str = "auto",
        env_overrides: dict[str, str] | None = None,
        multipart_threshold_mb: int = 5,
        max_concurrency: int = 2,
        credentials_refresher: Callable[[], object] | None = None,
        credentials_expires_at: float | None = None,
        credentials_refresh_after_seconds: float = DOGE_STS_REFRESH_AFTER_SECONDS,
        credentials_refresh_before_expiry_seconds: float = DOGE_STS_REFRESH_BEFORE_EXPIRY_SECONDS,
    ) -> None:
        self.bucket = bucket
        self.endpoint_url = endpoint_url
        self.region = region
        self.env = os.environ.copy()
        self.env.setdefault("AWS_REQUEST_CHECKSUM_CALCULATION", "when_required")
        self.env.setdefault("AWS_RESPONSE_CHECKSUM_VALIDATION", "when_required")
        if env_overrides:
            self.env.update({k: v for k, v in env_overrides.items() if v is not None})
        self.credentials_refresher = credentials_refresher
        self.credentials_refresh_after_seconds = credentials_refresh_after_seconds
        self.credentials_refresh_before_expiry_seconds = credentials_refresh_before_expiry_seconds
        self._credentials_fetched_at = time.monotonic()
        self._credentials_expires_at = _coerce_expires_at(credentials_expires_at)
        lower_ep = endpoint_url.lower()
        if "myqcloud.com" in lower_ep or "aliyuncs.com" in lower_ep:
            # Tencent COS (DogeCloud OSS) and Aliyun OSS require virtual-hosted-style addressing.
            # Keep multipart chunk size at the 5MB S3 minimum and concurrency low so cross-border
            # GitHub runners do not trigger COS UserNetworkTooSlow during peak hours. Callers may
            # raise multipart_threshold to force a single PUT for files that are small enough to
            # survive a slow trans-Pacific link in one request (UploadPart gets aborted by COS).
            cfg_file = tempfile.NamedTemporaryFile(
                mode="w",
                encoding="utf-8",
                prefix="tako-aws-cfg-",
                suffix=".ini",
                delete=False,
            )
            cfg_file.write(
                f"[default]\nregion = {region}\nretry_mode = standard\nmax_attempts = 6\n"
                "s3 =\n"
                "    addressing_style = virtual\n"
                "    multipart_chunksize = 5MB\n"
                f"    multipart_threshold = {multipart_threshold_mb}MB\n"
                f"    max_concurrent_requests = {max_concurrency}\n"
            )
            cfg_file.close()
            self.env["AWS_CONFIG_FILE"] = cfg_file.name

    def _apply_refreshed_credentials(self, result: object) -> None:
        refreshed = _normalize_credentials_refresh_result(result)
        self.env.update({k: v for k, v in refreshed.env_overrides.items() if v is not None})
        self._credentials_fetched_at = time.monotonic()
        self._credentials_expires_at = _coerce_expires_at(refreshed.expires_at)

    def _credentials_refresh_due(self) -> bool:
        if self.credentials_refresher is None:
            return False
        if time.monotonic() - self._credentials_fetched_at >= self.credentials_refresh_after_seconds:
            return True
        if self._credentials_expires_at is not None:
            if self._credentials_expires_at - time.time() <= self.credentials_refresh_before_expiry_seconds:
                return True
        return False

    def _refresh_credentials(self, *, reason: str, strict: bool = False) -> bool:
        if self.credentials_refresher is None:
            return False
        try:
            result = self.credentials_refresher()
            self._apply_refreshed_credentials(result)
        except Exception as exc:
            if strict:
                raise
            print(
                f"[warn] DogeCloud STS credential refresh failed ({reason}): {exc}",
                file=sys.stderr,
            )
            return False
        print(f"[auth] refreshed DogeCloud STS credentials ({reason})", file=sys.stderr)
        return True

    def _maybe_refresh_credentials(self) -> None:
        if not self._credentials_refresh_due():
            return
        self._refresh_credentials(reason="proactive TTL/expiry threshold", strict=False)

    def _base_cmd(self) -> list[str]:
        return [
            "aws",
            "--endpoint-url",
            self.endpoint_url,
            "--region",
            self.region,
        ]

    def _run_with_timeout(
        self,
        cmd: list[str],
        *,
        key: str,
        timeout: float,
        capture: bool,
        check: bool,
        attempts: int = AWS_MAX_ATTEMPTS,
    ) -> subprocess.CompletedProcess:
        """Run an aws CLI command with a hard per-attempt timeout. TimeoutExpired is
        retried (up to `attempts` total tries); expired/invalid STS credentials trigger a
        single credentials_refresher call and retry; non-zero exits otherwise follow `check`.
        Raises RuntimeError naming the object key and elapsed seconds when timeouts exhaust."""
        last_timeout: subprocess.TimeoutExpired | None = None
        start = time.monotonic()
        total_attempts = max(1, attempts)
        attempt = 1
        auth_refreshed = False
        while attempt <= total_attempts:
            self._maybe_refresh_credentials()
            try:
                if capture:
                    res = subprocess.run(
                        cmd, capture_output=True, text=True, check=check, env=self.env, timeout=timeout
                    )
                else:
                    res = subprocess.run(cmd, check=check, env=self.env, timeout=timeout)
            except subprocess.TimeoutExpired as exc:
                last_timeout = exc
                if attempt < total_attempts:
                    print(
                        f"[retry] aws operation timed out after {timeout:.0f}s for {key} "
                        f"(attempt {attempt}/{attempts}); retrying...",
                        file=sys.stderr,
                    )
                attempt += 1
                continue
            except subprocess.CalledProcessError as exc:
                if (
                    not auth_refreshed
                    and self.credentials_refresher is not None
                    and _is_expired_credentials_error(exc)
                ):
                    auth_refreshed = True
                    if self._refresh_credentials(
                        reason=f"expired credentials during aws operation for {key}",
                        strict=False,
                    ):
                        print(
                            f"[retry] aws operation for {key} failed with expired credentials; "
                            "credentials refreshed, retrying...",
                            file=sys.stderr,
                        )
                        continue
                raise

            if (
                res.returncode != 0
                and not auth_refreshed
                and self.credentials_refresher is not None
                and _is_expired_credentials_error(res.stderr or "")
            ):
                auth_refreshed = True
                if self._refresh_credentials(
                    reason=f"expired credentials during aws operation for {key}",
                    strict=False,
                ):
                    print(
                        f"[retry] aws operation for {key} failed with expired credentials; "
                        "credentials refreshed, retrying...",
                        file=sys.stderr,
                    )
                    continue
            return res

        elapsed = time.monotonic() - start
        assert last_timeout is not None
        raise RuntimeError(
            f"aws operation for {key} timed out after {elapsed:.0f}s total "
            f"({total_attempts} attempts x {timeout:.0f}s cap)"
        ) from last_timeout

    def head_object(self, key: str) -> dict | None:
        cmd = self._base_cmd() + [
            "s3api",
            "head-object",
            "--bucket",
            self.bucket,
            "--key",
            key,
        ]
        res = self._run_with_timeout(cmd, key=key, timeout=API_TIMEOUT_SECONDS, capture=True, check=False)
        if res.returncode != 0:
            return None
        try:
            return json.loads(res.stdout)
        except json.JSONDecodeError:
            return {}

    def upload_file(
        self,
        local_path: Path,
        key: str,
        *,
        cache_control: str,
        content_type: str | None = None,
        metadata: dict[str, str] | None = None,
    ) -> None:
        cmd = self._base_cmd() + [
            "s3",
            "cp",
            str(local_path),
            f"s3://{self.bucket}/{key}",
            "--cache-control",
            cache_control,
        ]
        if content_type:
            cmd.extend(["--content-type", content_type])
        if metadata:
            meta_str = ",".join(f"{k}={v}" for k, v in metadata.items())
            cmd.extend(["--metadata", meta_str])
        size = local_path.stat().st_size if local_path.exists() else 0
        timeout = max(UPLOAD_TIMEOUT_SECONDS, int(size // UPLOAD_TIMEOUT_FLOOR_BPS))
        last_err: Exception | None = None
        start = time.monotonic()
        attempt = 1
        auth_refreshed = False
        while attempt <= AWS_MAX_ATTEMPTS:
            self._maybe_refresh_credentials()
            try:
                # Capture stderr only so aws s3 cp progress on stdout keeps streaming live
                # in CI logs; errors such as InvalidAccessKeyId are written to stderr.
                res = subprocess.run(
                    cmd, stderr=subprocess.PIPE, text=True, env=self.env, timeout=timeout
                )
                if res.returncode != 0:
                    raise subprocess.CalledProcessError(
                        res.returncode, cmd, output=None, stderr=res.stderr
                    )
                return
            except subprocess.TimeoutExpired as exc:
                last_err = exc
                detail = _error_output_text(exc).strip()
                if detail:
                    print(detail, file=sys.stderr)
                if attempt < AWS_MAX_ATTEMPTS:
                    print(
                        f"[retry] upload attempt {attempt}/{AWS_MAX_ATTEMPTS} failed for {key}; retrying...",
                        file=sys.stderr,
                    )
                attempt += 1
            except subprocess.CalledProcessError as exc:
                last_err = exc
                detail = _error_output_text(exc).strip()
                if detail:
                    print(detail, file=sys.stderr)
                if (
                    not auth_refreshed
                    and self.credentials_refresher is not None
                    and _is_expired_credentials_error(exc)
                ):
                    auth_refreshed = True
                    if self._refresh_credentials(
                        reason=f"expired credentials during upload for {key}",
                        strict=False,
                    ):
                        print(
                            f"[retry] upload for {key} failed with expired credentials; "
                            "credentials refreshed, retrying...",
                            file=sys.stderr,
                        )
                        continue
                if attempt < AWS_MAX_ATTEMPTS:
                    print(
                        f"[retry] upload attempt {attempt}/{AWS_MAX_ATTEMPTS} failed for {key}; retrying...",
                        file=sys.stderr,
                    )
                attempt += 1
        elapsed = time.monotonic() - start
        assert last_err is not None
        detail = _error_output_text(last_err).strip()
        suffix = f" | {detail}" if detail else ""
        raise RuntimeError(
            f"upload failed for {key} after {elapsed:.0f}s total "
            f"({AWS_MAX_ATTEMPTS} attempts x {timeout:.0f}s cap): {last_err}{suffix}"
        ) from last_err

    def list_objects(self, prefix: str) -> list[dict]:
        cmd = self._base_cmd() + [
            "s3api",
            "list-objects-v2",
            "--bucket",
            self.bucket,
            "--prefix",
            prefix,
        ]
        res = self._run_with_timeout(cmd, key=prefix, timeout=API_TIMEOUT_SECONDS, capture=True, check=True)
        if not res.stdout.strip():
            return []
        data = json.loads(res.stdout)
        return list(data.get("Contents") or [])

    def delete_object(self, key: str) -> None:
        cmd = self._base_cmd() + [
            "s3api",
            "delete-object",
            "--bucket",
            self.bucket,
            "--key",
            key,
        ]
        self._run_with_timeout(cmd, key=key, timeout=API_TIMEOUT_SECONDS, capture=True, check=True)


def download_timeout_for_size(expected_size: int | None) -> int:
    """Return the per-attempt download timeout for an artifact of `expected_size` bytes."""
    if isinstance(expected_size, int) and not isinstance(expected_size, bool) and expected_size > 0:
        scaled = math.ceil(expected_size / DOWNLOAD_TIMEOUT_FLOOR_BPS) + 60
        return min(DOWNLOAD_MAX_TIMEOUT_SECONDS, max(DOWNLOAD_TIMEOUT_SECONDS, scaled))
    return DOWNLOAD_UNKNOWN_SIZE_TIMEOUT_SECONDS


def _is_resume_unsupported(exc: subprocess.CalledProcessError) -> bool:
    if exc.returncode == CURL_EXIT_RANGE_UNSUPPORTED:
        return True
    stderr = exc.stderr if isinstance(exc.stderr, str) else ""
    return exc.returncode == CURL_EXIT_HTTP_ERROR and "416" in stderr


def _describe_download_error(exc: Exception) -> str:
    if isinstance(exc, subprocess.CalledProcessError):
        detail = f"curl exit code {exc.returncode}"
        stderr = exc.stderr.strip() if isinstance(exc.stderr, str) else ""
        if stderr:
            detail = f"{detail}: {stderr}"
        return detail
    return str(exc)


def _partial_size(dest: Path) -> int:
    try:
        return dest.stat().st_size if dest.exists() else 0
    except OSError:
        return 0


def _discard_partial(dest: Path) -> None:
    try:
        dest.unlink()
    except FileNotFoundError:
        pass


def download_file(url: str, dest: Path, expected_size: int | None = None) -> None:
    size_hint = (
        expected_size
        if isinstance(expected_size, int) and not isinstance(expected_size, bool) and expected_size > 0
        else None
    )
    attempt_timeout = download_timeout_for_size(size_hint)
    subprocess_timeout = attempt_timeout + 30

    resume = False
    existing_size = _partial_size(dest)
    if existing_size > 0:
        if size_hint is not None and existing_size >= size_hint:
            # A leftover at or beyond the declared size is untrustworthy (truncated/corrupt or
            # already complete); discard it and start clean instead of risking a 416.
            _discard_partial(dest)
        else:
            resume = True

    last_err: Exception | None = None
    start = time.monotonic()
    for attempt in range(1, DOWNLOAD_MAX_ATTEMPTS + 1):
        cmd = [
            "curl",
            "-fL",
            "--connect-timeout",
            "20",
            "--max-time",
            str(attempt_timeout),
            "--speed-limit",
            str(DOWNLOAD_STALL_SPEED_LIMIT_BPS),
            "--speed-time",
            str(DOWNLOAD_STALL_SPEED_TIME_SECONDS),
            "-sS",
            "-o",
            str(dest),
        ]
        if resume:
            cmd.extend(["-C", "-"])
        cmd.append(url)
        try:
            subprocess.run(cmd, check=True, capture_output=True, text=True, timeout=subprocess_timeout)
            return
        except subprocess.CalledProcessError as exc:
            last_err = exc
            if _is_resume_unsupported(exc):
                # Server refused the range (exit 33 / HTTP 416): drop the partial file and
                # retry the whole artifact from byte 0.
                _discard_partial(dest)
                resume = False
            else:
                current_size = _partial_size(dest)
                if size_hint is not None and current_size >= size_hint:
                    _discard_partial(dest)
                    resume = False
                else:
                    resume = current_size > 0
        except subprocess.TimeoutExpired as exc:
            last_err = exc
            current_size = _partial_size(dest)
            if size_hint is not None and current_size >= size_hint:
                _discard_partial(dest)
                resume = False
            else:
                resume = current_size > 0

        if attempt < DOWNLOAD_MAX_ATTEMPTS:
            print(
                f"[retry] download attempt {attempt}/{DOWNLOAD_MAX_ATTEMPTS} failed for {url} "
                f"({_describe_download_error(last_err)}); "
                f"{'resuming' if resume else 'restarting'} after backoff...",
                file=sys.stderr,
            )
            time.sleep(DOWNLOAD_RETRY_BACKOFF_SECONDS * attempt)

    elapsed = time.monotonic() - start
    downloaded = _partial_size(dest)
    assert last_err is not None
    raise RuntimeError(
        f"download failed for {url} after {DOWNLOAD_MAX_ATTEMPTS} attempts "
        f"({elapsed:.0f}s total, {downloaded} bytes downloaded): {_describe_download_error(last_err)}"
    ) from last_err


def mirror_manifest_to_r2(
    manifest: dict,
    s3: S3Client,
    mirror_base: str | None,
    apps_to_mirror: set[str],
    key_prefix: str = DEFAULT_KEY_PREFIX,
    keep_versions: int = DEFAULT_KEEP_VERSIONS,
    dry_run: bool = False,
    skip_prune: bool = False,
    doge_s3: S3Client | None = None,
) -> dict:
    """Mirror desktop installers from manifest into the primary bucket, plus the China-facing
    DogeCloud OSS bucket when `doge_s3` is configured.

    When DogeCloud OSS is configured, an artifact is only considered ready (and its `url` only
    rewritten to the China CDN mirror) once the same key exists with matching size in BOTH the
    primary bucket and the DogeCloud bucket. A primary-only hit is never skipped for DogeCloud.
    """
    apps = manifest.get("apps") or {}
    for app_id, app_entry in apps.items():
        if app_id.lower() not in apps_to_mirror:
            continue
        platforms = app_entry.get("platforms") or {}
        for plat, art in platforms.items():
            # Prefer upstream/GitHub fallbackUrl as the download source so runner syncs
            # do not burn domestic OSS traffic (e.g., dsh-tako OSS -> GitHub Release).
            prev_url = str(art.get("url") or "").strip()
            existing_fallback = str(art.get("fallbackUrl") or "").strip()
            official_url = existing_fallback or prev_url
            version = str(art.get("version") or app_entry.get("version") or "").strip()
            if not official_url or not version:
                continue

            key = build_object_key(key_prefix, app_id, plat, version, official_url)
            expected_size = art.get("size") if isinstance(art.get("size"), int) else None
            head = None if dry_run else s3.head_object(key)

            primary_ready = False
            obj_sha256 = art.get("sha256")
            obj_size = expected_size

            if head is not None:
                remote_size = head.get("ContentLength")
                if expected_size is None or remote_size == expected_size:
                    print(f"[skip] {key} already exists in s3://{s3.bucket} ({remote_size} bytes)")
                    primary_ready = True
                    meta = {k.lower(): v for k, v in (head.get("Metadata") or {}).items()}
                    if not obj_sha256 and meta.get("sha256"):
                        obj_sha256 = meta["sha256"]
                    if isinstance(remote_size, int) and remote_size > 0:
                        obj_size = remote_size

            doge_ready = True
            if doge_s3 is not None:
                doge_ready = False
                doge_head = doge_s3.head_object(key)
                if doge_head is not None:
                    doge_size = doge_head.get("ContentLength")
                    if expected_size is None or doge_size == expected_size:
                        print(
                            f"[skip] {key} already exists in DogeCloud OSS "
                            f"s3://{doge_s3.bucket} ({doge_size} bytes)"
                        )
                        doge_ready = True

            obj_ready = primary_ready and doge_ready
            if not primary_ready or not doge_ready:
                if dry_run:
                    if not primary_ready:
                        print(f"[dry-run] would mirror {official_url} -> s3://{s3.bucket}/{key}")
                    if not doge_ready and doge_s3 is not None:
                        print(
                            f"[dry-run] would mirror {official_url} -> "
                            f"DogeCloud OSS s3://{doge_s3.bucket}/{key}"
                        )
                    obj_ready = True
                else:
                    with tempfile.TemporaryDirectory(prefix="tako-r2-mirror-") as tmp_dir:
                        local_file = Path(tmp_dir) / os.path.basename(key)
                        print(f"[download] {app_id}/{plat} {version} <- {official_url}")
                        download_file(official_url, local_file, expected_size=expected_size)
                        actual_size, actual_sha256, actual_sha512 = compute_file_hashes(local_file)

                        expected_sha256 = str(art.get("sha256") or "").strip().lower()
                        expected_sha512 = str(art.get("sha512") or "").strip().lower()
                        if expected_sha256 and actual_sha256 != expected_sha256:
                            raise RuntimeError(
                                f"SHA-256 mismatch for {official_url}: expected {expected_sha256}, got {actual_sha256}"
                            )
                        if expected_sha512 and actual_sha512 != expected_sha512:
                            raise RuntimeError(
                                f"SHA-512 mismatch for {official_url}: expected {expected_sha512}, got {actual_sha512}"
                            )

                        if not primary_ready:
                            print(
                                f"[upload] s3://{s3.bucket}/{key} "
                                f"({actual_size} bytes, sha256={actual_sha256[:12]}...)"
                            )
                            s3.upload_file(
                                local_file,
                                key,
                                cache_control="public, max-age=31536000, immutable",
                                content_type="application/octet-stream",
                                metadata={"sha256": actual_sha256},
                            )
                            primary_ready = True
                        if not doge_ready and doge_s3 is not None:
                            print(
                                f"[upload] to DogeCloud OSS s3://{doge_s3.bucket}/{key} "
                                f"({actual_size} bytes, sha256={actual_sha256[:12]}...)"
                            )
                            doge_s3.upload_file(
                                local_file,
                                key,
                                cache_control="public, max-age=31536000, immutable",
                                content_type="application/octet-stream",
                                metadata={"sha256": actual_sha256},
                            )
                            doge_ready = True
                        obj_ready = primary_ready and doge_ready
                        obj_sha256 = actual_sha256
                        obj_size = actual_size

            if obj_ready:
                if obj_sha256:
                    art["sha256"] = obj_sha256
                if obj_size:
                    art["size"] = obj_size
                if mirror_base:
                    mirror_prefix = mirror_base.rstrip("/") + "/"
                    art["url"] = build_mirror_url(mirror_base, app_id, plat, version, official_url)
                    # Keep the previous primary URL as fallbackUrl when it is not already
                    # pointing at our mirror (e.g., dsh-tako falls back to Aliyun OSS Shanghai;
                    # claude/antigravity fall back to their official upstream URLs).
                    if prev_url and not prev_url.startswith(mirror_prefix):
                        art["fallbackUrl"] = prev_url
                    else:
                        art["fallbackUrl"] = official_url

                if not dry_run and not skip_prune:
                    clean_prefix = key_prefix.strip("/")
                    list_prefix = f"{clean_prefix}/{app_id}/{plat}/" if clean_prefix else f"{app_id}/{plat}/"
                    existing_objs = s3.list_objects(list_prefix)
                    stale_keys = select_keys_to_prune(existing_objs, version, keep_versions)
                    for stale in stale_keys:
                        print(f"[prune] deleting stale version object s3://{s3.bucket}/{stale}")
                        s3.delete_object(stale)

    return manifest


def mirror_companion_artifacts_to_r2(
    pinned: dict,
    s3: S3Client,
    key_prefix: str = DEFAULT_KEY_PREFIX,
    keep_versions: int = DEFAULT_KEEP_VERSIONS,
    dry_run: bool = False,
) -> list[str]:
    """Mirror companion binaries (e.g. Claude Code CLI `.zst` archives) declared in pinned-versions.json.

    Object layout: `<key_prefix>/<companion_id>/<version>/<platform>/<filename>`, e.g.:
    `apps/claude-code/2.1.331/win32-x64/claude.exe.zst`
    so Tako Switch's local `/claude-code-releases/` proxy can serve them at China CDN speed.
    """
    mirrored_keys: list[str] = []
    apps = pinned.get("apps") or {}
    clean_prefix = key_prefix.strip("/")
    with tempfile.TemporaryDirectory(prefix="tako-mirror-companion-") as tmpdir:
        tmp_root = Path(tmpdir)
        for app_entry in apps.values():
            companions = app_entry.get("companionArtifacts") or {}
            for comp_id, comp_entry in companions.items():
                version = str(comp_entry.get("version") or "").strip()
                platforms = comp_entry.get("platforms") or {}
                if not version or not platforms:
                    continue
                for plat, art in platforms.items():
                    official_url = str(art.get("url") or "").strip()
                    if not official_url:
                        continue
                    basename = os.path.basename(urllib.parse.urlparse(official_url).path)
                    if not basename:
                        continue
                    key = (
                        f"{clean_prefix}/{comp_id}/{version}/{plat}/{basename}"
                        if clean_prefix
                        else f"{comp_id}/{version}/{plat}/{basename}"
                    )
                    expected_size = art.get("size")
                    expected_sha256 = str(art.get("sha256") or "").strip().lower()
                    existing = s3.head_object(key)
                    existing_size = existing.get("ContentLength") if existing else None
                    if existing and (not expected_size or existing_size == expected_size):
                        print(f"[skip] companion {key} already exists in s3://{s3.bucket} ({existing_size} bytes)")
                        mirrored_keys.append(key)
                        continue
                    if dry_run:
                        print(f"[dry-run] would mirror companion {official_url} -> s3://{s3.bucket}/{key}")
                        mirrored_keys.append(key)
                        continue
                    dest = tmp_root / f"{comp_id}-{plat}-{basename}"
                    print(f"[download] companion {official_url}")
                    download_file(official_url, dest, expected_size=expected_size)
                    actual_size, actual_sha256, _ = compute_file_hashes(dest)
                    if expected_sha256 and actual_sha256 != expected_sha256:
                        raise RuntimeError(
                            f"Companion SHA256 mismatch for {key}: expected {expected_sha256}, got {actual_sha256}"
                        )
                    if expected_size and actual_size != expected_size:
                        raise RuntimeError(
                            f"Companion size mismatch for {key}: expected {expected_size}, got {actual_size}"
                        )
                    print(f"[upload] companion s3://{s3.bucket}/{key} ({actual_size} bytes)")
                    s3.upload_file(
                        dest,
                        key,
                        cache_control="public, max-age=31536000, immutable",
                    )
                    mirrored_keys.append(key)
                    try:
                        dest.unlink()
                    except OSError:
                        pass
                if not dry_run:
                    # Prune stale companion versions under `<prefix>/<comp_id>/`
                    comp_prefix = f"{clean_prefix}/{comp_id}/" if clean_prefix else f"{comp_id}/"
                    objs = s3.list_objects(comp_prefix)
                    by_ver: dict[str, tuple[str, list[str]]] = {}
                    for obj in objs:
                        okey = str(obj.get("Key") or "")
                        if not okey.startswith(comp_prefix):
                            continue
                        rest = okey[len(comp_prefix) :]
                        seg = rest.split("/", 1)[0]
                        if not seg:
                            continue
                        lm = str(obj.get("LastModified") or "")
                        prev_lm, keys = by_ver.get(seg, ("", []))
                        keys.append(okey)
                        by_ver[seg] = (max(prev_lm, lm), keys)
                    keep = max(1, keep_versions)
                    if len(by_ver) > keep:
                        retained = {version} if version in by_ver else set()
                        others = sorted(
                            ((v, m[0]) for v, m in by_ver.items() if v not in retained),
                            key=lambda item: (item[1], item[0]),
                            reverse=True,
                        )
                        for v, _ in others:
                            if len(retained) >= keep:
                                break
                            retained.add(v)
                        for v, (_, keys) in by_ver.items():
                            if v not in retained:
                                for stale in sorted(keys):
                                    print(f"[prune] deleting stale companion s3://{s3.bucket}/{stale}")
                                    s3.delete_object(stale)
    return mirrored_keys


def mirror_agy_cli_manifests_to_r2(
    manifests_dir: Path,
    s3: S3Client,
    mirror_base: str | None = None,
    key_prefix: str = DEFAULT_KEY_PREFIX,
    manifest_s3_prefix: str = "tako-switch/agy-cli/manifests",
    keep_versions: int = DEFAULT_KEEP_VERSIONS,
    dry_run: bool = False,
    doge_s3: S3Client | None = None,
    doge_uploaded_manifests: list[str] | None = None,
    primary_is_doge: bool = False,
) -> list[str]:
    """Mirror approved agy-cli archives referenced by `<manifests_dir>/<platform>.json` into S3/R2,
    safely rewrite each platform manifest's `url` to the China CDN mirror (keeping the official
    pinned GCS URL as `fallbackUrl`), update `index.json`, and upload all manifest JSON files.

    Object layout:
      - Binary archive : `<key_prefix>/agy-cli/<platform>/<version>/<filename>`
      - Platform JSON  : `<manifest_s3_prefix>/<platform>.json` (e.g. `tako-switch/agy-cli/manifests/darwin_arm64.json`)
      - Index JSON     : `<manifest_s3_prefix>/index.json`
    """
    if not manifests_dir.is_dir():
        return []

    mirrored_keys: list[str] = []
    clean_prefix = key_prefix.strip("/")
    clean_manifest_prefix = manifest_s3_prefix.strip("/")
    mirror_prefix = mirror_base.rstrip("/") + "/" if mirror_base else None
    updated_platforms: dict[str, dict] = {}
    platform_files = sorted(
        p for p in manifests_dir.glob("*.json") if p.name != "index.json"
    )

    for mf_path in platform_files:
        plat = mf_path.stem
        data = json.loads(mf_path.read_text(encoding="utf-8"))
        version = str(data.get("version") or "").strip()
        prev_url = str(data.get("url") or "").strip()
        fallback_url = str(data.get("fallbackUrl") or "").strip()
        official_url = (
            fallback_url
            if (mirror_prefix and prev_url.startswith(mirror_prefix) and fallback_url)
            else prev_url
        )
        if not version or not official_url:
            continue

        key = build_object_key(key_prefix, "agy-cli", plat, version, official_url)
        expected_size = data.get("size")
        expected_sha512 = str(data.get("sha512") or "").strip().lower()
        head = s3.head_object(key)
        primary_ready = False
        obj_size = expected_size

        if head is not None:
            remote_size = head.get("ContentLength")
            if expected_size is None or remote_size == expected_size:
                print(f"[skip] agy-cli {key} already exists in s3://{s3.bucket} ({remote_size} bytes)")
                primary_ready = True
                if isinstance(remote_size, int) and remote_size > 0:
                    obj_size = remote_size

        doge_ready = True
        if doge_s3 is not None:
            doge_ready = False
            doge_head = doge_s3.head_object(key)
            if doge_head is not None:
                doge_size = doge_head.get("ContentLength")
                if expected_size is None or doge_size == expected_size:
                    print(
                        f"[skip] agy-cli {key} already exists in DogeCloud OSS "
                        f"s3://{doge_s3.bucket} ({doge_size} bytes)"
                    )
                    doge_ready = True

        obj_ready = primary_ready
        if not primary_ready or not doge_ready:
            if dry_run:
                if not primary_ready:
                    print(f"[dry-run] would mirror agy-cli {official_url} -> s3://{s3.bucket}/{key}")
                if not doge_ready and doge_s3 is not None:
                    print(
                        f"[dry-run] would mirror agy-cli {official_url} -> "
                        f"DogeCloud OSS s3://{doge_s3.bucket}/{key}"
                    )
                obj_ready = True
            else:
                with tempfile.TemporaryDirectory(prefix="tako-mirror-agy-cli-") as tmpdir:
                    local_file = Path(tmpdir) / os.path.basename(key)
                    print(f"[download] agy-cli/{plat} {version} <- {official_url}")
                    download_file(official_url, local_file, expected_size=expected_size)
                    actual_size, actual_sha256, actual_sha512 = compute_file_hashes(local_file)
                    if expected_sha512 and actual_sha512 != expected_sha512:
                        raise RuntimeError(
                            f"agy-cli SHA-512 mismatch for {official_url}: "
                            f"expected {expected_sha512}, got {actual_sha512}"
                        )
                    if expected_size and actual_size != expected_size:
                        raise RuntimeError(
                            f"agy-cli size mismatch for {official_url}: "
                            f"expected {expected_size}, got {actual_size}"
                        )
                    if not primary_ready:
                        print(
                            f"[upload] agy-cli s3://{s3.bucket}/{key} "
                            f"({actual_size} bytes, sha512={actual_sha512[:12]}...)"
                        )
                        s3.upload_file(
                            local_file,
                            key,
                            cache_control="public, max-age=31536000, immutable",
                            content_type="application/octet-stream",
                            metadata={"sha256": actual_sha256},
                        )
                        primary_ready = True
                    if not doge_ready and doge_s3 is not None:
                        print(
                            f"[upload] agy-cli to DogeCloud OSS s3://{doge_s3.bucket}/{key} "
                            f"({actual_size} bytes, sha512={actual_sha512[:12]}...)"
                        )
                        doge_s3.upload_file(
                            local_file,
                            key,
                            cache_control="public, max-age=31536000, immutable",
                            content_type="application/octet-stream",
                            metadata={"sha256": actual_sha256},
                        )
                        doge_ready = True
                    obj_ready = primary_ready
                    obj_size = actual_size

        if obj_ready:
            mirrored_keys.append(key)
            if obj_size:
                data["size"] = obj_size
            if mirror_base:
                data["url"] = build_mirror_url(mirror_base, "agy-cli", plat, version, official_url)
                if prev_url and not prev_url.startswith(mirror_prefix or ""):
                    data["fallbackUrl"] = prev_url
                else:
                    data["fallbackUrl"] = official_url
            updated_platforms[plat] = data
            if not dry_run:
                mf_path.write_text(
                    json.dumps(data, indent=2, ensure_ascii=False) + "\n",
                    encoding="utf-8",
                )
                list_prefix = (
                    f"{clean_prefix}/agy-cli/{plat}/" if clean_prefix else f"agy-cli/{plat}/"
                )
                existing_objs = s3.list_objects(list_prefix)
                stale_keys = select_keys_to_prune(existing_objs, version, keep_versions)
                for stale in stale_keys:
                    print(f"[prune] deleting stale agy-cli object s3://{s3.bucket}/{stale}")
                    s3.delete_object(stale)

    # Refresh index.json if present so it mirrors the updated URLs/sizes.
    index_path = manifests_dir / "index.json"
    if index_path.is_file() and updated_platforms:
        index_data = json.loads(index_path.read_text(encoding="utf-8"))
        idx_plats = index_data.setdefault("platforms", {})
        for plat, pdata in updated_platforms.items():
            entry = dict(idx_plats.get(plat) or {})
            entry["url"] = pdata["url"]
            if pdata.get("fallbackUrl"):
                entry["fallbackUrl"] = pdata["fallbackUrl"]
            if pdata.get("sha512"):
                entry["sha512"] = pdata["sha512"]
            if pdata.get("size"):
                entry["size"] = pdata["size"]
            idx_plats[plat] = entry
        if not dry_run:
            index_path.write_text(
                json.dumps(index_data, indent=2, ensure_ascii=False) + "\n",
                encoding="utf-8",
            )

    if not dry_run and clean_manifest_prefix:
        all_manifest_files = sorted(manifests_dir.glob("*.json"))
        for mf_path in all_manifest_files:
            mf_key = f"{clean_manifest_prefix}/{mf_path.name}"
            s3.upload_file(
                mf_path,
                mf_key,
                cache_control="public, max-age=300",
                content_type="application/json; charset=utf-8",
            )
            print(f"[upload] s3://{s3.bucket}/{mf_key}")
            if primary_is_doge and doge_uploaded_manifests is not None:
                doge_uploaded_manifests.append(mf_key)
            if doge_s3 is not None:
                try:
                    doge_s3.upload_file(
                        mf_path,
                        mf_key,
                        cache_control="public, max-age=120",
                        content_type="application/json; charset=utf-8",
                    )
                    print(f"[upload] synced agy-cli manifest directly to DogeCloud OSS s3://{doge_s3.bucket}/{mf_key}")
                    if doge_uploaded_manifests is not None:
                        doge_uploaded_manifests.append(mf_key)
                except Exception as exc:
                    print(f"[warn] direct DogeCloud agy-cli manifest sync skipped for {mf_path.name}: {exc}", file=sys.stderr)

    return mirrored_keys


def configure_line_buffered_output() -> None:
    """Flush stdout/stderr per line so CI logs survive abrupt job timeouts.

    GitHub Actions captures Python stdout through a pipe, where CPython defaults to
    block buffering. If a long desktop-installer job is cancelled mid-upload, buffered
    ``[download]``/``[skip]``/``[upload]`` lines are lost and only subprocess progress
    output remains. Line buffering emits every log line immediately.
    """
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if reconfigure is None:
            continue
        try:
            reconfigure(line_buffering=True)
        except (AttributeError, ValueError, OSError):
            pass


def main(argv: list[str] | None = None) -> int:
    configure_line_buffered_output()
    parser = argparse.ArgumentParser(description="Mirror Tako Switch installers into Cloudflare R2")
    parser.add_argument(
        "--channel",
        choices=("stable", "canary"),
        default=os.environ.get("TAKO_RELEASE_CHANNEL", "stable"),
        help="Release channel to mirror: stable (manifest.json) or canary (manifest-canary.json, never prunes stable)",
    )
    parser.add_argument(
        "--manifest",
        default=None,
        help="Path to manifest JSON (default: manifest/manifest.json for stable, manifest/manifest-canary.json for canary)",
    )
    parser.add_argument("--bucket", default=os.environ.get("R2_BUCKET", ""), help="R2 bucket name")
    parser.add_argument("--endpoint-url", default=os.environ.get("R2_ENDPOINT_URL", ""), help="R2 S3 endpoint URL")
    parser.add_argument(
        "--mirror-base",
        default=os.environ.get("MIRROR_APPS_BASE") or os.environ.get("TAKO_MIRROR_BASE") or "",
        help="Public China CDN base URL pointing at `<bucket>/<prefix>` (e.g. https://dl.lven.asia/apps)",
    )
    parser.add_argument(
        "--apps",
        default=os.environ.get("MIRROR_APPS", ",".join(DEFAULT_MIRROR_APPS)),
        help="Comma-separated app IDs to mirror (default: dsh-tako,claude,antigravity)",
    )
    parser.add_argument(
        "--key-prefix",
        default=os.environ.get("R2_KEY_PREFIX", DEFAULT_KEY_PREFIX),
        help="Object key prefix inside bucket (default: apps)",
    )
    parser.add_argument(
        "--keep-versions",
        type=int,
        default=int(os.environ.get("R2_KEEP_VERSIONS", str(DEFAULT_KEEP_VERSIONS))),
        help="Number of recent versions to retain per app/platform (default: 2)",
    )
    parser.add_argument(
        "--upload-manifest-key",
        default=None,
        help="Optional bucket key to also upload updated manifest JSON (default depends on --channel)",
    )
    parser.add_argument(
        "--prev-manifest",
        default="",
        help="Optional path to previous manifest.json; preserves generatedAt when apps did not change",
    )
    parser.add_argument(
        "--pinned",
        default="",
        help="Optional path to manifest/pinned-versions.json to also mirror companion binaries (e.g. claude-code)",
    )
    parser.add_argument(
        "--agy-cli-manifests-dir",
        default=os.environ.get("AGY_CLI_MANIFESTS_DIR", ""),
        help="Optional path to manifest/agy-cli/manifests directory to mirror agy-cli binaries and upload platform manifests",
    )
    parser.add_argument(
        "--agy-cli-manifest-prefix",
        default=os.environ.get("R2_AGY_CLI_MANIFEST_PREFIX", "tako-switch/agy-cli/manifests"),
        help="Bucket key prefix for agy-cli manifests (default: tako-switch/agy-cli/manifests)",
    )
    parser.add_argument(
        "--only-agy-cli",
        action="store_true",
        help="Only mirror and sync agy-cli archives/manifests without touching desktop apps or manifest.json",
    )
    parser.add_argument(
        "--prefer-doge",
        action="store_true",
        help="Upload directly to DogeCloud OSS instead of R2 (only recommended from China-local runners)",
    )
    parser.add_argument("--dry-run", action="store_true", help="Plan actions without uploading/pruning")
    args = parser.parse_args(argv)
    is_canary = args.channel == "canary"
    if args.manifest is None:
        args.manifest = "manifest/manifest-canary.json" if is_canary else "manifest/manifest.json"
    if args.upload_manifest_key is None:
        args.upload_manifest_key = (
            os.environ.get("R2_CANARY_MANIFEST_KEY", "tako-switch/manifest-canary.json")
            if is_canary
            else os.environ.get("R2_MANIFEST_KEY", "tako-switch/manifest.json")
        )

    doge_ak = os.environ.get("DOGE_ACCESS_KEY", "").strip()
    doge_sk = os.environ.get("DOGE_SECRET_KEY", "").strip()
    doge_bucket = os.environ.get("DOGE_OSS_BUCKET", "").strip()

    s3_bucket = args.bucket.strip()
    s3_endpoint = args.endpoint_url.strip()
    s3_region = infer_s3_region(s3_endpoint, os.environ.get("AWS_DEFAULT_REGION"))
    env_overrides: dict[str, str] | None = None
    doge_sts_meta: dict[str, object] = {}

    use_doge = (args.prefer_doge or not (s3_bucket and s3_endpoint)) and bool(
        doge_ak and doge_sk and doge_bucket
    )
    if use_doge:
        print(f"[auth] exchanging DogeCloud STS token for OSS space '{doge_bucket}'")
        s3_bucket, s3_endpoint, s3_region, env_overrides = fetch_dogecloud_s3_credentials(
            doge_ak, doge_sk, doge_bucket, metadata=doge_sts_meta
        )
        print(f"[auth] DogeCloud S3 target: s3://{s3_bucket} ({s3_endpoint}, region={s3_region})")
    elif not s3_bucket or not s3_endpoint:
        print(
            "Neither R2 (R2_BUCKET/R2_ENDPOINT_URL) nor DogeCloud OSS "
            "(DOGE_ACCESS_KEY/DOGE_SECRET_KEY/DOGE_OSS_BUCKET) configured; skipping mirror.",
            file=sys.stderr,
        )
        return 0

    s3 = S3Client(
        bucket=s3_bucket,
        endpoint_url=s3_endpoint,
        region=s3_region,
        env_overrides=env_overrides,
        credentials_refresher=(
            make_dogecloud_credentials_refresher(doge_ak, doge_sk, doge_bucket)
            if use_doge
            else None
        ),
        credentials_expires_at=_coerce_expires_at(doge_sts_meta.get("expires_at")),
    )
    mirror_base = args.mirror_base.strip() or None

    doge_sync_client: S3Client | None = None
    if not args.dry_run and not use_doge and doge_ak and doge_sk and doge_bucket:
        try:
            doge_sync_meta: dict[str, object] = {}
            d_bucket, d_ep, d_reg, d_env = fetch_dogecloud_s3_credentials(
                doge_ak, doge_sk, doge_bucket, metadata=doge_sync_meta
            )
            doge_sync_client = S3Client(
                bucket=d_bucket,
                endpoint_url=d_ep,
                region=d_reg,
                env_overrides=d_env,
                credentials_refresher=make_dogecloud_credentials_refresher(
                    doge_ak, doge_sk, doge_bucket
                ),
                credentials_expires_at=_coerce_expires_at(doge_sync_meta.get("expires_at")),
            )
        except Exception as exc:
            # The China CDN (dl.lven.asia) is backed by DogeCloud OSS. Without a usable domestic
            # bucket client we cannot verify or backfill domestic objects, so publishing mirror
            # URLs would risk pointing the manifest at 404s. Fail fast instead.
            print(
                f"[error] DogeCloud OSS is configured but its S3 client could not be created: {exc}",
                file=sys.stderr,
            )
            return 1

    doge_manifest_keys: list[str] = []

    if not args.only_agy_cli:
        manifest_path = Path(args.manifest)
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        apps_to_mirror = parse_app_filter(args.apps)

        updated = mirror_manifest_to_r2(
            manifest=manifest,
            s3=s3,
            mirror_base=mirror_base,
            apps_to_mirror=apps_to_mirror,
            key_prefix=args.key_prefix,
            keep_versions=args.keep_versions,
            dry_run=args.dry_run,
            skip_prune=is_canary,
            doge_s3=doge_sync_client,
        )

        if args.pinned:
            pinned_path = Path(args.pinned)
            if pinned_path.exists():
                pinned_data = json.loads(pinned_path.read_text(encoding="utf-8"))
                mirror_companion_artifacts_to_r2(
                    pinned=pinned_data,
                    s3=s3,
                    key_prefix=args.key_prefix,
                    keep_versions=args.keep_versions,
                    dry_run=args.dry_run,
                )

        if args.prev_manifest:
            prev_path = Path(args.prev_manifest)
            if prev_path.exists():
                try:
                    prev = json.loads(prev_path.read_text(encoding="utf-8"))
                    if prev.get("apps") == updated.get("apps") and prev.get("generatedAt"):
                        updated["generatedAt"] = prev["generatedAt"]
                except Exception:
                    pass

        if not args.dry_run:
            manifest_path.write_text(
                json.dumps(updated, indent=2, ensure_ascii=False) + "\n",
                encoding="utf-8",
            )
            if args.upload_manifest_key:
                manifest_key = args.upload_manifest_key.lstrip("/")
                s3.upload_file(
                    manifest_path,
                    manifest_key,
                    cache_control="public, max-age=300",
                    content_type="application/json; charset=utf-8",
                )
                print(f"[upload] s3://{s3.bucket}/{manifest_key}")
                if use_doge:
                    doge_manifest_keys.append(manifest_key)
                # Also overwrite the tiny mutable manifest.json directly into DogeCloud Shanghai OSS
                # so mirror-storage never serves a stale cached manifest after a new upstream release.
                if doge_sync_client is not None:
                    try:
                        doge_sync_client.upload_file(
                            manifest_path,
                            manifest_key,
                            cache_control="public, max-age=120",
                            content_type="application/json; charset=utf-8",
                        )
                        print(
                            f"[upload] synced manifest directly to DogeCloud OSS "
                            f"s3://{doge_sync_client.bucket}/{manifest_key}"
                        )
                        doge_manifest_keys.append(manifest_key)
                    except Exception as exc:
                        print(f"[warn] direct DogeCloud manifest sync skipped: {exc}", file=sys.stderr)

    if args.agy_cli_manifests_dir:
        mirror_agy_cli_manifests_to_r2(
            manifests_dir=Path(args.agy_cli_manifests_dir),
            s3=s3,
            mirror_base=mirror_base,
            key_prefix=args.key_prefix,
            manifest_s3_prefix=args.agy_cli_manifest_prefix,
            keep_versions=args.keep_versions,
            dry_run=args.dry_run,
            doge_s3=doge_sync_client,
            doge_uploaded_manifests=doge_manifest_keys,
            primary_is_doge=use_doge,
        )

    if not args.dry_run and doge_manifest_keys and doge_ak and doge_sk:
        refresh_dogecloud_manifest_urls(
            doge_ak,
            doge_sk,
            doge_manifest_keys,
            mirror_base=mirror_base,
        )

    return 0


if __name__ == "__main__":
    sys.exit(main())
