use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

pub const DIFF_PREVIEW_MAX_BYTES: usize = 16 * 1024;
pub const APPROVAL_TIMEOUT_SECS: u64 = 10 * 60;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorktreeTarget {
    pub repo_root: PathBuf,
    pub worktree_path: PathBuf,
    pub branch_name: String,
    pub base_commit: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalPayload {
    pub branch_name: String,
    pub worktree_path: String,
    pub repo_root: String,
    pub base_commit: String,
    pub changed_files: Vec<String>,
    pub diff_stat: String,
    pub diff_preview: String,
    /// Unix 秒时间戳，与 W3 DeviceTask / DeviceSummary 保持一致。
    pub expires_at: i64,
}

#[derive(Debug, Clone)]
pub enum InspectionResult {
    NoChanges,
    HasChanges(ApprovalPayload),
}

#[derive(Debug, Default, Clone)]
pub struct PendingApprovalMap {
    inner: Arc<Mutex<HashMap<String, WorktreeTarget>>>,
}

impl PendingApprovalMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn insert(&self, task_id: String, target: WorktreeTarget) {
        self.inner.lock().await.insert(task_id, target);
    }

    pub async fn take(&self, task_id: &str) -> Option<WorktreeTarget> {
        self.inner.lock().await.remove(task_id)
    }

    pub async fn drain_all(&self) -> Vec<(String, WorktreeTarget)> {
        self.inner.lock().await.drain().collect()
    }

    pub async fn contains(&self, task_id: &str) -> bool {
        self.inner.lock().await.contains_key(task_id)
    }

    pub async fn list_task_ids(&self) -> Vec<String> {
        self.inner.lock().await.keys().cloned().collect()
    }
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn git_cmd(repo_dir: &Path) -> Command {
    let mut cmd = crate::win_quiet::quiet(Command::new("git"));
    cmd.arg("-c")
        .arg("core.quotepath=false")
        .arg("-C")
        .arg(repo_dir);
    cmd
}

fn run_git_checked(repo_dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = git_cmd(repo_dir)
        .args(args)
        .output()
        .map_err(|e| format!("执行 git {:?} 失败: {e}", args))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("git {:?} 退出码 {}", args, output.status)
        } else {
            stderr
        });
    }
    Ok(output.stdout)
}

fn parse_nul_paths(raw: &[u8]) -> Vec<String> {
    raw.split(|b| *b == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| String::from_utf8_lossy(entry).into_owned())
        .collect()
}

/// 判断路径是否包含 `.env` 或 `.env.*` 敏感文件（任一路径段匹配）。
pub fn is_env_sensitive_path(rel_path: &str) -> bool {
    for segment in rel_path.split(['/', '\\']) {
        let lower = segment.to_ascii_lowercase();
        if lower == ".env" || lower.starts_with(".env.") {
            return true;
        }
    }
    false
}

/// 安全按 UTF-8 字符边界截断字符串，保证返回总字节长度严格 `<= max_bytes`。
pub fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let suffix = format!("\n... [diff truncated to {max_bytes} bytes]");
    if max_bytes <= suffix.len() {
        let mut end = max_bytes;
        while end > 0 && !input.is_char_boundary(end) {
            end -= 1;
        }
        return input[..end].to_string();
    }
    let budget = max_bytes - suffix.len();
    let mut end = budget;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{}", &input[..end], suffix)
}

/// 检测 worktree 是否有未提交变动或相对 `base_commit` 的新 commit。
pub fn detect_has_changes(target: &WorktreeTarget) -> Result<bool, String> {
    let status = run_git_checked(&target.worktree_path, &["status", "--porcelain", "-z"])?;
    if !status.is_empty() {
        return Ok(true);
    }
    let range = format!("{}..HEAD", target.base_commit);
    let rev_count_raw = run_git_checked(&target.worktree_path, &["rev-list", "--count", &range])?;
    let rev_count = String::from_utf8_lossy(&rev_count_raw)
        .trim()
        .parse::<u64>()
        .unwrap_or(0);
    Ok(rev_count > 0)
}

/// 在 worktree 中执行 `git add -A` 并主动 reset 排除 `.env*`，同时返回被排除的敏感路径列表。
fn stage_worktree_excluding_env(target: &WorktreeTarget) -> Result<Vec<String>, String> {
    let _ = run_git_checked(&target.worktree_path, &["add", "-A"])?;
    let raw_files = run_git_checked(
        &target.worktree_path,
        &["diff", "--cached", "--name-only", "-z", &target.base_commit],
    )?;
    let mut excluded_env_files = Vec::new();
    for path_str in parse_nul_paths(&raw_files) {
        if is_env_sensitive_path(&path_str) {
            excluded_env_files.push(path_str);
        }
    }
    for env_path in &excluded_env_files {
        let _ = git_cmd(&target.worktree_path)
            .args(["reset", "HEAD", "--", env_path])
            .output();
    }
    Ok(excluded_env_files)
}

fn build_exclude_pathspecs(excluded_env_files: &[String]) -> Vec<String> {
    let mut specs = vec![
        ".".to_string(),
        ":(exclude,glob)**/.env".to_string(),
        ":(exclude,glob)**/.env.*".to_string(),
        ":(exclude,literal).env".to_string(),
    ];
    for f in excluded_env_files {
        specs.push(format!(":(exclude,literal){f}"));
    }
    specs
}

fn diff_cached_with_excludes(
    target: &WorktreeTarget,
    extra_flags: &[&str],
    excluded_env_files: &[String],
) -> Result<Vec<u8>, String> {
    let mut args: Vec<String> = vec!["diff".to_string(), "--cached".to_string()];
    args.extend(extra_flags.iter().map(|s| (*s).to_string()));
    args.push(target.base_commit.clone());
    args.push("--".to_string());
    args.extend(build_exclude_pathspecs(excluded_env_files));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_git_checked(&target.worktree_path, &refs)
}

fn is_under_mesh_worktrees(path: &Path) -> bool {
    path.components().any(|c| {
        matches!(
            c,
            Component::Normal(name) if name.to_string_lossy() == ".mesh-worktrees"
        )
    })
}

fn is_safe_worktree_path(repo_root: &Path, worktree_path: &Path) -> bool {
    if worktree_path == repo_root {
        return false;
    }
    let repo_canon = fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    let wt_canon = fs::canonicalize(worktree_path).unwrap_or_else(|_| worktree_path.to_path_buf());
    if wt_canon == repo_canon {
        return false;
    }
    if repo_canon.starts_with(&wt_canon) {
        return false;
    }
    is_under_mesh_worktrees(&wt_canon) || is_under_mesh_worktrees(worktree_path)
}

/// 清理 worktree 目录及临时分支（强制校验 `.mesh-worktrees` 与 `mesh/` 边界，绝不误删主仓）。
pub fn cleanup_worktree_and_branch(target: &WorktreeTarget) -> Result<(), String> {
    let mut errors = Vec::new();
    let wt_safe = is_safe_worktree_path(&target.repo_root, &target.worktree_path);
    if target.worktree_path.exists() {
        if !wt_safe {
            errors.push(format!(
                "拒绝删除非隔离目录 {}（不在 .mesh-worktrees 内）",
                target.worktree_path.display()
            ));
        } else {
            let wt_str = target.worktree_path.to_string_lossy().into_owned();
            if let Err(e) =
                run_git_checked(&target.repo_root, &["worktree", "remove", "--force", &wt_str])
            {
                errors.push(format!("移除 worktree 失败: {e}"));
            }
        }
    } else {
        let _ = run_git_checked(&target.repo_root, &["worktree", "prune"]);
    }

    let branch = target.branch_name.trim();
    if !branch.is_empty() {
        if !branch.starts_with("mesh/") {
            errors.push(format!("拒绝删除非 mesh/ 前缀分支: {branch}"));
        } else {
            let check_ref = format!("refs/heads/{branch}");
            let exists = git_cmd(&target.repo_root)
                .args(["show-ref", "--verify", "--quiet", &check_ref])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if exists {
                if let Err(e) = run_git_checked(&target.repo_root, &["branch", "-D", branch]) {
                    errors.push(format!("删除临时分支 {branch} 失败: {e}"));
                }
            }
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}

fn branch_matches_work_prefix(branch: &str, branch_prefix: &str) -> bool {
    branch == branch_prefix
        || branch
            .strip_prefix(branch_prefix)
            .is_some_and(|rest| matches!(rest.as_bytes().first(), Some(b'-' | b'_')))
}

/// 校验孤儿分支清理前缀：
/// - trim 后非空、`<= 128` 字符、不以 `'-'` 开头；
/// - 仅允许 ASCII 字母/数字与 `-` `_`（严禁 `*`、`?`、`[`、`/`、`.` 等 glob 或路径元字符）；
/// - 若以 `task-` 或 `task_` 开头，剥离该固定前缀后仍必须包含至少 1 个 ASCII 字母或数字，防止裸 `task-` 误清同仓其他并行任务分支。
pub fn sanitize_orphan_work_name_prefix(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 || trimmed.starts_with('-') {
        return None;
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return None;
    }
    let suffix = trimmed
        .strip_prefix("task-")
        .or_else(|| trimmed.strip_prefix("task_"))
        .unwrap_or(trimmed);
    if !suffix.chars().any(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(trimmed)
}

/// 扫描并清理指定任务前缀（例如 `task-abcd1234`）在取消后残留的孤儿 worktree 与临时分支。
pub fn cleanup_orphan_task_worktrees(repo_hint: &Path, work_name_prefix: &str) -> Result<usize, String> {
    let Some(safe_prefix) = sanitize_orphan_work_name_prefix(work_name_prefix) else {
        return Ok(0);
    };
    if !repo_hint.exists() {
        return Ok(0);
    }
    let repo_dir = if repo_hint.is_dir() {
        repo_hint.to_path_buf()
    } else {
        match repo_hint.parent() {
            Some(p) => p.to_path_buf(),
            None => return Ok(0),
        }
    };
    let top_raw = match run_git_checked(&repo_dir, &["rev-parse", "--show-toplevel"]) {
        Ok(b) => b,
        Err(_) => return Ok(0),
    };
    let repo_root = PathBuf::from(String::from_utf8_lossy(&top_raw).trim());
    let branch_prefix = format!("mesh/{safe_prefix}");
    let mut cleaned = 0usize;

    if let Ok(wt_raw) = run_git_checked(&repo_root, &["worktree", "list", "--porcelain"]) {
        let text = String::from_utf8_lossy(&wt_raw);
        let mut cur_path: Option<PathBuf> = None;
        let mut cur_branch: Option<String> = None;
        let mut blocks: Vec<(PathBuf, Option<String>)> = Vec::new();
        for line in text.lines() {
            if line.is_empty() {
                if let Some(p) = cur_path.take() {
                    blocks.push((p, cur_branch.take()));
                }
            } else if let Some(p) = line.strip_prefix("worktree ") {
                cur_path = Some(PathBuf::from(p.trim()));
            } else if let Some(b) = line.strip_prefix("branch refs/heads/") {
                cur_branch = Some(b.trim().to_string());
            }
        }
        if let Some(p) = cur_path {
            blocks.push((p, cur_branch));
        }
        for (wt_path, branch_opt) in blocks {
            if let Some(branch) = branch_opt {
                if branch_matches_work_prefix(&branch, &branch_prefix)
                    && is_safe_worktree_path(&repo_root, &wt_path)
                {
                    let target = WorktreeTarget {
                        repo_root: repo_root.clone(),
                        worktree_path: wt_path,
                        branch_name: branch,
                        base_commit: String::new(),
                    };
                    if cleanup_worktree_and_branch(&target).is_ok() {
                        cleaned += 1;
                    }
                }
            }
        }
    }

    if let Ok(branches_raw) =
        run_git_checked(&repo_root, &["for-each-ref", "--format=%(refname:short)", "refs/heads/mesh"])
    {
        for line in String::from_utf8_lossy(&branches_raw).lines() {
            let b = line.trim();
            if b.starts_with("mesh/")
                && branch_matches_work_prefix(b, &branch_prefix)
                && run_git_checked(&repo_root, &["branch", "-D", b]).is_ok()
            {
                cleaned += 1;
            }
        }
    }

    Ok(cleaned)
}

/// 统一检测并采样 worktree 内全部改动（涵盖未 commit 与已 commit 的更改）。
/// 若无任何有效改动，直接清理 worktree 与临时分支并返回 `NoChanges`。
pub fn inspect_worktree_changes(target: &WorktreeTarget) -> Result<InspectionResult, String> {
    if !target.worktree_path.exists() {
        return Ok(InspectionResult::NoChanges);
    }
    if !detect_has_changes(target)? {
        let _ = cleanup_worktree_and_branch(target);
        return Ok(InspectionResult::NoChanges);
    }

    let excluded = stage_worktree_excluding_env(target)?;
    let names_raw = diff_cached_with_excludes(target, &["--name-only", "-z"], &excluded)?;
    let changed_files: Vec<String> = parse_nul_paths(&names_raw)
        .into_iter()
        .filter(|s| !is_env_sensitive_path(s))
        .collect();

    if changed_files.is_empty() {
        let _ = cleanup_worktree_and_branch(target);
        return Ok(InspectionResult::NoChanges);
    }

    let stat_raw = diff_cached_with_excludes(target, &["--stat"], &excluded)?;
    let diff_raw = diff_cached_with_excludes(target, &[], &excluded)?;
    let diff_stat = String::from_utf8_lossy(&stat_raw).trim().to_string();
    let diff_preview = truncate_utf8_bytes(
        &String::from_utf8_lossy(&diff_raw),
        DIFF_PREVIEW_MAX_BYTES,
    );
    let expires_at = unix_now_secs() + (APPROVAL_TIMEOUT_SECS as i64);

    Ok(InspectionResult::HasChanges(ApprovalPayload {
        branch_name: target.branch_name.clone(),
        worktree_path: target.worktree_path.to_string_lossy().into_owned(),
        repo_root: target.repo_root.to_string_lossy().into_owned(),
        base_commit: target.base_commit.clone(),
        changed_files,
        diff_stat,
        diff_preview,
        expires_at,
    }))
}

fn list_head_tracked_files(repo_root: &Path) -> HashSet<String> {
    let mut tracked = HashSet::new();
    if let Ok(raw) = run_git_checked(repo_root, &["ls-tree", "-r", "--name-only", "-z", "HEAD"]) {
        for p in parse_nul_paths(&raw) {
            tracked.insert(p);
        }
    }
    tracked
}

fn is_safe_relative_repo_path(rel: &str) -> bool {
    let path = Path::new(rel);
    if path.is_absolute() {
        return false;
    }
    let mut has_normal = false;
    for comp in path.components() {
        match comp {
            Component::Normal(name) => {
                if name == ".git" {
                    return false;
                }
                has_normal = true;
            }
            Component::CurDir => {}
            _ => return false,
        }
    }
    has_normal
}

fn rollback_failed_apply(repo_root: &Path, candidate_new_files: &[String]) {
    let _ = run_git_checked(repo_root, &["reset", "--hard", "HEAD"]);
    let repo_canon = fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    for rel in candidate_new_files {
        if !is_safe_relative_repo_path(rel) {
            continue;
        }
        let target = repo_canon.join(rel);
        if target.symlink_metadata().is_ok() && target.starts_with(&repo_canon) && target != repo_canon {
            if target.is_file() || target.is_symlink() {
                let _ = fs::remove_file(&target);
            }
            // 清理因该新增文件创建的空父目录，直到 repo_root 为止
            let mut parent = target.parent();
            while let Some(dir) = parent {
                if dir == repo_canon || !dir.starts_with(&repo_canon) {
                    break;
                }
                match fs::remove_dir(dir) {
                    Ok(()) => parent = dir.parent(),
                    Err(_) => break,
                }
            }
        }
    }
}

/// 审批通过：校验主仓库干净 → 导出 `--binary` 补丁 → `apply --3way` → 清理 worktree 与分支。
/// 若主仓库存在未提交改动或三方合并冲突，彻底回滚主仓、保留临时分支并返回可读中文错误。
pub fn approve_and_apply(target: &WorktreeTarget) -> Result<Vec<String>, String> {
    let main_status = run_git_checked(&target.repo_root, &["status", "--porcelain", "-z"])?;
    if !main_status.is_empty() {
        return Err(format!(
            "主仓库存在未提交改动，为避免覆盖您的本地修改，已保留临时分支 {}（请先提交或暂存主仓改动后手动合并）",
            target.branch_name
        ));
    }

    let excluded = stage_worktree_excluding_env(target)?;
    let names_raw = diff_cached_with_excludes(target, &["--name-only", "-z"], &excluded)?;
    let changed_files: Vec<String> = parse_nul_paths(&names_raw)
        .into_iter()
        .filter(|s| !is_env_sensitive_path(s))
        .collect();

    if changed_files.is_empty() {
        cleanup_worktree_and_branch(target)?;
        return Ok(Vec::new());
    }

    let head_tracked = list_head_tracked_files(&target.repo_root);
    let candidate_new_files: Vec<String> = changed_files
        .iter()
        .filter(|f| !head_tracked.contains(*f))
        .cloned()
        .collect();

    let patch = diff_cached_with_excludes(target, &["--binary"], &excluded)?;
    let mut child = git_cmd(&target.repo_root)
        .args(["apply", "--3way", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("启动 git apply 失败: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(&patch)
            .map_err(|e| format!("写入补丁到 git apply 失败: {e}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("等待 git apply 失败: {e}"))?;

    if !output.status.success() {
        rollback_failed_apply(&target.repo_root, &candidate_new_files);
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!(
            "合入补丁发生冲突，已彻底回滚主仓并保留临时分支 {} 以便手动合并：{stderr}",
            target.branch_name
        ));
    }

    cleanup_worktree_and_branch(target)?;
    Ok(changed_files)
}

/// 拒绝或超时：强制清理 worktree 与临时分支，主工作区保持零污染。
pub fn reject_and_cleanup(target: &WorktreeTarget) -> Result<(), String> {
    cleanup_worktree_and_branch(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init_repo_with_worktree(slug: &str) -> (tempfile::TempDir, WorktreeTarget) {
        let tmp = tempfile::tempdir().unwrap();
        let repo_root = tmp.path().join("repo");
        fs::create_dir_all(&repo_root).unwrap();

        run_git_checked(&repo_root, &["init", "-b", "main"]).unwrap();
        run_git_checked(&repo_root, &["config", "user.email", "test@example.com"]).unwrap();
        run_git_checked(&repo_root, &["config", "user.name", "Test User"]).unwrap();
        run_git_checked(&repo_root, &["config", "core.autocrlf", "false"]).unwrap();

        fs::write(repo_root.join("README.md"), "# Base\nline2\n").unwrap();
        fs::write(repo_root.join(".gitignore"), "ignored.log\n").unwrap();
        run_git_checked(&repo_root, &["add", "."]).unwrap();
        run_git_checked(&repo_root, &["commit", "-m", "init"]).unwrap();

        let base_commit =
            String::from_utf8(run_git_checked(&repo_root, &["rev-parse", "HEAD"]).unwrap())
                .unwrap()
                .trim()
                .to_string();

        let branch_name = format!("mesh/{slug}");
        let worktree_path = tmp.path().join(".mesh-worktrees").join(format!("repo-{slug}"));
        let wt_str = worktree_path.to_string_lossy().into_owned();
        run_git_checked(
            &repo_root,
            &["worktree", "add", "-b", &branch_name, &wt_str, &base_commit],
        )
        .unwrap();

        (
            tmp,
            WorktreeTarget {
                repo_root,
                worktree_path,
                branch_name,
                base_commit,
            },
        )
    }

    #[test]
    fn no_changes_cleans_up_worktree_and_branch() {
        let (_tmp, target) = init_repo_with_worktree("clean");
        let res = inspect_worktree_changes(&target).unwrap();
        assert!(matches!(res, InspectionResult::NoChanges));
        assert!(!target.worktree_path.exists());
        let check_ref = format!("refs/heads/{}", target.branch_name);
        let exists = git_cmd(&target.repo_root)
            .args(["show-ref", "--verify", "--quiet", &check_ref])
            .status()
            .unwrap()
            .success();
        assert!(!exists);
    }

    #[test]
    fn uncommitted_changes_rejected_leaves_main_repo_untouched() {
        let (_tmp, target) = init_repo_with_worktree("reject");
        fs::write(target.worktree_path.join("notes.txt"), "temp work\n").unwrap();
        fs::write(target.worktree_path.join("README.md"), "# Modified\nline2\n").unwrap();

        let InspectionResult::HasChanges(payload) = inspect_worktree_changes(&target).unwrap()
        else {
            panic!("expected changes");
        };
        assert!(payload.changed_files.contains(&"notes.txt".to_string()));
        assert!(payload.changed_files.contains(&"README.md".to_string()));
        assert!(payload.diff_preview.contains("+temp work"));
        // 确认 expires_at 为 Unix 秒
        let now_secs = unix_now_secs();
        assert!(payload.expires_at > now_secs && payload.expires_at < now_secs + 3600);

        reject_and_cleanup(&target).unwrap();
        assert!(!target.worktree_path.exists());
        let main_status =
            run_git_checked(&target.repo_root, &["status", "--porcelain", "-z"]).unwrap();
        assert!(main_status.is_empty());
        assert_eq!(
            fs::read_to_string(target.repo_root.join("README.md")).unwrap(),
            "# Base\nline2\n"
        );
        assert!(!target.repo_root.join("notes.txt").exists());
    }

    #[test]
    fn approve_preserves_committed_uncommitted_binary_and_chinese_filenames_and_excludes_env() {
        let (_tmp, target) = init_repo_with_worktree("approve");

        // 1) AI 主动 git commit 进去的改动（含中文文件名）
        fs::write(target.worktree_path.join("committed.rs"), "pub fn ok() {}\n").unwrap();
        fs::write(target.worktree_path.join("中文笔记.md"), "# 你好世界\n").unwrap();
        run_git_checked(&target.worktree_path, &["add", "committed.rs", "中文笔记.md"]).unwrap();
        run_git_checked(&target.worktree_path, &["commit", "-m", "ai commit"]).unwrap();

        // 2) 普通未 commit 改动 + 二进制文件
        fs::write(target.worktree_path.join("README.md"), "# Updated by AI\nline2\n").unwrap();
        fs::write(target.worktree_path.join("uncommitted.txt"), "hello world\n").unwrap();
        let bin_bytes: Vec<u8> = vec![0x89, 0x50, 0x4e, 0x47, 0x00, 0xff, 0x01, 0x02];
        fs::write(target.worktree_path.join("asset.bin"), &bin_bytes).unwrap();

        // 3) 应被排除的 .env*（含子目录）与 .gitignore 文件
        fs::create_dir_all(target.worktree_path.join("sub")).unwrap();
        fs::write(target.worktree_path.join(".env"), "API_KEY=should-not-leak\n").unwrap();
        fs::write(target.worktree_path.join(".env.local"), "SECRET=nope\n").unwrap();
        fs::write(target.worktree_path.join("sub/.env.prod"), "SECRET=nested\n").unwrap();
        fs::write(target.worktree_path.join("ignored.log"), "noise\n").unwrap();

        let InspectionResult::HasChanges(payload) = inspect_worktree_changes(&target).unwrap()
        else {
            panic!("expected changes");
        };
        assert!(payload.changed_files.contains(&"committed.rs".to_string()));
        assert!(payload.changed_files.contains(&"中文笔记.md".to_string()));
        assert!(payload.changed_files.contains(&"README.md".to_string()));
        assert!(payload.changed_files.contains(&"uncommitted.txt".to_string()));
        assert!(payload.changed_files.contains(&"asset.bin".to_string()));
        assert!(!payload.changed_files.iter().any(|f| f.contains(".env")));
        assert!(!payload.changed_files.iter().any(|f| f.contains("ignored.log")));
        assert!(!payload.diff_preview.contains("should-not-leak"));
        assert!(!payload.diff_preview.contains("SECRET=nested"));

        let applied = approve_and_apply(&target).unwrap();
        assert!(applied.contains(&"committed.rs".to_string()));
        assert!(applied.contains(&"中文笔记.md".to_string()));
        assert!(applied.contains(&"asset.bin".to_string()));
        assert!(!applied.iter().any(|f| f.contains(".env")));

        assert_eq!(
            fs::read_to_string(target.repo_root.join("中文笔记.md")).unwrap(),
            "# 你好世界\n"
        );
        assert_eq!(fs::read(target.repo_root.join("asset.bin")).unwrap(), bin_bytes);
        assert!(!target.repo_root.join(".env").exists());
        assert!(!target.repo_root.join("sub/.env.prod").exists());
        assert!(!target.worktree_path.exists());
    }

    #[test]
    fn approve_refuses_dirty_main_repo_and_keeps_branch() {
        let (_tmp, target) = init_repo_with_worktree("dirty-main");
        fs::write(target.worktree_path.join("ai.txt"), "new\n").unwrap();
        fs::write(target.repo_root.join("local.txt"), "dirty\n").unwrap();

        let err = approve_and_apply(&target).unwrap_err();
        assert!(err.contains("未提交改动"));
        assert!(target.worktree_path.exists());
    }

    #[test]
    fn approve_three_way_conflict_rolls_back_main_repo_completely_and_keeps_branch() {
        let (_tmp, target) = init_repo_with_worktree("conflict");

        // AI 在 worktree 中修改 README.md 并新增 nested/new_file.txt
        fs::write(target.worktree_path.join("README.md"), "# AI Version\nline2\n").unwrap();
        fs::create_dir_all(target.worktree_path.join("nested")).unwrap();
        fs::write(target.worktree_path.join("nested/new_file.txt"), "from ai\n").unwrap();

        // 主仓前进并在 README.md 同行制造冲突（主仓保持干净已 commit）
        fs::write(target.repo_root.join("README.md"), "# Main Version\nline2\n").unwrap();
        run_git_checked(&target.repo_root, &["add", "README.md"]).unwrap();
        run_git_checked(&target.repo_root, &["commit", "-m", "main diverged"]).unwrap();

        let err = approve_and_apply(&target).unwrap_err();
        assert!(err.contains("冲突"));
        assert!(err.contains("已彻底回滚"));

        // 主仓必须绝对干净：无 UU 冲突标记、无新增残留文件、内容保持主仓提交版本
        let main_status =
            run_git_checked(&target.repo_root, &["status", "--porcelain", "-z"]).unwrap();
        assert!(
            main_status.is_empty(),
            "main repo should be clean after conflict rollback, got: {:?}",
            String::from_utf8_lossy(&main_status)
        );
        assert_eq!(
            fs::read_to_string(target.repo_root.join("README.md")).unwrap(),
            "# Main Version\nline2\n"
        );
        assert!(!target.repo_root.join("nested/new_file.txt").exists());
        assert!(!target.repo_root.join("nested").exists());

        // 临时 worktree 与分支必须保留
        assert!(target.worktree_path.exists());
        let check_ref = format!("refs/heads/{}", target.branch_name);
        let exists = git_cmd(&target.repo_root)
            .args(["show-ref", "--verify", "--quiet", &check_ref])
            .status()
            .unwrap()
            .success();
        assert!(exists);
    }

    #[test]
    fn cleanup_refuses_non_mesh_branch_and_repo_root() {
        let (_tmp, target) = init_repo_with_worktree("guard");
        let bad = WorktreeTarget {
            repo_root: target.repo_root.clone(),
            worktree_path: target.repo_root.clone(),
            branch_name: "main".to_string(),
            base_commit: target.base_commit.clone(),
        };
        let err = cleanup_worktree_and_branch(&bad).unwrap_err();
        assert!(err.contains("拒绝删除"));
        assert!(target.repo_root.exists());
    }

    #[test]
    fn truncate_utf8_bytes_never_exceeds_limit() {
        let long = "你好世界!".repeat(5000);
        let truncated = truncate_utf8_bytes(&long, DIFF_PREVIEW_MAX_BYTES);
        assert!(truncated.len() <= DIFF_PREVIEW_MAX_BYTES);
        let tiny = truncate_utf8_bytes("你好世界", 5);
        assert!(tiny.len() <= 5);
    }

    #[test]
    fn cleanup_orphan_task_worktrees_blocks_wildcards_and_preserves_parallel_task_branches() {
        let (tmp, target_a) = init_repo_with_worktree("task-abcd1234");
        let repo_root = target_a.repo_root.clone();

        // 同任务残留孤儿分支（无 worktree，带连字符后缀）
        run_git_checked(
            &repo_root,
            &["branch", "mesh/task-abcd1234-retry", &target_a.base_commit],
        )
        .unwrap();
        // 同仓并行任务分支 1（共享前缀 task-abcd1234 但紧接数字 5，非同一任务）
        run_git_checked(
            &repo_root,
            &["branch", "mesh/task-abcd12345", &target_a.base_commit],
        )
        .unwrap();
        // 同仓并行任务分支 2（活跃 worktree + 分支）
        let sibling_wt = tmp.path().join(".mesh-worktrees").join("repo-task-efgh5678");
        run_git_checked(
            &repo_root,
            &[
                "worktree",
                "add",
                "-b",
                "mesh/task-efgh5678",
                &sibling_wt.to_string_lossy(),
                &target_a.base_commit,
            ],
        )
        .unwrap();

        // 空串、裸 task- 前缀、通配符 * / ? / [ ]、路径穿越与前导 '-' 一律拒绝且返回 0
        for bad_prefix in [
            "",
            "   ",
            "*",
            "task-",
            "task_",
            "task---",
            "task-___",
            "task-*",
            "task-abcd*",
            "task-abcd?",
            "task-[a-z]",
            "../task-abcd1234",
            "mesh/task-abcd1234",
            "-task-abcd1234",
        ] {
            assert!(
                sanitize_orphan_work_name_prefix(bad_prefix).is_none(),
                "unsafe prefix must be rejected: {bad_prefix:?}"
            );
            let cleaned = cleanup_orphan_task_worktrees(&repo_root, bad_prefix).unwrap();
            assert_eq!(cleaned, 0, "unsafe prefix must clean 0 items: {bad_prefix:?}");
        }

        assert!(target_a.worktree_path.exists());
        assert!(sibling_wt.exists());

        // 合法前缀仅清理自身 worktree 与同任务带分隔符残留分支，绝不误伤同仓其他并行任务分支
        let cleaned = cleanup_orphan_task_worktrees(&repo_root, "task-abcd1234").unwrap();
        assert_eq!(cleaned, 2);
        assert!(!target_a.worktree_path.exists());
        assert!(sibling_wt.exists());

        let has_branch = |name: &str| {
            git_cmd(&repo_root)
                .args(["show-ref", "--verify", "--quiet", &format!("refs/heads/{name}")])
                .status()
                .unwrap()
                .success()
        };
        assert!(!has_branch("mesh/task-abcd1234"));
        assert!(!has_branch("mesh/task-abcd1234-retry"));
        assert!(
            has_branch("mesh/task-abcd12345"),
            "prefix-overlapping sibling branch must remain intact"
        );
        assert!(
            has_branch("mesh/task-efgh5678"),
            "parallel sibling task branch must remain intact"
        );
    }
}
