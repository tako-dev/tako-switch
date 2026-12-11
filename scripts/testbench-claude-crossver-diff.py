#!/usr/bin/env python3
"""Two-version Claude Desktop structural diff — TestBench $LAB_OUT adapter.

Runs entirely inside a TestBench sandbox against the pre-downloaded
$LAB_ARTIFACT (candidate) plus a pinned baseline downloaded inside the sandbox.
Outputs:
  - profile-candidate.json / profile-pinned.json (per-version profiles)
  - diff-summary.json (compact, redaction-safe cross-version verdicts)
Never writes raw minified code; only filtered string literals and hashes.
"""
import hashlib
import json
import os
import re
import sys
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from extract_claude_diff_profile import (  # noqa: E402
    find_app_asar,
    find_bundle,
    mac_plist_profile,
    profile_asar,
    sha256_file,
    unpack_artifact,
    win_structure_profile,
    KEY_STEMS,
)

PINNED_URLS = {
    "windows": "https://downloads.claude.ai/releases/win32/x64/19.9903.0/Claude-12b14dcbe79700be693fe7914cb6e58b278f80f9.exe",
    "macos": "https://downloads.claude.ai/releases/darwin/universal/19.9903.0/Claude-12b14dcbe79700be693fe7914cb6e58b278f80f9.zip",
}
PINNED_SHA256 = {
    "windows": "99669c09ac79d743834cd775d3790737f9489a29d365844e9d930c287e8f726f",
    "macos": "a490fc5cd37a2a84cb46bfa8a06290ab47b38ab3ff301417171560be910a370e",
}


CAPTURE_FILES = (
    ".vite/build/managedConfigSchemas.js",
    ".vite/build/build-stamp.json",
    "resources/i18n/en-US.json",
    "resources/i18n/de-DE.json",
    "package.json",
)


def log(msg: str) -> None:
    print(f"[claude-diff] {msg}", flush=True)


def download(url: str, dest: Path, expected_sha256: str) -> Path:
    if dest.is_file():
        actual = sha256_file(dest)
        if actual == expected_sha256:
            log(f"pinned artifact already cached: {dest.name} (0B network)")
            return dest
        dest.unlink()
    log(f"downloading pinned artifact {url} -> {dest.name}")
    req = urllib.request.Request(url, headers={"User-Agent": "tako-testbench-diff/1.0"})
    with urllib.request.urlopen(req, timeout=1800) as resp, open(dest, "wb") as fh:
        while True:
            chunk = resp.read(1 << 20)
            if not chunk:
                break
            fh.write(chunk)
    actual = sha256_file(dest)
    if actual != expected_sha256:
        raise SystemExit(f"pinned artifact sha256 mismatch: {actual} != {expected_sha256}")
    log(f"pinned artifact verified sha256={actual[:12]} size={dest.stat().st_size}")
    return dest


def build_profile(artifact: Path, work: Path) -> dict:
    root, method = unpack_artifact(artifact, work)
    prof = {
        "artifactSha256": sha256_file(artifact),
        "artifactSize": artifact.stat().st_size,
        "unpackMethod": method,
    }
    asar = find_app_asar(root)
    prof["asarPath"] = str(asar.relative_to(root))
    prof["asar"] = profile_asar(asar, KEY_STEMS, capture_files=CAPTURE_FILES)
    if artifact.suffix.lower() == ".zip":
        prof["platform"] = "macos"
        try:
            prof["plist"] = mac_plist_profile(find_bundle(root))
        except Exception as exc:
            prof["plistError"] = str(exc)
    else:
        prof["platform"] = "windows"
        prof["winStructure"] = win_structure_profile(root)
    return prof


def listing_map(prof: dict) -> dict:
    return {e["path"]: e for e in (prof.get("asar") or {}).get("listing") or []}


def diff_literals(pinned: dict, cand: dict) -> dict:
    out = {}
    pl = (pinned.get("asar") or {}).get("literals") or {}
    cl = (cand.get("asar") or {}).get("literals") or {}
    for stem in sorted(set(pl) | set(cl)):
        pset = set(pl.get(stem) or [])
        cset = set(cl.get(stem) or [])
        added = sorted(cset - pset)
        removed = sorted(pset - cset)
        # cap per-stem output; report counts fully
        out[stem] = {
            "pinnedCount": len(pset),
            "candidateCount": len(cset),
            "addedCount": len(added),
            "removedCount": len(removed),
            "added": added[:400],
            "removed": removed[:400],
        }
    return out


def normalize_chunk_listing(entries: dict) -> dict:
    """Strip vite content-hash noise: bucket chunks by normalized name."""
    buckets = {}
    for path, e in entries.items():
        norm = re.sub(r"-[A-Za-z0-9_-]{6,}\.js$", "-HASH.js", path)
        norm = re.sub(r"-[A-Za-z0-9_-]{6,}\.css$", "-HASH.css", norm)
        norm = re.sub(r"\.js\.(arm64|x64)\.jsc$", ".js.ARCH.jsc", norm)
        norm = re.sub(r"index\.chunk-[A-Za-z0-9_-]+\.js", "index.chunk-HASH.js", norm)
        buckets.setdefault(norm, []).append({"path": path, "size": e.get("size"), "sha256": e.get("sha256")})
    return buckets


def captured(prof: dict) -> dict:
    """Return {path: bytes} for content-captured files."""
    import base64
    out = {}
    for e in (prof.get("asar") or {}).get("listing") or []:
        if e.get("content_b64"):
            out[e["path"]] = base64.b64decode(e["content_b64"])
    return out


def diff_captured_files(pin_prof: dict, cand_prof: dict) -> dict:
    out = {}
    pc, cc = captured(pin_prof), captured(cand_prof)
    for path in sorted(set(pc) | set(cc)):
        pb, cb = pc.get(path), cc.get(path)
        entry = {"present": {"pinned": pb is not None, "candidate": cb is not None}}
        if pb is not None and cb is not None:
            entry["byteIdentical"] = pb == cb
            entry["sizes"] = {"pinned": len(pb), "candidate": len(cb)}
            if path.endswith(".json"):
                try:
                    pj = json.loads(pb.decode("utf-8"), strict=False)
                    cj = json.loads(cb.decode("utf-8"), strict=False)
                    if isinstance(pj, dict) and isinstance(cj, dict):
                        pk, ck = set(pj), set(cj)
                        entry["jsonKeys"] = {
                            "pinnedCount": len(pk),
                            "candidateCount": len(ck),
                            "addedKeys": sorted(ck - pk)[:60],
                            "removedKeys": sorted(pk - ck)[:60],
                            "changedValues": sorted(k for k in (pk & ck) if pj[k] != cj[k])[:60],
                        }
                except Exception as exc:
                    entry["jsonParseError"] = str(exc)
            elif path.endswith(".js"):
                # compare clean-quoted-string sets inside the js (settings keys, descriptions)
                import re as _re
                lit_re = _re.compile(rb'"((?:[^"\\]|\\.){3,200})"|\'((?:[^\'\\]|\\.){3,200})\'')
                def strings(raw: bytes) -> set:
                    s = set()
                    for m in lit_re.finditer(raw):
                        lit = m.group(1) or m.group(2) or b""
                        try:
                            txt = lit.decode("utf-8")
                        except UnicodeDecodeError:
                            continue
                        ops = sum(txt.count(c) for c in "(){}[]=&|?,:;`")
                        if len(txt) >= 4 and ops / max(len(txt), 1) < 0.08:
                            s.add(txt)
                    return s
                ps, cs = strings(pb), strings(cb)
                entry["cleanStrings"] = {
                    "pinnedCount": len(ps),
                    "candidateCount": len(cs),
                    "added": sorted(cs - ps)[:200],
                    "removed": sorted(ps - cs)[:200],
                }
        out[path] = entry
    return out


def diff_summary(pinned: dict, cand: dict) -> dict:
    s = {"platform": cand.get("platform")}
    pm = listing_map(pinned)
    cm = listing_map(cand)

    # exact path-level diff
    added_paths = sorted(set(cm) - set(pm))
    removed_paths = sorted(set(pm) - set(cm))
    s["asarListing"] = {
        "pinnedCount": len(pm),
        "candidateCount": len(cm),
        "addedCount": len(added_paths),
        "removedCount": len(removed_paths),
        "addedSample": added_paths[:60],
        "removedSample": removed_paths[:60],
    }

    # content-hash-noise-normalized buckets: which chunks changed size or hash
    pb = normalize_chunk_listing(pm)
    cb = normalize_chunk_listing(cm)
    changed = []
    for norm in sorted(set(pb) & set(cb)):
        p_sizes = sorted(x["size"] for x in pb[norm])
        c_sizes = sorted(x["size"] for x in cb[norm])
        p_hashes = sorted(x.get("sha256") or "" for x in pb[norm])
        c_hashes = sorted(x.get("sha256") or "" for x in cb[norm])
        if p_sizes != c_sizes or p_hashes != c_hashes:
            changed.append({
                "chunk": norm,
                "pinnedSizes": p_sizes[:3],
                "candidateSizes": c_sizes[:3],
                "hashChanged": p_hashes != c_hashes,
            })
    s["normalizedChangedChunks"] = changed
    s["normalizedChangedCount"] = len(changed)
    s["unchangedChunkCount"] = len(set(pb) & set(cb)) - len(changed)

    for key in ("managedConfigSchemas", "enUS", "embeddedCliVersion", "jsChunkCount", "jsTotalBytes"):
        pv = (pinned.get("asar") or {}).get(key)
        cv = (cand.get("asar") or {}).get(key)
        s[key] = {"pinned": pv, "candidate": cv, "same": pv == cv}

    s["literals"] = diff_literals(pinned, cand)
    s["capturedFiles"] = diff_captured_files(pinned, cand)

    if cand.get("platform") == "macos":
        pp = pinned.get("plist") or {}
        cp = cand.get("plist") or {}
        s["plist"] = {}
        for key in sorted(set(pp) | set(cp)):
            same = pp.get(key) == cp.get(key)
            s["plist"][key] = {"same": same, "pinned": pp.get(key) if not same else None, "candidate": cp.get(key) if not same else None}
    else:
        for key in ("exes", "topLevel", "nupkgs", "net45Entries"):
            pw = (pinned.get("winStructure") or {}).get(key)
            cw = (cand.get("winStructure") or {}).get(key)
            same = pw == cw
            s.setdefault("winStructure", {})[key] = {"same": same, "pinned": None if same else pw, "candidate": None if same else cw}

    # high-level verdict anchors for the three risk dimensions
    risk = {}
    mc = s.get("managedConfigSchemas") or {}
    risk["configMcp"] = {
        "managedConfigSchemasUnchanged": bool(mc.get("same")),
    }
    lit = s["literals"]
    auth_stems = [k for k in lit if any(t in k for t in ("auth", "Auth", "region", "Region", "country", "geo", "Geo", "login", "Login", "signin", "signIn"))]
    risk["authRegion"] = {
        stem: {
            "addedCount": lit[stem]["addedCount"],
            "removedCount": lit[stem]["removedCount"],
            "added": lit[stem]["added"][:80],
            "removed": lit[stem]["removed"][:80],
        }
        for stem in auth_stems
    }
    mcp_stems = [k for k in lit if k in ("mcp", "Mcp", "MCP", "managedConfig", "inferenceCredential", "claude_desktop_config", "config", "Config")]
    risk["configMcpLiterals"] = {
        stem: {
            "addedCount": lit[stem]["addedCount"],
            "removedCount": lit[stem]["removedCount"],
            "added": lit[stem]["added"][:80],
            "removed": lit[stem]["removed"][:80],
        }
        for stem in mcp_stems
    }
    risk["packagingRuntime"] = {
        "normalizedChangedCount": s["normalizedChangedCount"],
        "unchangedChunkCount": s["unchangedChunkCount"],
        "embeddedCliVersion": s["embeddedCliVersion"],
    }
    if cand.get("platform") == "macos":
        pl = s.get("plist") or {}
        packaging_keys = ["bundleId", "urlSchemes", "loginItems", "entitlements", "frameworkHelpers", "keys", "minSystem"]
        risk["packagingRuntime"]["plistDiffs"] = {k: pl.get(k) for k in packaging_keys if k in pl and not pl.get(k, {}).get("same")}
    else:
        ws = s.get("winStructure") or {}
        risk["packagingRuntime"]["winDiffs"] = {k: v for k, v in ws.items() if not v.get("same")}
    s["risk"] = risk
    return s


def main() -> None:
    lab_out = Path(os.environ.get("LAB_OUT") or (Path.cwd() / "lab-out")).resolve()
    lab_out.mkdir(parents=True, exist_ok=True)
    lab_work = Path(os.environ.get("LAB_WORK") or (Path.cwd() / "lab-work")).resolve()
    work_root = lab_work / "claude-diff"
    work_root.mkdir(parents=True, exist_ok=True)

    plat = "windows" if os.name == "nt" else "macos"
    log(f"platform={plat} lab_out={lab_out}")

    cand_art = Path(os.environ.get("LAB_ARTIFACT") or "").expanduser()
    if not cand_art.is_file():
        raise SystemExit("LAB_ARTIFACT not available; pass artifact_url when creating the run")

    pinned_url = PINNED_URLS[plat]
    pinned_dest = work_root / Path(pinned_url).name
    pinned_art = download(pinned_url, pinned_dest, PINNED_SHA256[plat])

    log("extracting candidate profile ...")
    cand_prof = build_profile(cand_art, work_root / "cand")
    (lab_out / "profile-candidate.json").write_text(json.dumps(cand_prof, ensure_ascii=False, indent=1), encoding="utf-8")
    log(f"candidate profile: asar files={cand_prof['asar']['fileCount']} cli={cand_prof['asar']['embeddedCliVersion']}")

    log("extracting pinned profile ...")
    pin_prof = build_profile(pinned_art, work_root / "pin")
    (lab_out / "profile-pinned.json").write_text(json.dumps(pin_prof, ensure_ascii=False, indent=1), encoding="utf-8")
    log(f"pinned profile: asar files={pin_prof['asar']['fileCount']} cli={pin_prof['asar']['embeddedCliVersion']}")

    diff = diff_summary(pin_prof, cand_prof)
    (lab_out / "diff-summary.json").write_text(json.dumps(diff, ensure_ascii=False, indent=1), encoding="utf-8")
    log(
        "diff done: normalizedChanged=%d unchanged=%d configSchemasSame=%s enUsSame=%s cli=%s->%s"
        % (
            diff["normalizedChangedCount"],
            diff["unchangedChunkCount"],
            (diff.get("managedConfigSchemas") or {}).get("same"),
            (diff.get("enUS") or {}).get("same"),
            ((diff.get("embeddedCliVersion") or {}).get("pinned")),
            ((diff.get("embeddedCliVersion") or {}).get("candidate")),
        )
    )


if __name__ == "__main__":
    main()
