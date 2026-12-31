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
        raw_err = [ln.strip() for ln in (tail_err or tail_out or f"rc={proc.returncode}").splitlines() if ln.strip()]
        snippet = raw_err[:4] + (raw_err[-2:] if len(raw_err) > 4 else [])
        detail = f"{dt}s | " + " / ".join(snippet)
    return {"name": name, "ok": ok, "detail": detail[:500]}


def _discover_extra_paths(base_env: dict[str, str]) -> None:
    """Ensure cargo / rustup / homebrew are on PATH in clean macOS sandboxes."""
    current = base_env.get("PATH", "").split(os.pathsep) if base_env.get("PATH") else []
    candidates = [
        str(Path.home() / ".cargo" / "bin"),
        *sorted(glob.glob("/Users/*/botmux/.cargo/bin")),
        "/opt/homebrew/bin",
        "/usr/local/bin",
    ]
    for p in candidates:
        if p and Path(p).is_dir() and p not in current:
            current.insert(0, p)
    base_env["PATH"] = os.pathsep.join(current)


def _find_playwright_chromium(search_roots: list[Path]) -> str | None:
    patterns = [
        "chromium_headless_shell-*/chrome-headless-shell-*/chrome-headless-shell",
        "chromium_headless_shell-*/chrome-mac*/headless_shell",
        "chromium-*/chrome-mac*/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
        "chromium-*/chrome-linux/chrome",
    ]
    for root in search_roots:
        if not root.exists():
            continue
        for pat in patterns:
            matches = sorted(root.glob(pat), reverse=True)
            for m in matches:
                if m.is_file() and os.access(m, os.X_OK):
                    return str(m)
    return None


def _ensure_playwright_chromium(base_env: dict[str, str], repo_root: Path) -> str | None:
    existing = base_env.get("PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH")
    if existing and Path(existing).is_file():
        return existing

    lab_cache = Path(base_env.get("LAB_CACHE") or tempfile.gettempdir())
    cache_pw = lab_cache / "ms-playwright"
    search_roots = [
        cache_pw,
        Path.home() / "Library" / "Caches" / "ms-playwright",
        *[Path(p) for p in sorted(glob.glob("/Users/*/botmux/Library/Caches/ms-playwright"))],
    ]
    found = _find_playwright_chromium(search_roots)
    if found:
        base_env["PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH"] = found
        return found

    # Fallback: install chromium-headless-shell into $LAB_CACHE/ms-playwright
    install_env = dict(base_env)
    install_env["PLAYWRIGHT_BROWSERS_PATH"] = str(cache_pw)
    cache_pw.mkdir(parents=True, exist_ok=True)
    print(f"=== [SETUP] Installing chromium-headless-shell into {cache_pw} ===", flush=True)
    proc = subprocess.run(
        ["npx", "playwright", "install", "chromium-headless-shell"],
        cwd=str(repo_root),
        env=install_env,
        capture_output=True,
        text=True,
        timeout=300,
    )
    if proc.returncode == 0:
        found = _find_playwright_chromium([cache_pw])
        if found:
            base_env["PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH"] = found
            base_env["PLAYWRIGHT_BROWSERS_PATH"] = str(cache_pw)
            return found
    else:
        print(
            f"[WARN] playwright install chromium-headless-shell failed (rc={proc.returncode}): {(proc.stderr or proc.stdout)[-400:]}",
            file=sys.stderr,
            flush=True,
        )
    return None


def main() -> int:
    lab_out = Path(os.environ.get("LAB_OUT") or tempfile.mkdtemp(prefix="tako-wave1-labout-"))
    lab_out.mkdir(parents=True, exist_ok=True)
    scratch_screenshots = Path(tempfile.mkdtemp(prefix="tako-wave1-e2e-shots-"))

    clean_home = Path(tempfile.mkdtemp(prefix="tako-wave1-clean-home-"))
    base_env = dict(os.environ)
    _discover_extra_paths(base_env)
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
            bundle_ok = (
                len(js_chunks) >= 8
                and 0 < entry_kb < 950
                and not leaked
                and not (REPO_ROOT / "src" / "components" / "SimpleOverviewPanel.tsx").exists()
                and not (REPO_ROOT / "src" / "components" / "UpdatePreviewModal.tsx").exists()
                and not (REPO_ROOT / "src" / "lib" / "simple-roster.ts").exists()
                and len((REPO_ROOT / "src" / "App.tsx").read_text("utf-8").splitlines()) <= 300
                and len((REPO_ROOT / "src-tauri" / "src" / "agy_proxy.rs").read_text("utf-8").splitlines()) <= 450
            )
            summary.append(
                {
                    "name": "01b. Lazy-split chunk, AppShell<=300L & retired-code audit",
                    "ok": bundle_ok,
                    "detail": f"chunks={len(js_chunks)}, entry={entry_kb}KB, leaks={leaked}",
                }
            )
            summary.append(
                run_step(
                    "01c. Static UI/CSP/ASAR 115-gate verifier",
                    [sys.executable, str(REPO_ROOT / "scripts" / "verify_client_mcp_ui.py")],
                    REPO_ROOT,
                    base_env,
                    timeout=60,
                )
            )

        # 2. Standalone zero-TUI Cloud Seat runtime under plain `node` (zero `tako-cli` installed!)
        runtime_mjs = REPO_ROOT / "src-tauri" / "resources" / "modules" / "cloud-seats" / "agy-seat-runtime.mjs"
        seat_test_js = """
import assert from 'node:assert/strict';
import { spawn, execFile, execFileSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, existsSync, rmSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { promisify } from 'node:util';

const execFileAsync = promisify(execFile);

const runtime = process.env.SEAT_RUNTIME_MJS;
const root = mkdtempSync(join(tmpdir(), 'tb-seat-e2e-'));
const home = join(root, 'home');
const takoHome = join(home, '.tako');
mkdirSync(join(home, '.gemini', 'antigravity-cli'), { recursive: true });
const unified = join(home, '.gemini', 'antigravity-cli', 'antigravity-oauth-token-unified');
const personal = JSON.stringify({ token: { access_token: 'ya29.personal-clean-sbx' }, unified: true });
writeFileSync(unified, personal);

const ver = execFileSync(process.execPath, [runtime, '--version'], { encoding: 'utf8' }).trim();
assert.match(ver, /^tako-agy-seat-runtime v0\\.3\\./);

let currentAccount = 'seat-pool-a';
let currentToken = '';
let acquires = 0;
const gw = createServer((req, res) => {
  let body = '';
  req.on('data', c => body += c);
  req.on('end', () => {
    res.setHeader('content-type', 'application/json');
    const url = req.url || '';
    if (url.startsWith('/api/v1/carpool/access')) {
      res.end(JSON.stringify({ ok: true, allowed: true, user_id: 7 }));
    } else if (url === '/api/v1/leases/acquire') {
      acquires++;
      currentToken = `ya29.tako-seat.lease-${acquires}`;
      res.end(JSON.stringify({
        lease_id: 100 + acquires, provider: 'gemini', lease_token: currentToken,
        account_code: currentAccount, account_email: 'seat-user@tako.local',
        slot_no: 1, max_seats: 20, auto_switch: true, billing_covered: true,
        installation_id: 'cloud-iid-tb', expires_at: '2099-01-01T00:00:00Z',
        remain_quota: 500000, remain_cny: 100, reused_existing: acquires > 1,
      }));
    } else if (url === '/api/v1/leases/switch') {
      const reqJson = JSON.parse(body || '{}');
      const prevAcc = currentAccount;
      currentAccount = reqJson.account_code && reqJson.account_code !== 'auto' ? reqJson.account_code : 'seat-pool-b';
      res.end(JSON.stringify({
        ok: true, switched: true, already_switched: false, account_code: currentAccount, remaining_pct: 95,
        lease: { id: 100 + acquires, provider: 'gemini', account_code: currentAccount, slot_no: 2 },
        switch_event: { lease_id: 100 + acquires, from_account_code: prevAcc, to_account_code: currentAccount, to_slot_no: 2 },
      }));
    } else if (url === '/api/v1/leases/release' || url === '/api/v1/leases/renew') {
      res.end(JSON.stringify({ ok: true, released: true, expires_at: '2099-01-01T00:00:00Z' }));
    } else if (url.startsWith('/proxy/')) {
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
let childErr = '';
child.stderr.on('data', d => childErr += d.toString());

try {
  const t0 = Date.now();
  while (!existsSync(readyFile)) {
    if (Date.now() - t0 > 12000) throw new Error('Timed out waiting for seat bridge ready: ' + childErr);
    await new Promise(r => setTimeout(r, 50));
  }
  assert.equal(acquires, 1);
  assert.equal(existsSync(join(home, '.tako', 'agy-seat', 'hardware-id.json')), true);

  const { stdout: swOut } = await execFileAsync(process.execPath, [runtime, 'agy', 'seat', 'switch', 'seat-pool-b', '--json'], { env, encoding: 'utf8' });
  assert.equal(JSON.parse(swOut).account_code, 'seat-pool-b');

  writeFileSync(stopFile, '1');
  await new Promise((res, rej) => { child.on('exit', c => c === 0 ? res() : rej(new Error('exit ' + c + ' ' + childErr))); });
  const tRestore = Date.now();
  while (readFileSync(unified, 'utf8') !== personal && Date.now() - tRestore < 5000) {
    await new Promise(r => setTimeout(r, 50));
  }
  assert.equal(readFileSync(unified, 'utf8'), personal);

  // 2b. Verify Antigravity IDE (--detach-desktop --json) + state.vscdb personal OAuth backup & post-exit restore
  let hasNodeSqlite = false;
  try { await import('node:sqlite'); hasNodeSqlite = true; } catch {}
  const ideSupportDir = process.platform === 'darwin'
    ? join(home, 'Library', 'Application Support', 'Antigravity IDE', 'User', 'globalStorage')
    : process.platform === 'win32'
      ? join(home, 'AppData', 'Roaming', 'Antigravity IDE', 'User', 'globalStorage')
      : join(home, '.config', 'Antigravity IDE', 'User', 'globalStorage');
  mkdirSync(ideSupportDir, { recursive: true });
  const vscdbPath = join(ideSupportDir, 'state.vscdb');
  if (hasNodeSqlite) {
    const { DatabaseSync } = await import('node:sqlite');
    const db = new DatabaseSync(vscdbPath);
    db.exec('CREATE TABLE IF NOT EXISTS ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);');
    db.prepare('INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?, ?)').run('antigravityUnifiedStateSync.oauthToken', 'personal-ide-uss-token-blob');
    db.prepare('INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?, ?)').run('history.recentlyOpenedPathsList', '{"entries":["/workspace/keep-me"]}');
    db.close();
  }
  const mockIdeBin = join(root, 'Antigravity IDE.mjs');
  const ideReadyFile = join(root, 'ide-ready.json');
  const ideStopFile = join(root, 'ide-stop');
  writeFileSync(mockIdeBin, `#!/usr/bin/env node
import { writeFileSync, existsSync } from 'node:fs';
writeFileSync(${JSON.stringify(ideReadyFile)}, JSON.stringify({ argv: process.argv.slice(2), proxy: process.env.HTTPS_PROXY || '' }));
const iv = setInterval(() => { if (existsSync(${JSON.stringify(ideStopFile)})) { clearInterval(iv); process.exit(0); } }, 40);
`, { mode: 0o755 });

  const { stdout: ideOut } = await execFileAsync(
    process.execPath,
    [runtime, 'agy', 'seat', 'start', 'ide', '--restore-on-exit', '--detach-desktop', '--json', '--bin', mockIdeBin],
    { env: { ...env, DAEMON_REAP_INTERVAL_MS: '250', TAKO_SEAT_DAEMON_REAP_MS: '250' }, encoding: 'utf8' }
  );
  const ideParsed = JSON.parse(ideOut.trim());
  assert.equal(ideParsed.ok, true);
  assert.equal(ideParsed.flavor, 'antigravity-ide');
  assert.equal(typeof ideParsed.child_pid, 'number');
  const tIde = Date.now();
  while (!existsSync(ideReadyFile) && Date.now() - tIde < 5000) {
    await new Promise(r => setTimeout(r, 40));
  }
  const ideLaunch = JSON.parse(readFileSync(ideReadyFile, 'utf8'));
  assert.equal(ideLaunch.argv.includes('--refresh-token'), true);
  assert.equal(ideLaunch.argv.some(a => a.startsWith('--proxy-server=http://127.0.0.1:')), true);

  writeFileSync(ideStopFile, '1');
  const tIdeRestore = Date.now();
  while (readFileSync(unified, 'utf8') !== personal && Date.now() - tIdeRestore < 8000) {
    await new Promise(r => setTimeout(r, 100));
  }
  assert.equal(readFileSync(unified, 'utf8'), personal);
  if (hasNodeSqlite) {
    const { DatabaseSync } = await import('node:sqlite');
    const db2 = new DatabaseSync(vscdbPath);
    const rowTok = db2.prepare('SELECT value FROM ItemTable WHERE key = ?').get('antigravityUnifiedStateSync.oauthToken');
    const rowHist = db2.prepare('SELECT value FROM ItemTable WHERE key = ?').get('history.recentlyOpenedPathsList');
    db2.close();
    assert.equal(String(rowTok?.value ?? ''), 'personal-ide-uss-token-blob');
    assert.equal(String(rowHist?.value ?? ''), '{"entries":["/workspace/keep-me"]}');
  }
  console.log('CLEAN_SANDBOX_STANDALONE_SEAT_AND_IDE_OK', ver);
} finally {
  gw.close();
  rmSync(root, { recursive: true, force: true });
}
"""
        seat_env = dict(base_env)
        seat_env["SEAT_RUNTIME_MJS"] = str(runtime_mjs)
        seat_env["TAKO_DEV"] = "1"
        seat_env["NO_PROXY"] = "127.0.0.1,localhost"
        seat_env["no_proxy"] = "127.0.0.1,localhost"
        seat_env["HTTP_PROXY"] = ""
        seat_env["HTTPS_PROXY"] = ""
        seat_env["http_proxy"] = ""
        seat_env["https_proxy"] = ""
        summary.append(
            run_step(
                "02. Clean-sandbox standalone agy-seat-runtime (zero tako-cli)",
                ["node", "--input-type=module", "-e", seat_test_js],
                REPO_ROOT,
                seat_env,
                timeout=60,
            )
        )

        # 3. Rust Microkernel Waves 1-4 Unit + Integration E2E Suites
        cargo_bin = shutil.which("cargo", path=base_env.get("PATH"))
        if cargo_bin:
            for mod_label, test_filter in [
                ("03a. Rust window_lifecycle (30s destroy & SwitchTxGuard)", "window_lifecycle::"),
                ("03b. Rust module_host (Minisign Ed25519 & HTTPS tako-cli)", "module_host"),
                ("03c. Rust cloud_seats (dual-track & hardware-id.json)", "cloud_seats::"),
                ("03d. Rust mcp_server (SIGKILL parent orphan <1s exit)", "orphan_mcp_server_exits_quickly"),
                ("03e. Rust config (v2.4.x live-user lossless compatibility)", "legacy_v24x_"),
                ("03f. Rust plans & SSRF-safe quota prober", "plans::"),
                ("03g. Rust usage_ledger (<20MB zero-content SQLite WAL)", "usage_ledger::"),
                ("03h. Rust migration (v2.4.x -> v3 state.v2.bak.json)", "migration::"),
                ("03i. Rust 4-stage thin gateway pipeline", "gateway::"),
                ("03j. Rust doctor_harness (6-tool sandbox & secret handle)", "doctor_harness::"),
                ("03k. Rust pack_registry (6 dynamic packs & version breaker)", "pack_registry::"),
                ("03l. Rust Wave 4 A/B silent kernel hotswap & 10s rollback", "kernel_hotswap::"),
                ("03m. Rust swap_helper & rollout_telemetry", "rollout_telemetry::"),
                ("03n. Rust multi-Plan concurrent SSE & zero-content E2E", "gateway_e2e_tests::"),
            ]:
                summary.append(
                    run_step(
                        mod_label,
                        [cargo_bin, "test", "--lib", test_filter],
                        REPO_ROOT / "src-tauri",
                        base_env,
                        timeout=300,
                    )
                )
        else:
            summary.append(
                {
                    "name": "03. Rust cargo discovery",
                    "ok": False,
                    "detail": f"cargo not found in PATH={base_env.get('PATH', '')[:200]}",
                }
            )

        # 4. All 14 Per-Page Real Chromium Playwright E2E Suites + Single-Tree Dual-Mode Verifier
        chromium_exe = _ensure_playwright_chromium(base_env, REPO_ROOT)
        print(f"Resolved PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH={chromium_exe or '(default)'}", flush=True)
        summary.append(
            run_step(
                "04a. Single-tree Simple subset contract test",
                ["node", "--test", str(REPO_ROOT / "scripts" / "test_simple_roster.mjs")],
                REPO_ROOT,
                base_env,
                timeout=60,
            )
        )
        page_scripts = sorted(glob.glob(str(REPO_ROOT / "scripts" / "e2e_page_*.mjs")))
        if len(page_scripts) < 14:
            summary.append(
                {
                    "name": "04. Per-page Playwright script discovery",
                    "ok": False,
                    "detail": f"Expected >= 14 e2e_page_*.mjs scripts, found {len(page_scripts)}",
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
                for png in sorted(search_root.rglob("*.png"))[:32]:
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
