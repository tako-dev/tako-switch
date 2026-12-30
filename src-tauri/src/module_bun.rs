use crate::config::{apply_proxy_policy, read_switch_state, write_atomic, AppPaths};
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

pub const BUN_PINNED_VERSION: &str = "1.2.5";
pub const NPMMIRROR_BUN_RELEASE_BASE_URL: &str =
    "https://registry.npmmirror.com/-/binary/bun/bun-v1.2.5";
pub const GITHUB_BUN_RELEASE_BASE_URL: &str =
    "https://github.com/oven-sh/bun/releases/download/bun-v1.2.5";

pub fn bun_binary_name() -> &'static str {
    if cfg!(windows) {
        "bun.exe"
    } else {
        "bun"
    }
}

pub fn managed_bun_path(paths: &AppPaths) -> PathBuf {
    paths.tako_dir.join("bin").join(bun_binary_name())
}

pub fn resolve_bun_runtime_sync(paths: &AppPaths) -> Option<PathBuf> {
    let managed = managed_bun_path(paths);
    if managed.is_file() {
        return Some(managed);
    }
    crate::cli_tools::find_cli_binary(paths, &["bun"])
}

pub fn bun_archive_name_for_platform(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("macos", "aarch64") => Some("bun-darwin-aarch64.zip"),
        ("macos", "x86_64") => Some("bun-darwin-x64.zip"),
        ("windows", "x86_64" | "aarch64") => Some("bun-windows-x64.zip"),
        ("linux", "x86_64") => Some("bun-linux-x64.zip"),
        ("linux", "aarch64") => Some("bun-linux-aarch64.zip"),
        _ => None,
    }
}

pub fn parse_shasums256_for_asset(shasums_text: &str, archive_name: &str) -> Option<String> {
    for line in shasums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(raw_name) = parts.next() else { continue };
        let clean_name = raw_name.trim_start_matches('*').trim_start_matches("./");
        if clean_name == archive_name
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn extract_bun_from_zip_atomically(zip_bytes: &[u8], dst_bin: &Path) -> Result<PathBuf, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| format!("解析 Bun ZIP 安装包失败: {e}"))?;
    let expected_name = bun_binary_name();
    let mut found_bytes: Option<Vec<u8>> = None;

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| format!("读取 Bun ZIP 条目失败: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let Some(enclosed) = entry.enclosed_name() else {
            continue;
        };
        if enclosed
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            continue;
        }
        let file_name = enclosed.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if file_name == expected_name || file_name == "bun" || file_name == "bun.exe" {
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .map_err(|e| format!("解压 Bun 可执行文件失败: {e}"))?;
            if !buf.is_empty() {
                found_bytes = Some(buf);
                break;
            }
        }
    }

    let bin_bytes = found_bytes
        .ok_or_else(|| format!("Bun ZIP 安装包内未找到可执行文件 {expected_name}"))?;
    write_atomic(dst_bin, &bin_bytes, false)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dst_bin, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("设置 {} 权限失败: {e}", dst_bin.display()))?;
    }
    Ok(dst_bin.to_path_buf())
}

pub async fn install_bun_from_bases(
    paths: &AppPaths,
    base_urls: &[&str],
    archive_name: &str,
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
            .timeout(Duration::from_secs(180)),
        bypass,
    )
    .build()
    .map_err(|e| format!("初始化 Bun 下载客户端失败: {e}"))?;

    let mut last_err = "无可用 Bun 下载源".to_string();
    for &raw_base in base_urls {
        let base = raw_base.trim().trim_end_matches('/');
        if base.is_empty() {
            continue;
        }
        if !paths.is_test && !base.starts_with("https://") {
            last_err = format!("拒绝非 HTTPS Bun 下载源: {base}");
            continue;
        }
        let sums_url = format!("{base}/SHASUMS256.txt");
        let sums_text = match client.get(&sums_url).send().await {
            Ok(r) if r.status().is_success() => match r.text().await {
                Ok(t) => t,
                Err(e) => {
                    last_err = format!("读取 Bun SHASUMS256.txt 失败 ({sums_url}): {e}");
                    continue;
                }
            },
            Ok(r) => {
                last_err = format!("Bun 校验源 HTTP {} ({sums_url})", r.status());
                continue;
            }
            Err(e) => {
                last_err = format!("连接 Bun 校验源失败 ({sums_url}): {e}");
                continue;
            }
        };
        let Some(expected_sha) = parse_shasums256_for_asset(&sums_text, archive_name) else {
            last_err = format!("SHASUMS256.txt 缺少 {archive_name} 校验项 ({sums_url})");
            continue;
        };

        let zip_url = format!("{base}/{archive_name}");
        let zip_bytes = match client.get(&zip_url).send().await {
            Ok(r) if r.status().is_success() => match r.bytes().await {
                Ok(b) => b,
                Err(e) => {
                    last_err = format!("读取 Bun 压缩包失败 ({zip_url}): {e}");
                    continue;
                }
            },
            Ok(r) => {
                last_err = format!("下载 Bun 返回 HTTP {} ({zip_url})", r.status());
                continue;
            }
            Err(e) => {
                last_err = format!("下载 Bun 失败 ({zip_url}): {e}");
                continue;
            }
        };
        if let Err(err) = super::verify_sha256_hex(&zip_bytes, &expected_sha) {
            last_err = format!("Bun SHA-256 校验失败 ({zip_url}): {err}");
            continue;
        }
        return extract_bun_from_zip_atomically(&zip_bytes, &managed_bun_path(paths));
    }
    Err(last_err)
}

pub async fn ensure_bun_runtime_on_demand(paths: &AppPaths) -> Result<PathBuf, String> {
    if let Some(existing) = resolve_bun_runtime_sync(paths) {
        return Ok(existing);
    }
    if paths.is_test {
        return Err("测试模式下未检测到 Bun 运行时".to_string());
    }
    let archive_name = bun_archive_name_for_platform(std::env::consts::OS, std::env::consts::ARCH)
        .ok_or_else(|| {
            format!(
                "当前平台 {}/{} 暂不支持自动安装 Bun v{BUN_PINNED_VERSION}",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        })?;
    install_bun_from_bases(
        paths,
        &[NPMMIRROR_BUN_RELEASE_BASE_URL, GITHUB_BUN_RELEASE_BASE_URL],
        archive_name,
    )
    .await
}
