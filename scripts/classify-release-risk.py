#!/usr/bin/env python3
"""Deterministic L0/L1/L2 release risk tier classifier for Tako Switch managed desktop apps.

Tiers:
  - L0_AUTO:   Patch-only bump, zero high-risk changelog keywords, dual-platform gates pass
               (when gate evidence is supplied) with 0 missing i18n keys and realPatch ok.
               Eligible for automatic PR / canary promotion without manual gatekeeping.
  - L1_REVIEW: Minor/major bump, changelog risk keyword hits, missing i18n keys requiring
               overlay translation, or gate evidence not yet supplied. Requires review / canary.
  - L2_FREEZE: Structural breakage (localization/injection gate failed, realPatch failed,
               codesign failed). Freeze pinned version and dispatch code-adaptation ticket.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
from typing import Any

HIGH_RISK_HINTS = {"auth_region", "packaging_runtime", "config_mcp", "updater_downloader", "breaking"}


def _parse_numeric_parts(version: str) -> tuple[int, ...]:
    nums = [int(x) for x in re.findall(r"\d+", version or "")]
    return tuple(nums)


def classify_version_jump(pinned: str, upstream: str) -> str:
    """Return 'same', 'patch', 'minor', 'major', or 'unknown'."""
    if not pinned or not upstream:
        return "unknown"
    if pinned.strip() == upstream.strip():
        return "same"
    p = _parse_numeric_parts(pinned)
    u = _parse_numeric_parts(upstream)
    if len(p) < 2 or len(u) < 2:
        return "unknown"
    if p[0] != u[0]:
        return "major"
    if p[1] != u[1]:
        return "minor"
    return "patch"


def classify_candidate_risk(
    *,
    app_id: str,
    pinned_version: str,
    upstream_version: str,
    risk_hints: list[str] | None = None,
    gate_reports: list[dict[str, Any]] | None = None,
) -> dict[str, Any]:
    """Classify an upstream candidate into L0_AUTO, L1_REVIEW, or L2_FREEZE."""
    reasons: list[str] = []
    jump = classify_version_jump(pinned_version, upstream_version)
    hints = sorted({str(h).strip() for h in (risk_hints or []) if str(h).strip()})
    hit_high = [h for h in hints if h in HIGH_RISK_HINTS]

    # Inspect gate reports if provided
    gate_fail_reasons: list[str] = []
    gate_review_reasons: list[str] = []
    platforms_seen: set[str] = set()
    for rep in gate_reports or []:
        plat = str(rep.get("platform") or "unknown")
        platforms_seen.add(plat)
        gate = rep.get("gate") if isinstance(rep.get("gate"), dict) else rep
        gates = gate.get("gates") or {}
        extra = gate.get("extraAudit") or {}

        for gname in ("localization", "injection"):
            st = str((gates.get(gname) or {}).get("status") or "").lower()
            if st == "fail":
                gate_fail_reasons.append(f"{plat}:{gname}=fail")
            elif st == "warn":
                gate_review_reasons.append(f"{plat}:{gname}=warn")

        if app_id in ("claude", "antigravity"):
            rp = extra.get("realPatch") or {}
            if rp.get("executed") and not rp.get("ok"):
                gate_fail_reasons.append(f"{plat}:realPatch failed ({rp.get('error') or 'unknown'})")
            elif not rp.get("executed"):
                gate_review_reasons.append(f"{plat}:realPatch not executed")
            elif plat == "macos" and rp.get("codesignOk") is False:
                gate_fail_reasons.append("macos:codesign failed after realPatch")

        miss_cnt = extra.get("i18nMissingCount")
        if isinstance(miss_cnt, int) and miss_cnt > 0:
            gate_review_reasons.append(f"{plat}:新增未翻译词条 {miss_cnt} 条（需跑 i18n-overlay 补译）")

    if gate_fail_reasons:
        return {
            "tier": "L2_FREEZE",
            "label": "🔴 L2 冻结适配",
            "versionJump": jump,
            "autoEligible": False,
            "reasons": gate_fail_reasons,
        }

    if jump == "same":
        return {
            "tier": "L0_AUTO",
            "label": "✅ 已同步",
            "versionJump": jump,
            "autoEligible": False,
            "reasons": ["与线上锁定版本一致"],
        }

    if jump != "patch":
        reasons.append(f"版本号为 {jump} 跨度升级 ({pinned_version} -> {upstream_version})")
    if hit_high:
        reasons.append(f"更新日志命中风险词: {', '.join(hit_high)}")
    reasons.extend(gate_review_reasons)

    if gate_reports is not None:
        missing_plats = {"macos", "windows"} - platforms_seen
        if missing_plats:
            reasons.append(f"缺少双平台门禁证据: {', '.join(sorted(missing_plats))}")

    if not reasons:
        if gate_reports is None:
            return {
                "tier": "L0_CANDIDATE",
                "label": "🟢 L0 候选（待双端门禁自动放行）",
                "versionJump": jump,
                "autoEligible": True,
                "reasons": [f"纯 patch 增量 ({pinned_version} -> {upstream_version}) 且更新日志零高危词"],
            }
        return {
            "tier": "L0_AUTO",
            "label": "🟢 L0 可自动放行",
            "versionJump": jump,
            "autoEligible": True,
            "reasons": [
                f"纯 patch 增量 ({pinned_version} -> {upstream_version})、零高危词、双平台三门禁与真汉化全绿且 0 缺词"
            ],
        }

    return {
        "tier": "L1_REVIEW",
        "label": "🟡 L1 半自动审阅",
        "versionJump": jump,
        "autoEligible": False,
        "reasons": reasons,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Classify Tako Switch candidate release risk (L0/L1/L2).")
    parser.add_argument("--app", required=True)
    parser.add_argument("--pinned", required=True)
    parser.add_argument("--upstream", required=True)
    parser.add_argument("--hints", default="", help="Comma-separated risk hint categories")
    parser.add_argument("--gate-json", action="append", default=[], help="Optional TestBench gate report JSON(s)")
    args = parser.parse_args(argv)

    hints = [h.strip() for h in args.hints.split(",") if h.strip()]
    reports = [json.loads(Path(p).read_text(encoding="utf-8")) for p in args.gate_json] if args.gate_json else None
    result = classify_candidate_risk(
        app_id=args.app,
        pinned_version=args.pinned,
        upstream_version=args.upstream,
        risk_hints=hints,
        gate_reports=reports,
    )
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0 if result["tier"] != "L2_FREEZE" else 2


if __name__ == "__main__":
    raise SystemExit(main())
