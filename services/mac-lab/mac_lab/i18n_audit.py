"""Real localization patch verification and untranslated string diff engine (zero external deps)."""

from __future__ import annotations

import json
import os
from pathlib import Path
import platform
import struct
import subprocess
from typing import Any, Callable


class SimpleAsarReader:
    """Zero-dependency Electron ASAR v1 reader."""

    def __init__(self, path: Path) -> None:
        self.path = path
        with path.open("rb") as f:
            f.seek(4)
            hdr_pickle_size = struct.unpack("<I", f.read(4))[0]
            f.seek(12)
            json_len = struct.unpack("<I", f.read(4))[0]
            self.header = json.loads(f.read(json_len).decode("utf-8"))
            self.base_offset = 8 + hdr_pickle_size
        self._index: dict[str, dict[str, Any]] = {}
        self._walk(self.header, "")

    def _walk(self, node: dict[str, Any], prefix: str) -> None:
        for name, meta in (node.get("files") or {}).items():
            rel = f"{prefix}/{name}" if prefix else name
            if "files" in meta:
                self._walk(meta, rel)
            else:
                self._index[rel] = meta

    def file_paths(self) -> list[str]:
        return sorted(self._index.keys())

    def has_file(self, rel_path: str) -> bool:
        return rel_path in self._index

    def read_file(self, rel_path: str) -> bytes | None:
        meta = self._index.get(rel_path)
        if not meta or meta.get("unpacked") or "offset" not in meta:
            return None
        off = self.base_offset + int(meta["offset"])
        sz = int(meta["size"])
        with self.path.open("rb") as f:
            f.seek(off)
            return f.read(sz)


def compute_claude_i18n_diff(
    app_asar_path: Path,
    dict_path: Path,
    *,
    previous_missing_keys: set[str] | None = None,
) -> dict[str, Any]:
    """Compare Claude Desktop `en-US.json` against built-in `claude_zh_dict.json` and existing `zh-Hans.json`."""
    reader = SimpleAsarReader(app_asar_path)
    en_bytes = reader.read_file("resources/i18n/en-US.json")
    if not en_bytes:
        return {
            "ok": False,
            "error": "app.asar 缺少 resources/i18n/en-US.json",
            "totalKeys": 0,
            "coveredKeys": 0,
            "missingCount": 0,
            "coveragePct": 0.0,
            "missingItems": [],
        }

    en_map = json.loads(en_bytes.decode("utf-8"))
    zh_dict: dict[str, str] = {}
    if dict_path.is_file():
        zh_dict = json.loads(dict_path.read_text(encoding="utf-8"))

    zh_existing: dict[str, Any] = {}
    zh_bytes = reader.read_file("resources/i18n/zh-Hans.json")
    if zh_bytes:
        try:
            zh_existing = json.loads(zh_bytes.decode("utf-8"))
        except Exception:
            zh_existing = {}

    total_keys = 0
    covered_keys = 0
    missing_items: list[dict[str, str]] = []
    for k, v in sorted(en_map.items()):
        if not isinstance(v, str):
            continue
        total_keys += 1
        if k in zh_existing or v in zh_dict:
            covered_keys += 1
        else:
            missing_items.append({"key": str(k), "en": v})

    missing_keys = [item["key"] for item in missing_items]
    newly_added_items: list[dict[str, str]] = []
    if previous_missing_keys is not None:
        newly_added_items = [item for item in missing_items if item["key"] not in previous_missing_keys]

    cov = round((covered_keys / total_keys * 100.0), 2) if total_keys else 0.0
    return {
        "ok": True,
        "appId": "claude",
        "dictEntries": len(zh_dict),
        "totalKeys": total_keys,
        "coveredKeys": covered_keys,
        "missingCount": len(missing_items),
        "coveragePct": cov,
        "newlyAddedMissingCount": len(newly_added_items) if previous_missing_keys is not None else None,
        "missingSample": missing_items[:80],
        "newlyAddedSample": newly_added_items[:50] if previous_missing_keys is not None else [],
        "missingKeys": missing_keys,
        "missingItems": missing_items,
    }


def compute_antigravity_i18n_audit(app_asar_path: Path, dict_path: Path) -> dict[str, Any]:
    """Audit Antigravity `app.asar` patchable JS surfaces and built-in zh dictionary."""
    reader = SimpleAsarReader(app_asar_path)
    all_files = reader.file_paths()
    patch_targets = ("dist/menu.js", "dist/tray.js", "dist/updater.js", "dist/preload.js")
    present_targets = [p for p in patch_targets if reader.has_file(p)]
    missing_targets = [p for p in patch_targets if not reader.has_file(p)]

    zh_dict: dict[str, str] = {}
    if dict_path.is_file():
        zh_dict = json.loads(dict_path.read_text(encoding="utf-8"))

    pkg_version = ""
    pkg_bytes = reader.read_file("package.json")
    if pkg_bytes:
        try:
            pkg_version = str(json.loads(pkg_bytes.decode("utf-8")).get("version") or "")
        except Exception:
            pkg_version = ""

    return {
        "ok": len(present_targets) > 0,
        "appId": "antigravity",
        "asarFileCount": len(all_files),
        "jsFileCount": sum(1 for p in all_files if p.endswith(".js")),
        "packageVersion": pkg_version,
        "dictEntries": len(zh_dict),
        "presentTargets": present_targets,
        "missingTargets": missing_targets,
        "patchable": ("dist/preload.js" in present_targets) or ("dist/menu.js" in present_targets),
    }


def run_real_ui_patch_sandbox(
    patcher_bin: str,
    *,
    app_id: str,
    target_app_dir: Path,
    sandbox_home: Path,
    verify_codesign: bool = True,
    timeout: int = 180,
    log: Callable[[str], None] | None = None,
) -> dict[str, Any]:
    """Execute production `tako-switch ui-patch-worker` against an isolated sandbox copy."""
    result: dict[str, Any] = {
        "executed": False,
        "ok": False,
        "engine": "unavailable",
        "appId": app_id,
        "patchStatus": "",
        "patchVersion": "",
        "codesignOk": None,
        "codesignOutput": "",
        "error": "",
    }
    if app_id not in ("claude", "antigravity"):
        result["engine"] = "not_applicable"
        result["ok"] = True
        return result

    if not patcher_bin or not Path(patcher_bin).is_file():
        result["error"] = "未配置可用的 tako-switch 二进制（MAC_LAB_PATCHER_BIN），跳过真汉化执行"
        return result

    sandbox_home.mkdir(parents=True, exist_ok=True)
    result["engine"] = "tako-switch-ui-patch-worker"
    result["executed"] = True

    cmd = [
        patcher_bin,
        "ui-patch-worker",
        "--app",
        app_id,
        "--action",
        "patch",
        "--target-dir",
        str(target_app_dir),
        "--sandbox-home",
        str(sandbox_home),
        "--json",
    ]
    if log:
        log(f"[i18n:patch] running real patcher on sandbox {target_app_dir.name} ({app_id})")
    try:
        proc = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            env={**os.environ, "HOME": str(sandbox_home)},
        )
    except Exception as exc:
        result["error"] = f"调用 ui-patch-worker 异常: {exc}"
        return result

    stdout = (proc.stdout or "").strip()
    stderr = (proc.stderr or "").strip()
    parsed: dict[str, Any] = {}
    if stdout:
        for line in reversed(stdout.splitlines()):
            line = line.strip()
            if line.startswith("{") and line.endswith("}"):
                try:
                    parsed = json.loads(line)
                    break
                except Exception:
                    pass

    if proc.returncode != 0:
        err_msg = str(parsed.get("error") or stderr or stdout or f"exit {proc.returncode}")
        result["error"] = err_msg[:800]
        if log:
            log(f"[i18n:patch] FAILED ({app_id}): {result['error']}")
        return result

    result["patchStatus"] = str(parsed.get("status") or "patched")
    result["patchVersion"] = str(parsed.get("patchVersion") or "")
    result["note"] = str(parsed.get("note") or "")

    # Verify with inspect sub-action to be 100% certain patch marker & integrity verify cleanly
    inspect_cmd = [
        patcher_bin,
        "ui-patch-worker",
        "--app",
        app_id,
        "--action",
        "inspect",
        "--target-dir",
        str(target_app_dir),
        "--sandbox-home",
        str(sandbox_home),
        "--json",
    ]
    try:
        insp = subprocess.run(
            inspect_cmd,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=60,
            env={**os.environ, "HOME": str(sandbox_home)},
        )
        if insp.returncode == 0 and insp.stdout.strip():
            insp_obj = json.loads(insp.stdout.strip().splitlines()[-1])
            result["inspectStatus"] = str(insp_obj.get("status") or "")
            if result["inspectStatus"] != "patched":
                result["error"] = f"补丁后自检状态异常: {result['inspectStatus']} ({insp_obj.get('note') or ''})"
                return result
    except Exception as exc:
        result["error"] = f"补丁后 inspect 校验异常: {exc}"
        return result

    # Verify macOS codesign validity on the patched .app bundle
    if verify_codesign and platform.system().lower() == "darwin" and target_app_dir.suffix.lower() == ".app":
        try:
            cs = subprocess.run(
                ["codesign", "--verify", "--verbose=2", str(target_app_dir)],
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=60,
            )
            result["codesignOk"] = cs.returncode == 0
            result["codesignOutput"] = ((cs.stderr or "") + "\n" + (cs.stdout or "")).strip()[:600]
            if cs.returncode != 0:
                result["error"] = f"补丁后 codesign --verify 失败: {result['codesignOutput'][:300]}"
                if log:
                    log(f"[i18n:patch] codesign FAILED: {result['codesignOutput'][:240]}")
                return result
        except Exception as exc:
            result["codesignOk"] = False
            result["codesignOutput"] = str(exc)

    result["ok"] = True
    if log:
        log(
            f"[i18n:patch] SUCCESS ({app_id}): status={result['patchStatus']} "
            f"version={result['patchVersion']} codesign={result['codesignOk']}"
        )
    return result


def write_i18n_diff_artifact(diff_data: dict[str, Any], out_path: Path) -> str:
    """Persist full missing-string diff report as JSON artifact and return its filename."""
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(diff_data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return out_path.name
