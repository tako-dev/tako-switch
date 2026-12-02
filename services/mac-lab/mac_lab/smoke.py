"""Gate 4 (`runtimeSmoke`): Real macOS sandbox install, optional post-patch cold start,
liveness timeline, window probe, screenshot capture, DiagnosticReports crash scan,
and Tako gateway reachability check — with guaranteed zero pollution of `/Applications`."""

from __future__ import annotations

from datetime import datetime, timezone
import json
import os
from pathlib import Path
import platform
import plistlib
import shutil
import signal
import subprocess
import time
from typing import Any, Callable

from . import PATCHABLE_APPS
from .config import LabConfig
from .gates import extract_macos_bundle_sandbox
from .hq_reporter import probe_http_health, scrub_text
from .i18n_audit import run_real_ui_patch_sandbox


def _probe_sandbox_processes(sandbox_marker: str) -> list[dict[str, Any]]:
    """List processes whose command line contains `sandbox_marker` (strictly scoped to this run)."""
    try:
        proc = subprocess.run(
            ["ps", "-axo", "pid=,ppid=,rss=,comm=,args="],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=10,
        )
    except Exception:
        return []
    if proc.returncode != 0:
        return []
    marker_low = sandbox_marker.lower()
    out: list[dict[str, Any]] = []
    for line in proc.stdout.splitlines():
        parts = line.strip().split(None, 4)
        if len(parts) < 5:
            continue
        pid_s, ppid_s, rss_s, comm, args = parts
        if marker_low not in args.lower():
            continue
        try:
            pid = int(pid_s)
            ppid = int(ppid_s)
            mem_mb = round(int(rss_s) / 1024.0, 1)
        except ValueError:
            continue
        out.append({"pid": pid, "ppid": ppid, "name": Path(comm).name, "memMB": mem_mb})
    return out


def _kill_sandbox_processes(child: subprocess.Popen[Any] | None, sandbox_marker: str) -> int:
    killed = 0
    if child is not None and child.poll() is None:
        try:
            os.killpg(os.getpgid(child.pid), signal.SIGTERM)
            killed += 1
        except Exception:
            try:
                child.terminate()
                killed += 1
            except Exception:
                pass
    for pr in _probe_sandbox_processes(sandbox_marker):
        try:
            os.kill(int(pr["pid"]), signal.SIGTERM)
            killed += 1
        except Exception:
            pass
    time.sleep(1.2)
    if child is not None and child.poll() is None:
        try:
            os.killpg(os.getpgid(child.pid), signal.SIGKILL)
        except Exception:
            try:
                child.kill()
            except Exception:
                pass
    for pr in _probe_sandbox_processes(sandbox_marker):
        try:
            os.kill(int(pr["pid"]), signal.SIGKILL)
        except Exception:
            pass
    return killed


def _probe_window_titles(process_names: list[str]) -> list[str]:
    """Best-effort window title / app visibility probe via `lsappinfo` (never triggers TCC popup)."""
    titles: set[str] = set()
    lsapp = shutil.which("lsappinfo")
    if lsapp:
        try:
            proc = subprocess.run([lsapp, "list"], capture_output=True, text=True, timeout=8)
            if proc.returncode == 0:
                lowered = [n.lower() for n in process_names if n]
                for block in proc.stdout.split("\n\n"):
                    low = block.lower()
                    if any(k in low for k in lowered):
                        first_line = block.strip().splitlines()[0] if block.strip() else ""
                        if first_line:
                            titles.add(first_line[:120])
        except Exception:
            pass
    return sorted(titles)


def _capture_screenshot(out_path: Path, log: Callable[[str], None]) -> tuple[bool, str]:
    sc = shutil.which("screencapture")
    if not sc:
        return False, "screencapture 不可用"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    try:
        proc = subprocess.run(
            [sc, "-x", "-t", "png", str(out_path)],
            capture_output=True,
            text=True,
            timeout=15,
        )
        if proc.returncode == 0 and out_path.is_file() and out_path.stat().st_size > 1000:
            log(f"[smoke] captured screenshot -> {out_path.name} ({out_path.stat().st_size} bytes)")
            return True, ""
        return False, (proc.stderr or proc.stdout or f"exit {proc.returncode}").strip()[:200]
    except Exception as exc:
        return False, str(exc)


def collect_macos_crash_reports(since_epoch: float, keywords: list[str]) -> list[dict[str, Any]]:
    """Scan macOS DiagnosticReports for `.ips` / `.crash` files created after `since_epoch`."""
    roots = [
        Path.home() / "Library" / "Logs" / "DiagnosticReports",
        Path("/Library/Logs/DiagnosticReports"),
    ]
    kw_low = [k.lower() for k in keywords if k]
    hits: list[dict[str, Any]] = []
    for root in roots:
        if not root.is_dir():
            continue
        for p in root.iterdir():
            if not p.is_file():
                continue
            if p.suffix.lower() not in (".ips", ".crash", ".diag"):
                continue
            try:
                mt = p.stat().st_mtime
            except OSError:
                continue
            if mt < since_epoch - 2.0:
                continue
            name_low = p.name.lower()
            if not any(k in name_low for k in kw_low):
                continue
            excerpt = ""
            try:
                raw = p.read_text(encoding="utf-8", errors="replace")[:3000]
                excerpt = scrub_text(raw, max_len=1200)
            except OSError:
                pass
            hits.append(
                {
                    "file": p.name,
                    "path": str(p),
                    "mtime": datetime.fromtimestamp(mt, tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
                    "excerpt": excerpt,
                }
            )
    hits.sort(key=lambda x: x["mtime"], reverse=True)
    return hits[:10]


def _collect_sandbox_logs(sandbox_dir: Path, stdout_path: Path, stderr_path: Path) -> list[dict[str, str]]:
    tails: list[dict[str, str]] = []
    for p in (stderr_path, stdout_path):
        if p.is_file() and p.stat().st_size > 0:
            try:
                raw = p.read_bytes()[-12_000:].decode("utf-8", errors="replace")
                lines = raw.splitlines()[-40:]
                tails.append({"file": p.name, "tail": scrub_text("\n".join(lines), max_len=1600)})
            except OSError:
                pass
    for p in sorted(sandbox_dir.rglob("*.log"))[:4]:
        try:
            raw = p.read_bytes()[-8_000:].decode("utf-8", errors="replace")
            lines = raw.splitlines()[-30:]
            if lines:
                tails.append({"file": p.name, "tail": scrub_text("\n".join(lines), max_len=1200)})
        except OSError:
            pass
    return tails


def run_macos_runtime_smoke(
    cfg: LabConfig,
    *,
    app_id: str,
    artifact_path: Path,
    hold_seconds: int = 15,
    apply_patch: bool = True,
    artifacts_out_dir: Path | None = None,
    log: Callable[[str], None] | None = None,
) -> tuple[str, dict[str, Any]]:
    """Execute Gate 4 live macOS sandbox smoke test and return `(status, details_dict)`."""
    logger = log or (lambda _msg: None)
    if platform.system().lower() != "darwin":
        return "warn", {
            "skipped": True,
            "reason": f"当前主机为 {platform.system()}，Gate 4 macOS 实机冷启动仅在 macOS (.26) 主机执行",
        }
    if not cfg.allow_live_smoke:
        return "warn", {"skipped": True, "reason": "MAC_LAB_ALLOW_LIVE_SMOKE=0，已禁用实机启动"}

    hold_seconds = max(5, min(60, int(hold_seconds)))
    started_epoch = time.time()
    sandbox_dir = cfg.work_dir / "smoke_sandbox" / f"{app_id}_{int(started_epoch)}"
    sandbox_dir.mkdir(parents=True, exist_ok=True)
    stdout_path = sandbox_dir / "app_stdout.log"
    stderr_path = sandbox_dir / "app_stderr.log"

    result: dict[str, Any] = {
        "appId": app_id,
        "installed": False,
        "patched": False,
        "patchResult": {},
        "launched": False,
        "launchMethod": "",
        "survived_sec": 0.0,
        "peak_processes": 0,
        "window_titles": [],
        "screenshotFile": "",
        "screenshotNote": "",
        "gatewayProbe": {},
        "crash_reports": [],
        "log_tails": [],
        "install_error": "",
        "launch_error": "",
        "timeline": [],
    }

    child: subprocess.Popen[Any] | None = None
    exec_name = app_id
    try:
        try:
            bundle_path, unpack_method = extract_macos_bundle_sandbox(artifact_path, sandbox_dir, log=logger)
        except Exception as exc:
            result["install_error"] = f"沙箱解包失败: {exc}"
            return "fail", result

        plist_path = bundle_path / "Contents" / "Info.plist"
        if not plist_path.is_file():
            result["install_error"] = f"缺少 Info.plist: {bundle_path}"
            return "fail", result

        with plist_path.open("rb") as f:
            info = plistlib.load(f)
        exec_name = str(info.get("CFBundleExecutable") or "")
        exec_path = bundle_path / "Contents" / "MacOS" / exec_name
        if not exec_name or not exec_path.is_file():
            result["install_error"] = f"缺少主可执行文件: {exec_path}"
            return "fail", result
        result["installed"] = True
        result["unpackMethod"] = unpack_method

        # Optionally apply REAL production UI localization patch BEFORE cold-start smoke!
        if apply_patch and app_id in PATCHABLE_APPS:
            if cfg.patcher_bin and Path(cfg.patcher_bin).is_file():
                patch_home = sandbox_dir / "patch_home"
                patch_res = run_real_ui_patch_sandbox(
                    cfg.patcher_bin,
                    app_id=app_id,
                    target_app_dir=bundle_path,
                    sandbox_home=patch_home,
                    verify_codesign=True,
                    log=logger,
                )
                result["patchResult"] = patch_res
                if not patch_res.get("ok"):
                    result["install_error"] = f"冒烟前真汉化补丁失败: {patch_res.get('error')}"
                    return "fail", result
                result["patched"] = True
            else:
                result["patchResult"] = {
                    "executed": False,
                    "ok": False,
                    "error": "未配置 MAC_LAB_PATCHER_BIN，按原版执行冷启动冒烟",
                }

        # Prepare isolated user profile & launch args
        iso_home = sandbox_dir / "user_home"
        iso_user_data = sandbox_dir / "user_data"
        iso_tmp = sandbox_dir / "tmp"
        for d in (iso_home / "Library" / "Application Support", iso_home / "Library" / "Logs", iso_user_data, iso_tmp):
            d.mkdir(parents=True, exist_ok=True)

        env = os.environ.copy()
        env["HOME"] = str(iso_home)
        env["XDG_CONFIG_HOME"] = str(iso_home / ".config")
        env["TMPDIR"] = str(iso_tmp)
        env["TAKO_SMOKE_SANDBOX"] = "1"

        launch_cmd = [str(exec_path)]
        is_electron = (bundle_path / "Contents" / "Frameworks" / "Electron Framework.framework").exists()
        if is_electron:
            launch_cmd.append(f"--user-data-dir={iso_user_data}")
        result["launchMethod"] = " ".join(launch_cmd)
        logger(f"[smoke:{app_id}] launching {result['launchMethod']} (patched={result['patched']})")

        # Basic Tako gateway reachability check (non-blocking network sanity probe)
        if cfg.tako_gateway_url:
            result["gatewayProbe"] = probe_http_health(f"{cfg.tako_gateway_url}/api/status", timeout=5.0)
            if not result["gatewayProbe"].get("ok"):
                # Fall back to root URL check (some gateways return 200 on / rather than /api/status)
                root_probe = probe_http_health(cfg.tako_gateway_url, timeout=5.0)
                if root_probe.get("ok") or int(root_probe.get("status") or 0) in (200, 301, 302, 401, 403):
                    result["gatewayProbe"] = {**root_probe, "ok": True}

        with stdout_path.open("wb") as out_f, stderr_path.open("wb") as err_f:
            t0 = time.monotonic()
            child = subprocess.Popen(
                launch_cmd,
                cwd=str(bundle_path),
                env=env,
                stdout=out_f,
                stderr=err_f,
                start_new_session=True,
            )

            seen_alive_at: float | None = None
            last_alive_at: float | None = None
            titles: set[str] = set()
            screenshot_taken = False
            screenshot_at = max(3, min(8, hold_seconds - 2))
            polls = max(4, int(hold_seconds))

            for i in range(polls):
                time.sleep(1.0)
                elapsed = round(time.monotonic() - t0, 1)
                procs = _probe_sandbox_processes(str(sandbox_dir))
                if not procs and child.poll() is None:
                    procs = [{"pid": child.pid, "ppid": os.getpid(), "name": exec_name, "memMB": 0.0}]
                result["peak_processes"] = max(result["peak_processes"], len(procs))
                if procs:
                    if seen_alive_at is None:
                        seen_alive_at = elapsed
                        result["launched"] = True
                    last_alive_at = elapsed
                    if i in (3, screenshot_at, polls - 1):
                        for t in _probe_window_titles([exec_name, bundle_path.stem, app_id]):
                            titles.add(t)
                    if not screenshot_taken and i >= screenshot_at and artifacts_out_dir is not None:
                        ok_sc, note_sc = _capture_screenshot(artifacts_out_dir / "smoke.png", logger)
                        screenshot_taken = True
                        if ok_sc:
                            result["screenshotFile"] = "smoke.png"
                        else:
                            result["screenshotNote"] = note_sc
                if i in (0, 2, 5, 10, polls - 1) or (seen_alive_at is not None and not procs):
                    result["timeline"].append(
                        {"t_sec": elapsed, "proc_count": len(procs), "exit_code": child.poll()}
                    )
                if seen_alive_at is not None and not procs and elapsed >= 3.0:
                    logger(f"[smoke:{app_id}] EARLY CRASH at t={elapsed}s exit={child.poll()}")
                    break

            result["window_titles"] = sorted(titles)
            if seen_alive_at is not None and last_alive_at is not None:
                result["survived_sec"] = round(max(0.0, last_alive_at - seen_alive_at + 1.0), 1)
            logger(
                f"[smoke:{app_id}] observation finished: launched={result['launched']} "
                f"patched={result['patched']} survived={result['survived_sec']}s "
                f"peak_procs={result['peak_processes']}"
            )
    finally:
        _kill_sandbox_processes(child, str(sandbox_dir))
        time.sleep(1.0)
        result["crash_reports"] = collect_macos_crash_reports(
            started_epoch, [app_id, exec_name, "electron", "claude", "antigravity", "chatgpt", "codex", "workbuddy"]
        )
        result["log_tails"] = _collect_sandbox_logs(sandbox_dir, stdout_path, stderr_path)
        shutil.rmtree(sandbox_dir, ignore_errors=True)

    crashes = result.get("crash_reports") or []
    if result.get("install_error") or result.get("launch_error"):
        return "fail", result
    if not result.get("launched"):
        return "fail", result
    if crashes:
        return "fail", result
    if float(result.get("survived_sec") or 0.0) < min(10.0, hold_seconds * 0.65):
        return "fail", result
    return "pass", result
