//! L3 Silent Internal Microkernel A/B Hot-Swapper & 10s Boot Self-Check Watchdog.

use crate::config::{read_or_create_device_id, write_atomic, AppPaths};
use crate::module_host::{
    validate_safe_single_segment, verify_sha256_hex, TAKO_OFFICIAL_MINISIGN_PUBKEY,
};
use crate::rollout_telemetry::{
    blacklist_bad_version, compute_device_rollout_bucket, evaluate_rollout_admission,
    is_version_blacklisted, now_unix_ms, record_hotswap_telemetry, HotSwapTelemetryEvent,
    KernelReleaseManifest, RolloutAdmissionDecision,
};
use crate::swap_helper::{perform_atomic_binary_swap, rollback_binary_from_prev, SwapPlan};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const REQUIRED_IDLE_SECS: u64 = 60;
pub const BOOT_SELF_CHECK_TIMEOUT_MS: u64 = 10_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum KernelSlotState {
    Idle {
        active_version: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_verified_version: Option<String>,
    },
    Staged {
        target_version: String,
        staged_path: PathBuf,
        sha256: String,
        staged_at_ms: u64,
    },
    PendingBootVerify {
        from_version: String,
        target_version: String,
        target_exe: PathBuf,
        prev_backup_exe: PathBuf,
        deadline_ms: u64,
        boot_attempts: u32,
    },
    RolledBack {
        failed_version: String,
        restored_version: String,
        reason: String,
        rolled_back_at_ms: u64,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HotSwapIdleSnapshot {
    pub webview_destroyed: bool,
    pub active_switch_tx: usize,
    pub in_flight_gateway_streams: usize,
    pub idle_for_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub enum BootSelfCheckOutcome {
    NoPendingSwap,
    Verified { active_version: String, startup_ms: u64 },
    RolledBack { failed_version: String, restored_version: String, reason: String },
}

pub fn kernel_binary_name() -> &'static str {
    if cfg!(windows) { "tako-switch.exe" } else { "tako-switch" }
}
pub fn kernel_dir(paths: &AppPaths) -> PathBuf { paths.tako_dir.join("kernel") }
pub fn kernel_slot_binary_path(paths: &AppPaths, ver: &str) -> PathBuf {
    kernel_dir(paths).join("slots").join(ver).join(kernel_binary_name())
}
pub fn kernel_prev_binary_path(paths: &AppPaths) -> PathBuf {
    kernel_dir(paths).join("prev").join(kernel_binary_name())
}
pub fn kernel_state_path(paths: &AppPaths) -> PathBuf { kernel_dir(paths).join("state.json") }

pub fn read_kernel_slot_state(paths: &AppPaths) -> Option<KernelSlotState> {
    fs::read_to_string(kernel_state_path(paths)).ok().and_then(|r| serde_json::from_str(&r).ok())
}

pub fn write_kernel_slot_state(paths: &AppPaths, state: &KernelSlotState) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| format!("序列化内核槽位状态失败: {e}"))?;
    write_atomic(&kernel_state_path(paths), &bytes, false)
}

fn decode_pubkey(pubkey_b64: &str) -> Result<PublicKey, String> {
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

fn decode_signature(sig_text: &str) -> Result<Signature, String> {
    let t = sig_text.trim();
    if t.contains('\n') {
        return Signature::decode(t).map_err(|e| format!("解析 Minisign 签名失败: {e}"));
    }
    let bytes = STANDARD.decode(t).map_err(|e| format!("解码 Base64 签名失败: {e}"))?;
    let s = std::str::from_utf8(&bytes).map_err(|e| format!("签名非 UTF-8: {e}"))?;
    Signature::decode(s).map_err(|e| format!("解析 Minisign 签名结构失败: {e}"))
}

fn comment_has_kernel_binding(trusted_comment: &str, version: &str) -> bool {
    let expected = format!("kernel:tako-switch@{version}");
    trusted_comment.split_whitespace().any(|tok| tok == expected)
}

fn emit_telemetry(
    paths: &AppPaths, kind: &str, from: &str, to: &str, startup_ms: Option<u64>, reason: Option<String>,
) {
    let bucket = compute_device_rollout_bucket(&read_or_create_device_id(paths), to);
    let _ = record_hotswap_telemetry(paths, &HotSwapTelemetryEvent {
        event_kind: kind.to_string(), from_version: from.to_string(), to_version: to.to_string(),
        device_bucket: bucket, startup_ms, reason, ts_ms: now_unix_ms(),
    });
}

/// Verifies kernel bytes with `TAKO_OFFICIAL_MINISIGN_PUBKEY` + SHA-256 and stages into `slots/<ver>/`.
pub fn verify_and_stage_kernel_bytes(
    paths: &AppPaths, version: &str, kernel_bytes: &[u8], expected_sha256: &str, minisign_sig: &str,
) -> Result<PathBuf, String> {
    verify_and_stage_kernel_bytes_with_key(
        paths, version, kernel_bytes, expected_sha256, minisign_sig, TAKO_OFFICIAL_MINISIGN_PUBKEY,
    )
}

/// Offline Ed25519 Minisign + SHA-256 verification requiring `kernel:tako-switch@{version}` trusted comment.
pub fn verify_and_stage_kernel_bytes_with_key(
    paths: &AppPaths, version: &str, kernel_bytes: &[u8], expected_sha256: &str, minisign_sig: &str, pubkey_b64: &str,
) -> Result<PathBuf, String> {
    let ver = validate_safe_single_segment("内核版本号", version)?;
    if kernel_bytes.is_empty() { return Err("待暂存内核二进制不能为空".to_string()); }
    let digest = verify_sha256_hex(kernel_bytes, expected_sha256)?;
    let pk = decode_pubkey(pubkey_b64)?;
    let sig = decode_signature(minisign_sig)?;
    pk.verify(kernel_bytes, &sig, true).map_err(|e| format!("内核 Minisign 验签失败: {e}"))?;
    if !comment_has_kernel_binding(sig.trusted_comment(), ver) {
        return Err(format!("内核签名 trusted_comment 未绑定 kernel:tako-switch@{ver}"));
    }

    let staged_path = kernel_slot_binary_path(paths, ver);
    write_atomic(&staged_path, kernel_bytes, false)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&staged_path, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("设置暂存内核可执行权限失败: {e}"))?;
    }
    write_kernel_slot_state(paths, &KernelSlotState::Staged {
        target_version: ver.to_string(), staged_path: staged_path.clone(),
        sha256: digest, staged_at_ms: now_unix_ms(),
    })?;
    emit_telemetry(paths, "staged_verified", "", ver, None, None);
    Ok(staged_path)
}

pub fn capture_live_idle_snapshot(
    webview_destroyed: bool, in_flight_gateway_streams: usize, idle_for_secs: u64,
) -> HotSwapIdleSnapshot {
    HotSwapIdleSnapshot {
        webview_destroyed,
        active_switch_tx: crate::window_lifecycle::SwitchTxGuard::active_count(),
        in_flight_gateway_streams,
        idle_for_secs,
    }
}

/// 4-Condition Silent Idle Hot-Swap Gate (`REQUIRED_IDLE_SECS = 60`).
pub fn can_execute_silent_hotswap(idle: &HotSwapIdleSnapshot) -> Result<(), String> {
    if !idle.webview_destroyed { return Err("主 WebView 尚未销毁，禁止静默热替换".to_string()); }
    if idle.active_switch_tx > 0 {
        return Err(format!("存在 {} 个进行中的切换事务，禁止静默热替换", idle.active_switch_tx));
    }
    if idle.in_flight_gateway_streams > 0 {
        return Err(format!("存在 {} 条进行中的网关流，禁止静默热替换", idle.in_flight_gateway_streams));
    }
    if idle.idle_for_secs < REQUIRED_IDLE_SECS {
        return Err(format!("空闲时长 {}s < {}s，禁止静默热替换", idle.idle_for_secs, REQUIRED_IDLE_SECS));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn find_enclosing_macos_app_bundle(target_exe: &Path) -> Option<PathBuf> {
    let macos_dir = target_exe.parent()?;
    if macos_dir.file_name().and_then(|s| s.to_str()) != Some("MacOS") {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name().and_then(|s| s.to_str()) != Some("Contents") {
        return None;
    }
    let bundle = contents_dir.parent()?;
    let is_app = bundle
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("app"));
    is_app.then(|| bundle.to_path_buf())
}

#[cfg(target_os = "macos")]
fn preflight_macos_bundle_swap(target_exe: &Path, staged_path: &Path) -> Result<(), String> {
    let Some(bundle_app) = find_enclosing_macos_app_bundle(target_exe) else {
        return Ok(());
    };
    let verify_staged = Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict"])
        .arg(staged_path)
        .output()
        .map_err(|e| format!("调用 codesign 校验暂存内核失败: {e}"))?;
    if !verify_staged.status.success() {
        let stderr = String::from_utf8_lossy(&verify_staged.stderr);
        return Err(format!(
            "暂存内核未通过 macOS codesign 校验，已拒绝热替换: {}",
            stderr.trim()
        ));
    }
    let code_resources = bundle_app.join("Contents/_CodeSignature/CodeResources");
    if code_resources.exists() {
        let strict_seal = Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&bundle_app)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(true);
        if strict_seal || code_resources.is_file() {
            return Err(format!(
                "macOS .app Bundle ({}) 存在严格外层签名封印 (Contents/_CodeSignature/CodeResources)，单文件替换内层二进制会破坏外层签名并触发 amfid SIGKILL；已安全拒绝单文件热替换",
                bundle_app.display()
            ));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn run_live_post_hotswap_verify_spawn(target_exe: &Path, timeout_ms: u64) -> Result<(), String> {
    let mut child = Command::new(target_exe)
        .args(["--post-hotswap-verify", "--exit-after-verify"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("拉起新内核即时自检失败: {e}"))?;
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                return Err(format!("新内核即时自检异常退出 ({status})"));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("新内核即时自检超时 (>{timeout_ms}ms)"));
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("等待新内核即时自检失败: {e}"));
            }
        }
    }
}

/// Applies staged kernel update atomically if all 4 idle conditions hold and TOCTOU SHA-256 passes.
pub fn apply_staged_hotswap_if_idle(
    paths: &AppPaths, current_version: &str, target_exe: &Path, idle: &HotSwapIdleSnapshot,
) -> Result<bool, String> {
    apply_staged_hotswap_if_idle_with_verify(paths, current_version, target_exe, idle, !paths.is_test)
}

/// Applies staged kernel update with explicit control over immediate Unix live-verify child spawn.
pub fn apply_staged_hotswap_if_idle_with_verify(
    paths: &AppPaths,
    current_version: &str,
    target_exe: &Path,
    idle: &HotSwapIdleSnapshot,
    run_live_verify_spawn: bool,
) -> Result<bool, String> {
    if can_execute_silent_hotswap(idle).is_err() { return Ok(false); }
    let Some(KernelSlotState::Staged { target_version, staged_path, sha256, .. }) =
        read_kernel_slot_state(paths)
    else { return Ok(false); };
    if is_version_blacklisted(paths, &target_version) {
        return Err(format!("目标内核版本 {target_version} 已被本地黑名单拦截"));
    }
    let staged_bytes = fs::read(&staged_path)
        .map_err(|e| format!("读取暂存内核 {} 失败: {e}", staged_path.display()))?;
    verify_sha256_hex(&staged_bytes, &sha256)?;

    #[cfg(target_os = "macos")]
    preflight_macos_bundle_swap(target_exe, &staged_path)?;

    let prev_backup_exe = kernel_prev_binary_path(paths);
    // `deadline_ms = 0` means "awaiting first boot of new binary" so sitting idle does NOT
    // trigger a false timeout rollback before the new binary ever executes.
    write_kernel_slot_state(paths, &KernelSlotState::PendingBootVerify {
        from_version: current_version.to_string(),
        target_version: target_version.clone(),
        target_exe: target_exe.to_path_buf(),
        prev_backup_exe: prev_backup_exe.clone(),
        deadline_ms: 0,
        boot_attempts: 0,
    })?;

    let plan = SwapPlan {
        target_exe: target_exe.to_path_buf(),
        staged_exe: staged_path,
        prev_backup_exe: prev_backup_exe.clone(),
        parent_pid: None,
    };
    if let Err(err) = perform_atomic_binary_swap(&plan) {
        let _ = write_kernel_slot_state(paths, &KernelSlotState::Idle {
            active_version: current_version.to_string(),
            last_verified_version: Some(current_version.to_string()),
        });
        let _ = fs::remove_file(target_exe.with_extension("swap-staging"));
        return Err(err);
    }
    emit_telemetry(paths, "swap_applied", current_version, &target_version, None, None);

    #[cfg(unix)]
    if run_live_verify_spawn {
        if let Err(reason) = run_live_post_hotswap_verify_spawn(target_exe, BOOT_SELF_CHECK_TIMEOUT_MS) {
            if !matches!(read_kernel_slot_state(paths), Some(KernelSlotState::RolledBack { .. })) {
                let _ = trigger_automatic_ab_rollback(
                    paths, current_version, &target_version, target_exe, &prev_backup_exe, &reason,
                );
            }
            return Err(reason);
        }
    }
    #[cfg(not(unix))]
    let _ = run_live_verify_spawn;

    Ok(true)
}

fn write_executable_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    write_atomic(path, bytes, false)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o755));
    }
    Ok(())
}

/// Windows out-of-process hot-swapper: copies helper binary to `kernel/tako-swap-helper.exe`,
/// writes `PendingBootVerify { deadline_ms: 0, boot_attempts: 0 }`, and spawns
/// `--internal-swap-helper --parent-pid <pid> --staged ... --target ... --prev ... --respawn`.
pub fn spawn_windows_out_of_process_hotswap(
    paths: &AppPaths,
    current_version: &str,
    target_exe: &Path,
    idle: &HotSwapIdleSnapshot,
) -> Result<bool, String> {
    if can_execute_silent_hotswap(idle).is_err() { return Ok(false); }
    let Some(KernelSlotState::Staged { target_version, staged_path, sha256, .. }) =
        read_kernel_slot_state(paths)
    else { return Ok(false); };
    if is_version_blacklisted(paths, &target_version) {
        return Err(format!("目标内核版本 {target_version} 已被本地黑名单拦截"));
    }
    let staged_bytes = fs::read(&staged_path)
        .map_err(|e| format!("读取暂存内核 {} 失败: {e}", staged_path.display()))?;
    verify_sha256_hex(&staged_bytes, &sha256)?;

    // Prefer copying the currently running known-good `target_exe` as the swap helper so
    // even a PE-corrupt `staged_exe` cannot prevent the helper from running & rolling back.
    let helper_exe = kernel_dir(paths).join("tako-swap-helper.exe");
    let helper_bytes = fs::read(target_exe)
        .ok()
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| staged_bytes.clone());
    write_executable_atomic(&helper_exe, &helper_bytes)?;

    let prev_backup_exe = kernel_prev_binary_path(paths);
    write_kernel_slot_state(paths, &KernelSlotState::PendingBootVerify {
        from_version: current_version.to_string(),
        target_version: target_version.clone(),
        target_exe: target_exe.to_path_buf(),
        prev_backup_exe: prev_backup_exe.clone(),
        deadline_ms: 0,
        boot_attempts: 0,
    })?;

    let mut cmd = Command::new(&helper_exe);
    cmd.arg("--internal-swap-helper")
        .arg("--parent-pid")
        .arg(std::process::id().to_string())
        .arg("--staged")
        .arg(&staged_path)
        .arg("--target")
        .arg(target_exe)
        .arg("--prev")
        .arg(&prev_backup_exe)
        .arg("--respawn")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Err(err) = crate::win_quiet::quiet(cmd).spawn() {
        let _ = write_kernel_slot_state(paths, &KernelSlotState::Staged {
            target_version,
            staged_path,
            sha256,
            staged_at_ms: now_unix_ms(),
        });
        return Err(format!("拉起独立热替换助手 {} 失败: {err}", helper_exe.display()));
    }
    emit_telemetry(paths, "swap_helper_spawned", current_version, &target_version, None, None);
    Ok(true)
}

/// Silently fetches an optional kernel release manifest (direct or `{"kernelManifest": ...}`),
/// checks grayscale rollout admission, downloads bytes, verifies Minisign + SHA-256, and stages.
pub async fn check_and_stage_kernel_manifest_from_env_or_url(
    paths: &AppPaths,
    current_version: &str,
    optional_manifest_url: Option<&str>,
) -> Result<Option<String>, String> {
    let url = optional_manifest_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var("TAKO_KERNEL_MANIFEST_URL")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    let Some(manifest_url) = url else { return Ok(None); };

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("初始化内核清单客户端失败: {e}"))?;
    let resp = client
        .get(&manifest_url)
        .send()
        .await
        .map_err(|e| format!("拉取内核更新清单失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("内核更新清单返回状态码 {}", resp.status()));
    }
    let val: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析内核更新清单 JSON 失败: {e}"))?;
    let manifest_val = val.get("kernelManifest").cloned().unwrap_or(val);
    let manifest: KernelReleaseManifest = serde_json::from_value(manifest_val)
        .map_err(|e| format!("内核清单结构无效: {e}"))?;

    if !matches!(
        evaluate_rollout_admission(paths, current_version, &manifest),
        RolloutAdmissionDecision::Eligible { .. }
    ) {
        return Ok(None);
    }
    if matches!(
        read_kernel_slot_state(paths),
        Some(KernelSlotState::Staged { ref target_version, .. }) if target_version == &manifest.version
    ) {
        return Ok(Some(manifest.version));
    }

    let mut urls = Vec::with_capacity(1 + manifest.fallback_urls.len());
    urls.push(manifest.download_url.clone());
    urls.extend(manifest.fallback_urls.iter().cloned());
    let mut last_err = String::new();
    for dl_url in urls {
        match client.get(&dl_url).send().await {
            Ok(r) if r.status().is_success() => match r.bytes().await {
                Ok(bytes) => {
                    verify_and_stage_kernel_bytes(
                        paths,
                        &manifest.version,
                        &bytes,
                        &manifest.sha256,
                        &manifest.minisign_signature,
                    )?;
                    return Ok(Some(manifest.version));
                }
                Err(e) => last_err = format!("读取内核载荷失败: {e}"),
            },
            Ok(r) => last_err = format!("下载内核返回状态码 {}", r.status()),
            Err(e) => last_err = format!("下载内核请求失败: {e}"),
        }
    }
    Err(if last_err.is_empty() { "内核下载源为空".to_string() } else { last_err })
}

pub fn trigger_automatic_ab_rollback(
    paths: &AppPaths, from_version: &str, failed_version: &str,
    target_exe: &Path, prev_backup_exe: &Path, reason: &str,
) -> Result<BootSelfCheckOutcome, String> {
    rollback_binary_from_prev(target_exe, prev_backup_exe)?;
    blacklist_bad_version(paths, failed_version, reason)?;
    write_kernel_slot_state(paths, &KernelSlotState::RolledBack {
        failed_version: failed_version.to_string(), restored_version: from_version.to_string(),
        reason: reason.to_string(), rolled_back_at_ms: now_unix_ms(),
    })?;
    emit_telemetry(paths, "boot_rollback_triggered", from_version, failed_version, None, Some(reason.to_string()));
    Ok(BootSelfCheckOutcome::RolledBack {
        failed_version: failed_version.to_string(),
        restored_version: from_version.to_string(),
        reason: reason.to_string(),
    })
}

fn run_boot_self_check_with_budget<F: FnOnce() -> Result<(), String>>(
    paths: &AppPaths, now_ms: u64, timeout_ms: u64, health_probe: F,
) -> Result<BootSelfCheckOutcome, String> {
    let Some(KernelSlotState::PendingBootVerify {
        from_version, target_version, target_exe, prev_backup_exe, deadline_ms, boot_attempts,
    }) = read_kernel_slot_state(paths)
    else { return Ok(BootSelfCheckOutcome::NoPendingSwap); };
    if boot_attempts >= 1 {
        return trigger_automatic_ab_rollback(
            paths, &from_version, &target_version, &target_exe, &prev_backup_exe,
            "previous boot attempt crashed before completing self-check",
        );
    }
    if deadline_ms > 0 && now_ms > deadline_ms {
        return trigger_automatic_ab_rollback(
            paths, &from_version, &target_version, &target_exe, &prev_backup_exe,
            "boot self-check deadline exceeded (>10s)",
        );
    }
    let active_deadline = if deadline_ms > 0 {
        deadline_ms
    } else {
        now_ms.saturating_add(timeout_ms)
    };
    write_kernel_slot_state(paths, &KernelSlotState::PendingBootVerify {
        from_version: from_version.clone(), target_version: target_version.clone(),
        target_exe: target_exe.clone(), prev_backup_exe: prev_backup_exe.clone(),
        deadline_ms: active_deadline, boot_attempts: boot_attempts.saturating_add(1),
    })?;

    let started = Instant::now();
    let probe_res = health_probe();
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match probe_res {
        Ok(()) if elapsed_ms <= timeout_ms => {
            write_kernel_slot_state(paths, &KernelSlotState::Idle {
                active_version: target_version.clone(),
                last_verified_version: Some(target_version.clone()),
            })?;
            emit_telemetry(paths, "boot_selfcheck_passed", &from_version, &target_version, Some(elapsed_ms), None);
            Ok(BootSelfCheckOutcome::Verified { active_version: target_version, startup_ms: elapsed_ms })
        }
        Ok(()) => trigger_automatic_ab_rollback(
            paths, &from_version, &target_version, &target_exe, &prev_backup_exe,
            &format!("boot self-check exceeded {timeout_ms}ms budget (took {elapsed_ms}ms)"),
        ),
        Err(reason) => trigger_automatic_ab_rollback(
            paths, &from_version, &target_version, &target_exe, &prev_backup_exe, &reason,
        ),
    }
}

/// Startup 10-second boot self-check watchdog with automatic A/B rollback.
pub fn run_boot_self_check_or_rollback<F: FnOnce() -> Result<(), String>>(
    paths: &AppPaths, health_probe: F,
) -> Result<BootSelfCheckOutcome, String> {
    run_boot_self_check_with_budget(paths, now_unix_ms(), BOOT_SELF_CHECK_TIMEOUT_MS, health_probe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module_host::sha256_hex;
    use crate::rollout_telemetry::compute_local_rollback_rate;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use tempfile::TempDir;

    fn sign_kernel_minisign(payload: &[u8], comment: &str) -> (String, String) {
        let kp = Ed25519KeyPair::from_pkcs8(
            Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap().as_ref(),
        ).unwrap();
        let kid: [u8; 8] = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
        let mut pub_bin = Vec::with_capacity(42);
        pub_bin.extend_from_slice(b"Ed");
        pub_bin.extend_from_slice(&kid);
        pub_bin.extend_from_slice(kp.public_key().as_ref());
        let pub_txt = format!("untrusted comment: test key\n{}\n", STANDARD.encode(&pub_bin));
        let psig = kp.sign(payload);
        let mut sig_bin = Vec::with_capacity(74);
        sig_bin.extend_from_slice(b"Ed");
        sig_bin.extend_from_slice(&kid);
        sig_bin.extend_from_slice(psig.as_ref());
        let mut gmsg = Vec::from(psig.as_ref());
        gmsg.extend_from_slice(comment.as_bytes());
        let sig_txt = format!(
            "untrusted comment: test sig\n{}\ntrusted comment: {comment}\n{}\n",
            STANDARD.encode(&sig_bin), STANDARD.encode(kp.sign(&gmsg).as_ref())
        );
        (STANDARD.encode(pub_txt.as_bytes()), sig_txt)
    }

    #[test]
    fn verify_and_stage_enforces_minisign_sha256_and_kernel_comment() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let v2 = b"TAKO-KERNEL-V2-BINARY";
        let sha = sha256_hex(v2);

        let (pk, sig) = sign_kernel_minisign(v2, "timestamp:1767000000\tkernel:tako-switch@2.5.0");
        let staged = verify_and_stage_kernel_bytes_with_key(&paths, "2.5.0", v2, &sha, &sig, &pk).unwrap();
        assert_eq!(fs::read(&staged).unwrap(), v2);
        assert!(matches!(read_kernel_slot_state(&paths), Some(KernelSlotState::Staged { target_version, .. }) if target_version == "2.5.0"));

        let mut tampered = v2.to_vec();
        tampered[0] ^= 0xFF;
        assert!(verify_and_stage_kernel_bytes_with_key(&paths, "2.5.0", &tampered, &sha, &sig, &pk).is_err());

        let (pk_pack, sig_pack) = sign_kernel_minisign(v2, "timestamp:1767000000\tpack:cloud-seats@2.5.0");
        assert!(verify_and_stage_kernel_bytes_with_key(&paths, "2.5.0", v2, &sha, &sig_pack, &pk_pack).is_err());
    }

    #[test]
    fn idle_gate_blocks_violations_then_swaps_and_promotes_on_pass() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let target_exe = tmp.path().join("app").join(kernel_binary_name());
        fs::create_dir_all(target_exe.parent().unwrap()).unwrap();
        let (v1, v2) = (b"TAKO-KERNEL-V1", b"TAKO-KERNEL-V2");
        fs::write(&target_exe, v1).unwrap();

        let (pk, sig) = sign_kernel_minisign(v2, "kernel:tako-switch@2.5.0");
        verify_and_stage_kernel_bytes_with_key(&paths, "2.5.0", v2, &sha256_hex(v2), &sig, &pk).unwrap();

        for snap in [
            HotSwapIdleSnapshot { webview_destroyed: false, active_switch_tx: 0, in_flight_gateway_streams: 0, idle_for_secs: 60 },
            HotSwapIdleSnapshot { webview_destroyed: true, active_switch_tx: 1, in_flight_gateway_streams: 0, idle_for_secs: 60 },
            HotSwapIdleSnapshot { webview_destroyed: true, active_switch_tx: 0, in_flight_gateway_streams: 2, idle_for_secs: 60 },
            HotSwapIdleSnapshot { webview_destroyed: true, active_switch_tx: 0, in_flight_gateway_streams: 0, idle_for_secs: 59 },
        ] {
            assert!(can_execute_silent_hotswap(&snap).is_err());
            assert!(!apply_staged_hotswap_if_idle(&paths, "2.4.38", &target_exe, &snap).unwrap());
            assert_eq!(fs::read(&target_exe).unwrap(), v1);
        }

        let ready = HotSwapIdleSnapshot { webview_destroyed: true, active_switch_tx: 0, in_flight_gateway_streams: 0, idle_for_secs: 60 };
        assert!(apply_staged_hotswap_if_idle(&paths, "2.4.38", &target_exe, &ready).unwrap());
        assert_eq!(fs::read(&target_exe).unwrap(), v2);
        assert_eq!(fs::read(kernel_prev_binary_path(&paths)).unwrap(), v1);

        let out = run_boot_self_check_or_rollback(&paths, || Ok(())).unwrap();
        assert!(matches!(out, BootSelfCheckOutcome::Verified { ref active_version, .. } if active_version == "2.5.0"));
        assert!(matches!(
            read_kernel_slot_state(&paths),
            Some(KernelSlotState::Idle { active_version, last_verified_version })
                if active_version == "2.5.0" && last_verified_version.as_deref() == Some("2.5.0")
        ));
    }

    #[test]
    fn failed_timed_out_or_crashed_boot_rolls_back_v1_and_blacklists_v2() {
        for mode in ["probe_err", "deadline_passed", "elapsed_over_budget", "crashed_prev_attempt"] {
            let tmp = TempDir::new().unwrap();
            let paths = AppPaths::for_test(tmp.path());
            let target_exe = tmp.path().join("bin").join(kernel_binary_name());
            fs::create_dir_all(target_exe.parent().unwrap()).unwrap();
            let (v1, v2) = (b"GOOD-V1-BYTES-EXACT", b"BAD-V2-BYTES");
            fs::write(&target_exe, v1).unwrap();

            let (pk, sig) = sign_kernel_minisign(v2, "kernel:tako-switch@2.5.1");
            verify_and_stage_kernel_bytes_with_key(&paths, "2.5.1", v2, &sha256_hex(v2), &sig, &pk).unwrap();
            let ready = HotSwapIdleSnapshot { webview_destroyed: true, active_switch_tx: 0, in_flight_gateway_streams: 0, idle_for_secs: 60 };
            assert!(apply_staged_hotswap_if_idle(&paths, "2.4.38", &target_exe, &ready).unwrap());

            let out = match mode {
                "probe_err" => run_boot_self_check_or_rollback(&paths, || Err("ipc bind failed".to_string())).unwrap(),
                "deadline_passed" => {
                    if let Some(KernelSlotState::PendingBootVerify {
                        from_version, target_version, target_exe, prev_backup_exe, boot_attempts, ..
                    }) = read_kernel_slot_state(&paths) {
                        write_kernel_slot_state(&paths, &KernelSlotState::PendingBootVerify {
                            from_version, target_version, target_exe, prev_backup_exe,
                            deadline_ms: now_unix_ms().saturating_sub(1_000), boot_attempts,
                        }).unwrap();
                    }
                    run_boot_self_check_with_budget(&paths, now_unix_ms(), BOOT_SELF_CHECK_TIMEOUT_MS, || Ok(())).unwrap()
                }
                "elapsed_over_budget" => run_boot_self_check_with_budget(&paths, now_unix_ms(), 5, || {
                    std::thread::sleep(std::time::Duration::from_millis(15));
                    Ok(())
                }).unwrap(),
                _ => {
                    if let Some(KernelSlotState::PendingBootVerify {
                        from_version, target_version, target_exe, prev_backup_exe, deadline_ms, ..
                    }) = read_kernel_slot_state(&paths) {
                        write_kernel_slot_state(&paths, &KernelSlotState::PendingBootVerify {
                            from_version, target_version, target_exe, prev_backup_exe, deadline_ms, boot_attempts: 1,
                        }).unwrap();
                    }
                    run_boot_self_check_or_rollback(&paths, || Ok(())).unwrap()
                }
            };
            assert!(matches!(out, BootSelfCheckOutcome::RolledBack { ref failed_version, ref restored_version, .. } if failed_version == "2.5.1" && restored_version == "2.4.38"));
            assert_eq!(fs::read(&target_exe).unwrap(), v1, "mode={mode}");
            assert!(is_version_blacklisted(&paths, "2.5.1"));
            let (rollbacks, total, rate) = compute_local_rollback_rate(&paths);
            assert_eq!((rollbacks, total), (1, 1));
            assert!((rate - 1.0).abs() < 1e-9);
        }
    }

    #[test]
    fn pending_boot_verify_zero_deadline_survives_60s_delay_while_boot_attempt_crash_rolls_back() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let target_exe = tmp.path().join("bin").join(kernel_binary_name());
        fs::create_dir_all(target_exe.parent().unwrap()).unwrap();
        let (v1, v2) = (b"V1-GOOD", b"V2-NEW");
        fs::write(&target_exe, v1).unwrap();

        let (pk, sig) = sign_kernel_minisign(v2, "kernel:tako-switch@2.6.0");
        verify_and_stage_kernel_bytes_with_key(&paths, "2.6.0", v2, &sha256_hex(v2), &sig, &pk).unwrap();
        let ready = HotSwapIdleSnapshot { webview_destroyed: true, active_switch_tx: 0, in_flight_gateway_streams: 0, idle_for_secs: 60 };
        assert!(apply_staged_hotswap_if_idle(&paths, "2.4.38", &target_exe, &ready).unwrap());

        // Must persist deadline_ms == 0 and boot_attempts == 0 awaiting first boot.
        assert!(matches!(
            read_kernel_slot_state(&paths),
            Some(KernelSlotState::PendingBootVerify { deadline_ms: 0, boot_attempts: 0, .. })
        ));

        // First boot happens 60 seconds after background file swap -> MUST verify, NOT falsely roll back!
        let later_ms = now_unix_ms() + 60_000;
        let ok = run_boot_self_check_with_budget(&paths, later_ms, BOOT_SELF_CHECK_TIMEOUT_MS, || Ok(())).unwrap();
        assert!(matches!(ok, BootSelfCheckOutcome::Verified { ref active_version, .. } if active_version == "2.6.0"));
        assert_eq!(fs::read(&target_exe).unwrap(), v2);

        // Now simulate a swap where first boot crashes after incrementing boot_attempts to 1.
        let v3 = b"V3-CRASHY";
        let (pk3, sig3) = sign_kernel_minisign(v3, "kernel:tako-switch@2.6.1");
        verify_and_stage_kernel_bytes_with_key(&paths, "2.6.1", v3, &sha256_hex(v3), &sig3, &pk3).unwrap();
        assert!(apply_staged_hotswap_if_idle(&paths, "2.6.0", &target_exe, &ready).unwrap());
        if let Some(KernelSlotState::PendingBootVerify {
            from_version, target_version, target_exe: te, prev_backup_exe, ..
        }) = read_kernel_slot_state(&paths) {
            write_kernel_slot_state(&paths, &KernelSlotState::PendingBootVerify {
                from_version, target_version, target_exe: te, prev_backup_exe,
                deadline_ms: now_unix_ms() + 10_000, boot_attempts: 1,
            }).unwrap();
        }
        let rb = run_boot_self_check_or_rollback(&paths, || Ok(())).unwrap();
        assert!(matches!(rb, BootSelfCheckOutcome::RolledBack { ref failed_version, ref restored_version, .. } if failed_version == "2.6.1" && restored_version == "2.6.0"));
        assert_eq!(fs::read(&target_exe).unwrap(), v2);
        assert!(is_version_blacklisted(&paths, "2.6.1"));
    }

    #[cfg(unix)]
    #[test]
    fn live_verify_spawn_immediately_rolls_back_failing_binary() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let target_exe = tmp.path().join("bin").join(kernel_binary_name());
        fs::create_dir_all(target_exe.parent().unwrap()).unwrap();
        let v1 = b"#!/bin/sh\nexit 0\n";
        let v2 = b"#!/bin/sh\nexit 42\n";
        fs::write(&target_exe, v1).unwrap();

        let (pk, sig) = sign_kernel_minisign(v2, "kernel:tako-switch@2.7.0");
        verify_and_stage_kernel_bytes_with_key(&paths, "2.7.0", v2, &sha256_hex(v2), &sig, &pk).unwrap();
        let ready = HotSwapIdleSnapshot { webview_destroyed: true, active_switch_tx: 0, in_flight_gateway_streams: 0, idle_for_secs: 60 };
        let res = apply_staged_hotswap_if_idle_with_verify(&paths, "2.4.38", &target_exe, &ready, true);
        assert!(res.is_err());
        assert_eq!(fs::read(&target_exe).unwrap(), v1);
        assert!(is_version_blacklisted(&paths, "2.7.0"));
    }
}
