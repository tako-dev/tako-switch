use crate::adapters::AppId;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

pub const UI_PATCH_BLOCK_PREFIX: &str = "[TAKO_UI_PATCH_BLOCK]";
const ELECTRON_FUSE_V1_SENTINEL: &[u8; 32] = b"dL7pKGdnNz796PbbjQWNKmHXBZaB9tsX";
/// Electron 37+/45+ macOS `__DATA_CONST,__asar_integrity` dictionary digest slot sentinel.
/// Layout: `[sentinel: 32][used: 1][version: 1][sha256_digest: 32]` (66 bytes total).
pub const ELECTRON_INTEGRITY_DIGEST_SENTINEL: &[u8; 32] = b"AGbevlPCksUGKNL8TSn7wGmJEuJsXb2A";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiPatchBlockKind {
    MacosAppManagement,
    WindowsUac,
    WindowsFileLock,
    WindowsMsixReadOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPatchPermissionPrompt {
    pub app_id: AppId,
    pub app_name: String,
    pub action: String, // "patch" | "restore"
    pub kind: UiPatchBlockKind,
    pub target_path: Option<String>,
    pub message: String,
}

pub fn format_ui_patch_block_error(prompt: &UiPatchPermissionPrompt) -> String {
    let json = serde_json::to_string(prompt).unwrap_or_else(|_| {
        format!(
            r#"{{"appId":"{}","appName":"{}","action":"{}","kind":"macos_app_management","targetPath":null,"message":"权限受限"}}"#,
            prompt.app_id.as_str(),
            prompt.app_name,
            prompt.action
        )
    });
    format!("{UI_PATCH_BLOCK_PREFIX}{json}|{}", prompt.message)
}

pub fn parse_ui_patch_block_error(err: &str) -> Option<UiPatchPermissionPrompt> {
    let idx = err.find(UI_PATCH_BLOCK_PREFIX)?;
    let rest = err[idx + UI_PATCH_BLOCK_PREFIX.len()..].trim_start();
    if !rest.starts_with('{') {
        return None;
    }

    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut end_idx = None;

    for (i, ch) in rest.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == '"' {
                in_string = false;
            }
            continue;
        }

        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end_idx = Some(i + ch.len_utf8());
                    break;
                }
            }
            _ => {}
        }
    }

    let json_slice = &rest[..end_idx?];
    serde_json::from_str::<UiPatchPermissionPrompt>(json_slice).ok()
}

pub fn make_msix_readonly_prompt(
    app_id: AppId,
    action: &str,
    target_path: Option<&Path>,
) -> UiPatchPermissionPrompt {
    let app_name = app_id.display_name().to_string();
    let target_str = target_path.map(|p| p.to_string_lossy().to_string());
    UiPatchPermissionPrompt {
        app_id,
        app_name: app_name.clone(),
        action: action.to_string(),
        kind: UiPatchBlockKind::WindowsMsixReadOnly,
        target_path: target_str,
        message: format!(
            "检测到 Microsoft Store (MSIX) 版 {app_name}：WindowsApps 目录受系统内核只读保护，无法注入界面资源补丁。配置文件级简体中文与中文回复已生效；如需完整界面汉化，建议改用官方 EXE 安装版。"
        ),
    }
}

pub fn classify_io_error_for_os(
    os: &str,
    app_id: AppId,
    action: &str,
    target_path: &Path,
    err: &std::io::Error,
) -> Option<UiPatchPermissionPrompt> {
    let os_norm = os.trim().to_ascii_lowercase();
    let app_name = app_id.display_name().to_string();
    let path_str = target_path.to_string_lossy().to_string();
    let action_label = if action == "restore" {
        "还原原版界面"
    } else {
        "注入界面汉化补丁"
    };

    if path_str.to_ascii_lowercase().contains("windowsapps")
        && (err.kind() == ErrorKind::PermissionDenied
            || matches!(err.raw_os_error(), Some(1 | 5 | 13)))
    {
        return Some(make_msix_readonly_prompt(app_id, action, Some(target_path)));
    }

    match os_norm.as_str() {
        "macos" => {
            if err.kind() == ErrorKind::PermissionDenied
                || matches!(err.raw_os_error(), Some(1 | 13))
            {
                return Some(UiPatchPermissionPrompt {
                    app_id,
                    app_name: app_name.clone(),
                    action: action.to_string(),
                    kind: UiPatchBlockKind::MacosAppManagement,
                    target_path: Some(path_str.clone()),
                    message: format!(
                        "macOS 拦截了对 {app_name} 安装包的写入操作（{action_label}：{path_str}）。请前往「系统设置 -> 隐私与安全性 -> App 管理」开启 Tako Switch 授权后点击重试；配置文件级简体中文已正常生效。"
                    ),
                });
            }
            None
        }
        "windows" => {
            if err.raw_os_error() == Some(32) {
                return Some(UiPatchPermissionPrompt {
                    app_id,
                    app_name: app_name.clone(),
                    action: action.to_string(),
                    kind: UiPatchBlockKind::WindowsFileLock,
                    target_path: Some(path_str.clone()),
                    message: format!(
                        "{app_name} 进程正在运行并占用资源包（{path_str}），无法{action_label}。请先退出 {app_name} 后重试；配置文件级简体中文已正常生效。"
                    ),
                });
            }
            if err.kind() == ErrorKind::PermissionDenied || err.raw_os_error() == Some(5) {
                return Some(UiPatchPermissionPrompt {
                    app_id,
                    app_name: app_name.clone(),
                    action: action.to_string(),
                    kind: UiPatchBlockKind::WindowsUac,
                    target_path: Some(path_str.clone()),
                    message: format!(
                        "{action_label}需要 Windows 管理员权限（UAC）才能写入 {app_name} 安装目录（{path_str}）。请在授权弹窗中允许管理员权限或以管理员身份运行后重试；配置文件级简体中文已正常生效。"
                    ),
                });
            }
            None
        }
        _ => {
            if err.raw_os_error() == Some(32) {
                return Some(UiPatchPermissionPrompt {
                    app_id,
                    app_name: app_name.clone(),
                    action: action.to_string(),
                    kind: UiPatchBlockKind::WindowsFileLock,
                    target_path: Some(path_str.clone()),
                    message: format!(
                        "{app_name} 进程正在占用资源包（{path_str}），无法{action_label}。"
                    ),
                });
            }
            if err.kind() == ErrorKind::PermissionDenied
                || matches!(err.raw_os_error(), Some(1 | 13))
            {
                return Some(UiPatchPermissionPrompt {
                    app_id,
                    app_name: app_name.clone(),
                    action: action.to_string(),
                    kind: UiPatchBlockKind::MacosAppManagement,
                    target_path: Some(path_str.clone()),
                    message: format!(
                        "系统权限限制了对 {app_name} 安装包的写入操作（{action_label}：{path_str}）。请前往「系统设置 -> 隐私与安全性 -> App 管理」开启 Tako Switch 授权后重试；配置文件级简体中文已正常生效。"
                    ),
                });
            }
            if err.raw_os_error() == Some(5) {
                return Some(UiPatchPermissionPrompt {
                    app_id,
                    app_name: app_name.clone(),
                    action: action.to_string(),
                    kind: UiPatchBlockKind::WindowsUac,
                    target_path: Some(path_str.clone()),
                    message: format!(
                        "{action_label}需要管理员权限才能写入 {app_name} 安装目录（{path_str}）。"
                    ),
                });
            }
            None
        }
    }
}

fn map_bundle_io_err(
    app_id: AppId,
    action: &str,
    target_path: &Path,
    context: &str,
    err: std::io::Error,
) -> String {
    if let Some(prompt) = classify_io_error_for_os(std::env::consts::OS, app_id, action, target_path, &err) {
        return format_ui_patch_block_error(&prompt);
    }
    format!("{context} {} 失败: {err}", target_path.display())
}

/// Read `target_path` from a target bundle while classifying OS permission / sharing-violation errors
/// into structured `UI_PATCH_BLOCK_PREFIX` prompts.
pub(crate) fn read_bundle_file_checked(
    app_id: AppId,
    action: &str,
    target_path: &Path,
) -> Result<Vec<u8>, String> {
    fs::read(target_path)
        .map_err(|e| map_bundle_io_err(app_id, action, target_path, "读取目标文件", e))
}

/// Pre-flight check that both `target_path` (if it exists) and its parent directory are writable
/// before creating backups or mutating multi-file app bundles.
pub(crate) fn probe_bundle_write_access(
    app_id: AppId,
    action: &str,
    target_path: &Path,
) -> Result<(), String> {
    if target_path.exists() {
        let file = fs::OpenOptions::new()
            .write(true)
            .open(target_path)
            .map_err(|e| map_bundle_io_err(app_id, action, target_path, "检查写入权限", e))?;
        drop(file);
    }
    if let Some(parent) = target_path.parent() {
        if !parent.as_os_str().is_empty() && parent.exists() {
            let nonce: u32 = rand::random();
            let probe = parent.join(format!(".tako-perm-probe.{}.{nonce:08x}", std::process::id()));
            let f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&probe)
                .map_err(|e| map_bundle_io_err(app_id, action, target_path, "检查目录写入权限", e))?;
            drop(f);
            let _ = fs::remove_file(&probe);
        }
    }
    Ok(())
}

/// Write `data` to a hidden temp sibling of `target_path` without touching the target yet.
/// Callers can stage every file of a multi-file bundle first and then commit them together so a
/// lock / permission failure on any one file can never leave a half-patched (unbootable) bundle.
pub(crate) fn stage_bundle_file_checked(
    app_id: AppId,
    action: &str,
    target_path: &Path,
    data: &[u8],
    preserve_exec: bool,
) -> Result<std::path::PathBuf, String> {
    if target_path.exists() {
        let file = fs::OpenOptions::new()
            .write(true)
            .open(target_path)
            .map_err(|e| map_bundle_io_err(app_id, action, target_path, "打开目标文件", e))?;
        drop(file);
    }

    #[cfg(unix)]
    let prev_mode = if preserve_exec {
        fs::metadata(target_path)
            .map(|m| m.permissions().mode())
            .ok()
    } else {
        None
    };
    #[cfg(not(unix))]
    let _ = preserve_exec;

    if let Some(parent) = target_path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent)
                .map_err(|e| map_bundle_io_err(app_id, action, target_path, "创建目标目录", e))?;
        }
    }

    let file_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("bundle.bin");
    let nonce: u32 = rand::random();
    let tmp_path = target_path.with_file_name(format!(
        ".{file_name}.tako-tmp.{}.{nonce:08x}",
        std::process::id()
    ));

    {
        let mut f = fs::File::create(&tmp_path)
            .map_err(|e| map_bundle_io_err(app_id, action, target_path, "创建临时文件", e))?;
        if let Err(e) = f.write_all(data).and_then(|()| f.sync_all()) {
            let _ = fs::remove_file(&tmp_path);
            return Err(map_bundle_io_err(app_id, action, target_path, "写入临时文件", e));
        }
    }

    #[cfg(unix)]
    if let Some(mode) = prev_mode {
        let exec_mode = if mode & 0o111 != 0 { mode } else { 0o755 };
        let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(exec_mode));
    }

    Ok(tmp_path)
}

#[cfg(windows)]
fn sibling_tako_old_path(target_path: &Path) -> std::path::PathBuf {
    let file_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("bundle.bin");
    let nonce: u32 = rand::random();
    target_path.with_file_name(format!(
        ".{file_name}.tako-old.{}.{nonce:08x}",
        std::process::id()
    ))
}

/// Rename a previously staged temp file onto `target_path`, classifying OS errors.
/// Never deletes the target before a replacement has landed: on Windows a locked target (or a
/// temp file held by an AV scanner) must leave the original executable intact.
pub(crate) fn commit_staged_bundle_file_checked(
    app_id: AppId,
    action: &str,
    tmp_path: &Path,
    target_path: &Path,
) -> Result<(), String> {
    match fs::rename(tmp_path, target_path) {
        Ok(()) => Ok(()),
        Err(err) => {
            #[cfg(windows)]
            {
                // Fall back to a non-destructive swap: move the existing target aside to a hidden
                // `.tako-old` sibling, then move the staged file in; restore the original if the
                // second rename still fails.
                if target_path.exists() {
                    let old_path = sibling_tako_old_path(target_path);
                    let _ = fs::remove_file(&old_path);
                    if fs::rename(target_path, &old_path).is_ok() {
                        match fs::rename(tmp_path, target_path) {
                            Ok(()) => {
                                let _ = fs::remove_file(&old_path);
                                return Ok(());
                            }
                            Err(swap_err) => {
                                let restored = fs::rename(&old_path, target_path).is_ok();
                                let _ = fs::remove_file(tmp_path);
                                let mapped = map_bundle_io_err(
                                    app_id,
                                    action,
                                    target_path,
                                    "原子替换",
                                    swap_err,
                                );
                                if restored {
                                    return Err(mapped);
                                }
                                return Err(format!(
                                    "{mapped}；且恢复原文件失败，原文件保留在 {}",
                                    old_path.display()
                                ));
                            }
                        }
                    }
                }
            }
            let _ = fs::remove_file(tmp_path);
            Err(map_bundle_io_err(
                app_id,
                action,
                target_path,
                "原子替换",
                err,
            ))
        }
    }
}

/// A staged target file plus the bytes currently on disk, used to roll back a partial commit.
pub(crate) struct StagedBundleWrite<'a> {
    pub tmp_path: std::path::PathBuf,
    pub target_path: std::path::PathBuf,
    /// Bytes on disk before this operation; `None` means the target did not exist (rollback
    /// removes it again instead of leaving an empty file behind).
    pub pre_op_bytes: Option<&'a [u8]>,
}

fn restore_pre_op_target(
    app_id: AppId,
    action: &str,
    target_path: &Path,
    pre_op_bytes: Option<&[u8]>,
) -> Result<(), String> {
    match pre_op_bytes {
        Some(bytes) => write_bundle_file_checked(app_id, action, target_path, bytes, false),
        None => {
            if target_path.exists() {
                fs::remove_file(target_path).map_err(|e| {
                    map_bundle_io_err(app_id, action, target_path, "回滚删除新建文件", e)
                })?;
            }
            Ok(())
        }
    }
}

/// Restore every committed target back to its pre-operation bytes (reverse order). Returns any
/// rollback errors instead of aborting so callers can report all failures together.
pub(crate) fn rollback_committed_bundle_writes(
    app_id: AppId,
    action: &str,
    writes: &[StagedBundleWrite<'_>],
) -> Vec<String> {
    let mut errors = Vec::new();
    for write in writes.iter().rev() {
        if let Err(err) =
            restore_pre_op_target(app_id, action, &write.target_path, write.pre_op_bytes)
        {
            errors.push(err);
        }
    }
    errors
}

/// Commit staged files in order. If any commit fails, every already-committed target is restored
/// to its pre-operation bytes and remaining temp files are removed, so the bundle never stays in
/// a mixed state (e.g. patched ASARs + unpatched Windows `claude.exe` = guaranteed boot crash).
pub(crate) fn commit_staged_bundle_writes_checked(
    app_id: AppId,
    action: &str,
    writes: &[StagedBundleWrite<'_>],
) -> Result<(), String> {
    let mut committed: Vec<&StagedBundleWrite<'_>> = Vec::with_capacity(writes.len());
    for write in writes {
        match commit_staged_bundle_file_checked(app_id, action, &write.tmp_path, &write.target_path)
        {
            Ok(()) => committed.push(write),
            Err(err) => {
                for rest in &writes[committed.len()..] {
                    let _ = fs::remove_file(&rest.tmp_path);
                }
                let mut rollback_errors = Vec::new();
                // Defensive: if the failed target vanished (e.g. an interrupted swap), put its
                // pre-operation bytes back instead of leaving the client executable missing.
                if let Some(failed) = writes.get(committed.len()) {
                    if !failed.target_path.exists() {
                        if let Some(bytes) = failed.pre_op_bytes {
                            if let Err(e) = write_bundle_file_checked(
                                app_id,
                                action,
                                &failed.target_path,
                                bytes,
                                false,
                            ) {
                                rollback_errors.push(e);
                            }
                        }
                    }
                }
                for done in committed.iter().rev() {
                    if let Err(e) = restore_pre_op_target(
                        app_id,
                        action,
                        &done.target_path,
                        done.pre_op_bytes,
                    ) {
                        rollback_errors.push(e);
                    }
                }
                if rollback_errors.is_empty() {
                    return Err(err);
                }
                return Err(format!(
                    "{err}；回滚已写入文件失败: {}",
                    rollback_errors.join("; ")
                ));
            }
        }
    }
    Ok(())
}

/// Atomically write `data` to `target_path` while classifying OS permission / sharing-violation errors
/// into structured `UI_PATCH_BLOCK_PREFIX` prompts.
pub(crate) fn write_bundle_file_checked(
    app_id: AppId,
    action: &str,
    target_path: &Path,
    data: &[u8],
    preserve_exec: bool,
) -> Result<(), String> {
    let tmp_path = stage_bundle_file_checked(app_id, action, target_path, data, preserve_exec)?;
    commit_staged_bundle_file_checked(app_id, action, &tmp_path, target_path)
}

/// Run a child process with a hard timeout, capturing stdout/stderr on helper threads so a
/// chatty child can never deadlock on full pipes. On timeout the child is killed and reaped
/// and a readable error is returned, so a hung `codesign` / `plutil` / `osascript` can never
/// leave UI localization stuck forever.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn run_command_with_timeout(
    cmd: &mut std::process::Command,
    timeout: std::time::Duration,
    label: &str,
) -> Result<std::process::Output, String> {
    use std::process::Stdio;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 {label} 失败: {e}"))?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    // Detach pipe-reader threads: if the killed child left a grandchild holding
                    // stdout/stderr open, joining could block past the timeout budget.
                    drop(stdout_handle);
                    drop(stderr_handle);
                    return Err(format!(
                        "{label}执行超时（{} 秒），已强制终止",
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                drop(stdout_handle);
                drop(stderr_handle);
                return Err(format!("等待 {label} 失败: {e}"));
            }
        }
    };
    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

/// Remove stale temp leftovers (`.tako-tmp.*`, `.tako-perm-probe.*`, `.entitlements.*.plist`,
/// and in dedicated backup dirs `.*.tmp.*` atomic-write temps) from an interrupted UI patch run.
/// Only files matching these exact prefixes are touched; user / client files are never removed.
pub(crate) fn cleanup_stale_ui_patch_temp_files(dir: &Path, include_atomic_tmp: bool) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let stale = name.starts_with(".tako-perm-probe.")
            || name.contains(".tako-tmp.")
            || (name.starts_with(".entitlements.") && name.ends_with(".plist"))
            || (include_atomic_tmp && name.starts_with('.') && name.contains(".tmp."));
        if stale {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Cleanup stale temp siblings next to a bundle target file (e.g. `app.asar`, `Info.plist`).
pub(crate) fn cleanup_stale_ui_patch_temp_siblings(target_path: &Path) {
    if let Some(parent) = target_path.parent() {
        cleanup_stale_ui_patch_temp_files(parent, false);
    }
}

/// Inspect Electron FuseV1 wire inside an executable (`Claude.exe` / macOS binary)
/// and return `Some(true)` if `EnableEmbeddedAsarIntegrityValidation` (index 4) is `'1'`,
/// `Some(false)` if `'0'`, or `None` if no FuseV1 sentinel is found.
pub fn inspect_electron_asar_integrity_fuse(exe_bytes: &[u8]) -> Option<bool> {
    if exe_bytes.len() < ELECTRON_FUSE_V1_SENTINEL.len() + 7 {
        return None;
    }
    let sentinel_len = ELECTRON_FUSE_V1_SENTINEL.len();
    for idx in 0..=exe_bytes.len().saturating_sub(sentinel_len + 7) {
        if &exe_bytes[idx..idx + sentinel_len] != ELECTRON_FUSE_V1_SENTINEL {
            continue;
        }
        let ver = exe_bytes[idx + sentinel_len];
        let len = exe_bytes[idx + sentinel_len + 1] as usize;
        let fuse_start = idx + sentinel_len + 2;
        let Some(fuse_end) = fuse_start.checked_add(len) else {
            continue;
        };
        if ver != 1 || len <= 4 || fuse_end > exe_bytes.len() {
            continue;
        }
        let fuse_slice = &exe_bytes[fuse_start..fuse_end];
        return match fuse_slice[4] {
            b'1' => Some(true),
            b'0' => Some(false),
            _ => None,
        };
    }
    None
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Patch embedded 64-char SHA-256 ASAR header hashes in a Windows PE executable (`Claude.exe`)
/// when `EnableEmbeddedAsarIntegrityValidation` fuse is active, while zeroing `OptionalHeader.CheckSum`
/// and stripping Authenticode `DataDirectory[4]` (+ trailing certificate table when at EOF) so
/// Windows loader never fails with `STATUS_INVALID_IMAGE_HASH`.
pub fn patch_windows_pe_asar_integrity(
    exe_bytes: &[u8],
    hash_replacements: &[(&str, &str)],
) -> Result<Option<Vec<u8>>, String> {
    if inspect_electron_asar_integrity_fuse(exe_bytes) != Some(true) {
        return Ok(None);
    }

    for &(old_hash, new_hash) in hash_replacements {
        if !is_valid_sha256_hex(old_hash) {
            return Err(format!("无效的原始 ASAR SHA-256 哈希长度或格式: {old_hash}"));
        }
        if !is_valid_sha256_hex(new_hash) {
            return Err(format!("无效的新 ASAR SHA-256 哈希长度或格式: {new_hash}"));
        }
    }

    if exe_bytes.len() < 0x40 || &exe_bytes[0..2] != b"MZ" {
        return Err("非合法的 Windows PE 可执行文件（缺少 MZ 头）".to_string());
    }
    let e_lfanew = u32::from_le_bytes([
        exe_bytes[0x3c],
        exe_bytes[0x3d],
        exe_bytes[0x3e],
        exe_bytes[0x3f],
    ]) as usize;
    if e_lfanew
        .checked_add(24)
        .is_none_or(|end| end > exe_bytes.len())
        || &exe_bytes[e_lfanew..e_lfanew + 4] != b"PE\0\0"
    {
        return Err("非合法的 Windows PE 可执行文件（缺少 PE\\0\\0 签名）".to_string());
    }

    let coff_hdr = e_lfanew + 4;
    let size_of_opt =
        u16::from_le_bytes([exe_bytes[coff_hdr + 16], exe_bytes[coff_hdr + 17]]) as usize;
    let opt_hdr = e_lfanew + 24;
    if size_of_opt < 68
        || opt_hdr
            .checked_add(size_of_opt)
            .is_none_or(|end| end > exe_bytes.len())
    {
        return Err("Windows PE OptionalHeader 长度不足或越界".to_string());
    }

    let magic = u16::from_le_bytes([exe_bytes[opt_hdr], exe_bytes[opt_hdr + 1]]);
    let (num_rva_off, sec_dir_off) = match magic {
        0x010b => (opt_hdr + 92, opt_hdr + 128), // PE32
        0x020b => (opt_hdr + 108, opt_hdr + 144), // PE32+
        other => {
            return Err(format!(
                "不支持的 Windows PE OptionalHeader Magic: 0x{other:04x}"
            ));
        }
    };

    let mut out = exe_bytes.to_vec();

    for &(old_hash, new_hash) in hash_replacements {
        let old_bytes = old_hash.as_bytes();
        let new_lower = new_hash.to_ascii_lowercase();
        let new_bytes = new_lower.as_bytes();
        let mut matched_positions = Vec::new();
        let mut i = 0usize;
        while i + 64 <= out.len() {
            if out[i..i + 64].eq_ignore_ascii_case(old_bytes) {
                matched_positions.push(i);
                i += 64;
            } else {
                i += 1;
            }
        }
        if matched_positions.is_empty() {
            return Err(format!(
                "未在 Windows PE 资源中找到待替换的 ASAR 完整性哈希: {old_hash}"
            ));
        }
        for pos in matched_positions {
            out[pos..pos + 64].copy_from_slice(new_bytes);
        }
    }

    // Zero OptionalHeader.CheckSum (offset 64 in both PE32 and PE32+)
    out[opt_hdr + 64..opt_hdr + 68].copy_from_slice(&[0u8; 4]);

    // Zero DataDirectory[4] (IMAGE_DIRECTORY_ENTRY_SECURITY) and strip trailing Authenticode blob
    let opt_end = opt_hdr + size_of_opt;
    if num_rva_off + 4 <= opt_end && sec_dir_off + 8 <= opt_end {
        let num_rva = u32::from_le_bytes([
            out[num_rva_off],
            out[num_rva_off + 1],
            out[num_rva_off + 2],
            out[num_rva_off + 3],
        ]);
        if num_rva > 4 {
            let cert_file_offset = u32::from_le_bytes([
                out[sec_dir_off],
                out[sec_dir_off + 1],
                out[sec_dir_off + 2],
                out[sec_dir_off + 3],
            ]) as usize;
            let cert_size = u32::from_le_bytes([
                out[sec_dir_off + 4],
                out[sec_dir_off + 5],
                out[sec_dir_off + 6],
                out[sec_dir_off + 7],
            ]) as usize;
            out[sec_dir_off..sec_dir_off + 8].copy_from_slice(&[0u8; 8]);
            if cert_file_offset > 0
                && cert_size > 0
                && cert_file_offset.checked_add(cert_size) == Some(out.len())
            {
                out.truncate(cert_file_offset);
            }
        }
    }

    // Post-condition: every replacement hash must be present and the old hash must be gone,
    // otherwise we must not hand back a PE that would still fail Electron's integrity check.
    for &(old_hash, new_hash) in hash_replacements {
        let new_lower = new_hash.to_ascii_lowercase();
        let has_new = out
            .windows(new_lower.len())
            .any(|w| w.eq_ignore_ascii_case(new_lower.as_bytes()));
        let old_lower = old_hash.to_ascii_lowercase();
        let same_hash = old_lower == new_lower;
        let has_old = out
            .windows(old_lower.len())
            .any(|w| w.eq_ignore_ascii_case(old_lower.as_bytes()));
        if !has_new || (!same_hash && has_old) {
            return Err(format!(
                "Windows PE ASAR 完整性哈希替换校验失败（新哈希存在={has_new}，旧哈希残留={has_old}）"
            ));
        }
    }

    Ok(Some(out))
}

const WINDOWS_PE_ASAR_INTEGRITY_NEEDLE: &[u8] = b"[{\"file\":";
const WINDOWS_PE_ASAR_INTEGRITY_MAX_JSON: usize = 64 * 1024;

fn normalize_pe_integrity_file_key(raw: &str) -> String {
    let mut s = raw.trim().replace('\\', "/").to_ascii_lowercase();
    while let Some(rest) = s.strip_prefix("./") {
        s = rest.to_string();
    }
    while let Some(rest) = s.strip_prefix('/') {
        s = rest.to_string();
    }
    s
}

fn expected_integrity_file_matches(entry_file: &str, expected_key: &str) -> bool {
    let entry = normalize_pe_integrity_file_key(entry_file);
    let expected = normalize_pe_integrity_file_key(expected_key);
    if entry == expected || entry.ends_with(&format!("/{expected}")) {
        return true;
    }
    entry.rsplit('/').next() == expected.rsplit('/').next()
}

fn parse_windows_pe_asar_integrity_json_at(
    bytes: &[u8],
    start: usize,
) -> Option<Vec<(String, String)>> {
    if start >= bytes.len() {
        return None;
    }
    let limit = start
        .saturating_add(WINDOWS_PE_ASAR_INTEGRITY_MAX_JSON)
        .min(bytes.len());
    let slice = &bytes[start..limit];
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;
    let mut end = None;
    for (i, &b) in slice.iter().enumerate() {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(i + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    let value: serde_json::Value = serde_json::from_slice(&slice[..end]).ok()?;
    let arr = value.as_array()?;
    let mut entries = Vec::new();
    for item in arr {
        let Some(file) = item.get("file").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(hash) = item.get("value").and_then(|v| v.as_str()) else {
            continue;
        };
        if let Some(alg) = item.get("alg").and_then(|v| v.as_str()) {
            if !alg.eq_ignore_ascii_case("sha256") {
                continue;
            }
        }
        if !is_valid_sha256_hex(hash) {
            continue;
        }
        entries.push((file.to_string(), hash.to_ascii_lowercase()));
    }
    if entries.is_empty() {
        None
    } else {
        Some(entries)
    }
}

/// Extract the Electron `ELECTRONASARINTEGRITY` JSON resource entries (`(file, sha256)`) from a
/// Windows PE executable.
pub fn extract_windows_pe_asar_integrity_entries(
    exe_bytes: &[u8],
) -> Option<Vec<(String, String)>> {
    let needle = WINDOWS_PE_ASAR_INTEGRITY_NEEDLE;
    let mut search_from = 0usize;
    while search_from + needle.len() <= exe_bytes.len() {
        let rel = exe_bytes[search_from..]
            .windows(needle.len())
            .position(|w| w == needle)?;
        let start = search_from + rel;
        if let Some(entries) = parse_windows_pe_asar_integrity_json_at(exe_bytes, start) {
            return Some(entries);
        }
        search_from = start + 1;
    }
    None
}

/// Verify that a Windows PE executable's embedded ASAR integrity payload matches the expected
/// ASAR header SHA-256 hashes. Returns `true` when the integrity fuse is disabled/absent
/// (Electron will not validate ASAR headers) or when every expected entry matches.
pub fn windows_pe_asar_integrity_matches(exe_bytes: &[u8], expected: &[(&str, &str)]) -> bool {
    if inspect_electron_asar_integrity_fuse(exe_bytes) != Some(true) {
        return true;
    }
    if let Some(entries) = extract_windows_pe_asar_integrity_entries(exe_bytes) {
        for &(file_key, expected_hash) in expected {
            let Some((_, actual)) = entries
                .iter()
                .find(|(file, _)| expected_integrity_file_matches(file, file_key))
            else {
                return false;
            };
            if !actual.eq_ignore_ascii_case(expected_hash) {
                return false;
            }
        }
        return true;
    }
    // Fallback for non-standard resources that do not expose the JSON array: the embedded hash
    // strings are still required to be present verbatim.
    expected.iter().all(|(_, hash)| {
        !hash.is_empty()
            && exe_bytes
                .windows(hash.len())
                .any(|w| w.eq_ignore_ascii_case(hash.as_bytes()))
    })
}

/// Stream-scan an executable on disk (e.g. 250 MB `claude.exe`) to verify its embedded ASAR
/// integrity payload against `expected` without loading the whole file into memory.
pub fn windows_pe_asar_integrity_matches_file(
    exe_path: &Path,
    expected: &[(&str, &str)],
) -> std::io::Result<bool> {
    let mut file = fs::File::open(exe_path)?;
    const CHUNK: usize = 4 * 1024 * 1024;
    const CARRY: usize = 8192;
    let sentinel = ELECTRON_FUSE_V1_SENTINEL;
    let needle = WINDOWS_PE_ASAR_INTEGRITY_NEEDLE;
    let mut fuse: Option<bool> = None;
    let mut entries: Option<Vec<(String, String)>> = None;
    let mut found_hashes = vec![false; expected.len()];
    let mut buf = vec![0u8; CHUNK + CARRY];
    let mut filled = 0usize;
    let mut base_offset: u64 = 0;
    // Absolute offsets of the next unexamined candidate in each scan. Candidates that fall into
    // the CARRY overlap are not re-examined, and every candidate in a window is tried (a decoy
    // `[{"file":` or a malformed fuse sentinel early in the window must not hide the real one).
    let mut next_fuse_scan_abs: u64 = 0;
    let mut next_needle_scan_abs: u64 = 0;

    loop {
        let read = file.read(&mut buf[filled..])?;
        if read == 0 {
            break;
        }
        let valid = filled + read;
        let window = &buf[..valid];
        let window_end_abs = base_offset + valid as u64;

        if fuse.is_none() {
            loop {
                if next_fuse_scan_abs < base_offset {
                    next_fuse_scan_abs = base_offset;
                }
                if next_fuse_scan_abs >= window_end_abs {
                    break;
                }
                let rel_start = (next_fuse_scan_abs - base_offset) as usize;
                let Some(rel) = window[rel_start..]
                    .windows(sentinel.len())
                    .position(|w| w == sentinel)
                else {
                    break;
                };
                let idx = rel_start + rel;
                let abs = base_offset + idx as u64;
                let start = idx + sentinel.len();
                if start + 2 > valid {
                    // Truncated at the window edge; retry once the carried bytes are read.
                    next_fuse_scan_abs = abs;
                    break;
                }
                let ver = window[start];
                let len = window[start + 1] as usize;
                if ver != 1 || len <= 4 {
                    next_fuse_scan_abs = abs + 1;
                    continue;
                }
                if start + 2 + len > valid {
                    next_fuse_scan_abs = abs;
                    break;
                }
                fuse = match window[start + 2 + 4] {
                    b'1' => Some(true),
                    b'0' => Some(false),
                    _ => None,
                };
                next_fuse_scan_abs = abs + 1;
                break;
            }
        }
        if fuse == Some(false) {
            // Integrity validation fuse is disabled: Electron never validates ASAR headers.
            return Ok(true);
        }
        if entries.is_none() {
            loop {
                if next_needle_scan_abs < base_offset {
                    next_needle_scan_abs = base_offset;
                }
                if next_needle_scan_abs >= window_end_abs {
                    break;
                }
                let rel_start = (next_needle_scan_abs - base_offset) as usize;
                if rel_start + needle.len() > valid {
                    break;
                }
                let Some(rel) = window[rel_start..]
                    .windows(needle.len())
                    .position(|w| w == needle)
                else {
                    break;
                };
                let idx = rel_start + rel;
                let abs = base_offset + idx as u64;
                next_needle_scan_abs = abs + 1;
                let mut json_buf = vec![0u8; WINDOWS_PE_ASAR_INTEGRITY_MAX_JSON];
                file.seek(SeekFrom::Start(abs))?;
                let mut json_len = 0usize;
                while json_len < json_buf.len() {
                    let r = file.read(&mut json_buf[json_len..])?;
                    if r == 0 {
                        break;
                    }
                    json_len += r;
                }
                file.seek(SeekFrom::Start(window_end_abs))?;
                if let Some(parsed) =
                    parse_windows_pe_asar_integrity_json_at(&json_buf[..json_len], 0)
                {
                    entries = Some(parsed);
                    break;
                }
            }
        }
        for (i, &(_, hash)) in expected.iter().enumerate() {
            if !found_hashes[i]
                && !hash.is_empty()
                && window
                    .windows(hash.len())
                    .any(|w| w.eq_ignore_ascii_case(hash.as_bytes()))
            {
                found_hashes[i] = true;
            }
        }
        if fuse.is_some() && entries.is_some() {
            break;
        }

        if valid <= CARRY {
            filled = valid;
        } else {
            buf.copy_within(valid - CARRY..valid, 0);
            filled = CARRY;
            base_offset += (valid - CARRY) as u64;
        }
    }

    if fuse != Some(true) {
        return Ok(true);
    }
    if let Some(entries) = entries {
        for &(file_key, expected_hash) in expected {
            let Some((_, actual)) = entries
                .iter()
                .find(|(file, _)| expected_integrity_file_matches(file, file_key))
            else {
                return Ok(false);
            };
            if !actual.eq_ignore_ascii_case(expected_hash) {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    Ok(expected
        .iter()
        .enumerate()
        .all(|(i, (_, hash))| hash.is_empty() || found_hashes[i]))
}

pub fn update_info_plist_asar_key_hash(
    plist_xml: &str,
    asar_rel_key: &str,
    new_header_sha256: &str,
) -> Option<String> {
    let asar_key = format!("<key>{asar_rel_key}</key>");
    let key_pos = plist_xml.find(&asar_key)?;
    let after_asar_key = key_pos + asar_key.len();
    let dict_end_rel = plist_xml[after_asar_key..].find("</dict>")?;
    let dict_end = after_asar_key + dict_end_rel;
    let dict_slice = &plist_xml[after_asar_key..dict_end];

    let hash_key = "<key>hash</key>";
    let hash_key_rel = dict_slice.find(hash_key)?;
    let after_hash_key = after_asar_key + hash_key_rel + hash_key.len();
    let sub_slice = &plist_xml[after_hash_key..dict_end];

    let str_open = "<string>";
    let str_close = "</string>";
    let open_rel = sub_slice.find(str_open)?;
    let val_start = after_hash_key + open_rel + str_open.len();
    let close_rel = plist_xml[val_start..dict_end].find(str_close)?;
    let val_end = val_start + close_rel;

    let mut updated = String::with_capacity(plist_xml.len());
    updated.push_str(&plist_xml[..val_start]);
    updated.push_str(new_header_sha256);
    updated.push_str(&plist_xml[val_end..]);
    Some(updated)
}

fn find_matching_dict_body(xml: &str, open_dict_pos: usize) -> Option<(&str, usize)> {
    let open_end_rel = xml[open_dict_pos..].find('>')?;
    let body_start = open_dict_pos + open_end_rel + 1;
    let mut depth = 1usize;
    let mut cursor = body_start;
    while cursor < xml.len() {
        let next_lt = xml[cursor..].find('<')? + cursor;
        if xml[next_lt..].starts_with("</dict>") {
            depth -= 1;
            if depth == 0 {
                return Some((&xml[body_start..next_lt], next_lt + "</dict>".len()));
            }
            cursor = next_lt + "</dict>".len();
        } else if xml[next_lt..].starts_with("<dict") {
            let after = next_lt + "<dict".len();
            let boundary = xml
                .as_bytes()
                .get(after)
                .is_some_and(|&b| b == b'>' || b == b'/' || b.is_ascii_whitespace());
            if boundary {
                let close_gt = xml[next_lt..].find('>')? + next_lt;
                if !xml[next_lt + 1..close_gt].trim().ends_with('/') {
                    depth += 1;
                }
                cursor = close_gt + 1;
            } else {
                cursor = next_lt + 1;
            }
        } else {
            cursor = next_lt + 1;
        }
    }
    None
}

fn extract_plist_string_for_key(dict_body: &str, key: &str) -> Option<String> {
    let needle = format!("<key>{key}</key>");
    let pos = dict_body.find(&needle)?;
    let rest = &dict_body[pos + needle.len()..];
    let open = rest.find("<string>")?;
    let after_open = &rest[open + "<string>".len()..];
    let close = after_open.find("</string>")?;
    Some(after_open[..close].trim().to_string())
}

/// Compute Electron macOS `kIntegrityDictionaryDigest` (SHA-256 over sorted
/// `ElectronAsarIntegrity` entries: `key + algorithm + hash`), matching
/// Electron's `shell/common/asar/integrity_digest.mm::IsIntegrityDictionaryValid`.
pub fn compute_electron_asar_integrity_digest_from_plist_xml(plist_xml: &str) -> Option<[u8; 32]> {
    let root_key = "<key>ElectronAsarIntegrity</key>";
    let root_key_pos = plist_xml.find(root_key)?;
    let after_root_key = root_key_pos + root_key.len();
    let outer_dict_rel = plist_xml[after_root_key..].find("<dict>")?;
    let outer_dict_pos = after_root_key + outer_dict_rel;
    let (outer_body, _) = find_matching_dict_body(plist_xml, outer_dict_pos)?;

    let mut entries: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut cursor = 0usize;
    while cursor < outer_body.len() {
        let Some(k_rel) = outer_body[cursor..].find("<key>") else {
            break;
        };
        let k_start = cursor + k_rel + "<key>".len();
        let Some(k_end_rel) = outer_body[k_start..].find("</key>") else {
            break;
        };
        let rel_path_key = outer_body[k_start..k_start + k_end_rel].trim().to_string();
        let after_k = k_start + k_end_rel + "</key>".len();
        let Some(d_rel) = outer_body[after_k..].find("<dict>") else {
            break;
        };
        let d_pos = after_k + d_rel;
        let Some((entry_body, entry_after)) = find_matching_dict_body(outer_body, d_pos) else {
            break;
        };
        if let (Some(alg), Some(hash)) = (
            extract_plist_string_for_key(entry_body, "algorithm"),
            extract_plist_string_for_key(entry_body, "hash"),
        ) {
            entries.insert(rel_path_key, (alg, hash));
        }
        cursor = entry_after;
    }

    if entries.is_empty() {
        return None;
    }

    let mut hasher = Sha256::new();
    for (k, (alg, hash)) in entries {
        hasher.update(k.as_bytes());
        hasher.update(alg.as_bytes());
        hasher.update(hash.as_bytes());
    }
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    Some(out)
}

pub fn compute_electron_asar_integrity_digest_from_plist_file(
    plist_path: &Path,
) -> Result<Option<[u8; 32]>, String> {
    if !plist_path.is_file() {
        return Ok(None);
    }
    let raw = fs::read(plist_path)
        .map_err(|e| format!("读取 {} 失败: {e}", plist_path.display()))?;
    if let Ok(xml) = std::str::from_utf8(&raw) {
        return Ok(compute_electron_asar_integrity_digest_from_plist_xml(xml));
    }
    #[cfg(target_os = "macos")]
    if raw.starts_with(b"bplist00") {
        let mut cmd = std::process::Command::new("/usr/bin/plutil");
        cmd.args(["-convert", "xml1", "-o", "-"]).arg(plist_path);
        let out = run_command_with_timeout(
            &mut cmd,
            std::time::Duration::from_secs(30),
            "plutil 转换二进制 Info.plist",
        )
        .map_err(|e| format!("转换二进制 Info.plist 失败: {e}"))?;
        if out.status.success() {
            if let Ok(xml) = std::str::from_utf8(&out.stdout) {
                return Ok(compute_electron_asar_integrity_digest_from_plist_xml(xml));
            }
        }
    }
    Ok(None)
}

/// Find active (`used == 1 && version == 1`) Electron `__asar_integrity` digest slots in a byte slice.
pub fn find_active_electron_integrity_digest_slots_in_slice(
    data: &[u8],
) -> Vec<(usize, [u8; 32])> {
    const SLOT_LEN: usize = 66;
    if data.len() < SLOT_LEN {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + SLOT_LEN <= data.len() {
        if let Some(rel) = data[pos..].windows(32).position(|w| w == ELECTRON_INTEGRITY_DIGEST_SENTINEL) {
            let idx = pos + rel;
            if idx + SLOT_LEN <= data.len() && data[idx + 32] == 1 && data[idx + 33] == 1 {
                let mut digest = [0u8; 32];
                digest.copy_from_slice(&data[idx + 34..idx + 66]);
                out.push((idx, digest));
            }
            pos = idx + 1;
        } else {
            break;
        }
    }
    out
}

/// Stream-scan a large Electron Framework Mach-O binary (e.g. 430 MB Universal binary)
/// using a 4 MiB sliding window with 66-byte overlap so memory stays tiny while finding all slices.
pub fn scan_active_electron_integrity_digest_slots(
    file_path: &Path,
) -> Result<Vec<(u64, [u8; 32])>, String> {
    const CHUNK_SIZE: usize = 4 * 1024 * 1024;
    const OVERLAP: usize = 66;
    let mut f = fs::File::open(file_path)
        .map_err(|e| format!("打开 {} 失败: {e}", file_path.display()))?;
    let mut buf = vec![0u8; CHUNK_SIZE + OVERLAP];
    let mut carry = 0usize;
    let mut file_offset: u64 = 0;
    let mut results: Vec<(u64, [u8; 32])> = Vec::new();

    loop {
        let mut read_total = 0usize;
        while read_total < CHUNK_SIZE {
            let n = f
                .read(&mut buf[carry + read_total..carry + CHUNK_SIZE])
                .map_err(|e| format!("读取 {} 失败: {e}", file_path.display()))?;
            if n == 0 {
                break;
            }
            read_total += n;
        }
        let valid_len = carry + read_total;
        if valid_len < OVERLAP {
            break;
        }

        let base_off = file_offset.saturating_sub(carry as u64);
        for (rel_off, digest) in find_active_electron_integrity_digest_slots_in_slice(&buf[..valid_len]) {
            let abs_off = base_off + rel_off as u64;
            if !results.iter().any(|(prev, _)| *prev == abs_off) {
                results.push((abs_off, digest));
            }
        }

        file_offset += read_total as u64;
        if read_total < CHUNK_SIZE {
            break;
        }
        buf.copy_within(valid_len - OVERLAP..valid_len, 0);
        carry = OVERLAP;
    }

    Ok(results)
}

/// Patch the 32-byte digest at each active sentinel offset in-place (APFS copy-on-write friendly).
pub fn patch_electron_integrity_digest_slots_in_file(
    app_id: AppId,
    action: &str,
    file_path: &Path,
    sentinel_offsets: &[u64],
    new_digest: &[u8; 32],
) -> Result<(), String> {
    if sentinel_offsets.is_empty() {
        return Ok(());
    }
    let mut f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(file_path)
        .map_err(|e| map_bundle_io_err(app_id, action, file_path, "打开框架二进制", e))?;

    for &off in sentinel_offsets {
        f.seek(SeekFrom::Start(off + 34))
            .map_err(|e| map_bundle_io_err(app_id, action, file_path, "定位完整性槽位", e))?;
        f.write_all(new_digest)
            .map_err(|e| map_bundle_io_err(app_id, action, file_path, "写入完整性摘要", e))?;
    }
    f.sync_all()
        .map_err(|e| map_bundle_io_err(app_id, action, file_path, "同步框架二进制", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn build_synthetic_pe(is_pe32_plus: bool, fuse_char: Option<u8>, hashes: &[&str], cert: &[u8]) -> Vec<u8> {
        let e_lfanew = 0x80usize;
        let size_of_opt = if is_pe32_plus { 240usize } else { 224usize };
        let mut buf = vec![0u8; e_lfanew + 24 + size_of_opt + 64];
        buf[0..2].copy_from_slice(b"MZ");
        buf[0x3c..0x40].copy_from_slice(&(e_lfanew as u32).to_le_bytes());
        buf[e_lfanew..e_lfanew + 4].copy_from_slice(b"PE\0\0");
        let coff = e_lfanew + 4;
        buf[coff + 16..coff + 18].copy_from_slice(&(size_of_opt as u16).to_le_bytes());
        let opt = e_lfanew + 24;
        let magic: u16 = if is_pe32_plus { 0x020b } else { 0x010b };
        buf[opt..opt + 2].copy_from_slice(&magic.to_le_bytes());
        // Non-zero checksum
        buf[opt + 64..opt + 68].copy_from_slice(&0xdead_beefu32.to_le_bytes());

        let (num_rva_off, sec_off) = if is_pe32_plus {
            (opt + 108, opt + 144)
        } else {
            (opt + 92, opt + 128)
        };
        buf[num_rva_off..num_rva_off + 4].copy_from_slice(&16u32.to_le_bytes());

        if let Some(fc) = fuse_char {
            buf.extend_from_slice(ELECTRON_FUSE_V1_SENTINEL);
            buf.push(1); // version 1
            buf.push(8); // length 8
            buf.extend_from_slice(&[b'0', b'0', b'1', b'0', fc, b'0', b'0', b'0']);
        }

        for h in hashes {
            buf.extend_from_slice(br#"{"file":"resources\\asar","value":""#);
            buf.extend_from_slice(h.as_bytes());
            buf.extend_from_slice(b"\"}");
        }

        if !cert.is_empty() {
            let cert_off = buf.len() as u32;
            let cert_len = cert.len() as u32;
            buf[sec_off..sec_off + 4].copy_from_slice(&cert_off.to_le_bytes());
            buf[sec_off + 4..sec_off + 8].copy_from_slice(&cert_len.to_le_bytes());
            buf.extend_from_slice(cert);
        }

        buf
    }

    /// Build a PE32+ executable carrying Electron's real `ELECTRONASARINTEGRITY` JSON resource.
    fn build_realistic_windows_pe(
        fuse_char: Option<u8>,
        app_hash: &str,
        ion_hash: &str,
        pad_len: usize,
        cert: &[u8],
    ) -> Vec<u8> {
        let e_lfanew = 0x80usize;
        let size_of_opt = 240usize;
        let mut buf = vec![0u8; e_lfanew + 24 + size_of_opt + 64];
        buf[0..2].copy_from_slice(b"MZ");
        buf[0x3c..0x40].copy_from_slice(&(e_lfanew as u32).to_le_bytes());
        buf[e_lfanew..e_lfanew + 4].copy_from_slice(b"PE\0\0");
        let coff = e_lfanew + 4;
        buf[coff + 16..coff + 18].copy_from_slice(&(size_of_opt as u16).to_le_bytes());
        let opt = e_lfanew + 24;
        buf[opt..opt + 2].copy_from_slice(&0x020bu16.to_le_bytes());
        buf[opt + 64..opt + 68].copy_from_slice(&0xdead_beefu32.to_le_bytes());
        buf[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes());
        let sec_off = opt + 144;

        if let Some(fc) = fuse_char {
            buf.extend_from_slice(ELECTRON_FUSE_V1_SENTINEL);
            buf.push(1);
            buf.push(9);
            buf.extend_from_slice(&[b'0', b'1', b'0', b'0', fc, b'1', b'0', b'0', b'1']);
        }
        if pad_len > 0 {
            buf.resize(buf.len() + pad_len, 0u8);
        }
        let integrity = format!(
            r#"[{{"file":"resources\\app.asar","alg":"SHA256","value":"{app_hash}"}},{{"file":"resources\\ion-dist.asar","alg":"SHA256","value":"{ion_hash}"}}]"#
        );
        buf.extend_from_slice(integrity.as_bytes());
        if !cert.is_empty() {
            let cert_off = buf.len() as u32;
            let cert_len = cert.len() as u32;
            buf[sec_off..sec_off + 4].copy_from_slice(&cert_off.to_le_bytes());
            buf[sec_off + 4..sec_off + 8].copy_from_slice(&cert_len.to_le_bytes());
            buf.extend_from_slice(cert);
        }
        buf
    }

    #[test]
    fn block_error_roundtrip_and_os_classification() {
        let p = PathBuf::from("/Applications/Claude.app/Contents/Resources/app.asar");
        let eperm = std::io::Error::from_raw_os_error(1);
        let prompt = classify_io_error_for_os("macos", AppId::Claude, "patch", &p, &eperm).unwrap();
        assert_eq!(prompt.kind, UiPatchBlockKind::MacosAppManagement);
        assert_eq!(prompt.app_id, AppId::Claude);

        let formatted = format_ui_patch_block_error(&prompt);
        assert!(formatted.starts_with(UI_PATCH_BLOCK_PREFIX));
        let parsed = parse_ui_patch_block_error(&formatted).unwrap();
        assert_eq!(parsed, prompt);

        // Also parses cleanly when wrapped with outer Tauri context prefix
        let wrapped = format!("执行界面汉化失败: {formatted}");
        assert_eq!(parse_ui_patch_block_error(&wrapped).unwrap(), prompt);

        let win_path = PathBuf::from(r"C:\Users\demo\AppData\Local\AnthropicClaude\app-1.0.0\resources\app.asar");
        let lock_err = std::io::Error::from_raw_os_error(32);
        let lock_prompt =
            classify_io_error_for_os("windows", AppId::Claude, "patch", &win_path, &lock_err)
                .unwrap();
        assert_eq!(lock_prompt.kind, UiPatchBlockKind::WindowsFileLock);

        let uac_err = std::io::Error::from_raw_os_error(5);
        let uac_prompt =
            classify_io_error_for_os("windows", AppId::Antigravity, "restore", &win_path, &uac_err)
                .unwrap();
        assert_eq!(uac_prompt.kind, UiPatchBlockKind::WindowsUac);
    }

    #[test]
    fn windows_pe_fuse_and_authenticode_strip_pe32_and_pe32_plus() {
        let h_old_1 = &"A".repeat(64);
        let h_old_2 = &"b".repeat(64);
        let h_new_1 = &"1".repeat(64);
        let h_new_2 = &"2".repeat(64);
        let fake_cert = vec![0x30u8; 48];

        // Fuse = '0' -> untouched None
        let exe_off = build_synthetic_pe(true, Some(b'0'), &[h_old_1], &fake_cert);
        assert_eq!(inspect_electron_asar_integrity_fuse(&exe_off), Some(false));
        assert_eq!(
            patch_windows_pe_asar_integrity(&exe_off, &[(h_old_1, h_new_1)]).unwrap(),
            None
        );

        // No fuse -> None
        let exe_nofuse = build_synthetic_pe(false, None, &[h_old_1], &fake_cert);
        assert_eq!(inspect_electron_asar_integrity_fuse(&exe_nofuse), None);
        assert_eq!(
            patch_windows_pe_asar_integrity(&exe_nofuse, &[(h_old_1, h_new_1)]).unwrap(),
            None
        );

        // PE32+ and PE32 with Fuse = '1' -> hashes replaced, CheckSum=0, DataDirectory[4]=0, trailing cert truncated
        for is_64 in [true, false] {
            let exe_on = build_synthetic_pe(is_64, Some(b'1'), &[h_old_1, h_old_2], &fake_cert);
            assert_eq!(inspect_electron_asar_integrity_fuse(&exe_on), Some(true));
            let patched = patch_windows_pe_asar_integrity(
                &exe_on,
                &[(h_old_1, h_new_1), (h_old_2, h_new_2)],
            )
            .unwrap()
            .expect("must patch when fuse is enabled");

            assert_eq!(patched.len(), exe_on.len() - fake_cert.len());
            let opt = 0x80 + 24;
            assert_eq!(&patched[opt + 64..opt + 68], &[0, 0, 0, 0]);
            let sec_off = if is_64 { opt + 144 } else { opt + 128 };
            assert_eq!(&patched[sec_off..sec_off + 8], &[0u8; 8]);
            let patched_str = String::from_utf8_lossy(&patched);
            assert!(patched_str.contains(h_new_1));
            assert!(patched_str.contains(h_new_2));
            assert!(!patched_str.contains(h_old_1));

            // Replacing a hash with itself (case-insensitive) must not trip the post-check.
            let same = patch_windows_pe_asar_integrity(&exe_on, &[(h_old_1, h_old_1)]).unwrap();
            assert!(same.is_some());
        }
    }

    #[test]
    fn windows_pe_integrity_payload_matches_and_stream_scans_large_exe() {
        let clean_app = "4".repeat(64);
        let clean_ion = "5".repeat(64);
        let patched_app = "6".repeat(64);
        let patched_ion = "7".repeat(64);
        let fake_cert = vec![0x30u8; 64];

        let exe_clean = build_realistic_windows_pe(
            Some(b'1'),
            &clean_app,
            &clean_ion,
            5 * 1024 * 1024, // cross the 4 MiB streaming chunk boundary
            &fake_cert,
        );
        assert!(windows_pe_asar_integrity_matches(
            &exe_clean,
            &[
                ("resources/app.asar", &clean_app),
                ("resources/ion-dist.asar", &clean_ion),
            ]
        ));
        assert!(!windows_pe_asar_integrity_matches(
            &exe_clean,
            &[
                ("resources/app.asar", &patched_app),
                ("resources/ion-dist.asar", &patched_ion),
            ]
        ));

        // Fuse off -> no integrity validation -> always considered consistent.
        let exe_fuse_off =
            build_realistic_windows_pe(Some(b'0'), &clean_app, &clean_ion, 0, &fake_cert);
        assert!(windows_pe_asar_integrity_matches(
            &exe_fuse_off,
            &[("resources/app.asar", &patched_app)]
        ));

        let patched = patch_windows_pe_asar_integrity(
            &exe_clean,
            &[
                (&clean_app, &patched_app),
                (&clean_ion, &patched_ion),
            ],
        )
        .unwrap()
        .expect("fuse=1 must return patched bytes");
        assert!(windows_pe_asar_integrity_matches(
            &patched,
            &[
                ("resources/app.asar", &patched_app),
                ("resources/ion-dist.asar", &patched_ion),
            ]
        ));
        assert!(!windows_pe_asar_integrity_matches(
            &patched,
            &[("resources/app.asar", &clean_app)]
        ));

        let tmp = std::env::temp_dir().join(format!(
            "tako_test_pe_integrity_{}_{:08x}.exe",
            std::process::id(),
            rand::random::<u32>()
        ));
        fs::write(&tmp, &exe_clean).unwrap();
        assert!(windows_pe_asar_integrity_matches_file(
            &tmp,
            &[("resources/app.asar", &clean_app)]
        )
        .unwrap());
        assert!(!windows_pe_asar_integrity_matches_file(
            &tmp,
            &[("resources/app.asar", &patched_app)]
        )
        .unwrap());
        fs::write(&tmp, &patched).unwrap();
        assert!(windows_pe_asar_integrity_matches_file(
            &tmp,
            &[
                ("resources/app.asar", &patched_app),
                ("resources/ion-dist.asar", &patched_ion),
            ]
        )
        .unwrap());
        let _ = fs::remove_file(&tmp);
    }

    #[cfg(unix)]
    #[test]
    fn staged_bundle_commit_rolls_back_committed_files_on_failure() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = std::env::temp_dir().join(format!(
            "tako_test_staged_commit_{}_{:08x}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let dir1 = tmp.join("d1");
        let dir2 = tmp.join("d2");
        fs::create_dir_all(&dir1).unwrap();
        fs::create_dir_all(&dir2).unwrap();
        let target1 = dir1.join("app.asar");
        let target2 = dir2.join("ion-dist.asar");
        let created_target = dir1.join("created-exe.bin");
        fs::write(&target1, b"old-app").unwrap();
        fs::write(&target2, b"old-ion").unwrap();

        let tmp1 =
            stage_bundle_file_checked(AppId::Claude, "patch", &target1, b"new-app", false).unwrap();
        let tmp_created = stage_bundle_file_checked(
            AppId::Claude,
            "patch",
            &created_target,
            b"new-exe",
            false,
        )
        .unwrap();
        let tmp2 =
            stage_bundle_file_checked(AppId::Claude, "patch", &target2, b"new-ion", false).unwrap();

        // Make the last target's directory read-only so its rename fails at commit time.
        fs::set_permissions(&dir2, fs::Permissions::from_mode(0o555)).unwrap();
        let writes = [
            StagedBundleWrite {
                tmp_path: tmp1.clone(),
                target_path: target1.clone(),
                pre_op_bytes: Some(b"old-app"),
            },
            StagedBundleWrite {
                tmp_path: tmp_created.clone(),
                target_path: created_target.clone(),
                pre_op_bytes: None,
            },
            StagedBundleWrite {
                tmp_path: tmp2.clone(),
                target_path: target2.clone(),
                pre_op_bytes: Some(b"old-ion"),
            },
        ];
        let err = commit_staged_bundle_writes_checked(AppId::Claude, "patch", &writes)
            .expect_err("commit into read-only dir must fail");
        assert!(!err.is_empty());

        // First target must be rolled back to its pre-op bytes; a newly created target must be
        // removed again; the failed target stays untouched.
        assert_eq!(fs::read(&target1).unwrap(), b"old-app");
        assert!(
            !created_target.exists(),
            "target that did not exist before must be removed on rollback"
        );
        assert_eq!(fs::read(&target2).unwrap(), b"old-ion");
        assert!(!tmp1.exists(), "staged temp must be removed after rollback");
        assert!(!tmp_created.exists(), "staged temp must be removed after rollback");

        let _ = fs::set_permissions(&dir2, fs::Permissions::from_mode(0o755));
        // The read-only directory prevented best-effort temp cleanup for the failed target.
        let _ = fs::remove_file(&tmp2);
        let _ = fs::remove_dir_all(&tmp);
    }

    const PE32_PLUS_HEADER_LEN: usize = 0x80 + 24 + 240 + 64;

    fn build_pe_skeleton() -> Vec<u8> {
        let e_lfanew = 0x80usize;
        let size_of_opt = 240usize;
        let mut buf = vec![0u8; e_lfanew + 24 + size_of_opt + 64];
        buf[0..2].copy_from_slice(b"MZ");
        buf[0x3c..0x40].copy_from_slice(&(e_lfanew as u32).to_le_bytes());
        buf[e_lfanew..e_lfanew + 4].copy_from_slice(b"PE\0\0");
        let coff = e_lfanew + 4;
        buf[coff + 16..coff + 18].copy_from_slice(&(size_of_opt as u16).to_le_bytes());
        let opt = e_lfanew + 24;
        buf[opt..opt + 2].copy_from_slice(&0x020bu16.to_le_bytes());
        buf[opt + 64..opt + 68].copy_from_slice(&0xdead_beefu32.to_le_bytes());
        buf[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes());
        buf
    }

    fn write_at_offset(buf: &mut Vec<u8>, offset: usize, data: &[u8]) {
        if buf.len() < offset + data.len() {
            buf.resize(offset + data.len(), 0);
        }
        buf[offset..offset + data.len()].copy_from_slice(data);
    }

    fn finalize_pe_with_cert(mut buf: Vec<u8>, cert: &[u8]) -> Vec<u8> {
        let opt = 0x80 + 24;
        let sec_off = opt + 144;
        let cert_off = buf.len() as u32;
        let cert_len = cert.len() as u32;
        buf[sec_off..sec_off + 4].copy_from_slice(&cert_off.to_le_bytes());
        buf[sec_off + 4..sec_off + 8].copy_from_slice(&cert_len.to_le_bytes());
        buf.extend_from_slice(cert);
        buf
    }

    fn fuse_v1_block(fuse_char: u8) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(ELECTRON_FUSE_V1_SENTINEL);
        v.push(1);
        v.push(9);
        v.extend_from_slice(&[b'0', b'1', b'0', b'0', fuse_char, b'1', b'0', b'0', b'1']);
        v
    }

    #[test]
    fn windows_pe_streaming_verifier_scans_all_candidates_across_chunks_and_carry() {
        let app_h = "a".repeat(64);
        let ion_h = "b".repeat(64);
        let real_json = format!(
            r#"[{{"file":"resources\\app.asar","alg":"SHA256","value":"{app_h}"}},{{"file":"resources\\ion-dist.asar","alg":"SHA256","value":"{ion_h}"}}]"#
        );
        let decoy_json = br#"[{"file":"decoy.js","size":42}]"#;
        let mut decoy_sentinel = Vec::new();
        decoy_sentinel.extend_from_slice(ELECTRON_FUSE_V1_SENTINEL);
        decoy_sentinel.push(2); // invalid FuseV1 version
        decoy_sentinel.push(9);
        decoy_sentinel.extend_from_slice(b"000000000");
        let cert = vec![0x30u8; 64];
        let swapped = [
            ("resources/app.asar", ion_h.as_str()),
            ("resources/ion-dist.asar", app_h.as_str()),
        ];
        let matching = [
            ("resources/app.asar", app_h.as_str()),
            ("resources/ion-dist.asar", ion_h.as_str()),
        ];

        // Case 1: decoy `[{"file":` in the same window before the real integrity JSON.
        let mut buf = build_pe_skeleton();
        write_at_offset(&mut buf, PE32_PLUS_HEADER_LEN, &fuse_v1_block(b'1'));
        write_at_offset(&mut buf, 1024, decoy_json);
        write_at_offset(&mut buf, 2048, real_json.as_bytes());
        let exe = finalize_pe_with_cert(buf, &cert);
        assert!(windows_pe_asar_integrity_matches(&exe, &matching));
        assert!(
            !windows_pe_asar_integrity_matches(&exe, &swapped),
            "real JSON must be parsed even when a decoy needle appears earlier in the window"
        );

        // Case 2: decoy in the 8 KiB CARRY region of the first 4 MiB+8 KiB window, real JSON
        // right after it (inside the next window).
        let carry_start = 4 * 1024 * 1024 + 6 * 1024;
        let mut buf = build_pe_skeleton();
        write_at_offset(&mut buf, PE32_PLUS_HEADER_LEN, &fuse_v1_block(b'1'));
        write_at_offset(&mut buf, carry_start, decoy_json);
        write_at_offset(&mut buf, carry_start + 1024, real_json.as_bytes());
        let exe2 = finalize_pe_with_cert(buf, &cert);
        assert!(!windows_pe_asar_integrity_matches(&exe2, &swapped));
        let tmp = std::env::temp_dir().join(format!(
            "tako_test_pe_decoy_{}_{:08x}.exe",
            std::process::id(),
            rand::random::<u32>()
        ));
        fs::write(&tmp, &exe2).unwrap();
        assert!(!windows_pe_asar_integrity_matches_file(&tmp, &swapped).unwrap());
        assert!(windows_pe_asar_integrity_matches_file(&tmp, &matching).unwrap());

        // Case 3: invalid fuse sentinel decoy before the real fuse sentinel in the carry region.
        let mut buf = build_pe_skeleton();
        write_at_offset(&mut buf, carry_start, &decoy_sentinel);
        write_at_offset(&mut buf, carry_start + 256, &fuse_v1_block(b'1'));
        write_at_offset(&mut buf, carry_start + 1024, real_json.as_bytes());
        let exe3 = finalize_pe_with_cert(buf, &cert);
        fs::write(&tmp, &exe3).unwrap();
        assert!(
            !windows_pe_asar_integrity_matches_file(&tmp, &swapped).unwrap(),
            "real fuse sentinel after an invalid decoy sentinel must still be detected"
        );
        assert!(windows_pe_asar_integrity_matches_file(&tmp, &matching).unwrap());

        // Case 4: fuse disabled ('0') short-circuits to consistent even with mismatched hashes.
        let mut buf = build_pe_skeleton();
        write_at_offset(&mut buf, PE32_PLUS_HEADER_LEN, &fuse_v1_block(b'0'));
        write_at_offset(&mut buf, 1024, real_json.as_bytes());
        let exe4 = finalize_pe_with_cert(buf, &cert);
        fs::write(&tmp, &exe4).unwrap();
        assert!(windows_pe_asar_integrity_matches_file(&tmp, &swapped).unwrap());
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn electron_45_macos_integrity_digest_matches_and_patches_dual_slice_binary() {
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
  <dict>
    <key>CFBundleName</key>
    <string>Claude</string>
    <key>ElectronAsarIntegrity</key>
    <dict>
      <key>Resources/ion-dist.asar</key>
      <dict>
        <key>algorithm</key>
        <string>SHA256</string>
        <key>hash</key>
        <string>d5979d6a0132864aeb35885e3713d97152635b7f01cd722785c7541fd6f3b53c</string>
      </dict>
      <key>Resources/app.asar</key>
      <dict>
        <key>algorithm</key>
        <string>SHA256</string>
        <key>hash</key>
        <string>9648266b57e9b91c57074d9bd95e0f906c83e6ed93d0e026b61058c313ca8c3d</string>
      </dict>
    </dict>
  </dict>
</plist>"#;

        let digest = compute_electron_asar_integrity_digest_from_plist_xml(plist)
            .expect("must compute digest");
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        // Exact SHA-256 verified against Claude Desktop v6.28899.6 Electron 45.3.3 binary
        assert_eq!(
            hex,
            "24c28216c8b8102cd7442e679aaeb0e4d8b717da4de41efbfefa0c6e4c809ff7"
        );

        let updated_plist = update_info_plist_asar_key_hash(
            &update_info_plist_asar_key_hash(
                plist,
                "Resources/app.asar",
                "1afff34b688aea7421a514bfd4753f5c39e22fb6faa945c987de8ee87bd38527",
            )
            .unwrap(),
            "Resources/ion-dist.asar",
            "f3f36783816ee1e56b3d85c2d9ff4840ce782b246bb1712f9b861f59b7d535c2",
        )
        .unwrap();
        let new_digest = compute_electron_asar_integrity_digest_from_plist_xml(&updated_plist)
            .expect("must compute updated digest");
        let new_hex: String = new_digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            new_hex,
            "ac2cfe3d0ecf1ddb97c49274bf2e108dd2634aea3943cf8504e9a83816c444e7"
        );

        // Synthetic universal binary with 2 active slots + 1 unused slot
        let mut fake_fw = vec![0xAAu8; 1024];
        for off in [100usize, 700usize] {
            fake_fw[off..off + 32].copy_from_slice(ELECTRON_INTEGRITY_DIGEST_SENTINEL);
            fake_fw[off + 32] = 1;
            fake_fw[off + 33] = 1;
            fake_fw[off + 34..off + 66].copy_from_slice(&digest);
        }
        // Inactive slot (used == 0) must be ignored
        fake_fw[400..432].copy_from_slice(ELECTRON_INTEGRITY_DIGEST_SENTINEL);
        fake_fw[432] = 0;
        fake_fw[433] = 1;

        let tmp = std::env::temp_dir().join(format!(
            "tako_test_electron_fw_digest_{}.bin",
            std::process::id()
        ));
        fs::write(&tmp, &fake_fw).unwrap();
        let slots = scan_active_electron_integrity_digest_slots(&tmp).unwrap();
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0], (100, digest));
        assert_eq!(slots[1], (700, digest));

        let offsets: Vec<u64> = slots.iter().map(|(o, _)| *o).collect();
        patch_electron_integrity_digest_slots_in_file(
            AppId::Claude,
            "patch",
            &tmp,
            &offsets,
            &new_digest,
        )
        .unwrap();

        let after_slots = scan_active_electron_integrity_digest_slots(&tmp).unwrap();
        assert_eq!(after_slots.len(), 2);
        assert_eq!(after_slots[0], (100, new_digest));
        assert_eq!(after_slots[1], (700, new_digest));
        let _ = fs::remove_file(&tmp);
    }

    #[cfg(unix)]
    #[test]
    fn run_command_with_timeout_returns_output_and_kills_hung_child() {
        let mut ok_cmd = std::process::Command::new("/bin/sh");
        ok_cmd.args(["-c", "printf hello; printf oops >&2"]);
        let out = run_command_with_timeout(
            &mut ok_cmd,
            std::time::Duration::from_secs(5),
            "测试命令",
        )
        .expect("short command must succeed");
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout), "hello");
        assert_eq!(String::from_utf8_lossy(&out.stderr), "oops");

        let mut hung_cmd = std::process::Command::new("/bin/sh");
        hung_cmd.args(["-c", "sleep 30"]);
        let started = std::time::Instant::now();
        let err = run_command_with_timeout(
            &mut hung_cmd,
            std::time::Duration::from_millis(200),
            "卡死子进程",
        )
        .expect_err("hung command must time out");
        assert!(err.contains("执行超时"), "unexpected timeout error: {err}");
        assert!(err.contains("卡死子进程"), "label missing from error: {err}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "timeout must kill the child promptly, elapsed {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn cleanup_stale_ui_patch_temp_files_removes_only_tako_leftovers() {
        let tmp = std::env::temp_dir().join(format!(
            "tako_test_cleanup_temps_{}_{:08x}",
            std::process::id(),
            rand::random::<u32>()
        ));
        fs::create_dir_all(&tmp).unwrap();
        for name in [
            ".app.asar.tako-tmp.123.deadbeef",
            ".tako-perm-probe.123.deadbeef",
            ".entitlements.123.plist",
            ".patch-meta.json.tmp.123.deadbeef",
        ] {
            fs::write(tmp.join(name), b"temp").unwrap();
        }
        fs::write(tmp.join("app.asar.orig"), b"orig").unwrap();
        fs::write(tmp.join("user-note.txt"), b"keep").unwrap();

        cleanup_stale_ui_patch_temp_files(&tmp, false);
        assert!(!tmp.join(".app.asar.tako-tmp.123.deadbeef").exists());
        assert!(!tmp.join(".tako-perm-probe.123.deadbeef").exists());
        assert!(!tmp.join(".entitlements.123.plist").exists());
        assert!(
            tmp.join(".patch-meta.json.tmp.123.deadbeef").exists(),
            "bundle-level cleanup must not touch atomic-write temps"
        );
        assert!(tmp.join("app.asar.orig").exists());
        assert!(tmp.join("user-note.txt").exists());

        cleanup_stale_ui_patch_temp_files(&tmp, true);
        assert!(!tmp.join(".patch-meta.json.tmp.123.deadbeef").exists());
        assert!(tmp.join("app.asar.orig").exists());
        assert!(tmp.join("user-note.txt").exists());
        let _ = fs::remove_dir_all(&tmp);
    }
}
