#!/usr/bin/env python3
"""Entrypoint for Tako Switch macOS Release Gate & Test Lab service (`tako-mac-lab`)."""

from __future__ import annotations

import argparse
import logging
from logging.handlers import RotatingFileHandler
from pathlib import Path
import signal
import sys

from mac_lab import SERVICE_NAME, SERVICE_VERSION
from mac_lab.config import LabConfig
from mac_lab.hq_reporter import HqReporter
from mac_lab.runner import LabRunner
from mac_lab.server import MacLabServer
from mac_lab.storage import LabStore


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=f"{SERVICE_NAME} v{SERVICE_VERSION}")
    parser.add_argument("--host", default=None, help="Bind host (default env MAC_LAB_HOST or 0.0.0.0)")
    parser.add_argument("--port", type=int, default=None, help="Bind port (default env MAC_LAB_PORT or 18796)")
    parser.add_argument("--repo-root", default=None, help="Override tako-switch-v2 repo root")
    parser.add_argument("--data-dir", default=None, help="Override persistent data/cache/db directory")
    parser.add_argument("--patcher-bin", default=None, help="Override tako-switch binary path for real UI patch testing")
    args = parser.parse_args(argv)

    cfg = LabConfig.from_env(
        repo_root_override=Path(args.repo_root) if args.repo_root else None,
        data_dir_override=Path(args.data_dir) if args.data_dir else None,
        patcher_bin_override=args.patcher_bin,
    )
    if args.host or args.port:
        cfg = LabConfig(
            **{
                **cfg.__dict__,
                "host": args.host or cfg.host,
                "port": args.port or cfg.port,
            }
        )
    cfg.ensure_dirs()
    log_dir = cfg.data_dir / "logs"
    log_dir.mkdir(parents=True, exist_ok=True)
    log_file = log_dir / "mac-lab.log"
    handlers: list[logging.Handler] = [
        RotatingFileHandler(str(log_file), maxBytes=5 * 1024 * 1024, backupCount=3, encoding="utf-8")
    ]
    if sys.stderr is not None:
        try:
            if sys.stderr.isatty():
                handlers.append(logging.StreamHandler(sys.stderr))
        except Exception:
            pass
    logging.basicConfig(
        level=logging.INFO,
        format="%(asctime)s [%(levelname)s] %(name)s: %(message)s",
        handlers=handlers,
        force=True,
    )
    logger = logging.getLogger("tako_mac_lab")

    store = LabStore(cfg.db_path)
    reporter = HqReporter(cfg, store)
    runner = LabRunner(cfg, store, reporter)
    runner.start()

    app = MacLabServer(cfg, store, reporter, runner)
    httpd = app.create_http_server()

    def _shutdown(_sig: int, _frame: object) -> None:
        runner.stop()
        raise SystemExit(0)

    signal.signal(signal.SIGINT, _shutdown)
    signal.signal(signal.SIGTERM, _shutdown)

    logger.info(
        "[%s] v%s listening on http://%s:%s (repo=%s, data=%s, patcher=%s, hq=%s)",
        SERVICE_NAME,
        SERVICE_VERSION,
        cfg.host,
        cfg.port,
        cfg.repo_root,
        cfg.data_dir,
        cfg.patcher_bin or "<none>",
        cfg.hq_url,
    )
    try:
        httpd.serve_forever()
    except SystemExit:
        pass
    finally:
        runner.stop()
        httpd.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
