//! Runtime log collection (in-memory session ring buffer, local gateway logs,
//! and managed client log tails) for Tako Switch feedback tickets.

use crate::adapters::{snapshot_app, AppId};
use crate::config::{self, AppPaths};
use crate::feedback_attachments::DEFAULT_RUNTIME_LOG_FILENAME;
pub use crate::feedback_redact::sanitize_runtime_log;
#[cfg(test)]
pub(crate) use crate::feedback_redact::sanitize_runtime_log_with_username;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const TARGET_COLLECTED_LOG_BYTES: usize = 200 * 1024;

const MAX_IN_MEMORY_LOG_ENTRIES: usize = 80;
const MAX_GATEWAY_TAIL_BYTES: usize = 32 * 1024;
const MAX_CLIENT_FILE_TAIL_BYTES: usize = 20 * 1024;
const MAX_FILES_PER_CLIENT: usize = 2;
const MAX_SWITCH_LOG_FILES: usize = 2;

static RUNTIME_LOG_RING: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeLogPreview {
    pub filename: String,
    pub content: String,
    pub byte_size: usize,
    pub line_count: usize,
    pub source_count: usize,
    pub sources: Vec<String>,
    pub truncated: bool,
}

fn runtime_ring() -> &'static Mutex<VecDeque<String>> {
    RUNTIME_LOG_RING.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_IN_MEMORY_LOG_ENTRIES)))
}

fn unix_secs_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Records a pre-sanitized runtime event/error into the bounded in-memory ring buffer.
pub fn record_runtime_event(source: &str, level: &str, message: &str) {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return;
    }
    let (clean_msg, _) = sanitize_runtime_log(trimmed, 1200);
    if clean_msg.is_empty() {
        return;
    }
    let entry = format!(
        "[ts:{}] [{}] [{}] {}",
        unix_secs_now(),
        level.trim(),
        source.trim(),
        clean_msg.replace('\n', " | ")
    );
    if let Ok(mut guard) = runtime_ring().lock() {
        if guard.len() >= MAX_IN_MEMORY_LOG_ENTRIES {
            guard.pop_front();
        }
        guard.push_back(entry);
    }
}

pub fn snapshot_in_memory_runtime_events() -> Vec<String> {
    runtime_ring()
        .lock()
        .map(|g| g.iter().cloned().collect())
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) fn clear_in_memory_runtime_events() {
    if let Ok(mut g) = runtime_ring().lock() {
        g.clear();
    }
}

fn read_file_tail_utf8(path: &Path, max_bytes: usize) -> Option<String> {
    let len = fs::metadata(path).ok()?.len();
    if len == 0 {
        return None;
    }
    let to_read = (len as usize).min(max_bytes);
    let start = len.saturating_sub(to_read as u64);
    let mut file = File::open(path).ok()?;
    if start > 0 {
        file.seek(SeekFrom::Start(start)).ok()?;
    }
    let mut buf = vec![0u8; to_read];
    let n = file.read(&mut buf).ok()?;
    buf.truncate(n);
    let slice = if start > 0 {
        match buf.iter().position(|&b| b == b'\n') {
            Some(pos) if pos + 1 < buf.len() => &buf[pos + 1..],
            _ => &buf[..],
        }
    } else {
        &buf[..]
    };
    let text = String::from_utf8_lossy(slice).into_owned();
    (!text.trim().is_empty()).then_some(text)
}

fn collect_recent_logs_in_dir(dir: &Path, max_depth: usize, out: &mut Vec<(SystemTime, PathBuf)>) {
    if max_depth == 0 || !dir.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            collect_recent_logs_in_dir(&path, max_depth - 1, out);
        } else if meta.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("log") || e.eq_ignore_ascii_case("txt"))
        {
            out.push((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), path));
        }
    }
}

fn discover_client_log_files_scoped(paths: &AppPaths, app_id: AppId) -> Vec<PathBuf> {
    let mut candidates: Vec<(SystemTime, PathBuf)> = Vec::new();
    let mut push_if_file = |p: PathBuf| {
        if let Ok(meta) = fs::metadata(&p) {
            if meta.is_file() {
                candidates.push((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), p));
            }
        }
    };
    let mac_logs = paths.home.join("Library").join("Logs");
    let win_roaming = if paths.is_test {
        paths.home.join("AppData").join("Roaming")
    } else {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| paths.home.join("AppData").join("Roaming"))
    };
    let win_local = if paths.is_test {
        paths.home.join("AppData").join("Local")
    } else {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| paths.home.join("AppData").join("Local"))
    };

    match app_id {
        AppId::Claude => {
            for p in [
                mac_logs.join("Claude-3p").join("main.log"),
                mac_logs.join("Claude-3p").join("mcp.log"),
                mac_logs.join("Claude").join("main.log"),
                mac_logs.join("Claude").join("mcp.log"),
                win_roaming.join("Claude-3p").join("logs").join("main.log"),
                win_roaming.join("Claude-3p").join("logs").join("mcp.log"),
                win_roaming.join("Claude").join("logs").join("main.log"),
                win_roaming.join("Claude").join("logs").join("mcp.log"),
            ] {
                push_if_file(p);
            }
        }
        AppId::Codex => {
            push_if_file(paths.codex_dir.join("app-server-daemon").join("daemon.stderr.log"));
            collect_recent_logs_in_dir(&mac_logs.join("com.openai.codex"), 3, &mut candidates);
            collect_recent_logs_in_dir(
                &win_local.join("OpenAI").join("Codex").join("logs"),
                3,
                &mut candidates,
            );
            collect_recent_logs_in_dir(&win_roaming.join("Codex").join("logs"), 3, &mut candidates);
        }
        AppId::Antigravity => {
            for p in [
                mac_logs.join("Antigravity").join("main.log"),
                mac_logs.join("Antigravity").join("language_server.log"),
                win_roaming.join("Antigravity").join("logs").join("main.log"),
                win_roaming
                    .join("Antigravity")
                    .join("logs")
                    .join("language_server.log"),
                win_local.join("Antigravity").join("logs").join("main.log"),
            ] {
                push_if_file(p);
            }
        }
        AppId::DshTako => {
            collect_recent_logs_in_dir(&mac_logs.join("DSH Tako"), 2, &mut candidates);
            collect_recent_logs_in_dir(
                &win_roaming.join("DSH Tako").join("logs"),
                2,
                &mut candidates,
            );
        }
        AppId::WorkBuddy => {
            collect_recent_logs_in_dir(&paths.workbuddy_dir.join("logs"), 2, &mut candidates);
            collect_recent_logs_in_dir(&mac_logs.join("WorkBuddy"), 2, &mut candidates);
            collect_recent_logs_in_dir(
                &win_roaming.join("WorkBuddy").join("logs"),
                2,
                &mut candidates,
            );
        }
    }

    candidates.sort_by_key(|item| std::cmp::Reverse(item.0));
    let mut unique = Vec::new();
    for (_, p) in candidates {
        if !unique.contains(&p) {
            unique.push(p);
        }
        if unique.len() >= MAX_FILES_PER_CLIENT {
            break;
        }
    }
    unique
}

/// Collects recent local gateway, in-app error ring buffer, and desktop client
/// runtime logs, returning a strictly pre-sanitized UTF-8 bundle.
pub fn collect_sanitized_runtime_logs(paths: &AppPaths) -> RuntimeLogPreview {
    let mut sections: Vec<String> = Vec::new();
    let mut sources: Vec<String> = Vec::new();

    let state = config::read_switch_state(paths);
    let gw_port = crate::agy_proxy::active_gateway_port();
    let gw_healthy = !paths.is_test && crate::agy_proxy::is_proxy_healthy(gw_port);
    let effective_route =
        crate::network::cached_effective_route(&state.normalized_base_url(), state.proxy_mode)
            .as_str();

    let mut summary_lines = vec![
        format!(
            "tako_switch_version={} os={} arch={} ts={}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            unix_secs_now()
        ),
        format!(
            "gateway_port={} gateway_healthy={} proxy_mode={:?} cached_route={} ui_mode={:?}",
            gw_port, gw_healthy, state.proxy_mode, effective_route, state.ui_mode
        ),
    ];
    if let Some(diag) = crate::agy_proxy::peek_last_gateway_failure() {
        summary_lines.push(format!(
            "last_gateway_failure reason={} detail={}",
            diag.reason, diag.detail
        ));
    }
    if let Some(diag) = crate::agy_proxy::peek_last_in_process_start_error_public() {
        summary_lines.push(format!(
            "last_in_process_gateway_error reason={} detail={}",
            diag.reason, diag.detail
        ));
    }
    for &app_id in AppId::all() {
        let snap = snapshot_app(paths, app_id);
        if snap.install.installed || !snap.diagnostic.issues.is_empty() {
            summary_lines.push(format!(
                "client={} installed={} running={} mode={:?} ver={} diag_ok={} issues={}",
                snap.id.as_str(),
                snap.install.installed,
                snap.running,
                snap.mode,
                snap.install.version.as_deref().unwrap_or("none"),
                snap.diagnostic.ok,
                if snap.diagnostic.issues.is_empty() {
                    "none".to_string()
                } else {
                    snap.diagnostic.issues.join("; ")
                }
            ));
        }
    }
    sources.push("runtime-summary".to_string());
    sections.push(format!(
        "=== [tako-switch] runtime summary ===\n{}",
        summary_lines.join("\n")
    ));

    let mem_events = snapshot_in_memory_runtime_events();
    if !mem_events.is_empty() {
        sources.push("in-app-events".to_string());
        sections.push(format!(
            "=== [tako-switch] recent session errors ({}) ===\n{}",
            mem_events.len(),
            mem_events.join("\n")
        ));
    }

    let mut switch_logs: Vec<(SystemTime, PathBuf)> = Vec::new();
    collect_recent_logs_in_dir(&paths.switch_dir().join("logs"), 2, &mut switch_logs);
    switch_logs.sort_by_key(|item| std::cmp::Reverse(item.0));
    for (_, path) in switch_logs.into_iter().take(MAX_SWITCH_LOG_FILES) {
        if let Some(tail) = read_file_tail_utf8(&path, MAX_GATEWAY_TAIL_BYTES) {
            let fname = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("switch.log");
            sources.push(format!("switch:{fname}"));
            sections.push(format!("=== [switch] {fname} ===\n{tail}"));
        }
    }

    #[cfg(not(target_os = "windows"))]
    if !paths.is_test {
        let gw_err = Path::new("/tmp/tako-switch-gateway.err.log");
        if let Some(tail) = read_file_tail_utf8(gw_err, MAX_GATEWAY_TAIL_BYTES) {
            sources.push("gateway:tako-switch-gateway.err.log".to_string());
            sections.push(format!(
                "=== [gateway] tako-switch-gateway.err.log ===\n{tail}"
            ));
        }
    }

    for &app_id in AppId::all() {
        for path in discover_client_log_files_scoped(paths, app_id) {
            if let Some(tail) = read_file_tail_utf8(&path, MAX_CLIENT_FILE_TAIL_BYTES) {
                let fname = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("client.log");
                sources.push(format!("{}:{fname}", app_id.as_str()));
                sections.push(format!(
                    "=== [client:{}] {fname} ===\n{tail}",
                    app_id.as_str()
                ));
            }
        }
    }

    let (content, truncated) =
        sanitize_runtime_log(&sections.join("\n\n"), TARGET_COLLECTED_LOG_BYTES);
    let line_count = if content.is_empty() {
        0
    } else {
        content.lines().count()
    };

    RuntimeLogPreview {
        filename: DEFAULT_RUNTIME_LOG_FILENAME.to_string(),
        byte_size: content.len(),
        line_count,
        source_count: sources.len(),
        sources,
        truncated,
        content,
    }
}

#[cfg(test)]
#[path = "feedback_logs_tests.rs"]
mod tests;
