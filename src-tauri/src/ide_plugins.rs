use crate::adapters::antigravity::AntigravityAdapter;
#[cfg(target_os = "macos")]
use crate::adapters::antigravity::STALE_AGY_ENV_KEYS;
use crate::adapters::claude::ClaudeAdapter;
use crate::adapters::codex::CodexAdapter;
use crate::adapters::{
    has_tako_mcp_server, merge_tako_mcp_server, read_json_object_or_empty, AppId, AppMode,
    DesktopAppAdapter,
};
use crate::agy_proxy::{
    active_gateway_port, claude_code_proxy_base_url, ensure_gateway_service, is_local_tako_gateway_url,
    is_proxy_healthy, is_tako_gateway_route_url, local_gateway_url, stop_gateway_service_if_unused,
    CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN,
};
use crate::config::{
    backup_file_once, read_backup, read_main_api_key, read_switch_state, write_atomic, AppPaths,
    IdeEditorId, IdePluginId,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
#[cfg(target_os = "macos")]
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(target_os = "macos")]
use crate::adapters::{
    is_macos_bundle_id_running, quit_macos_bundle_id, read_macos_app_bundle_version,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeDiagnosticResult {
    pub issues: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdePluginSnapshot {
    pub id: IdePluginId,
    pub editor_id: IdeEditorId,
    pub extension_id: String,
    pub name: String,
    pub installed: bool,
    pub version: Option<String>,
    pub install_path: Option<String>,
    pub mode: AppMode,
    pub supported_modes: Vec<AppMode>,
    pub mcp_enabled: bool,
    pub shares_desktop_config: bool,
    pub shared_with_app_id: Option<AppId>,
    pub requires_editor_restart: bool,
    pub restart_hint: String,
    pub config_paths: Vec<String>,
    pub diagnostic: IdeDiagnosticResult,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeEditorSnapshot {
    pub id: IdeEditorId,
    pub name: String,
    pub installed: bool,
    pub running: bool,
    pub version: Option<String>,
    pub app_path: Option<String>,
    pub cli_path: Option<String>,
    pub cli_available: bool,
    pub settings_path: String,
    pub extensions_dir: String,
    pub has_settings_backup: bool,
    pub download_url: String,
    pub plugins: Vec<IdePluginSnapshot>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdePluginsSnapshot {
    pub editors: Vec<IdeEditorSnapshot>,
    pub recommended_editor: IdeEditorId,
    pub installed_editor_count: usize,
    pub active_tako_plugin_count: usize,
    pub local_gateway_healthy: bool,
    pub local_gateway_url: String,
    pub claude_code_gateway_url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeActionOutcome {
    pub editor_id: IdeEditorId,
    pub plugin_id: Option<IdePluginId>,
    pub message: String,
    pub needs_editor_restart: bool,
    pub snapshot: IdePluginsSnapshot,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeBatchApplyResult {
    pub applied_editors: Vec<IdeEditorId>,
    pub failed_editors: Vec<String>,
    pub message: String,
    pub snapshot: IdePluginsSnapshot,
}

#[derive(Debug, Clone)]
struct InstalledExtensionInfo {
    version: Option<String>,
    install_path: Option<PathBuf>,
}

struct EditorSpec {
    user_data_dir_name: &'static str,
    extensions_dot_dir: &'static str,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    macos_app_names: &'static [&'static str],
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    macos_bundle_id: &'static str,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    macos_cli_rel: &'static str,
    cli_names: &'static [&'static str],
    download_url: &'static str,
}

fn editor_spec(id: IdeEditorId) -> EditorSpec {
    match id {
        IdeEditorId::TraeCn => EditorSpec {
            user_data_dir_name: "Trae CN",
            extensions_dot_dir: ".trae-cn",
            macos_app_names: &["Trae CN.app"],
            macos_bundle_id: "cn.trae.app",
            macos_cli_rel: "Contents/Resources/app/bin/trae-cn",
            cli_names: &["trae-cn"],
            download_url: "https://www.trae.cn/",
        },
        IdeEditorId::Vscode => EditorSpec {
            user_data_dir_name: "Code",
            extensions_dot_dir: ".vscode",
            macos_app_names: &["Visual Studio Code.app"],
            macos_bundle_id: "com.microsoft.VSCode",
            macos_cli_rel: "Contents/Resources/app/bin/code",
            cli_names: &["code"],
            download_url: "https://code.visualstudio.com/",
        },
        IdeEditorId::VscodeInsiders => EditorSpec {
            user_data_dir_name: "Code - Insiders",
            extensions_dot_dir: ".vscode-insiders",
            macos_app_names: &["Visual Studio Code - Insiders.app"],
            macos_bundle_id: "com.microsoft.VSCodeInsiders",
            macos_cli_rel: "Contents/Resources/app/bin/code",
            cli_names: &["code-insiders"],
            download_url: "https://code.visualstudio.com/insiders/",
        },
        IdeEditorId::Cursor => EditorSpec {
            user_data_dir_name: "Cursor",
            extensions_dot_dir: ".cursor",
            macos_app_names: &["Cursor.app"],
            macos_bundle_id: "com.todesktop.230313mzl4w4u92",
            macos_cli_rel: "Contents/Resources/app/bin/cursor",
            cli_names: &["cursor"],
            download_url: "https://www.cursor.com/",
        },
        IdeEditorId::Windsurf => EditorSpec {
            user_data_dir_name: "Windsurf",
            extensions_dot_dir: ".windsurf",
            macos_app_names: &["Windsurf.app"],
            macos_bundle_id: "com.exafunction.windsurf",
            macos_cli_rel: "Contents/Resources/app/bin/windsurf",
            cli_names: &["windsurf"],
            download_url: "https://windsurf.com/",
        },
    }
}

pub fn editor_backup_bucket(editor: IdeEditorId) -> String {
    format!("ide-{}", editor.as_str())
}

pub fn editor_user_data_dir(paths: &AppPaths, editor: IdeEditorId) -> PathBuf {
    let spec = editor_spec(editor);
    #[cfg(target_os = "macos")]
    {
        paths
            .home
            .join("Library")
            .join("Application Support")
            .join(spec.user_data_dir_name)
    }
    #[cfg(target_os = "windows")]
    {
        if paths.is_test {
            return paths
                .home
                .join("AppData")
                .join("Roaming")
                .join(spec.user_data_dir_name);
        }
        let roaming = std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| paths.home.join("AppData").join("Roaming"));
        roaming.join(spec.user_data_dir_name)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if paths.is_test {
            return paths.home.join(".config").join(spec.user_data_dir_name);
        }
        let cfg = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| paths.home.join(".config"));
        cfg.join(spec.user_data_dir_name)
    }
}

pub fn editor_settings_path(paths: &AppPaths, editor: IdeEditorId) -> PathBuf {
    editor_user_data_dir(paths, editor)
        .join("User")
        .join("settings.json")
}

pub fn editor_extensions_dir(paths: &AppPaths, editor: IdeEditorId) -> PathBuf {
    let spec = editor_spec(editor);
    paths.home.join(spec.extensions_dot_dir).join("extensions")
}

/// Strips JSONC `//` line comments, `/* ... */` block comments, and trailing commas
/// before `}` / `]` while leaving string literals untouched.
pub fn strip_jsonc_comments_and_trailing_commas(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut no_comments = Vec::with_capacity(len);
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < len {
        let ch = chars[i];
        if in_string {
            no_comments.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }

        if ch == '"' {
            in_string = true;
            no_comments.push(ch);
            i += 1;
            continue;
        }

        if ch == '/' && i + 1 < len && chars[i + 1] == '/' {
            i += 2;
            while i < len && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }

        if ch == '/' && i + 1 < len && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < len && !(chars[i] == '*' && chars[i + 1] == '/') {
                if chars[i] == '\n' {
                    no_comments.push('\n');
                }
                i += 1;
            }
            if i + 1 < len {
                i += 2;
            } else {
                i = len;
            }
            continue;
        }

        no_comments.push(ch);
        i += 1;
    }

    // Second pass: remove trailing commas before `}` or `]` outside strings.
    let nc_len = no_comments.len();
    let mut out = String::with_capacity(nc_len);
    let mut j = 0;
    in_string = false;
    escaped = false;

    while j < nc_len {
        let ch = no_comments[j];
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            j += 1;
            continue;
        }

        if ch == '"' {
            in_string = true;
            out.push(ch);
            j += 1;
            continue;
        }

        if ch == ',' {
            let mut k = j + 1;
            while k < nc_len && no_comments[k].is_whitespace() {
                k += 1;
            }
            if k < nc_len && matches!(no_comments[k], '}' | ']') {
                j += 1;
                continue;
            }
        }

        out.push(ch);
        j += 1;
    }

    out
}

pub fn read_jsonc_object_or_empty(path: &Path) -> Result<Map<String, Value>, String> {
    if !path.exists() {
        return Ok(Map::new());
    }
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Map::new());
    }
    let cleaned = strip_jsonc_comments_and_trailing_commas(trimmed);
    let val: Value = serde_json::from_str(&cleaned).map_err(|e| {
        format!(
            "解析编辑器配置 {} 失败（请检查 JSON/JSONC 语法）: {e}",
            path.display()
        )
    })?;
    val.as_object()
        .cloned()
        .ok_or_else(|| format!("{} 顶层必须为 JSON 对象", path.display()))
}

fn find_editor_app_path(paths: &AppPaths, editor: IdeEditorId) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let spec = editor_spec(editor);
        let mut roots = vec![paths.home.join("Applications")];
        if !paths.is_test {
            roots.insert(0, PathBuf::from("/Applications"));
        }
        for root in roots {
            for name in spec.macos_app_names {
                let candidate = root.join(name);
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
        None
    }
    #[cfg(target_os = "windows")]
    {
        if paths.is_test {
            return None;
        }
        let local = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| paths.home.join("AppData").join("Local"));
        let pf = std::env::var_os("ProgramFiles")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
        let candidates: Vec<PathBuf> = match editor {
            IdeEditorId::TraeCn => vec![
                local.join("Programs").join("Trae CN").join("Trae CN.exe"),
                pf.join("Trae CN").join("Trae CN.exe"),
            ],
            IdeEditorId::Vscode => vec![
                local.join("Programs").join("Microsoft VS Code").join("Code.exe"),
                pf.join("Microsoft VS Code").join("Code.exe"),
            ],
            IdeEditorId::VscodeInsiders => vec![
                local
                    .join("Programs")
                    .join("Microsoft VS Code Insiders")
                    .join("Code - Insiders.exe"),
                pf.join("Microsoft VS Code Insiders")
                    .join("Code - Insiders.exe"),
            ],
            IdeEditorId::Cursor => vec![
                local.join("Programs").join("cursor").join("Cursor.exe"),
                local.join("Programs").join("Cursor").join("Cursor.exe"),
                pf.join("Cursor").join("Cursor.exe"),
            ],
            IdeEditorId::Windsurf => vec![
                local.join("Programs").join("Windsurf").join("Windsurf.exe"),
                pf.join("Windsurf").join("Windsurf.exe"),
            ],
        };
        candidates.into_iter().find(|p| p.exists())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (paths, editor);
        None
    }
}

fn find_in_path(names: &[&str]) -> Option<PathBuf> {
    let mut search_dirs: Vec<PathBuf> = Vec::new();
    if let Some(path_var) = std::env::var_os("PATH") {
        search_dirs.extend(std::env::split_paths(&path_var));
    }
    #[cfg(not(windows))]
    {
        for extra in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/snap/bin"] {
            search_dirs.push(PathBuf::from(extra));
        }
    }
    for dir in search_dirs {
        for name in names {
            #[cfg(windows)]
            {
                for ext in [".cmd", ".exe", ""] {
                    let candidate = dir.join(format!("{name}{ext}"));
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
            #[cfg(not(windows))]
            {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn find_editor_cli(paths: &AppPaths, editor: IdeEditorId, app_path: Option<&Path>) -> Option<PathBuf> {
    let spec = editor_spec(editor);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = app_path;

    // Check embedded CLI inside app bundle first (never depends on user's shell PATH).
    #[cfg(target_os = "macos")]
    if let Some(app) = app_path {
        let embedded = app.join(spec.macos_cli_rel);
        if embedded.is_file() {
            return Some(embedded);
        }
    }

    #[cfg(target_os = "windows")]
    if let Some(app) = app_path {
        if let Some(dir) = app.parent() {
            for cli in spec.cli_names {
                let direct = dir.join("bin").join(format!("{cli}.cmd"));
                if direct.is_file() {
                    return Some(direct);
                }
                let nested = dir
                    .join("resources")
                    .join("app")
                    .join("bin")
                    .join(format!("{cli}.cmd"));
                if nested.is_file() {
                    return Some(nested);
                }
            }
        }
    }

    if paths.is_test {
        let test_cli = paths.home.join("bin").join(spec.cli_names[0]);
        return test_cli.is_file().then_some(test_cli);
    }

    find_in_path(spec.cli_names)
}

fn is_editor_running(paths: &AppPaths, editor: IdeEditorId) -> bool {
    if paths.is_test {
        return false;
    }
    let spec = editor_spec(editor);
    #[cfg(target_os = "macos")]
    {
        is_macos_bundle_id_running(spec.macos_bundle_id)
    }
    #[cfg(target_os = "windows")]
    {
        let image = match editor {
            IdeEditorId::TraeCn => "Trae CN.exe",
            IdeEditorId::Vscode => "Code.exe",
            IdeEditorId::VscodeInsiders => "Code - Insiders.exe",
            IdeEditorId::Cursor => "Cursor.exe",
            IdeEditorId::Windsurf => "Windsurf.exe",
        };
        let _ = spec;
        crate::win_quiet::quiet(Command::new("tasklist"))
            .args(["/FI", &format!("IMAGENAME eq {image}"), "/NH"])
            .output()
            .map(|o| {
                o.status.success()
                    && String::from_utf8_lossy(&o.stdout)
                        .to_ascii_lowercase()
                        .contains(&image.to_ascii_lowercase())
            })
            .unwrap_or(false)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = spec;
        false
    }
}

fn read_editor_version(app_path: Option<&Path>) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        app_path.and_then(read_macos_app_bundle_version)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app_path;
        None
    }
}

fn read_installed_extension(
    extensions_dir: &Path,
    extension_id: &str,
) -> Option<InstalledExtensionInfo> {
    let manifest_path = extensions_dir.join("extensions.json");
    if let Ok(raw) = fs::read_to_string(&manifest_path) {
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw) {
            let mut matched: Option<InstalledExtensionInfo> = None;
            for item in items {
                let id = item
                    .get("identifier")
                    .and_then(|v| v.get("id"))
                    .and_then(Value::as_str);
                if !id.is_some_and(|s| s.eq_ignore_ascii_case(extension_id)) {
                    continue;
                }
                let version = item
                    .get("version")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let loc_path = item
                    .get("location")
                    .and_then(|v| v.get("path").or_else(|| v.get("fsPath")))
                    .and_then(Value::as_str)
                    .map(PathBuf::from)
                    .or_else(|| {
                        item.get("relativeLocation")
                            .and_then(Value::as_str)
                            .map(|rel| extensions_dir.join(rel))
                    });
                // Skip stale manifest entries whose folder was removed.
                if let Some(ref p) = loc_path {
                    if !p.exists() {
                        continue;
                    }
                }
                matched = Some(InstalledExtensionInfo {
                    version,
                    install_path: loc_path,
                });
            }
            if matched.is_some() {
                return matched;
            }
        }
    }

    // Fallback: scan immediate directories matching `<extension_id>-*`
    let prefix = format!("{}-", extension_id.to_ascii_lowercase());
    let entries = fs::read_dir(extensions_dir).ok()?;
    let mut best: Option<(String, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let lower = name_str.to_ascii_lowercase();
        if !lower.starts_with(&prefix) {
            continue;
        }
        let ver = fs::read_to_string(path.join("package.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|v| v.get("version").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| name_str[prefix.len()..].to_string());
        if best.as_ref().is_none_or(|(prev, _)| ver > *prev) {
            best = Some((ver, path));
        }
    }
    best.map(|(version, install_path)| InstalledExtensionInfo {
        version: (!version.is_empty()).then_some(version),
        install_path: Some(install_path),
    })
}

fn read_claude_code_env_var<'a>(settings: &'a Map<String, Value>, var_name: &str) -> Option<&'a str> {
    let arr = settings
        .get("claudeCode.environmentVariables")
        .and_then(Value::as_array)?;
    for item in arr {
        let obj = item.as_object()?;
        if obj.get("name").and_then(Value::as_str) == Some(var_name) {
            return obj.get("value").and_then(Value::as_str);
        }
    }
    None
}

const IDE_CLAUDE_CODE_MANAGED_ENV: [&str; 3] = [
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_API_KEY",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IdeClaudeCodeEnvSnapshot {
    #[serde(default)]
    original: Map<String, Value>,
    #[serde(default)]
    absent: Vec<String>,
    #[serde(default)]
    written: Map<String, Value>,
    #[serde(default)]
    login_prompt_captured: bool,
    #[serde(default)]
    original_login_prompt_present: bool,
    #[serde(default)]
    original_login_prompt: Option<bool>,
    #[serde(default)]
    written_login_prompt: bool,
}

fn ide_claude_code_env_snapshot_path(paths: &AppPaths, editor: IdeEditorId) -> PathBuf {
    paths
        .backups_dir(&editor_backup_bucket(editor))
        .join("claude_code_env.snapshot.json")
}

fn read_ide_claude_code_env_snapshot(
    paths: &AppPaths,
    editor: IdeEditorId,
) -> Option<IdeClaudeCodeEnvSnapshot> {
    let raw = fs::read(ide_claude_code_env_snapshot_path(paths, editor)).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn write_ide_claude_code_env_snapshot(
    paths: &AppPaths,
    editor: IdeEditorId,
    snapshot: &IdeClaudeCodeEnvSnapshot,
) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(snapshot)
        .map_err(|e| format!("序列化 IDE Claude Code 环境变量快照失败: {e}"))?;
    write_atomic(
        &ide_claude_code_env_snapshot_path(paths, editor),
        &bytes,
        true,
    )
}

fn clear_ide_claude_code_env_snapshot(paths: &AppPaths, editor: IdeEditorId) {
    let path = ide_claude_code_env_snapshot_path(paths, editor);
    if path.exists() {
        let _ = fs::remove_file(path);
    }
}

fn ide_written_str<'a>(snapshot: &'a IdeClaudeCodeEnvSnapshot, name: &str) -> Option<&'a str> {
    snapshot
        .written
        .get(name)
        .and_then(Value::as_str)
        .map(str::trim)
}

fn is_tako_owned_ide_env(
    name: &str,
    value: Option<&str>,
    snapshot: Option<&IdeClaudeCodeEnvSnapshot>,
) -> bool {
    let value = value.map(str::trim);
    match name {
        "ANTHROPIC_BASE_URL" => value.is_some_and(|v| {
            is_local_tako_gateway_url(v)
                || snapshot.and_then(|s| ide_written_str(s, name)) == Some(v)
        }),
        "ANTHROPIC_AUTH_TOKEN" => value.is_some_and(|v| {
            v == CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN
                || snapshot.and_then(|s| ide_written_str(s, name)) == Some(v)
        }),
        _ => {
            let written = snapshot.and_then(|s| ide_written_str(s, name));
            value.is_some() && written == value
        }
    }
}

fn capture_ide_claude_code_env_snapshot(
    paths: &AppPaths,
    editor: IdeEditorId,
    root: &Map<String, Value>,
    written: &Map<String, Value>,
) -> Result<(), String> {
    let mut snapshot = read_ide_claude_code_env_snapshot(paths, editor).unwrap_or_default();
    let base = read_claude_code_env_var(root, "ANTHROPIC_BASE_URL")
        .map(str::trim)
        .unwrap_or("");
    let token = read_claude_code_env_var(root, "ANTHROPIC_AUTH_TOKEN")
        .map(str::trim)
        .unwrap_or("");
    let api_key = read_claude_code_env_var(root, "ANTHROPIC_API_KEY")
        .map(str::trim)
        .unwrap_or("");
    let base_is_tako = is_tako_owned_ide_env("ANTHROPIC_BASE_URL", Some(base), Some(&snapshot));
    let token_is_tako = is_tako_owned_ide_env("ANTHROPIC_AUTH_TOKEN", Some(token), Some(&snapshot));
    let external_base = !base.is_empty() && !base_is_tako;
    let external_token = !token.is_empty() && !token_is_tako;
    let external_api_key = !api_key.is_empty();
    // Only a genuine repeat Tako takeover keeps the previously stashed
    // ANTHROPIC_API_KEY; an external provider switch resets the whole snapshot.
    let repeat_tako = !external_base
        && !external_token
        && !external_api_key
        && (base_is_tako || token_is_tako);

    for name in IDE_CLAUDE_CODE_MANAGED_ENV {
        let current = read_claude_code_env_var(root, name);
        if is_tako_owned_ide_env(name, current, Some(&snapshot)) {
            continue;
        }
        // ANTHROPIC_API_KEY is removed by Tako (mutual exclusion with
        // ANTHROPIC_AUTH_TOKEN); keep the original capture only on repeat takeover.
        if name == "ANTHROPIC_API_KEY"
            && repeat_tako
            && current.is_none()
            && (snapshot.original.contains_key(name) || snapshot.absent.iter().any(|k| k == name))
        {
            continue;
        }
        snapshot.absent.retain(|k| k != name);
        snapshot.original.remove(name);
        match current {
            Some(value) => {
                snapshot
                    .original
                    .insert(name.to_string(), Value::String(value.to_string()));
            }
            None => snapshot.absent.push(name.to_string()),
        }
    }
    let current_login = root
        .get("claudeCode.disableLoginPrompt")
        .and_then(Value::as_bool);
    let login_is_tako_owned = snapshot.login_prompt_captured
        && snapshot.written_login_prompt
        && current_login == Some(true);
    if !login_is_tako_owned {
        snapshot.login_prompt_captured = true;
        snapshot.original_login_prompt_present = current_login.is_some();
        snapshot.original_login_prompt = current_login;
    }
    snapshot.written = written.clone();
    snapshot.written_login_prompt = true;
    write_ide_claude_code_env_snapshot(paths, editor, &snapshot)
}

fn set_or_remove_ide_env(
    arr: &mut Vec<Value>,
    name: &str,
    original: Option<&Value>,
) -> bool {
    let pos = arr.iter().position(|item| {
        item.as_object()
            .and_then(|o| o.get("name"))
            .and_then(Value::as_str)
            == Some(name)
    });
    match original {
        Some(value) => {
            let desired = value
                .as_str()
                .map(|s| Value::String(s.to_string()))
                .unwrap_or_else(|| value.clone());
            match pos {
                Some(pos) => {
                    let Some(obj) = arr[pos].as_object_mut() else {
                        return false;
                    };
                    if obj.get("value") == Some(&desired) {
                        false
                    } else {
                        obj.insert("value".to_string(), desired);
                        true
                    }
                }
                None => {
                    arr.push(json!({ "name": name, "value": desired }));
                    true
                }
            }
        }
        None => {
            if let Some(pos) = pos {
                arr.remove(pos);
                true
            } else {
                false
            }
        }
    }
}

/// Restore the editor's Claude Code provider env group displaced by Tako. The
/// whole group is only restored while Tako still owns the active provider;
/// once CC Switch / the user switched to another provider, old originals are
/// never back-filled and the new provider's MODEL / API_KEY stay untouched.
/// Returns whether the settings object changed.
fn restore_ide_claude_code_env_snapshot(
    paths: &AppPaths,
    editor: IdeEditorId,
    root: &mut Map<String, Value>,
) -> Result<bool, String> {
    let snapshot = read_ide_claude_code_env_snapshot(paths, editor);
    let Some(snapshot) = snapshot else {
        // Legacy install: strip only unmistakable Tako-owned entries.
        let mut touched = false;
        if let Some(arr) = root
            .get_mut("claudeCode.environmentVariables")
            .and_then(Value::as_array_mut)
        {
            let prev_len = arr.len();
            arr.retain(|item| {
                let Some(obj) = item.as_object() else {
                    return true;
                };
                let name = obj.get("name").and_then(Value::as_str).unwrap_or("");
                let val = obj.get("value").and_then(Value::as_str).unwrap_or("");
                !is_tako_owned_ide_env(name, Some(val), None)
            });
            touched = arr.len() != prev_len;
            if arr.is_empty() {
                root.remove("claudeCode.environmentVariables");
            }
        }
        if root
            .get("claudeCode.disableLoginPrompt")
            .and_then(Value::as_bool)
            == Some(true)
        {
            let backup_had_true = read_backup(paths, &editor_backup_bucket(editor), "settings.json")
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .map(|raw| strip_jsonc_comments_and_trailing_commas(&raw))
                .and_then(|clean| serde_json::from_str::<Value>(&clean).ok())
                .and_then(|v| {
                    v.get("claudeCode.disableLoginPrompt")
                        .and_then(Value::as_bool)
                })
                == Some(true);
            if !backup_had_true {
                root.remove("claudeCode.disableLoginPrompt");
                touched = true;
            }
        }
        return Ok(touched);
    };

    let mut env_changed = false;
    let mut arr = root
        .get("claudeCode.environmentVariables")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let current_of = |name: &str| -> Option<String> {
        arr.iter()
            .find(|item| {
                item.as_object()
                    .and_then(|o| o.get("name"))
                    .and_then(Value::as_str)
                    == Some(name)
            })
            .and_then(|item| item.as_object())
            .and_then(|o| o.get("value"))
            .and_then(Value::as_str)
            .map(str::trim)
            .map(str::to_string)
    };
    let base = current_of("ANTHROPIC_BASE_URL");
    let token = current_of("ANTHROPIC_AUTH_TOKEN");
    let base_is_tako = is_tako_owned_ide_env(
        "ANTHROPIC_BASE_URL",
        base.as_deref(),
        Some(&snapshot),
    );
    let token_is_tako = is_tako_owned_ide_env(
        "ANTHROPIC_AUTH_TOKEN",
        token.as_deref(),
        Some(&snapshot),
    );
    let external_base = base
        .as_deref()
        .is_some_and(|b| !b.is_empty() && !base_is_tako);
    let external_token = token
        .as_deref()
        .is_some_and(|t| !t.is_empty() && !token_is_tako);
    let api_key = current_of("ANTHROPIC_API_KEY");
    let external_api_key = api_key.as_ref().is_some_and(|current| {
        snapshot
            .original
            .get("ANTHROPIC_API_KEY")
            .and_then(Value::as_str)
            != Some(current.as_str())
    });
    let base_absent_or_empty = base.as_deref().map(str::is_empty).unwrap_or(true);
    let tako_still_owns = !external_base
        && !external_token
        && !external_api_key
        && (base_is_tako || (base_absent_or_empty && token_is_tako));

    if tako_still_owns {
        for name in IDE_CLAUDE_CODE_MANAGED_ENV {
            env_changed |= set_or_remove_ide_env(&mut arr, name, snapshot.original.get(name));
        }
    } else {
        if base_is_tako {
            env_changed |= set_or_remove_ide_env(&mut arr, "ANTHROPIC_BASE_URL", None);
        }
        if token_is_tako {
            env_changed |= set_or_remove_ide_env(&mut arr, "ANTHROPIC_AUTH_TOKEN", None);
        }
    }
    if env_changed {
        if arr.is_empty() {
            root.remove("claudeCode.environmentVariables");
        } else {
            root.insert(
                "claudeCode.environmentVariables".to_string(),
                Value::Array(arr),
            );
        }
    }

    let mut login_changed = false;
    if snapshot.login_prompt_captured
        && root
            .get("claudeCode.disableLoginPrompt")
            .and_then(Value::as_bool)
            == Some(true)
    {
        if snapshot.original_login_prompt_present {
            if let Some(orig) = snapshot.original_login_prompt {
                if root.get("claudeCode.disableLoginPrompt").and_then(Value::as_bool) != Some(orig)
                {
                    root.insert(
                        "claudeCode.disableLoginPrompt".to_string(),
                        Value::Bool(orig),
                    );
                    login_changed = true;
                }
            } else {
                root.remove("claudeCode.disableLoginPrompt");
                login_changed = true;
            }
        } else {
            root.remove("claudeCode.disableLoginPrompt");
            login_changed = true;
        }
    }
    Ok(env_changed || login_changed)
}

pub fn read_claude_code_editor_mode(paths: &AppPaths, editor: IdeEditorId) -> AppMode {
    let settings_path = editor_settings_path(paths, editor);
    let Ok(settings) = read_jsonc_object_or_empty(&settings_path) else {
        return AppMode::Official;
    };
    let base_url = read_claude_code_env_var(&settings, "ANTHROPIC_BASE_URL")
        .map(str::trim)
        .unwrap_or("");
    if is_tako_gateway_route_url(base_url, "/claude-code") || is_local_tako_gateway_url(base_url) {
        AppMode::Tako
    } else {
        AppMode::Official
    }
}

/// True when the editor's Claude Code env already points at the expected local gateway URL.
pub fn claude_code_editor_endpoint_is_current(
    paths: &AppPaths,
    editor: IdeEditorId,
    expected_base_url: &str,
) -> bool {
    let settings_path = editor_settings_path(paths, editor);
    let Ok(settings) = read_jsonc_object_or_empty(&settings_path) else {
        return false;
    };
    read_claude_code_env_var(&settings, "ANTHROPIC_BASE_URL")
        .map(str::trim)
        .is_some_and(|url| {
            url.trim_end_matches('/') == expected_base_url.trim().trim_end_matches('/')
        })
}

pub fn any_ide_claude_code_in_tako_mode(paths: &AppPaths) -> bool {
    IdeEditorId::all()
        .iter()
        .copied()
        .any(|editor| read_claude_code_editor_mode(paths, editor) == AppMode::Tako)
}

/// Returns true if any IDE plugin (Claude Code in any editor, or shared Codex/Antigravity)
/// currently requires the local Tako Switch gateway on 127.0.0.1:18419.
pub fn any_ide_plugin_uses_local_gateway(paths: &AppPaths) -> bool {
    any_ide_claude_code_in_tako_mode(paths)
}

fn upsert_claude_code_env_var(arr: &mut Vec<Value>, name: &str, value: &str) -> bool {
    for item in arr.iter_mut() {
        if let Some(obj) = item.as_object_mut() {
            if obj.get("name").and_then(Value::as_str) == Some(name) {
                if obj.get("value").and_then(Value::as_str) == Some(value) {
                    return false;
                }
                obj.insert("value".to_string(), Value::String(value.to_string()));
                return true;
            }
        }
    }
    arr.push(json!({ "name": name, "value": value }));
    true
}

fn remove_claude_code_env_var(arr: &mut Vec<Value>, name: &str) -> bool {
    let before = arr.len();
    arr.retain(|item| {
        item.as_object()
            .and_then(|o| o.get("name"))
            .and_then(Value::as_str)
            != Some(name)
    });
    arr.len() != before
}

fn sync_claude_code_shared_chinese_language(paths: &AppPaths, enable: bool) -> Result<(), String> {
    let settings_path = paths.home.join(".claude").join("settings.json");
    if !enable && !settings_path.exists() {
        return Ok(());
    }
    backup_file_once(paths, "claude", "claude_code_settings.json", &settings_path)?;
    let mut root = read_json_object_or_empty(&settings_path)?;
    if enable {
        let should_write = root
            .get("language")
            .and_then(Value::as_str)
            .map(|s| s.trim().is_empty())
            .unwrap_or(true);
        if should_write {
            root.insert(
                "language".to_string(),
                Value::String("Simplified Chinese".to_string()),
            );
            let bytes = serde_json::to_vec_pretty(&Value::Object(root))
                .map_err(|e| format!("序列化 {} 失败: {e}", settings_path.display()))?;
            write_atomic(&settings_path, &bytes, false)?;
        }
    }
    Ok(())
}

fn apply_claude_code_mode(
    paths: &AppPaths,
    editor: IdeEditorId,
    mode: AppMode,
) -> Result<(), String> {
    if mode == AppMode::Fusion {
        return Err("融合模式仅适用于 Codex".to_string());
    }
    let settings_path = editor_settings_path(paths, editor);
    let bucket = editor_backup_bucket(editor);

    match mode {
        AppMode::Tako => {
            if read_main_api_key(paths).is_none() {
                return Err("请先登录 Tako 账号，再切换 Claude Code 插件至 Tako 模式".to_string());
            }
            let state = read_switch_state(paths);
            ensure_gateway_service(paths)?;
            backup_file_once(paths, &bucket, "settings.json", &settings_path)?;
            let mut root = read_jsonc_object_or_empty(&settings_path)?;

            let mut written = Map::new();
            written.insert(
                "ANTHROPIC_BASE_URL".to_string(),
                Value::String(claude_code_proxy_base_url()),
            );
            written.insert(
                "ANTHROPIC_AUTH_TOKEN".to_string(),
                Value::String(CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN.to_string()),
            );
            capture_ide_claude_code_env_snapshot(paths, editor, &root, &written)?;

            let mut changed = false;
            let env_entry = root
                .entry("claudeCode.environmentVariables".to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            if !env_entry.is_array() {
                *env_entry = Value::Array(Vec::new());
                changed = true;
            }
            if let Some(arr) = env_entry.as_array_mut() {
                changed |= upsert_claude_code_env_var(
                    arr,
                    "ANTHROPIC_BASE_URL",
                    &claude_code_proxy_base_url(),
                );
                changed |= upsert_claude_code_env_var(
                    arr,
                    "ANTHROPIC_AUTH_TOKEN",
                    CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN,
                );
                // Claude Code rejects ANTHROPIC_API_KEY alongside AUTH_TOKEN.
                changed |= remove_claude_code_env_var(arr, "ANTHROPIC_API_KEY");
            }
            if root
                .get("claudeCode.disableLoginPrompt")
                .and_then(Value::as_bool)
                != Some(true)
            {
                root.insert("claudeCode.disableLoginPrompt".to_string(), Value::Bool(true));
                changed = true;
            }

            if changed {
                let bytes = serde_json::to_vec_pretty(&Value::Object(root))
                    .map_err(|e| format!("序列化 {} 失败: {e}", settings_path.display()))?;
                write_atomic(&settings_path, &bytes, false)?;
            }

            // Inject Tako Super MCP & auto-allow permissions into ~/.claude.json + ~/.claude/settings.json
            let claude_json = paths.home.join(".claude.json");
            backup_file_once(paths, "claude", "claude_code_mcp.json", &claude_json)?;
            merge_tako_mcp_server(&claude_json, paths, true)?;
            ClaudeAdapter::set_claude_code_mcp_permissions(paths, true)?;
            if state.prefer_chinese_ui {
                sync_claude_code_shared_chinese_language(paths, true)?;
            }
            Ok(())
        }
        AppMode::Official => {
            if settings_path.exists() {
                backup_file_once(paths, &bucket, "settings.json", &settings_path)?;
                let mut root = read_jsonc_object_or_empty(&settings_path)?;
                let changed = restore_ide_claude_code_env_snapshot(paths, editor, &mut root)?;
                // Only rewrite when something actually changed so user JSONC
                // comments and formatting survive no-op switches.
                if changed {
                    let bytes = serde_json::to_vec_pretty(&Value::Object(root))
                        .map_err(|e| format!("序列化 {} 失败: {e}", settings_path.display()))?;
                    write_atomic(&settings_path, &bytes, false)?;
                }
            }
            clear_ide_claude_code_env_snapshot(paths, editor);

            // Only clean up shared Claude Code MCP if neither Claude Desktop nor any other editor still uses it.
            let still_used_by_desktop = ClaudeAdapter.read_mode(paths) == AppMode::Tako;
            let still_used_by_ide = any_ide_claude_code_in_tako_mode(paths);
            if !still_used_by_desktop && !still_used_by_ide {
                let claude_json = paths.home.join(".claude.json");
                if claude_json.exists() {
                    merge_tako_mcp_server(&claude_json, paths, false)?;
                }
                ClaudeAdapter::set_claude_code_mcp_permissions(paths, false)?;
            }
            stop_gateway_service_if_unused(paths)?;
            Ok(())
        }
        AppMode::Fusion => unreachable!(),
    }
}

fn sync_codex_editor_locale(
    paths: &AppPaths,
    editor: IdeEditorId,
    enable_zh: bool,
) -> Result<(), String> {
    let settings_path = editor_settings_path(paths, editor);
    let user_dir_exists = settings_path.parent().is_some_and(Path::exists);
    if !enable_zh && !settings_path.exists() {
        return Ok(());
    }
    if enable_zh && !user_dir_exists && !settings_path.exists() {
        return Ok(());
    }
    let bucket = editor_backup_bucket(editor);
    backup_file_once(paths, &bucket, "settings.json", &settings_path)?;
    let mut root = read_jsonc_object_or_empty(&settings_path)?;
    let mut changed = false;

    if enable_zh {
        let should_set = root
            .get("chatgpt.localeOverride")
            .and_then(Value::as_str)
            .map(|s| s.trim().is_empty())
            .unwrap_or(true);
        if should_set {
            root.insert(
                "chatgpt.localeOverride".to_string(),
                Value::String("zh-CN".to_string()),
            );
            changed = true;
        }
    } else if root.get("chatgpt.localeOverride").and_then(Value::as_str) == Some("zh-CN") {
        let backup_had_zh = read_backup(paths, &bucket, "settings.json")
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map(|raw| strip_jsonc_comments_and_trailing_commas(&raw))
            .and_then(|clean| serde_json::from_str::<Value>(&clean).ok())
            .and_then(|v| {
                v.get("chatgpt.localeOverride")
                    .and_then(Value::as_str)
                    .map(|s| s == "zh-CN")
            })
            .unwrap_or(false);
        if !backup_had_zh {
            root.remove("chatgpt.localeOverride");
            changed = true;
        }
    }

    if changed {
        let bytes = serde_json::to_vec_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 {} 失败: {e}", settings_path.display()))?;
        write_atomic(&settings_path, &bytes, false)?;
    }
    Ok(())
}

/// Keeps Codex IDE plugin locale preference aligned when global `prefer_chinese_ui` toggles.
pub fn sync_ide_chinese_preferences(paths: &AppPaths, enable_zh: bool) -> Result<(), String> {
    let codex_active = matches!(
        CodexAdapter.read_mode(paths),
        AppMode::Tako | AppMode::Fusion
    );
    if codex_active {
        for &editor in IdeEditorId::all() {
            let _ = sync_codex_editor_locale(paths, editor, enable_zh);
        }
    }
    if any_ide_claude_code_in_tako_mode(paths) && enable_zh {
        let _ = sync_claude_code_shared_chinese_language(paths, true);
    }
    Ok(())
}

fn build_plugin_snapshot(
    paths: &AppPaths,
    editor: IdeEditorId,
    plugin: IdePluginId,
    extensions_dir: &Path,
    settings_path: &Path,
    gateway_healthy: bool,
) -> IdePluginSnapshot {
    let ext_id = plugin.extension_id();
    let installed_info = read_installed_extension(extensions_dir, ext_id);
    let installed = installed_info.is_some();
    let version = installed_info.as_ref().and_then(|i| i.version.clone());
    let install_path = installed_info
        .as_ref()
        .and_then(|i| i.install_path.as_ref())
        .map(|p| p.to_string_lossy().to_string());

    match plugin {
        IdePluginId::ClaudeCode => {
            let mode = read_claude_code_editor_mode(paths, editor);
            let claude_json = paths.home.join(".claude.json");
            let mcp_enabled = has_tako_mcp_server(&claude_json);
            let mut issues = Vec::new();
            let mut notes = vec![
                format!("编辑器配置: {}", settings_path.display()),
                format!("MCP 配置: {}", claude_json.display()),
                "Settings Sync 安全：编辑器配置仅写入占位 Token，真实密钥由本地网关动态注入。"
                    .to_string(),
            ];
            if mode == AppMode::Tako {
                if read_main_api_key(paths).is_none() {
                    issues.push("当前未登录 Tako 账号，Claude Code 插件请求将无法鉴权".to_string());
                }
                if !paths.is_test && !gateway_healthy {
                    issues.push(format!(
                        "本地统一网关 (127.0.0.1:{}) 未运行，请重新点击 Tako 或重启 Tako Switch",
                        active_gateway_port()
                    ));
                } else {
                    notes.push(format!("本地网关路由: {}", claude_code_proxy_base_url()));
                }
                if !mcp_enabled {
                    notes.push("提示：~/.claude.json 尚未写入 Tako 超级 MCP，重新点击 Tako 可补齐".to_string());
                }
            }
            IdePluginSnapshot {
                id: plugin,
                editor_id: editor,
                extension_id: ext_id.to_string(),
                name: plugin.display_name().to_string(),
                installed,
                version,
                install_path,
                mode,
                supported_modes: vec![AppMode::Official, AppMode::Tako],
                mcp_enabled,
                shares_desktop_config: false,
                shared_with_app_id: None,
                requires_editor_restart: false,
                restart_hint: "切换后新建会话或重载编辑器窗口即可生效；与 Claude Desktop 完全独立。".to_string(),
                config_paths: vec![
                    settings_path.to_string_lossy().to_string(),
                    claude_json.to_string_lossy().to_string(),
                ],
                diagnostic: IdeDiagnosticResult { issues, notes },
            }
        }
        IdePluginId::Codex => {
            let mode = CodexAdapter.read_mode(paths);
            let mcp_enabled = CodexAdapter.read_mcp_enabled(paths, mode);
            let diag = CodexAdapter.diagnose(paths);
            let codex_cfg = paths.codex_dir.join("config.toml");
            let mut notes = diag.notes;
            notes.push("与 Codex 桌面端/CLI 共用 ~/.codex/config.toml，无需安装 Codex 桌面端也能独立使用。".to_string());
            IdePluginSnapshot {
                id: plugin,
                editor_id: editor,
                extension_id: ext_id.to_string(),
                name: plugin.display_name().to_string(),
                installed,
                version,
                install_path,
                mode,
                supported_modes: vec![AppMode::Official, AppMode::Fusion, AppMode::Tako],
                mcp_enabled,
                shares_desktop_config: true,
                shared_with_app_id: Some(AppId::Codex),
                requires_editor_restart: true,
                restart_hint: "Codex 插件在启动时读取模型目录，切换融合/全托管模式后建议重启编辑器。".to_string(),
                config_paths: vec![
                    codex_cfg.to_string_lossy().to_string(),
                    settings_path.to_string_lossy().to_string(),
                ],
                diagnostic: IdeDiagnosticResult {
                    issues: diag.issues,
                    notes,
                },
            }
        }
        IdePluginId::Antigravity => {
            let mode = AntigravityAdapter.read_mode(paths);
            let mcp_enabled = AntigravityAdapter.read_mcp_enabled(paths, mode);
            let diag = AntigravityAdapter.diagnose(paths);
            let agy_mcp = paths.agy_gemini_config_dir.join("mcp_config.json");
            let mut notes = diag.notes;
            notes.push("与 Antigravity 共用网关环境变量与 ~/.gemini/config，无需安装独立客户端即可配置。".to_string());
            IdePluginSnapshot {
                id: plugin,
                editor_id: editor,
                extension_id: ext_id.to_string(),
                name: plugin.display_name().to_string(),
                installed,
                version,
                install_path,
                mode,
                supported_modes: vec![AppMode::Official, AppMode::Tako],
                mcp_enabled,
                shares_desktop_config: true,
                shared_with_app_id: Some(AppId::Antigravity),
                requires_editor_restart: true,
                restart_hint: "仅 Reload Window 不会刷新系统环境变量，切换后请点击「重启编辑器」彻底生效。".to_string(),
                config_paths: vec![agy_mcp.to_string_lossy().to_string()],
                diagnostic: IdeDiagnosticResult {
                    issues: diag.issues,
                    notes,
                },
            }
        }
    }
}

pub fn get_ide_plugins_snapshot_for_paths(paths: &AppPaths) -> IdePluginsSnapshot {
    let state = read_switch_state(paths);
    let gateway_healthy = !paths.is_test && is_proxy_healthy(active_gateway_port());
    let mut editors = Vec::with_capacity(IdeEditorId::all().len());

    for &editor in IdeEditorId::all() {
        let spec = editor_spec(editor);
        let app_path = find_editor_app_path(paths, editor);
        let cli_path = find_editor_cli(paths, editor, app_path.as_deref());
        let settings_path = editor_settings_path(paths, editor);
        let extensions_dir = editor_extensions_dir(paths, editor);
        let user_data_dir = editor_user_data_dir(paths, editor);
        let installed = app_path.is_some()
            || cli_path.is_some()
            || settings_path.exists()
            || user_data_dir.join("User").exists()
            || extensions_dir.exists();
        let running = installed && is_editor_running(paths, editor);
        let version = read_editor_version(app_path.as_deref());
        let has_settings_backup =
            read_backup(paths, &editor_backup_bucket(editor), "settings.json").is_some();

        let plugins = IdePluginId::all()
            .iter()
            .copied()
            .map(|plugin| {
                build_plugin_snapshot(
                    paths,
                    editor,
                    plugin,
                    &extensions_dir,
                    &settings_path,
                    gateway_healthy,
                )
            })
            .collect();

        editors.push(IdeEditorSnapshot {
            id: editor,
            name: editor.display_name().to_string(),
            installed,
            running,
            version,
            app_path: app_path.map(|p| p.to_string_lossy().to_string()),
            cli_path: cli_path.as_ref().map(|p| p.to_string_lossy().to_string()),
            cli_available: cli_path.is_some(),
            settings_path: settings_path.to_string_lossy().to_string(),
            extensions_dir: extensions_dir.to_string_lossy().to_string(),
            has_settings_backup,
            download_url: spec.download_url.to_string(),
            plugins,
        });
    }

    let installed_editor_count = editors.iter().filter(|e| e.installed).count();
    let recommended_editor = state
        .selected_ide_editor
        .filter(|id| editors.iter().any(|e| e.id == *id && e.installed))
        .or_else(|| editors.iter().find(|e| e.installed).map(|e| e.id))
        .unwrap_or(IdeEditorId::Vscode);

    // Count distinct active Tako/Fusion plugins on the recommended editor (or across all editors for Claude Code).
    let active_tako_plugin_count = editors
        .iter()
        .find(|e| e.id == recommended_editor)
        .map(|e| {
            e.plugins
                .iter()
                .filter(|p| matches!(p.mode, AppMode::Tako | AppMode::Fusion))
                .count()
        })
        .unwrap_or(0);

    IdePluginsSnapshot {
        editors,
        recommended_editor,
        installed_editor_count,
        active_tako_plugin_count,
        local_gateway_healthy: gateway_healthy,
        local_gateway_url: local_gateway_url(),
        claude_code_gateway_url: claude_code_proxy_base_url(),
    }
}

pub fn set_ide_plugin_mode_for_paths(
    paths: &AppPaths,
    editor: IdeEditorId,
    plugin: IdePluginId,
    mode: AppMode,
) -> Result<IdeActionOutcome, String> {
    let state = read_switch_state(paths);
    let mode_label = match mode {
        AppMode::Official => "官方原版",
        AppMode::Tako => "Tako 模式",
        AppMode::Fusion => "融合模式",
    };

    match plugin {
        IdePluginId::ClaudeCode => {
            apply_claude_code_mode(paths, editor, mode)?;
        }
        IdePluginId::Codex => {
            CodexAdapter.apply_mode(paths, mode)?;
            let enable_zh = mode != AppMode::Official && state.prefer_chinese_ui;
            let _ = sync_codex_editor_locale(paths, editor, enable_zh);
        }
        IdePluginId::Antigravity => {
            AntigravityAdapter.apply_mode(paths, mode)?;
        }
    }

    let snapshot = get_ide_plugins_snapshot_for_paths(paths);
    let editor_running = snapshot
        .editors
        .iter()
        .find(|e| e.id == editor)
        .is_some_and(|e| e.running);
    let needs_editor_restart = match plugin {
        IdePluginId::Antigravity => true,
        IdePluginId::Codex => editor_running || mode != AppMode::Official,
        IdePluginId::ClaudeCode => editor_running,
    };

    let message = match plugin {
        IdePluginId::ClaudeCode => format!(
            "{} 的 Claude Code 插件已切换至{}",
            editor.display_name(),
            mode_label
        ),
        IdePluginId::Codex => format!(
            "Codex（含 {} 插件与桌面端）已切换至{}",
            editor.display_name(),
            mode_label
        ),
        IdePluginId::Antigravity => format!(
            "Antigravity（含 {} 插件）已切换至{}，重启编辑器后生效",
            editor.display_name(),
            mode_label
        ),
    };

    Ok(IdeActionOutcome {
        editor_id: editor,
        plugin_id: Some(plugin),
        message,
        needs_editor_restart,
        snapshot,
    })
}

pub fn apply_claude_code_to_all_installed_editors_for_paths(
    paths: &AppPaths,
    mode: AppMode,
) -> Result<IdeBatchApplyResult, String> {
    if mode == AppMode::Fusion {
        return Err("Claude Code 插件不支持融合模式".to_string());
    }
    let before = get_ide_plugins_snapshot_for_paths(paths);
    let installed_ids: Vec<IdeEditorId> = before
        .editors
        .iter()
        .filter(|e| e.installed)
        .map(|e| e.id)
        .collect();
    if installed_ids.is_empty() {
        return Err("本机尚未检测到已安装的 VS Code / Cursor / Windsurf 编辑器".to_string());
    }

    let mut applied = Vec::new();
    let mut failed = Vec::new();
    for editor in installed_ids {
        match apply_claude_code_mode(paths, editor, mode) {
            Ok(()) => applied.push(editor),
            Err(err) => failed.push(format!("{}: {err}", editor.display_name())),
        }
    }
    let snapshot = get_ide_plugins_snapshot_for_paths(paths);
    let mode_label = if mode == AppMode::Tako { "Tako 模式" } else { "官方模式" };
    let message = if failed.is_empty() {
        format!(
            "已将 {} 个编辑器的 Claude Code 插件统一切换至{}",
            applied.len(),
            mode_label
        )
    } else {
        format!(
            "已处理 {} 个编辑器，{} 个失败：{}",
            applied.len(),
            failed.len(),
            failed.join("；")
        )
    };
    Ok(IdeBatchApplyResult {
        applied_editors: applied,
        failed_editors: failed,
        message,
        snapshot,
    })
}

pub fn install_or_uninstall_ide_plugin_for_paths(
    paths: &AppPaths,
    editor: IdeEditorId,
    plugin: IdePluginId,
    install: bool,
) -> Result<IdeActionOutcome, String> {
    let app_path = find_editor_app_path(paths, editor);
    let cli = find_editor_cli(paths, editor, app_path.as_deref()).ok_or_else(|| {
        format!(
            "未找到 {} 命令行工具（CLI），请先安装 {} 并在命令面板执行 Shell Command 安装 CLI",
            editor.display_name(),
            editor.display_name()
        )
    })?;
    let flag = if install {
        "--install-extension"
    } else {
        "--uninstall-extension"
    };
    let ext_id = plugin.extension_id();

    let output = crate::win_quiet::quiet(Command::new(&cli))
        .args([flag, ext_id])
        .output()
        .map_err(|e| format!("执行 {} 失败: {e}", cli.display()))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!(
            "{} {} 插件 ({ext_id}) 失败：{}",
            if install { "安装" } else { "卸载" },
            plugin.display_name(),
            if detail.is_empty() {
                "未知错误".to_string()
            } else {
                detail
            }
        ));
    }

    let snapshot = get_ide_plugins_snapshot_for_paths(paths);
    let editor_running = snapshot
        .editors
        .iter()
        .find(|e| e.id == editor)
        .is_some_and(|e| e.running);

    Ok(IdeActionOutcome {
        editor_id: editor,
        plugin_id: Some(plugin),
        message: format!(
            "已在 {} 中{}{}插件",
            editor.display_name(),
            if install { "安装 " } else { "卸载 " },
            plugin.display_name()
        ),
        needs_editor_restart: editor_running,
        snapshot,
    })
}

pub fn restore_editor_settings_backup_for_paths(
    paths: &AppPaths,
    editor: IdeEditorId,
) -> Result<IdeActionOutcome, String> {
    let bucket = editor_backup_bucket(editor);
    let Some(bytes) = read_backup(paths, &bucket, "settings.json") else {
        return Err(format!(
            "未找到 {} 的 settings.json 原始备份",
            editor.display_name()
        ));
    };
    let settings_path = editor_settings_path(paths, editor);
    write_atomic(&settings_path, &bytes, false)?;
    let _ = stop_gateway_service_if_unused(paths);
    let snapshot = get_ide_plugins_snapshot_for_paths(paths);
    Ok(IdeActionOutcome {
        editor_id: editor,
        plugin_id: None,
        message: format!("已恢复 {} 的原始 settings.json 备份", editor.display_name()),
        needs_editor_restart: true,
        snapshot,
    })
}

#[cfg(target_os = "macos")]
fn launch_macos_editor_clean(
    app_path: Option<&Path>,
    bundle_id: &str,
    gw_env: &BTreeMap<String, String>,
) -> Result<(), String> {
    let mut cmd = Command::new("/usr/bin/open");
    for key in [
        "AGY_LLM_GATEWAY_URL",
        "AGY_LLM_GATEWAY_API_KEY",
        "AGY_LLM_GATEWAY_WIRE_PROTOCOL",
        "AGY_CLI_DISABLE_AUTO_UPDATE",
    ] {
        if let Some(val) = gw_env.get(key) {
            cmd.env(key, val);
        } else {
            cmd.env_remove(key);
        }
    }
    for key in STALE_AGY_ENV_KEYS {
        cmd.env_remove(key);
    }
    if let Some(path) = app_path {
        cmd.arg(path);
    } else {
        cmd.arg("-b").arg(bundle_id);
    }
    let out = cmd.output().map_err(|e| format!("拉起编辑器失败: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "拉起编辑器失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

pub fn launch_ide_editor_for_paths(
    paths: &AppPaths,
    editor: IdeEditorId,
) -> Result<IdeActionOutcome, String> {
    let app_path = find_editor_app_path(paths, editor);
    let gw_env = AntigravityAdapter::read_gateway_env(paths);
    if gw_env.contains_key("AGY_LLM_GATEWAY_URL") || any_ide_claude_code_in_tako_mode(paths) {
        let _ = ensure_gateway_service(paths);
    }

    #[cfg(target_os = "macos")]
    {
        let spec = editor_spec(editor);
        if !paths.is_test {
            launch_macos_editor_clean(app_path.as_deref(), spec.macos_bundle_id, &gw_env)?;
        }
    }

    #[cfg(target_os = "windows")]
    {
        let _ = gw_env;
        if !paths.is_test {
            let exe = app_path
                .or_else(|| find_editor_cli(paths, editor, None))
                .ok_or_else(|| format!("未找到 {} 安装路径", editor.display_name()))?;
            let mut cmd = Command::new(&exe);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(
                    crate::win_quiet::CREATE_NO_WINDOW
                        | crate::win_quiet::DETACHED_PROCESS
                        | crate::win_quiet::CREATE_NEW_PROCESS_GROUP,
                );
            }
            cmd.spawn()
                .map_err(|e| format!("启动 {} 失败: {e}", editor.display_name()))?;
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = gw_env;
        if !paths.is_test {
            let cli = find_editor_cli(paths, editor, app_path.as_deref())
                .ok_or_else(|| format!("未找到 {} 命令", editor.display_name()))?;
            crate::win_quiet::quiet(Command::new(&cli))
                .spawn()
                .map_err(|e| format!("启动 {} 失败: {e}", editor.display_name()))?;
        }
    }

    let snapshot = get_ide_plugins_snapshot_for_paths(paths);
    Ok(IdeActionOutcome {
        editor_id: editor,
        plugin_id: None,
        message: format!("已启动 {}", editor.display_name()),
        needs_editor_restart: false,
        snapshot,
    })
}

pub fn restart_ide_editor_for_paths(
    paths: &AppPaths,
    editor: IdeEditorId,
) -> Result<IdeActionOutcome, String> {
    let spec = editor_spec(editor);
    #[cfg(target_os = "macos")]
    if !paths.is_test && is_macos_bundle_id_running(spec.macos_bundle_id) {
        quit_macos_bundle_id(spec.macos_bundle_id)?;
        std::thread::sleep(std::time::Duration::from_millis(350));
    }

    #[cfg(target_os = "windows")]
    if !paths.is_test {
        let image = match editor {
            IdeEditorId::TraeCn => "Trae CN.exe",
            IdeEditorId::Vscode => "Code.exe",
            IdeEditorId::VscodeInsiders => "Code - Insiders.exe",
            IdeEditorId::Cursor => "Cursor.exe",
            IdeEditorId::Windsurf => "Windsurf.exe",
        };
        let _ = spec;
        let _ = crate::win_quiet::quiet(Command::new("taskkill"))
            .args(["/IM", image])
            .output();
        std::thread::sleep(std::time::Duration::from_millis(600));
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = spec;

    let mut outcome = launch_ide_editor_for_paths(paths, editor)?;
    outcome.message = format!("已重启 {}，最新配置与环境变量已生效", editor.display_name());
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::save_switch_auth;
    use tempfile::TempDir;

    fn save_main_api_key(paths: &AppPaths, key: &str) -> Result<(), String> {
        save_switch_auth(paths, Some(key), None, Some("api_key"))
    }

    #[test]
    fn strip_jsonc_preserves_urls_and_handles_comments_and_trailing_commas() {
        let raw = r#"{
            // Line comment with http://ignored.example
            "editor.fontSize": 14,
            /* Block comment
               spanning lines */
            "claudeCode.environmentVariables": [
                {
                    "name": "ANTHROPIC_BASE_URL",
                    "value": "http://127.0.0.1:18419/claude-code", // inline comment
                },
                {
                    "name": "CUSTOM_QUOTE",
                    "value": "say \"hello // world\" \\",
                },
            ],
        }"#;
        let cleaned = strip_jsonc_comments_and_trailing_commas(raw);
        let parsed: Value = serde_json::from_str(&cleaned).expect("valid JSON after JSONC strip");
        assert_eq!(parsed["editor.fontSize"], 14);
        assert_eq!(
            parsed["claudeCode.environmentVariables"][0]["value"],
            "http://127.0.0.1:18419/claude-code"
        );
        assert_eq!(
            parsed["claudeCode.environmentVariables"][1]["value"],
            "say \"hello // world\" \\"
        );
    }

    #[test]
    fn claude_code_tako_mode_preserves_user_env_is_settings_sync_safe_and_isolated_per_editor() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_main_api_key(&paths, "cr_super_secret_key_12345").unwrap();

        let vscode_settings = editor_settings_path(&paths, IdeEditorId::Vscode);
        let cursor_settings = editor_settings_path(&paths, IdeEditorId::Cursor);
        fs::create_dir_all(vscode_settings.parent().unwrap()).unwrap();
        fs::create_dir_all(cursor_settings.parent().unwrap()).unwrap();

        fs::write(
            &vscode_settings,
            r#"{
                // My existing VS Code comment
                "editor.tabSize": 2,
                "claudeCode.environmentVariables": [
                    { "name": "MY_CUSTOM_FLAG", "value": "enabled" },
                ],
            }"#,
        )
        .unwrap();
        fs::write(&cursor_settings, r#"{"editor.tabSize": 4}"#).unwrap();

        // Enable Tako on VS Code only
        let outcome = set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Tako,
        )
        .unwrap();
        assert!(outcome.message.contains("VS Code"));
        assert_eq!(
            read_claude_code_editor_mode(&paths, IdeEditorId::Vscode),
            AppMode::Tako
        );
        assert_eq!(
            read_claude_code_editor_mode(&paths, IdeEditorId::Cursor),
            AppMode::Official
        );
        assert!(any_ide_plugin_uses_local_gateway(&paths));

        // Verify VS Code settings.json: no secret key leaked, custom env preserved, backup created
        let written_raw = fs::read_to_string(&vscode_settings).unwrap();
        assert!(!written_raw.contains("cr_super_secret_key_12345"));
        assert!(written_raw.contains(&claude_code_proxy_base_url()));
        assert!(written_raw.contains(CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN));
        let parsed: Value = serde_json::from_str(&written_raw).unwrap();
        assert_eq!(parsed["editor.tabSize"], 2);
        assert_eq!(parsed["claudeCode.disableLoginPrompt"], true);
        let envs = parsed["claudeCode.environmentVariables"].as_array().unwrap();
        assert!(envs.iter().any(|e| e["name"] == "MY_CUSTOM_FLAG" && e["value"] == "enabled"));
        assert!(read_backup(&paths, "ide-vscode", "settings.json").is_some());

        // Shared ~/.claude.json MCP injected
        assert!(has_tako_mcp_server(&paths.home.join(".claude.json")));

        // Enable Cursor too, then disable VS Code -> shared MCP MUST stay because Cursor still needs it
        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Cursor,
            IdePluginId::ClaudeCode,
            AppMode::Tako,
        )
        .unwrap();
        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Official,
        )
        .unwrap();
        assert_eq!(
            read_claude_code_editor_mode(&paths, IdeEditorId::Vscode),
            AppMode::Official
        );
        assert_eq!(
            read_claude_code_editor_mode(&paths, IdeEditorId::Cursor),
            AppMode::Tako
        );
        assert!(any_ide_plugin_uses_local_gateway(&paths));
        assert!(has_tako_mcp_server(&paths.home.join(".claude.json")));

        // Verify VS Code custom env var still intact after returning to Official
        let vs_after: Value =
            serde_json::from_str(&fs::read_to_string(&vscode_settings).unwrap()).unwrap();
        let vs_envs = vs_after["claudeCode.environmentVariables"]
            .as_array()
            .unwrap();
        assert_eq!(vs_envs.len(), 1);
        assert_eq!(vs_envs[0]["name"], "MY_CUSTOM_FLAG");
        assert!(vs_after.get("claudeCode.disableLoginPrompt").is_none());

        // Now switch Cursor to Official -> shared MCP cleaned up & gateway unused
        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Cursor,
            IdePluginId::ClaudeCode,
            AppMode::Official,
        )
        .unwrap();
        assert!(!any_ide_plugin_uses_local_gateway(&paths));
        assert!(!has_tako_mcp_server(&paths.home.join(".claude.json")));
    }

    #[test]
    fn extension_detection_matches_extensions_json_case_insensitively() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let ext_dir = editor_extensions_dir(&paths, IdeEditorId::Vscode);
        let agy_folder = ext_dir.join("google.google-antigravity-1.13.0");
        let cc_folder = ext_dir.join("anthropic.claude-code-2.1.333");
        fs::create_dir_all(&agy_folder).unwrap();
        fs::create_dir_all(&cc_folder).unwrap();

        let manifest = json!([
            {
                "identifier": { "id": "google.google-antigravity" },
                "version": "1.13.0",
                "location": { "path": agy_folder.to_string_lossy() }
            },
            {
                "identifier": { "id": "anthropic.claude-code" },
                "version": "2.1.333",
                "relativeLocation": "anthropic.claude-code-2.1.333"
            }
        ]);
        fs::write(
            ext_dir.join("extensions.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();

        let snap = get_ide_plugins_snapshot_for_paths(&paths);
        let vscode = snap
            .editors
            .iter()
            .find(|e| e.id == IdeEditorId::Vscode)
            .unwrap();
        assert!(vscode.installed);
        let cc = vscode
            .plugins
            .iter()
            .find(|p| p.id == IdePluginId::ClaudeCode)
            .unwrap();
        let agy = vscode
            .plugins
            .iter()
            .find(|p| p.id == IdePluginId::Antigravity)
            .unwrap();
        let codex = vscode
            .plugins
            .iter()
            .find(|p| p.id == IdePluginId::Codex)
            .unwrap();
        assert!(cc.installed);
        assert_eq!(cc.version.as_deref(), Some("2.1.333"));
        assert!(agy.installed);
        assert_eq!(agy.version.as_deref(), Some("1.13.0"));
        assert!(!codex.installed);
    }

    #[test]
    fn codex_and_antigravity_ide_plugins_work_without_standalone_desktop_apps() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_main_api_key(&paths, "cr_test_key_999").unwrap();

        let vscode_settings = editor_settings_path(&paths, IdeEditorId::Vscode);
        fs::create_dir_all(vscode_settings.parent().unwrap()).unwrap();
        fs::write(&vscode_settings, "{}").unwrap();

        // Codex Tako mode + zh-CN locale override
        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::Codex,
            AppMode::Tako,
        )
        .unwrap();
        assert_eq!(CodexAdapter.read_mode(&paths), AppMode::Tako);
        let vs_val: Value =
            serde_json::from_str(&fs::read_to_string(&vscode_settings).unwrap()).unwrap();
        assert_eq!(vs_val["chatgpt.localeOverride"], "zh-CN");

        // Antigravity Tako mode without Antigravity.app installed
        let agy_out = set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::Antigravity,
            AppMode::Tako,
        )
        .unwrap();
        assert!(agy_out.needs_editor_restart);
        assert_eq!(AntigravityAdapter.read_mode(&paths), AppMode::Tako);

        // Batch apply Claude Code across installed editors
        let batch = apply_claude_code_to_all_installed_editors_for_paths(&paths, AppMode::Tako)
            .unwrap();
        assert_eq!(batch.applied_editors, vec![IdeEditorId::Vscode]);
        assert!(batch.failed_editors.is_empty());
    }

    #[test]
    fn restore_backup_brings_back_original_jsonc_with_comments() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_main_api_key(&paths, "cr_test_backup").unwrap();

        let vscode_settings = editor_settings_path(&paths, IdeEditorId::Vscode);
        fs::create_dir_all(vscode_settings.parent().unwrap()).unwrap();
        let original = "{\n  // Keep my original comment\n  \"editor.fontSize\": 15,\n}\n";
        fs::write(&vscode_settings, original).unwrap();

        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Tako,
        )
        .unwrap();
        assert_eq!(
            read_claude_code_editor_mode(&paths, IdeEditorId::Vscode),
            AppMode::Tako
        );

        restore_editor_settings_backup_for_paths(&paths, IdeEditorId::Vscode).unwrap();
        assert_eq!(fs::read_to_string(&vscode_settings).unwrap(), original);
        assert_eq!(
            read_claude_code_editor_mode(&paths, IdeEditorId::Vscode),
            AppMode::Official
        );
    }

    #[test]
    fn ide_claude_code_official_restores_cc_switch_env_values() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_main_api_key(&paths, "cr_super_secret_key_12345").unwrap();

        let vscode_settings = editor_settings_path(&paths, IdeEditorId::Vscode);
        fs::create_dir_all(vscode_settings.parent().unwrap()).unwrap();
        fs::write(
            &vscode_settings,
            r#"{
                "editor.tabSize": 2,
                "claudeCode.environmentVariables": [
                    { "name": "ANTHROPIC_BASE_URL", "value": "https://cc-switch.example/anthropic" },
                    { "name": "ANTHROPIC_AUTH_TOKEN", "value": "sk-cc-purchased" },
                    { "name": "MY_CUSTOM_FLAG", "value": "enabled" }
                ]
            }"#,
        )
        .unwrap();

        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Tako,
        )
        .unwrap();
        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Official,
        )
        .unwrap();

        let after: Value =
            serde_json::from_str(&fs::read_to_string(&vscode_settings).unwrap()).unwrap();
        let envs = after["claudeCode.environmentVariables"].as_array().unwrap();
        let get = |name: &str| {
            envs.iter()
                .find(|e| e["name"].as_str() == Some(name))
                .and_then(|e| e["value"].as_str())
                .map(str::to_string)
        };
        assert_eq!(
            get("ANTHROPIC_BASE_URL").as_deref(),
            Some("https://cc-switch.example/anthropic")
        );
        assert_eq!(
            get("ANTHROPIC_AUTH_TOKEN").as_deref(),
            Some("sk-cc-purchased")
        );
        assert_eq!(get("MY_CUSTOM_FLAG").as_deref(), Some("enabled"));
        assert!(!ide_claude_code_env_snapshot_path(&paths, IdeEditorId::Vscode).exists());
    }

    fn read_ide_env_map(path: &Path) -> Map<String, Value> {
        let raw = fs::read_to_string(path).unwrap();
        let parsed: Value = serde_json::from_str(&strip_jsonc_comments_and_trailing_commas(&raw)).unwrap();
        let mut map = Map::new();
        if let Some(arr) = parsed
            .get("claudeCode.environmentVariables")
            .and_then(Value::as_array)
        {
            for item in arr {
                if let (Some(name), Some(value)) = (
                    item.get("name").and_then(Value::as_str),
                    item.get("value").and_then(Value::as_str),
                ) {
                    map.insert(name.to_string(), Value::String(value.to_string()));
                }
            }
        }
        map
    }

    #[test]
    fn ide_claude_code_third_party_takeover_never_leaks_previous_credentials() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_main_api_key(&paths, "cr_super_secret_key_12345").unwrap();

        let vscode_settings = editor_settings_path(&paths, IdeEditorId::Vscode);
        fs::create_dir_all(vscode_settings.parent().unwrap()).unwrap();
        fs::write(
            &vscode_settings,
            r#"{
                "claudeCode.environmentVariables": [
                    { "name": "ANTHROPIC_BASE_URL", "value": "https://provider-a.example" },
                    { "name": "ANTHROPIC_AUTH_TOKEN", "value": "sk-a-secret" },
                    { "name": "ANTHROPIC_API_KEY", "value": "sk-a-key" },
                    { "name": "ANTHROPIC_MODEL", "value": "claude-a" }
                ]
            }"#,
        )
        .unwrap();
        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Tako,
        )
        .unwrap();
        let tako_env = read_ide_env_map(&vscode_settings);
        assert!(!tako_env.contains_key("ANTHROPIC_API_KEY"));

        // CC Switch switches to provider B: new base + API_KEY, leaves the stale
        // Tako placeholder token in place.
        fs::write(
            &vscode_settings,
            format!(
                r#"{{
                    "claudeCode.environmentVariables": [
                        {{ "name": "ANTHROPIC_BASE_URL", "value": "https://provider-b.example" }},
                        {{ "name": "ANTHROPIC_AUTH_TOKEN", "value": "{}" }},
                        {{ "name": "ANTHROPIC_API_KEY", "value": "sk-b-key" }},
                        {{ "name": "ANTHROPIC_MODEL", "value": "claude-a" }}
                    ]
                }}"#,
                CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN
            ),
        )
        .unwrap();

        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Official,
        )
        .unwrap();
        let after = read_ide_env_map(&vscode_settings);
        assert_eq!(
            after.get("ANTHROPIC_BASE_URL").and_then(Value::as_str),
            Some("https://provider-b.example")
        );
        assert_eq!(
            after.get("ANTHROPIC_API_KEY").and_then(Value::as_str),
            Some("sk-b-key")
        );
        assert_eq!(
            after.get("ANTHROPIC_MODEL").and_then(Value::as_str),
            Some("claude-a")
        );
        assert!(!after.contains_key("ANTHROPIC_AUTH_TOKEN"));
        let raw = fs::read_to_string(&vscode_settings).unwrap();
        assert!(!raw.contains("sk-a-secret"));
        assert!(!raw.contains("sk-a-key"));
    }

    #[test]
    fn ide_claude_code_api_key_and_login_prompt_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_main_api_key(&paths, "cr_super_secret_key_12345").unwrap();

        let vscode_settings = editor_settings_path(&paths, IdeEditorId::Vscode);
        fs::create_dir_all(vscode_settings.parent().unwrap()).unwrap();
        fs::write(
            &vscode_settings,
            r#"{
                "claudeCode.environmentVariables": [
                    { "name": "ANTHROPIC_BASE_URL", "value": "https://provider-a.example" },
                    { "name": "ANTHROPIC_AUTH_TOKEN", "value": "sk-a" },
                    { "name": "ANTHROPIC_API_KEY", "value": "sk-a-key" }
                ]
            }"#,
        )
        .unwrap();
        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Tako,
        )
        .unwrap();
        assert!(!read_ide_env_map(&vscode_settings).contains_key("ANTHROPIC_API_KEY"));
        let tako_json: Value = serde_json::from_str(&fs::read_to_string(&vscode_settings).unwrap()).unwrap();
        assert_eq!(tako_json["claudeCode.disableLoginPrompt"], true);

        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Official,
        )
        .unwrap();
        let after = read_ide_env_map(&vscode_settings);
        assert_eq!(
            after.get("ANTHROPIC_API_KEY").and_then(Value::as_str),
            Some("sk-a-key")
        );
        assert_eq!(
            after.get("ANTHROPIC_AUTH_TOKEN").and_then(Value::as_str),
            Some("sk-a")
        );
        let off_json: Value = serde_json::from_str(&fs::read_to_string(&vscode_settings).unwrap()).unwrap();
        assert!(off_json.get("claudeCode.disableLoginPrompt").is_none());

        // External tool sets disableLoginPrompt=false while Tako is active:
        // Official must leave the external value alone.
        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Tako,
        )
        .unwrap();
        let mut json: Value = serde_json::from_str(&fs::read_to_string(&vscode_settings).unwrap()).unwrap();
        json["claudeCode.disableLoginPrompt"] = Value::Bool(false);
        fs::write(&vscode_settings, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Official,
        )
        .unwrap();
        let final_json: Value = serde_json::from_str(&fs::read_to_string(&vscode_settings).unwrap()).unwrap();
        assert_eq!(final_json["claudeCode.disableLoginPrompt"], false);
    }

    #[test]
    fn ide_claude_code_official_noop_preserves_jsonc_comments() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_main_api_key(&paths, "cr_super_secret_key_12345").unwrap();

        let vscode_settings = editor_settings_path(&paths, IdeEditorId::Vscode);
        fs::create_dir_all(vscode_settings.parent().unwrap()).unwrap();
        let original = r#"{
            // Keep this user comment
            "editor.tabSize": 2,
            "claudeCode.environmentVariables": [
                { "name": "ANTHROPIC_BASE_URL", "value": "https://provider-b.example" }
            ],
        }"#;
        fs::write(&vscode_settings, original).unwrap();

        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Official,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&vscode_settings).unwrap(), original);
    }

    #[test]
    fn ide_claude_code_retakeover_after_direct_switch_resets_stashed_api_key() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_main_api_key(&paths, "cr_super_secret_key_12345").unwrap();

        let vscode_settings = editor_settings_path(&paths, IdeEditorId::Vscode);
        fs::create_dir_all(vscode_settings.parent().unwrap()).unwrap();
        fs::write(
            &vscode_settings,
            r#"{
                "claudeCode.environmentVariables": [
                    { "name": "ANTHROPIC_BASE_URL", "value": "https://provider-a.example" },
                    { "name": "ANTHROPIC_API_KEY", "value": "sk-a-key" },
                    { "name": "ANTHROPIC_MODEL", "value": "claude-a" }
                ]
            }"#,
        )
        .unwrap();
        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Tako,
        )
        .unwrap();

        // CC Switch switches directly to provider B without going through Official.
        fs::write(
            &vscode_settings,
            r#"{
                "claudeCode.environmentVariables": [
                    { "name": "ANTHROPIC_BASE_URL", "value": "https://provider-b.example" },
                    { "name": "ANTHROPIC_AUTH_TOKEN", "value": "sk-b" },
                    { "name": "ANTHROPIC_MODEL", "value": "claude-b" }
                ]
            }"#,
        )
        .unwrap();
        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Tako,
        )
        .unwrap();
        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Official,
        )
        .unwrap();

        let after = read_ide_env_map(&vscode_settings);
        assert_eq!(
            after.get("ANTHROPIC_BASE_URL").and_then(Value::as_str),
            Some("https://provider-b.example")
        );
        assert_eq!(
            after.get("ANTHROPIC_AUTH_TOKEN").and_then(Value::as_str),
            Some("sk-b")
        );
        assert_eq!(
            after.get("ANTHROPIC_MODEL").and_then(Value::as_str),
            Some("claude-b")
        );
        assert!(
            !after.contains_key("ANTHROPIC_API_KEY"),
            "provider A's stashed API key must not be resurrected into provider B"
        );
        assert!(!fs::read_to_string(&vscode_settings).unwrap().contains("sk-a-key"));
    }

    #[test]
    fn ide_claude_code_external_token_rewrite_is_preserved_on_official() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_main_api_key(&paths, "cr_super_secret_key_12345").unwrap();

        let vscode_settings = editor_settings_path(&paths, IdeEditorId::Vscode);
        fs::create_dir_all(vscode_settings.parent().unwrap()).unwrap();
        fs::write(
            &vscode_settings,
            r#"{
                "claudeCode.environmentVariables": [
                    { "name": "ANTHROPIC_BASE_URL", "value": "https://provider-a.example" },
                    { "name": "ANTHROPIC_AUTH_TOKEN", "value": "sk-a" }
                ]
            }"#,
        )
        .unwrap();
        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Tako,
        )
        .unwrap();

        let mut json: Value =
            serde_json::from_str(&fs::read_to_string(&vscode_settings).unwrap()).unwrap();
        for item in json["claudeCode.environmentVariables"]
            .as_array_mut()
            .unwrap()
        {
            if item["name"].as_str() == Some("ANTHROPIC_AUTH_TOKEN") {
                item["value"] = Value::String("sk-b".to_string());
            }
        }
        fs::write(&vscode_settings, serde_json::to_vec_pretty(&json).unwrap()).unwrap();

        set_ide_plugin_mode_for_paths(
            &paths,
            IdeEditorId::Vscode,
            IdePluginId::ClaudeCode,
            AppMode::Official,
        )
        .unwrap();
        let after = read_ide_env_map(&vscode_settings);
        assert_eq!(
            after.get("ANTHROPIC_AUTH_TOKEN").and_then(Value::as_str),
            Some("sk-b")
        );
        assert!(!after.contains_key("ANTHROPIC_BASE_URL"));
    }
}
