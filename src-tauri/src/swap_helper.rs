//! L3 Cross-Platform Atomic Executable Replacement & Windows `--internal-swap-helper`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
const WINDOWS_SWAP_MAX_RETRIES: usize = 40;
#[cfg(target_os = "windows")]
const WINDOWS_SWAP_BACKOFF_MS: u64 = 100;
const PARENT_EXIT_WAIT_MAX_MS: u64 = 4_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SwapPlan {
    pub target_exe: PathBuf,
    pub staged_exe: PathBuf,
    pub prev_backup_exe: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_pid: Option<u32>,
}

#[cfg(unix)]
fn set_executable_mode(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("设置可执行权限 {} 失败: {e}", path.display()))
}

#[cfg(not(unix))]
fn set_executable_mode(_path: &Path) -> Result<(), String> { Ok(()) }

fn copy_and_sync_file(src: &Path, dst: &Path, executable: bool) -> Result<(), String> {
    let parent = dst.parent().ok_or_else(|| format!("目标路径缺少父目录: {}", dst.display()))?;
    fs::create_dir_all(parent).map_err(|e| format!("创建目录 {} 失败: {e}", parent.display()))?;
    let copy_res = (|| -> Result<(), String> {
        let src_f = fs::File::open(src).map_err(|e| format!("打开源文件 {} 失败: {e}", src.display()))?;
        let dst_f = fs::File::create(dst).map_err(|e| format!("创建目标文件 {} 失败: {e}", dst.display()))?;
        let mut reader = BufReader::with_capacity(64 * 1024, src_f);
        let mut writer = BufWriter::with_capacity(64 * 1024, dst_f);
        io::copy(&mut reader, &mut writer)
            .map_err(|e| format!("复制 {} -> {} 失败: {e}", src.display(), dst.display()))?;
        writer.flush().map_err(|e| format!("刷新 {} 失败: {e}", dst.display()))?;
        writer.get_ref().sync_all().map_err(|e| format!("落盘 {} 失败: {e}", dst.display()))?;
        Ok(())
    })();
    if let Err(err) = copy_res {
        let _ = fs::remove_file(dst);
        return Err(err);
    }
    if executable {
        if let Err(err) = set_executable_mode(dst) {
            let _ = fs::remove_file(dst);
            return Err(err);
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn move_file_replace_win(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let mut src_w: Vec<u16> = from.as_os_str().encode_wide().collect();
    src_w.push(0);
    let mut dst_w: Vec<u16> = to.as_os_str().encode_wide().collect();
    dst_w.push(0);
    let ok = unsafe {
        MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(format!("MoveFileExW {} -> {} 失败: {}", from.display(), to.display(), io::Error::last_os_error()))
    }
}

fn replace_exe_same_dir(from: &Path, to: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let mut last_err = String::new();
        for attempt in 0..WINDOWS_SWAP_MAX_RETRIES {
            if attempt > 0 { std::thread::sleep(Duration::from_millis(WINDOWS_SWAP_BACKOFF_MS)); }
            match move_file_replace_win(from, to) {
                Ok(()) => return Ok(()),
                Err(err) => last_err = err,
            }
        }
        Err(format!("Windows 原子替换 {} 重试 {} 次仍失败: {last_err}", to.display(), WINDOWS_SWAP_MAX_RETRIES))
    }
    #[cfg(not(target_os = "windows"))]
    {
        fs::rename(from, to).map_err(|e| format!("原子重命名 {} -> {} 失败: {e}", from.display(), to.display()))
    }
}

fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 { return false; }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("tasklist");
        cmd.args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"]);
        crate::win_quiet::quiet(cmd).output().ok()
            .filter(|o| o.status.success())
            .is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut cmd = Command::new("kill");
        cmd.args(["-0", &pid.to_string()]);
        crate::win_quiet::quiet(cmd).output().map(|o| o.status.success()).unwrap_or(false)
    }
}

fn wait_for_parent_exit(parent_pid: u32) {
    let deadline = Instant::now() + Duration::from_millis(PARENT_EXIT_WAIT_MAX_MS);
    while Instant::now() < deadline && is_pid_alive(parent_pid) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn copy_to_backup_atomic(src: &Path, dst: &Path) -> Result<(), String> {
    let parent = dst.parent().ok_or_else(|| format!("备份路径缺少父目录: {}", dst.display()))?;
    fs::create_dir_all(parent).map_err(|e| format!("创建备份目录 {} 失败: {e}", parent.display()))?;
    let name = dst.file_name().and_then(|s| s.to_str()).unwrap_or("prev-exe");
    let tmp = parent.join(format!(".{name}.tmp.{}", std::process::id()));
    copy_and_sync_file(src, &tmp, true)?;
    if let Err(err) = replace_exe_same_dir(&tmp, dst) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Atomically swaps `plan.staged_exe` into `plan.target_exe`, backing up previous binary to
/// `plan.prev_backup_exe` and restoring automatically if target is left damaged on failure.
pub fn perform_atomic_binary_swap(plan: &SwapPlan) -> Result<(), String> {
    let meta = fs::metadata(&plan.staged_exe)
        .map_err(|e| format!("待切换内核 {} 不存在或不可读: {e}", plan.staged_exe.display()))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(format!("待切换内核 {} 为空或非普通文件", plan.staged_exe.display()));
    }
    if let Some(pid) = plan.parent_pid {
        wait_for_parent_exit(pid);
    }
    let prev_parent = plan.prev_backup_exe.parent()
        .ok_or_else(|| format!("备份路径缺少父目录: {}", plan.prev_backup_exe.display()))?;
    fs::create_dir_all(prev_parent).map_err(|e| format!("创建备份目录 {} 失败: {e}", prev_parent.display()))?;

    let had_target = plan.target_exe.is_file();
    if had_target {
        copy_to_backup_atomic(&plan.target_exe, &plan.prev_backup_exe)?;
    }
    let same_dir_staging = plan.target_exe.with_extension("swap-staging");
    copy_and_sync_file(&plan.staged_exe, &same_dir_staging, true)?;

    if let Err(err) = replace_exe_same_dir(&same_dir_staging, &plan.target_exe) {
        let _ = fs::remove_file(&same_dir_staging);
        if had_target && !plan.target_exe.is_file() && plan.prev_backup_exe.is_file() {
            let _ = rollback_binary_from_prev(&plan.target_exe, &plan.prev_backup_exe);
        }
        return Err(err);
    }
    Ok(())
}

/// Atomically restores `prev_backup_exe` back over `target_exe`, preserving `0o755` on Unix.
pub fn rollback_binary_from_prev(target_exe: &Path, prev_backup_exe: &Path) -> Result<(), String> {
    let meta = fs::metadata(prev_backup_exe)
        .map_err(|e| format!("回滚备份 {} 不存在或不可读: {e}", prev_backup_exe.display()))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(format!("回滚备份 {} 为空或非普通文件", prev_backup_exe.display()));
    }
    let rollback_staging = target_exe.with_extension("rollback-staging");
    copy_and_sync_file(prev_backup_exe, &rollback_staging, true)?;
    if let Err(err) = replace_exe_same_dir(&rollback_staging, target_exe) {
        let _ = fs::remove_file(&rollback_staging);
        return Err(err);
    }
    Ok(())
}

/// CLI entrypoint for `--internal-swap-helper --parent-pid <u32> --staged <p> --target <p> --prev <p> [--respawn]`.
pub fn run_internal_swap_helper_cli(args: &[String]) -> Result<(), String> {
    let (mut parent_pid, mut staged, mut target, mut prev, mut respawn) = (None, None, None, None, false);
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--parent-pid" => {
                let raw = args.get(i + 1).ok_or("缺少 --parent-pid 参数值")?;
                parent_pid = Some(raw.parse::<u32>().map_err(|e| format!("无效 --parent-pid `{raw}`: {e}"))?);
                i += 2;
            }
            "--staged" => { staged = Some(PathBuf::from(args.get(i + 1).ok_or("缺少 --staged 参数值")?)); i += 2; }
            "--target" => { target = Some(PathBuf::from(args.get(i + 1).ok_or("缺少 --target 参数值")?)); i += 2; }
            "--prev" => { prev = Some(PathBuf::from(args.get(i + 1).ok_or("缺少 --prev 参数值")?)); i += 2; }
            "--respawn" => { respawn = true; i += 1; }
            other => return Err(format!("未知 swap-helper 参数: {other}")),
        }
    }
    let plan = SwapPlan {
        target_exe: target.ok_or("缺少必填参数 --target")?,
        staged_exe: staged.ok_or("缺少必填参数 --staged")?,
        prev_backup_exe: prev.ok_or("缺少必填参数 --prev")?,
        parent_pid,
    };
    perform_atomic_binary_swap(&plan)?;
    if respawn {
        let mut cmd = Command::new(&plan.target_exe);
        cmd.arg("--post-hotswap-verify");
        crate::win_quiet::quiet(cmd).spawn()
            .map_err(|e| format!("重新拉起新内核 {} 失败: {e}", plan.target_exe.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn atomic_swap_replaces_target_preserves_prev_and_rolls_back() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("bin").join("tako-switch");
        let staged = tmp.path().join("slots").join("2.5.0").join("tako-switch");
        let prev = tmp.path().join("prev").join("tako-switch");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::create_dir_all(staged.parent().unwrap()).unwrap();
        fs::write(&target, b"#!/bin/sh\necho v1\n").unwrap();
        fs::write(&staged, b"#!/bin/sh\necho v2\n").unwrap();

        perform_atomic_binary_swap(&SwapPlan {
            target_exe: target.clone(), staged_exe: staged, prev_backup_exe: prev.clone(), parent_pid: None,
        }).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"#!/bin/sh\necho v2\n");
        assert_eq!(fs::read(&prev).unwrap(), b"#!/bin/sh\necho v1\n");
        assert!(!target.with_extension("swap-staging").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755);
            assert_eq!(fs::metadata(&prev).unwrap().permissions().mode() & 0o777, 0o755);
        }
        rollback_binary_from_prev(&target, &prev).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"#!/bin/sh\necho v1\n");
    }

    #[test]
    fn swap_rejects_empty_staged_file_without_touching_target() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("tako-switch");
        let staged = tmp.path().join("staged");
        let prev = tmp.path().join("prev").join("tako-switch");
        fs::write(&target, b"v1-binary").unwrap();
        fs::write(&staged, b"").unwrap();
        assert!(perform_atomic_binary_swap(&SwapPlan {
            target_exe: target.clone(), staged_exe: staged, prev_backup_exe: prev.clone(), parent_pid: None,
        }).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"v1-binary");
        assert!(!prev.exists());
    }

    #[test]
    fn internal_swap_helper_cli_parses_flags_and_swaps() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("tako-switch");
        let staged = tmp.path().join("staged-v2");
        let prev = tmp.path().join("prev").join("tako-switch");
        fs::write(&target, b"old-v1").unwrap();
        fs::write(&staged, b"new-v2").unwrap();
        let args: Vec<String> = [
            "--staged", &staged.to_string_lossy(),
            "--target", &target.to_string_lossy(),
            "--prev", &prev.to_string_lossy(),
        ].iter().map(|s| s.to_string()).collect();
        run_internal_swap_helper_cli(&args).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new-v2");
        assert_eq!(fs::read(&prev).unwrap(), b"old-v1");
        assert!(run_internal_swap_helper_cli(&["--unknown".to_string()]).is_err());
    }
}
