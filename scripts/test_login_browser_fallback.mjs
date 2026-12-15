import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  displayErrorText,
  manualUrlFromError,
  OPEN_URL_MANUAL_MARKER,
} from "../src/lib/login-fallback.js";

const root = fileURLToPath(new URL("../", import.meta.url));
const url =
  "https://tako.example/app/authorize?state=secret&redirect=http%3A%2F%2F127.0.0.1%3A9%2Ftako%2Fcallback";
const raw = `登录失败：打开浏览器失败（ShellExecuteW=31, PowerShell=exit code: 1） ${OPEN_URL_MANUAL_MARKER}${url}`;

assert.equal(manualUrlFromError(raw), url);
assert.equal(manualUrlFromError("普通错误"), null);
assert.equal(manualUrlFromError(`${OPEN_URL_MANUAL_MARKER}javascript:alert(1)`), null);
assert.ok(!displayErrorText(raw).includes("state=secret"));
assert.ok(displayErrorText(raw).includes("ShellExecuteW=31"));

const app = await readFile(path.join(root, "src/App.tsx"), "utf8");
assert.match(app, /data-testid="copy-login-link"/);
assert.match(app, /复制登录链接/);
assert.match(app, /本机登录回调会继续等待约 3 分钟/);
assert.match(app, /navigator\.clipboard\.writeText\(loginFallbackUrl\)/);
assert.match(app, /manualUrlFromError\(raw\)/);
assert.match(app, /listen<AccountStatus>\("account-updated"/);

const lib = await readFile(path.join(root, "src-tauri/src/lib.rs"), "utf8");
const manual = lib.split("if let Some(manual) = started.manual_completion").at(1) ?? "";
assert.match(manual, /update_account_and_tray\(&app_for_manual, &paths_for_manual, status, true\)/);

const auth = await readFile(path.join(root, "src-tauri/src/auth.rs"), "utf8");
const spawnHidden = auth.split("fn spawn_hidden").at(1)?.split("fn registry_app_path")[0] ?? "";
assert.match(spawnHidden, /win_quiet::quiet\(cmd\)/);
const launcher = (auth.split("fn open_external_url_windows").at(1) ?? "").split(
  "pub fn open_external_url",
)[0];
assert.doesNotMatch(launcher, /Command::new/);
assert.match(launcher, /spawn_hidden\("explorer\.exe"/);
assert.match(launcher, /exited-without-open/);
assert.match(launcher, /shell_association_failed => match child\.try_wait/);
const explorerArm = launcher.split("BrowserLaunchStep::Explorer =>").at(1)?.split("BrowserLaunchStep::DirectBrowser")[0] ?? "";
const brokenAssociationArm = explorerArm.split("if shell_association_failed").at(1)?.split("Ok(_) => return Ok(())")[0] ?? "";
assert.match(explorerArm, /if shell_association_failed/);
assert.doesNotMatch(brokenAssociationArm, /return Ok\(\(\)\)/);
assert.match(launcher, /exit-0-association-unverified/);
assert.match(launcher, /spawn_hidden\(\s*"powershell\.exe"/);
const plan = auth.split("fn browser_launch_plan").at(1)?.split("fn redact_attempt_detail")[0] ?? "";
const directAt = plan.indexOf("BrowserLaunchStep::DirectBrowser");
const explorerAt = plan.lastIndexOf("BrowserLaunchStep::Explorer");
assert.ok(directAt > 0 && explorerAt > directAt, "direct exe must precede explorer.exe");
assert.match(auth, /Start-Process -FilePath/);
assert.match(auth, /msedge\.exe/);
assert.match(auth, /chrome\.exe/);

console.log("login browser fallback: ok");
