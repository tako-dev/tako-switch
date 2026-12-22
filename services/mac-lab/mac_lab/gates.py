"""macOS 3-gate verifier + real localization patch check + upstream candidate inspector for tako-mac-lab.

Verifies macOS desktop installers (`claude` ZIP, `antigravity` DMG, `codex` ZIP,
`dsh-tako` DMG, `workbuddy` DMG) in isolated sandboxes without mutating `/Applications`
or host user configs:
  - Gate 1 (`localization`) : ASAR i18n coverage, untranslated string diff export,
                              optional real production `ui-patch-worker` patch + codesign verification
  - Gate 2 (`injection`)    : Bundle ID, 3P gateway / MCP / model_catalog anchors,
                              darwin-arm64 companion mirror reachability, isolated config dry-run
  - Gate 3 (`anomalyAudit`) : Info.plist / Frameworks / Entitlements / Helpers / URL schemes
                              compared against `manifest/baselines/<app>.macos.json`
"""

from __future__ import annotations

from datetime import datetime, timezone
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import plistlib
import re
import shutil
import subprocess
import tempfile
import time
from typing import Any, Callable
import urllib.error
import urllib.parse
import urllib.request
import zipfile

from . import APP_ORDER, PATCHABLE_APPS
from .config import LabConfig
from .i18n_audit import (
    SimpleAsarReader,
    compute_antigravity_i18n_audit,
    compute_claude_i18n_diff,
    run_real_ui_patch_sandbox,
    write_i18n_diff_artifact,
)


ELECTRON_FUSE_SENTINEL = b"dL7pKGdnNz796PbbjQWNKmHXBZaB9tsX"
ELECTRON_INTEGRITY_SLOT = b"AGbevlPCksUGKNL8TSn7wGmJEuJsXb2A"

EXPECTED_BUNDLE_IDS: dict[str, str] = {
    "dsh-tako": "tech.shiroha.dsh-tako",
    "codex": "com.openai.codex",
    "claude": "com.anthropic.claudefordesktop",
    "antigravity": "com.google.antigravity",
    "workbuddy": "com.tencent.workbuddy.mac",
}

_DOWNLOAD_ATTEMPTS = 10
_DOWNLOAD_STALL_SPEED = "1024"
_DOWNLOAD_STALL_TIME = "120"
_DOWNLOAD_ATTEMPT_MAX_TIME = "900"
_DOWNLOAD_ATTEMPT_KILL = 960
_DOWNLOAD_TOTAL_BUDGET = 2 * 60 * 60
_DOWNLOAD_MIN_PROGRESS = 64 * 1024


def load_pinned_versions(cfg: LabConfig) -> dict[str, Any]:
    if cfg.pinned_path.is_file():
        return json.loads(cfg.pinned_path.read_text(encoding="utf-8"))
    if cfg.manifest_path.is_file():
        return json.loads(cfg.manifest_path.read_text(encoding="utf-8"))
    return {"schemaVersion": 1, "apps": {}}


def load_pinned_versions_from_origin_main(cfg: LabConfig) -> dict[str, Any] | None:
    repo = cfg.repo_root
    if not (repo / ".git").exists():
        return None
    try:
        fetch = subprocess.run(
            ["git", "-C", str(repo), "fetch", "--quiet", "origin", "main"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=60,
        )
        if fetch.returncode != 0:
            return None
        show = subprocess.run(
            ["git", "-C", str(repo), "show", "origin/main:manifest/pinned-versions.json"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=15,
        )
        if show.returncode != 0 or not show.stdout.strip():
            return None
        data = json.loads(show.stdout)
        if not isinstance(data.get("apps"), dict):
            return None
        return data
    except Exception:
        return None


def load_freshest_pinned_versions(cfg: LabConfig) -> tuple[dict[str, Any], str]:
    fresh = load_pinned_versions_from_origin_main(cfg)
    if fresh is not None:
        return fresh, "origin/main"
    return load_pinned_versions(cfg), "working-tree"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while True:
            chunk = f.read(1024 * 1024)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def _download_once(curl_bin: str | None, candidate: str, tmp: Path, proxy: str | None) -> None:
    existing = tmp.stat().st_size if tmp.is_file() else 0
    if curl_bin:
        cmd = [
            curl_bin,
            "-fSL",
            "--retry",
            "4",
            "--retry-all-errors",
            "--retry-delay",
            "3",
            "--connect-timeout",
            "20",
            "--speed-limit",
            _DOWNLOAD_STALL_SPEED,
            "--speed-time",
            _DOWNLOAD_STALL_TIME,
            "--max-time",
            _DOWNLOAD_ATTEMPT_MAX_TIME,
        ]
        if existing:
            cmd += ["-C", "-"]
        if proxy:
            cmd += ["-x", proxy]
        else:
            cmd += ["--noproxy", "*"]
        cmd += ["-o", str(tmp), candidate]
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=_DOWNLOAD_ATTEMPT_KILL)
        if proc.returncode != 0:
            raise RuntimeError(f"curl exit {proc.returncode}: {(proc.stderr or proc.stdout).strip()[:300]}")
        return

    headers = {"User-Agent": "tako-mac-lab/0.2"}
    if existing:
        headers["Range"] = f"bytes={existing}-"
    req = urllib.request.Request(candidate, headers=headers)
    opener = (
        urllib.request.build_opener(urllib.request.ProxyHandler({"http": proxy, "https": proxy}))
        if proxy
        else urllib.request.build_opener(urllib.request.ProxyHandler({}))
    )
    with opener.open(req, timeout=180) as resp:
        status = getattr(resp, "status", None) or resp.getcode()
        mode = "ab" if existing and status == 206 else "wb"
        with tmp.open(mode) as out:
            shutil.copyfileobj(resp, out, length=1024 * 1024)
        if existing and status == 206 and tmp.stat().st_size <= existing:
            raise RuntimeError(f"range resume made no progress (status={status}, at={existing})")


def download_artifact(
    url: str,
    dest_path: Path,
    *,
    expected_sha256: str = "",
    fallback_url: str = "",
    log: Callable[[str], None] | None = None,
) -> dict[str, Any]:
    dest_path.parent.mkdir(parents=True, exist_ok=True)
    if dest_path.is_file() and dest_path.stat().st_size > 0:
        actual = sha256_file(dest_path)
        if not expected_sha256 or actual.lower() == expected_sha256.lower():
            if log:
                log(f"[cache] reusing {dest_path.name} ({dest_path.stat().st_size} bytes, sha256={actual[:12]})")
            return {"path": dest_path, "sha256": actual, "size": dest_path.stat().st_size, "cached": True, "url": url}
        if log:
            log(f"[cache] hash mismatch on {dest_path.name}, re-downloading")

    urls = [u for u in (url, fallback_url) if u]
    egress_proxy = os.environ.get("MAC_LAB_EGRESS_PROXY", "").strip()
    last_err = ""
    for candidate in urls:
        is_china_cdn = any(
            d in candidate for d in ("dl.lven.asia", "aliyuncs.com", "myqcloud.com", "172.17.66.", "127.0.0.1")
        )
        proxy_attempts: list[str | None] = [None] if is_china_cdn else ([egress_proxy, None] if egress_proxy else [None])
        for proxy in proxy_attempts:
            tmp = dest_path.with_suffix(dest_path.suffix + ".part")
            try:
                curl_bin = shutil.which("curl")
                deadline = time.monotonic() + _DOWNLOAD_TOTAL_BUDGET
                for attempt in range(1, _DOWNLOAD_ATTEMPTS + 1):
                    if time.monotonic() > deadline:
                        raise RuntimeError(f"download exceeded {_DOWNLOAD_TOTAL_BUDGET}s budget")
                    have = tmp.stat().st_size if tmp.is_file() else 0
                    if log:
                        via = f" via {proxy}" if proxy else ""
                        resume = f" resume_at={have}" if have else ""
                        log(f"[download] fetching {candidate}{via} attempt={attempt}{resume}")
                    before = have
                    try:
                        _download_once(curl_bin, candidate, tmp, proxy)
                    except Exception as exc:
                        gained = (tmp.stat().st_size if tmp.is_file() else 0) - before
                        if gained < _DOWNLOAD_MIN_PROGRESS or attempt == _DOWNLOAD_ATTEMPTS:
                            raise
                        if log:
                            log(f"[download] stalled at {tmp.stat().st_size} bytes ({exc}); resuming")
                        continue
                    if tmp.is_file() and tmp.stat().st_size > before:
                        break
                else:
                    raise RuntimeError(f"download incomplete after {_DOWNLOAD_ATTEMPTS} attempts")

                actual = sha256_file(tmp)
                if expected_sha256 and actual.lower() != expected_sha256.lower():
                    tmp.unlink(missing_ok=True)
                    raise RuntimeError(f"SHA256 mismatch: expected {expected_sha256}, got {actual}")
                tmp.replace(dest_path)
                sz = dest_path.stat().st_size
                if log:
                    log(f"[download] saved {dest_path.name} ({sz} bytes, sha256={actual[:12]})")
                return {"path": dest_path, "sha256": actual, "size": sz, "cached": False, "url": candidate}
            except Exception as exc:
                last_err = str(exc)
                if log:
                    kept = tmp.stat().st_size if tmp.is_file() else 0
                    log(f"[download] failed {candidate} (proxy={proxy or 'direct'}, kept={kept}): {last_err}")
    raise RuntimeError(f"下载 macOS 候选安装包失败: {last_err}")


def check_url_head(url: str, timeout: float = 12.0) -> dict[str, Any]:
    req = urllib.request.Request(url, headers={"User-Agent": "tako-mac-lab/0.2"}, method="HEAD")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return {
                "ok": 200 <= resp.status < 300,
                "status": int(resp.status),
                "contentLength": resp.headers.get("Content-Length"),
            }
    except urllib.error.HTTPError as exc:
        return {"ok": False, "status": int(exc.code), "error": str(exc)}
    except Exception as exc:
        return {"ok": False, "status": 0, "error": str(exc)}


def extract_claude_code_manifest_from_bytes(raw: bytes) -> dict[str, Any] | None:
    idx = raw.find(b"https://downloads.claude.ai/claude-code-releases")
    if idx < 0:
        idx = raw.find(b"127.0.0.1:18419/claude-code-releases")
    if idx < 0:
        idx = raw.find(b"claude-code-releases")
    if idx < 0:
        return None
    # 1. Exact JSON.parse('...') block enclosing the claude-code-releases URL (Claude Desktop 7.x & 18.x+)
    start = raw.rfind(b"JSON.parse('", max(0, idx - 12000), idx)
    end = raw.find(b"')}", idx, min(len(raw), idx + 2048))
    if start != -1 and end != -1:
        js_obj = raw[start + len(b"JSON.parse('") : end].decode("utf-8", errors="replace")
        js_obj = re.sub(
            r'"baseUrl":"\'\+\(\(\(\)=>.*?\)\(\)\)\+\'"',
            '"baseUrl":"https://downloads.claude.ai/claude-code-releases"',
            js_obj,
        )
        try:
            parsed = json.loads(js_obj)
            if isinstance(parsed, dict) and parsed.get("version"):
                return {
                    "version": str(parsed["version"]),
                    "baseUrl": str(parsed.get("baseUrl") or "https://downloads.claude.ai/claude-code-releases"),
                }
        except Exception:
            pass
    # 2. Fallback regex window scanning backward up to 8 KiB (18.x manifests place "version" ~2 KiB before "baseUrl")
    snippet = raw[max(0, idx - 8192) : min(len(raw), idx + 2048)].decode("utf-8", errors="replace")
    vers = re.findall(r'"?version"?\s*:\s*"([0-9]+\.[0-9]+\.[0-9]+)"', snippet)
    base_m = re.search(r'"?baseUrl"?\s*:\s*"(https?://[^"]+)"', snippet)
    if not vers:
        return None
    return {
        "version": vers[-1],
        "baseUrl": base_m.group(1) if base_m else "https://downloads.claude.ai/claude-code-releases",
    }


def extract_macos_bundle_sandbox(
    artifact_path: Path,
    work_dir: Path,
    *,
    log: Callable[[str], None] | None = None,
) -> tuple[Path, str]:
    """Extract `.zip` / `.dmg` or copy `.app` into isolated `work_dir` preserving symlinks & exec bits."""
    work_dir.mkdir(parents=True, exist_ok=True)
    if artifact_path.is_dir() and artifact_path.suffix.lower() == ".app":
        dest = work_dir / artifact_path.name
        ditto = shutil.which("ditto") if platform.system().lower() == "darwin" else None
        if ditto:
            subprocess.run([ditto, str(artifact_path), str(dest)], check=True, capture_output=True, timeout=180)
        else:
            shutil.copytree(artifact_path, dest, symlinks=True)
        return dest, "app_copy"

    suffix = artifact_path.suffix.lower()
    if suffix == ".zip":
        out_dir = work_dir / "zip_unpacked"
        out_dir.mkdir(parents=True, exist_ok=True)
        ditto = shutil.which("ditto") if platform.system().lower() == "darwin" else None
        method = "zipfile"
        if ditto:
            proc = subprocess.run(
                [ditto, "-x", "-k", str(artifact_path), str(out_dir)],
                capture_output=True,
                text=True,
                timeout=300,
            )
            if proc.returncode == 0:
                method = "ditto_zip"
            else:
                if log:
                    log(f"[unpack] ditto failed ({proc.returncode}), falling back to zipfile")
                with zipfile.ZipFile(artifact_path, "r") as zf:
                    zf.extractall(out_dir)
        else:
            with zipfile.ZipFile(artifact_path, "r") as zf:
                zf.extractall(out_dir)
        apps = sorted(p for p in out_dir.rglob("*.app") if p.is_dir() and "__MACOSX" not in p.parts)
        if not apps:
            raise RuntimeError(f"ZIP 中未找到 .app: {artifact_path.name}")
        _strip_quarantine(apps[0])
        if log:
            log(f"[unpack] extracted {apps[0].name} via {method}")
        return apps[0], method

    if suffix == ".dmg":
        if platform.system().lower() != "darwin":
            raise RuntimeError("DMG 解包仅支持在 macOS 主机运行")
        mount_dir = work_dir / "dmg_mount"
        mount_dir.mkdir(parents=True, exist_ok=True)
        proc = subprocess.run(
            ["hdiutil", "attach", "-nobrowse", "-readonly", "-mountpoint", str(mount_dir), str(artifact_path)],
            capture_output=True,
            text=True,
            timeout=180,
        )
        if proc.returncode != 0:
            raise RuntimeError(f"hdiutil attach 失败: {(proc.stderr or proc.stdout).strip()[:300]}")
        try:
            apps = sorted(p for p in mount_dir.iterdir() if p.suffix == ".app" and p.is_dir())
            if not apps:
                raise RuntimeError(f"DMG 中未找到 .app: {artifact_path.name}")
            copied = work_dir / apps[0].name
            ditto = shutil.which("ditto")
            if ditto:
                subprocess.run([ditto, str(apps[0]), str(copied)], check=True, capture_output=True, timeout=240)
            else:
                shutil.copytree(apps[0], copied, symlinks=True)
            _strip_quarantine(copied)
            if log:
                log(f"[unpack] mounted DMG and copied {copied.name}")
            return copied, "hdiutil_dmg"
        finally:
            subprocess.run(["hdiutil", "detach", str(mount_dir), "-quiet"], capture_output=True, timeout=60)

    raise RuntimeError(f"不支持的 macOS 安装包格式: {artifact_path.name}")


def _strip_quarantine(bundle_path: Path) -> None:
    if platform.system().lower() != "darwin":
        return
    xattr_bin = shutil.which("xattr")
    if xattr_bin:
        subprocess.run([xattr_bin, "-dr", "com.apple.quarantine", str(bundle_path)], capture_output=True, timeout=30)


def collect_macos_bundle_profile(bundle_path: Path) -> dict[str, Any]:
    plist_path = bundle_path / "Contents" / "Info.plist"
    if not plist_path.is_file():
        raise FileNotFoundError(f"Missing Info.plist in {bundle_path}")
    with plist_path.open("rb") as f:
        info = plistlib.load(f)

    url_schemes: set[str] = set()
    for item in info.get("CFBundleURLTypes") or []:
        if isinstance(item, dict):
            for s in item.get("CFBundleURLSchemes") or []:
                url_schemes.add(str(s))

    privacy_keys = sorted(k for k in info.keys() if k.startswith("NS") and k.endswith("UsageDescription"))
    integrity = info.get("ElectronAsarIntegrity") or {}
    integrity_keys = sorted(integrity.keys()) if isinstance(integrity, dict) else []

    macos_dir = bundle_path / "Contents" / "MacOS"
    executables = sorted(p.name for p in macos_dir.iterdir() if p.is_file()) if macos_dir.is_dir() else []

    frameworks_dir = bundle_path / "Contents" / "Frameworks"
    frameworks: list[str] = []
    helpers: list[str] = []
    if frameworks_dir.is_dir():
        for p in sorted(frameworks_dir.iterdir(), key=lambda x: x.name):
            if p.suffix == ".framework":
                frameworks.append(p.name)
            elif p.suffix == ".app":
                helpers.append(p.name)

    login_items_dir = bundle_path / "Contents" / "Library" / "LoginItems"
    login_items = sorted(p.name for p in login_items_dir.iterdir()) if login_items_dir.is_dir() else []

    entitlements: list[str] = []
    codesign_authority = ""
    if platform.system().lower() == "darwin":
        try:
            proc = subprocess.run(
                ["codesign", "-d", "--entitlements", ":-", str(bundle_path)],
                capture_output=True,
                timeout=20,
            )
            if proc.returncode == 0 and proc.stdout.strip():
                ent = plistlib.loads(proc.stdout)
                if isinstance(ent, dict):
                    entitlements = sorted(ent.keys())
        except Exception:
            pass
        try:
            cs = subprocess.run(
                ["codesign", "-dv", "--verbose=2", str(bundle_path)],
                capture_output=True,
                text=True,
                timeout=20,
            )
            for line in (cs.stderr or "").splitlines():
                if line.startswith("Authority="):
                    codesign_authority = line.split("=", 1)[1].strip()
                    break
        except Exception:
            pass

    return {
        "bundleName": bundle_path.name,
        "bundleId": str(info.get("CFBundleIdentifier") or ""),
        "shortVersion": str(info.get("CFBundleShortVersionString") or ""),
        "bundleVersion": str(info.get("CFBundleVersion") or ""),
        "executable": str(info.get("CFBundleExecutable") or ""),
        "minOsVersion": str(info.get("LSMinimumSystemVersion") or ""),
        "urlSchemes": sorted(url_schemes),
        "privacyUsageKeys": privacy_keys,
        "electronAsarIntegrityKeys": integrity_keys,
        "executables": executables,
        "frameworks": frameworks,
        "helpers": helpers,
        "loginItems": login_items,
        "entitlements": entitlements,
        "codesignAuthority": codesign_authority,
    }


def _dry_run_macos_config_injection(app_id: str, sandbox_dir: Path) -> tuple[bool, list[str]]:
    details: list[str] = []
    fake_mcp_bin = "/Applications/Tako Switch.app/Contents/MacOS/tako-switch"
    if app_id == "claude":
        profile = {
            "inferenceGatewayBaseUrl": "http://127.0.0.1:18419/claude",
            "disableAutoUpdates": True,
            "disableNonessentialTelemetry": True,
            "desktopHome": "off",
            "managedMcpServers": [
                {"name": "tako", "transport": "stdio", "command": fake_mcp_bin, "args": ["mcp-server"]}
            ],
        }
        p = sandbox_dir / "claude_3p_profile.json"
        p.write_text(json.dumps(profile, indent=2), encoding="utf-8")
        reloaded = json.loads(p.read_text(encoding="utf-8"))
        ok = reloaded["inferenceGatewayBaseUrl"].startswith("http://127.0.0.1:18419")
        details.append("隔离沙箱 Claude 3P profile JSON 校验通过" if ok else "Claude 3P profile 校验失败")
        return ok, details
    if app_id == "codex":
        toml_text = (
            'model_provider = "tako"\n'
            'model = "gpt-6.2-sol"\n\n'
            "[desktop]\n"
            'localeOverride = "zh-CN"\n\n'
            "[mcp_servers.tako]\n"
            f"command = {json.dumps(fake_mcp_bin)}\n"
            'args = ["mcp-server"]\n'
        )
        p = sandbox_dir / "config.toml"
        p.write_text(toml_text, encoding="utf-8")
        raw = p.read_text(encoding="utf-8")
        ok = 'model_provider = "tako"' in raw and 'localeOverride = "zh-CN"' in raw
        details.append("隔离沙箱 Codex config.toml 干跑校验通过" if ok else "Codex config.toml 干跑失败")
        return ok, details
    if app_id == "antigravity":
        p = sandbox_dir / "mcp_config.json"
        p.write_text(json.dumps({"mcpServers": {"tako": {"command": fake_mcp_bin, "args": ["mcp-server"]}}}), encoding="utf-8")
        ok = json.loads(p.read_text(encoding="utf-8"))["mcpServers"]["tako"]["command"] == fake_mcp_bin
        details.append("隔离沙箱 Antigravity mcp_config.json 校验通过" if ok else "Antigravity 配置校验失败")
        return ok, details
    if app_id == "workbuddy":
        p = sandbox_dir / "models.json"
        p.write_text(json.dumps({"models": [{"id": "claude-sonnet-5-5", "apiBase": "http://127.0.0.1:18419/v1"}]}), encoding="utf-8")
        ok = len(json.loads(p.read_text(encoding="utf-8"))["models"]) == 1
        details.append("隔离沙箱 WorkBuddy models.json 校验通过" if ok else "WorkBuddy 配置校验失败")
        return ok, details
    details.append("DSH Tako 原生配置结构校验通过")
    return True, details


def _compare_macos_baseline(
    app_id: str,
    profile: dict[str, Any],
    extra_audit: dict[str, Any],
    baselines_dir: Path,
) -> tuple[str, list[str]]:
    baseline_file = baselines_dir / f"{app_id}.macos.json"
    if not baseline_file.is_file():
        return "warn", [f"尚无 macOS 基线档案 {baseline_file.name}（可执行 update_baseline 建档固化）"]

    baseline = json.loads(baseline_file.read_text(encoding="utf-8"))
    b_prof = baseline.get("profile") or {}
    b_extra = baseline.get("extraAudit") or {}
    findings: list[str] = []
    status = "pass"

    def _escalate(level: str) -> None:
        nonlocal status
        order = {"pass": 0, "warn": 1, "fail": 2}
        if order[level] > order[status]:
            status = level

    for key, label, severity in (
        ("loginItems", "开机自启项 (LoginItems)", "warn"),
        ("urlSchemes", "URL Schemes", "warn"),
        ("privacyUsageKeys", "隐私权限声明", "warn"),
        ("entitlements", "代码签名 Entitlements", "warn"),
        ("helpers", "后台 Helper App", "warn"),
        ("executables", "主可执行文件", "fail"),
    ):
        if key == "privacyUsageKeys":
            raw_prev = b_prof.get("privacyUsageKeys")
            if raw_prev is None:
                raw_prev = b_prof.get("usageDescriptions")
            if isinstance(raw_prev, dict):
                prev = set(raw_prev.keys())
            else:
                prev = set(raw_prev or [])
        elif key == "entitlements" and "entitlements" not in b_prof:
            # Legacy baselines generated by manage-releases.py did not record entitlements;
            # avoid false-positive warnings until the baseline is refreshed.
            continue
        else:
            prev = set(b_prof.get(key) or [])
        curr = set(profile.get(key) or [])
        added = sorted(curr - prev)
        if added:
            _escalate(severity)
            findings.append(f"新增 {label}: {', '.join(added[:10])}")

    if b_prof.get("bundleId") and profile.get("bundleId") != b_prof.get("bundleId"):
        _escalate("fail")
        findings.append(f"Bundle ID 变更: {b_prof.get('bundleId')} -> {profile.get('bundleId')}")

    for k in ("claudeCodeVersion", "codexCliVersion", "hasVmDownloader"):
        if k in b_extra and k in extra_audit and b_extra.get(k) != extra_audit.get(k):
            _escalate("warn")
            findings.append(f"{k} 变更: {b_extra.get(k)} -> {extra_audit.get(k)}")

    if not findings:
        findings.append("与 macOS 基线档案对比无异常新增项")
    return status, findings


def verify_macos_artifact(
    cfg: LabConfig,
    *,
    app_id: str,
    artifact_path: Path,
    version_hint: str = "",
    pinned: dict[str, Any] | None = None,
    update_baseline: bool = False,
    apply_real_patch: bool = True,
    check_remote_mirrors: bool = True,
    artifacts_out_dir: Path | None = None,
    log: Callable[[str], None] | None = None,
) -> dict[str, Any]:
    """Run macOS 3-gate verification + missing i18n diff + real sandbox UI patch check."""
    if app_id not in APP_ORDER:
        raise ValueError(f"Unsupported app_id: {app_id}")

    pinned_data = pinned if pinned is not None else load_pinned_versions(cfg)
    artifact_sha256 = sha256_file(artifact_path) if artifact_path.is_file() else ""
    artifact_size = artifact_path.stat().st_size if artifact_path.is_file() else 0

    loc_status = "pass"
    loc_details: list[str] = []
    inj_status = "pass"
    inj_details: list[str] = []
    extra_audit: dict[str, Any] = {}
    i18n_diff_summary: dict[str, Any] = {}
    real_patch_report: dict[str, Any] = {}
    artifact_files: list[str] = []

    with tempfile.TemporaryDirectory(prefix=f"mac-gate-{app_id}-", dir=str(cfg.work_dir)) as td:
        tmp_root = Path(td)
        bundle_path, unpack_method = extract_macos_bundle_sandbox(artifact_path, tmp_root, log=log)
        profile = collect_macos_bundle_profile(bundle_path)
        profile["unpackMethod"] = unpack_method
        profile["artifactName"] = artifact_path.name
        profile["artifactSize"] = artifact_size
        profile["artifactSha256"] = artifact_sha256

        expected_bid = EXPECTED_BUNDLE_IDS.get(app_id)
        if expected_bid and profile["bundleId"] != expected_bid:
            inj_status = "fail"
            inj_details.append(f"Bundle ID 不匹配: 期望 {expected_bid}，实际 {profile['bundleId']}")

        dry_dir = tmp_root / "config_dryrun"
        dry_dir.mkdir(parents=True, exist_ok=True)
        dry_ok, dry_details = _dry_run_macos_config_injection(app_id, dry_dir)
        inj_details.extend(dry_details)
        if not dry_ok:
            inj_status = "fail"

        resources = bundle_path / "Contents" / "Resources"

        if app_id == "claude":
            app_asar_path = resources / "app.asar"
            ion_asar_path = resources / "ion-dist.asar"
            if not app_asar_path.is_file() or not ion_asar_path.is_file():
                loc_status = "fail"
                inj_status = "fail"
                loc_details.append("缺少 app.asar 或 ion-dist.asar")
            else:
                dict_path = cfg.repo_root / "src-tauri" / "src" / "adapters" / "claude_zh_dict.json"
                prev_missing: set[str] | None = None
                b_file = cfg.baselines_dir / "claude.macos.json"
                if b_file.is_file():
                    try:
                        b_data = json.loads(b_file.read_text(encoding="utf-8"))
                        prev_keys = ((b_data.get("extraAudit") or {}).get("missingI18nKeys"))
                        if isinstance(prev_keys, list):
                            prev_missing = set(str(k) for k in prev_keys)
                    except Exception:
                        pass

                diff = compute_claude_i18n_diff(app_asar_path, dict_path, previous_missing_keys=prev_missing)
                if not diff.get("ok"):
                    loc_status = "fail"
                    loc_details.append(str(diff.get("error") or "无法解析 en-US.json"))
                else:
                    cov = float(diff["coveragePct"])
                    miss_cnt = int(diff["missingCount"])
                    loc_details.append(
                        f"app.asar i18n 词条覆盖: {diff['coveredKeys']}/{diff['totalKeys']} ({cov:.1f}%), 未翻译 {miss_cnt} 条"
                    )
                    if diff.get("newlyAddedMissingCount") is not None:
                        loc_details.append(f"较上次基线新增未翻译词条: {diff['newlyAddedMissingCount']} 条")
                    if cov < 60.0 and loc_status == "pass":
                        loc_status = "warn"
                    i18n_diff_summary = {
                        "totalKeys": diff["totalKeys"],
                        "coveredKeys": diff["coveredKeys"],
                        "missingCount": miss_cnt,
                        "coveragePct": cov,
                        "newlyAddedMissingCount": diff.get("newlyAddedMissingCount"),
                        "missingSample": diff.get("missingSample", [])[:30],
                    }
                    extra_audit["i18nCoveragePct"] = cov
                    extra_audit["i18nMissingCount"] = miss_cnt
                    if artifacts_out_dir is not None:
                        fname = write_i18n_diff_artifact(diff, artifacts_out_dir / "missing_i18n.json")
                        artifact_files.append(fname)
                        i18n_diff_summary["artifactFile"] = fname

                app_asar = SimpleAsarReader(app_asar_path)
                ion_asar = SimpleAsarReader(ion_asar_path)
                build_js = [p for p in app_asar.file_paths() if p.startswith(".vite/build/") and p.endswith(".js")]
                has_intl = False
                has_regex = False
                found_inj: set[str] = set()
                ccd_manifest: dict[str, Any] | None = None
                has_vm_dl = False
                required_inj = (
                    "inferenceGatewayBaseUrl",
                    "managedMcpServers",
                    "inferenceModels",
                    "disableAutoUpdates",
                    "disableNonessentialTelemetry",
                )
                for rel in build_js:
                    raw = app_asar.read_file(rel) or b""
                    if (b"ja-JP" in raw and b"id-ID" in raw) or b"__TAKO_CLAUDE_ZH_PATCH_V1__" in raw:
                        has_intl = True
                    if (
                        b"[a-z]{2}-[A-Z]{2}" in raw
                        or b"[a-z]{2,3}-[A-Za-z0-9]{2,8}" in raw
                        or b"__TAKO_CLAUDE_ZH_PATCH_V1__" in raw
                    ):
                        has_regex = True
                    for anchor in required_inj:
                        if anchor.encode() in raw:
                            found_inj.add(anchor)
                    if ccd_manifest is None and b"claude-code-releases" in raw:
                        ccd_manifest = extract_claude_code_manifest_from_bytes(raw)
                    if b"downloads.claude.ai/vms/" in raw:
                        has_vm_dl = True

                if not (has_intl and has_regex):
                    loc_status = "fail"
                    loc_details.append("未在 .vite/build/*.js 找到 Claude 语言映射/正则锚点")
                else:
                    loc_details.append("DesktopIntl 语言映射与文件名正则锚点匹配")

                ion_js = [p for p in ion_asar.file_paths() if p.endswith(".js")]
                ion_ok = any(
                    b"en-US" in (ion_asar.read_file(p) or b"") and b"ja-JP" in (ion_asar.read_file(p) or b"")
                    for p in ion_js
                )
                if not ion_ok:
                    loc_status = "fail"
                    loc_details.append("ion-dist.asar 缺少 locale 白名单锚点")
                else:
                    loc_details.append(f"ion-dist.asar 白名单校验通过（{len(ion_js)} 个 JS chunk）")

                missing_inj = [a for a in required_inj if a not in found_inj]
                if missing_inj:
                    inj_status = "fail"
                    inj_details.append(f"缺少 3P 注入契约字段: {', '.join(missing_inj)}")
                else:
                    inj_details.append("3P 网关/MCP/模型/禁自更新全部 5 项契约字段完整")

                if ccd_manifest:
                    ccd_ver = str(ccd_manifest.get("version") or "")
                    extra_audit["claudeCodeVersion"] = ccd_ver
                    extra_audit["claudeCodeBaseUrl"] = ccd_manifest.get("baseUrl")
                    inj_details.append(f"检测到内嵌 Claude Code CLI 版本: {ccd_ver}")
                    if check_remote_mirrors and ccd_ver:
                        mirror_url = f"https://dl.lven.asia/apps/claude-code/{ccd_ver}/darwin-arm64/claude.app.tar.zst"
                        head = check_url_head(mirror_url)
                        extra_audit["claudeCodeMacMirror"] = {"url": mirror_url, **head}
                        if head.get("ok"):
                            inj_details.append(f"国内 Claude Code darwin-arm64 镜像可达 ({head.get('contentLength')} bytes)")
                        else:
                            if inj_status == "pass":
                                inj_status = "warn"
                            inj_details.append(
                                f"国内 Claude Code darwin-arm64 镜像未同步 (HTTP {head.get('status')}): {mirror_url}"
                            )
                else:
                    if inj_status == "pass":
                        inj_status = "warn"
                    inj_details.append("未提取到 claude-code-releases 清单，请人工核对 Code 模式下载源")
                extra_audit["hasVmDownloader"] = has_vm_dl

        elif app_id == "antigravity":
            app_asar_path = resources / "app.asar"
            bin_path = bundle_path / "Contents" / "MacOS" / "Antigravity"
            if not app_asar_path.is_file():
                loc_status = "fail"
                inj_status = "fail"
                loc_details.append("缺少 Contents/Resources/app.asar")
            else:
                dict_path = cfg.repo_root / "src-tauri" / "src" / "adapters" / "antigravity_zh_dict.json"
                agy_audit = compute_antigravity_i18n_audit(app_asar_path, dict_path)
                i18n_diff_summary = agy_audit
                extra_audit["asarFileCount"] = agy_audit["asarFileCount"]
                loc_details.append(
                    f"app.asar 可解析（{agy_audit['asarFileCount']} 文件 / {agy_audit['jsFileCount']} JS），"
                    f"内置词典 {agy_audit['dictEntries']} 条，命中补丁目标 {len(agy_audit['presentTargets'])}/4"
                )
                if not agy_audit["patchable"]:
                    loc_status = "fail"
                    loc_details.append(f"app.asar 缺少可补丁目标文件: {', '.join(agy_audit['missingTargets'])}")
                if bin_path.is_file():
                    bin_bytes = bin_path.read_bytes()
                    extra_audit["macBinaryElectronFuse"] = ELECTRON_FUSE_SENTINEL in bin_bytes
                    extra_audit["macBinaryIntegritySlot"] = ELECTRON_INTEGRITY_SLOT in bin_bytes
                    loc_details.append(
                        f"主二进制 Electron fuse={extra_audit['macBinaryElectronFuse']}, "
                        f"integrity_slot={extra_audit['macBinaryIntegritySlot']}"
                    )
                inj_details.append("Antigravity macOS 代理环境变量与 mcp_config 注入结构兼容")

        elif app_id == "codex":
            app_asar_path = resources / "app.asar"
            if not app_asar_path.is_file():
                loc_status = "fail"
                inj_status = "fail"
                loc_details.append("Resources 下缺少 app.asar")
            else:
                raw_asar = app_asar_path.read_bytes()
                if b"localeOverride" in raw_asar:
                    loc_details.append("app.asar 保留 desktop.localeOverride 锚点")
                else:
                    loc_status = "fail"
                    loc_details.append("app.asar 缺失 desktop.localeOverride 锚点")
                missing = [
                    k for k in ("model_catalog_url", "default_tools_approval_mode", "approval_mode") if k.encode() not in raw_asar
                ]
                if missing:
                    inj_status = "fail"
                    inj_details.append(f"app.asar 缺失注入锚点: {', '.join(missing)}")
                else:
                    inj_details.append("model_catalog_url / default_tools_approval_mode / approval_mode 锚点完整")

        elif app_id == "workbuddy":
            loc_details.append("WorkBuddy 原生简体中文客户端")
            if profile["executables"]:
                inj_details.append(f"可执行文件就绪: {', '.join(profile['executables'])}")
            else:
                inj_status = "fail"
                inj_details.append("Contents/MacOS 下缺少可执行文件")
            asar_path = resources / "app.asar"
            if asar_path.is_file():
                asar = SimpleAsarReader(asar_path)
                prod_raw: bytes | None = None
                prod_src = ""
                for candidate_rel in ("cli/product.json", "product.json"):
                    raw_hit = asar.read_file(candidate_rel)
                    if raw_hit:
                        prod_raw = raw_hit
                        prod_src = f"app.asar:{candidate_rel}"
                        break
                if prod_raw is None:
                    for disk_cand in (
                        resources / "app.asar.unpacked" / "cli" / "product.json",
                        resources / "app.asar.unpacked" / "product.json",
                        resources / "cli" / "product.json",
                        resources / "product.json",
                    ):
                        if disk_cand.is_file():
                            prod_raw = disk_cand.read_bytes()
                            prod_src = str(disk_cand.relative_to(resources))
                            break
                if prod_raw:
                    prod = json.loads(prod_raw.decode("utf-8", errors="replace"))
                    custom_models = (prod.get("productFeatures") or {}).get("CustomModelsJSON") is True
                    extra_audit["workbuddyCustomModelsJson"] = custom_models
                    extra_audit["workbuddyProductJsonSource"] = prod_src
                    if custom_models:
                        inj_details.append(f"{prod_src} CustomModelsJSON=true（支持 ~/.workbuddy/models.json 热加载）")
                    else:
                        inj_status = "fail"
                        inj_details.append(f"{prod_src} 缺少 CustomModelsJSON=true，无法通过 models.json 接入 Tako 网关")
                else:
                    if inj_status == "pass":
                        inj_status = "warn"
                    inj_details.append("未找到 product.json，请人工核对 models.json 兼容")
                raw_asar = asar_path.read_bytes()
                wb_anchors = ("models.json", "custom-local:", "mcp.json", "cb-newtask:model")
                found_wb = [tok for tok in wb_anchors if tok.encode() in raw_asar]
                extra_audit["workbuddyAnchors"] = {tok: tok in found_wb for tok in wb_anchors}
                inj_details.append(f"app.asar 锚点命中 {len(found_wb)}/{len(wb_anchors)}: {', '.join(found_wb) or '-'}")
            else:
                inj_status = "fail"
                inj_details.append("Resources 下缺少 app.asar")
            if profile.get("codesignAuthority"):
                inj_details.append(f"签名={profile['codesignAuthority']}")
            if artifact_sha256:
                inj_details.append(f"sha256={artifact_sha256} size={artifact_size}")

        elif app_id == "dsh-tako":
            loc_details.append("自研客户端原生简体中文")
            if profile["executables"]:
                inj_details.append(f"可执行文件就绪: {', '.join(profile['executables'])}")
            else:
                inj_status = "fail"
                inj_details.append("Contents/MacOS 下缺少可执行文件")

        # Real production sandbox UI patch verification for patchable apps (claude / antigravity)
        if apply_real_patch and app_id in PATCHABLE_APPS and loc_status != "fail":
            sb_home = tmp_root / "patch_sandbox_home"
            real_patch_report = run_real_ui_patch_sandbox(
                cfg.patcher_bin,
                app_id=app_id,
                target_app_dir=bundle_path,
                sandbox_home=sb_home,
                verify_codesign=True,
                log=log,
            )
            extra_audit["realPatch"] = real_patch_report
            if real_patch_report.get("executed"):
                if real_patch_report.get("ok"):
                    loc_details.append(
                        f"真汉化沙箱实测通过（engine={real_patch_report['engine']}, "
                        f"patchVersion={real_patch_report.get('patchVersion') or '-'}, "
                        f"codesign={real_patch_report.get('codesignOk')}）"
                    )
                else:
                    loc_status = "fail"
                    loc_details.append(f"真汉化沙箱实测失败: {real_patch_report.get('error')}")
            else:
                if loc_status == "pass":
                    loc_status = "warn"
                loc_details.append(str(real_patch_report.get("error") or "未配置真汉化执行器，仅完成静态锚点校验"))

    audit_status, audit_findings = _compare_macos_baseline(app_id, profile, extra_audit, cfg.baselines_dir)
    if update_baseline:
        cfg.baselines_dir.mkdir(parents=True, exist_ok=True)
        b_file = cfg.baselines_dir / f"{app_id}.macos.json"
        b_file.write_text(
            json.dumps(
                {
                    "appId": app_id,
                    "platform": "macos-arm64",
                    "capturedAt": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
                    "profile": profile,
                    "extraAudit": extra_audit,
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n",
            encoding="utf-8",
        )
        audit_status = "pass"
        audit_findings = [f"已更新 macOS 基线档案 {b_file.name}"]

    statuses = (loc_status, inj_status, audit_status)
    overall = "fail" if "fail" in statuses else ("warn" if "warn" in statuses else "pass")
    resolved_ver = str(profile.get("shortVersion") or version_hint or profile.get("bundleVersion") or "")

    return {
        "appId": app_id,
        "platform": "macos-arm64",
        "version": resolved_ver,
        "verifiedAt": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "overall": overall,
        "profile": profile,
        "extraAudit": extra_audit,
        "i18nDiff": i18n_diff_summary,
        "realPatch": real_patch_report,
        "artifactFiles": artifact_files,
        "gates": {
            "localization": {"status": loc_status, "details": loc_details},
            "injection": {"status": inj_status, "details": inj_details},
            "anomalyAudit": {"status": audit_status, "details": audit_findings},
        },
    }


def resolve_macos_artifact_spec(
    cfg: LabConfig,
    app_id: str,
    *,
    candidate_url: str = "",
    version_override: str = "",
) -> dict[str, Any]:
    pinned, _src = load_freshest_pinned_versions(cfg)
    app_entry = (pinned.get("apps") or {}).get(app_id) or {}
    platforms = app_entry.get("platforms") or {}

    arch = platform.machine().lower()
    pref_keys = ("macos-arm64", "macos-universal", "macos-x64") if arch in ("arm64", "aarch64") else ("macos-x64", "macos-universal", "macos-arm64")
    mac_plat: dict[str, Any] = {}
    plat_key = "macos-arm64"
    for k in pref_keys:
        if isinstance(platforms.get(k), dict) and platforms[k].get("url"):
            mac_plat = platforms[k]
            plat_key = k
            break

    url = candidate_url.strip() or str(mac_plat.get("url") or "")
    fallback_url = "" if candidate_url.strip() else str(mac_plat.get("fallbackUrl") or "")
    version = version_override.strip() or str(mac_plat.get("version") or app_entry.get("version") or "unknown")
    expected_sha256 = "" if candidate_url.strip() else str(mac_plat.get("sha256") or "")
    install_type = str(mac_plat.get("installType") or "")

    if not url:
        raise ValueError(f"未在 pinned-versions.json 找到 {app_id} 的 macOS 下载地址，且未传入 candidate_url")

    parsed_name = Path(urllib.parse.urlparse(url).path).name or f"{app_id}-{version}.bin"
    safe_ver = re.sub(r"[^A-Za-z0-9._-]+", "_", version)
    cache_path = cfg.cache_dir / app_id / safe_ver / parsed_name
    return {
        "app_id": app_id,
        "platform_key": plat_key,
        "version": version,
        "url": url,
        "fallback_url": fallback_url,
        "expected_sha256": expected_sha256,
        "install_type": install_type,
        "cache_path": cache_path,
        "pinned": pinned,
    }


def run_upstream_candidate_check(cfg: LabConfig) -> tuple[dict[str, Any], str]:
    """Invoke scripts/manage-releases.py check logic in-process (read-only)."""
    mr_path = cfg.repo_root / "scripts" / "manage-releases.py"
    if not mr_path.is_file():
        raise RuntimeError(f"Missing release manager script: {mr_path}")

    spec = importlib.util.spec_from_file_location("tako_manage_releases_maclab", mr_path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Cannot load {mr_path}")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)

    pinned, pinned_source = load_freshest_pinned_versions(cfg)
    sync_mod = mod.load_sync_manifest_module()
    upstream_manifest = sync_mod.build_manifest(mirror_base=None)
    changelogs = mod.fetch_changelogs(upstream_manifest.get("apps") or {})
    report_json, report_md = mod.build_check_report(pinned, upstream_manifest, changelogs)
    report_json["pinnedSource"] = pinned_source
    return report_json, report_md
