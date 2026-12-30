#!/usr/bin/env python3
"""TestBench zero-pollution clean-sandbox Full E2E runner for Tako Switch Wave 1.

Executes inside TestBench (`macos-sandbox` / `macos-sandbox-mac26` / `macos`),
runs:
  1. Production TypeScript + Vite lazy-split bundle verification (`npm run build`)
  2. Standalone zero-TUI Cloud Seat runtime full lifecycle under plain `node` (zero `tako-cli`)
  3. Rust microkernel unit + integration E2E (`window_lifecycle`, `module_host` Minisign + on-demand CLI,
     `cloud_seats` dual-track + hardware-id, `config` v2.4.x live-user compatibility, `mcp-server` SIGKILL orphan watchdog)
  4. All 12 dedicated per-page Playwright Chromium E2E suites (`e2e_page_01` .. `e2e_page_12`)
Archives `$LAB_OUT/summary.json` and representative PNG screenshots per page to TestBench.
"""

from __future__ import annotations

import glob
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

REPO_ROOT = Path(__file__).resolve().parents[1]


def run_step(name: str, cmd: list[str], cwd: Path, env: dict[str, str], timeout: int = 420) -> dict:
    t0 = time.time()
    print(f"\n=== [START] {name}: {' '.join(cmd)} ===", flush=True)
    proc = subprocess.run(cmd, cwd=str(cwd), env=env, capture_output=True, text=True, timeout=timeout)
    dt = round(time.time() - t0, 2)
    tail_out = (proc.stdout or "")[-1200:].strip()
    tail_err = (proc.stderr or "")[-1200:].strip()
    ok = proc.returncode == 0
    status = "PASS" if ok else f"FAIL(rc={proc.returncode})"
    print(f"=== [{status}] {name} ({dt}s) ===", flush=True)
    if tail_out:
        print(tail_out, flush=True)
    if not ok and tail_err:
        print(tail_err, file=sys.stderr, flush=True)
    detail = f"{dt}s"
    if not ok:
        snippet = (tail_err or tail_out or f"rc={proc.returncode}").splitlines()[-3:]
        detail = f"{dt}s | " + " / ".join(snippet)
    return {"name": name, "ok": ok, "detail": detail[:500]}


def main() -> int:
    lab_out = Path(os.environ.get("LAB_OUT") or tempfile.mkdtemp(prefix="tako-wave1-labout-"))
    lab_out.mkdir(parents=True, exist_ok=True)
    scratch_screenshots = Path(tempfile.mkdtemp(prefix="tako-wave1-e2e-shots-"))

    clean_home = Path(tempfile.mkdtemp(prefix="tako-wave1-clean-home-"))
    base_env = dict(os.environ)
    # Keep Cargo/Rustup/Node/Playwright caches accessible while isolating Tako state
    base_env["TAKO_HOME"] = str(clean_home / ".tako")
    base_env["PAGE_E2E_SCREENSHOT_ROOT"] = str(scratch_screenshots)

    summary: list[dict] = []

    try:
        # 0. Ensure frontend node_modules exist (reuse LAB_CACHE if available)
        if not (REPO_ROOT / "node_modules").exists():
            summary.append(
                run_step(
                    "00. npm ci (clean sandbox)",
                    ["npm", "ci", "--prefer-offline", "--no-audit", "--no-fund"],
                    REPO_ROOT,
                    base_env,
                    timeout=300,
                )
            )
            if not summary[-1]["ok"]:
                return _finalize(lab_out, summary)

        # 1. Production tsc + Vite lazy-split bundle build & leak audit
        summary.append(
            run_step("01. Production tsc & Vite lazy-split build", ["npm", "run", "build"], REPO_ROOT, base_env)
        )
        if summary[-1]["ok"]:
            js_chunks = sorted((REPO_ROOT / "dist" / "assets").glob("*.js"))
            entry_chunks = [p for p in js_chunks if p.name.startswith("index-")]
            entry_kb = round(entry_chunks[0].stat().st_size / 1024, 1) if entry_chunks else -1
            leaked = []
            for ch in js_chunks:
                txt = ch.read_text("utf-8", errors="ignore")
                for bad in ("白名单内测", "白名单专享", "可用车舱池"):
                    if bad in txt:
                        leaked.append(f"{ch.name}:{bad}")
            bundle_ok = len(js_chunks) >= 8 and 0 < entry_kb < 950 and not leaked
            summary.append(
                {
                    "name": "01b. Lazy-split chunk & zero-beta-leak audit",
                    "ok": bundle_ok,
                    "detail": f"chunks={len(js_chunks)}, entry={entry_kb}KB, leaks={leaked}",
                }
            )

        # 2. Standalone zero-TUI Cloud Seat runtime under plain `node` (zero `tako-cli` installed!)
        runtime_mjs = REPO_ROOT / "src-tauri" / "resources" / "modules" / "cloud-seats" / "agy-seat-runtime.mjs"
        seat_test_js = """
import assert from 'node:assert/strict';
import { spawn, execFileSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, existsSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const runtime = process.env.SEAT_RUNTIME_MJS;
const root = mkdtempSync(join(tmpdir(), 'tb-seat-e2e-'));
const home = join(root, 'home');
const takoHome = join(root, 'tako');
mkdirSync(join(home, '.gemini', 'antigravity-cli'), { recursive: true });
const unified = join(home, '.gemini', 'antigravity-cli', 'antigravity-oauth-token-unified');
const personal = JSON.stringify({ token: { access_token: 'ya29.personal-clean-sbx' }, unified: true });
writeFileSync(unified, personal);

const ver = execFileSync(process.execPath, [runtime, '--version'], { encoding: 'utf8' }).trim();
assert.match(ver, /^tako-agy-seat-runtime v0\\.3\\./);

let currentAccount = 'seat-pool-a';
let acquires = 0;
const gw = createServer((req, res) => {
  let body = '';
  req.on('data', c => body += c);
  req.on('end', () => {
    res.setHeader('content-type', 'application/json');
    if (req.url?.startsWith('/api/v1/carpool/access')) {
      res.end(JSON.stringify({ ok: true, allowed: true, user_id: 7 }));
    } else if (req.url?.startsWith('/api/v1/seat/acquire')) {
      acquires++;
      res.end(JSON.stringify({
        lease_id: 101, provider: 'gemini', account_code: currentAccount,
        access_token: 'ya29.seat-lease-101', expires_at: new Date(Date.now() + 1800_000).toISOString(),
        upstream_base_url: `http://127.0.0.1:${gw.address().port}/upstream`
      }));
    } else if (req.url?.startsWith('/api/v1/seat/switch')) {
      const reqJson = JSON.parse(body || '{}');
      currentAccount = reqJson.target_account_code || 'seat-pool-b';
      res.end(JSON.stringify({
        switched: true, lease_id: 102, account_code: currentAccount,
        access_token: 'ya29.seat-lease-102', expires_at: new Date(Date.now() + 1800_000).toISOString()
      }));
    } else if (req.url?.startsWith('/api/v1/seat/release') || req.url?.startsWith('/api/v1/seat/renew')) {
      res.end(JSON.stringify({ ok: true, expires_at: new Date(Date.now() + 1800_000).toISOString() }));
    } else if (req.url?.startsWith('/upstream/')) {
      res.end(JSON.stringify({ ok: true, account: currentAccount, auth: req.headers.authorization }));
    } else {
      res.statusCode = 404; res.end('{}');
    }
  });
});
await new Promise(r => gw.listen(0, '127.0.0.1', r));
const gwUrl = `http://127.0.0.1:${gw.address().port}`;

const mockClient = join(root, 'mock-agy.mjs');
const readyFile = join(root, 'ready.json');
const stopFile = join(root, 'stop');
writeFileSync(mockClient, `
import { writeFileSync, existsSync } from 'node:fs';
const proxy = process.env.HTTPS_PROXY || process.env.HTTP_PROXY || '';
writeFileSync(${JSON.stringify(readyFile)}, JSON.stringify({ proxy }));
const iv = setInterval(() => { if (existsSync(${JSON.stringify(stopFile)})) { clearInterval(iv); process.exit(0); } }, 40);
`);

const env = { ...process.env, HOME: home, USERPROFILE: home, TAKO_HOME: takoHome, TAKO_SEAT_API_KEY: 'sk-tb-clean', TAKO_SEAT_GATEWAY_URL: gwUrl, TAKO_NO_PAUSE_ON_ERROR: '1' };
const child = spawn(process.execPath, [runtime, 'agy', 'seat', 'start', 'cli', '--restore-on-exit', '--bin', process.execPath, '--', mockClient], { env, stdio: 'pipe' });

const t0 = Date.now();
while (!existsSync(readyFile)) {
  if (Date.now() - t0 > 12000) throw new Error('Timed out waiting for seat bridge ready');
  await new Promise(r => setTimeout(r, 50));
}
assert.equal(acquires, 1);
assert.equal(existsSync(join(takoHome, 'agy-seat', 'hardware-id.json')), true);

const swOut = execFileSync(process.execPath, [runtime, 'agy', 'seat', 'switch', 'seat-pool-b', '--json'], { env, encoding: 'utf8' });
assert.equal(JSON.parse(swOut).account_code, 'seat-pool-b');

writeFileSync(stopFile, '1');
await new Promise((res, rej) => { child.on('exit', c => c === 0 ? res() : rej(new Error('exit ' + c))); });
await new Promise(r => setTimeout(r, 400));
assert.equal(readFileSync(unified, 'utf8'), personal);
gw.close();
console.log('CLEAN_SANDBOX_STANDALONE_SEAT_OK', ver);
"""
        seat_env = dict(base_env)
        seat_env["SEAT_RUNTIME_MJS"] = str(runtime_mjs)
        summary.append(
            run_step(
                "02. Clean-sandbox standalone agy-seat-runtime (zero tako-cli)",
                ["node", "--input-type=module", "-e", seat_test_js],
                REPO_ROOT,
                seat_env,
                timeout=60,
            )
        )

        # 3. Rust Microkernel + Orphan Watchdog + Minisign Module Host + v2.4.x Compatibility Tests
        if shutil.which("cargo"):
            for mod_label, test_filter in [
                ("03a. Rust window_lifecycle (30s destroy & SwitchTxGuard)", "window_lifecycle::"),
                ("03b. Rust module_host (Minisign Ed25519 & HTTPS tako-cli)", "module_host"),
                ("03c. Rust cloud_seats (dual-track & hardware-id.json)", "cloud_seats::"),
                ("03d. Rust mcp_server (SIGKILL parent orphan <1s exit)", "orphan_mcp_server_exits_quickly"),
                ("03e. Rust config (v2.4.x live-user lossless compatibility)", "legacy_v24x_"),
            ]:
                summary.append(
                    run_step(
                        mod_label,
                        ["cargo", "test", "--lib", test_filter],
                        REPO_ROOT / "src-tauri",
                        base_env,
                        timeout=300,
                    )
                )

        # 4. All 12 Per-Page Real Chromium Playwright E2E Suites
        page_scripts = sorted(glob.glob(str(REPO_ROOT / "scripts" / "e2e_page_*.mjs")))
        if len(page_scripts) < 12:
            summary.append(
                {
                    "name": "04. Per-page Playwright script discovery",
                    "ok": False,
                    "detail": f"Expected 12 e2e_page_*.mjs scripts, found {len(page_scripts)}",
                }
            )
        for sp in page_scripts:
            sname = Path(sp).stem
            summary.append(run_step(f"04. Playwright E2E {sname}", ["node", sp], REPO_ROOT, base_env, timeout=180))

        # Copy captured screenshots into $LAB_OUT for public TestBench archival
        copied = 0
        for search_root in [
            scratch_screenshots,
            REPO_ROOT / "src-tauri" / "target",
        ]:
            if search_root.exists():
                for png in sorted(search_root.rglob("*.png"))[:24]:
                    dest = lab_out / f"{png.parent.name}_{png.name}"
                    shutil.copy2(png, dest)
                    copied += 1
        print(f"Archived {copied} PNG artifacts into {lab_out}", flush=True)

        return _finalize(lab_out, summary)
    finally:
        shutil.rmtree(clean_home, ignore_errors=True)
        shutil.rmtree(scratch_screenshots, ignore_errors=True)


def _finalize(lab_out: Path, summary: list[dict]) -> int:
    (lab_out / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    passed = sum(1 for item in summary if item.get("ok"))
    total = len(summary)
    print(f"\n=== SUMMARY: {passed}/{total} checks passed (saved to {lab_out / 'summary.json'}) ===", flush=True)
    return 0 if (total > 0 and passed == total) else 1


if __name__ == "__main__":
    raise SystemExit(main())
