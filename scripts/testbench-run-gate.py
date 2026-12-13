#!/usr/bin/env python3
"""TestBench $LAB_OUT adapter for Tako Switch Windows & macOS release gates.

Reuses the pure verification engines in `services/win-lab/win_lab` and
`services/mac-lab/mac_lab` without starting any standalone HTTP server,
SQLite store, or custom UI. All outputs follow the TestBench `$LAB_OUT`
contract (`summary.json` + JSON report + screenshots/i18n-diff artifacts).
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
from urllib.parse import urlparse
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
from typing import Any


REPO_ROOT = Path(__file__).resolve().parents[1]


def _utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _detect_platform(requested: str) -> str:
    req = (requested or "auto").strip().lower()
    if req in ("windows", "win", "win32"):
        return "windows"
    if req in ("macos", "darwin", "mac"):
        return "macos"
    if sys.platform.startswith("win"):
        return "windows"
    if sys.platform == "darwin":
        return "macos"
    raise SystemExit(f"[testbench-tako-gate] unsupported platform for auto-detect: {sys.platform}")


def _prepare_proxy_env(plat: str) -> None:
    https_proxy = (
        os.environ.get("HTTPS_PROXY")
        or os.environ.get("https_proxy")
        or os.environ.get("TESTBENCH_PROXY")
        or ""
    ).strip()
    if https_proxy:
        env_key = "WIN_LAB_EGRESS_PROXY" if plat == "windows" else "MAC_LAB_EGRESS_PROXY"
        if not os.environ.get(env_key):
            os.environ[env_key] = https_proxy
    no_proxy = os.environ.get("NO_PROXY") or os.environ.get("no_proxy") or ""
    extra_direct = ["127.0.0.1", "localhost", "172.17.66.0/24", "dl.lven.asia", "aliyuncs.com", "myqcloud.com"]
    existing = [x.strip() for x in no_proxy.split(",") if x.strip()]
    for item in extra_direct:
        if item not in existing:
            existing.append(item)
    merged = ",".join(existing)
    os.environ["NO_PROXY"] = merged
    os.environ["no_proxy"] = merged


def _status_ok(status: str, strict_warn: bool) -> bool:
    st = (status or "").strip().lower()
    if st in ("pass", "passed", "ok", "skipped"):
        return True
    if st in ("warn", "warning"):
        return not strict_warn
    return False


def _format_details(status: str, details: Any) -> str:
    prefix = f"[{status.upper()}] " if status else ""
    if isinstance(details, list):
        text = "；".join(str(x).strip() for x in details if str(x).strip())
    else:
        text = str(details or "").strip()
    return (prefix + text)[:600] if text else prefix.strip()


def _gate_result_to_checks(
    app_id: str,
    plat: str,
    gate_res: dict[str, Any],
    *,
    strict_warn: bool,
) -> list[dict[str, Any]]:
    checks: list[dict[str, Any]] = []
    ver = str(gate_res.get("version") or "").strip()
    ver_tag = f" v{ver}" if ver else ""
    gates = gate_res.get("gates") or {}
    labels = {
        "localization": "汉化门禁",
        "injection": "注入门禁",
        "anomalyAudit": "异常审计",
    }
    for key in ("localization", "injection", "anomalyAudit"):
        item = gates.get(key)
        if not isinstance(item, dict):
            continue
        st = str(item.get("status") or "error")
        checks.append(
            {
                "name": f"{app_id}{ver_tag} · {plat} {labels.get(key, key)}",
                "ok": _status_ok(st, strict_warn),
                "detail": _format_details(st, item.get("details")),
            }
        )
    return checks


def _smoke_result_to_check(
    app_id: str,
    plat: str,
    version: str,
    smoke_status: str,
    smoke_data: dict[str, Any],
    *,
    strict_warn: bool,
) -> dict[str, Any]:
    ver_tag = f" v{version}" if version else ""
    if smoke_data.get("skipped"):
        detail = f"[SKIPPED] {smoke_data.get('reason') or '已跳过实机冷启动'}"
    elif smoke_data.get("install_error"):
        detail = f"[FAIL] 安装失败: {str(smoke_data.get('install_error'))[:300]}"
    else:
        crashes = len(smoke_data.get("crash_events") or smoke_data.get("crash_reports") or [])
        survived = smoke_data.get("survived_sec", 0)
        peak = smoke_data.get("peak_processes", 0)
        detail = (
            f"[{smoke_status.upper()}] 存活 {survived}s / 峰值进程 {peak} / 崩溃事件 {crashes}"
        )
    return {
        "name": f"{app_id}{ver_tag} · {plat} Gate-4 冷启动冒烟",
        "ok": _status_ok(smoke_status, strict_warn),
        "detail": detail,
    }


def _copy_artifacts(src_dir: Path, lab_out: Path, prefix: str) -> list[str]:
    copied: list[str] = []
    if not src_dir.is_dir():
        return copied
    for child in sorted(src_dir.rglob("*")):
        if not child.is_file():
            continue
        dest_name = child.name if child.name.startswith(prefix) else f"{prefix}-{child.name}"
        dest = lab_out / dest_name
        shutil.copy2(child, dest)
        copied.append(dest.name)
    return copied


DEFAULT_BLOCKED_CDN_HOSTS = (
    "dl.lven.asia",
    "dsh-tako-dl.oss-cn-shanghai.aliyuncs.com",
)


def _blocked_cdn_hosts() -> tuple[str, ...]:
    raw = os.environ.get("TAKO_CDN_BLOCKLIST", "").strip()
    if not raw:
        return DEFAULT_BLOCKED_CDN_HOSTS
    return tuple(h.strip().lower() for h in raw.split(",") if h.strip())


def _is_blocked_cdn_url(url: str) -> bool:
    if not url:
        return False
    host = (urlparse(url).hostname or "").lower()
    if not host:
        return False
    return any(host == b or host.endswith("." + b) for b in _blocked_cdn_hosts())


def _configure_shared_cache(plat: str) -> Path | None:
    """Route installer cache to persistent $LAB_CACHE/tako-switch when available.

    Keeps unpack/work/artifacts 100% ephemeral inside $LAB_WORK while eliminating
    repeated 160-735 MB downloads and paid CDN traffic across runs.
    """
    env_key = "WIN_LAB_CACHE_DIR" if plat == "windows" else "MAC_LAB_CACHE_DIR"
    existing = os.environ.get(env_key, "").strip()
    if existing:
        cache_dir = Path(existing).resolve()
        cache_dir.mkdir(parents=True, exist_ok=True)
        return cache_dir
    lab_cache = os.environ.get("LAB_CACHE", "").strip()
    if not lab_cache:
        return None
    cache_dir = (Path(lab_cache).resolve() / "tako-switch")
    cache_dir.mkdir(parents=True, exist_ok=True)
    os.environ[env_key] = str(cache_dir)
    return cache_dir


def _resolve_lab_artifact(
    *,
    local_artifact_arg: str,
    candidate_url: str,
    apps: list[str],
    env: Any,
) -> Path | None:
    """Resolve pre-downloaded local artifact, reusing $LAB_ARTIFACT even when --candidate-url matches."""
    if local_artifact_arg:
        cand = Path(local_artifact_arg).expanduser().resolve()
        if not cand.is_file():
            raise SystemExit(f"local artifact not found: {cand}")
        return cand
    if len(apps) != 1:
        return None
    raw_art = str(env.get("LAB_ARTIFACT") or "").strip()
    if not raw_art:
        return None
    cand = Path(raw_art)
    if not cand.is_file() or cand.stat().st_size <= 0:
        return None
    cand_url = (candidate_url or "").strip()
    if not cand_url:
        return cand
    lab_url = str(env.get("LAB_ARTIFACT_URL") or "").strip()
    if lab_url:
        return cand if lab_url == cand_url else None
    url_name = Path(urlparse(cand_url).path).name.lower()
    if url_name and cand.name.lower() == url_name:
        return cand
    return None


def _seed_persistent_cache(local_artifact: Path, cache_path: Path, log: Any) -> None:
    try:
        if cache_path.is_file() and cache_path.stat().st_size > 0:
            return
        if cache_path.resolve() == local_artifact.resolve():
            return
        cache_path.parent.mkdir(parents=True, exist_ok=True)
        tmp = cache_path.with_name(f".{cache_path.name}.seed.{os.getpid()}")
        try:
            try:
                os.link(local_artifact, tmp)
            except OSError:
                shutil.copy2(local_artifact, tmp)
            os.replace(tmp, cache_path)
            log(f"[cache] seeded persistent cache {cache_path} from pre-downloaded artifact")
        finally:
            if tmp.exists():
                tmp.unlink(missing_ok=True)
    except Exception:
        pass


def _acquire_artifact(
    *,
    spec: dict[str, Any],
    local_artifact: Path | None,
    allow_cdn: bool,
    download_fn: Any,
    sha256_fn: Any,
    log: Any,
) -> Path:
    if local_artifact and local_artifact.is_file():
        cache_path = Path(spec["cache_path"])
        _seed_persistent_cache(local_artifact, cache_path, log)
        log(f"using pre-downloaded local artifact: {local_artifact} (0B network)")
        return local_artifact

    cache_path = Path(spec["cache_path"])
    expected_sha = str(spec.get("expected_sha256") or "").strip().lower()
    if cache_path.is_file() and cache_path.stat().st_size > 0:
        actual = str(sha256_fn(cache_path)).lower()
        if not expected_sha or actual == expected_sha:
            try:
                os.utime(cache_path, None)
            except Exception:
                pass
            log(f"[cache] reusing persistent artifact {cache_path} ({cache_path.stat().st_size} bytes, sha256={actual[:12]}, 0B network)")
            return cache_path
        log(f"[cache] hash mismatch on {cache_path.name} (got {actual[:12]} != {expected_sha[:12]})")

    urls = [u for u in (str(spec.get("url") or "").strip(), str(spec.get("fallback_url") or "").strip()) if u]
    if not allow_cdn:
        allowed = [u for u in urls if not _is_blocked_cdn_url(u)]
        blocked = [u for u in urls if _is_blocked_cdn_url(u)]
        if blocked and not allowed:
            raise RuntimeError(
                f"已拦截自建 CDN 下载以节省流量 ({', '.join(blocked)})；"
                f"请先将安装包放入本地缓存 {cache_path}、传 --local-artifact，或显式加 --allow-cdn"
            )
        if blocked:
            log(f"[cdn-guard] skipped self-hosted CDN URL(s): {', '.join(blocked)}; using {allowed[0]}")
        urls = allowed

    primary = urls[0] if urls else ""
    fallback = urls[1] if len(urls) > 1 else ""
    dl = download_fn(
        primary,
        cache_path,
        expected_sha256=expected_sha,
        fallback_url=fallback,
        log=log,
    )
    return Path(dl["path"])


def _read_repo_version(repo_root: Path) -> str:
    pkg = repo_root / "package.json"
    if pkg.is_file():
        try:
            ver = str(json.loads(pkg.read_text(encoding="utf-8")).get("version") or "").strip()
            if ver:
                return ver
        except Exception:
            pass
    return ""


def _read_patcher_sidecar_version(bin_path: str) -> str:
    if not bin_path:
        return ""
    bp = Path(bin_path)
    for cand in (bp.with_name(f"{bp.name}.version"), bp.parent / "tako-switch.version"):
        if cand.is_file():
            try:
                return cand.read_text(encoding="utf-8").strip()
            except Exception:
                pass
    return ""


def _find_7z_bin() -> str:
    env_7z = (os.environ.get("SEVEN_ZIP_BIN") or "").strip()
    return (
        (env_7z if env_7z and Path(env_7z).is_file() else "")
        or shutil.which("7z")
        or shutil.which("7za")
        or shutil.which("7zz")
        or (r"C:\fleet\opt\7zip\7z.exe" if Path(r"C:\fleet\opt\7zip\7z.exe").is_file() else "")
        or (r"C:\Program Files\7-Zip\7z.exe" if Path(r"C:\Program Files\7-Zip\7z.exe").is_file() else "")
    )


def _github_patcher_asset_url(plat: str, version: str, machine: str | None = None) -> str:
    tag = version if version.startswith("v") else f"v{version}"
    if plat == "windows":
        return f"https://github.com/tako-dev/tako-switch/releases/download/{tag}/Tako-Switch_{version}_windows-x64-setup.exe"
    arch = (machine or platform.machine()).lower()
    mac_arch = "arm64" if ("arm" in arch or "aarch64" in arch) else "x64"
    return f"https://github.com/tako-dev/tako-switch/releases/download/{tag}/Tako-Switch_darwin-{mac_arch}.app.tar.gz"


def _download_github_file(url: str, dest: Path) -> None:
    if _is_blocked_cdn_url(url):
        raise RuntimeError(f"refusing blocked CDN URL for patcher auto-sync: {url}")
    curl_bin = shutil.which("curl.exe") or shutil.which("curl")
    if not curl_bin:
        raise RuntimeError("curl not found for patcher auto-sync")
    proxy = (
        os.environ.get("WIN_LAB_EGRESS_PROXY")
        or os.environ.get("MAC_LAB_EGRESS_PROXY")
        or os.environ.get("HTTPS_PROXY")
        or os.environ.get("https_proxy")
        or os.environ.get("TESTBENCH_PROXY")
        or ""
    ).strip()
    cmd = [curl_bin, "-fsSL", "--connect-timeout", "20", "--max-time", "120", "--retry", "2"]
    if proxy:
        cmd.extend(["--proxy", proxy])
    cmd.extend([url, "-o", str(dest)])
    proc = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=150)
    if proc.returncode != 0 or not dest.is_file() or dest.stat().st_size <= 0:
        err = (proc.stderr or proc.stdout or f"curl exit {proc.returncode}").strip()[-300:]
        raise RuntimeError(err)


def _ensure_matching_patcher_bin(
    *,
    plat: str,
    repo_root: Path,
    shared_cache: Path | None,
    existing_bin: str,
    log: Any,
    download_fn: Any = _download_github_file,
) -> str:
    """Resolve a Tako Switch patcher binary matching repo package.json version.

    Reuse order (0B self-hosted CDN):
    1. Host existing_bin when its .version sidecar matches target version.
    2. Persistent $LAB_CACHE/tako-switch/patcher/<plat>/<version>/ cached binary.
    3. Auto-download official GitHub Release v<version> into persistent $LAB_CACHE.
    4. Fall back to existing_bin if v<version> is unreleased (404) or extraction unavailable.
    """
    target_ver = _read_repo_version(repo_root)
    existing_ok = bool(existing_bin and Path(existing_bin).is_file())
    if existing_ok and (not target_ver or _read_patcher_sidecar_version(existing_bin) == target_ver):
        log(f"[patcher] reusing matching host binary {existing_bin} (v{target_ver or 'unknown'}, 0B network)")
        return existing_bin

    if not target_ver or shared_cache is None:
        return existing_bin

    cache_root = shared_cache / "patcher" / plat / target_ver
    cached_candidates = (
        [cache_root / "tako-switch.exe"]
        if plat == "windows"
        else [
            cache_root / "Tako Switch.app" / "Contents" / "MacOS" / "tako-switch",
            cache_root / "tako-switch",
        ]
    )
    for cand in cached_candidates:
        if cand.is_file() and cand.stat().st_size > 0:
            try:
                os.utime(cand, None)
            except Exception:
                pass
            log(f"[patcher] reusing cached v{target_ver} binary {cand} (0B network)")
            return str(cand)

    if os.environ.get("TAKO_PATCHER_AUTO_SYNC", "1").strip().lower() in ("0", "false", "no"):
        return existing_bin

    url = _github_patcher_asset_url(plat, target_ver)
    try:
        cache_root.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="tb-patcher-sync-", dir=str(cache_root.parent)) as td:
            td_path = Path(td)
            archive = td_path / ("setup.exe" if plat == "windows" else "app.tar.gz")
            log(f"[patcher] syncing v{target_ver} from GitHub Release: {url}")
            download_fn(url, archive)
            if plat == "windows":
                seven_z = _find_7z_bin()
                if not seven_z:
                    raise RuntimeError("7z not found on host; cannot extract Windows NSIS patcher")
                out_dir = td_path / "out"
                proc = subprocess.run(
                    [seven_z, "x", "-y", f"-o{out_dir}", str(archive), "tako-switch.exe"],
                    capture_output=True,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                    timeout=90,
                )
                extracted = out_dir / "tako-switch.exe"
                if proc.returncode != 0 or not extracted.is_file():
                    raise RuntimeError(f"7z extract failed (rc={proc.returncode})")
                dst = cache_root / "tako-switch.exe"
                tmp_dst = cache_root / f".tako-switch.exe.{os.getpid()}"
                shutil.copy2(extracted, tmp_dst)
                os.replace(tmp_dst, dst)
                (cache_root / "tako-switch.version").write_text(f"{target_ver}\n", encoding="utf-8")
                log(f"[patcher] cached Windows v{target_ver} patcher at {dst}")
                return str(dst)
            else:
                out_dir = td_path / "out"
                out_dir.mkdir(parents=True, exist_ok=True)
                with tarfile.open(archive, "r:gz") as tf:
                    tf.extractall(out_dir)
                app_bundles = [p for p in out_dir.rglob("*.app") if p.is_dir()]
                if not app_bundles:
                    raise RuntimeError("no .app bundle found in macOS release archive")
                src_app = app_bundles[0]
                dst_app = cache_root / "Tako Switch.app"
                if dst_app.exists():
                    shutil.rmtree(dst_app, ignore_errors=True)
                shutil.move(str(src_app), str(dst_app))
                bin_path = dst_app / "Contents" / "MacOS" / "tako-switch"
                if not bin_path.is_file():
                    raise RuntimeError(f"missing binary inside extracted bundle: {bin_path}")
                os.chmod(bin_path, 0o755)
                (cache_root / "tako-switch.version").write_text(f"{target_ver}\n", encoding="utf-8")
                log(f"[patcher] cached macOS v{target_ver} patcher bundle at {bin_path}")
                return str(bin_path)
    except Exception as exc:
        log(f"[patcher] auto-sync for v{target_ver} skipped ({exc}); falling back to host binary")
        return existing_bin

def _run_windows_app(
    *,
    app_id: str,
    mode: str,
    data_dir: Path,
    lab_out: Path,
    candidate_url: str,
    local_artifact: Path | None,
    version_override: str,
    hold_seconds: int,
    apply_real_patch: bool,
    update_baseline: bool,
    strict_warn: bool,
    allow_cdn: bool = False,
    shared_cache: Path | None = None,
) -> tuple[bool, list[dict[str, Any]], dict[str, Any]]:
    sys.path.insert(0, str(REPO_ROOT / "services" / "win-lab"))
    from win_lab.config import LabConfig  # type: ignore
    from win_lab.gates import (  # type: ignore
        download_artifact,
        resolve_windows_artifact_spec,
        sha256_file,
        verify_windows_artifact,
    )
    from win_lab.smoke import run_windows_runtime_smoke  # type: ignore

    def _log(msg: str) -> None:
        print(f"[{_utc_now()}] [win:{app_id}] {msg}", flush=True)

    base_cfg = LabConfig.from_env(repo_root_override=REPO_ROOT, data_dir_override=data_dir)
    resolved_patcher = (
        _ensure_matching_patcher_bin(
            plat="windows",
            repo_root=REPO_ROOT,
            shared_cache=shared_cache,
            existing_bin=base_cfg.patcher_bin,
            log=_log,
        )
        if apply_real_patch
        else base_cfg.patcher_bin
    )
    cfg = LabConfig.from_env(
        repo_root_override=REPO_ROOT,
        data_dir_override=data_dir,
        patcher_bin_override=resolved_patcher,
    )
    cfg.ensure_dirs()

    spec = resolve_windows_artifact_spec(
        cfg,
        app_id,
        candidate_url=candidate_url,
        version_override=version_override,
    )
    artifact_path = _acquire_artifact(
        spec=spec,
        local_artifact=local_artifact,
        allow_cdn=allow_cdn,
        download_fn=download_artifact,
        sha256_fn=sha256_file,
        log=_log,
    )

    checks: list[dict[str, Any]] = []
    report: dict[str, Any] = {
        "platform": "windows",
        "app_id": app_id,
        "version": spec["version"],
        "source_url": spec["url"],
        "patcher_bin": cfg.patcher_bin,
    }
    passed = True

    if mode in ("gate", "both"):
        gate_res = verify_windows_artifact(
            cfg,
            app_id=app_id,
            artifact_path=artifact_path,
            version_hint=spec["version"],
            pinned=spec["pinned"],
            update_baseline=update_baseline,
            apply_real_patch=apply_real_patch,
            check_remote_mirrors=allow_cdn,
            log=_log,
        )
        report["gate"] = gate_res
        gate_checks = _gate_result_to_checks(app_id, "windows", gate_res, strict_warn=strict_warn)
        checks.extend(gate_checks)
        if not _status_ok(str(gate_res.get("overall") or "fail"), strict_warn):
            passed = False

    if mode in ("smoke", "both"):
        smoke_status, smoke_data = run_windows_runtime_smoke(
            cfg,
            app_id=app_id,
            artifact_path=artifact_path,
            hold_seconds=hold_seconds,
            keep_installed=False,
            log=_log,
        )
        report["smoke"] = {"status": smoke_status, "data": smoke_data}
        checks.append(
            _smoke_result_to_check(
                app_id,
                "windows",
                spec["version"],
                smoke_status,
                smoke_data,
                strict_warn=strict_warn,
            )
        )
        if not _status_ok(smoke_status, strict_warn):
            passed = False

    out_json = lab_out / f"tako-windows-{app_id}.json"
    out_json.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    return passed, checks, report


def _run_macos_app(
    *,
    app_id: str,
    mode: str,
    data_dir: Path,
    lab_out: Path,
    candidate_url: str,
    local_artifact: Path | None,
    version_override: str,
    hold_seconds: int,
    apply_real_patch: bool,
    update_baseline: bool,
    strict_warn: bool,
    allow_cdn: bool = False,
    shared_cache: Path | None = None,
) -> tuple[bool, list[dict[str, Any]], dict[str, Any]]:
    sys.path.insert(0, str(REPO_ROOT / "services" / "mac-lab"))
    from mac_lab.config import LabConfig  # type: ignore
    from mac_lab.gates import (  # type: ignore
        download_artifact,
        resolve_macos_artifact_spec,
        sha256_file,
        verify_macos_artifact,
    )
    from mac_lab.smoke import run_macos_runtime_smoke  # type: ignore

    def _log(msg: str) -> None:
        print(f"[{_utc_now()}] [mac:{app_id}] {msg}", flush=True)

    base_cfg = LabConfig.from_env(repo_root_override=REPO_ROOT, data_dir_override=data_dir)
    resolved_patcher = (
        _ensure_matching_patcher_bin(
            plat="macos",
            repo_root=REPO_ROOT,
            shared_cache=shared_cache,
            existing_bin=base_cfg.patcher_bin,
            log=_log,
        )
        if apply_real_patch
        else base_cfg.patcher_bin
    )
    cfg = LabConfig.from_env(
        repo_root_override=REPO_ROOT,
        data_dir_override=data_dir,
        patcher_bin_override=resolved_patcher,
    )
    cfg.ensure_dirs()

    spec = resolve_macos_artifact_spec(
        cfg,
        app_id,
        candidate_url=candidate_url,
        version_override=version_override,
    )
    artifact_path = _acquire_artifact(
        spec=spec,
        local_artifact=local_artifact,
        allow_cdn=allow_cdn,
        download_fn=download_artifact,
        sha256_fn=sha256_file,
        log=_log,
    )

    art_dir = cfg.run_artifacts_dir(f"tb-{app_id}")
    checks: list[dict[str, Any]] = []
    report: dict[str, Any] = {
        "platform": "macos",
        "app_id": app_id,
        "version": spec["version"],
        "source_url": spec["url"],
        "patcher_bin": cfg.patcher_bin,
    }
    passed = True

    if mode in ("gate", "both"):
        gate_res = verify_macos_artifact(
            cfg,
            app_id=app_id,
            artifact_path=artifact_path,
            version_hint=spec["version"],
            pinned=spec["pinned"],
            update_baseline=update_baseline,
            apply_real_patch=apply_real_patch,
            check_remote_mirrors=allow_cdn,
            artifacts_out_dir=art_dir,
            log=_log,
        )
        report["gate"] = gate_res
        gate_checks = _gate_result_to_checks(app_id, "macos", gate_res, strict_warn=strict_warn)
        checks.extend(gate_checks)
        if not _status_ok(str(gate_res.get("overall") or "fail"), strict_warn):
            passed = False

    if mode in ("smoke", "both"):
        smoke_status, smoke_data = run_macos_runtime_smoke(
            cfg,
            app_id=app_id,
            artifact_path=artifact_path,
            hold_seconds=hold_seconds,
            apply_patch=apply_real_patch,
            artifacts_out_dir=art_dir,
            log=_log,
        )
        report["smoke"] = {"status": smoke_status, "data": smoke_data}
        checks.append(
            _smoke_result_to_check(
                app_id,
                "macos",
                spec["version"],
                smoke_status,
                smoke_data,
                strict_warn=strict_warn,
            )
        )
        if not _status_ok(smoke_status, strict_warn):
            passed = False

    report["exported_artifacts"] = _copy_artifacts(art_dir, lab_out, f"macos-{app_id}")
    out_json = lab_out / f"tako-macos-{app_id}.json"
    out_json.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    return passed, checks, report


def _resolve_apps(raw_app: str, plat: str) -> list[str]:
    if plat == "windows":
        sys.path.insert(0, str(REPO_ROOT / "services" / "win-lab"))
        from win_lab import APP_ORDER  # type: ignore
    else:
        sys.path.insert(0, str(REPO_ROOT / "services" / "mac-lab"))
        from mac_lab import APP_ORDER  # type: ignore

    val = (raw_app or "dsh-tako").strip()
    if val.lower() == "all":
        return list(APP_ORDER)
    apps = [a.strip() for a in val.split(",") if a.strip()]
    if not apps:
        raise SystemExit("no app specified")
    return apps


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Run Tako Switch Windows/macOS gates under TestBench ($LAB_OUT).")
    parser.add_argument("--platform", default="auto", choices=["auto", "windows", "macos"])
    parser.add_argument("--mode", default="gate", choices=["gate", "smoke", "both"])
    parser.add_argument("--app", default="dsh-tako", help="App ID, comma-separated list, or 'all'")
    parser.add_argument("--candidate-url", default="", help="Optional candidate installer URL")
    parser.add_argument("--version", default="", help="Optional version override")
    parser.add_argument("--hold-seconds", type=int, default=12, help="Gate-4 live smoke hold duration")
    parser.add_argument("--no-real-patch", action="store_true", help="Disable real tako-switch patcher on macOS/Windows")
    parser.add_argument("--update-baseline", action="store_true")
    parser.add_argument("--strict-warn", action="store_true", help="Treat warn status as failure")
    parser.add_argument("--local-artifact", default="", help="Optional path to pre-downloaded local installer")
    parser.add_argument(
        "--allow-cdn",
        action="store_true",
        default=os.environ.get("TAKO_ALLOW_CDN", "").strip().lower() in ("1", "true", "yes"),
        help="Explicitly allow downloading from self-hosted CDN (default: blocked to save CDN traffic)",
    )
    args = parser.parse_args(argv)

    plat = _detect_platform(args.platform)
    _prepare_proxy_env(plat)
    shared_cache = _configure_shared_cache(plat)
    if shared_cache:
        print(f"[{_utc_now()}] [cache] persistent cache dir: {shared_cache}", flush=True)
    apps = _resolve_apps(args.app, plat)

    lab_out = Path(os.environ.get("LAB_OUT") or (Path.cwd() / "lab-out")).resolve()
    lab_out.mkdir(parents=True, exist_ok=True)

    lab_work = os.environ.get("LAB_WORK")
    if lab_work:
        data_dir = Path(lab_work).resolve() / "g"
        cleanup_tmp = None
    else:
        tmp_dir = tempfile.mkdtemp(prefix="tb-tako-gate-")
        data_dir = Path(tmp_dir)
        cleanup_tmp = data_dir

    local_artifact = _resolve_lab_artifact(
        local_artifact_arg=args.local_artifact,
        candidate_url=args.candidate_url,
        apps=apps,
        env=os.environ,
    )

    all_checks: list[dict[str, Any]] = []
    all_passed = True
    t0 = time.monotonic()

    try:
        for app_id in apps:
            try:
                if plat == "windows":
                    ok, checks, _ = _run_windows_app(
                        app_id=app_id,
                        mode=args.mode,
                        data_dir=data_dir,
                        lab_out=lab_out,
                        candidate_url=args.candidate_url,
                        local_artifact=local_artifact,
                        version_override=args.version,
                        hold_seconds=args.hold_seconds,
                        apply_real_patch=(not args.no_real_patch),
                        update_baseline=args.update_baseline,
                        strict_warn=args.strict_warn,
                        allow_cdn=args.allow_cdn,
                        shared_cache=shared_cache,
                    )
                else:
                    ok, checks, _ = _run_macos_app(
                        app_id=app_id,
                        mode=args.mode,
                        data_dir=data_dir,
                        lab_out=lab_out,
                        candidate_url=args.candidate_url,
                        local_artifact=local_artifact,
                        version_override=args.version,
                        hold_seconds=args.hold_seconds,
                        apply_real_patch=(not args.no_real_patch),
                        update_baseline=args.update_baseline,
                        strict_warn=args.strict_warn,
                        allow_cdn=args.allow_cdn,
                        shared_cache=shared_cache,
                    )
                all_checks.extend(checks)
                if not ok:
                    all_passed = False
            except Exception as exc:
                all_passed = False
                print(f"[{_utc_now()}] [{plat}:{app_id}] ERROR: {exc}", file=sys.stderr, flush=True)
                all_checks.append(
                    {
                        "name": f"{app_id} · {plat} 执行异常",
                        "ok": False,
                        "detail": str(exc)[:500],
                    }
                )
    finally:
        (lab_out / "summary.json").write_text(
            json.dumps(all_checks, ensure_ascii=False, indent=2),
            encoding="utf-8",
        )
        if cleanup_tmp is not None:
            shutil.rmtree(cleanup_tmp, ignore_errors=True)

    dur = time.monotonic() - t0
    passed_cnt = sum(1 for c in all_checks if c.get("ok"))
    print(
        f"[{_utc_now()}] [testbench-tako-gate] platform={plat} mode={args.mode} "
        f"apps={','.join(apps)} checks={passed_cnt}/{len(all_checks)} "
        f"passed={all_passed} duration={dur:.1f}s",
        flush=True,
    )
    return 0 if all_passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
