#!/usr/bin/env python3
"""Unit tests for scripts/testbench-run-gate.py ($LAB_OUT mapping & helpers)."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import tempfile
import unittest


SCRIPT_PATH = Path(__file__).resolve().parent / "testbench-run-gate.py"
SPEC = importlib.util.spec_from_file_location("testbench_run_gate", SCRIPT_PATH)
assert SPEC and SPEC.loader
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


class TestBenchRunGateTests(unittest.TestCase):
    def test_gate_result_to_checks_maps_statuses(self) -> None:
        gate_res = {
            "version": "0.1.59",
            "overall": "warn",
            "gates": {
                "localization": {"status": "pass", "details": ["词典覆盖 100%"]},
                "injection": {"status": "warn", "details": ["可选伴随镜像跳过"]},
                "anomalyAudit": {"status": "fail", "details": ["新增未备案 helper"]},
            },
        }
        checks = MOD._gate_result_to_checks("dsh-tako", "macos", gate_res, strict_warn=False)
        self.assertEqual(len(checks), 3)
        self.assertTrue(checks[0]["ok"])
        self.assertTrue(checks[1]["ok"])
        self.assertFalse(checks[2]["ok"])
        self.assertIn("[WARN]", checks[1]["detail"])

        strict_checks = MOD._gate_result_to_checks("dsh-tako", "macos", gate_res, strict_warn=True)
        self.assertFalse(strict_checks[1]["ok"])

    def test_smoke_result_to_check(self) -> None:
        chk = MOD._smoke_result_to_check(
            "dsh-tako",
            "windows",
            "0.1.59",
            "pass",
            {"survived_sec": 12, "peak_processes": 3, "crash_events": []},
            strict_warn=False,
        )
        self.assertTrue(chk["ok"])
        self.assertIn("存活 12s", chk["detail"])

    def test_copy_artifacts_prefixes_and_copies(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            src = Path(td) / "src"
            dst = Path(td) / "out"
            src.mkdir()
            dst.mkdir()
            (src / "smoke.png").write_bytes(b"PNG")
            copied = MOD._copy_artifacts(src, dst, "macos-dsh-tako")
            self.assertEqual(copied, ["macos-dsh-tako-smoke.png"])
            self.assertTrue((dst / "macos-dsh-tako-smoke.png").is_file())


if __name__ == "__main__":
    unittest.main()
