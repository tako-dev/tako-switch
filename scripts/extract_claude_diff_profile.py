#!/usr/bin/env python3
"""Cross-version Claude Desktop structural profile extractor (stdlib only).

Extracts a compact JSON profile from a Claude Desktop artifact (macOS zip or
Windows exe) WITHOUT writing raw minified code into output. Captures:
  - asar file listings (path:size:sha256-of-small-files)
  - managedConfigSchemas.js size/sha256 (config defaults surface)
  - resources/i18n/en-US.json key count + hash
  - embedded claude-code CLI version
  - filtered unique string literals containing auth/region/login/mcp/config
    keyword stems (max length capped, redaction-safe)
  - packaging facts: plist digest on mac, exe/nupkg structure on win
"""
import hashlib
import io
import json
import plistlib
import re
import struct
import zipfile
from pathlib import Path

KEY_STEMS = [
    "region", "Region", "REGION",
    "country", "Country",
    "geo", "Geo", "GEO",
    "locale", "Locale",
    "auth", "Auth", "oauth", "OAuth",
    "login", "Login", "signin", "signIn",
    "mcp", "Mcp", "MCP",
    "config", "Config",
    "managedConfig", "managed-config",
    "inferenceCredential", "claude_desktop_config",
    "supported", "unsupported",
]

LIT_RE = re.compile(rb'"((?:[^"\\]|\\.){2,160})"|\'((?:[^\'\\]|\\.){2,160})\'')
LITERAL_CAP = 2000


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(p: Path) -> str:
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


class SimpleAsarReader:
    def __init__(self, path: Path):
        self.path = path
        with open(path, "rb") as f:
            head = f.read(16)
            if len(head) < 16:
                raise ValueError("asar header too short")
            hdr_pickle_size = struct.unpack("<I", head[4:8])[0]
            json_len = struct.unpack("<I", head[12:16])[0]
            f.seek(16)
            self.header = json.loads(f.read(json_len).decode("utf-8"))
            # proven layout (matches services/*-lab i18n_audit.SimpleAsarReader):
            # data region starts at 8 + hdr_pickle_size (JSON + NUL padding to 4-byte boundary)
            self.data_base = 8 + hdr_pickle_size
        self.files: dict[str, tuple[int, int]] = {}
        self._walk(self.header.get("files") or {}, "")
        self._verify_alignment()

    def _verify_alignment(self) -> None:
        """Fail loudly if data_base misalignment corrupts known structured files."""
        if "package.json" in self.files:
            head = self.read_file("package.json")[:64].lstrip()
            if not head.startswith(b"{"):
                raise ValueError(f"asar alignment check failed: package.json head={head[:40]!r}")

    def _walk(self, node: dict, prefix: str):
        for name, ent in sorted(node.items()):
            rel = f"{prefix}/{name}" if prefix else name
            if isinstance(ent, dict) and "files" in ent:
                self._walk(ent["files"], rel)
            elif isinstance(ent, dict) and "offset" in ent:
                self.files[rel] = (int(ent["offset"]), int(ent.get("size") or 0))

    def read_file(self, rel: str) -> bytes:
        off, size = self.files[rel]
        with open(self.path, "rb") as f:
            f.seek(self.data_base + off)
            return f.read(size)


def iter_literals(raw: bytes):
    for m in LIT_RE.finditer(raw):
        lit = m.group(1) or m.group(2) or b""
        try:
            txt = lit.decode("utf-8")
        except UnicodeDecodeError:
            continue
        yield txt


def scan_literals(raw: bytes, stems: list[str]) -> dict:
    hits: dict[str, set] = {}
    seen: set = set()
    for txt in iter_literals(raw):
        if txt in seen:
            continue
        seen.add(txt)
        for stem in stems:
            if stem in txt:
                bucket = hits.setdefault(stem, set())
                if len(bucket) < LITERAL_CAP:
                    bucket.add(txt[:240])
    return {k: sorted(v) for k, v in sorted(hits.items())}


def extract_cli_version(raw: bytes) -> str:
    idx = raw.find(b"claude-code-releases")
    if idx < 0:
        return ""
    snippet = raw[max(0, idx - 8192): idx + 2048].decode("utf-8", errors="replace")
    vers = re.findall(r'"?version"?\s*:\s*"([0-9]+\.[0-9]+\.[0-9]+)"', snippet)
    return vers[-1] if vers else ""


def extract_full_cli_manifest(raw: bytes):  # -> dict | None (py<3.10 compatible)
    """Parse the exact JSON.parse('...') embedded claude-code-releases manifest."""
    idx = raw.find(b"claude-code-releases")
    if idx < 0:
        return None
    start = raw.rfind(b"JSON.parse('", max(0, idx - 20000), idx)
    end = raw.find(b"')", idx, min(len(raw), idx + 4096))
    if start == -1 or end == -1:
        return None
    js_obj = raw[start + len(b"JSON.parse('"): end].decode("utf-8", errors="replace")

    def _restore_base_url(match):
        snippet = match.group(0)
        fallback = re.search(r'catch\{return"(https://[^"]+)"\}', snippet)
        url = fallback.group(1) if fallback else "https://downloads.claude.ai/claude-code-releases"
        return f'"baseUrl":"{url}"'

    js_obj = re.sub(
        r'"baseUrl":"\'\+\(\(\(\)=>.*?\)\(\)\)\+\'"',
        _restore_base_url,
        js_obj,
    )
    try:
        parsed = json.loads(js_obj, strict=False)
        if isinstance(parsed, dict) and parsed.get("version"):
            return parsed
    except Exception:
        return None
    return None


def find_bundle(extracted_root: Path) -> Path:
    for p in sorted(extracted_root.rglob("Claude.app")):
        if p.is_dir():
            return p
    raise FileNotFoundError(f"Claude.app not found under {extracted_root}")


def find_app_asar(root: Path) -> Path:
    cands = sorted(root.rglob("app.asar"))
    for c in cands:
        if "default_app" not in str(c):
            return c
    raise FileNotFoundError("app.asar not found (non-default_app)")


def _extract_embedded_zip_from_exe(exe_path: Path, out_dir: Path) -> bool:
    """Extract Squirrel/Velopack/NuGet payloads from a Windows .exe without executing it."""
    data = exe_path.read_bytes()
    extracted_any = False

    try:
        with zipfile.ZipFile(io.BytesIO(data), "r") as zf:
            names = zf.namelist()
            if names:
                zf.extractall(out_dir)
                extracted_any = True
    except Exception:
        pass

    if not extracted_any:
        pos = 0
        found_idx = 0
        while True:
            idx = data.find(b"PK\x03\x04", pos)
            if idx < 0:
                break
            pos = idx + 4
            eocd_search = idx + 4
            while True:
                eocd = data.find(b"PK\x05\x06", eocd_search)
                if eocd < 0 or eocd + 22 > len(data):
                    break
                eocd_search = eocd + 4
                comment_len = struct.unpack_from("<H", data, eocd + 20)[0]
                end = eocd + 22 + comment_len
                if end > len(data):
                    continue
                try:
                    with zipfile.ZipFile(io.BytesIO(data[idx:end]), "r") as zf:
                        names = zf.namelist()
                        if any(
                            n.lower().endswith((".nupkg", "app.asar", "ion-dist.asar", "claude.exe"))
                            for n in names
                        ):
                            sub = out_dir / f"embedded_{found_idx}"
                            sub.mkdir(parents=True, exist_ok=True)
                            zf.extractall(sub)
                            found_idx += 1
                            extracted_any = True
                            break
                except Exception:
                    continue
            if extracted_any:
                break

    for nupkg in list(out_dir.rglob("*.nupkg")):
        try:
            target = nupkg.parent / (nupkg.stem + "_nupkg")
            target.mkdir(parents=True, exist_ok=True)
            with zipfile.ZipFile(nupkg, "r") as zf:
                zf.extractall(target)
            extracted_any = True
        except Exception:
            pass
    return extracted_any


def unpack_artifact(artifact: Path, work: Path) -> tuple[Path, str]:
    """Return (root_dir_to_search_for_asar, unpack_method)."""
    out = work / "unpacked"
    out.mkdir(parents=True, exist_ok=True)
    suf = artifact.suffix.lower()
    if suf == ".zip":
        with zipfile.ZipFile(artifact) as zf:
            zf.extractall(out)
        return out, "zip"
    if not _extract_embedded_zip_from_exe(artifact, out):
        raise SystemExit(f"cannot unpack exe artifact {artifact}")
    return out, "exe-scan"


def profile_asar(asar_path: Path, stems: list[str], capture_files: tuple[str, ...] = ()) -> dict:
    reader = SimpleAsarReader(asar_path)
    listing = []
    for rel, (off, size) in sorted(reader.files.items()):
        entry = {"path": rel, "size": size}
        # capture full content of designated small config/schema/i18n files
        if rel in capture_files and size <= 600_000:
            import base64
            entry["content_b64"] = base64.b64encode(reader.read_file(rel)).decode("ascii")
        if not rel.endswith((".png", ".ico", ".icns", ".woff2", ".ttf", ".node")):
            entry["sha256"] = sha256_bytes(reader.read_file(rel))
        listing.append(entry)
    prof = {"fileCount": len(listing), "listing": listing}

    mc = [r for r in reader.files if r.endswith("managedConfigSchemas.js")]
    if mc:
        raw = reader.read_file(mc[0])
        prof["managedConfigSchemas"] = {"path": mc[0], "size": len(raw), "sha256": sha256_bytes(raw)}

    i18n_files = [r for r in reader.files if re.search(r"i18n/en-US\.json$", r)]
    if i18n_files:
        raw = reader.read_file(i18n_files[0])
        try:
            keys = len(json.loads(raw.decode("utf-8"), strict=False))
        except Exception:
            keys = -1
        prof["enUS"] = {"path": i18n_files[0], "size": len(raw), "sha256": sha256_bytes(raw), "keyCount": keys}
    else:
        prof["enUS"] = {"keyCount": -1, "note": "resources/i18n/en-US.json not found", "i18nCandidates": [r for r in reader.files if "en-US" in r][:20]}

    cli_ver = ""
    cli_manifest = None
    scan_targets = {}
    build_js = [r for r in reader.files if r.endswith(".js")]
    for rel in build_js:
        raw = reader.read_file(rel)
        if not cli_ver:
            v = extract_cli_version(raw)
            if v:
                cli_ver = v
        if cli_manifest is None and b"claude-code-releases" in raw:
            cli_manifest = extract_full_cli_manifest(raw)
        scan_targets[rel] = len(raw)
    prof["embeddedCliVersion"] = cli_ver
    if cli_manifest:
        prof["embeddedCliManifest"] = cli_manifest
    prof["jsChunkCount"] = len(build_js)
    prof["jsTotalBytes"] = sum(scan_targets.values())

    merged: dict[str, set] = {}
    for rel in build_js:
        raw = reader.read_file(rel)
        hits = scan_literals(raw, stems)
        for stem, lits in hits.items():
            merged.setdefault(stem, set()).update(lits)
    prof["literals"] = {k: sorted(v)[:LITERAL_CAP] for k, v in sorted(merged.items())}
    return prof


def mac_plist_profile(bundle: Path) -> dict:
    out = {}
    plist_path = bundle / "Contents" / "Info.plist"
    if plist_path.is_file():
        try:
            pl = plistlib.loads(plist_path.read_bytes())
            schemes = []
            for t in pl.get("CFBundleURLTypes") or []:
                schemes.extend(t.get("CFBundleURLSchemes") or [])
            out = {
                "bundleId": pl.get("CFBundleIdentifier"),
                "version": pl.get("CFBundleShortVersionString"),
                "build": pl.get("CFBundleVersion"),
                "urlSchemes": sorted(schemes),
                "minSystem": pl.get("LSMinimumSystemVersion"),
                "electronAsarIntegrity": "ElectronAsarIntegrity" in pl,
                "keys": sorted(pl.keys()),
            }
        except Exception as exc:
            out = {"error": str(exc)}
    li = bundle / "Contents" / "Library" / "LoginItems"
    out["loginItems"] = sorted(p.name for p in li.iterdir()) if li.is_dir() else []
    ent = bundle / "Contents" / "entitlements.plist"
    if ent.is_file():
        try:
            out["entitlements"] = sorted(plistlib.loads(ent.read_bytes()).keys())
        except Exception:
            out["entitlements"] = "unparseable"
    helpers = bundle / "Contents" / "Frameworks"
    if helpers.is_dir():
        out["frameworkHelpers"] = sorted(p.name for p in helpers.iterdir())
    return out


def win_structure_profile(root: Path) -> dict:
    out = {"exes": [], "topLevel": []}
    for p in sorted(root.iterdir()):
        out["topLevel"].append(p.name)
    for exe in sorted(root.rglob("*.exe"))[:20]:
        rel = str(exe.relative_to(root))
        if len(rel) < 200:
            out["exes"].append({"path": rel, "size": exe.stat().st_size})
    nupkgs = [str(p.relative_to(root)) for p in sorted(root.rglob("*.nupkg"))]
    out["nupkgs"] = nupkgs
    for base in sorted(root.rglob("net45"))[:1]:
        names = sorted(p.name for p in base.iterdir())
        out["net45Entries"] = names[:120]
    return out
