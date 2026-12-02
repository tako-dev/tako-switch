"""Background job runner and optional periodic scheduler for tako-mac-lab."""

from __future__ import annotations

import queue
import subprocess
import threading
import time
from typing import Any

from . import APP_ORDER
from .config import LabConfig
from .gates import (
    download_artifact,
    resolve_macos_artifact_spec,
    run_upstream_candidate_check,
    verify_macos_artifact,
)
from .hq_reporter import HqReporter
from .smoke import run_macos_runtime_smoke
from .storage import LabStore, utc_now_iso


class LabRunner:
    """Serializes macOS sandbox unpack/patch/smoke jobs cleanly."""

    def __init__(self, cfg: LabConfig, store: LabStore, reporter: HqReporter) -> None:
        self.cfg = cfg
        self.store = store
        self.reporter = reporter
        self._q: queue.Queue[dict[str, Any]] = queue.Queue()
        self._stop = threading.Event()
        self._worker_thread: threading.Thread | None = None
        self._sched_thread: threading.Thread | None = None
        self._active_run_id: str = ""
        self._lock = threading.Lock()

    def start(self) -> None:
        if self._worker_thread is None:
            self._worker_thread = threading.Thread(target=self._worker_loop, name="mac-lab-worker", daemon=True)
            self._worker_thread.start()
        if self.cfg.schedule_enabled and self._sched_thread is None:
            self._sched_thread = threading.Thread(target=self._scheduler_loop, name="mac-lab-sched", daemon=True)
            self._sched_thread.start()

    def stop(self) -> None:
        self._stop.set()
        self._q.put({"_stop": True})

    def active_run_id(self) -> str:
        with self._lock:
            return self._active_run_id

    def enqueue_gate(
        self,
        *,
        app_id: str,
        candidate_url: str = "",
        version_override: str = "",
        update_baseline: bool = False,
        apply_real_patch: bool = True,
        report_hq: bool = True,
        trigger: str = "manual",
    ) -> list[dict[str, Any]]:
        targets = list(APP_ORDER) if app_id == "all" else [app_id]
        created: list[dict[str, Any]] = []
        for aid in targets:
            if aid not in APP_ORDER:
                raise ValueError(f"Unsupported app_id: {aid}")
            run = self.store.create_run(
                kind="gate",
                app_id=aid,
                target_version=version_override,
                source_url=candidate_url,
                trigger=trigger,
            )
            self._q.put(
                {
                    "type": "gate",
                    "run_id": run["id"],
                    "app_id": aid,
                    "candidate_url": candidate_url if app_id != "all" else "",
                    "version_override": version_override if app_id != "all" else "",
                    "update_baseline": update_baseline,
                    "apply_real_patch": apply_real_patch,
                    "report_hq": report_hq,
                }
            )
            created.append(run)
        return created

    def enqueue_smoke(
        self,
        *,
        app_id: str,
        candidate_url: str = "",
        version_override: str = "",
        hold_seconds: int = 15,
        apply_patch: bool = True,
        report_hq: bool = True,
        trigger: str = "manual",
    ) -> dict[str, Any]:
        if app_id not in APP_ORDER:
            raise ValueError(f"Unsupported app_id for smoke test: {app_id}")
        run = self.store.create_run(
            kind="smoke",
            app_id=app_id,
            target_version=version_override,
            source_url=candidate_url,
            trigger=trigger,
        )
        self._q.put(
            {
                "type": "smoke",
                "run_id": run["id"],
                "app_id": app_id,
                "candidate_url": candidate_url,
                "version_override": version_override,
                "hold_seconds": hold_seconds,
                "apply_patch": apply_patch,
                "report_hq": report_hq,
            }
        )
        return run

    def enqueue_upstream_check(self, *, report_hq: bool = True, trigger: str = "manual") -> dict[str, Any]:
        run = self.store.create_run(kind="upstream_check", app_id="all", trigger=trigger)
        self._q.put({"type": "upstream_check", "run_id": run["id"], "report_hq": report_hq})
        return run

    def sync_repo(self) -> dict[str, Any]:
        git_dir = self.cfg.repo_root / ".git"
        if not git_dir.exists():
            return {"ok": False, "message": "MAC_LAB_REPO_ROOT 不是 Git 仓库，跳过 git pull"}
        proc = subprocess.run(
            ["git", "-C", str(self.cfg.repo_root), "pull", "--ff-only"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=60,
        )
        sha_proc = subprocess.run(
            ["git", "-C", str(self.cfg.repo_root), "rev-parse", "--short", "HEAD"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=10,
        )
        return {
            "ok": proc.returncode == 0,
            "head": sha_proc.stdout.strip(),
            "stdout": proc.stdout.strip(),
            "stderr": proc.stderr.strip(),
        }

    def _worker_loop(self) -> None:
        while not self._stop.is_set():
            try:
                job = self._q.get(timeout=1.0)
            except queue.Empty:
                continue
            if job.get("_stop"):
                return
            run_id = str(job.get("run_id") or "")
            with self._lock:
                self._active_run_id = run_id
            try:
                jtype = job.get("type")
                if jtype == "gate":
                    self._execute_gate(job)
                elif jtype == "smoke":
                    self._execute_smoke(job)
                elif jtype == "upstream_check":
                    self._execute_upstream_check(job)
            except Exception as exc:
                if run_id:
                    self.store.update_run(
                        run_id,
                        status="error",
                        overall_gate="error",
                        finished_at=utc_now_iso(),
                        summary=f"内部执行异常: {exc}",
                    )
            finally:
                with self._lock:
                    self._active_run_id = ""
                self._q.task_done()

    def _execute_gate(self, job: dict[str, Any]) -> None:
        run_id = job["run_id"]
        app_id = job["app_id"]
        t0 = time.monotonic()
        logs: list[str] = []

        def _log(msg: str) -> None:
            logs.append(f"[{utc_now_iso()}] {msg}")

        self.store.update_run(run_id, status="running")
        try:
            spec = resolve_macos_artifact_spec(
                self.cfg,
                app_id,
                candidate_url=job.get("candidate_url", ""),
                version_override=job.get("version_override", ""),
            )
            self.store.update_run(run_id, target_version=spec["version"], source_url=spec["url"])
            _log(f"start macOS 3-gate for {app_id} v{spec['version']} ({spec['platform_key']})")
            dl = download_artifact(
                spec["url"],
                spec["cache_path"],
                expected_sha256=spec["expected_sha256"],
                fallback_url=spec["fallback_url"],
                log=_log,
            )
            art_dir = self.cfg.run_artifacts_dir(run_id)
            gate_res = verify_macos_artifact(
                self.cfg,
                app_id=app_id,
                artifact_path=dl["path"],
                version_hint=spec["version"],
                pinned=spec["pinned"],
                update_baseline=bool(job.get("update_baseline")),
                apply_real_patch=bool(job.get("apply_real_patch", True)),
                artifacts_out_dir=art_dir,
                log=_log,
            )
            overall = str(gate_res["overall"])
            gates = gate_res["gates"]
            summary_parts = [
                f"{k}={gates[k]['status']}" for k in ("localization", "injection", "anomalyAudit") if k in gates
            ]
            summary = f"{app_id} {gate_res['version']} macOS 三门禁: {', '.join(summary_parts)}"
            _log(f"completed overall={overall} | {summary}")

            dur_ms = int((time.monotonic() - t0) * 1000)
            updated = self.store.update_run(
                run_id,
                target_version=gate_res["version"] or spec["version"],
                status=overall,
                overall_gate=overall,
                finished_at=utc_now_iso(),
                duration_ms=dur_ms,
                summary=summary,
                gates_json=gates,
                artifacts_json={
                    "profile": gate_res.get("profile") or {},
                    "extraAudit": gate_res.get("extraAudit") or {},
                    "i18nDiff": gate_res.get("i18nDiff") or {},
                    "realPatch": gate_res.get("realPatch") or {},
                    "files": gate_res.get("artifactFiles") or [],
                    "cached": dl["cached"],
                },
                log_text="\n".join(logs),
            )
            if updated and job.get("report_hq", True):
                ev = self.reporter.report_completed_run(updated)
                if ev:
                    self.store.update_run(
                        run_id,
                        hq_event_id=ev.get("id", ""),
                        hq_ticket_id=ev.get("ticket_id", ""),
                    )
        except Exception as exc:
            dur_ms = int((time.monotonic() - t0) * 1000)
            _log(f"ERROR: {exc}")
            updated = self.store.update_run(
                run_id,
                status="error",
                overall_gate="error",
                finished_at=utc_now_iso(),
                duration_ms=dur_ms,
                summary=f"{app_id} macOS 门禁执行失败: {exc}",
                log_text="\n".join(logs),
            )
            if updated and job.get("report_hq", True):
                ev = self.reporter.report_completed_run(updated)
                if ev:
                    self.store.update_run(
                        run_id,
                        hq_event_id=ev.get("id", ""),
                        hq_ticket_id=ev.get("ticket_id", ""),
                    )

    def _execute_smoke(self, job: dict[str, Any]) -> None:
        run_id = job["run_id"]
        app_id = job["app_id"]
        t0 = time.monotonic()
        logs: list[str] = []

        def _log(msg: str) -> None:
            logs.append(f"[{utc_now_iso()}] {msg}")

        self.store.update_run(run_id, status="running")
        try:
            spec = resolve_macos_artifact_spec(
                self.cfg,
                app_id,
                candidate_url=job.get("candidate_url", ""),
                version_override=job.get("version_override", ""),
            )
            self.store.update_run(run_id, target_version=spec["version"], source_url=spec["url"])
            _log(f"start macOS Gate-4 live smoke for {app_id} v{spec['version']} (apply_patch={job.get('apply_patch', True)})")
            dl = download_artifact(
                spec["url"],
                spec["cache_path"],
                expected_sha256=spec["expected_sha256"],
                fallback_url=spec["fallback_url"],
                log=_log,
            )
            art_dir = self.cfg.run_artifacts_dir(run_id)
            smoke_status, smoke_data = run_macos_runtime_smoke(
                self.cfg,
                app_id=app_id,
                artifact_path=dl["path"],
                hold_seconds=int(job.get("hold_seconds") or 15),
                apply_patch=bool(job.get("apply_patch", True)),
                artifacts_out_dir=art_dir,
                log=_log,
            )
            crashes = len(smoke_data.get("crash_reports") or [])
            if smoke_data.get("skipped"):
                summary = str(smoke_data.get("reason") or "已跳过")
            elif smoke_data.get("install_error"):
                summary = f"{app_id} {spec['version']} 准备/补丁失败: {smoke_data['install_error'][:160]}"
            elif not smoke_data.get("launched"):
                summary = f"{app_id} {spec['version']} 未拉起进程（crash_reports={crashes}）"
            else:
                patch_tag = "已真汉化" if smoke_data.get("patched") else "原版"
                summary = (
                    f"{app_id} {spec['version']} macOS 冷启动({patch_tag}) {smoke_status}: "
                    f"存活 {smoke_data.get('survived_sec', 0)}s / 峰值进程 {smoke_data.get('peak_processes', 0)} / 崩溃报告 {crashes}"
                )
            _log(f"completed smoke status={smoke_status} | {summary}")

            files = [smoke_data["screenshotFile"]] if smoke_data.get("screenshotFile") else []
            dur_ms = int((time.monotonic() - t0) * 1000)
            updated = self.store.update_run(
                run_id,
                status=smoke_status,
                overall_gate=smoke_status,
                finished_at=utc_now_iso(),
                duration_ms=dur_ms,
                summary=summary,
                smoke_json=smoke_data,
                artifacts_json={"files": files, "cached": dl["cached"]},
                log_text="\n".join(logs),
            )
            if updated and job.get("report_hq", True):
                ev = self.reporter.report_completed_run(updated)
                if ev:
                    self.store.update_run(
                        run_id,
                        hq_event_id=ev.get("id", ""),
                        hq_ticket_id=ev.get("ticket_id", ""),
                    )
        except Exception as exc:
            dur_ms = int((time.monotonic() - t0) * 1000)
            _log(f"ERROR: {exc}")
            updated = self.store.update_run(
                run_id,
                status="error",
                overall_gate="error",
                finished_at=utc_now_iso(),
                duration_ms=dur_ms,
                summary=f"{app_id} macOS 实机冒烟异常: {exc}",
                log_text="\n".join(logs),
            )
            if updated and job.get("report_hq", True):
                ev = self.reporter.report_completed_run(updated)
                if ev:
                    self.store.update_run(
                        run_id,
                        hq_event_id=ev.get("id", ""),
                        hq_ticket_id=ev.get("ticket_id", ""),
                    )

    def _execute_upstream_check(self, job: dict[str, Any]) -> None:
        run_id = job["run_id"]
        t0 = time.monotonic()
        self.store.update_run(run_id, status="running")
        try:
            rep_json, rep_md = run_upstream_candidate_check(self.cfg)
            has_upd = bool(rep_json.get("hasAnyUpstreamUpdate"))
            upd_apps = [
                f"{aid}({info.get('pinnedVersion')}->{info.get('upstreamVersion')})"
                for aid, info in (rep_json.get("apps") or {}).items()
                if isinstance(info, dict) and info.get("hasUpstreamUpdate")
            ]
            summary = f"发现上游新版: {', '.join(upd_apps)}" if upd_apps else "上游全部客户端均与锁定版本一致"
            self.store.save_upstream_snapshot(
                has_updates=has_upd,
                summary=summary,
                report=rep_json,
                report_md=rep_md,
            )
            dur_ms = int((time.monotonic() - t0) * 1000)
            self.store.update_run(
                run_id,
                status="warn" if has_upd else "pass",
                overall_gate="warn" if has_upd else "pass",
                finished_at=utc_now_iso(),
                duration_ms=dur_ms,
                summary=summary,
                artifacts_json={"hasUpdates": has_upd, "updatedApps": upd_apps},
            )
        except Exception as exc:
            dur_ms = int((time.monotonic() - t0) * 1000)
            self.store.update_run(
                run_id,
                status="error",
                overall_gate="error",
                finished_at=utc_now_iso(),
                duration_ms=dur_ms,
                summary=f"上游巡检失败: {exc}",
            )

    def _scheduler_loop(self) -> None:
        last_check = 0.0
        while not self._stop.wait(30.0):
            now = time.monotonic()
            if now - last_check >= self.cfg.upstream_check_interval_min * 60:
                last_check = now
                if self.store.count_active_runs() == 0:
                    self.enqueue_upstream_check(report_hq=False, trigger="schedule")
