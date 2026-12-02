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
import shutil
import sys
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
    https_proxy = (os.environ.get("HTTPS_PROXY") or os.environ.get("https_proxy") or "").strip()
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
    update_baseline: bool,
    strict_warn: bool,
) -> tuple[bool, list[dict[str, Any]], dict[str, Any]]:
    sys.path.insert(0, str(REPO_ROOT / "services" / "win-lab"))
    from win_lab.config import LabConfig  # type: ignore
    from win_lab.gates import (  # type: ignore
        download_artifact,
        resolve_windows_artifact_spec,
        verify_windows_artifact,
    )
    from win_lab.smoke import run_windows_runtime_smoke  # type: ignore

    cfg = LabConfig.from_env(repo_root_override=REPO_ROOT, data_dir_override=data_dir)
    cfg.ensure_dirs()

    def _log(msg: str) -> None:
        print(f"[{_utc_now()}] [win:{app_id}] {msg}", flush=True)

    spec = resolve_windows_artifact_spec(
        cfg,
        app_id,
        candidate_url=candidate_url,
        version_override=version_override,
    )
    if local_artifact and local_artifact.is_file():
        artifact_path = local_artifact
        _log(f"using pre-downloaded local artifact: {artifact_path}")
    else:
        dl = download_artifact(
            spec["url"],
            spec["cache_path"],
            expected_sha256=spec["expected_sha256"],
            fallback_url=spec["fallback_url"],
            log=_log,
        )
        artifact_path = dl["path"]

    checks: list[dict[str, Any]] = []
    report: dict[str, Any] = {
        "platform": "windows",
        "app_id": app_id,
        "version": spec["version"],
        "source_url": spec["url"],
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
) -> tuple[bool, list[dict[str, Any]], dict[str, Any]]:
    sys.path.insert(0, str(REPO_ROOT / "services" / "mac-lab"))
    from mac_lab.config import LabConfig  # type: ignore
    from mac_lab.gates import (  # type: ignore
        download_artifact,
        resolve_macos_artifact_spec,
        verify_macos_artifact,
    )
    from mac_lab.smoke import run_macos_runtime_smoke  # type: ignore

    cfg = LabConfig.from_env(repo_root_override=REPO_ROOT, data_dir_override=data_dir)
    cfg.ensure_dirs()

    def _log(msg: str) -> None:
        print(f"[{_utc_now()}] [mac:{app_id}] {msg}", flush=True)

    spec = resolve_macos_artifact_spec(
        cfg,
        app_id,
        candidate_url=candidate_url,
        version_override=version_override,
    )
    if local_artifact and local_artifact.is_file():
        artifact_path = local_artifact
        _log(f"using pre-downloaded local artifact: {artifact_path}")
    else:
        dl = download_artifact(
            spec["url"],
            spec["cache_path"],
            expected_sha256=spec["expected_sha256"],
            fallback_url=spec["fallback_url"],
            log=_log,
        )
        artifact_path = dl["path"]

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
    parser.add_argument("--no-real-patch", action="store_true", help="Disable real tako-switch patcher on macOS")
    parser.add_argument("--update-baseline", action="store_true")
    parser.add_argument("--strict-warn", action="store_true", help="Treat warn status as failure")
    args = parser.parse_args(argv)

    plat = _detect_platform(args.platform)
    _prepare_proxy_env(plat)
    apps = _resolve_apps(args.app, plat)

    lab_out = Path(os.environ.get("LAB_OUT") or (Path.cwd() / "lab-out")).resolve()
    lab_out.mkdir(parents=True, exist_ok=True)

    lab_work = os.environ.get("LAB_WORK")
    if lab_work:
        data_dir = Path(lab_work).resolve() / "tako-gate-data"
        cleanup_tmp = None
    else:
        tmp_dir = tempfile.mkdtemp(prefix="tb-tako-gate-")
        data_dir = Path(tmp_dir)
        cleanup_tmp = data_dir

    local_artifact = None
    if not args.candidate_url and len(apps) == 1 and os.environ.get("LAB_ARTIFACT"):
        cand = Path(os.environ["LAB_ARTIFACT"])
        if cand.is_file():
            local_artifact = cand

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
                        update_baseline=args.update_baseline,
                        strict_warn=args.strict_warn,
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
