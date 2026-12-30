use super::{
    activate_module_version, ensure_bun_runtime_on_demand, module_versions_dir,
    resolve_bun_runtime_sync, resolve_js_runtime_sync, sha256_hex, validate_safe_single_segment,
};
use crate::config::{apply_proxy_policy, read_switch_state, write_atomic, AppPaths};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use flate2::read::GzDecoder;
use serde_json::Value;
use sha1::Sha1;
use sha2::{Digest, Sha512};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const NPMMIRROR_TAKO_CLI_LATEST_URL: &str = "https://registry.npmmirror.com/tako-cli/latest";
pub const NPMJS_TAKO_CLI_LATEST_URL: &str = "https://registry.npmjs.org/tako-cli/latest";

fn now_epoch_str() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".into())
}

pub(crate) fn verify_npm_tarball_digests(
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
        let Some(exp) = raw_int.strip_prefix("sha512-") else {
            return Err(format!("不支持的 tako-cli integrity 算法: {raw_int}"));
        };
        if STANDARD.encode(Sha512::digest(bytes)) != exp.trim() {
            return Err("tako-cli 安装包 SHA-512 (integrity) 校验失败".to_string());
        }
        checked = true;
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

fn sh_single_quote_escape(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn render_tako_cli_windows_cmd(entry_str: &str, js_hint: &str) -> String {
    format!(
        "@echo off\r\nsetlocal\r\nset \"ENTRY={entry_str}\"\r\nset \"JS_RT={js_hint}\"\r\nif not \"%JS_RT%\"==\"\" if exist \"%JS_RT%\" goto :run_rt\r\nif exist \"%~dp0bun.exe\" goto :run_local_bun\r\nbun \"%ENTRY%\" %*\r\nexit /b %ERRORLEVEL%\r\n:run_rt\r\n\"%JS_RT%\" \"%ENTRY%\" %*\r\nexit /b %ERRORLEVEL%\r\n:run_local_bun\r\n\"%~dp0bun.exe\" \"%ENTRY%\" %*\r\nexit /b %ERRORLEVEL%\r\n"
    )
}

#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn render_tako_cli_unix_sh(entry_str: &str, js_hint: &str) -> String {
    let entry_q = sh_single_quote_escape(entry_str);
    let js_q = sh_single_quote_escape(js_hint);
    format!(
        "#!/bin/sh\nset -e\nENTRY={entry_q}\nJS_RT={js_q}\nTAKO_DIR=\"${{TAKO_HOME:-$HOME/.tako}}\"\nif [ -n \"$JS_RT\" ] && [ -x \"$JS_RT\" ]; then\n  exec \"$JS_RT\" \"$ENTRY\" \"$@\"\nfi\nif [ -x \"$TAKO_DIR/bin/bun\" ]; then\n  exec \"$TAKO_DIR/bin/bun\" \"$ENTRY\" \"$@\"\nfi\nif command -v bun >/dev/null 2>&1; then\n  exec bun \"$ENTRY\" \"$@\"\nfi\nexec node \"$ENTRY\" \"$@\"\n"
    )
}

fn write_tako_cli_wrapper(
    paths: &AppPaths,
    entry_js: &Path,
    js_runtime: Option<&Path>,
) -> Result<PathBuf, String> {
    let bin_dir = paths.tako_dir.join("bin");
    fs::create_dir_all(&bin_dir).map_err(|e| format!("创建 ~/.tako/bin 失败: {e}"))?;
    let entry_str = entry_js.to_string_lossy();
    let js_hint = js_runtime
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    #[cfg(windows)]
    {
        let wrapper = bin_dir.join("tako.cmd");
        let body = render_tako_cli_windows_cmd(&entry_str, &js_hint);
        write_atomic(&wrapper, body.as_bytes(), false)?;
        Ok(wrapper)
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let wrapper = bin_dir.join("tako");
        let body = render_tako_cli_unix_sh(&entry_str, &js_hint);
        write_atomic(&wrapper, body.as_bytes(), false)?;
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("设置 ~/.tako/bin/tako 权限失败: {e}"))?;
        Ok(wrapper)
    }
}

pub async fn install_tako_cli_from_registries_with_runtime(
    paths: &AppPaths,
    metadata_urls: &[&str],
    js_runtime_override: Option<&Path>,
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
    let raw_version = meta
        .get("version")
        .and_then(Value::as_str)
        .ok_or("tako-cli 元数据缺少 version")?;
    let version = validate_safe_single_segment("tako-cli 版本号", raw_version)?;
    let dist = meta.get("dist").ok_or("tako-cli 元数据缺少 dist")?;
    let tarball = dist
        .get("tarball")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("tako-cli 元数据缺少 dist.tarball")?;
    if !paths.is_test && !tarball.starts_with("https://") {
        return Err(format!("拒绝非 HTTPS 的 tako-cli 安装包地址: {tarball}"));
    }
    let resp = client.get(tarball).send().await.map_err(|e| format!("下载失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("下载 tako-cli 返回 HTTP {}", resp.status()));
    }
    let tgz = resp.bytes().await.map_err(|e| format!("读取安装包失败: {e}"))?;
    verify_npm_tarball_digests(
        &tgz,
        dist.get("shasum").and_then(Value::as_str),
        dist.get("integrity").and_then(Value::as_str),
    )?;
    let ver_dir = module_versions_dir(paths, "tako-cli").join(version);
    unpack_npm_tarball_atomically(&tgz, &ver_dir)?;
    activate_module_version(paths, "tako-cli", version, &sha256_hex(&tgz))?;
    let js = if let Some(ov) = js_runtime_override {
        Some(ov.to_path_buf())
    } else if paths.is_test {
        resolve_bun_runtime_sync(paths).or_else(|| resolve_js_runtime_sync(paths))
    } else {
        Some(ensure_bun_runtime_on_demand(paths).await?)
    };
    write_tako_cli_wrapper(paths, &ver_dir.join("dist").join("index.js"), js.as_deref())
}

pub async fn install_tako_cli_from_registries(
    paths: &AppPaths,
    metadata_urls: &[&str],
) -> Result<PathBuf, String> {
    install_tako_cli_from_registries_with_runtime(paths, metadata_urls, None).await
}

pub async fn ensure_tako_cli_on_demand(paths: &AppPaths) -> Result<PathBuf, String> {
    if let Some(existing) = crate::cli_tools::find_tako_cli_binary(paths) {
        return Ok(existing);
    }
    install_tako_cli_from_registries(
        paths,
        &[NPMMIRROR_TAKO_CLI_LATEST_URL, NPMJS_TAKO_CLI_LATEST_URL],
    )
    .await
}

pub fn install_or_upgrade_tako_cli_pack_sync(paths: &AppPaths) -> Result<PathBuf, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("初始化模块运行时失败: {e}"))?;
    rt.block_on(install_tako_cli_from_registries(
        paths,
        &[NPMMIRROR_TAKO_CLI_LATEST_URL, NPMJS_TAKO_CLI_LATEST_URL],
    ))
}
