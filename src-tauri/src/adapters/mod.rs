pub mod antigravity;
pub mod antigravity_i18n;
pub mod asar_patch;
pub mod claude;
pub mod claude_code_seed;
pub mod claude_i18n;
pub mod codex;
pub mod dsh_tako;
pub mod i18n_packs;
pub mod workbuddy;
#[cfg(target_os = "windows")]
pub(crate) mod windows_process;

pub use antigravity_i18n::{
    inspect_antigravity_ui_patch, patch_antigravity_ui_for_paths,
    restore_antigravity_ui_for_paths, UiPatchInfo, UiPatchStatus,
};
pub use asar_patch::{
    classify_io_error_for_os, format_ui_patch_block_error, inspect_electron_asar_integrity_fuse,
    parse_ui_patch_block_error, patch_windows_pe_asar_integrity, UiPatchBlockKind,
    UiPatchPermissionPrompt, UI_PATCH_BLOCK_PREFIX,
};
pub use claude_i18n::{
    inspect_claude_ui_patch, patch_claude_ui_for_paths, restore_claude_ui_for_paths,
    validate_icu_compatibility, CLAUDE_PATCH_GUARD_COMMENT,
};
pub use i18n_packs::{
    builtin_ui_patch_version, effective_ui_patch_version, install_i18n_pack_bytes,
    is_ui_patch_version_current, load_i18n_overlay_dict, merge_json_dict_with_overlay,
    refresh_remote_i18n_packs,
};

use crate::config::{write_atomic, AppPaths};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AppId {
    #[serde(rename = "dsh-tako")]
    DshTako,
    #[serde(rename = "codex")]
    Codex,
    #[serde(rename = "claude")]
    Claude,
    #[serde(rename = "antigravity")]
    Antigravity,
    #[serde(rename = "workbuddy")]
    WorkBuddy,
}

impl AppId {
    pub fn all() -> &'static [AppId] {
        &[
            AppId::DshTako,
            AppId::Codex,
            AppId::Claude,
            AppId::Antigravity,
            AppId::WorkBuddy,
        ]
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            AppId::DshTako => "dsh-tako",
            AppId::Codex => "codex",
            AppId::Claude => "claude",
            AppId::Antigravity => "antigravity",
            AppId::WorkBuddy => "workbuddy",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            AppId::DshTako => "DeepSeek",
            AppId::Codex => "Codex Desktop",
            AppId::Claude => "Claude Desktop",
            AppId::Antigravity => "Google Antigravity",
            AppId::WorkBuddy => "WorkBuddy",
        }
    }

    pub fn requires_local_gateway(self) -> bool {
        !matches!(self, AppId::DshTako)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppMode {
    Official,
    Tako,
    Fusion,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallInfo {
    pub installed: bool,
    pub version: Option<String>,
    pub install_path: Option<String>,
    pub install_kind: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticResult {
    pub ok: bool,
    pub issues: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    pub id: AppId,
    pub name: String,
    pub mode: AppMode,
    pub mcp_enabled: bool,
    pub has_backup: bool,
    pub running: bool,
    pub install: InstallInfo,
    pub diagnostic: DiagnosticResult,
    pub chinese_configured: bool,
    pub ui_patch: UiPatchInfo,
}

pub trait DesktopAppAdapter {
    fn id(&self) -> AppId;
    fn detect_install(&self, paths: &AppPaths) -> InstallInfo;
    fn is_running(&self, paths: &AppPaths) -> bool;
    fn quit_app(&self, paths: &AppPaths) -> Result<(), String>;
    fn launch_app(&self, paths: &AppPaths) -> Result<(), String>;
    fn read_mode(&self, paths: &AppPaths) -> AppMode;
    fn read_mcp_enabled(&self, paths: &AppPaths, mode: AppMode) -> bool;
    fn apply_mode(&self, paths: &AppPaths, mode: AppMode) -> Result<(), String>;
    fn diagnose(&self, paths: &AppPaths) -> DiagnosticResult;
}

pub fn get_adapter(id: AppId) -> Box<dyn DesktopAppAdapter> {
    match id {
        AppId::DshTako => Box::new(dsh_tako::DshTakoAdapter),
        AppId::Codex => Box::new(codex::CodexAdapter),
        AppId::Claude => Box::new(claude::ClaudeAdapter),
        AppId::Antigravity => Box::new(antigravity::AntigravityAdapter),
        AppId::WorkBuddy => Box::new(workbuddy::WorkBuddyAdapter),
    }
}

pub fn snapshot_app(paths: &AppPaths, id: AppId) -> AppSnapshot {
    let adapter = get_adapter(id);
    let mode = adapter.read_mode(paths);
    let chinese_configured = match id {
        AppId::DshTako | AppId::WorkBuddy => true,
        AppId::Codex => codex::CodexAdapter::is_chinese_configured(paths),
        AppId::Claude => claude::ClaudeAdapter::is_chinese_configured(paths),
        AppId::Antigravity => antigravity::AntigravityAdapter::is_chinese_configured(paths),
    };
    let ui_patch = match id {
        AppId::Claude => inspect_claude_ui_patch(paths),
        AppId::Antigravity => inspect_antigravity_ui_patch(paths),
        _ => UiPatchInfo::not_applicable(),
    };
    AppSnapshot {
        id,
        name: adapter.id().display_name().to_string(),
        mode,
        mcp_enabled: adapter.read_mcp_enabled(paths, mode),
        has_backup: crate::config::has_backup(paths, id.as_str()),
        running: adapter.is_running(paths),
        install: adapter.detect_install(paths),
        diagnostic: adapter.diagnose(paths),
        chinese_configured,
        ui_patch,
    }
}

pub const TAKO_MCP_TOOL_NAMES: &[&str] = &[
    "tako_generate_image",
    "tako_generate_video",
    "tako_generate_audio",
    "tako_generate_music",
    "tako_web_search",
    "tako_consult",
    "tako_account_status",
    "tako_deploy_website",
    "tako_website_status",
];

pub fn build_stdio_mcp_json_entry(paths: &AppPaths) -> Value {
    let exe = paths.mcp_server_exe().to_string_lossy().to_string();
    serde_json::json!({
        "command": exe,
        "args": ["mcp-server"]
    })
}

pub fn read_json_object_or_empty(path: &Path) -> Result<Map<String, Value>, String> {
    if !path.exists() {
        return Ok(Map::new());
    }
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
    // Tolerate UTF-8 BOMs written by Windows editors (Notepad etc).
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    if raw.trim().is_empty() {
        return Ok(Map::new());
    }
    let val: Value = serde_json::from_str(raw)
        .map_err(|e| format!("解析 {} 失败: {e}", path.display()))?;
    val.as_object()
        .cloned()
        .ok_or_else(|| format!("{} 必须为 JSON object", path.display()))
}

pub fn merge_tako_mcp_server(path: &Path, paths: &AppPaths, enable: bool) -> Result<(), String> {
    let mut root = if path.exists() {
        read_json_object_or_empty(path)?
    } else if !enable {
        return Ok(());
    } else {
        Map::new()
    };

    if enable {
        let servers = root
            .entry("mcpServers".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !servers.is_object() {
            *servers = Value::Object(Map::new());
        }
        if let Some(map) = servers.as_object_mut() {
            map.insert("tako".to_string(), build_stdio_mcp_json_entry(paths));
        }
    } else if let Some(servers) = root.get_mut("mcpServers").and_then(Value::as_object_mut) {
        servers.remove("tako");
    }

    let bytes = serde_json::to_vec_pretty(&Value::Object(root))
        .map_err(|e| format!("序列化 {} 失败: {e}", path.display()))?;
    write_atomic(path, &bytes, false)
}

pub fn has_tako_mcp_server(path: &Path) -> bool {
    read_json_object_or_empty(path)
        .ok()
        .and_then(|m| {
            m.get("mcpServers")
                .and_then(Value::as_object)
                .map(|s| s.contains_key("tako"))
        })
        .unwrap_or(false)
}

pub const EDGEONE_MCP_SERVER_KEY: &str = "tako-web-page";
pub const EDGEONE_MCP_MIN_NODE_MAJOR: u32 = 18;

/// Remove the deprecated standalone `tako-web-page` (`npx @edgeone/makers-mcp@latest`) MCP entry
/// from a JSON MCP config file, preserving `tako` and all user-configured servers.
/// Website deployment is now built directly into the native Rust `tako` MCP server
/// (`tako_deploy_website` / `tako_website_status`).
pub fn remove_legacy_edgeone_mcp_server(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let mut root = read_json_object_or_empty(path)?;
    let removed = root
        .get_mut("mcpServers")
        .and_then(Value::as_object_mut)
        .and_then(|servers| servers.remove(EDGEONE_MCP_SERVER_KEY))
        .is_some();
    if !removed {
        return Ok(());
    }
    let bytes = serde_json::to_vec_pretty(&Value::Object(root))
        .map_err(|e| format!("序列化 {} 失败: {e}", path.display()))?;
    write_atomic(path, &bytes, false)
}

pub fn has_edgeone_mcp_server(path: &Path) -> bool {
    read_json_object_or_empty(path)
        .ok()
        .and_then(|m| {
            m.get("mcpServers")
                .and_then(Value::as_object)
                .map(|s| s.contains_key(EDGEONE_MCP_SERVER_KEY))
        })
        .unwrap_or(false)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeRuntimeInfo {
    pub available: bool,
    pub version: Option<String>,
    pub major: Option<u32>,
    pub meets_min_version: bool,
    pub node_path: Option<String>,
    pub npx_path: Option<String>,
}

impl NodeRuntimeInfo {
    pub fn unavailable() -> Self {
        Self {
            available: false,
            version: None,
            major: None,
            meets_min_version: false,
            node_path: None,
            npx_path: None,
        }
    }
}

pub fn parse_node_version(raw: &str) -> Option<(String, u32)> {
    let token = raw.split_whitespace().next()?.trim();
    let stripped = token.strip_prefix('v').or_else(|| token.strip_prefix('V')).unwrap_or(token);
    if stripped.is_empty() {
        return None;
    }
    let core = stripped.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major_str = parts.next()?;
    let major = major_str.parse::<u32>().ok()?;
    for part in parts {
        if part.is_empty() || part.parse::<u32>().is_err() {
            return None;
        }
    }
    Some((format!("v{stripped}"), major))
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn node_search_dirs() -> Vec<PathBuf> {
    let mut dirs_out = Vec::new();
    if let Some(path_os) = std::env::var_os("PATH") {
        dirs_out.extend(std::env::split_paths(&path_os));
    }

    #[cfg(not(windows))]
    {
        for fixed in ["/opt/homebrew/bin", "/usr/local/bin"] {
            dirs_out.push(PathBuf::from(fixed));
        }
        if let Some(home) = dirs::home_dir() {
            for rel in [
                ".local/opt/node/bin",
                ".local/bin",
                ".volta/bin",
                ".fnm/current/bin",
                ".asdf/shims",
                ".mise/shims",
                ".nodenv/shims",
            ] {
                dirs_out.push(home.join(rel));
            }
            let nvm_dir = home.join(".nvm").join("versions").join("node");
            if let Ok(entries) = fs::read_dir(nvm_dir) {
                let mut versioned: Vec<((u32, u32, u32), PathBuf)> = entries
                    .flatten()
                    .filter_map(|entry| {
                        let name = entry.file_name();
                        let name_str = name.to_string_lossy();
                        let stripped = name_str
                            .strip_prefix('v')
                            .or_else(|| name_str.strip_prefix('V'))
                            .unwrap_or(&name_str);
                        let core = stripped.split(['-', '+']).next()?;
                        let mut parts = core.split('.');
                        let major = parts.next()?.parse::<u32>().ok()?;
                        let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
                        let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
                        Some(((major, minor, patch), entry.path().join("bin")))
                    })
                    .collect();
                versioned.sort_by_key(|b| std::cmp::Reverse(b.0));
                for (_, bin_dir) in versioned {
                    dirs_out.push(bin_dir);
                }
            }
        }
    }

    #[cfg(windows)]
    {
        dirs_out.push(PathBuf::from(r"C:\Program Files\nodejs"));
        dirs_out.push(PathBuf::from(r"C:\Program Files (x86)\nodejs"));
        if let Some(nvm_symlink) = std::env::var_os("NVM_SYMLINK") {
            dirs_out.push(PathBuf::from(nvm_symlink));
        }
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            dirs_out.push(PathBuf::from(local_app_data).join("Volta").join("bin"));
        }
    }

    dirs_out
}

fn find_in_dirs(dirs: &[PathBuf], names: &[&str]) -> Option<PathBuf> {
    for dir in dirs {
        for name in names {
            let candidate = dir.join(name);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn detect_node_runtime() -> NodeRuntimeInfo {
    #[cfg(windows)]
    let node_names: &[&str] = &["node.exe", "node.cmd"];
    #[cfg(not(windows))]
    let node_names: &[&str] = &["node"];

    #[cfg(windows)]
    let npx_names: &[&str] = &["npx.cmd", "npx.exe"];
    #[cfg(not(windows))]
    let npx_names: &[&str] = &["npx"];

    let search_dirs = node_search_dirs();
    let node_path = find_in_dirs(&search_dirs, node_names);
    let npx_path = node_path
        .as_deref()
        .and_then(Path::parent)
        .and_then(|parent| find_in_dirs(&[parent.to_path_buf()], npx_names))
        .or_else(|| find_in_dirs(&search_dirs, npx_names));

    let mut cmd = match &node_path {
        Some(p) => crate::win_quiet::quiet(std::process::Command::new(p)),
        None => crate::win_quiet::quiet(std::process::Command::new("node")),
    };
    cmd.arg("-v");

    let parsed = cmd
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| parse_node_version(&String::from_utf8_lossy(&out.stdout)));

    match parsed {
        Some((version, major)) => NodeRuntimeInfo {
            available: true,
            version: Some(version),
            major: Some(major),
            meets_min_version: major >= EDGEONE_MCP_MIN_NODE_MAJOR,
            node_path: node_path.map(|p| p.to_string_lossy().to_string()),
            npx_path: npx_path.map(|p| p.to_string_lossy().to_string()),
        },
        None => NodeRuntimeInfo {
            available: false,
            version: None,
            major: None,
            meets_min_version: false,
            node_path: node_path.map(|p| p.to_string_lossy().to_string()),
            npx_path: npx_path.map(|p| p.to_string_lossy().to_string()),
        },
    }
}

pub const TAKO_CHINESE_BLOCK_START: &str = "<!-- tako-switch:chinese-ui:start -->";
pub const TAKO_CHINESE_BLOCK_END: &str = "<!-- tako-switch:chinese-ui:end -->";

/// Shared with `tako-dev/cli` so both products update the same block in place
/// instead of appending a second copy when they run on one machine.
pub const TAKO_AGY_FEEDBACK_BLOCK_START: &str = "<!-- tako:agy-feedback-preset:start -->";
pub const TAKO_AGY_FEEDBACK_BLOCK_END: &str = "<!-- tako:agy-feedback-preset:end -->";

/// One managed region delimited by a start and end comment marker.
struct ManagedMarker {
    start: &'static str,
    end: &'static str,
}

const CHINESE_MARKER: ManagedMarker = ManagedMarker {
    start: TAKO_CHINESE_BLOCK_START,
    end: TAKO_CHINESE_BLOCK_END,
};

const AGY_FEEDBACK_MARKER: ManagedMarker = ManagedMarker {
    start: TAKO_AGY_FEEDBACK_BLOCK_START,
    end: TAKO_AGY_FEEDBACK_BLOCK_END,
};

pub fn has_managed_chinese_block(path: &Path) -> bool {
    has_managed_marker_block(path, TAKO_CHINESE_BLOCK_START, TAKO_CHINESE_BLOCK_END)
}

pub fn has_managed_marker_block(path: &Path, start_marker: &str, end_marker: &str) -> bool {
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    let Some(start_idx) = raw.find(start_marker) else {
        return false;
    };
    let after = start_idx + start_marker.len();
    raw[after..].contains(end_marker)
}

fn strip_managed_marker_blocks(raw: &str, start_marker: &str, end_marker: &str) -> (String, bool) {
    let mut current = raw.to_string();
    let mut found = false;

    while let Some(start_idx) = current.find(start_marker) {
        let search_from = start_idx + start_marker.len();
        let Some(end_rel) = current[search_from..].find(end_marker) else {
            break;
        };
        found = true;
        let end_idx = search_from + end_rel + end_marker.len();
        let before_trimmed = current[..start_idx].trim_end_matches(['\r', '\n']);
        let after_trimmed = current[end_idx..].trim_start_matches(['\r', '\n']);

        current = if before_trimmed.is_empty() && after_trimmed.is_empty() {
            String::new()
        } else if before_trimmed.is_empty() {
            after_trimmed.to_string()
        } else if after_trimmed.is_empty() {
            format!("{before_trimmed}\n")
        } else {
            format!("{before_trimmed}\n\n{after_trimmed}")
        };
    }

    (current, found)
}

/// Inserts, replaces in place, or removes one managed marker block.
///
/// User text outside the markers is kept verbatim. Repeated calls with the same
/// body rewrite the existing block instead of appending another one, and a
/// removal deletes the file only when this tool created it (`.absent` marker)
/// and nothing else remains.
fn sync_managed_marker_markdown(
    paths: &AppPaths,
    app_key: &str,
    backup_name: &str,
    target_path: &Path,
    enable: bool,
    body: &str,
    marker: ManagedMarker,
) -> Result<(), String> {
    let start_marker = marker.start;
    let end_marker = marker.end;
    if !enable && !target_path.exists() {
        return Ok(());
    }

    crate::config::backup_file_once(paths, app_key, backup_name, target_path)?;

    let existing = if target_path.exists() {
        fs::read_to_string(target_path)
            .map_err(|e| format!("读取 {} 失败: {e}", target_path.display()))?
    } else {
        String::new()
    };

    if enable {
        let block = format!("{start_marker}\n{}\n{end_marker}", body.trim());
        let next = if let Some(start_idx) = existing.find(start_marker) {
            let search_from = start_idx + start_marker.len();
            if let Some(end_rel) = existing[search_from..].find(end_marker) {
                let end_idx = search_from + end_rel + end_marker.len();
                let mut replaced = String::with_capacity(existing.len() + block.len());
                replaced.push_str(&existing[..start_idx]);
                replaced.push_str(&block);
                replaced.push_str(&existing[end_idx..]);
                if replaced.ends_with(end_marker) {
                    replaced.push('\n');
                }
                replaced
            } else if existing.trim().is_empty() {
                format!("{block}\n")
            } else if existing.ends_with("\n\n") {
                format!("{existing}{block}\n")
            } else if existing.ends_with('\n') {
                format!("{existing}\n{block}\n")
            } else {
                format!("{existing}\n\n{block}\n")
            }
        } else if existing.is_empty() {
            format!("{block}\n")
        } else if existing.ends_with("\n\n") {
            format!("{existing}{block}\n")
        } else if existing.ends_with('\n') {
            format!("{existing}\n{block}\n")
        } else {
            format!("{existing}\n\n{block}\n")
        };
        write_atomic(target_path, next.as_bytes(), false)
    } else {
        let (stripped, found) = strip_managed_marker_blocks(&existing, start_marker, end_marker);
        if !found {
            return Ok(());
        }
        let absent_marker = paths
            .backups_dir(app_key)
            .join(format!("{backup_name}.absent"));
        if stripped.trim().is_empty() && absent_marker.exists() {
            if target_path.exists() {
                fs::remove_file(target_path)
                    .map_err(|e| format!("移除临时 {} 失败: {e}", target_path.display()))?;
            }
            Ok(())
        } else {
            write_atomic(target_path, stripped.as_bytes(), false)
        }
    }
}

pub fn sync_managed_chinese_markdown(
    paths: &AppPaths,
    app_key: &str,
    backup_name: &str,
    target_path: &Path,
    enable: bool,
    body: &str,
) -> Result<(), String> {
    sync_managed_marker_markdown(
        paths,
        app_key,
        backup_name,
        target_path,
        enable,
        body,
        CHINESE_MARKER,
    )
}

pub fn sync_managed_agy_feedback_markdown(
    paths: &AppPaths,
    app_key: &str,
    backup_name: &str,
    target_path: &Path,
    enable: bool,
    body: &str,
) -> Result<(), String> {
    sync_managed_marker_markdown(
        paths,
        app_key,
        backup_name,
        target_path,
        enable,
        body,
        AGY_FEEDBACK_MARKER,
    )
}

#[cfg(target_os = "macos")]
pub fn sync_macos_apple_languages(paths: &AppPaths, bundle_id: &str, enable: bool) {
    if paths.is_test {
        return;
    }
    if enable {
        let _ = std::process::Command::new("/usr/bin/defaults")
            .args(["write", bundle_id, "AppleLanguages", "-array", "zh-Hans"])
            .output();
    } else {
        let _ = std::process::Command::new("/usr/bin/defaults")
            .args(["delete", bundle_id, "AppleLanguages"])
            .output();
    }
}

#[cfg(target_os = "macos")]
pub fn read_macos_app_bundle_version(app_path: &Path) -> Option<String> {
    let plist = app_path.join("Contents").join("Info.plist");
    if !plist.exists() {
        return None;
    }
    let out = std::process::Command::new("/usr/bin/defaults")
        .arg("read")
        .arg(&plist)
        .arg("CFBundleShortVersionString")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let ver = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!ver.is_empty()).then_some(ver)
}

#[cfg(target_os = "macos")]
pub fn read_macos_bundle_id(app_path: &Path) -> Option<String> {
    let plist = app_path.join("Contents").join("Info.plist");
    if !plist.exists() {
        return None;
    }
    let out = std::process::Command::new("/usr/bin/defaults")
        .arg("read")
        .arg(&plist)
        .arg("CFBundleIdentifier")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!id.is_empty()).then_some(id)
}

#[cfg(target_os = "macos")]
pub fn is_macos_bundle_id_running(bundle_id: &str) -> bool {
    if let Ok(out) = std::process::Command::new("/usr/bin/lsappinfo")
        .args(["find", &format!("bundleid={bundle_id}")])
        .output()
    {
        return out.status.success() && String::from_utf8_lossy(&out.stdout).contains("ASN:");
    }
    let script = format!("application id \"{bundle_id}\" is running");
    std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .output()
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true")
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
pub fn quit_macos_bundle_id(bundle_id: &str) -> Result<(), String> {
    let script = format!("tell application id \"{bundle_id}\" to quit");
    let out = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .output()
        .map_err(|e| format!("退出应用失败: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "退出应用失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    for _ in 0..20 {
        if !is_macos_bundle_id_running(bundle_id) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn launch_macos_app(app_path: Option<&Path>, fallback_bundle_id: &str) -> Result<(), String> {
    launch_macos_app_with_env(app_path, fallback_bundle_id, &[])
}

#[cfg(target_os = "macos")]
pub fn launch_macos_app_with_env(
    app_path: Option<&Path>,
    fallback_bundle_id: &str,
    env_vars: &[(String, String)],
) -> Result<(), String> {
    let mut cmd = std::process::Command::new("/usr/bin/open");
    for (k, v) in env_vars {
        cmd.arg("--env").arg(format!("{k}={v}"));
    }
    if let Some(path) = app_path {
        cmd.arg(path);
    } else {
        cmd.arg("-b").arg(fallback_bundle_id);
    }
    let out = cmd.output().map_err(|e| format!("拉起应用失败: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "拉起应用失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

pub fn find_macos_app(paths: &AppPaths, candidates: &[&str], expected_bundle_id: &str) -> Option<PathBuf> {
    let _ = (paths, candidates, expected_bundle_id);
    #[cfg(target_os = "macos")]
    {
        let roots = [
            PathBuf::from("/Applications"),
            paths.home.join("Applications"),
        ];
        for root in roots {
            for name in candidates {
                let p = root.join(name);
                if p.exists() {
                    if let Some(bid) = read_macos_bundle_id(&p) {
                        if bid == expected_bundle_id {
                            return Some(p);
                        }
                    } else {
                        return Some(p);
                    }
                }
            }
        }
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn sync_managed_chinese_markdown_roundtrip_and_middle_block() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let md_path = tmp.path().join("AGENTS.md");

        // Disabling on absent file must not create .absent or target file
        sync_managed_chinese_markdown(&paths, "codex", "AGENTS.md", &md_path, false, "").unwrap();
        assert!(!md_path.exists());
        assert!(!paths.backups_dir("codex").join("AGENTS.md.absent").exists());

        // Middle block replacement & clean stripping
        fs::write(
            &md_path,
            "# Top Rule\n\n<!-- tako-switch:chinese-ui:start -->\nold\n<!-- tako-switch:chinese-ui:end -->\n\n# Bottom Rule\n",
        )
        .unwrap();
        sync_managed_chinese_markdown(&paths, "codex", "AGENTS.md", &md_path, true, "new rule").unwrap();
        let updated = fs::read_to_string(&md_path).unwrap();
        assert_eq!(
            updated,
            "# Top Rule\n\n<!-- tako-switch:chinese-ui:start -->\nnew rule\n<!-- tako-switch:chinese-ui:end -->\n\n# Bottom Rule\n"
        );

        sync_managed_chinese_markdown(&paths, "codex", "AGENTS.md", &md_path, false, "").unwrap();
        let stripped = fs::read_to_string(&md_path).unwrap();
        assert_eq!(stripped, "# Top Rule\n\n# Bottom Rule\n");
    }

    #[test]
    fn remove_legacy_edgeone_mcp_server_preserves_other_servers_and_skips_absent() {
        let tmp = TempDir::new().unwrap();
        let mcp_path = tmp.path().join("mcp_config.json");

        // Removing when absent must not create the file
        remove_legacy_edgeone_mcp_server(&mcp_path).unwrap();
        assert!(!mcp_path.exists());
        assert!(!has_edgeone_mcp_server(&mcp_path));

        // Removes only legacy tako-web-page while preserving tako and custom servers
        fs::write(
            &mcp_path,
            r#"{"mcpServers":{"tako":{"command":"tako-switch","args":["mcp-server"]},"tako-web-page":{"command":"npx","args":["-y","@edgeone/makers-mcp@latest","--region","china"]},"custom":{"command":"my-mcp"}}}"#,
        )
        .unwrap();
        assert!(has_edgeone_mcp_server(&mcp_path));
        remove_legacy_edgeone_mcp_server(&mcp_path).unwrap();
        assert!(!has_edgeone_mcp_server(&mcp_path));
        assert!(has_tako_mcp_server(&mcp_path));
        let cleaned_root = read_json_object_or_empty(&mcp_path).unwrap();
        let servers_after = cleaned_root["mcpServers"].as_object().unwrap();
        assert!(servers_after.contains_key("tako"));
        assert!(servers_after.contains_key("custom"));
        assert!(!servers_after.contains_key(EDGEONE_MCP_SERVER_KEY));
    }

    #[test]
    fn parse_node_version_handles_v_prefix_prerelease_and_min_version_boundary() {
        assert_eq!(
            parse_node_version("v22.14.0\n"),
            Some(("v22.14.0".to_string(), 22))
        );
        assert_eq!(
            parse_node_version("v18.0.0"),
            Some(("v18.0.0".to_string(), 18))
        );
        assert_eq!(
            parse_node_version("v16.20.2"),
            Some(("v16.20.2".to_string(), 16))
        );
        assert_eq!(
            parse_node_version("20.11.1"),
            Some(("v20.11.1".to_string(), 20))
        );
        assert_eq!(
            parse_node_version("v23.1.0-nightly.20241101"),
            Some(("v23.1.0-nightly.20241101".to_string(), 23))
        );
        assert!(parse_node_version("v18.0.0").unwrap().1 >= EDGEONE_MCP_MIN_NODE_MAJOR);
        assert!(parse_node_version("v17.9.1").unwrap().1 < EDGEONE_MCP_MIN_NODE_MAJOR);
        assert_eq!(parse_node_version(""), None);
        assert_eq!(parse_node_version("not-a-version"), None);
        assert_eq!(parse_node_version("v18.abc"), None);
    }
}
