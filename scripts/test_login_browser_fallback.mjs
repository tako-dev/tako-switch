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

const auth = await readFile(path.join(root, "src-tauri/src/auth.rs"), "utf8");
const spawnHidden = auth.split("fn spawn_hidden").at(1)?.split("fn registry_app_path")[0] ?? "";
assert.match(spawnHidden, /creation_flags\(CREATE_NO_WINDOW\)/);
const launcher = (auth.split("fn open_external_url_windows").at(1) ?? "").split(
  "pub fn open_external_url",
)[0];
assert.doesNotMatch(launcher, /Command::new/);
assert.match(launcher, /spawn_hidden\("explorer\.exe"/);
assert.match(launcher, /spawn_hidden\(\s*"powershell\.exe"/);
assert.match(auth, /Start-Process -FilePath/);
assert.match(auth, /msedge\.exe/);
assert.match(auth, /chrome\.exe/);

console.log("login browser fallback: ok");
