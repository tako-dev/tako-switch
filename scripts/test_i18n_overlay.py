#!/usr/bin/env python3
"""Unit tests for scripts/i18n-overlay.py (hot-update dictionary guardrails & manifest builder)."""

from __future__ import annotations

from datetime import datetime, timezone
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

SCRIPT_PATH = Path(__file__).resolve().with_name("i18n-overlay.py")
SPEC = importlib.util.spec_from_file_location("i18n_overlay", SCRIPT_PATH)
assert SPEC and SPEC.loader
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


class TestI18nOverlay(unittest.TestCase):
    def test_placeholder_parity_guard_catches_drops_and_allows_reordering(self) -> None:
        # Reordering placeholders in Chinese is valid as long as the exact token multiset matches
        self.assertEqual(
            MOD.validate_translation_entry(
                "Updated {count} files in {dir}",
                "已在 {dir} 更新 {count} 个文件",
            ),
            [],
        )
        # Missing placeholder must fail
        errs = MOD.validate_translation_entry(
            "Updated {count} files in {dir}",
            "已更新 {count} 个文件",
        )
        self.assertTrue(any("placeholder mismatch" in e for e in errs))

        # Broken printf / HTML tag mismatch must fail
        errs2 = MOD.validate_translation_entry(
            "Press <b>Enter</b> to run %s",
            "按 Enter 运行 %s",
        )
        self.assertTrue(any("placeholder mismatch" in e for e in errs2))

    def test_prompt_leak_bloat_and_glossary_guards(self) -> None:
        errs = MOD.validate_translation_entry("Save", "```json\n保存\n```")
        self.assertTrue(any("prompt leak" in e for e in errs))

        bloat = MOD.validate_translation_entry("OK", "确" * 150)
        self.assertTrue(any("bloat" in e for e in bloat))

        gloss = MOD.validate_translation_entry(
            "Configure MCP servers",
            "配置模型上下文协议服务器",
            strict_glossary=True,
        )
        self.assertTrue(any("MCP" in e for e in gloss))
        self.assertEqual(
            MOD.validate_translation_entry(
                "Configure MCP servers",
                "配置 MCP 服务器",
                strict_glossary=True,
            ),
            [],
        )

    def test_build_and_validate_overlay_manifest_roundtrip(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            manifest = root / "i18n-manifest.json"
            packs = root / "i18n-packs"
            res = MOD.build_overlay_pack(
                app_id="claude",
                translations={
                    "Hello {name}": "你好 {name}",
                    "Open MCP settings": "打开 MCP 设置",
                },
                manifest_path=manifest,
                packs_dir=packs,
                revision="20261207.1",
                min_app_version="2.4.0",
                strict_glossary=True,
            )
            self.assertEqual(res["entries"], 2)
            self.assertEqual(res["revision"], "20261207.1")
            self.assertEqual(MOD.validate_manifest(manifest, packs, strict_glossary=True), [])

            # Tampering pack file breaks SHA-256 verification
            pack_file = packs / "claude-overlay.json"
            pack_file.write_text('{"Hello {name}": "改坏了 {name}"}\n', encoding="utf-8")
            errs = MOD.validate_manifest(manifest, packs)
            self.assertTrue(any("sha256 mismatch" in e for e in errs))

    def test_extract_missing_batch_filters_known_keys(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            missing = root / "missing_i18n.json"
            builtin = root / "builtin.json"
            overlay = root / "overlay.json"
            missing.write_text(
                json.dumps(
                    {
                        "missingItems": [
                            {"key": "Already Builtin", "source": "Already Builtin"},
                            {"key": "Already Overlay", "source": "Already Overlay"},
                            {"key": "Brand New {count}", "source": "Brand New {count}"},
                        ]
                    }
                ),
                encoding="utf-8",
            )
            builtin.write_text('{"Already Builtin": "已有"}', encoding="utf-8")
            overlay.write_text('{"Already Overlay": "热更已有"}', encoding="utf-8")
            batch = MOD.extract_missing_batch(
                missing_json_path=missing,
                builtin_dict_path=builtin,
                existing_overlay_path=overlay,
            )
            self.assertEqual(batch["pendingCount"], 1)
            self.assertEqual(batch["keys"], {"Brand New {count}": "Brand New {count}"})

    def test_next_revision_increments_same_day(self) -> None:
        now = datetime(2026, 12, 7, 8, 0, tzinfo=timezone.utc)
        self.assertEqual(MOD.next_revision(None, now=now), "20261207.1")
        self.assertEqual(MOD.next_revision("20261207.1", now=now), "20261207.2")
        self.assertEqual(MOD.next_revision("20261206.9", now=now), "20261207.1")


if __name__ == "__main__":
    unittest.main()
