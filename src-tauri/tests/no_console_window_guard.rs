//! 防回退：Windows GUI 后台子进程必须走 `win_quiet`，禁止再出现裸
//! `Command::new` 绕过 `CREATE_NO_WINDOW`。
//!
//! 交互式「打开终端」只能用 `win_quiet::allow_visible_console(Command::new(...))`
//! 显式豁免。本测试在所有平台上扫描源码，不依赖 Windows 运行时。

use std::fs;
use std::path::{Path, PathBuf};

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).unwrap_or_else(|err| panic!("read {}: {err}", dir.display()));
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn is_command_new(text: &str, idx: usize) -> bool {
    text[..idx].ends_with("Command::new")
}

fn exempt_visible_console(text: &str, idx: usize) -> bool {
    let start = statement_start(text, idx);
    text[start..idx].contains("allow_visible_console(")
}

/// 从 `Command::new` 的 `C` 往回找到本条语句的起点（上一行或上一个分号）。
/// 从 `Command::new` 的 `C` 往回找到本条语句的起点（上一行或上一个分号）。
fn statement_start(text: &str, command_new_idx: usize) -> usize {
    let head = &text[..command_new_idx];
    head.rfind(['\n', ';']).map(|pos| pos + 1).unwrap_or(0)
}

/// 调用点上方最近一个 `#[cfg(...)]` 明确排除 Windows 时，这条调用不会进 Windows GUI 包。
fn compiled_for_windows(text: &str, idx: usize) -> bool {
    let head = &text[..idx];
    let Some(attr_at) = head.rfind("#[cfg") else {
        return true;
    };
    let between = &text[attr_at..idx];
    let cfg = between.split(")]").next().unwrap_or(between);
    let compact: String = cfg.split_whitespace().collect();
    let mentions_windows =
        compact.contains("target_os=\"windows\"") || compact.contains("(windows)");
    let excludes_windows = compact.contains("not(windows)")
        || compact.contains("not(target_os=\"windows\")")
        || compact.contains("not(any(windows")
        || compact.contains("not(any(target_os=\"macos\",target_os=\"windows\")");
    if excludes_windows && !compact.contains("any(target_os=\"windows\"") {
        return false;
    }
    if mentions_windows {
        return true;
    }
    !(compact.contains("target_os=\"macos\"")
        || compact.contains("target_os=\"linux\"")
        || compact.contains("unix")
        || compact.contains("not(windows)"))
}

fn has_quiet_wrapper(text: &str, command_new_idx: usize) -> bool {
    let lookback = text[..command_new_idx].rfind("::quiet").unwrap_or(0);
    let prefix = &text[lookback..command_new_idx];
    (!prefix.contains(';') && (prefix.starts_with("::quiet(") || prefix.starts_with("::quiet_tokio(")))
        || text[statement_start(text, command_new_idx)..command_new_idx]
            .contains("apply_no_window_std(")
        || text[statement_start(text, command_new_idx)..command_new_idx]
            .contains("apply_no_window_tokio(")
}

/// `let mut cmd = Command::new(...);` 之后、下一次 `Command::new` 之前调用了
/// `apply_no_window_*(&mut cmd)` / `win_quiet::quiet(&mut cmd)` 也算收口。
/// 同一条语句里显式带了 `CREATE_NO_WINDOW`（GUI 启动需要和
/// `DETACHED_PROCESS` 一次设齐，不能分两次 `creation_flags`）也算收口。
/// GUI 启动需要 `CREATE_NO_WINDOW | DETACHED_PROCESS` 一次设齐。这个标志只要
/// 出现在同一个函数块、下一次 `Command::new` 之前，就说明这条命令已收口。
fn sets_no_window_in_statement(text: &str, command_new_idx: usize) -> bool {
    let rest = &text[command_new_idx..];
    let next_spawn = rest[1..].find("Command::new").map(|pos| pos + 1).unwrap_or(rest.len());
    let next_fn = rest.find("\nfn ").unwrap_or(rest.len());
    let horizon = &rest[..next_spawn.min(next_fn).min(800)];
    horizon.contains("CREATE_NO_WINDOW")
}

fn quiets_bound_command_later(text: &str, command_new_idx: usize) -> bool {
    let line_start = statement_start(text, command_new_idx);
    let line = text[line_start..].lines().next().unwrap_or("");
    let trimmed = line.trim();
    let bind = trimmed
        .strip_prefix("let mut ")
        .or_else(|| trimmed.strip_prefix("let "))
        .unwrap_or("");
    if bind.is_empty() {
        return false;
    }
    let Some(name) = bind.split('=').next().map(str::trim).map(|name| name.trim_start_matches("mut ")) else {
        return false;
    };
    if !name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
        return false;
    }
    let after = &text[command_new_idx..];
    let horizon_end = after
        .find("Command::new")
        .map(|pos| command_new_idx + pos)
        .unwrap_or(text.len());
    let horizon = &text[command_new_idx..horizon_end];
    horizon.contains(&format!("apply_no_window_std(&mut {name})"))
        || horizon.contains(&format!("apply_no_window_tokio(&mut {name})"))
        || horizon.contains(&format!("win_quiet::quiet(&mut {name})"))
        || horizon.contains(&format!("win_quiet::quiet_tokio(&mut {name})"))
}

#[test]
fn no_bare_command_new_bypasses_no_window_wrapper() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_sources(&root, &mut files);
    files.sort();

    let mut violations = Vec::new();
    for path in &files {
        if path.ends_with("win_quiet.rs") {
            continue;
        }
        let text = fs::read_to_string(path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
        let mut line = 1usize;
        for (idx, ch) in text.char_indices() {
            if ch == '\n' {
                line += 1;
                continue;
            }
            if !is_command_new(&text, idx) || !compiled_for_windows(&text, idx) {
                continue;
            }
            if exempt_visible_console(&text, idx)
                || has_quiet_wrapper(&text, idx)
                || quiets_bound_command_later(&text, idx)
                || sets_no_window_in_statement(&text, idx)
            {
                continue;
            }
            let rel = path.strip_prefix(&root).unwrap_or(path);
            violations.push(format!("{}:{line}", rel.display()));
        }
    }

    assert!(
        violations.is_empty(),
        "裸 Command::new 会在 Windows GUI 下弹出黑色终端。请改用 \
         tako_switch_lib::win_quiet::quiet / quiet_tokio；只有交互式「打开终端」\
         可以用 allow_visible_console 豁免。漏网点:\n{}",
        violations.join("\n")
    );
}

#[test]
fn visible_console_exemption_is_only_used_for_interactive_terminals() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_sources(&root, &mut files);

    let mut sites = Vec::new();
    for path in &files {
        if path.ends_with("win_quiet.rs") {
            continue;
        }
        let text = fs::read_to_string(path).unwrap();
        if text.contains("allow_visible_console") {
            sites.push(path.strip_prefix(&root).unwrap_or(path).display().to_string());
        }
    }
    sites.sort();
    assert_eq!(
        sites,
        vec!["cli_tools.rs".to_string()],
        "allow_visible_console 只允许用在「在终端中启动 CLI」这一个交互场景"
    );
}
