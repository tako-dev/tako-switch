#!/usr/bin/env python3
"""Unit tests for scripts/classify-release-risk.py (L0/L1/L2 release risk tiers)."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import unittest

SCRIPT_PATH = Path(__file__).resolve().with_name("classify-release-risk.py")
SPEC = importlib.util.spec_from_file_location("classify_release_risk", SCRIPT_PATH)
assert SPEC and SPEC.loader
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


def _ok_report(platform: str, *, missing: int = 0, real_ok: bool = True, executed: bool = True) -> dict:
    return {
        "platform": platform,
        "gate": {
            "gates": {
                "localization": {"status": "pass"},
                "injection": {"status": "pass"},
                "anomalyAudit": {"status": "pass"},
            },
            "extraAudit": {
                "i18nMissingCount": missing,
                "realPatch": {"executed": executed, "ok": real_ok, "codesignOk": True},
            },
        },
    }


class TestClassifyReleaseRisk(unittest.TestCase):
    def test_l0_auto_for_clean_patch_with_dual_real_patch(self) -> None:
        res = MOD.classify_candidate_risk(
            app_id="claude",
            pinned_version="18.35363.0",
            upstream_version="18.35363.2",
            risk_hints=[],
            gate_reports=[_ok_report("macos"), _ok_report("windows")],
        )
        self.assertEqual(res["tier"], "L0_AUTO")
        self.assertTrue(res["autoEligible"])

    def test_l1_review_on_minor_bump_or_risk_hints_or_missing_i18n(self) -> None:
        res_minor = MOD.classify_candidate_risk(
            app_id="antigravity",
            pinned_version="2.37.0",
            upstream_version="2.38.0",
            risk_hints=["packaging_runtime"],
            gate_reports=[_ok_report("macos"), _ok_report("windows")],
        )
        self.assertEqual(res_minor["tier"], "L1_REVIEW")
        self.assertFalse(res_minor["autoEligible"])

        res_i18n = MOD.classify_candidate_risk(
            app_id="claude",
            pinned_version="18.35363.0",
            upstream_version="18.35363.2",
            risk_hints=[],
            gate_reports=[_ok_report("macos", missing=12), _ok_report("windows", missing=12)],
        )
        self.assertEqual(res_i18n["tier"], "L1_REVIEW")
        self.assertTrue(any("未翻译词条 12" in r for r in res_i18n["reasons"]))

    def test_l2_freeze_on_real_patch_failure(self) -> None:
        res = MOD.classify_candidate_risk(
            app_id="antigravity",
            pinned_version="2.37.0",
            upstream_version="2.37.1",
            risk_hints=[],
            gate_reports=[_ok_report("macos"), _ok_report("windows", real_ok=False)],
        )
        self.assertEqual(res["tier"], "L2_FREEZE")
        self.assertFalse(res["autoEligible"])


if __name__ == "__main__":
    unittest.main()
