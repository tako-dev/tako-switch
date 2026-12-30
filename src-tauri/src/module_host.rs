use crate::config::{apply_proxy_policy, read_switch_state, write_atomic, AppPaths};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use flate2::read::GzDecoder;
use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const TAKO_OFFICIAL_MINISIGN_PUBKEY: &str =
    "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEE4RThFNDRDREZCRTI2NTUKUldSVkpyN2ZUT1RvcU9uWTU2NVhJQnR6cWxMckF5R1ZsV2ZkSnhFNjVNT0tSUDY0TVBPUENRZFgK";
pub const NPMMIRROR_TAKO_CLI_LATEST_URL: &str = "https://registry.npmmirror.com/tako-cli/latest";
pub const NPMJS_TAKO_CLI_LATEST_URL: &str = "https://registry.npmjs.org/tako-cli/latest";
const SEAT_RUNTIME_MJS: &str = "agy-seat-runtime.mjs";

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ActiveModuleRecord {
    #[serde(default)]
    pub current_version: String,
    #[serde(default)]
    pub previous_version: Option<String>,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub updated_at: String,
}

fn now_epoch_str() -> String {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs().to_string()).unwrap_or_else(|_| "0".into())
}

pub fn module_pack_dir(paths: &AppPaths, pack_id: &str) -> PathBuf { paths.tako_dir.join("modules").join(pack_id) }
pub fn module_versions_dir(paths: &AppPaths, pack_id: &str) -> PathBuf { module_pack_dir(paths, pack_id).join("versions") }
pub fn module_active_json_path(paths: &AppPaths, pack_id: &str) -> PathBuf { module_pack_dir(paths, pack_id).join("active.json") }
pub fn sha256_hex(bytes: &[u8]) -> String { hex::encode(Sha256::digest(bytes)) }

pub fn verify_sha256_hex(bytes: &[u8], expected_hex: &str) -> Result<String, String> {
    let actual = sha256_hex(bytes);
    let expected = expected_hex.trim().to_ascii_lowercase();
    if expected.is_empty() || actual != expected {
        return Err(format!("模块 SHA-256 校验失败: 期望 {expected}, 实际 {actual}"));
    }
    Ok(actual)
}

fn decode_minisign_pubkey(pubkey_b64: &str) -> Result<PublicKey, String> {
    let t = pubkey_b64.trim();
    if t.contains('\n') {
        return PublicKey::decode(t).map_err(|e| format!("解析 Minisign 公钥失败: {e}"));
    }
    if let Ok(bytes) = STANDARD.decode(t) {
        if let Ok(s) = std::str::from_utf8(&bytes) {
            if s.contains('\n') || s.starts_with("untrusted comment:") {
                return PublicKey::decode(s).map_err(|e| format!("解析 Base64 公钥失败: {e}"));
            }
        }
    }
    PublicKey::from_base64(t).map_err(|e| format!("解析 Minisign 公钥行失败: {e}"))
}

fn decode_minisign_sig(sig_text: &str) -> Result<Signature, String> {
    let t = sig_text.trim();
    if t.contains('\n') {
        return Signature::decode(t).map_err(|e| format!("解析 Minisign 签名失败: {e}"));
    }
    let bytes = STANDARD.decode(t).map_err(|e| format!("解码 Base64 签名失败: {e}"))?;
    let s = std::str::from_utf8(&bytes).map_err(|e| format!("签名非 UTF-8: {e}"))?;
    Signature::decode(s).map_err(|e| format!("解析 Minisign 签名结构失败: {e}"))
}

/// Verifies an Ed25519 Minisign signature against `pubkey_b64` (outer-base64 or `.pub` text).
pub fn verify_minisign_ed25519(
    pubkey_b64: &str,
    payload_bytes: &[u8],
    minisign_sig_text: &str,
) -> Result<(), String> {
    let pk = decode_minisign_pubkey(pubkey_b64)?;
    let sig = decode_minisign_sig(minisign_sig_text)?;
    pk.verify(payload_bytes, &sig, true)
        .map_err(|e| format!("Minisign Ed25519 签名校验未通过: {e}"))
}

pub fn read_active_module(paths: &AppPaths, pack_id: &str) -> Option<ActiveModuleRecord> {
    let raw = fs::read_to_string(module_active_json_path(paths, pack_id)).ok()?;
    let rec: ActiveModuleRecord = serde_json::from_str(&raw).ok()?;
    (!rec.current_version.trim().is_empty()).then_some(rec)
}

pub fn activate_module_version(
    paths: &AppPaths,
    pack_id: &str,
    version: &str,
    sha256: &str,
) -> Result<ActiveModuleRecord, String> {
    let ver = version.trim();
    if ver.is_empty() || ver.contains("..") || ver.contains(['/', '\\']) {
        return Err(format!("非法模块版本号: {version}"));
    }
    let previous_version = read_active_module(paths, pack_id).and_then(|p| {
        if p.current_version != ver && !p.current_version.is_empty() {
            Some(p.current_version)
        } else {
            p.previous_version
        }
    });
    let rec = ActiveModuleRecord {
        current_version: ver.to_string(),
        previous_version: previous_version.clone(),
        sha256: sha256.trim().to_ascii_lowercase(),
        updated_at: now_epoch_str(),
    };
    let bytes = serde_json::to_vec_pretty(&rec).map_err(|e| format!("序列化失败: {e}"))?;
    write_atomic(&module_active_json_path(paths, pack_id), &bytes, false)?;
    if let Ok(entries) = fs::read_dir(module_versions_dir(paths, pack_id)) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with('.')
                && name != ver
                && previous_version.as_deref() != Some(name.as_str())
            {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
    Ok(rec)
}

pub fn install_signed_module_file(
    paths: &AppPaths,
    pack_id: &str,
    version: &str,
    file_name: &str,
    payload: &[u8],
    expected_sha256: &str,
    minisign_sig: &str,
    pubkey_b64: &str,
) -> Result<PathBuf, String> {
    let digest = verify_sha256_hex(payload, expected_sha256)?;
    verify_minisign_ed25519(pubkey_b64, payload, minisign_sig)?;
    let dst = module_versions_dir(paths, pack_id).join(version.trim()).join(file_name);
    write_atomic(&dst, payload, false)?;
    activate_module_version(paths, pack_id, version, &digest)?;
    Ok(dst)
}

pub fn resolve_seat_runtime_mjs_path(paths: &AppPaths) -> Option<PathBuf> {
    if let Ok(raw_env) = std::env::var("TAKO_SEAT_RUNTIME_PATH") {
        let p = PathBuf::from(raw_env.trim());
        if (!paths.is_test || p.starts_with(&paths.home)) && p.is_file() {
            return Some(p);
        }
    }
    if let Some(active) = read_active_module(paths, "cloud-seats") {
        let cand = module_versions_dir(paths, "cloud-seats")
            .join(&active.current_version)
            .join(SEAT_RUNTIME_MJS);
        if let Ok(bytes) = fs::read(&cand) {
            if active.sha256.is_empty() || verify_sha256_hex(&bytes, &active.sha256).is_ok() {
                return Some(cand);
            }
        }
    }
    if paths.is_test {
        return None;
    }
    let mut cands = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            if let Some(parent) = exe_dir.parent() {
                cands.push(parent.join("Resources/modules/cloud-seats").join(SEAT_RUNTIME_MJS));
                cands.push(parent.join("Resources/resources/modules/cloud-seats").join(SEAT_RUNTIME_MJS));
            }
            cands.push(exe_dir.join("resources/modules/cloud-seats").join(SEAT_RUNTIME_MJS));
            cands.push(exe_dir.join("modules/cloud-seats").join(SEAT_RUNTIME_MJS));
        }
    }
    cands.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/modules/cloud-seats")
            .join(SEAT_RUNTIME_MJS),
    );
    cands.push(PathBuf::from("src-tauri/resources/modules/cloud-seats/agy-seat-runtime.mjs"));
    cands.into_iter().find(|p| p.is_file())
}

fn node_exe_in_dir(dir: &Path) -> PathBuf {
    if cfg!(windows) {
        dir.join("node.exe")
    } else {
        dir.join("bin").join("node")
    }
}

pub fn resolve_js_runtime_sync(paths: &AppPaths) -> Option<PathBuf> {
    let rt_node = paths.tako_dir.join("runtimes").join("node");
    if node_exe_in_dir(&rt_node).is_file() {
        return Some(node_exe_in_dir(&rt_node));
    }
    if let Ok(entries) = fs::read_dir(&rt_node) {
        for entry in entries.flatten() {
            let cand = node_exe_in_dir(&entry.path());
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Some(m) = crate::edgeone::resolve_managed_node(paths).filter(|m| m.major >= 20) {
        return Some(m.node_exe);
    }
    let bun_name = if cfg!(windows) { "bun.exe" } else { "bun" };
    for b in [
        paths.tako_dir.join("bin").join(bun_name),
        paths.home.join(".bun").join("bin").join(bun_name),
    ] {
        if b.is_file() {
            return Some(b);
        }
    }
    if paths.is_test {
        return None;
    }
    let sys = crate::adapters::detect_node_runtime();
    if sys.available && sys.major.unwrap_or(0) >= 20 {
        if let Some(p) = sys.node_path.map(PathBuf::from).filter(|p| p.is_file()) {
            return Some(p);
        }
    }
    std::env::var_os("PATH").and_then(|pe| {
        std::env::split_paths(&pe)
            .map(|d| d.join(bun_name))
            .find(|p| p.is_file())
    })
}

pub async fn ensure_js_runtime_on_demand(paths: &AppPaths) -> Result<PathBuf, String> {
    if let Some(js) = resolve_js_runtime_sync(paths) {
        return Ok(js);
    }
    if paths.is_test {
        return Err("测试模式下未检测到托管 JS 运行时".to_string());
    }
    Ok(crate::edgeone::ensure_node_runtime(paths, &|_| {}).await?.node_exe)
}

pub fn is_seat_runtime_ready(paths: &AppPaths) -> bool {
    resolve_seat_runtime_mjs_path(paths).is_some()
        || crate::cli_tools::find_tako_cli_binary(paths).is_some()
        || resolve_js_runtime_sync(paths).is_some()
        || (!paths.is_test
            && matches!(
                (std::env::consts::OS, std::env::consts::ARCH),
                ("macos" | "windows" | "linux", "aarch64" | "x86_64")
            ))
}

pub async fn resolve_cloud_seat_runner(paths: &AppPaths) -> Result<(PathBuf, Vec<String>), String> {
    if let Some(mjs) = resolve_seat_runtime_mjs_path(paths) {
        match ensure_js_runtime_on_demand(paths).await {
            Ok(js_bin) => return Ok((js_bin, vec![mjs.to_string_lossy().to_string()])),
            Err(err) => {
                if let Some(tako_bin) = crate::cli_tools::find_tako_cli_binary(paths) {
                    return Ok((tako_bin, Vec::new()));
                }
                return Err(err);
            }
        }
    }
    if let Some(tako_bin) = crate::cli_tools::find_tako_cli_binary(paths) {
        return Ok((tako_bin, Vec::new()));
    }
    if !paths.is_test {
        return Ok((ensure_tako_cli_on_demand(paths).await?, Vec::new()));
    }
    Err("未检测到云端坐席运行时组件".to_string())
}

fn verify_npm_tarball_digests(
    bytes: &[u8],
    shasum: Option<&str>,
    integrity: Option<&str>,
) -> Result<(), String> {
    let mut checked = false;
    if let Some(exp) = shasum.map(str::trim).filter(|s| !s.is_empty()) {
        if hex::encode(Sha1::digest(bytes)) != exp.to_ascii_lowercase() {
            return Err("tako-cli 安装包 SHA-1 (shasum) 校验失败".to_string());
        }
        checked = true;
    }
    if let Some(raw_int) = integrity.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(exp) = raw_int.strip_prefix("sha512-") {
            if STANDARD.encode(Sha512::digest(bytes)) != exp.trim() {
                return Err("tako-cli 安装包 SHA-512 (integrity) 校验失败".to_string());
            }
            checked = true;
        }
    }
    if !checked {
        return Err("tako-cli 元数据缺少 dist.shasum / dist.integrity 摘要".to_string());
    }
    Ok(())
}

fn unpack_npm_tarball_atomically(tgz_bytes: &[u8], target_dir: &Path) -> Result<(), String> {
    let parent = target_dir.parent().ok_or("无效的模块解压路径")?;
    fs::create_dir_all(parent).map_err(|e| format!("创建版本目录失败: {e}"))?;
    let staging = parent.join(format!(".staging-{}-{}", std::process::id(), now_epoch_str()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|e| format!("创建临时解压目录失败: {e}"))?;

    let res = (|| -> Result<(), String> {
        let mut archive = tar::Archive::new(GzDecoder::new(tgz_bytes));
        for entry_res in archive.entries().map_err(|e| format!("读取 tar 失败: {e}"))? {
            let mut entry = entry_res.map_err(|e| format!("解析 tar 条目失败: {e}"))?;
            let raw_path = entry.path().map_err(|e| format!("非法路径: {e}"))?.into_owned();
            let mut rel = PathBuf::new();
            for (idx, comp) in raw_path.components().enumerate() {
                match comp {
                    Component::Normal(p) if idx == 0 && p == "package" => {}
                    Component::Normal(p) => rel.push(p),
                    Component::CurDir => {}
                    _ => return Err(format!("拒绝越界 tar 路径: {}", raw_path.display())),
                }
            }
            if rel.as_os_str().is_empty() {
                continue;
            }
            let dest = staging.join(&rel);
            if entry.header().entry_type().is_dir() {
                fs::create_dir_all(&dest).map_err(|e| format!("创建目录失败: {e}"))?;
            } else if entry.header().entry_type().is_file() {
                if let Some(p) = dest.parent() {
                    fs::create_dir_all(p).map_err(|e| format!("创建父目录失败: {e}"))?;
                }
                let mut buf = Vec::new();
                entry.read_to_end(&mut buf).map_err(|e| format!("解压失败: {e}"))?;
                fs::write(&dest, &buf).map_err(|e| format!("落盘失败: {e}"))?;
            }
        }
        if !staging.join("dist").join("index.js").is_file() {
            return Err("tako-cli 安装包内缺少 dist/index.js 入口".to_string());
        }
        Ok(())
    })();
    if let Err(e) = res {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }
    let _ = fs::remove_dir_all(target_dir);
    fs::rename(&staging, target_dir).map_err(|e| {
        let _ = fs::remove_dir_all(&staging);
        format!("原子切换模块目录失败: {e}")
    })
}

fn write_tako_cli_wrapper(
    paths: &AppPaths,
    entry_js: &Path,
    js_runtime: Option<&Path>,
) -> Result<PathBuf, String> {
    let bin_dir = paths.tako_dir.join("bin");
    fs::create_dir_all(&bin_dir).map_err(|e| format!("创建 ~/.tako/bin 失败: {e}"))?;
    let entry_str = entry_js.to_string_lossy();
    let js_hint = js_runtime.map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    #[cfg(windows)]
    {
        let wrapper = bin_dir.join("tako.cmd");
        let body = format!(
            "@echo off\r\nsetlocal\r\nset \"ENTRY={entry_str}\"\r\nif exist \"%~dp0bun.exe\" (\r\n  \"%~dp0bun.exe\" \"%ENTRY%\" %*\r\n  exit /b %ERRORLEVEL%\r\n)\r\nif not \"{js_hint}\"==\"\" if exist \"{js_hint}\" (\r\n  \"{js_hint}\" \"%ENTRY%\" %*\r\n  exit /b %ERRORLEVEL%\r\n)\r\nnode \"%ENTRY%\" %*\r\n"
        );
        write_atomic(&wrapper, body.as_bytes(), false)?;
        Ok(wrapper)
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let wrapper = bin_dir.join("tako");
        let body = format!(
            "#!/bin/sh\nset -e\nENTRY=\"{entry_str}\"\nTAKO_DIR=\"${{TAKO_HOME:-$HOME/.tako}}\"\nif [ -x \"$TAKO_DIR/bin/bun\" ]; then\n  exec \"$TAKO_DIR/bin/bun\" \"$ENTRY\" \"$@\"\nfi\nif [ -n \"{js_hint}\" ] && [ -x \"{js_hint}\" ]; then\n  exec \"{js_hint}\" \"$ENTRY\" \"$@\"\nfi\nif command -v bun >/dev/null 2>&1; then\n  exec bun \"$ENTRY\" \"$@\"\nfi\nexec node \"$ENTRY\" \"$@\"\n"
        );
        write_atomic(&wrapper, body.as_bytes(), false)?;
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("设置 ~/.tako/bin/tako 权限失败: {e}"))?;
        Ok(wrapper)
    }
}

pub async fn install_tako_cli_from_registries(
    paths: &AppPaths,
    metadata_urls: &[&str],
) -> Result<PathBuf, String> {
    let state = read_switch_state(paths);
    let bypass = if paths.is_test {
        true
    } else {
        crate::network::resolve_bypass_for_state(paths, &state).await
    };
    let client = apply_proxy_policy(
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120)),
        bypass,
    )
    .build()
    .map_err(|e| format!("初始化下载客户端失败: {e}"))?;

    let mut meta_val = None;
    let mut last_err = "无可用 npm 镜像源".to_string();
    for &url in metadata_urls {
        match client.get(url).header("Accept", "application/json").send().await {
            Ok(r) if r.status().is_success() => match r.json::<Value>().await {
                Ok(v) => {
                    meta_val = Some(v);
                    break;
                }
                Err(e) => last_err = format!("解析元数据失败 ({url}): {e}"),
            },
            Ok(r) => last_err = format!("镜像源 HTTP {} ({url})", r.status()),
            Err(e) => last_err = format!("连接镜像源失败 ({url}): {e}"),
        }
    }
    let meta = meta_val.ok_or(last_err)?;
    let version = meta.get("version").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).ok_or("tako-cli 元数据缺少 version")?;
    let dist = meta.get("dist").ok_or("tako-cli 元数据缺少 dist")?;
    let tarball = dist.get("tarball").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).ok_or("tako-cli 元数据缺少 dist.tarball")?;
    let resp = client.get(tarball).send().await.map_err(|e| format!("下载失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("下载 tako-cli 返回 HTTP {}", resp.status()));
    }
    let tgz = resp.bytes().await.map_err(|e| format!("读取安装包失败: {e}"))?;
    verify_npm_tarball_digests(&tgz, dist.get("shasum").and_then(Value::as_str), dist.get("integrity").and_then(Value::as_str))?;
    let ver_dir = module_versions_dir(paths, "tako-cli").join(version);
    unpack_npm_tarball_atomically(&tgz, &ver_dir)?;
    activate_module_version(paths, "tako-cli", version, &sha256_hex(&tgz))?;
    let js = if paths.is_test { resolve_js_runtime_sync(paths) } else { Some(ensure_js_runtime_on_demand(paths).await?) };
    write_tako_cli_wrapper(paths, &ver_dir.join("dist").join("index.js"), js.as_deref())
}

pub async fn ensure_tako_cli_on_demand(paths: &AppPaths) -> Result<PathBuf, String> {
    if let Some(existing) = crate::cli_tools::find_tako_cli_binary(paths) {
        return Ok(existing);
    }
    install_tako_cli_from_registries(paths, &[NPMMIRROR_TAKO_CLI_LATEST_URL, NPMJS_TAKO_CLI_LATEST_URL]).await
}

pub fn install_or_upgrade_tako_cli_pack_sync(paths: &AppPaths) -> Result<PathBuf, String> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| format!("初始化模块运行时失败: {e}"))?;
    rt.block_on(install_tako_cli_from_registries(paths, &[NPMMIRROR_TAKO_CLI_LATEST_URL, NPMJS_TAKO_CLI_LATEST_URL]))
}

#[cfg(test)]
#[path = "module_host_tests.rs"]
mod tests;
