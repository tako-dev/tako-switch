use crate::adapters::claude::ClaudeAdapter;
use crate::adapters::claude_i18n::{read_embedded_claude_code_spec, EmbeddedClaudeCodeSpec};
use crate::adapters::{AppMode, DesktopAppAdapter};
use crate::agy_proxy::{CLAUDE_CODE_MIRROR_BASE_URL, CLAUDE_CODE_UPSTREAM_BASE_URL};
use crate::config::{read_switch_state, write_atomic, AppPaths};
use futures_util::StreamExt;
use reqwest::Client;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaudeCodeSeedOutcome {
    AlreadyReady { version: String, path: PathBuf },
    Seeded { version: String, path: PathBuf },
    InProgress { version: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaudeCodeSeedSummary {
    Ready { version: String },
    Seeding { version: String },
    Pending { version: String },
}

fn active_seeds() -> &'static Mutex<HashSet<String>> {
    static LOCK: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(HashSet::new()))
}

struct SeedFlightGuard {
    key: String,
}

impl SeedFlightGuard {
    fn try_acquire(key: String) -> Option<Self> {
        let mut set = active_seeds().lock().unwrap_or_else(|e| e.into_inner());
        if set.contains(&key) {
            return None;
        }
        set.insert(key.clone());
        Some(Self { key })
    }
}

impl Drop for SeedFlightGuard {
    fn drop(&mut self) {
        let mut set = active_seeds().lock().unwrap_or_else(|e| e.into_inner());
        set.remove(&self.key);
    }
}

fn seed_flight_key(paths: &AppPaths, spec: &EmbeddedClaudeCodeSpec) -> String {
    format!(
        "{}|{}|{}",
        paths.claude_3p_dir.display(),
        spec.version,
        spec.checksum
    )
}

pub fn claude_code_storage_dir(paths: &AppPaths) -> PathBuf {
    paths.claude_3p_dir.join("claude-code")
}

/// Matches Claude Desktop's `imr(storageDir, version, checksum)`:
/// `<Claude-3p>/claude-code/<version>/<first12LowerHexOfChecksum>`.
pub fn claude_code_install_dir(
    paths: &AppPaths,
    spec: &EmbeddedClaudeCodeSpec,
) -> Option<PathBuf> {
    let v = &spec.version;
    if v.is_empty()
        || v == "."
        || v.contains('/')
        || v.contains('\\')
        || v.contains("..")
        || spec.checksum.len() != 64
        || !spec.checksum.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let short_hash = spec.checksum[..12].to_ascii_lowercase();
    Some(claude_code_storage_dir(paths).join(v).join(short_hash))
}

pub fn claude_code_binary_path(
    paths: &AppPaths,
    spec: &EmbeddedClaudeCodeSpec,
) -> Option<PathBuf> {
    Some(claude_code_install_dir(paths, spec)?.join(&spec.binary_rel_path))
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn is_payload_complete(install_dir: &Path, binary_path: &Path) -> bool {
    let payload_path = install_dir.join(".payload");
    let Ok(raw) = fs::read_to_string(&payload_path) else {
        return true;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return true;
    };
    let Some(expected_size) = val.get("size").and_then(|v| v.as_u64()) else {
        return true;
    };
    fs::metadata(binary_path)
        .map(|m| m.len() >= expected_size)
        .unwrap_or(false)
}

/// Returns true when the exact embedded Claude Code binary expected by the installed
/// Claude Desktop is already cached and verified inside `<Claude-3p>/claude-code/`.
pub fn is_claude_code_seeded(paths: &AppPaths, spec: &EmbeddedClaudeCodeSpec) -> bool {
    let Some(install_dir) = claude_code_install_dir(paths, spec) else {
        return false;
    };
    let binary_path = install_dir.join(&spec.binary_rel_path);
    if !is_executable_file(&binary_path) {
        return false;
    }
    let Ok(marker) = fs::read_to_string(install_dir.join(".verified")) else {
        return false;
    };
    if !marker.trim().eq_ignore_ascii_case(&spec.checksum) {
        return false;
    }
    is_payload_complete(&install_dir, &binary_path)
}

pub fn inspect_claude_code_seed_status(paths: &AppPaths) -> Option<ClaudeCodeSeedSummary> {
    let spec = read_embedded_claude_code_spec(paths)?;
    if is_claude_code_seeded(paths, &spec) {
        return Some(ClaudeCodeSeedSummary::Ready {
            version: spec.version,
        });
    }
    let key = seed_flight_key(paths, &spec);
    let in_flight = active_seeds()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&key);
    if in_flight {
        Some(ClaudeCodeSeedSummary::Seeding {
            version: spec.version,
        })
    } else {
        Some(ClaudeCodeSeedSummary::Pending {
            version: spec.version,
        })
    }
}

const MAX_CLAUDE_CODE_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;

async fn download_and_verify_zst(
    client: &Client,
    url: &str,
    dest_path: &Path,
    expected_sha256: &str,
    expected_size: u64,
) -> Result<(), String> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("请求 {url} 失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("下载 {url} 返回 HTTP {}", resp.status().as_u16()));
    }

    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建临时目录 {} 失败: {e}", parent.display()))?;
    }
    let max_bytes = if expected_size > 0 {
        expected_size
    } else {
        MAX_CLAUDE_CODE_ARCHIVE_BYTES
    };
    let mut file = File::create(dest_path)
        .map_err(|e| format!("创建临时文件 {} 失败: {e}", dest_path.display()))?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = fs::remove_file(dest_path);
                return Err(format!("读取下载流失败 ({url}): {e}"));
            }
        };
        let next_total = downloaded.saturating_add(chunk.len() as u64);
        if next_total > max_bytes {
            drop(file);
            let _ = fs::remove_file(dest_path);
            return Err(format!(
                "下载体积超出上限 ({url}): 已接收 {next_total}B, 上限 {max_bytes}B"
            ));
        }
        if let Err(e) = file.write_all(&chunk) {
            drop(file);
            let _ = fs::remove_file(dest_path);
            return Err(format!("写入临时文件失败: {e}"));
        }
        hasher.update(&chunk);
        downloaded = next_total;
    }
    if let Err(e) = file.flush() {
        drop(file);
        let _ = fs::remove_file(dest_path);
        return Err(format!("刷盘临时文件失败: {e}"));
    }
    drop(file);

    let actual_sha = hex::encode(hasher.finalize());
    if !actual_sha.eq_ignore_ascii_case(expected_sha256) {
        let _ = fs::remove_file(dest_path);
        return Err(format!(
            "SHA-256 校验失败 ({url}): 期望 {expected_sha256}, 实际 {actual_sha}"
        ));
    }
    if expected_size > 0 && downloaded != expected_size {
        let _ = fs::remove_file(dest_path);
        return Err(format!(
            "文件体积校验失败 ({url}): 期望 {expected_size}B, 实际 {downloaded}B"
        ));
    }
    Ok(())
}

fn decompress_single_binary_zst(
    zst_path: &Path,
    stage_dir: &Path,
    binary_rel_path: &str,
) -> Result<(String, u64), String> {
    let dest_bin = stage_dir.join(binary_rel_path);
    if let Some(parent) = dest_bin.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建二进制目录 {} 失败: {e}", parent.display()))?;
    }
    let input = File::open(zst_path)
        .map_err(|e| format!("打开压缩包 {} 失败: {e}", zst_path.display()))?;
    let mut decoder = ruzstd::StreamingDecoder::new(io::BufReader::new(input))
        .map_err(|e| format!("初始化 zstd 解压器失败: {e}"))?;
    let mut out = File::create(&dest_bin)
        .map_err(|e| format!("创建目标二进制 {} 失败: {e}", dest_bin.display()))?;

    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = decoder
            .read(&mut buf)
            .map_err(|e| format!("解压 zstd 二进制失败: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])
            .map_err(|e| format!("写入解压二进制失败: {e}"))?;
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    out.flush()
        .map_err(|e| format!("刷盘解压二进制失败: {e}"))?;
    drop(out);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dest_bin, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("设置执行权限失败: {e}"))?;
    }

    Ok((hex::encode(hasher.finalize()), total))
}

#[cfg(unix)]
fn extract_bundle_tar_zst(
    zst_path: &Path,
    stage_dir: &Path,
    binary_rel_path: &str,
) -> Result<(), String> {
    use std::process::{Command, Stdio};

    let input = File::open(zst_path)
        .map_err(|e| format!("打开 bundle 压缩包 {} 失败: {e}", zst_path.display()))?;
    let mut decoder = ruzstd::StreamingDecoder::new(io::BufReader::new(input))
        .map_err(|e| format!("初始化 bundle zstd 解压器失败: {e}"))?;

    let mut child = Command::new("tar")
        .arg("-xf")
        .arg("-")
        .arg("-C")
        .arg(stage_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("启动 tar 解包失败: {e}"))?;

    let copy_res = {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "获取 tar 标准输入失败".to_string())?;
        io::copy(&mut decoder, &mut stdin).and_then(|_| stdin.flush())
    };
    let output = child
        .wait_with_output()
        .map_err(|e| format!("等待 tar 解包进程失败: {e}"))?;
    if let Err(e) = copy_res {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("向 tar 写入解压流失败: {e} ({stderr})"));
    }
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("tar 解包 Claude Code bundle 失败: {stderr}"));
    }

    let bin_path = stage_dir.join(binary_rel_path);
    if !is_executable_file(&bin_path) {
        return Err(format!(
            "解包后的 Claude Code bundle 缺少可执行入口: {}",
            bin_path.display()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn extract_bundle_tar_zst(
    _zst_path: &Path,
    _stage_dir: &Path,
    _binary_rel_path: &str,
) -> Result<(), String> {
    Err("非 Unix 平台不支持 tar.zst bundle 解包".to_string())
}

fn extract_verified_zst_to_install_dir(
    zst_path: &Path,
    install_dir: &Path,
    spec: &EmbeddedClaudeCodeSpec,
) -> Result<PathBuf, String> {
    let version_dir = install_dir
        .parent()
        .ok_or_else(|| "无法计算 Claude Code 版本目录".to_string())?;
    fs::create_dir_all(version_dir)
        .map_err(|e| format!("创建 {} 失败: {e}", version_dir.display()))?;

    let short_hash = &spec.checksum[..12].to_ascii_lowercase();
    let stage_dir = version_dir.join(format!(".tako-extract-{short_hash}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&stage_dir);
    fs::create_dir_all(&stage_dir)
        .map_err(|e| format!("创建临时解包目录 {} 失败: {e}", stage_dir.display()))?;

    let unpack_res: Result<(), String> = if spec.use_bundle {
        extract_bundle_tar_zst(zst_path, &stage_dir, &spec.binary_rel_path)
    } else {
        let (payload_sha, payload_size) =
            decompress_single_binary_zst(zst_path, &stage_dir, &spec.binary_rel_path)?;
        let payload_bytes = serde_json::to_vec(&json!({
            "sha256": payload_sha,
            "size": payload_size,
        }))
        .map_err(|e| format!("序列化 .payload 失败: {e}"))?;
        write_atomic(&stage_dir.join(".payload"), &payload_bytes, false)
    };
    if let Err(err) = unpack_res {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(err);
    }

    // Write `.verified` into `stage_dir` before renaming so publication is a single atomic rename.
    if let Err(err) = write_atomic(
        &stage_dir.join(".verified"),
        spec.checksum.to_ascii_lowercase().as_bytes(),
        false,
    ) {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(err);
    }

    if install_dir.exists() {
        let verified_ok = fs::read_to_string(install_dir.join(".verified"))
            .map(|m| m.trim().eq_ignore_ascii_case(&spec.checksum))
            .unwrap_or(false);
        let live_bin = install_dir.join(&spec.binary_rel_path);
        if verified_ok && is_executable_file(&live_bin) && is_payload_complete(install_dir, &live_bin)
        {
            let _ = fs::remove_dir_all(&stage_dir);
            return Ok(live_bin);
        }
        let _ = fs::remove_dir_all(install_dir);
    }
    if let Err(err) = fs::rename(&stage_dir, install_dir) {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(format!(
            "落盘 Claude Code 缓存目录 {} 失败: {err}",
            install_dir.display()
        ));
    }

    Ok(install_dir.join(&spec.binary_rel_path))
}

/// Pre-seeds Claude Desktop 3P's own `<Claude-3p>/claude-code/<version>/<hash12>/` cache
/// from China CDN (`dl.lven.asia`, with official upstream fallback). Because Claude Desktop's
/// `prepareForTarget()` short-circuits on `binaryExistsForTarget()` before making any network
/// call, this makes Code mode work out of the box in China without VPN — even when Chinese UI
/// patching is disabled, deferred, or blocked on read-only Windows MSIX installs.
pub async fn seed_claude_code_for_spec(
    paths: &AppPaths,
    spec: &EmbeddedClaudeCodeSpec,
    mirror_base_override: Option<&str>,
    upstream_base_override: Option<&str>,
) -> Result<ClaudeCodeSeedOutcome, String> {
    let install_dir = claude_code_install_dir(paths, spec)
        .ok_or_else(|| "无效的 Claude Code 版本或校验和".to_string())?;
    let binary_path = install_dir.join(&spec.binary_rel_path);
    if is_claude_code_seeded(paths, spec) {
        return Ok(ClaudeCodeSeedOutcome::AlreadyReady {
            version: spec.version.clone(),
            path: binary_path,
        });
    }

    let Some(_flight) = SeedFlightGuard::try_acquire(seed_flight_key(paths, spec)) else {
        return Ok(ClaudeCodeSeedOutcome::InProgress {
            version: spec.version.clone(),
        });
    };

    // Re-check after acquiring the single-flight lock.
    if is_claude_code_seeded(paths, spec) {
        return Ok(ClaudeCodeSeedOutcome::AlreadyReady {
            version: spec.version.clone(),
            path: binary_path,
        });
    }

    let switch_state = read_switch_state(paths);
    let mirror_base = mirror_base_override
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::env::var("TAKO_CLAUDE_CODE_MIRROR_URL")
                .ok()
                .map(|s| s.trim().trim_end_matches('/').to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| CLAUDE_CODE_MIRROR_BASE_URL.to_string());

    let upstream_base = upstream_base_override
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::env::var("TAKO_CLAUDE_CODE_UPSTREAM_URL")
                .ok()
                .map(|s| s.trim().trim_end_matches('/').to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| {
            let trimmed = spec.base_url.trim().trim_end_matches('/');
            if trimmed.is_empty() {
                CLAUDE_CODE_UPSTREAM_BASE_URL.to_string()
            } else {
                trimmed.to_string()
            }
        });

    let rel_path = format!(
        "{}/{}/{}",
        spec.version, spec.platform, spec.archive_filename
    );
    let mirror_url = format!("{mirror_base}/{rel_path}");
    let upstream_url = format!("{upstream_base}/{rel_path}");

    let mut mirror_builder = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(120));
    if crate::network::resolve_bypass_for_state(paths, &switch_state).await {
        mirror_builder = mirror_builder.no_proxy();
    }
    let mirror_client = mirror_builder
        .build()
        .map_err(|e| format!("创建镜像 HTTP 客户端失败: {e}"))?;
    let upstream_client = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| format!("创建上游 HTTP 客户端失败: {e}"))?;

    let version_dir = claude_code_storage_dir(paths).join(&spec.version);
    let short_hash = &spec.checksum[..12].to_ascii_lowercase();
    let temp_zst = version_dir.join(format!(".tako-seed-{short_hash}-{}.zst.tmp", std::process::id()));

    let dl_res = download_and_verify_zst(
        &mirror_client,
        &mirror_url,
        &temp_zst,
        &spec.checksum,
        spec.size,
    )
    .await;
    if let Err(mirror_err) = dl_res {
        if let Err(up_err) = download_and_verify_zst(
            &upstream_client,
            &upstream_url,
            &temp_zst,
            &spec.checksum,
            spec.size,
        )
        .await
        {
            let _ = fs::remove_file(&temp_zst);
            return Err(format!(
                "预置 Claude Code {} 失败（镜像: {mirror_err}; 上游: {up_err}）",
                spec.version
            ));
        }
    }

    let zst_for_extract = temp_zst.clone();
    let install_dir_for_extract = install_dir.clone();
    let spec_for_extract = spec.clone();
    let extract_res = tokio::task::spawn_blocking(move || {
        let res = extract_verified_zst_to_install_dir(
            &zst_for_extract,
            &install_dir_for_extract,
            &spec_for_extract,
        );
        let _ = fs::remove_file(&zst_for_extract);
        res
    })
    .await
    .map_err(|e| format!("解压 Claude Code 任务异常中止: {e}"))?;

    let landed_path = extract_res?;
    Ok(ClaudeCodeSeedOutcome::Seeded {
        version: spec.version.clone(),
        path: landed_path,
    })
}

/// Non-blocking background pre-seeding trigger for Claude Desktop 3P mode.
pub fn spawn_background_claude_code_seed(paths: AppPaths, app: Option<AppHandle>) {
    if paths.is_test {
        return;
    }
    tauri::async_runtime::spawn(async move {
        if ClaudeAdapter.read_mode(&paths) != AppMode::Tako {
            return;
        }
        let paths_for_read = paths.clone();
        let spec = tokio::task::spawn_blocking(move || read_embedded_claude_code_spec(&paths_for_read))
            .await
            .ok()
            .flatten();
        let Some(spec) = spec else {
            return;
        };
        match seed_claude_code_for_spec(&paths, &spec, None, None).await {
            Ok(ClaudeCodeSeedOutcome::Seeded { .. }) => {
                if let Some(handle) = app {
                    let _ = handle.emit("state-changed", ());
                }
            }
            Ok(ClaudeCodeSeedOutcome::AlreadyReady { .. } | ClaudeCodeSeedOutcome::InProgress { .. }) => {}
            Err(err) => {
                eprintln!("tako-switch claude-code background pre-seed skipped: {err}");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::Full;
    use hyper::body::{Bytes, Incoming};
    use hyper::server::conn::http1;
    use hyper::service::service_fn;
    use hyper::{Request, Response, StatusCode};
    use hyper_util::rt::TokioIo;
    use std::convert::Infallible;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::net::TcpListener;

    /// Wraps raw bytes (< 128 KiB) in a valid RFC 8878 Zstd frame using a Raw Block
    /// so `ruzstd::StreamingDecoder` decompresses it verbatim with zero extra crates.
    fn encode_zstd_raw_frame(payload: &[u8]) -> Vec<u8> {
        assert!(payload.len() < 128 * 1024);
        let mut out = Vec::with_capacity(12 + payload.len());
        // Zstd magic number
        out.extend_from_slice(&[0x28, 0xB5, 0x2F, 0xFD]);
        // FHD: FCS_Field_Size=2 (4-byte FCS, bits 7..6 = 0b10), Single_Segment=1 (bit 5 = 1) => 0xA0
        out.push(0xA0);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        // Block_Header (24-bit LE): Last_Block=1, Block_Type=0 (Raw), Block_Size=payload.len()
        let bh: u32 = ((payload.len() as u32) << 3) | 0x01;
        out.push((bh & 0xFF) as u8);
        out.push(((bh >> 8) & 0xFF) as u8);
        out.push(((bh >> 16) & 0xFF) as u8);
        out.extend_from_slice(payload);
        out
    }

    #[tokio::test]
    async fn seeds_windows_binary_from_china_mirror_and_skips_when_already_verified() {
        let raw_exe = b"MZ-mock-claude-code-2.1.354-binary-payload";
        let zst_bytes = encode_zstd_raw_frame(raw_exe);
        let zst_sha = hex::encode(Sha256::digest(&zst_bytes));
        let raw_sha = hex::encode(Sha256::digest(raw_exe));

        let mirror_hits = Arc::new(AtomicUsize::new(0));
        let upstream_hits = Arc::new(AtomicUsize::new(0));
        let m_hits = mirror_hits.clone();
        let u_hits = upstream_hits.clone();
        let zst_clone = zst_bytes.clone();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let m_hits = m_hits.clone();
                let u_hits = u_hits.clone();
                let body = zst_clone.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let m_hits = m_hits.clone();
                        let u_hits = u_hits.clone();
                        let body = body.clone();
                        async move {
                            let path = req.uri().path();
                            let resp = if path == "/mirror/2.1.354/win32-x64/claude.exe.zst" {
                                m_hits.fetch_add(1, Ordering::SeqCst);
                                Response::builder()
                                    .status(StatusCode::OK)
                                    .body(Full::new(Bytes::from(body)))
                                    .unwrap()
                            } else {
                                u_hits.fetch_add(1, Ordering::SeqCst);
                                Response::builder()
                                    .status(StatusCode::NOT_FOUND)
                                    .body(Full::new(Bytes::from_static(b"not found")))
                                    .unwrap()
                            };
                            Ok::<_, Infallible>(resp)
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let spec = EmbeddedClaudeCodeSpec {
            version: "2.1.354".to_string(),
            base_url: format!("http://{addr}/upstream"),
            platform: "win32-x64".to_string(),
            use_bundle: false,
            checksum: zst_sha.clone(),
            size: zst_bytes.len() as u64,
            archive_filename: "claude.exe.zst".to_string(),
            binary_rel_path: "claude.exe".to_string(),
        };

        assert!(!is_claude_code_seeded(&paths, &spec));

        let mirror_base = format!("http://{addr}/mirror");
        let upstream_base = format!("http://{addr}/upstream");
        let first = seed_claude_code_for_spec(&paths, &spec, Some(&mirror_base), Some(&upstream_base))
            .await
            .unwrap();
        let expected_dir = paths
            .claude_3p_dir
            .join("claude-code")
            .join("2.1.354")
            .join(&zst_sha[..12]);
        let expected_bin = expected_dir.join("claude.exe");
        assert_eq!(
            first,
            ClaudeCodeSeedOutcome::Seeded {
                version: "2.1.354".to_string(),
                path: expected_bin.clone(),
            }
        );
        assert_eq!(fs::read(&expected_bin).unwrap(), raw_exe);
        assert_eq!(
            fs::read_to_string(expected_dir.join(".verified")).unwrap(),
            zst_sha
        );
        let payload_json: serde_json::Value =
            serde_json::from_slice(&fs::read(expected_dir.join(".payload")).unwrap()).unwrap();
        assert_eq!(payload_json["sha256"], raw_sha);
        assert_eq!(payload_json["size"], raw_exe.len() as u64);
        assert!(is_claude_code_seeded(&paths, &spec));
        assert_eq!(mirror_hits.load(Ordering::SeqCst), 1);
        assert_eq!(upstream_hits.load(Ordering::SeqCst), 0);

        // Second call short-circuits immediately without hitting HTTP again.
        let second = seed_claude_code_for_spec(&paths, &spec, Some(&mirror_base), Some(&upstream_base))
            .await
            .unwrap();
        assert_eq!(
            second,
            ClaudeCodeSeedOutcome::AlreadyReady {
                version: "2.1.354".to_string(),
                path: expected_bin,
            }
        );
        assert_eq!(mirror_hits.load(Ordering::SeqCst), 1);

        // Tampered checksum is rejected and never writes `.verified`.
        let bad_spec = EmbeddedClaudeCodeSpec {
            checksum: "0".repeat(64),
            ..spec
        };
        let err = seed_claude_code_for_spec(&paths, &bad_spec, Some(&mirror_base), Some(&upstream_base))
            .await
            .unwrap_err();
        assert!(err.contains("SHA-256"), "unexpected error: {err}");
        assert!(!is_claude_code_seeded(&paths, &bad_spec));

        server.abort();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn seeds_macos_bundle_tar_zst_and_writes_verified_marker() {
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;

        let src_tmp = tempfile::TempDir::new().unwrap();
        let macos_dir = src_tmp
            .path()
            .join("claude.app")
            .join("Contents")
            .join("MacOS");
        fs::create_dir_all(&macos_dir).unwrap();
        let bin_file = macos_dir.join("claude");
        fs::write(&bin_file, b"#!/bin/sh\necho claude-2.1.354\n").unwrap();
        fs::set_permissions(&bin_file, fs::Permissions::from_mode(0o755)).unwrap();

        let tar_out = Command::new("tar")
            .arg("-cf")
            .arg("-")
            .arg("-C")
            .arg(src_tmp.path())
            .arg("claude.app")
            .output()
            .unwrap();
        assert!(tar_out.status.success());

        let zst_bytes = encode_zstd_raw_frame(&tar_out.stdout);
        let zst_sha = hex::encode(Sha256::digest(&zst_bytes));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let body_bytes = zst_bytes.clone();
        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let body = body_bytes.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let body = body.clone();
                        async move {
                            let resp = if req.uri().path()
                                == "/mirror/2.1.354/darwin-arm64/claude.app.tar.zst"
                            {
                                Response::builder()
                                    .status(StatusCode::OK)
                                    .body(Full::new(Bytes::from(body)))
                                    .unwrap()
                            } else {
                                Response::builder()
                                    .status(StatusCode::NOT_FOUND)
                                    .body(Full::new(Bytes::from_static(b"404")))
                                    .unwrap()
                            };
                            Ok::<_, Infallible>(resp)
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let spec = EmbeddedClaudeCodeSpec {
            version: "2.1.354".to_string(),
            base_url: format!("http://{addr}/upstream"),
            platform: "darwin-arm64".to_string(),
            use_bundle: true,
            checksum: zst_sha.clone(),
            size: zst_bytes.len() as u64,
            archive_filename: "claude.app.tar.zst".to_string(),
            binary_rel_path: "claude.app/Contents/MacOS/claude".to_string(),
        };

        let mirror_base = format!("http://{addr}/mirror");
        let upstream_base = format!("http://{addr}/upstream");
        let out = seed_claude_code_for_spec(&paths, &spec, Some(&mirror_base), Some(&upstream_base))
            .await
            .unwrap();
        let expected_bin = paths
            .claude_3p_dir
            .join("claude-code")
            .join("2.1.354")
            .join(&zst_sha[..12])
            .join("claude.app/Contents/MacOS/claude");
        assert_eq!(
            out,
            ClaudeCodeSeedOutcome::Seeded {
                version: "2.1.354".to_string(),
                path: expected_bin.clone(),
            }
        );
        assert!(is_claude_code_seeded(&paths, &spec));
        assert!(is_executable_file(&expected_bin));

        server.abort();
    }

    #[tokio::test]
    async fn falls_back_to_rc_upstream_when_mirror_returns_404_and_detects_corrupt_payload() {
        let raw_exe = b"MZ-upstream-rc-fallback-payload";
        let zst_bytes = encode_zstd_raw_frame(raw_exe);
        let zst_sha = hex::encode(Sha256::digest(&zst_bytes));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let body_bytes = zst_bytes.clone();
        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let body = body_bytes.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let body = body.clone();
                        async move {
                            let resp = if req.uri().path()
                                == "/upstream/rc/953b9dcc/2.1.355/win32-x64/claude.exe.zst"
                            {
                                Response::builder()
                                    .status(StatusCode::OK)
                                    .body(Full::new(Bytes::from(body)))
                                    .unwrap()
                            } else {
                                Response::builder()
                                    .status(StatusCode::NOT_FOUND)
                                    .body(Full::new(Bytes::from_static(b"404")))
                                    .unwrap()
                            };
                            Ok::<_, Infallible>(resp)
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let spec = EmbeddedClaudeCodeSpec {
            version: "2.1.355".to_string(),
            base_url: format!("http://{addr}/upstream/rc/953b9dcc"),
            platform: "win32-x64".to_string(),
            use_bundle: false,
            checksum: zst_sha.clone(),
            size: zst_bytes.len() as u64,
            archive_filename: "claude.exe.zst".to_string(),
            binary_rel_path: "claude.exe".to_string(),
        };

        let mirror_base = format!("http://{addr}/mirror");
        let out = seed_claude_code_for_spec(&paths, &spec, Some(&mirror_base), None)
            .await
            .unwrap();
        let install_dir = claude_code_install_dir(&paths, &spec).unwrap();
        assert_eq!(
            out,
            ClaudeCodeSeedOutcome::Seeded {
                version: "2.1.355".to_string(),
                path: install_dir.join("claude.exe"),
            }
        );
        assert!(is_claude_code_seeded(&paths, &spec));

        // Truncated binary violates `.payload` size check -> must report not seeded
        fs::write(install_dir.join("claude.exe"), b"short").unwrap();
        assert!(!is_claude_code_seeded(&paths, &spec));

        // Missing `.verified` marker -> must report not seeded
        fs::write(install_dir.join("claude.exe"), raw_exe).unwrap();
        fs::remove_file(install_dir.join(".verified")).unwrap();
        assert!(!is_claude_code_seeded(&paths, &spec));

        server.abort();
    }

    #[tokio::test]
    async fn rejects_path_traversal_version_and_aborts_oversized_download_stream() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let valid_sha = "a".repeat(64);
        let mk_spec = |ver: &str| EmbeddedClaudeCodeSpec {
            version: ver.to_string(),
            base_url: "http://127.0.0.1:1/upstream".to_string(),
            platform: "win32-x64".to_string(),
            use_bundle: false,
            checksum: valid_sha.clone(),
            size: 32,
            archive_filename: "claude.exe.zst".to_string(),
            binary_rel_path: "claude.exe".to_string(),
        };

        for bad_ver in ["", ".", "..", "../evil", "2.1.354/sub", r"2.1.354\sub"] {
            assert!(
                claude_code_install_dir(&paths, &mk_spec(bad_ver)).is_none(),
                "version {bad_ver:?} must be rejected"
            );
        }
        assert!(claude_code_install_dir(&paths, &mk_spec("2.1.354")).is_some());

        // Oversized stream from a misbehaving proxy must abort before checksum/extract and clean temp file.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |_req: Request<Incoming>| async move {
                        let oversized = vec![b'X'; 4096];
                        Ok::<_, Infallible>(
                            Response::builder()
                                .status(StatusCode::OK)
                                .body(Full::new(Bytes::from(oversized)))
                                .unwrap(),
                        )
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let spec = EmbeddedClaudeCodeSpec {
            base_url: format!("http://{addr}/upstream"),
            ..mk_spec("2.1.356")
        };
        let mirror_base = format!("http://{addr}/mirror");
        let err = seed_claude_code_for_spec(&paths, &spec, Some(&mirror_base), None)
            .await
            .unwrap_err();
        assert!(err.contains("体积超出上限"), "unexpected error: {err}");
        assert!(!is_claude_code_seeded(&paths, &spec));
        let version_dir = claude_code_storage_dir(&paths).join("2.1.356");
        if version_dir.exists() {
            let leftovers: Vec<_> = fs::read_dir(&version_dir)
                .unwrap()
                .flatten()
                .collect();
            assert!(leftovers.is_empty(), "temp file leaked: {leftovers:?}");
        }

        server.abort();
    }
}
