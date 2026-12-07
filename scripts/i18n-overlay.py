#!/usr/bin/env python3
"""Hot-update i18n overlay pack validator, builder, and missing-key extractor for Tako Switch.

Works directly with `src-tauri/src/adapters/i18n_packs.rs`:
  - Validates `manifest/i18n-manifest.json` + `manifest/i18n-packs/<app>-overlay.json`
    (schema, SHA-256 checksums, placeholder parity, prompt-leak & bloat guards).
  - Builds & updates an overlay pack + manifest entry from candidate translations.
  - Extracts genuinely untranslated keys from TestBench `missing_i18n.json` with a
    protected terminology glossary ready for automated batch translation.
"""

from __future__ import annotations

import argparse
from collections import Counter
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import sys
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_MANIFEST = REPO_ROOT / "manifest" / "i18n-manifest.json"
DEFAULT_PACKS_DIR = REPO_ROOT / "manifest" / "i18n-packs"
VALID_APPS = ("claude", "antigravity")

CDN_BASE = "https://dl.lven.asia/tako-switch/i18n"
GITHUB_RAW_BASE = "https://raw.githubusercontent.com/tako-dev/tako-switch/main/manifest/i18n-packs"

# Deterministic placeholder token patterns (ICU / mustache / printf / HTML tags / $1)
_PLACEHOLDER_PATTERNS = [
    re.compile(r"\{\{[^{}]+\}\}"),
    re.compile(r"\{[A-Za-z0-9_.-]+\}"),
    re.compile(r"%(?:\d+\$)?[-+0 #]*(?:\d+)?(?:\.\d+)?[sdifuxXo%]"),
    re.compile(r"</?[A-Za-z][A-Za-z0-9_-]*(?:\s[^>]*)?>"),
    re.compile(r"\$\d+"),
]

_PROMPT_LEAK_MARKERS = (
    "```",
    "here is the translation",
    "translation:",
    "译文如下",
    "以下是翻译",
)

PROTECTED_GLOSSARY_TERMS = (
    "MCP",
    "Worktree",
    "Claude",
    "Codex",
    "Antigravity",
    "Tako",
    "GitHub",
    "JSON",
    "SSH",
    "API",
    "OAuth",
)


def _utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def extract_placeholders(text: str) -> Counter[str]:
    """Extract placeholder & markup tokens that must be preserved identically."""
    found: list[str] = []
    masked = text
    for pat in _PLACEHOLDER_PATTERNS:
        for m in pat.finditer(masked):
            found.append(m.group(0))
        masked = pat.sub(" ", masked)
    return Counter(found)


def validate_translation_entry(key: str, value: str, *, strict_glossary: bool = False) -> list[str]:
    """Return list of guardrail violation strings for a single (source, translation) pair."""
    errs: list[str] = []
    if not isinstance(key, str) or not key:
        return ["empty or non-string source key"]
    if not isinstance(value, str) or not value.strip():
        return [f"empty translation for key {key!r}"]

    # Reject control characters other than \n / \t
    for ch in value:
        code = ord(ch)
        if code < 32 and ch not in ("\n", "\t"):
            errs.append(f"control char 0x{code:02x} in translation for {key!r}")
            break

    low = value.lower()
    for marker in _PROMPT_LEAK_MARKERS:
        if marker in low and marker not in key.lower():
            errs.append(f"suspected LLM prompt leak ({marker!r}) in translation for {key!r}")

    src_ph = extract_placeholders(key)
    dst_ph = extract_placeholders(value)
    if src_ph != dst_ph:
        errs.append(
            f"placeholder mismatch for {key!r}: expected {dict(src_ph)}, got {dict(dst_ph)}"
        )

    if len(value) > max(120, len(key) * 6):
        errs.append(
            f"translation length bloat for {key!r}: src={len(key)} chars, dst={len(value)} chars"
        )

    if strict_glossary:
        for term in PROTECTED_GLOSSARY_TERMS:
            if re.search(rf"\b{re.escape(term)}\b", key) and term.lower() not in low:
                errs.append(f"missing protected term {term!r} in translation for {key!r}")

    return errs


def validate_overlay_dict(data: Any, *, strict_glossary: bool = False) -> list[str]:
    if not isinstance(data, dict) or not data:
        return ["overlay dictionary must be a non-empty JSON object"]
    errs: list[str] = []
    for k, v in data.items():
        errs.extend(validate_translation_entry(k, v, strict_glossary=strict_glossary))
    return errs


def validate_manifest(
    manifest_path: Path = DEFAULT_MANIFEST,
    packs_dir: Path = DEFAULT_PACKS_DIR,
    *,
    strict_glossary: bool = False,
) -> list[str]:
    errs: list[str] = []
    if not manifest_path.is_file():
        return [f"missing manifest file: {manifest_path}"]
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except Exception as exc:
        return [f"invalid JSON in {manifest_path}: {exc}"]

    if manifest.get("schemaVersion") != 1:
        errs.append(f"schemaVersion must be 1, got {manifest.get('schemaVersion')!r}")
    apps = manifest.get("apps")
    if not isinstance(apps, dict):
        return errs + ["manifest.apps must be a JSON object"]

    for app_id, entry in apps.items():
        if app_id not in VALID_APPS:
            errs.append(f"unsupported app_id in i18n manifest: {app_id!r}")
            continue
        if not isinstance(entry, dict):
            errs.append(f"entry for {app_id} must be an object")
            continue
        rev = str(entry.get("revision") or "").strip()
        if not rev:
            errs.append(f"{app_id}: missing revision")
        url = str(entry.get("url") or "").strip()
        if not url.startswith("https://"):
            errs.append(f"{app_id}: url must start with https:// (got {url!r})")
        exp_sha = str(entry.get("sha256") or "").strip().lower()
        if len(exp_sha) != 64:
            errs.append(f"{app_id}: sha256 must be 64-char hex (got {exp_sha!r})")

        pack_file = packs_dir / f"{app_id}-overlay.json"
        if not pack_file.is_file():
            errs.append(f"{app_id}: missing local pack file {pack_file}")
            continue
        raw = pack_file.read_bytes()
        actual_sha = _sha256_bytes(raw)
        if exp_sha and actual_sha != exp_sha:
            errs.append(f"{app_id}: sha256 mismatch (manifest={exp_sha[:12]}, file={actual_sha[:12]})")
        try:
            pack_data = json.loads(raw.decode("utf-8"))
        except Exception as exc:
            errs.append(f"{app_id}: invalid JSON in {pack_file}: {exc}")
            continue
        for e in validate_overlay_dict(pack_data, strict_glossary=strict_glossary):
            errs.append(f"{app_id}: {e}")

    return errs


def next_revision(existing_rev: str | None = None, now: datetime | None = None) -> str:
    day = (now or datetime.now(timezone.utc)).strftime("%Y%m%d")
    if existing_rev and existing_rev.startswith(f"{day}."):
        try:
            seq = int(existing_rev.split(".", 1)[1]) + 1
            return f"{day}.{seq}"
        except ValueError:
            pass
    return f"{day}.1"


def build_overlay_pack(
    *,
    app_id: str,
    translations: dict[str, str],
    manifest_path: Path = DEFAULT_MANIFEST,
    packs_dir: Path = DEFAULT_PACKS_DIR,
    merge_existing: bool = True,
    revision: str = "",
    min_app_version: str = "",
    strict_glossary: bool = False,
) -> dict[str, Any]:
    if app_id not in VALID_APPS:
        raise ValueError(f"unsupported app_id: {app_id}")

    merged: dict[str, str] = {}
    pack_file = packs_dir / f"{app_id}-overlay.json"
    if merge_existing and pack_file.is_file():
        old_data = json.loads(pack_file.read_text(encoding="utf-8"))
        if isinstance(old_data, dict):
            merged.update({str(k): str(v) for k, v in old_data.items()})
    merged.update(translations)

    errs = validate_overlay_dict(merged, strict_glossary=strict_glossary)
    if errs:
        raise ValueError("overlay validation failed:\n  - " + "\n  - ".join(errs[:20]))

    packs_dir.mkdir(parents=True, exist_ok=True)
    canonical = json.dumps(dict(sorted(merged.items())), ensure_ascii=False, indent=2) + "\n"
    raw_bytes = canonical.encode("utf-8")
    pack_file.write_bytes(raw_bytes)
    sha = _sha256_bytes(raw_bytes)

    if manifest_path.is_file():
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    else:
        manifest = {"schemaVersion": 1, "generatedAt": _utc_now(), "apps": {}}

    existing_entry = (manifest.get("apps") or {}).get(app_id) or {}
    rev = revision.strip() or next_revision(existing_entry.get("revision"))
    entry: dict[str, Any] = {
        "revision": rev,
        "url": f"{CDN_BASE}/{app_id}-overlay.json",
        "fallbackUrl": f"{GITHUB_RAW_BASE}/{app_id}-overlay.json",
        "sha256": sha,
    }
    if min_app_version.strip():
        entry["minAppVersion"] = min_app_version.strip()

    manifest["schemaVersion"] = 1
    manifest["generatedAt"] = _utc_now()
    manifest.setdefault("apps", {})[app_id] = entry
    manifest_path.parent.mkdir(parents=True, exist_ok=True)
    manifest_path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return {
        "appId": app_id,
        "revision": rev,
        "entries": len(merged),
        "bytes": len(raw_bytes),
        "sha256": sha,
        "packFile": str(pack_file),
    }


def extract_missing_batch(
    *,
    missing_json_path: Path,
    builtin_dict_path: Path | None = None,
    existing_overlay_path: Path | None = None,
) -> dict[str, Any]:
    raw = json.loads(missing_json_path.read_text(encoding="utf-8"))
    items = raw.get("missingItems") or raw.get("missingSample") or raw.get("missing") or []
    known: set[str] = set()
    for path in (builtin_dict_path, existing_overlay_path):
        if path and path.is_file():
            try:
                d = json.loads(path.read_text(encoding="utf-8"))
                if isinstance(d, dict):
                    known.update(d.keys())
            except Exception:
                pass

    pending: dict[str, str] = {}
    for item in items:
        if isinstance(item, str):
            k = item
            src = item
        elif isinstance(item, dict):
            k = str(item.get("key") or item.get("source") or item.get("text") or "").strip()
            src = str(item.get("source") or item.get("en") or k)
        else:
            continue
        if k and k not in known:
            pending[k] = src

    return {
        "pendingCount": len(pending),
        "protectedGlossary": list(PROTECTED_GLOSSARY_TERMS),
        "rules": [
            "保持所有占位符（{0}/{name}/{{var}}/%s/HTML标签）逐字节不变",
            "保留专有名词与产品名（MCP/Worktree/Claude/Codex/Antigravity/Tako）不强行意译",
            "仅输出扁平 JSON 对象 {key: 简体中文译文}，禁止附加解释文本或 Markdown 代码块",
        ],
        "keys": pending,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Manage Tako Switch hot-update i18n overlay packs.")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_val = sub.add_parser("validate", help="Validate i18n-manifest.json and all overlay packs")
    p_val.add_argument("--manifest", default=str(DEFAULT_MANIFEST))
    p_val.add_argument("--packs-dir", default=str(DEFAULT_PACKS_DIR))
    p_val.add_argument("--strict-glossary", action="store_true")

    p_bld = sub.add_parser("build", help="Validate & build overlay pack and update i18n-manifest.json")
    p_bld.add_argument("--app", required=True, choices=list(VALID_APPS))
    p_bld.add_argument("--overlay", required=True, help="Path to candidate translations JSON object")
    p_bld.add_argument("--manifest", default=str(DEFAULT_MANIFEST))
    p_bld.add_argument("--packs-dir", default=str(DEFAULT_PACKS_DIR))
    p_bld.add_argument("--replace", action="store_true", help="Replace existing overlay instead of merging")
    p_bld.add_argument("--revision", default="")
    p_bld.add_argument("--min-app-version", default="")
    p_bld.add_argument("--strict-glossary", action="store_true")

    p_ext = sub.add_parser("extract-prompt", help="Extract untranslated keys from missing_i18n.json")
    p_ext.add_argument("--missing-json", required=True)
    p_ext.add_argument("--app", choices=list(VALID_APPS), default="claude")
    p_ext.add_argument("--packs-dir", default=str(DEFAULT_PACKS_DIR))
    p_ext.add_argument("--out", default="", help="Optional output JSON path")

    args = parser.parse_args(argv)
    if args.cmd == "validate":
        errs = validate_manifest(
            Path(args.manifest), Path(args.packs_dir), strict_glossary=args.strict_glossary
        )
        if errs:
            print("i18n-overlay validate FAILED:")
            for e in errs:
                print(f"  - {e}")
            return 1
        m = json.loads(Path(args.manifest).read_text(encoding="utf-8"))
        print(f"i18n-overlay validate OK (apps={list((m.get('apps') or {}).keys())})")
        return 0

    if args.cmd == "build":
        cand = json.loads(Path(args.overlay).read_text(encoding="utf-8"))
        if not isinstance(cand, dict):
            raise SystemExit("overlay JSON must be an object")
        info = build_overlay_pack(
            app_id=args.app,
            translations={str(k): str(v) for k, v in cand.items()},
            manifest_path=Path(args.manifest),
            packs_dir=Path(args.packs_dir),
            merge_existing=not args.replace,
            revision=args.revision,
            min_app_version=args.min_app_version,
            strict_glossary=args.strict_glossary,
        )
        print(json.dumps(info, ensure_ascii=False, indent=2))
        return 0

    if args.cmd == "extract-prompt":
        builtin = (
            REPO_ROOT / "src-tauri" / "src" / "adapters" / f"{args.app}_zh_dict.json"
        )
        existing = Path(args.packs_dir) / f"{args.app}-overlay.json"
        batch = extract_missing_batch(
            missing_json_path=Path(args.missing_json),
            builtin_dict_path=builtin,
            existing_overlay_path=existing,
        )
        out_txt = json.dumps(batch, ensure_ascii=False, indent=2) + "\n"
        if args.out:
            Path(args.out).write_text(out_txt, encoding="utf-8")
        else:
            print(out_txt)
        return 0

    return 2


if __name__ == "__main__":
    raise SystemExit(main())
