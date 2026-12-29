pub mod antigravity;
pub mod antigravity_i18n;
pub mod asar_patch;
pub mod claude;
pub mod claude_code_seed;
pub mod claude_i18n;
pub(crate) mod claude_i18n_catalog;
pub(crate) mod claude_i18n_js_extract;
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
use crate::adapters::asar_patch::run_command_with_timeout;
#[cfg(target_os = "macos")]
pub fn sync_macos_apple_languages(paths: &AppPaths, bundle_id: &str, enable: bool) {
    if paths.is_test {
        return;
    }
    let mut cmd = std::process::Command::new("/usr/bin/defaults");
    if enable {
        cmd.args(["write", bundle_id, "AppleLanguages", "-array", "zh-Hans"]);
    } else {
        cmd.args(["delete", bundle_id, "AppleLanguages"]);
    }
    let _ = run_command_with_timeout(
        &mut cmd,
        std::time::Duration::from_secs(10),
        "defaults 同步应用语言偏好",
    );
}

#[cfg(target_os = "macos")]
pub fn read_macos_app_bundle_version(app_path: &Path) -> Option<String> {
    let plist = app_path.join("Contents").join("Info.plist");
    if !plist.exists() {
        return None;
    }
    let mut cmd = std::process::Command::new("/usr/bin/defaults");
    cmd.arg("read")
        .arg(&plist)
        .arg("CFBundleShortVersionString");
    let out = run_command_with_timeout(
        &mut cmd,
        std::time::Duration::from_secs(10),
        "defaults 读取应用版本",
    )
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
    let mut cmd = std::process::Command::new("/usr/bin/defaults");
    cmd.arg("read").arg(&plist).arg("CFBundleIdentifier");
    let out = run_command_with_timeout(
        &mut cmd,
        std::time::Duration::from_secs(10),
        "defaults 读取应用标识",
    )
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!id.is_empty()).then_some(id)
}

#[cfg(target_os = "macos")]
pub fn is_macos_bundle_id_running(bundle_id: &str) -> bool {
    let mut ls_cmd = std::process::Command::new("/usr/bin/lsappinfo");
    ls_cmd.args(["find", &format!("bundleid={bundle_id}")]);
    if let Ok(out) = run_command_with_timeout(
        &mut ls_cmd,
        std::time::Duration::from_secs(5),
        "lsappinfo 查询应用运行状态",
    ) {
        return out.status.success() && String::from_utf8_lossy(&out.stdout).contains("ASN:");
    }
    let script = format!("application id \"{bundle_id}\" is running");
    let mut osa_cmd = std::process::Command::new("/usr/bin/osascript");
    osa_cmd.arg("-e").arg(script);
    run_command_with_timeout(
        &mut osa_cmd,
        std::time::Duration::from_secs(8),
        "osascript 查询应用运行状态",
    )
    .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true")
    .unwrap_or(false)
}

#[cfg(target_os = "macos")]
pub fn quit_macos_bundle_id(bundle_id: &str) -> Result<(), String> {
    let script = format!("tell application id \"{bundle_id}\" to quit");
    let mut osa_cmd = std::process::Command::new("/usr/bin/osascript");
    osa_cmd.arg("-e").arg(script);
    let out = run_command_with_timeout(
        &mut osa_cmd,
        std::time::Duration::from_secs(15),
        "osascript 退出应用",
    )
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
pub fn reopen_and_activate_macos_bundle_id(bundle_id: &str) -> Result<(), String> {
    let script = format!("tell application id \"{bundle_id}\"\nreopen\nactivate\nend tell");
    let mut osa_cmd = std::process::Command::new("/usr/bin/osascript");
    osa_cmd.arg("-e").arg(script);
    let out = run_command_with_timeout(
        &mut osa_cmd,
        std::time::Duration::from_secs(10),
        "osascript 唤醒应用窗口",
    )
    .map_err(|e| format!("唤醒应用窗口失败: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "唤醒应用窗口失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn combine_macos_activate_results(
    open_res: Result<(), String>,
    reopen_res: Result<(), String>,
) -> Result<(), String> {
    match (open_res, reopen_res) {
        (Ok(()), _) | (_, Ok(())) => Ok(()),
        (Err(open_err), Err(reopen_err)) => Err(format!("{open_err}（{reopen_err}）")),
    }
}

/// Launch a macOS app normally when stopped, or explicitly reopen and activate
/// its foreground window when it is already running in the background (e.g.
/// all windows closed or hidden).
#[cfg(target_os = "macos")]
pub fn activate_or_launch_macos_app(
    app_path: Option<&Path>,
    bundle_id: &str,
) -> Result<(), String> {
    if !is_macos_bundle_id_running(bundle_id) {
        return launch_macos_app(app_path, bundle_id);
    }
    let open_res = launch_macos_app(app_path, bundle_id);
    let reopen_res = reopen_and_activate_macos_bundle_id(bundle_id);
    combine_macos_activate_results(open_res, reopen_res)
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

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn is_access_denied_io_error(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::PermissionDenied || err.raw_os_error() == Some(5)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn is_windows_apps_path(path: &Path) -> bool {
    let normalized = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    normalized.contains("\\windowsapps\\") || normalized.starts_with("windowsapps\\")
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn format_windows_apps_folder_target(aumid: &str) -> String {
    let trimmed = aumid.trim();
    if trimmed
        .to_ascii_lowercase()
        .starts_with("shell:appsfolder\\")
    {
        trimmed.to_string()
    } else {
        format!("shell:AppsFolder\\{trimmed}")
    }
}

/// Derive the main MSIX AUMID (`OpenAI.Codex_<publisherId>!App`) directly from a
/// running WindowsApps executable path without spawning PowerShell `Get-StartApps`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn derive_windows_codex_aumid_from_exe_path(path: &Path) -> Option<String> {
    let raw = path.to_string_lossy();
    let mut parts = raw.split(['\\', '/']).filter(|seg| !seg.is_empty());
    while let Some(seg) = parts.next() {
        if !seg.eq_ignore_ascii_case("WindowsApps") {
            continue;
        }
        let pkg_dir = parts.next()?;
        let lower = pkg_dir.to_ascii_lowercase();
        if !lower.starts_with("openai.codex_") {
            return None;
        }
        let (pkg_name, rest) = pkg_dir.split_once('_')?;
        let publisher_id = rest.rsplit('_').next()?;
        if publisher_id.is_empty() || !publisher_id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        return Some(format!("{pkg_name}_{publisher_id}!App"));
    }
    None
}

/// Pure eligibility predicate for a visible top-level desktop window that can
/// be restored and brought directly to the foreground on Windows.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn is_eligible_visible_main_window(
    is_visible: bool,
    has_owner: bool,
    is_tool_window: bool,
    is_iconic: bool,
    width: i32,
    height: i32,
) -> bool {
    is_visible && !has_owner && !is_tool_window && (is_iconic || (width > 0 && height > 0))
}

/// Pure eligibility predicate for a hidden Electron main window (`SW_HIDE`, e.g.
/// closed to tray) used only as a last-resort fallback after MSIX activation
/// produces no visible window. Strictly requires Chromium's `Chrome_WidgetWin_1`
/// class, a non-empty title, and main-window dimensions so helper/offscreen
/// windows are never revealed.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn is_eligible_hidden_electron_main_window(
    is_visible: bool,
    has_owner: bool,
    is_tool_window: bool,
    class_name: &str,
    title_len: i32,
    width: i32,
    height: i32,
) -> bool {
    !is_visible
        && !has_owner
        && !is_tool_window
        && class_name == "Chrome_WidgetWin_1"
        && title_len > 0
        && width >= 200
        && height >= 150
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn should_fallback_windows_apps_folder_spawn(err: &std::io::Error) -> bool {
    is_access_denied_io_error(err) || err.kind() == std::io::ErrorKind::NotFound
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn launch_with_conditional_fallback<FPred, FPrimary, FFallback>(
    app_label: &str,
    should_fallback: FPred,
    primary_spawn: FPrimary,
    shell_fallback: FFallback,
) -> Result<(), String>
where
    FPred: FnOnce(&std::io::Error) -> bool,
    FPrimary: FnOnce() -> std::io::Result<()>,
    FFallback: FnOnce() -> Result<(), String>,
{
    match primary_spawn() {
        Ok(()) => Ok(()),
        Err(err) if should_fallback(&err) => shell_fallback().map_err(|fb_err| {
            format!("启动 {app_label} 失败: {err}（Windows Shell 回退也失败: {fb_err}）")
        }),
        Err(err) => Err(format!("启动 {app_label} 失败: {err}")),
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn launch_with_permission_denied_fallback<FPrimary, FFallback>(
    app_label: &str,
    primary_spawn: FPrimary,
    shell_fallback: FFallback,
) -> Result<(), String>
where
    FPrimary: FnOnce() -> std::io::Result<()>,
    FFallback: FnOnce() -> Result<(), String>,
{
    launch_with_conditional_fallback(
        app_label,
        is_access_denied_io_error,
        primary_spawn,
        shell_fallback,
    )
}

#[cfg(target_os = "windows")]
pub(crate) fn shell_execute_open_windows(
    target: &std::ffi::OsStr,
    working_dir: Option<&Path>,
) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut std::ffi::c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    const SW_SHOWNORMAL: i32 = 1;
    let op: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
    let target_w: Vec<u16> = target.encode_wide().chain(Some(0)).collect();
    let dir_w: Option<Vec<u16>> =
        working_dir.map(|d| d.as_os_str().encode_wide().chain(Some(0)).collect());
    let dir_ptr = dir_w.as_ref().map_or(std::ptr::null(), Vec::as_ptr);

    // SAFETY: `op`, `target_w`, and optional `dir_w` are NUL-terminated UTF-16 buffers
    // that remain alive for the entire duration of the `ShellExecuteW` call.
    let ret = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target_w.as_ptr(),
            std::ptr::null(),
            dir_ptr,
            SW_SHOWNORMAL,
        )
    };
    if ret > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecuteW={ret}"))
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn activate_windows_apps_folder(app_label: &str, aumid: &str) -> Result<(), String> {
    let target = format_windows_apps_folder_target(aumid);
    // Prefer ShellExecuteW in the foreground caller context so Windows transfers
    // foreground activation rights to an already-running MSIX/Electron instance.
    match shell_execute_open_windows(std::ffi::OsStr::new(&target), None) {
        Ok(()) => Ok(()),
        Err(shell_err) => launch_windows_apps_folder(app_label, aumid)
            .map_err(|fallback_err| format!("{fallback_err}（ShellExecuteW 优先激活失败: {shell_err}）")),
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn launch_windows_apps_folder(app_label: &str, aumid: &str) -> Result<(), String> {
    let target = format_windows_apps_folder_target(aumid);
    launch_with_conditional_fallback(
        app_label,
        should_fallback_windows_apps_folder_spawn,
        || {
            let mut cmd = std::process::Command::new("explorer.exe");
            cmd.arg(&target);
            crate::win_quiet::quiet(cmd).spawn().map(|_| ())
        },
        || {
            let mut attempts = Vec::new();
            match shell_execute_open_windows(std::ffi::OsStr::new(&target), None) {
                Ok(()) => return Ok(()),
                Err(e) => attempts.push(e),
            }
            if let Some(sys_root) = std::env::var_os("SystemRoot") {
                let explorer_path = PathBuf::from(sys_root).join("explorer.exe");
                if explorer_path.is_file() {
                    let mut cmd = std::process::Command::new(&explorer_path);
                    cmd.arg(&target);
                    match crate::win_quiet::quiet(cmd).spawn() {
                        Ok(_) => return Ok(()),
                        Err(e) => attempts.push(format!("systemroot_explorer={e}")),
                    }
                }
            }
            Err(attempts.join("; "))
        },
    )
}

#[cfg(target_os = "windows")]
pub(crate) fn launch_windows_exe_with_fallback(
    app_label: &str,
    exe: &Path,
    working_dir: Option<&Path>,
    env_vars: &[(&str, Option<&str>)],
    fallback_aumid: Option<&str>,
) -> Result<(), String> {
    launch_with_permission_denied_fallback(
        app_label,
        || {
            use std::os::windows::process::CommandExt;
            let mut cmd = std::process::Command::new(exe);
            if let Some(dir) = working_dir {
                cmd.current_dir(dir);
            }
            for (k, v) in env_vars {
                if let Some(val) = v {
                    cmd.env(k, val);
                } else {
                    cmd.env_remove(k);
                }
            }
            cmd.creation_flags(
                crate::win_quiet::CREATE_NO_WINDOW
                    | crate::win_quiet::DETACHED_PROCESS
                    | crate::win_quiet::CREATE_NEW_PROCESS_GROUP,
            );
            cmd.spawn().map(|_| ())
        },
        || {
            let mut attempts = Vec::new();
            let trimmed_aumid = fallback_aumid.map(str::trim).filter(|s| !s.is_empty());
            let is_winapps = is_windows_apps_path(exe);

            if let Some(aumid) = trimmed_aumid.filter(|_| is_winapps) {
                let target = format_windows_apps_folder_target(aumid);
                match shell_execute_open_windows(std::ffi::OsStr::new(&target), None) {
                    Ok(()) => return Ok(()),
                    Err(e) => attempts.push(format!("apps_folder_shell={e}")),
                }
                let mut cmd = std::process::Command::new("explorer.exe");
                cmd.arg(&target);
                match crate::win_quiet::quiet(cmd).spawn() {
                    Ok(_) => return Ok(()),
                    Err(e) => attempts.push(format!("apps_folder_explorer={e}")),
                }
            }

            match shell_execute_open_windows(exe.as_os_str(), working_dir) {
                Ok(()) => return Ok(()),
                Err(e) => attempts.push(e),
            }

            if let Some(aumid) = trimmed_aumid.filter(|_| !is_winapps) {
                let target = format_windows_apps_folder_target(aumid);
                match shell_execute_open_windows(std::ffi::OsStr::new(&target), None) {
                    Ok(()) => return Ok(()),
                    Err(e) => attempts.push(format!("aumid_shell={e}")),
                }
            }

            let mut cmd = std::process::Command::new("explorer.exe");
            cmd.arg(exe);
            match crate::win_quiet::quiet(cmd).spawn() {
                Ok(_) => Ok(()),
                Err(e) => {
                    attempts.push(format!("explorer={e}"));
                    Err(attempts.join("; "))
                }
            }
        },
    )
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

    #[test]
    fn windows_launch_fallback_recovers_on_permission_denied_and_preserves_other_errors() {
        let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "拒绝访问。");
        assert!(is_access_denied_io_error(&denied));
        let os_err_5 = std::io::Error::from_raw_os_error(5);
        assert!(is_access_denied_io_error(&os_err_5));
        let not_found = std::io::Error::new(std::io::ErrorKind::NotFound, "missing");
        assert!(!is_access_denied_io_error(&not_found));
        assert!(should_fallback_windows_apps_folder_spawn(&denied));
        assert!(should_fallback_windows_apps_folder_spawn(&not_found));

        // Direct spawn PermissionDenied -> triggers Windows Shell fallback and succeeds.
        let mut fallback_ran = false;
        let res = launch_with_permission_denied_fallback(
            "WorkBuddy",
            || Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "拒绝访问。")),
            || {
                fallback_ran = true;
                Ok(())
            },
        );
        assert!(res.is_ok());
        assert!(fallback_ran);

        // When both direct spawn and Shell fallback fail, surface both diagnostics.
        let both_err = launch_with_permission_denied_fallback(
            "WorkBuddy",
            || Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "拒绝访问。")),
            || Err("ShellExecuteW=5; explorer=denied".to_string()),
        )
        .unwrap_err();
        assert!(both_err.contains("启动 WorkBuddy 失败"));
        assert!(both_err.contains("ShellExecuteW=5"));

        // Non-permission errors must NOT trigger fallback.
        let mut fallback_ran_not_found = false;
        let nf_err = launch_with_permission_denied_fallback(
            "WorkBuddy",
            || Err(std::io::Error::new(std::io::ErrorKind::NotFound, "not found")),
            || {
                fallback_ran_not_found = true;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(!fallback_ran_not_found);
        assert!(nf_err.contains("启动 WorkBuddy 失败"));
        assert!(!nf_err.contains("Windows Shell 回退"));

        // WindowsApps path detection & AppsFolder URI formatting.
        assert!(is_windows_apps_path(Path::new(
            r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1212.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe"
        )));
        assert!(!is_windows_apps_path(Path::new(
            r"C:\Program Files\WorkBuddy\WorkBuddy.exe"
        )));
        assert_eq!(
            format_windows_apps_folder_target("OpenAI.Codex_2p2nqsd0c76g0!App"),
            "shell:AppsFolder\\OpenAI.Codex_2p2nqsd0c76g0!App"
        );
        assert_eq!(
            format_windows_apps_folder_target("shell:AppsFolder\\OpenAI.Codex_2p2nqsd0c76g0!App"),
            "shell:AppsFolder\\OpenAI.Codex_2p2nqsd0c76g0!App"
        );
    }

    #[test]
    fn derive_windows_codex_aumid_handles_msix_and_rejects_standalone_or_non_winapps() {
        assert_eq!(
            derive_windows_codex_aumid_from_exe_path(Path::new(
                r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1120.6357.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe"
            )),
            Some("OpenAI.Codex_2p2nqsd0c76g0!App".to_string())
        );
        assert_eq!(
            derive_windows_codex_aumid_from_exe_path(Path::new(
                "C:/Program Files/WindowsApps/OpenAI.Codex_26.1220.1.0_arm64__2p2nqsd0c76g0/app/Codex.exe"
            )),
            Some("OpenAI.Codex_2p2nqsd0c76g0!App".to_string())
        );
        // Must never misclassify standalone ChatGPT Desktop or CLI binaries.
        assert_eq!(
            derive_windows_codex_aumid_from_exe_path(Path::new(
                r"C:\Program Files\WindowsApps\OpenAI.ChatGPT-Desktop_1.2026.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe"
            )),
            None
        );
        assert_eq!(
            derive_windows_codex_aumid_from_exe_path(Path::new(
                r"C:\Users\alice\.local\bin\codex.exe"
            )),
            None
        );
        assert_eq!(
            derive_windows_codex_aumid_from_exe_path(Path::new(
                r"C:\Program Files\WindowsApps\OpenAI.Codex_invalid!\app\ChatGPT.exe"
            )),
            None
        );
    }

    #[test]
    fn combine_macos_activate_results_tolerates_single_channel_failure() {
        assert!(combine_macos_activate_results(Ok(()), Ok(())).is_ok());
        // Automation permission denied on osascript must not fail a working `open` call.
        assert!(combine_macos_activate_results(Ok(()), Err("osascript denied".into())).is_ok());
        // If `open` failed but AppleScript reopen+activate succeeded, treat as success.
        assert!(combine_macos_activate_results(Err("open failed".into()), Ok(())).is_ok());
        let err =
            combine_macos_activate_results(Err("open failed".into()), Err("reopen failed".into()))
                .unwrap_err();
        assert!(err.contains("open failed"));
        assert!(err.contains("reopen failed"));
    }

    #[test]
    fn windows_main_window_eligibility_predicates_filter_helper_windows() {
        // Normal visible or minimized top-level window is eligible.
        assert!(is_eligible_visible_main_window(true, false, false, false, 1280, 800));
        assert!(is_eligible_visible_main_window(true, false, false, true, 0, 0));
        // Invisible, owned, tool, or zero-size non-iconic windows are excluded.
        assert!(!is_eligible_visible_main_window(false, false, false, false, 1280, 800));
        assert!(!is_eligible_visible_main_window(true, true, false, false, 1280, 800));
        assert!(!is_eligible_visible_main_window(true, false, true, false, 1280, 800));
        assert!(!is_eligible_visible_main_window(true, false, false, false, 0, 0));

        // Hidden Electron main window fallback only admits titled Chrome_WidgetWin_1 with real size.
        assert!(is_eligible_hidden_electron_main_window(
            false,
            false,
            false,
            "Chrome_WidgetWin_1",
            5,
            1024,
            720
        ));
        assert!(!is_eligible_hidden_electron_main_window(
            false,
            false,
            false,
            "Chrome_WidgetWin_0",
            5,
            1024,
            720
        ));
        assert!(!is_eligible_hidden_electron_main_window(
            false,
            false,
            false,
            "Chrome_WidgetWin_1",
            0,
            1024,
            720
        ));
        assert!(!is_eligible_hidden_electron_main_window(
            false,
            false,
            false,
            "Chrome_WidgetWin_1",
            5,
            120,
            100
        ));
        assert!(!is_eligible_hidden_electron_main_window(
            false,
            true,
            false,
            "Chrome_WidgetWin_1",
            5,
            1024,
            720
        ));
        assert!(!is_eligible_hidden_electron_main_window(
            false,
            false,
            true,
            "Chrome_WidgetWin_1",
            5,
            1024,
            720
        ));
    }
}
