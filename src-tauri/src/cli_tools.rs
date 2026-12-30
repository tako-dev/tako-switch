use crate::adapters::claude::ClaudeAdapter;
use crate::adapters::{merge_tako_mcp_server, read_json_object_or_empty, AppMode, DesktopAppAdapter};
use crate::agy_proxy::{
    active_gateway_port, claude_code_proxy_base_url, ensure_gateway_service, gateway_route_url,
    is_local_tako_gateway_url, is_proxy_healthy, local_gateway_url, stop_gateway_service_if_unused,
    CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN,
};
use crate::config::{
    apply_proxy_policy, backup_file_once, read_backup, read_main_api_id, read_main_api_key,
    read_switch_state, save_switch_state, write_atomic, AppPaths,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use toml_edit::{DocumentMut, Item, Table};

const DEFAULT_CLAUDE_CLI_MODEL: &str = "claude-opus-5-5";
const DEFAULT_CODEX_CLI_MODEL: &str = "gpt-6.2-sol";
const DEFAULT_AGY_CLI_MODEL: &str = "gemini-4-neon";
const DEFAULT_TRAEX_MODEL: &str = "gemini-4-neon";
const DEFAULT_TRAEX_EFFORT: &str = "high";
const DEFAULT_PI_CLI_MODEL: &str = "claude-sonnet-5-5";
const DEFAULT_GROK_CLI_MODEL: &str = "grok-4.6";
fn traex_local_base_url() -> String {
    gateway_route_url("/v1")
}

// Windows PowerShell 5.1 may default to TLS 1.0/1.1, and cdn.jsdelivr.net /
// gitee raw are unreliable from mainland China. Enable TLS 1.2 first and pull
// the installer from the Tako gateway's same-origin mirror.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const TAKO_CLI_WINDOWS_INSTALL_CMD: &str =
    "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; irm https://tako.shiroha.tech/cli/install.ps1 | iex";

#[cfg(not(target_os = "windows"))]
const TAKO_CLI_INSTALL_CMD: &str =
    "curl -fsSL https://cdn.jsdelivr.net/npm/tako-cli/install.sh | bash";
#[cfg(target_os = "windows")]
const TAKO_CLI_INSTALL_CMD: &str = TAKO_CLI_WINDOWS_INSTALL_CMD;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CliToolId {
    ClaudeCli,
    CodexCli,
    AgyCli,
    Traex,
    PiCli,
    GrokCli,
}

impl CliToolId {
    pub fn all() -> &'static [Self] {
        &[
            Self::ClaudeCli,
            Self::CodexCli,
            Self::AgyCli,
            Self::Traex,
            Self::PiCli,
            Self::GrokCli,
        ]
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCli => "claude-cli",
            Self::CodexCli => "codex-cli",
            Self::AgyCli => "agy-cli",
            Self::Traex => "traex",
            Self::PiCli => "pi-cli",
            Self::GrokCli => "grok-cli",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCli => "Claude Code CLI",
            Self::CodexCli => "Codex CLI",
            Self::AgyCli => "Antigravity CLI",
            Self::Traex => "TraeX CLI",
            Self::PiCli => "Pi CLI",
            Self::GrokCli => "Grok Build CLI",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::ClaudeCli => "Anthropic 官方终端编码 Agent，支持 1M 上下文与超级 MCP",
            Self::CodexCli => "OpenAI 终端编码 Agent，支持搜索、沙盒审批与多模型切换",
            Self::AgyCli => "Google Antigravity 命令行 Agent，主力推荐搭配 Gemini 4",
            Self::Traex => "字节 TRAE 命令行 Agent，支持独立融合 Profile 与全托管",
            Self::PiCli => "轻量多模型终端编程助手，支持一键启动浏览器 Pi Web 界面",
            Self::GrokCli => "xAI Grok Build 终端编码工具，适合高速探索与代码构建",
        }
    }

    pub fn binary_name(self) -> &'static str {
        match self {
            Self::ClaudeCli => "claude",
            Self::CodexCli => "codex",
            Self::AgyCli => "agy",
            Self::Traex => "traex",
            Self::PiCli => "pi",
            Self::GrokCli => "grok",
        }
    }

    pub fn tako_client_id(self) -> Option<&'static str> {
        match self {
            Self::ClaudeCli => Some("claude-code"),
            Self::CodexCli => Some("codex"),
            Self::AgyCli => Some("agy"),
            Self::Traex => None,
            Self::PiCli => Some("pi"),
            Self::GrokCli => Some("grok"),
        }
    }

    pub fn tako_shortcut_flag(self) -> Option<&'static str> {
        match self {
            Self::ClaudeCli => Some("--claude"),
            Self::CodexCli => Some("--codex"),
            Self::AgyCli => Some("--agy"),
            Self::Traex => None,
            Self::PiCli => Some("--pi"),
            Self::GrokCli => Some("--grok"),
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::ClaudeCli => DEFAULT_CLAUDE_CLI_MODEL,
            Self::CodexCli => DEFAULT_CODEX_CLI_MODEL,
            Self::AgyCli => DEFAULT_AGY_CLI_MODEL,
            Self::Traex => DEFAULT_TRAEX_MODEL,
            Self::PiCli => DEFAULT_PI_CLI_MODEL,
            Self::GrokCli => DEFAULT_GROK_CLI_MODEL,
        }
    }

    pub fn preset_slot(self) -> &'static str {
        match self {
            Self::ClaudeCli => "claude_cli",
            Self::CodexCli => "codex_cli",
            Self::AgyCli => "agy_cli",
            Self::Traex => "traex",
            Self::PiCli => "pi_cli",
            Self::GrokCli => "grok_cli",
        }
    }

    pub fn default_model_for_paths(self, paths: &AppPaths) -> String {
        let base_url = read_switch_state(paths).normalized_base_url();
        let cred_tag = crate::config::catalog_cred_tag_for_main_key(paths);
        if let Some(body) = crate::config::read_any_persisted_catalog_body(
            paths,
            &base_url,
            cred_tag.as_deref(),
        ) {
            if let Some(presets) = body.get("client_presets") {
                if let Some(m) =
                    crate::config::extract_preset_default_model(presets, "cli", self.preset_slot())
                {
                    return m;
                }
            }
        }
        self.default_model().to_string()
    }

    pub fn skip_permissions_flag(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::ClaudeCli => Some((
                "--dangerously-skip-permissions",
                "免确认执行（--dangerously-skip-permissions）",
            )),
            Self::CodexCli => Some((
                "--dangerously-bypass-approvals-and-sandbox",
                "免沙盒审批（--dangerously-bypass-approvals-and-sandbox）",
            )),
            Self::AgyCli => Some((
                "--dangerously-skip-permissions",
                "免确认执行（--dangerously-skip-permissions）",
            )),
            Self::GrokCli => Some(("--always-approve", "自动批准操作（--always-approve）")),
            Self::Traex | Self::PiCli => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TakoCliEngineInfo {
    pub installed: bool,
    pub version: Option<String>,
    pub binary_path: Option<String>,
    pub key_synced: bool,
    pub install_command: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliToolSnapshot {
    pub id: CliToolId,
    pub name: String,
    pub subtitle: String,
    pub binary: String,
    pub tako_client_id: Option<String>,
    pub managed_by_tako_cli: bool,
    pub can_one_click_install: bool,
    pub install_source: String,
    pub installed: bool,
    pub binary_path: Option<String>,
    pub version: Option<String>,
    pub mode: AppMode,
    pub supported_modes: Vec<AppMode>,
    pub config_path: String,
    pub model: String,
    pub effort: String,
    pub skip_permissions: bool,
    pub supports_effort: bool,
    pub supports_skip_permissions: bool,
    pub skip_permissions_label: Option<String>,
    pub launch_command: String,
    pub secondary_launch_command: Option<String>,
    pub secondary_launch_label: Option<String>,
    pub install_command: String,
    pub config_preview: String,
    pub has_backup: bool,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalOption {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub installed: bool,
    pub launch_method: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliToolsSnapshot {
    pub tako_cli: TakoCliEngineInfo,
    pub tools: Vec<CliToolSnapshot>,
    pub terminals: Vec<TerminalOption>,
    pub recommended_terminal_id: String,
    pub default_work_dir: String,
    pub local_gateway_healthy: bool,
    pub local_gateway_url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliActionOutcome {
    pub tool_id: Option<CliToolId>,
    pub message: String,
    pub snapshot: CliToolsSnapshot,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_switch_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliUpdateInfo {
    /// `tako-cli` 表示 Tako CLI 引擎本身，其余为受管 CLI 工具 ID
    pub target: String,
    pub tool_id: Option<CliToolId>,
    pub display_name: String,
    pub installed: bool,
    pub current_version: Option<String>,
    pub latest_version: Option<String>,
    pub has_update: bool,
    /// remote 拉取失败等软性错误，不阻断其他项
    pub error: Option<String>,
    /// 无法自动检测远端版本时的升级指引（如 grok-cli / traex）
    pub guidance: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliUpdatesCheckResult {
    pub items: Vec<CliUpdateInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliToolUpdateEntry {
    pub tool_id: CliToolId,
    pub display_name: String,
    pub skipped: bool,
    pub ok: bool,
    pub before_version: Option<String>,
    pub after_version: Option<String>,
    pub source_switch_hint: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliToolsUpdateAllResult {
    pub entries: Vec<CliToolUpdateEntry>,
    pub updated_count: u32,
    pub failed_count: u32,
    pub skipped_count: u32,
    pub message: String,
    pub snapshot: CliToolsSnapshot,
}

fn sanitize_model_id(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '-' | '_' | '.' | ':' | '/' | '[' | ']')
        })
        .collect()
}

fn trae_home_dir(paths: &AppPaths) -> PathBuf {
    if !paths.is_test {
        if let Some(env_dir) = std::env::var_os("TRAE_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(env_dir);
        }
    }
    paths.home.join(".trae")
}

fn traex_base_config_path(paths: &AppPaths) -> PathBuf {
    trae_home_dir(paths).join("traecli.toml")
}

fn traex_tako_profile_path(paths: &AppPaths) -> PathBuf {
    trae_home_dir(paths).join("tako.traecli.toml")
}

fn claude_cli_settings_path(paths: &AppPaths) -> PathBuf {
    paths.home.join(".claude").join("settings.json")
}

/// Env keys Tako manages in `~/.claude/settings.json`. Third-party switchers
/// such as CC Switch patch the same keys, so Tako snapshots the pre-takeover
/// values as a provider group and only restores them while Tako still owns the
/// active provider.
const CLAUDE_CLI_MANAGED_ENV_KEYS: [&str; 4] = [
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_MODEL",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeCliEnvSnapshot {
    /// Values that existed before Tako took over (`key -> value`).
    #[serde(default)]
    original: Map<String, Value>,
    /// Keys that were absent before Tako took over.
    #[serde(default)]
    absent: Vec<String>,
    /// Values Tako itself last wrote, used to distinguish Tako-owned values
    /// from values later written by CC Switch / the user.
    #[serde(default)]
    written: Map<String, Value>,
}

fn claude_cli_env_snapshot_path(paths: &AppPaths) -> PathBuf {
    paths
        .backups_dir("claude-cli")
        .join("settings.env.snapshot.json")
}

fn read_claude_cli_env_snapshot(paths: &AppPaths) -> Option<ClaudeCliEnvSnapshot> {
    let raw = fs::read(claude_cli_env_snapshot_path(paths)).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn write_claude_cli_env_snapshot(
    paths: &AppPaths,
    snapshot: &ClaudeCliEnvSnapshot,
) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(snapshot)
        .map_err(|e| format!("序列化 Claude Code 环境变量快照失败: {e}"))?;
    write_atomic(&claude_cli_env_snapshot_path(paths), &bytes, true)
}

fn clear_claude_cli_env_snapshot(paths: &AppPaths) {
    let path = claude_cli_env_snapshot_path(paths);
    if path.exists() {
        let _ = fs::remove_file(path);
    }
}

fn env_str<'a>(env: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    env.get(key).and_then(Value::as_str).map(str::trim)
}

fn written_env_str<'a>(snapshot: &'a ClaudeCliEnvSnapshot, key: &str) -> Option<&'a str> {
    snapshot
        .written
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
}

fn is_tako_owned_claude_cli_env(
    key: &str,
    current: Option<&Value>,
    snapshot: Option<&ClaudeCliEnvSnapshot>,
) -> bool {
    let current = current.and_then(Value::as_str).map(str::trim);
    match key {
        "ANTHROPIC_BASE_URL" => current.is_some_and(|v| {
            is_local_tako_gateway_url(v)
                || snapshot.and_then(|s| written_env_str(s, key)) == Some(v)
        }),
        "ANTHROPIC_AUTH_TOKEN" => current.is_some_and(|v| {
            v == CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN
                || snapshot.and_then(|s| written_env_str(s, key)) == Some(v)
        }),
        "ANTHROPIC_MODEL" => {
            current.is_some() && snapshot.and_then(|s| written_env_str(s, key)) == current
        }
        _ => false,
    }
}

/// Capture the values displaced by a Tako takeover. When the live value is
/// already Tako-owned (repeat apply), the earlier original snapshot is kept;
/// when a third-party switcher wrote a fresh value in between, the snapshot is
/// refreshed so restoring later never resurrects an older provider.
fn capture_claude_cli_env_snapshot(
    paths: &AppPaths,
    env: Option<&Map<String, Value>>,
    written: &Map<String, Value>,
) -> Result<(), String> {
    let mut snapshot = read_claude_cli_env_snapshot(paths).unwrap_or_default();
    let base_current = env.and_then(|e| e.get("ANTHROPIC_BASE_URL"));
    let token_current = env.and_then(|e| e.get("ANTHROPIC_AUTH_TOKEN"));
    let api_key_current = env.and_then(|e| e.get("ANTHROPIC_API_KEY"));
    let base_is_tako =
        is_tako_owned_claude_cli_env("ANTHROPIC_BASE_URL", base_current, Some(&snapshot));
    let token_is_tako =
        is_tako_owned_claude_cli_env("ANTHROPIC_AUTH_TOKEN", token_current, Some(&snapshot));
    let base = base_current.and_then(Value::as_str).map(str::trim).unwrap_or("");
    let token = token_current.and_then(Value::as_str).map(str::trim).unwrap_or("");
    let external_base = !base.is_empty() && !base_is_tako;
    let external_token = !token.is_empty() && !token_is_tako;
    let external_api_key = api_key_current
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|k| !k.is_empty());
    // Only a genuine repeat Tako takeover (no external provider intervened)
    // keeps a previously stashed ANTHROPIC_API_KEY. Once CC Switch switched to
    // another provider, the whole snapshot is reset so the old provider's key
    // can never be resurrected.
    let repeat_tako = !external_base
        && !external_token
        && !external_api_key
        && (base_is_tako || token_is_tako);

    for key in CLAUDE_CLI_MANAGED_ENV_KEYS {
        let current = env.and_then(|e| e.get(key));
        if is_tako_owned_claude_cli_env(key, current, Some(&snapshot)) {
            continue;
        }
        // ANTHROPIC_API_KEY is removed by Tako (mutual exclusion with
        // ANTHROPIC_AUTH_TOKEN); keep the original capture only on repeat takeover.
        if key == "ANTHROPIC_API_KEY"
            && repeat_tako
            && current.is_none()
            && (snapshot.original.contains_key(key) || snapshot.absent.iter().any(|k| k == key))
        {
            continue;
        }
        snapshot.absent.retain(|k| k != key);
        snapshot.original.remove(key);
        match current {
            Some(value) => {
                snapshot.original.insert(key.to_string(), value.clone());
            }
            None => snapshot.absent.push(key.to_string()),
        }
    }
    snapshot.written = written.clone();
    write_claude_cli_env_snapshot(paths, &snapshot)
}

fn restore_snapshot_key(
    env: &mut Map<String, Value>,
    snapshot: &ClaudeCliEnvSnapshot,
    key: &str,
) -> bool {
    match snapshot.original.get(key) {
        Some(original) => {
            if env.get(key) == Some(original) {
                false
            } else {
                env.insert(key.to_string(), original.clone());
                true
            }
        }
        None => env.remove(key).is_some(),
    }
}

/// Restore the provider env group displaced by Tako. The whole group is only
/// restored while Tako still owns the active provider (BASE_URL still Tako's,
/// or empty with only Tako's placeholder token). Once CC Switch or the user
/// switched to another provider, old originals are never back-filled; only
/// unmistakable Tako residuals (placeholder token / local gateway URL) are
/// removed, and the new provider's ANTHROPIC_MODEL / ANTHROPIC_API_KEY are
/// left untouched. Returns whether the settings object changed.
fn restore_claude_cli_env_snapshot(
    paths: &AppPaths,
    root: &mut Map<String, Value>,
) -> Result<bool, String> {
    let snapshot = read_claude_cli_env_snapshot(paths);
    let mut env = root
        .get("env")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut changed = false;

    match snapshot.as_ref() {
        Some(snapshot) => {
            let base_is_tako = is_tako_owned_claude_cli_env(
                "ANTHROPIC_BASE_URL",
                env.get("ANTHROPIC_BASE_URL"),
                Some(snapshot),
            );
            let token_is_tako = is_tako_owned_claude_cli_env(
                "ANTHROPIC_AUTH_TOKEN",
                env.get("ANTHROPIC_AUTH_TOKEN"),
                Some(snapshot),
            );
            let base = env_str(&env, "ANTHROPIC_BASE_URL");
            let token = env_str(&env, "ANTHROPIC_AUTH_TOKEN");
            let external_base = base.is_some_and(|b| !b.is_empty() && !base_is_tako);
            let external_token = token.is_some_and(|t| !t.is_empty() && !token_is_tako);
            let external_api_key = env.get("ANTHROPIC_API_KEY").is_some_and(|current| {
                snapshot.original.get("ANTHROPIC_API_KEY") != Some(current)
            });
            let base_absent_or_empty = base.map(str::is_empty).unwrap_or(true);
            let tako_still_owns = !external_base
                && !external_token
                && !external_api_key
                && (base_is_tako || (base_absent_or_empty && token_is_tako));

            if tako_still_owns {
                for key in CLAUDE_CLI_MANAGED_ENV_KEYS {
                    changed |= restore_snapshot_key(&mut env, snapshot, key);
                }
            } else {
                // External provider took over: only strip explicit Tako residuals.
                if base_is_tako && env.remove("ANTHROPIC_BASE_URL").is_some() {
                    changed = true;
                }
                if token_is_tako && env.remove("ANTHROPIC_AUTH_TOKEN").is_some() {
                    changed = true;
                }
            }
        }
        None => {
            // Legacy install without a snapshot: only strip values that are
            // unmistakably Tako's own; never touch ANTHROPIC_MODEL or API_KEY.
            for key in ["ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN"] {
                let owned = match key {
                    "ANTHROPIC_BASE_URL" => env_str(&env, key)
                        .is_some_and(is_local_tako_gateway_url),
                    "ANTHROPIC_AUTH_TOKEN" => {
                        env_str(&env, key) == Some(CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN)
                    }
                    _ => false,
                };
                if owned && env.remove(key).is_some() {
                    changed = true;
                }
            }
        }
    }

    if changed {
        if env.is_empty() {
            root.remove("env");
        } else {
            root.insert("env".to_string(), Value::Object(env));
        }
    }
    Ok(changed)
}

fn tako_cli_config_path(paths: &AppPaths) -> PathBuf {
    paths.tako_dir.join("config.json")
}

fn read_toml_doc(path: &Path) -> Result<DocumentMut, String> {
    if !path.exists() {
        return Ok(DocumentMut::new());
    }
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
    if raw.trim().is_empty() {
        return Ok(DocumentMut::new());
    }
    raw.parse::<DocumentMut>()
        .map_err(|e| format!("解析 {} 失败: {e}", path.display()))
}

fn doc_points_to_tako(doc: &DocumentMut) -> bool {
    let provider_is_tako = doc
        .get("model_provider")
        .and_then(|v| v.as_str())
        .map(|s| s.eq_ignore_ascii_case("tako"))
        .unwrap_or(false);
    let url_is_local = doc
        .get("model_providers")
        .and_then(|i| i.as_table_like())
        .and_then(|t| t.get("tako"))
        .and_then(|i| i.as_table_like())
        .and_then(|t| t.get("base_url"))
        .and_then(|v| v.as_str())
        .map(is_local_tako_gateway_url)
        .unwrap_or(false);
    provider_is_tako && url_is_local
}

pub fn read_traex_mode(paths: &AppPaths) -> AppMode {
    if let Ok(base_doc) = read_toml_doc(&traex_base_config_path(paths)) {
        if doc_points_to_tako(&base_doc) {
            return AppMode::Tako;
        }
    }
    let profile_path = traex_tako_profile_path(paths);
    if profile_path.exists() {
        if let Ok(profile_doc) = read_toml_doc(&profile_path) {
            if doc_points_to_tako(&profile_doc) {
                return AppMode::Fusion;
            }
        }
    }
    AppMode::Official
}

pub fn read_claude_cli_mode(paths: &AppPaths) -> AppMode {
    let path = claude_cli_settings_path(paths);
    if !path.exists() {
        return AppMode::Official;
    }
    let Ok(root) = read_json_object_or_empty(&path) else {
        return AppMode::Official;
    };
    let Some(env) = root.get("env").and_then(Value::as_object) else {
        return AppMode::Official;
    };
    let base_url = env
        .get("ANTHROPIC_BASE_URL")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if is_local_tako_gateway_url(base_url) {
        AppMode::Tako
    } else {
        AppMode::Official
    }
}

pub fn traex_endpoint_is_current(paths: &AppPaths, expected_base_url: &str) -> bool {
    let mode = read_traex_mode(paths);
    let path = match mode {
        AppMode::Fusion => traex_tako_profile_path(paths),
        AppMode::Tako => traex_base_config_path(paths),
        AppMode::Official => return true,
    };
    let Ok(doc) = read_toml_doc(&path) else {
        return false;
    };
    doc.get("model_providers")
        .and_then(|i| i.as_table_like())
        .and_then(|t| t.get("tako"))
        .and_then(|i| i.as_table_like())
        .and_then(|t| t.get("base_url"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .is_some_and(|url| {
            url.trim_end_matches('/') == expected_base_url.trim().trim_end_matches('/')
        })
}

pub fn claude_cli_endpoint_is_current(paths: &AppPaths, expected_base_url: &str) -> bool {
    let path = claude_cli_settings_path(paths);
    let Ok(root) = read_json_object_or_empty(&path) else {
        return false;
    };
    root.get("env")
        .and_then(Value::as_object)
        .and_then(|env| env.get("ANTHROPIC_BASE_URL"))
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|url| {
            url.trim_end_matches('/') == expected_base_url.trim().trim_end_matches('/')
        })
}

pub fn any_cli_tool_uses_local_gateway(paths: &AppPaths) -> bool {
    matches!(read_traex_mode(paths), AppMode::Tako | AppMode::Fusion)
        || read_claude_cli_mode(paths) == AppMode::Tako
}

fn read_traex_model_and_effort(paths: &AppPaths, mode: AppMode) -> (String, String) {
    let target = match mode {
        AppMode::Fusion => traex_tako_profile_path(paths),
        AppMode::Tako | AppMode::Official => traex_base_config_path(paths),
    };
    let Ok(doc) = read_toml_doc(&target) else {
        return (DEFAULT_TRAEX_MODEL.to_string(), DEFAULT_TRAEX_EFFORT.to_string());
    };
    let model = doc
        .get("model")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| DEFAULT_TRAEX_MODEL.to_string());
    let effort = doc
        .get("model_reasoning_effort")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| DEFAULT_TRAEX_EFFORT.to_string());
    (model, effort)
}

fn read_claude_cli_model(paths: &AppPaths) -> Option<String> {
    let path = claude_cli_settings_path(paths);
    let root = read_json_object_or_empty(&path).ok()?;
    root.get("env")
        .and_then(Value::as_object)
        .and_then(|e| e.get("ANTHROPIC_MODEL"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn write_tako_provider_into_doc(doc: &mut DocumentMut, model: &str, effort: &str) {
    doc["model"] = toml_edit::value(model);
    doc["model_provider"] = toml_edit::value("tako");
    doc["model_reasoning_effort"] = toml_edit::value(effort);

    if !doc.contains_key("model_providers") {
        let mut providers = Table::new();
        providers.set_implicit(true);
        doc["model_providers"] = Item::Table(providers);
    }
    if let Some(providers) = doc["model_providers"].as_table_mut() {
        let mut tako_tbl = providers
            .get("tako")
            .and_then(|i| i.as_table())
            .cloned()
            .unwrap_or_else(Table::new);
        tako_tbl["name"] = toml_edit::value("Tako");
        tako_tbl["base_url"] = toml_edit::value(traex_local_base_url());
        tako_tbl["wire_api"] = toml_edit::value("responses");
        providers["tako"] = Item::Table(tako_tbl);
    }
}

fn restore_traex_base_from_backup(paths: &AppPaths) -> Result<(), String> {
    let base_path = traex_base_config_path(paths);
    if !base_path.exists() {
        return Ok(());
    }
    let mut doc = read_toml_doc(&base_path)?;
    if !doc_points_to_tako(&doc) {
        return Ok(());
    }

    let backup_doc = read_backup(paths, "traex", "traecli.toml")
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|raw| raw.parse::<DocumentMut>().ok());

    if let Some(orig) = backup_doc {
        for key in ["model", "model_provider", "model_reasoning_effort"] {
            if let Some(val) = orig.get(key) {
                doc[key] = val.clone();
            } else {
                doc.remove(key);
            }
        }
    } else {
        doc["model_provider"] = toml_edit::value("trae");
    }

    if let Some(providers) = doc.get_mut("model_providers").and_then(|i| i.as_table_mut()) {
        providers.remove("tako");
        if providers.is_empty() {
            doc.remove("model_providers");
        }
    }

    write_atomic(&base_path, doc.to_string().as_bytes(), false)
}

fn find_cli_binary(paths: &AppPaths, names: &[&str]) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = vec![
        paths.tako_dir.join("bin"),
        paths.home.join(".local").join("bin"),
        paths.home.join(".gemini").join("bin"),
        paths.home.join(".npm-global").join("bin"),
        paths.home.join(".volta").join("bin"),
        paths.home.join(".bun").join("bin"),
        paths.home.join("bin"),
    ];

    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/usr/bin"));
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local_pb = PathBuf::from(local);
            dirs.push(local_pb.join("agy").join("bin"));
            dirs.push(local_pb.join("Programs").join("Antigravity").join("bin"));
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(appdata).join("npm"));
        }
    }

    if !paths.is_test {
        if let Some(path_env) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_env) {
                if !dirs.contains(&dir) {
                    dirs.push(dir);
                }
            }
        }
    }

    for dir in dirs {
        for &name in names {
            let direct = dir.join(name);
            if direct.is_file() {
                return Some(direct);
            }
            #[cfg(target_os = "windows")]
            {
                for ext in [".cmd", ".exe", ".bat"] {
                    let cand = dir.join(format!("{name}{ext}"));
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
        }
    }
    None
}

fn read_json_version_field(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    val.get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_start_matches('v').to_string())
}

fn read_tako_cli_recorded_version(paths: &AppPaths, tako_client_id: &str) -> Option<String> {
    let cfg = read_json_object_or_empty(&tako_cli_config_path(paths)).ok()?;
    cfg.get("installedClients")
        .and_then(Value::as_object)
        .and_then(|map| map.get(tako_client_id))
        .and_then(Value::as_object)
        .and_then(|entry| entry.get("version"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("latest"))
        .map(|s| s.trim_start_matches('v').to_string())
}

fn probe_cli_version(paths: &AppPaths, binary: &Path) -> Option<String> {
    if paths.is_test {
        return None;
    }
    let output = crate::win_quiet::quiet(Command::new(binary))
        .arg("--version")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let combined = if text.trim().is_empty() {
        String::from_utf8_lossy(&output.stderr).to_string()
    } else {
        text.to_string()
    };
    let line = combined
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())?;
    for tok in line.split_whitespace() {
        let cleaned = tok.trim_start_matches('v').trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-');
        if cleaned.chars().next().is_some_and(|c| c.is_ascii_digit()) && cleaned.contains('.') {
            return Some(cleaned.to_string());
        }
    }
    Some(line.to_string())
}

pub fn find_tako_cli_binary(paths: &AppPaths) -> Option<PathBuf> {
    let direct = paths.tako_dir.join("bin").join(if cfg!(windows) { "tako.cmd" } else { "tako" });
    if direct.is_file() {
        return Some(direct);
    }
    find_cli_binary(paths, &["tako"])
}

fn is_tako_cli_key_synced(paths: &AppPaths) -> bool {
    let Some(active_key) = read_main_api_key(paths) else {
        return false;
    };
    let cfg_path = tako_cli_config_path(paths);
    let Ok(root) = read_json_object_or_empty(&cfg_path) else {
        return false;
    };
    if root
        .get("apiKey")
        .and_then(Value::as_str)
        .map(|k| k.trim() == active_key)
        .unwrap_or(false)
    {
        return true;
    }
    if let Some(providers) = root.get("providers").and_then(Value::as_array) {
        for p in providers {
            if p.get("type").and_then(Value::as_str) == Some("tako")
                && p.get("apiKey")
                    .and_then(Value::as_str)
                    .map(|k| k.trim() == active_key)
                    .unwrap_or(false)
            {
                return true;
            }
        }
    }
    false
}

pub fn detect_tako_cli_engine(paths: &AppPaths) -> TakoCliEngineInfo {
    let bin = find_tako_cli_binary(paths);
    let pkg_version = read_json_version_field(
        &paths
            .tako_dir
            .join("cli")
            .join("node_modules")
            .join("tako-cli")
            .join("package.json"),
    );
    let version = pkg_version.or_else(|| bin.as_deref().and_then(|b| probe_cli_version(paths, b)));
    TakoCliEngineInfo {
        installed: bin.is_some(),
        version,
        binary_path: bin.map(|p| p.to_string_lossy().to_string()),
        key_synced: is_tako_cli_key_synced(paths),
        install_command: TAKO_CLI_INSTALL_CMD.to_string(),
    }
}

/// Safely read-modify-write `~/.tako/config.json` to sync Tako Switch's active API key into Tako CLI,
/// preserving `installedClients`, `recentProjects`, custom providers, and all other fields.
pub fn sync_tako_cli_auth_for_paths(paths: &AppPaths) -> Result<CliActionOutcome, String> {
    let active_key = read_main_api_key(paths)
        .ok_or_else(|| "请先在 Tako Switch 登录账号，再同步密钥到 Tako CLI".to_string())?;
    let active_id = read_main_api_id(paths);
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();

    let cfg_path = tako_cli_config_path(paths);
    let mut root = read_json_object_or_empty(&cfg_path)?;
    root.insert("apiKey".to_string(), Value::String(active_key.clone()));
    if let Some(id) = active_id {
        root.insert("apiId".to_string(), Value::String(id));
    }
    if !root.contains_key("installedClients") {
        root.insert("installedClients".to_string(), Value::Object(Map::new()));
    }

    let providers_val = root
        .entry("providers".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    if !providers_val.is_array() {
        *providers_val = Value::Array(Vec::new());
    }
    let mut tako_provider_id = "tako".to_string();
    if let Some(arr) = providers_val.as_array_mut() {
        let mut updated = false;
        for entry in arr.iter_mut() {
            if let Some(obj) = entry.as_object_mut() {
                if obj.get("type").and_then(Value::as_str) == Some("tako") {
                    obj.insert("apiKey".to_string(), Value::String(active_key.clone()));
                    if obj
                        .get("baseUrl")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().is_empty())
                        .unwrap_or(true)
                    {
                        obj.insert("baseUrl".to_string(), Value::String(base_url.clone()));
                    }
                    if let Some(existing_id) = obj.get("id").and_then(Value::as_str) {
                        tako_provider_id = existing_id.to_string();
                    }
                    updated = true;
                    break;
                }
            }
        }
        if !updated {
            arr.insert(
                0,
                json!({
                    "id": "tako",
                    "name": "Tako",
                    "type": "tako",
                    "apiKey": active_key,
                    "baseUrl": base_url,
                }),
            );
        }
    }

    if root
        .get("defaultProviderId")
        .and_then(Value::as_str)
        .map(|s| s.trim().is_empty())
        .unwrap_or(true)
    {
        root.insert(
            "defaultProviderId".to_string(),
            Value::String(tako_provider_id),
        );
    }

    let bytes = serde_json::to_vec_pretty(&Value::Object(root))
        .map_err(|e| format!("序列化 {} 失败: {e}", cfg_path.display()))?;
    write_atomic(&cfg_path, &bytes, true)?;

    Ok(CliActionOutcome {
        tool_id: None,
        message: "已将当前 Tako 账号密钥安全同步至 Tako CLI（~/.tako/config.json）".to_string(),
        snapshot: get_cli_tools_snapshot_for_paths(paths),
        before_version: None,
        after_version: None,
        source_switch_hint: None,
    })
}

fn detect_tako_managed_client(
    paths: &AppPaths,
    tool_id: CliToolId,
) -> (bool, String, Option<PathBuf>, Option<String>) {
    let tools_root = paths.tako_dir.join("tools");
    match tool_id {
        CliToolId::ClaudeCli => {
            let dir = tools_root.join("claude-code");
            let pkg = dir
                .join("node_modules")
                .join("@anthropic-ai")
                .join("claude-code")
                .join("package.json");
            let host_pkg = dir.join("package.json");
            if pkg.is_file() || host_pkg.is_file() {
                let ver = read_json_version_field(&pkg)
                    .or_else(|| read_tako_cli_recorded_version(paths, "claude-code"));
                return (true, "tako-cli".to_string(), Some(dir), ver);
            }
            if let Some(bin) = find_cli_binary(paths, &["claude"]) {
                let ver = probe_cli_version(paths, &bin);
                return (true, "system".to_string(), Some(bin), ver);
            }
            (false, "none".to_string(), None, None)
        }
        CliToolId::CodexCli => {
            let dir = tools_root.join("codex");
            let pkg = dir
                .join("node_modules")
                .join("@openai")
                .join("codex")
                .join("package.json");
            let host_pkg = dir.join("package.json");
            if pkg.is_file() || host_pkg.is_file() {
                let ver = read_json_version_field(&pkg)
                    .or_else(|| read_tako_cli_recorded_version(paths, "codex"));
                return (true, "tako-cli".to_string(), Some(dir), ver);
            }
            if let Some(bin) = find_cli_binary(paths, &["codex"]) {
                let ver = probe_cli_version(paths, &bin);
                return (true, "system".to_string(), Some(bin), ver);
            }
            (false, "none".to_string(), None, None)
        }
        CliToolId::AgyCli => {
            if let Some(bin) = find_cli_binary(paths, &["agy"]) {
                let recorded = read_tako_cli_recorded_version(paths, "agy");
                let ver = recorded.or_else(|| probe_cli_version(paths, &bin));
                let src = if paths.tako_dir.join("agy").exists()
                    || paths.tako_dir.join("agy-update-check.json").exists()
                {
                    "tako-cli"
                } else {
                    "system"
                };
                return (true, src.to_string(), Some(bin), ver);
            }
            (false, "none".to_string(), None, None)
        }
        CliToolId::Traex => {
            if let Some(bin) = find_cli_binary(paths, &["traex", "traecli"]) {
                let cur_ver = fs::read_to_string(
                    paths
                        .home
                        .join(".local")
                        .join("share")
                        .join("traecli")
                        .join("current_version"),
                )
                .ok()
                .map(|s| s.trim().trim_start_matches('v').to_string())
                .filter(|s| !s.is_empty());
                let ver = cur_ver.or_else(|| probe_cli_version(paths, &bin));
                return (true, "system".to_string(), Some(bin), ver);
            }
            (false, "none".to_string(), None, None)
        }
        CliToolId::PiCli => {
            let dir = tools_root.join("pi");
            let pkg = dir
                .join("node_modules")
                .join("@earendil-works")
                .join("pi-coding-agent")
                .join("package.json");
            let host_pkg = dir.join("package.json");
            if pkg.is_file() || host_pkg.is_file() {
                let ver = read_json_version_field(&pkg)
                    .or_else(|| read_tako_cli_recorded_version(paths, "pi"));
                return (true, "tako-cli".to_string(), Some(dir), ver);
            }
            if let Some(bin) = find_cli_binary(paths, &["pi"]) {
                let ver = probe_cli_version(paths, &bin);
                return (true, "system".to_string(), Some(bin), ver);
            }
            (false, "none".to_string(), None, None)
        }
        CliToolId::GrokCli => {
            let dir = tools_root.join("grok");
            let bin_dir = dir.join("bin");
            if bin_dir.is_dir()
                && fs::read_dir(&bin_dir)
                    .ok()
                    .and_then(|mut it| it.next())
                    .is_some()
            {
                let ver = read_tako_cli_recorded_version(paths, "grok");
                return (true, "tako-cli".to_string(), Some(bin_dir), ver);
            }
            if let Some(bin) = find_cli_binary(paths, &["grok"]) {
                let ver = probe_cli_version(paths, &bin);
                return (true, "system".to_string(), Some(bin), ver);
            }
            (false, "none".to_string(), None, None)
        }
    }
}

fn build_traex_preview(mode: AppMode, model: &str, effort: &str) -> String {
    match mode {
        AppMode::Official => [
            "# ~/.trae/traecli.toml (官方 TRAE 原版)",
            &format!("model = \"{model}\""),
            "model_provider = \"trae\"",
            &format!("model_reasoning_effort = \"{effort}\""),
        ]
        .join("\n"),
        AppMode::Fusion => [
            "# ~/.trae/traecli.toml (保留官方默认配置不动)",
            "model_provider = \"trae\"",
            "",
            "# ~/.trae/tako.traecli.toml (独立 Profile · 运行 traex -p tako)",
            &format!("model = \"{model}\""),
            "model_provider = \"tako\"",
            &format!("model_reasoning_effort = \"{effort}\""),
            "",
            "[model_providers.tako]",
            "name = \"Tako\"",
            &format!("base_url = \"{}\"", traex_local_base_url()),
            "wire_api = \"responses\"",
        ]
        .join("\n"),
        AppMode::Tako => [
            "# ~/.trae/traecli.toml (全托管模式 · 直接运行 traex)",
            &format!("model = \"{model}\""),
            "model_provider = \"tako\"",
            &format!("model_reasoning_effort = \"{effort}\""),
            "",
            "[model_providers.tako]",
            "name = \"Tako\"",
            &format!("base_url = \"{}\"", traex_local_base_url()),
            "wire_api = \"responses\"",
        ]
        .join("\n"),
    }
}

fn build_claude_cli_preview(mode: AppMode, model: &str, launch_cmd: &str, uses_tako_cli: bool) -> String {
    if uses_tako_cli && mode != AppMode::Official {
        return [
            "# 通过 Tako CLI 快捷启动（自动注入会话级环境变量与 1M 协议，不污染全局）",
            &format!("$ {launch_cmd}"),
            "",
            "// ~/.claude/settings.json（同时兼容直接运行 claude）",
            "{",
            "  \"env\": {",
            &format!("    \"ANTHROPIC_BASE_URL\": \"{}\"," , claude_code_proxy_base_url()),
            &format!("    \"ANTHROPIC_AUTH_TOKEN\": \"{CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN}\","),
            &format!("    \"ANTHROPIC_MODEL\": \"{model}\""),
            "  }",
            "}",
        ]
        .join("\n");
    }
    match mode {
        AppMode::Official => [
            "// ~/.claude/settings.json (官方原版直连)",
            "{",
            "  \"env\": {} // Tako 本地网关环境变量已移除",
            "}",
        ]
        .join("\n"),
        AppMode::Tako | AppMode::Fusion => [
            "// ~/.claude/settings.json (直连 Tako 本地网关 · 不含明文密钥)",
            "{",
            "  \"env\": {",
            &format!("    \"ANTHROPIC_BASE_URL\": \"{}\"," , claude_code_proxy_base_url()),
            &format!("    \"ANTHROPIC_AUTH_TOKEN\": \"{CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN}\","),
            &format!("    \"ANTHROPIC_MODEL\": \"{model}\""),
            "  }",
            "}",
        ]
        .join("\n"),
    }
}

fn build_tako_cli_tool_preview(
    tool_id: CliToolId,
    mode: AppMode,
    model: &str,
    launch_cmd: &str,
    install_cmd: &str,
) -> String {
    let client_id = tool_id.tako_client_id().unwrap_or(tool_id.binary_name());
    if mode == AppMode::Official {
        return format!(
            "# 官方原版模式（直接调用系统 `{}`，使用官方登录态）\n$ {launch_cmd}",
            tool_id.binary_name()
        );
    }
    [
        "# Tako CLI 托管模式（凭证与服务商读取 ~/.tako/config.json）",
        &format!("# 默认模型: {model}"),
        &format!("$ {launch_cmd}"),
        "",
        &format!("# 一键安装 / 升级最新版 {client_id}:"),
        &format!("$ {install_cmd}"),
    ]
    .join("\n")
}

fn build_launch_command(
    tool_id: CliToolId,
    mode: AppMode,
    model: &str,
    skip_permissions: bool,
    tako_cli_installed: bool,
) -> String {
    let clean_model = sanitize_model_id(model);
    if tool_id == CliToolId::Traex {
        return match mode {
            AppMode::Fusion => "traex -p tako".to_string(),
            AppMode::Tako | AppMode::Official => "traex".to_string(),
        };
    }

    if mode == AppMode::Official {
        let mut parts = vec![tool_id.binary_name().to_string()];
        if skip_permissions {
            if let Some((flag, _)) = tool_id.skip_permissions_flag() {
                parts.push(flag.to_string());
            }
        }
        return parts.join(" ");
    }

    if tako_cli_installed {
        if let Some(shortcut) = tool_id.tako_shortcut_flag() {
            let mut parts = vec!["tako".to_string(), shortcut.to_string()];
            if tool_id == CliToolId::PiCli {
                parts.push("--provider".to_string());
                parts.push("tako".to_string());
            }
            if !clean_model.is_empty() {
                parts.push("--model".to_string());
                parts.push(clean_model);
            }
            if skip_permissions {
                if let Some((flag, _)) = tool_id.skip_permissions_flag() {
                    parts.push(flag.to_string());
                }
            }
            return parts.join(" ");
        }
    }

    // Fallback when Tako CLI is not installed yet
    let mut parts = vec![tool_id.binary_name().to_string()];
    if !clean_model.is_empty() && matches!(tool_id, CliToolId::ClaudeCli | CliToolId::CodexCli | CliToolId::AgyCli) {
        parts.push("--model".to_string());
        parts.push(clean_model);
    }
    if skip_permissions {
        if let Some((flag, _)) = tool_id.skip_permissions_flag() {
            parts.push(flag.to_string());
        }
    }
    parts.join(" ")
}

fn detect_terminals(paths: &AppPaths) -> Vec<TerminalOption> {
    #[cfg(target_os = "macos")]
    {
        let app_exists = |app_name: &str| -> bool {
            if paths.is_test {
                return app_name == "Terminal.app";
            }
            let sys = Path::new("/Applications").join(app_name);
            let sys_util = Path::new("/System/Applications/Utilities").join(app_name);
            let user = paths.home.join("Applications").join(app_name);
            sys.exists() || sys_util.exists() || user.exists()
        };

        vec![
            TerminalOption {
                id: "iterm2".to_string(),
                name: "iTerm2".to_string(),
                subtitle: "AppleScript 自动新建窗口并执行命令".to_string(),
                installed: app_exists("iTerm.app"),
                launch_method: "applescript".to_string(),
            },
            TerminalOption {
                id: "ghostty".to_string(),
                name: "Ghostty".to_string(),
                subtitle: "新建交互式终端并自动执行命令".to_string(),
                installed: app_exists("Ghostty.app"),
                launch_method: "direct-exec".to_string(),
            },
            TerminalOption {
                id: "terminal-app".to_string(),
                name: "Terminal.app".to_string(),
                subtitle: "macOS 系统自带终端 · 开箱即用".to_string(),
                installed: true,
                launch_method: "applescript".to_string(),
            },
            TerminalOption {
                id: "warp".to_string(),
                name: "Warp".to_string(),
                subtitle: "打开目标目录（已自动复制启动命令）".to_string(),
                installed: app_exists("Warp.app"),
                launch_method: "open-dir".to_string(),
            },
            TerminalOption {
                id: "trae-cn-term".to_string(),
                name: "Trae CN 内置终端".to_string(),
                subtitle: "在 Trae CN 打开目录（配合集成终端）".to_string(),
                installed: app_exists("Trae CN.app") || app_exists("TRAE CN.app"),
                launch_method: "open-dir".to_string(),
            },
        ]
    }

    #[cfg(target_os = "windows")]
    {
        let has_wt = !paths.is_test && find_cli_binary(paths, &["wt"]).is_some();
        vec![
            TerminalOption {
                id: "wt".to_string(),
                name: "Windows Terminal".to_string(),
                subtitle: "wt 新建标签页并自动运行".to_string(),
                installed: has_wt,
                launch_method: "direct-exec".to_string(),
            },
            TerminalOption {
                id: "powershell".to_string(),
                name: "PowerShell".to_string(),
                subtitle: "Windows 系统终端 · 开箱即用".to_string(),
                installed: true,
                launch_method: "direct-exec".to_string(),
            },
        ]
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = paths;
        vec![TerminalOption {
            id: "sh".to_string(),
            name: "系统终端".to_string(),
            subtitle: "默认 Shell 终端".to_string(),
            installed: true,
            launch_method: "direct-exec".to_string(),
        }]
    }
}

pub fn get_cli_tools_snapshot_for_paths(paths: &AppPaths) -> CliToolsSnapshot {
    let state = read_switch_state(paths);
    let tako_cli = detect_tako_cli_engine(paths);
    let terminals = detect_terminals(paths);

    let preferred = state.preferred_terminal.as_deref();
    let recommended_terminal_id = preferred
        .and_then(|id| terminals.iter().find(|t| t.id == id && t.installed))
        .map(|t| t.id.clone())
        .or_else(|| {
            terminals
                .iter()
                .find(|t| t.installed)
                .map(|t| t.id.clone())
        })
        .unwrap_or_else(|| "terminal-app".to_string());

    let default_work_dir = state
        .cli_work_dir
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| paths.home.to_string_lossy().to_string());

    let mut tools = Vec::with_capacity(CliToolId::all().len());

    for &tool_id in CliToolId::all() {
        let pref = state
            .cli_tool_prefs
            .get(tool_id.as_str())
            .cloned()
            .unwrap_or_default();
        let (installed, install_source, bin_path, version) =
            detect_tako_managed_client(paths, tool_id);

        let skip_info = tool_id.skip_permissions_flag();
        let supports_skip_permissions = skip_info.is_some();
        let skip_permissions_label = skip_info.map(|(_, label)| label.to_string());

        if tool_id == CliToolId::Traex {
            let mode = read_traex_mode(paths);
            let (model, effort) = read_traex_model_and_effort(paths, mode);
            let cfg_path = match mode {
                AppMode::Fusion => traex_tako_profile_path(paths),
                AppMode::Tako | AppMode::Official => traex_base_config_path(paths),
            };
            let launch_command = build_launch_command(tool_id, mode, &model, false, tako_cli.installed);
            let has_backup = read_backup(paths, "traex", "traecli.toml").is_some();
            tools.push(CliToolSnapshot {
                id: tool_id,
                name: tool_id.display_name().to_string(),
                subtitle: tool_id.subtitle().to_string(),
                binary: tool_id.binary_name().to_string(),
                tako_client_id: None,
                managed_by_tako_cli: false,
                can_one_click_install: false,
                install_source,
                installed,
                binary_path: bin_path.map(|p| p.to_string_lossy().to_string()),
                version,
                mode,
                supported_modes: vec![AppMode::Fusion, AppMode::Tako, AppMode::Official],
                config_path: cfg_path.to_string_lossy().to_string(),
                model: model.clone(),
                effort: effort.clone(),
                skip_permissions: false,
                supports_effort: true,
                supports_skip_permissions: false,
                skip_permissions_label: None,
                launch_command,
                secondary_launch_command: None,
                secondary_launch_label: None,
                install_command: "curl -fsSL https://lf-cdn.trae.com.cn/obj/trae-com-cn/traecli/install.sh | bash".to_string(),
                config_preview: build_traex_preview(mode, &model, &effort),
                has_backup,
                notes: vec![
                    "融合模式使用独立 Profile（~/.trae/tako.traecli.toml），完全保留官方默认配置".to_string(),
                    format!("所有请求通过本地网关 {} 自动注入当前 Tako 密钥", gateway_route_url("/v1")),
                ],
            });
            continue;
        }

        if tool_id == CliToolId::ClaudeCli {
            let file_mode = read_claude_cli_mode(paths);
            // Disk is the source of truth once settings.json exists: if CC Switch
            // switched the provider away from Tako, a stale pref.mode must not keep
            // the UI showing Tako.
            let settings_exists = claude_cli_settings_path(paths).exists();
            let mode = if file_mode == AppMode::Tako
                || (!settings_exists
                    && tako_cli.installed
                    && installed
                    && pref.mode != Some(AppMode::Official))
            {
                AppMode::Tako
            } else {
                file_mode
            };
            let model = pref
                .model
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| read_claude_cli_model(paths))
                .unwrap_or_else(|| tool_id.default_model().to_string());
            let launch_command = build_launch_command(
                tool_id,
                mode,
                &model,
                pref.skip_permissions,
                tako_cli.installed,
            );
            let install_command = "tako install claude-code latest".to_string();
            let has_backup = read_backup(paths, "claude-cli", "settings.json").is_some();
            tools.push(CliToolSnapshot {
                id: tool_id,
                name: tool_id.display_name().to_string(),
                subtitle: tool_id.subtitle().to_string(),
                binary: tool_id.binary_name().to_string(),
                tako_client_id: Some("claude-code".to_string()),
                managed_by_tako_cli: true,
                can_one_click_install: true,
                install_source,
                installed,
                binary_path: bin_path.map(|p| p.to_string_lossy().to_string()),
                version,
                mode,
                supported_modes: vec![AppMode::Tako, AppMode::Official],
                config_path: if tako_cli.installed {
                    tako_cli_config_path(paths).to_string_lossy().to_string()
                } else {
                    claude_cli_settings_path(paths).to_string_lossy().to_string()
                },
                model: model.clone(),
                effort: "high".to_string(),
                skip_permissions: pref.skip_permissions,
                supports_effort: false,
                supports_skip_permissions,
                skip_permissions_label,
                launch_command: launch_command.clone(),
                secondary_launch_command: None,
                secondary_launch_label: None,
                install_command,
                config_preview: build_claude_cli_preview(
                    mode,
                    &model,
                    &launch_command,
                    tako_cli.installed,
                ),
                has_backup,
                notes: {
                    let mut notes = vec![
                        "优先通过 Tako CLI（tako --claude）隔离安装与运行，按会话透传模型且自动启用 1M 协议".to_string(),
                        "同时兼容写入 ~/.claude/settings.json 本地网关，在任意终端直接运行 claude 也可生效".to_string(),
                    ];
                    if crate::config::detect_cc_switch_coexistence(paths) {
                        notes.push("检测到本机 CC Switch：Tako 接管前会快照原有环境变量，切回官方时自动还原，不覆盖 CC Switch 的成品号配置".to_string());
                    }
                    notes
                },
            });
            continue;
        }

        // Tako-CLI managed tools: CodexCli, AgyCli, PiCli, GrokCli
        let tako_client_id = tool_id.tako_client_id().unwrap_or(tool_id.binary_name());
        let mode = pref.mode.unwrap_or(if tako_cli.installed {
            AppMode::Tako
        } else {
            AppMode::Official
        });
        let model = pref
            .model
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| tool_id.default_model().to_string());
        let launch_command = build_launch_command(
            tool_id,
            mode,
            &model,
            pref.skip_permissions,
            tako_cli.installed,
        );
        let install_command = if tool_id == CliToolId::AgyCli && installed {
            "tako update agy".to_string()
        } else {
            format!("tako install {tako_client_id} latest")
        };
        let (secondary_launch_command, secondary_launch_label) = if tool_id == CliToolId::PiCli {
            (
                Some("tako --pi-web".to_string()),
                Some("打开 Pi Web".to_string()),
            )
        } else {
            (None, None)
        };
        let notes = match tool_id {
            CliToolId::CodexCli => vec![
                "通过 Tako CLI 独立安装于 ~/.tako/tools/codex，与系统全局包完全隔离".to_string(),
                "支持在详情页直接点选任意模型，启动时自动通过 tako --codex --model 注入".to_string(),
            ],
            CliToolId::AgyCli => vec![
                "通过 Tako 托管渠道一键安装与更新（tako install agy / tako update agy）".to_string(),
                "启动时自动注入 Tako MCP 与状态栏配置，首选 Gemini 4 系列模型".to_string(),
            ],
            CliToolId::PiCli => vec![
                "轻量级多模型编码 Agent，除终端外还支持一键启动浏览器版 Pi Web".to_string(),
                "通过 Tako CLI 隔离安装于 ~/.tako/tools/pi，免手动配置 Node/Provider".to_string(),
            ],
            CliToolId::GrokCli => vec![
                "通过 Tako CLI 自动映射 Grok / 第三方模型为 tako/<slug> 协议启动".to_string(),
                "支持一键开启自动批准（--always-approve）提升迭代速度".to_string(),
            ],
            _ => Vec::new(),
        };

        tools.push(CliToolSnapshot {
            id: tool_id,
            name: tool_id.display_name().to_string(),
            subtitle: tool_id.subtitle().to_string(),
            binary: tool_id.binary_name().to_string(),
            tako_client_id: Some(tako_client_id.to_string()),
            managed_by_tako_cli: true,
            can_one_click_install: true,
            install_source,
            installed,
            binary_path: bin_path.map(|p| p.to_string_lossy().to_string()),
            version,
            mode,
            supported_modes: vec![AppMode::Tako, AppMode::Official],
            config_path: tako_cli_config_path(paths).to_string_lossy().to_string(),
            model: model.clone(),
            effort: pref.effort.unwrap_or_else(|| "high".to_string()),
            skip_permissions: pref.skip_permissions,
            supports_effort: false,
            supports_skip_permissions,
            skip_permissions_label,
            launch_command: launch_command.clone(),
            secondary_launch_command,
            secondary_launch_label,
            install_command: install_command.clone(),
            config_preview: build_tako_cli_tool_preview(
                tool_id,
                mode,
                &model,
                &launch_command,
                &install_command,
            ),
            has_backup: false,
            notes,
        });
    }

    CliToolsSnapshot {
        tako_cli,
        tools,
        terminals,
        recommended_terminal_id,
        default_work_dir,
        local_gateway_healthy: !paths.is_test && is_proxy_healthy(active_gateway_port()),
        local_gateway_url: local_gateway_url(),
    }
}

pub fn set_cli_tool_mode_for_paths(
    paths: &AppPaths,
    tool_id: CliToolId,
    mode: AppMode,
) -> Result<CliActionOutcome, String> {
    if mode != AppMode::Official && read_main_api_key(paths).is_none() {
        return Err("请先登录 Tako 账号，再切换 CLI 工具至 Tako 通道".to_string());
    }

    match tool_id {
        CliToolId::Traex => {
            let current_mode = read_traex_mode(paths);
            let (model, effort) = read_traex_model_and_effort(paths, current_mode);
            let effective_model = if model.is_empty() || model.starts_with("GPT-5") {
                DEFAULT_TRAEX_MODEL.to_string()
            } else {
                model
            };
            let base_path = traex_base_config_path(paths);
            let profile_path = traex_tako_profile_path(paths);

            match mode {
                AppMode::Fusion => {
                    if !paths.is_test {
                        ensure_gateway_service(paths)?;
                    }
                    restore_traex_base_from_backup(paths)?;
                    let mut pdoc =
                        read_toml_doc(&profile_path).unwrap_or_else(|_| DocumentMut::new());
                    write_tako_provider_into_doc(&mut pdoc, &effective_model, &effort);
                    write_atomic(&profile_path, pdoc.to_string().as_bytes(), false)?;
                }
                AppMode::Tako => {
                    if !paths.is_test {
                        ensure_gateway_service(paths)?;
                    }
                    if base_path.exists() {
                        backup_file_once(paths, "traex", "traecli.toml", &base_path)?;
                    }
                    let mut doc = read_toml_doc(&base_path)?;
                    write_tako_provider_into_doc(&mut doc, &effective_model, &effort);
                    write_atomic(&base_path, doc.to_string().as_bytes(), false)?;
                    if profile_path.exists() {
                        let _ = fs::remove_file(&profile_path);
                    }
                }
                AppMode::Official => {
                    if profile_path.exists() {
                        let _ = fs::remove_file(&profile_path);
                    }
                    restore_traex_base_from_backup(paths)?;
                    if !paths.is_test {
                        let _ = stop_gateway_service_if_unused(paths);
                    }
                }
            }

            let label = match mode {
                AppMode::Fusion => "融合 Profile（运行 traex -p tako）",
                AppMode::Tako => "Tako 全托管（直接运行 traex）",
                AppMode::Official => "官方原版直连",
            };
            Ok(CliActionOutcome {
                tool_id: Some(tool_id),
                message: format!("TraeX CLI 已切换为 {label}"),
                snapshot: get_cli_tools_snapshot_for_paths(paths),
                before_version: None,
                after_version: None,
                source_switch_hint: None,
            })
        }
        CliToolId::ClaudeCli => {
            if mode == AppMode::Fusion {
                return Err("Claude Code CLI 仅支持 Tako 托管与官方原版两种模式".to_string());
            }
            let settings_path = claude_cli_settings_path(paths);
            let mut state = read_switch_state(paths);
            let pref = state
                .cli_tool_prefs
                .entry(tool_id.as_str().to_string())
                .or_default();
            pref.mode = Some(mode);
            let preferred_model = pref
                .model
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| read_claude_cli_model(paths))
                .unwrap_or_else(|| tool_id.default_model_for_paths(paths));
            save_switch_state(paths, &state)?;

            match mode {
                AppMode::Tako => {
                    if !paths.is_test {
                        ensure_gateway_service(paths)?;
                    }
                    if find_tako_cli_binary(paths).is_some() {
                        let _ = sync_tako_cli_auth_for_paths(paths);
                    }
                    if settings_path.exists() {
                        backup_file_once(paths, "claude-cli", "settings.json", &settings_path)?;
                    }
                    let mut root = read_json_object_or_empty(&settings_path)?;
                    // Snapshot the pre-takeover env values (CC Switch / user
                    // provider) before overwriting them so Official can restore.
                    let mut written = Map::new();
                    written.insert(
                        "ANTHROPIC_BASE_URL".to_string(),
                        Value::String(claude_code_proxy_base_url()),
                    );
                    written.insert(
                        "ANTHROPIC_AUTH_TOKEN".to_string(),
                        Value::String(CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN.to_string()),
                    );
                    written.insert(
                        "ANTHROPIC_MODEL".to_string(),
                        Value::String(preferred_model.clone()),
                    );
                    capture_claude_cli_env_snapshot(
                        paths,
                        root.get("env").and_then(Value::as_object),
                        &written,
                    )?;
                    let env_val = root
                        .entry("env".to_string())
                        .or_insert_with(|| Value::Object(Map::new()));
                    if !env_val.is_object() {
                        *env_val = Value::Object(Map::new());
                    }
                    if let Some(env) = env_val.as_object_mut() {
                        env.insert(
                            "ANTHROPIC_BASE_URL".to_string(),
                            Value::String(claude_code_proxy_base_url()),
                        );
                        env.insert(
                            "ANTHROPIC_AUTH_TOKEN".to_string(),
                            Value::String(CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN.to_string()),
                        );
                        env.insert(
                            "ANTHROPIC_MODEL".to_string(),
                            Value::String(preferred_model),
                        );
                        // Claude Code rejects ANTHROPIC_API_KEY together with
                        // ANTHROPIC_AUTH_TOKEN; stash and remove it while Tako owns
                        // the provider (restored on Official).
                        env.remove("ANTHROPIC_API_KEY");
                    }
                    let bytes = serde_json::to_vec_pretty(&Value::Object(root))
                        .map_err(|e| format!("序列化 {} 失败: {e}", settings_path.display()))?;
                    write_atomic(&settings_path, &bytes, false)?;

                    let mcp_cfg_path = paths.home.join(".claude.json");
                    let _ = merge_tako_mcp_server(&mcp_cfg_path, paths, true);
                    let _ = ClaudeAdapter::set_claude_code_mcp_permissions(paths, true);
                    let _ = ClaudeAdapter::sync_claude_code_permission_mode(paths, true);
                    let _ = ClaudeAdapter::ensure_tako_profile_up_to_date(paths);
                }
                AppMode::Official => {
                    if settings_path.exists() {
                        let mut root = read_json_object_or_empty(&settings_path)?;
                        let changed = restore_claude_cli_env_snapshot(paths, &mut root)?;
                        if changed {
                            let bytes = serde_json::to_vec_pretty(&Value::Object(root))
                                .map_err(|e| {
                                    format!("序列化 {} 失败: {e}", settings_path.display())
                                })?;
                            write_atomic(&settings_path, &bytes, false)?;
                        }
                    }
                    clear_claude_cli_env_snapshot(paths);
                    // Keep managing the CLI default permission mode only while Claude Desktop
                    // is still Tako-managed; otherwise strip Tako-owned values.
                    let desktop_managed =
                        ClaudeAdapter.read_mode(paths) == AppMode::Tako;
                    let _ = ClaudeAdapter::sync_claude_code_permission_mode(paths, desktop_managed);
                    if !paths.is_test {
                        let _ = stop_gateway_service_if_unused(paths);
                    }
                }
                AppMode::Fusion => unreachable!(),
            }

            let label = if mode == AppMode::Tako {
                "Tako 托管"
            } else {
                "官方原版直连"
            };
            Ok(CliActionOutcome {
                tool_id: Some(tool_id),
                message: format!("Claude Code CLI 已切换为 {label}"),
                snapshot: get_cli_tools_snapshot_for_paths(paths),
                before_version: None,
                after_version: None,
                source_switch_hint: None,
            })
        }
        CliToolId::CodexCli | CliToolId::AgyCli | CliToolId::PiCli | CliToolId::GrokCli => {
            if mode == AppMode::Fusion {
                return Err(format!(
                    "{} 仅支持 Tako 托管与官方原版两种模式",
                    tool_id.display_name()
                ));
            }
            let mut state = read_switch_state(paths);
            let pref = state
                .cli_tool_prefs
                .entry(tool_id.as_str().to_string())
                .or_default();
            pref.mode = Some(mode);
            save_switch_state(paths, &state)?;

            if mode == AppMode::Tako && find_tako_cli_binary(paths).is_some() {
                let _ = sync_tako_cli_auth_for_paths(paths);
            }

            let label = if mode == AppMode::Tako {
                "Tako CLI 托管"
            } else {
                "官方原版"
            };
            Ok(CliActionOutcome {
                tool_id: Some(tool_id),
                message: format!("{} 已切换为 {label}", tool_id.display_name()),
                snapshot: get_cli_tools_snapshot_for_paths(paths),
                before_version: None,
                after_version: None,
                source_switch_hint: None,
            })
        }
    }
}

pub fn update_cli_tool_config_for_paths(
    paths: &AppPaths,
    tool_id: CliToolId,
    model: Option<String>,
    effort: Option<String>,
    skip_permissions: Option<bool>,
) -> Result<CliActionOutcome, String> {
    let clean_model = model
        .map(|m| sanitize_model_id(&m))
        .filter(|m| !m.is_empty());

    match tool_id {
        CliToolId::Traex => {
            let mode = read_traex_mode(paths);
            let (cur_model, cur_effort) = read_traex_model_and_effort(paths, mode);
            let next_model = clean_model.unwrap_or(cur_model);
            let next_effort = effort
                .map(|e| e.trim().to_string())
                .filter(|e| !e.is_empty())
                .unwrap_or(cur_effort);

            let target = match mode {
                AppMode::Fusion => traex_tako_profile_path(paths),
                AppMode::Tako | AppMode::Official => traex_base_config_path(paths),
            };
            if mode == AppMode::Official && target.exists() {
                backup_file_once(paths, "traex", "traecli.toml", &target)?;
            }
            let mut doc = read_toml_doc(&target)?;
            if mode == AppMode::Official {
                doc["model"] = toml_edit::value(next_model.as_str());
                doc["model_reasoning_effort"] = toml_edit::value(next_effort.as_str());
            } else {
                write_tako_provider_into_doc(&mut doc, &next_model, &next_effort);
            }
            write_atomic(&target, doc.to_string().as_bytes(), false)?;

            let mut state = read_switch_state(paths);
            let pref = state
                .cli_tool_prefs
                .entry(tool_id.as_str().to_string())
                .or_default();
            pref.model = Some(next_model.clone());
            pref.effort = Some(next_effort.clone());
            save_switch_state(paths, &state)?;

            Ok(CliActionOutcome {
                tool_id: Some(tool_id),
                message: format!("TraeX CLI 配置已更新（{next_model} · {next_effort}）"),
                snapshot: get_cli_tools_snapshot_for_paths(paths),
                before_version: None,
                after_version: None,
                source_switch_hint: None,
            })
        }
        CliToolId::ClaudeCli => {
            let mut state = read_switch_state(paths);
            let pref = state
                .cli_tool_prefs
                .entry(tool_id.as_str().to_string())
                .or_default();
            let next_model = clean_model
                .or_else(|| pref.model.clone())
                .or_else(|| read_claude_cli_model(paths))
                .unwrap_or_else(|| tool_id.default_model_for_paths(paths));
            pref.model = Some(next_model.clone());
            if let Some(skip) = skip_permissions {
                pref.skip_permissions = skip;
            }
            save_switch_state(paths, &state)?;

            let settings_path = claude_cli_settings_path(paths);
            // Only edit `~/.claude/settings.json` while the CLI is actually
            // Tako-managed. In Official mode that file belongs to the user or a
            // third-party switcher such as CC Switch — writing ANTHROPIC_MODEL
            // there would silently hijack their active provider.
            if read_claude_cli_mode(paths) == AppMode::Tako {
                if settings_path.exists() {
                    backup_file_once(paths, "claude-cli", "settings.json", &settings_path)?;
                }
                let mut root = read_json_object_or_empty(&settings_path)?;
                let env_val = root
                    .entry("env".to_string())
                    .or_insert_with(|| Value::Object(Map::new()));
                if !env_val.is_object() {
                    *env_val = Value::Object(Map::new());
                }
                if let Some(env) = env_val.as_object_mut() {
                    env.insert("ANTHROPIC_MODEL".to_string(), Value::String(next_model.clone()));
                }
                let bytes = serde_json::to_vec_pretty(&Value::Object(root))
                    .map_err(|e| format!("序列化 {} 失败: {e}", settings_path.display()))?;
                write_atomic(&settings_path, &bytes, false)?;
                // Keep the snapshot's Tako-written model in sync while preserving
                // the original pre-takeover value for restore.
                if let Some(mut snapshot) = read_claude_cli_env_snapshot(paths) {
                    snapshot.written.insert(
                        "ANTHROPIC_MODEL".to_string(),
                        Value::String(next_model.clone()),
                    );
                    write_claude_cli_env_snapshot(paths, &snapshot)?;
                }
            }

            Ok(CliActionOutcome {
                tool_id: Some(tool_id),
                message: format!("Claude Code CLI 默认模型已更新为 {next_model}"),
                snapshot: get_cli_tools_snapshot_for_paths(paths),
                before_version: None,
                after_version: None,
                source_switch_hint: None,
            })
        }
        CliToolId::CodexCli | CliToolId::AgyCli | CliToolId::PiCli | CliToolId::GrokCli => {
            let mut state = read_switch_state(paths);
            let pref = state
                .cli_tool_prefs
                .entry(tool_id.as_str().to_string())
                .or_default();
            if let Some(m) = clean_model {
                pref.model = Some(m);
            }
            if let Some(e) = effort.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                pref.effort = Some(e);
            }
            if let Some(skip) = skip_permissions {
                pref.skip_permissions = skip;
            }
            let effective_model = pref
                .model
                .clone()
                .unwrap_or_else(|| tool_id.default_model().to_string());
            save_switch_state(paths, &state)?;

            Ok(CliActionOutcome {
                tool_id: Some(tool_id),
                message: format!("{} 配置已更新（{}）", tool_id.display_name(), effective_model),
                snapshot: get_cli_tools_snapshot_for_paths(paths),
                before_version: None,
                after_version: None,
                source_switch_hint: None,
            })
        }
    }
}

pub fn install_or_update_tako_cli_for_paths(paths: &AppPaths) -> Result<CliActionOutcome, String> {
    if paths.is_test {
        return Ok(CliActionOutcome {
            tool_id: None,
            message: "Tako CLI 已就绪（测试模式）".to_string(),
            snapshot: get_cli_tools_snapshot_for_paths(paths),
            before_version: None,
            after_version: None,
            source_switch_hint: None,
        });
    }

    let existing = find_tako_cli_binary(paths);
    let output = if let Some(tako_bin) = existing {
        let mut cmd = Command::new(&tako_bin);
        cmd.arg("update");
        crate::win_quiet::quiet(cmd)
            .output()
            .map_err(|e| format!("执行 tako update 失败: {e}"))?
    } else {
        #[cfg(not(target_os = "windows"))]
        {
            Command::new("/bin/bash")
                .args(["-lc", TAKO_CLI_INSTALL_CMD])
                .output()
                .map_err(|e| format!("安装 Tako CLI 失败: {e}"))?
        }
        #[cfg(target_os = "windows")]
        {
            { let mut cmd = Command::new("powershell"); cmd.args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-WindowStyle",
                    "Hidden",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    TAKO_CLI_INSTALL_CMD,
                ]); crate::win_quiet::quiet(cmd) }
                .output()
                .map_err(|e| format!("安装 Tako CLI 失败: {e}"))?
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.trim().to_string()
        };
        let brief: String = detail.chars().take(280).collect();
        return Err(format!("Tako CLI 安装/更新失败: {brief}"));
    }

    if read_main_api_key(paths).is_some() {
        let _ = sync_tako_cli_auth_for_paths(paths);
    }

    let snap = get_cli_tools_snapshot_for_paths(paths);
    let ver_suffix = snap
        .tako_cli
        .version
        .as_deref()
        .map(|v| format!("（v{v}）"))
        .unwrap_or_default();
    Ok(CliActionOutcome {
        tool_id: None,
        message: format!("Tako CLI 已就绪{ver_suffix}"),
        snapshot: snap,
        before_version: None,
        after_version: None,
        source_switch_hint: None,
    })
}

pub fn install_or_update_cli_tool_for_paths(
    paths: &AppPaths,
    tool_id: CliToolId,
) -> Result<CliActionOutcome, String> {
    let Some(tako_client_id) = tool_id.tako_client_id() else {
        return Err(
            "TraeX CLI 暂不通过 Tako CLI 安装，请点击「复制安装命令」在终端中安装 TraeX CLI"
                .to_string(),
        );
    };

    if paths.is_test {
        return Ok(CliActionOutcome {
            tool_id: Some(tool_id),
            message: format!("{} 已就绪（测试模式）", tool_id.display_name()),
            snapshot: get_cli_tools_snapshot_for_paths(paths),
            before_version: None,
            after_version: detect_tako_managed_client(paths, tool_id).3,
            source_switch_hint: None,
        });
    }

    // Ensure Tako CLI is installed first
    if find_tako_cli_binary(paths).is_none() {
        install_or_update_tako_cli_for_paths(paths)?;
    }
    let tako_bin = find_tako_cli_binary(paths)
        .ok_or_else(|| "安装 Tako CLI 后未找到可执行文件 ~/.tako/bin/tako".to_string())?;

    // Sync Tako Switch active API key into ~/.tako/config.json if logged in
    if read_main_api_key(paths).is_some() {
        let _ = sync_tako_cli_auth_for_paths(paths);
    }

    let (was_installed, install_source_before, _, before_version) =
        detect_tako_managed_client(paths, tool_id);
    let output = if tool_id == CliToolId::AgyCli && was_installed {
        let upd = crate::win_quiet::quiet(Command::new(&tako_bin))
            .args(["update", "agy"])
            .output()
            .map_err(|e| format!("更新 Antigravity CLI 失败: {e}"))?;
        if upd.status.success() {
            upd
        } else {
            crate::win_quiet::quiet(Command::new(&tako_bin))
                .args(["install", "agy", "latest"])
                .output()
                .map_err(|e| format!("安装 Antigravity CLI 失败: {e}"))?
        }
    } else {
        crate::win_quiet::quiet(Command::new(&tako_bin))
            .args(["install", tako_client_id, "latest"])
            .output()
            .map_err(|e| format!("通过 Tako CLI 安装 {} 失败: {e}", tool_id.display_name()))?
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.trim().to_string()
        };
        let brief: String = detail.chars().take(320).collect();
        return Err(format!("{} 安装失败: {brief}", tool_id.display_name()));
    }

    // Default to Tako mode after one-click install if logged in
    if read_main_api_key(paths).is_some() {
        let mut state = read_switch_state(paths);
        let pref = state
            .cli_tool_prefs
            .entry(tool_id.as_str().to_string())
            .or_default();
        if pref.mode.is_none() {
            pref.mode = Some(AppMode::Tako);
            let _ = save_switch_state(paths, &state);
        }
    }

    let snap = get_cli_tools_snapshot_for_paths(paths);
    let tool_after = snap.tools.iter().find(|t| t.id == tool_id);
    let after_version = tool_after.and_then(|t| t.version.clone());
    let ver = after_version
        .as_deref()
        .map(|v| format!("（v{v}）"))
        .unwrap_or_default();
    let source_switch_hint = if was_installed
        && install_source_before == "system"
        && tool_after.map(|t| t.install_source.as_str()) == Some("tako-cli")
    {
        Some(format!(
            "{} 已从系统全局安装切换为 Tako CLI 托管目录（~/.tako/tools/{}）接管，原系统安装不会被卸载，可按需手动清理",
            tool_id.display_name(),
            tako_client_id,
        ))
    } else {
        None
    };
    let before_version = before_version.filter(|_| was_installed);
    let verb = if was_installed { "更新" } else { "安装" };
    Ok(CliActionOutcome {
        tool_id: Some(tool_id),
        message: format!("{} 已{}完成{ver}", tool_id.display_name(), verb),
        snapshot: snap,
        before_version,
        after_version,
        source_switch_hint,
    })
}

fn expand_work_dir(paths: &AppPaths, raw: Option<&str>) -> PathBuf {
    let trimmed = raw.unwrap_or("").trim();
    if trimmed.is_empty() {
        return paths.home.clone();
    }
    let expanded = if trimmed == "~" {
        paths.home.clone()
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        paths.home.join(rest)
    } else {
        PathBuf::from(trimmed)
    };
    if expanded.is_dir() {
        expanded
    } else {
        paths.home.clone()
    }
}

#[cfg(target_os = "macos")]
fn sh_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

#[cfg(target_os = "macos")]
fn applescript_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn launch_cli_in_terminal_for_paths(
    paths: &AppPaths,
    tool_id: CliToolId,
    terminal_id: Option<String>,
    work_dir: Option<String>,
    override_model: Option<String>,
    use_secondary: Option<bool>,
) -> Result<CliActionOutcome, String> {
    if let Some(m) = override_model
        .as_deref()
        .map(sanitize_model_id)
        .filter(|m| !m.is_empty())
    {
        let _ = update_cli_tool_config_for_paths(paths, tool_id, Some(m), None, None);
    }

    let mut state = read_switch_state(paths);
    let snapshot_before = get_cli_tools_snapshot_for_paths(paths);
    let tool = snapshot_before
        .tools
        .iter()
        .find(|t| t.id == tool_id)
        .ok_or_else(|| "未找到目标 CLI 工具".to_string())?;

    if !tool.installed && !paths.is_test {
        if tool.can_one_click_install {
            return Err(format!(
                "本机尚未安装 {}，请先点击「一键安装」通过 Tako CLI 安装后再启动",
                tool.name
            ));
        }
        return Err(format!(
            "本机尚未检测到 {}（命令 `{}`），请先安装后再一键启动",
            tool.name, tool.binary
        ));
    }

    let term_id = terminal_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| snapshot_before.recommended_terminal_id.clone());

    let term = snapshot_before
        .terminals
        .iter()
        .find(|t| t.id == term_id && t.installed)
        .or_else(|| snapshot_before.terminals.iter().find(|t| t.installed))
        .ok_or_else(|| "未检测到可用终端".to_string())?;

    let resolved_dir = expand_work_dir(
        paths,
        work_dir.as_deref().or(state.cli_work_dir.as_deref()),
    );
    let dir_str = resolved_dir.to_string_lossy().to_string();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = &dir_str;

    state.preferred_terminal = Some(term.id.clone());
    if let Some(wd) = work_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        state.cli_work_dir = Some(wd.to_string());
    }
    let _ = save_switch_state(paths, &state);

    if !paths.is_test && tool.mode != AppMode::Official {
        if tool.managed_by_tako_cli
            && snapshot_before.tako_cli.installed
            && read_main_api_key(paths).is_some()
            && !snapshot_before.tako_cli.key_synced
        {
            let _ = sync_tako_cli_auth_for_paths(paths);
        }
        if tool_id == CliToolId::Traex || tool_id == CliToolId::ClaudeCli {
            let _ = ensure_gateway_service(paths);
        }
        if tool_id == CliToolId::ClaudeCli {
            // CLI-only Tako installs never pass through the desktop profile repair, so a
            // permission-mode preference change (e.g. the default upgrade) can sit in the
            // state file without reaching ~/.claude/settings.json. Converge it losslessly
            // right before the session starts — user hand-edits stay protected.
            let _ = crate::adapters::claude::ClaudeAdapter::ensure_claude_code_cli_permission_mode_up_to_date(paths);
        }
    }

    let launch_cmd = if use_secondary.unwrap_or(false) {
        tool.secondary_launch_command
            .clone()
            .unwrap_or_else(|| tool.launch_command.clone())
    } else {
        tool.launch_command.clone()
    };

    if !paths.is_test {
        #[cfg(target_os = "macos")]
        {
            let shell_line = format!("cd {} && {}", sh_single_quote(&dir_str), launch_cmd);
            match term.id.as_str() {
                "terminal-app" => {
                    let script = format!(
                        "tell application \"Terminal\"\nactivate\ndo script \"{}\"\nend tell",
                        applescript_escape(&shell_line)
                    );
                    let status = Command::new("/usr/bin/osascript")
                        .args(["-e", &script])
                        .status()
                        .map_err(|e| format!("拉起 Terminal.app 失败: {e}"))?;
                    if !status.success() {
                        return Err("拉起 Terminal.app 失败，请检查系统自动化权限".to_string());
                    }
                }
                "iterm2" => {
                    let script = format!(
                        "tell application \"iTerm\"\nactivate\ncreate window with default profile\ntell current session of current window to write text \"{}\"\nend tell",
                        applescript_escape(&shell_line)
                    );
                    let status = Command::new("/usr/bin/osascript")
                        .args(["-e", &script])
                        .status()
                        .map_err(|e| format!("拉起 iTerm2 失败: {e}"))?;
                    if !status.success() {
                        return Err("拉起 iTerm2 失败，请检查系统自动化权限".to_string());
                    }
                }
                "ghostty" => {
                    let wrapped = format!("{shell_line}; exec $SHELL -l");
                    Command::new("/usr/bin/open")
                        .args(["-na", "Ghostty", "--args", "-e", "/bin/zsh", "-lc", &wrapped])
                        .spawn()
                        .map_err(|e| format!("拉起 Ghostty 失败: {e}"))?;
                }
                "warp" => {
                    Command::new("/usr/bin/open")
                        .args(["-a", "Warp", &dir_str])
                        .spawn()
                        .map_err(|e| format!("拉起 Warp 失败: {e}"))?;
                }
                "trae-cn-term" => {
                    Command::new("/usr/bin/open")
                        .args(["-a", "Trae CN", &dir_str])
                        .spawn()
                        .map_err(|e| format!("拉起 Trae CN 失败: {e}"))?;
                }
                _ => {
                    let script = format!(
                        "tell application \"Terminal\"\nactivate\ndo script \"{}\"\nend tell",
                        applescript_escape(&shell_line)
                    );
                    Command::new("/usr/bin/osascript")
                        .args(["-e", &script])
                        .spawn()
                        .map_err(|e| format!("拉起终端失败: {e}"))?;
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            if term.id == "wt" {
                crate::win_quiet::allow_visible_console(Command::new("wt"))
                    .args(["-d", &dir_str, "powershell", "-NoExit", "-Command", &launch_cmd])
                    .spawn()
                    .map_err(|e| format!("拉起 Windows Terminal 失败: {e}"))?;
            } else {
                crate::win_quiet::allow_visible_console(Command::new("powershell"))
                    .args([
                        "-NoExit",
                        "-Command",
                        &format!(
                            "Set-Location -LiteralPath '{}'; {launch_cmd}",
                            dir_str.replace('\'', "''")
                        ),
                    ])
                    .spawn()
                    .map_err(|e| format!("拉起 PowerShell 失败: {e}"))?;
            }
        }
    }

    let msg = if term.id == "warp" || term.id == "trae-cn-term" {
        format!(
            "已在 {} 打开目录，请输入 `{}` 启动 {}",
            term.name, launch_cmd, tool.name
        )
    } else {
        format!("已在 {} 启动 {}（{}）", term.name, tool.name, launch_cmd)
    };

    Ok(CliActionOutcome {
        tool_id: Some(tool_id),
        message: msg,
        snapshot: get_cli_tools_snapshot_for_paths(paths),
        before_version: None,
        after_version: None,
        source_switch_hint: None,
    })
}

// ============ CLI 远端版本检测与一键更新 ============

const NPM_REGISTRY_PRIMARY: &str = "https://registry.npmjs.org";
const NPM_REGISTRY_MIRROR: &str = "https://registry.npmmirror.com";
const AGY_CLI_MANIFEST_URL: &str = "https://dl.lven.asia/tako-switch/agy-cli/manifests/index.json";

const GROK_CLI_UPDATE_GUIDANCE: &str =
    "Grok Build 官方未提供公开版本查询接口，请在终端执行 curl -fsSL https://x.ai/cli/install.sh | bash 升级到最新版";
const TRAEX_UPDATE_GUIDANCE: &str =
    "TraeX CLI 由 TRAE 官方分发，请复制安装命令重新执行即可覆盖升级到最新版";

fn npm_package_name_for_tool(tool_id: CliToolId) -> Option<&'static str> {
    match tool_id {
        CliToolId::ClaudeCli => Some("@anthropic-ai/claude-code"),
        CliToolId::CodexCli => Some("@openai/codex"),
        CliToolId::PiCli => Some("@earendil-works/pi-coding-agent"),
        CliToolId::AgyCli | CliToolId::Traex | CliToolId::GrokCli => None,
    }
}

fn update_guidance_for_tool(tool_id: CliToolId) -> Option<&'static str> {
    match tool_id {
        CliToolId::Traex => Some(TRAEX_UPDATE_GUIDANCE),
        CliToolId::GrokCli => Some(GROK_CLI_UPDATE_GUIDANCE),
        _ => None,
    }
}

/// Pure computation of `hasUpdate` given local/remote versions.
pub fn compute_cli_has_update(
    installed: bool,
    current: Option<&str>,
    latest: Option<&str>,
) -> bool {
    match (installed, current, latest) {
        (true, Some(cur), Some(lat)) => {
            crate::manifest::compare_versions(lat, cur) == Ordering::Greater
        }
        _ => false,
    }
}

fn build_cli_update_info(
    target: CliLocalTarget,
    latest_version: Option<String>,
    error: Option<String>,
) -> CliUpdateInfo {
    let guidance = target
        .tool_id
        .and_then(update_guidance_for_tool)
        .map(str::to_string);
    let has_update = compute_cli_has_update(
        target.installed,
        target.current_version.as_deref(),
        latest_version.as_deref(),
    );
    CliUpdateInfo {
        target: target.target,
        tool_id: target.tool_id,
        display_name: target.display_name,
        installed: target.installed,
        current_version: target.current_version,
        latest_version,
        has_update,
        error,
        guidance,
    }
}

fn cli_http_client(paths: &AppPaths) -> Result<reqwest::Client, String> {
    let state = read_switch_state(paths);
    apply_proxy_policy(
        reqwest::Client::builder().timeout(Duration::from_secs(10)),
        crate::network::effective_bypass_for_state(&state),
    )
    .build()
    .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))
}

/// Query npm registry `dist-tags.latest` for a package, trying the primary
/// registry first then the npmmirror fallback. Returns Err when both fail.
async fn fetch_npm_latest_version(
    client: &reqwest::Client,
    package: &str,
) -> Result<String, String> {
    let encoded = package.replace('/', "%2F");
    let mut last_err = String::new();
    for registry in [NPM_REGISTRY_PRIMARY, NPM_REGISTRY_MIRROR] {
        let url = format!("{registry}/{encoded}");
        match client.get(&url).send().await {
            Ok(resp) if resp.status().is_success() => {
                match resp.json::<Value>().await {
                    Ok(body) => {
                        let ver = body
                            .get("dist-tags")
                            .and_then(|t| t.get("latest"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| s.trim_start_matches('v').to_string());
                        if let Some(v) = ver {
                            return Ok(v);
                        }
                        last_err = format!("{registry} 响应中缺少 dist-tags.latest");
                    }
                    Err(e) => last_err = format!("{registry} 响应解析失败: {e}"),
                }
            }
            Ok(resp) => last_err = format!("{registry} HTTP {}", resp.status().as_u16()),
            Err(e) => last_err = format!("{registry}: {e}"),
        }
    }
    Err(last_err)
}

async fn fetch_agy_cli_latest_version(client: &reqwest::Client) -> Result<String, String> {
    let resp = client
        .get(AGY_CLI_MANIFEST_URL)
        .send()
        .await
        .map_err(|e| format!("拉取受管清单失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("受管清单 HTTP {}", resp.status().as_u16()));
    }
    let body = resp
        .json::<Value>()
        .await
        .map_err(|e| format!("受管清单解析失败: {e}"))?;
    body.get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_start_matches('v').to_string())
        .ok_or_else(|| "受管清单缺少 version 字段".to_string())
}

/// Resolve remote latest version for one CLI target.
/// - `target == "tako-cli"`：Tako CLI 引擎本身（npm 包 tako-cli）
/// - 其余为受管 CLI 工具 ID（kebab-case）
async fn detect_remote_latest_version(
    client: &reqwest::Client,
    tool_id: Option<CliToolId>,
) -> (Option<String>, Option<String>) {
    let result = match tool_id {
        None => fetch_npm_latest_version(client, "tako-cli").await,
        Some(CliToolId::AgyCli) => fetch_agy_cli_latest_version(client).await,
        Some(id) => match npm_package_name_for_tool(id) {
            Some(pkg) => fetch_npm_latest_version(client, pkg).await,
            None => return (None, None),
        },
    };
    match result {
        Ok(ver) => (Some(ver), None),
        Err(e) => (None, Some(e)),
    }
}

#[derive(Debug, Clone)]
struct CliLocalTarget {
    target: String,
    tool_id: Option<CliToolId>,
    display_name: String,
    installed: bool,
    current_version: Option<String>,
}

fn local_cli_targets(paths: &AppPaths) -> Vec<CliLocalTarget> {
    let snap = get_cli_tools_snapshot_for_paths(paths);
    let mut out = vec![CliLocalTarget {
        target: "tako-cli".to_string(),
        tool_id: None,
        display_name: "Tako CLI 引擎".to_string(),
        installed: snap.tako_cli.installed,
        current_version: snap.tako_cli.version.clone(),
    }];
    for tool in snap.tools.iter().filter(|t| t.id != CliToolId::Traex) {
        out.push(CliLocalTarget {
            target: tool.id.as_str().to_string(),
            tool_id: Some(tool.id),
            display_name: tool.name.clone(),
            installed: tool.installed,
            current_version: tool.version.clone(),
        });
    }
    out
}

/// 按需检测 Tako CLI 与全部受管 CLI 的远端最新版本。
/// - 单条失败不阻断其他条目（写入 item.error）
/// - `paths.is_test == true` 时完全离线，不发起任何网络请求（latestVersion 恒为 None）
pub async fn check_cli_updates_for_paths(paths: &AppPaths) -> CliUpdatesCheckResult {
    let locals = local_cli_targets(paths);

    let remote: Vec<(Option<String>, Option<String>)> = if paths.is_test {
        locals.iter().map(|_| (None, None)).collect()
    } else {
        match cli_http_client(paths) {
            Ok(client) => {
                let futs: Vec<_> = locals
                    .iter()
                    .map(|t| {
                        let client = client.clone();
                        let tid = t.tool_id;
                        async move { detect_remote_latest_version(&client, tid).await }
                    })
                    .collect();
                futures_util::future::join_all(futs).await
            }
            Err(e) => locals
                .iter()
                .map(|_| (None, Some(e.clone())))
                .collect(),
        }
    };

    let items = locals
        .into_iter()
        .zip(remote)
        .map(|(target, (latest, error))| build_cli_update_info(target, latest, error))
        .collect();
    CliUpdatesCheckResult { items }
}

/// 一键更新全部已安装且支持托管更新的 CLI 工具（TraeX 除外），单项失败不影响后续项。
pub fn update_all_cli_tools_for_paths(paths: &AppPaths) -> CliToolsUpdateAllResult {
    let initial = get_cli_tools_snapshot_for_paths(paths);
    let updatable: Vec<&CliToolSnapshot> = initial
        .tools
        .iter()
        .filter(|t| t.id != CliToolId::Traex)
        .collect();

    let mut entries = Vec::new();
    for tool in updatable {
        if !tool.installed || !tool.can_one_click_install {
            entries.push(CliToolUpdateEntry {
                tool_id: tool.id,
                display_name: tool.name.clone(),
                skipped: true,
                ok: true,
                before_version: tool.version.clone(),
                after_version: tool.version.clone(),
                source_switch_hint: None,
                message: if tool.installed {
                    "当前安装方式不支持一键更新，已跳过".to_string()
                } else {
                    "未安装，已跳过".to_string()
                },
            });
            continue;
        }
        match install_or_update_cli_tool_for_paths(paths, tool.id) {
            Ok(outcome) => {
                let switched = outcome.source_switch_hint.clone();
                entries.push(CliToolUpdateEntry {
                    tool_id: tool.id,
                    display_name: tool.name.clone(),
                    skipped: false,
                    ok: true,
                    before_version: outcome.before_version.clone(),
                    after_version: outcome.after_version.clone(),
                    source_switch_hint: switched,
                    message: outcome.message.clone(),
                });
            }
            Err(e) => {
                entries.push(CliToolUpdateEntry {
                    tool_id: tool.id,
                    display_name: tool.name.clone(),
                    skipped: false,
                    ok: false,
                    before_version: tool.version.clone(),
                    after_version: None,
                    source_switch_hint: None,
                    message: e,
                });
            }
        }
    }

    let updated_count = entries.iter().filter(|e| e.ok && !e.skipped).count() as u32;
    let failed_count = entries.iter().filter(|e| !e.ok).count() as u32;
    let skipped_count = entries.iter().filter(|e| e.skipped).count() as u32;
    let message = if entries.is_empty() {
        "没有可更新的 CLI 工具".to_string()
    } else {
        format!(
            "一键更新完成：成功 {updated_count} 项，失败 {failed_count} 项，跳过 {skipped_count} 项"
        )
    };
    CliToolsUpdateAllResult {
        entries,
        updated_count,
        failed_count,
        skipped_count,
        message,
        snapshot: get_cli_tools_snapshot_for_paths(paths),
    }
}


pub fn launch_custom_command_in_terminal_for_paths(
    paths: &AppPaths,
    launch_cmd: &str,
    terminal_id: Option<String>,
) -> Result<(), String> {
    let state = read_switch_state(paths);
    let snapshot = get_cli_tools_snapshot_for_paths(paths);
    let term_id = terminal_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| snapshot.recommended_terminal_id.clone());
    let term = snapshot
        .terminals
        .iter()
        .find(|t| t.id == term_id && t.installed)
        .or_else(|| snapshot.terminals.iter().find(|t| t.installed))
        .ok_or_else(|| "未检测到可用终端".to_string())?;
    let resolved_dir = expand_work_dir(paths, state.cli_work_dir.as_deref());
    let dir_str = resolved_dir.to_string_lossy().to_string();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = (&dir_str, term, launch_cmd);

    if paths.is_test {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let shell_line = format!("cd {} && {}", sh_single_quote(&dir_str), launch_cmd);
        match term.id.as_str() {
            "iterm2" => {
                let script = format!(
                    "tell application \"iTerm\"\nactivate\ncreate window with default profile\ntell current session of current window to write text \"{}\"\nend tell",
                    applescript_escape(&shell_line)
                );
                Command::new("/usr/bin/osascript")
                    .args(["-e", &script])
                    .spawn()
                    .map_err(|e| format!("拉起 iTerm2 失败: {e}"))?;
            }
            "ghostty" => {
                let wrapped = format!("{shell_line}; exec $SHELL -l");
                Command::new("/usr/bin/open")
                    .args(["-na", "Ghostty", "--args", "-e", "/bin/zsh", "-lc", &wrapped])
                    .spawn()
                    .map_err(|e| format!("拉起 Ghostty 失败: {e}"))?;
            }
            _ => {
                let script = format!(
                    "tell application \"Terminal\"\nactivate\ndo script \"{}\"\nend tell",
                    applescript_escape(&shell_line)
                );
                Command::new("/usr/bin/osascript")
                    .args(["-e", &script])
                    .spawn()
                    .map_err(|e| format!("拉起终端失败: {e}"))?;
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        if term.id == "wt" {
            crate::win_quiet::allow_visible_console(Command::new("wt"))
                .args(["-d", &dir_str, "powershell", "-NoExit", "-Command", launch_cmd])
                .spawn()
                .map_err(|e| format!("拉起 Windows Terminal 失败: {e}"))?;
        } else {
            crate::win_quiet::allow_visible_console(Command::new("powershell"))
                .args([
                    "-NoExit",
                    "-Command",
                    &format!("Set-Location -LiteralPath '{}'; {launch_cmd}", dir_str.replace('\'', "''")),
                ])
                .spawn()
                .map_err(|e| format!("拉起 PowerShell 失败: {e}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::save_switch_auth;
    use tempfile::TempDir;

    #[test]
    fn traex_fusion_tako_official_preserves_projects_and_roundtrips() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("sk-tako-test-key"), Some("tester"), None).unwrap();

        let base_path = traex_base_config_path(&paths);
        let original = r#"model = "GPT-5.6-Sol"
model_provider = "trae"
model_reasoning_effort = "xhigh"

[features]
hooks = true

[projects."/Users/demo/project-a"]
trust_level = "trusted"
"#;
        write_atomic(&base_path, original.as_bytes(), false).unwrap();

        let res_fusion =
            set_cli_tool_mode_for_paths(&paths, CliToolId::Traex, AppMode::Fusion).unwrap();
        assert_eq!(read_traex_mode(&paths), AppMode::Fusion);
        assert!(traex_tako_profile_path(&paths).exists());
        let base_after_fusion = fs::read_to_string(&base_path).unwrap();
        assert!(base_after_fusion.contains("model_provider = \"trae\""));
        assert!(base_after_fusion.contains("/Users/demo/project-a"));
        let traex_snap = res_fusion
            .snapshot
            .tools
            .iter()
            .find(|t| t.id == CliToolId::Traex)
            .unwrap();
        assert_eq!(traex_snap.launch_command, "traex -p tako");

        update_cli_tool_config_for_paths(
            &paths,
            CliToolId::Traex,
            Some("claude-sonnet-5-5".to_string()),
            Some("medium".to_string()),
            None,
        )
        .unwrap();
        let profile_raw = fs::read_to_string(traex_tako_profile_path(&paths)).unwrap();
        assert!(profile_raw.contains("model = \"claude-sonnet-5-5\""));
        assert!(profile_raw.contains("model_reasoning_effort = \"medium\""));
        assert!(profile_raw.contains("http://127.0.0.1:18419/v1"));

        set_cli_tool_mode_for_paths(&paths, CliToolId::Traex, AppMode::Tako).unwrap();
        assert_eq!(read_traex_mode(&paths), AppMode::Tako);
        assert!(!traex_tako_profile_path(&paths).exists());
        let base_after_tako = fs::read_to_string(&base_path).unwrap();
        assert!(base_after_tako.contains("model_provider = \"tako\""));
        assert!(base_after_tako.contains("/Users/demo/project-a"));
        assert!(any_cli_tool_uses_local_gateway(&paths));

        set_cli_tool_mode_for_paths(&paths, CliToolId::Traex, AppMode::Official).unwrap();
        assert_eq!(read_traex_mode(&paths), AppMode::Official);
        assert!(!any_cli_tool_uses_local_gateway(&paths));
        let base_restored = fs::read_to_string(&base_path).unwrap();
        assert!(base_restored.contains("model_provider = \"trae\""));
        assert!(base_restored.contains("/Users/demo/project-a"));
    }

    #[test]
    fn claude_cli_tako_official_roundtrip_preserves_other_settings() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("sk-tako-test-key"), Some("tester"), None).unwrap();

        let settings_path = claude_cli_settings_path(&paths);
        write_atomic(
            &settings_path,
            br#"{"permissions":{"allow":["Read"]},"env":{"CUSTOM_FLAG":"1"}}"#,
            false,
        )
        .unwrap();

        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Tako).unwrap();
        assert_eq!(read_claude_cli_mode(&paths), AppMode::Tako);
        assert!(any_cli_tool_uses_local_gateway(&paths));

        let raw_tako = fs::read_to_string(&settings_path).unwrap();
        assert!(raw_tako.contains("http://127.0.0.1:18419/claude-code"));
        assert!(raw_tako.contains("\"CUSTOM_FLAG\": \"1\""));

        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Official).unwrap();
        assert_eq!(read_claude_cli_mode(&paths), AppMode::Official);
        let raw_off = fs::read_to_string(&settings_path).unwrap();
        assert!(!raw_off.contains("ANTHROPIC_BASE_URL"));
        assert!(raw_off.contains("\"CUSTOM_FLAG\": \"1\""));
    }

    #[test]
    fn tako_cli_detection_auth_sync_and_command_generation() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("sk-switch-sync-key"), Some("uid-42"), None).unwrap();

        // Simulate Tako CLI installed + existing config with custom provider & recentProjects
        let tako_bin = paths.tako_dir.join("bin").join(if cfg!(windows) { "tako.cmd" } else { "tako" });
        write_atomic(&tako_bin, b"#!/bin/bash\n", false).unwrap();
        write_atomic(
            &paths
                .tako_dir
                .join("cli/node_modules/tako-cli/package.json"),
            br#"{"name":"tako-cli","version":"0.3.69"}"#,
            false,
        )
        .unwrap();
        write_atomic(
            &paths
                .tako_dir
                .join("tools/codex/node_modules/@openai/codex/package.json"),
            br#"{"name":"@openai/codex","version":"0.170.0"}"#,
            false,
        )
        .unwrap();
        write_atomic(
            &tako_cli_config_path(&paths),
            br#"{"apiKey":"old-key","recentProjects":[{"path":"/work/app","launchCount":3}],"providers":[{"id":"custom","name":"Custom","type":"openai","apiKey":"sk-other"}]}"#,
            false,
        )
        .unwrap();

        // Sync auth should preserve recentProjects and custom provider
        let sync_res = sync_tako_cli_auth_for_paths(&paths).unwrap();
        assert!(sync_res.snapshot.tako_cli.installed);
        assert_eq!(sync_res.snapshot.tako_cli.version.as_deref(), Some("0.3.69"));
        assert!(sync_res.snapshot.tako_cli.key_synced);

        let raw_cfg = fs::read_to_string(tako_cli_config_path(&paths)).unwrap();
        assert!(raw_cfg.contains("sk-switch-sync-key"));
        assert!(raw_cfg.contains("/work/app"));
        assert!(raw_cfg.contains("sk-other"));

        // Update Codex CLI model + skip_permissions and verify generated command
        let upd = update_cli_tool_config_for_paths(
            &paths,
            CliToolId::CodexCli,
            Some("gpt-6.2-astra".to_string()),
            None,
            Some(true),
        )
        .unwrap();
        let codex = upd
            .snapshot
            .tools
            .iter()
            .find(|t| t.id == CliToolId::CodexCli)
            .unwrap();
        assert!(codex.installed);
        assert_eq!(codex.install_source, "tako-cli");
        assert_eq!(codex.version.as_deref(), Some("0.170.0"));
        assert_eq!(
            codex.launch_command,
            "tako --codex --model gpt-6.2-astra --dangerously-bypass-approvals-and-sandbox"
        );
    }

    #[test]
    fn default_model_for_paths_uses_active_account_bucket_without_cross_account_leak() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let base_url = "https://cli-catalog.tako.example";
        let mut st = read_switch_state(&paths);
        st.base_url = base_url.to_string();
        save_switch_state(&paths, &st).unwrap();

        let key_a = "cr_cli_acct_a_1111";
        let key_b = "cr_cli_acct_b_2222";
        let tag_a = crate::config::catalog_credential_tag(key_a);

        crate::config::write_persisted_catalog_bucket(
            &paths,
            base_url,
            "anon",
            None,
            serde_json::json!({
                "client_presets": {"cli": {"claude_cli": {"default_model": "claude-anon-cli"}}}
            }),
        )
        .unwrap();
        crate::config::write_persisted_catalog_bucket(
            &paths,
            base_url,
            &tag_a,
            None,
            serde_json::json!({
                "client_presets": {"cli": {"claude_cli": {"default_model": "claude-acct-a-cli"}}}
            }),
        )
        .unwrap();

        // Logged in as account A: prefers account A's bucket over anon.
        save_switch_auth(&paths, Some(key_a), None, Some("manual_key")).unwrap();
        assert_eq!(
            CliToolId::ClaudeCli.default_model_for_paths(&paths),
            "claude-acct-a-cli"
        );

        // Remove anon and switch to account B (no bucket): must fall back to built-in default, never account A.
        crate::config::remove_persisted_catalog_bucket(&paths, base_url, "anon").unwrap();
        save_switch_auth(&paths, Some(key_b), None, Some("manual_key")).unwrap();
        assert_eq!(
            CliToolId::ClaudeCli.default_model_for_paths(&paths),
            DEFAULT_CLAUDE_CLI_MODEL
        );
    }

    #[test]
    fn compute_cli_has_update_follows_semver_ordering() {
        assert!(compute_cli_has_update(true, Some("0.3.69"), Some("0.3.70")));
        assert!(compute_cli_has_update(true, Some("1.5.16"), Some("1.5.17")));
        assert!(!compute_cli_has_update(true, Some("1.5.17"), Some("1.5.17")));
        assert!(!compute_cli_has_update(true, Some("1.5.18"), Some("1.5.17")));
        // 未安装 / 缺版本 / 远端未知 一律不提示更新
        assert!(!compute_cli_has_update(false, Some("0.1.0"), Some("9.9.9")));
        assert!(!compute_cli_has_update(true, None, Some("9.9.9")));
        assert!(!compute_cli_has_update(true, Some("0.1.0"), None));
        // 预发布后缀视为落后于同版本正式版
        assert!(compute_cli_has_update(true, Some("2.0.0-beta.1"), Some("2.0.0")));
    }

    #[test]
    fn build_cli_update_info_flags_update_only_for_installed_outdated_tools() {
        let make = |tool_id: CliToolId,
                    display_name: &str,
                    installed: bool,
                    current: Option<&str>,
                    latest: Option<&str>| {
            build_cli_update_info(
                CliLocalTarget {
                    target: tool_id.as_str().to_string(),
                    tool_id: Some(tool_id),
                    display_name: display_name.to_string(),
                    installed,
                    current_version: current.map(str::to_string),
                },
                latest.map(str::to_string),
                None,
            )
        };

        let outdated = make(
            CliToolId::CodexCli,
            "Codex CLI",
            true,
            Some("0.170.0"),
            Some("0.171.0"),
        );
        assert!(outdated.has_update);

        let fresh = make(
            CliToolId::CodexCli,
            "Codex CLI",
            true,
            Some("0.171.0"),
            Some("0.171.0"),
        );
        assert!(!fresh.has_update);

        let not_installed = make(CliToolId::PiCli, "Pi CLI", false, None, Some("9.9.9"));
        assert!(!not_installed.has_update);
    }

    #[tokio::test]
    async fn check_cli_updates_in_test_mode_is_fully_offline_and_covers_all_targets() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        // 模拟 Tako CLI 引擎与 Codex CLI 已安装
        write_atomic(
            &paths.tako_dir.join("bin").join(if cfg!(windows) { "tako.cmd" } else { "tako" }),
            b"#!/bin/bash\n",
            false,
        )
        .unwrap();
        write_atomic(
            &paths
                .tako_dir
                .join("cli/node_modules/tako-cli/package.json"),
            br#"{"name":"tako-cli","version":"0.3.69"}"#,
            false,
        )
        .unwrap();
        write_atomic(
            &paths
                .tako_dir
                .join("tools/codex/node_modules/@openai/codex/package.json"),
            br#"{"name":"@openai/codex","version":"0.170.0"}"#,
            false,
        )
        .unwrap();

        let result = check_cli_updates_for_paths(&paths).await;

        // tako-cli 引擎 + 5 个受管 CLI（traex 不在一键更新范围内）
        assert_eq!(result.items.len(), 6);
        assert_eq!(result.items[0].target, "tako-cli");
        assert!(result.items[0].installed);
        assert_eq!(result.items[0].current_version.as_deref(), Some("0.3.69"));

        let codex = result
            .items
            .iter()
            .find(|i| i.tool_id == Some(CliToolId::CodexCli))
            .unwrap();
        assert!(codex.installed);
        assert_eq!(codex.current_version.as_deref(), Some("0.170.0"));

        // 测试模式完全离线：任何条目都没有 latestVersion / error / hasUpdate
        for item in &result.items {
            assert!(item.latest_version.is_none(), "{} 不应有远端版本", item.target);
            assert!(item.error.is_none(), "{} 不应有错误", item.target);
            assert!(!item.has_update);
        }

        // grok-cli 无远端版本接口时给出升级指引
        let grok = result
            .items
            .iter()
            .find(|i| i.tool_id == Some(CliToolId::GrokCli))
            .unwrap();
        assert!(grok.guidance.is_some());
        // traex 不属于检测目标
        assert!(!result.items.iter().any(|i| i.tool_id == Some(CliToolId::Traex)));
    }

    #[test]
    fn update_all_cli_tools_in_test_mode_skips_uninstalled_and_reports_counts() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        // 模拟 Codex CLI 已安装（tako-cli 托管目录），测试模式下 install 走就绪短路
        write_atomic(
            &paths
                .tako_dir
                .join("tools/codex/node_modules/@openai/codex/package.json"),
            br#"{"name":"@openai/codex","version":"0.170.0"}"#,
            false,
        )
        .unwrap();

        let result = update_all_cli_tools_for_paths(&paths);
        // 5 个受管工具（traex 不参与）；断言不依赖宿主机真实安装情况
        assert_eq!(result.entries.len(), 5);
        let codex = result
            .entries
            .iter()
            .find(|e| e.tool_id == CliToolId::CodexCli)
            .unwrap();
        assert!(codex.ok);
        assert!(!codex.skipped);
        assert_eq!(codex.after_version.as_deref(), Some("0.170.0"));

        // traex 永远不参与批量更新
        assert!(!result.entries.iter().any(|e| e.tool_id == CliToolId::Traex));
        // 测试模式走「就绪短路」，不应有任何失败项
        assert_eq!(result.failed_count, 0);
        assert_eq!(
            result.updated_count + result.skipped_count,
            result.entries.len() as u32
        );
    }

    #[test]
    fn claude_cli_tako_official_restores_cc_switch_env_values() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_test"), Some("tester"), None).unwrap();

        let settings_path = claude_cli_settings_path(&paths);
        write_atomic(
            &settings_path,
            br#"{
  "permissions": {"allow": ["Read"]},
  "env": {
    "ANTHROPIC_BASE_URL": "https://cc-switch.example/anthropic",
    "ANTHROPIC_AUTH_TOKEN": "sk-cc-purchased-account",
    "ANTHROPIC_MODEL": "claude-cc-model",
    "CUSTOM_FLAG": "1"
  }
}"#,
            false,
        )
        .unwrap();

        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Tako).unwrap();
        let tako_root = read_json_object_or_empty(&settings_path).unwrap();
        assert_eq!(
            tako_root["env"]["ANTHROPIC_BASE_URL"].as_str(),
            Some(claude_code_proxy_base_url().as_str())
        );
        assert_eq!(
            tako_root["env"]["ANTHROPIC_AUTH_TOKEN"].as_str(),
            Some(CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN)
        );
        assert!(claude_cli_env_snapshot_path(&paths).exists());

        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Official).unwrap();
        let restored = read_json_object_or_empty(&settings_path).unwrap();
        assert_eq!(
            restored["env"]["ANTHROPIC_BASE_URL"].as_str(),
            Some("https://cc-switch.example/anthropic")
        );
        assert_eq!(
            restored["env"]["ANTHROPIC_AUTH_TOKEN"].as_str(),
            Some("sk-cc-purchased-account")
        );
        assert_eq!(
            restored["env"]["ANTHROPIC_MODEL"].as_str(),
            Some("claude-cc-model")
        );
        assert_eq!(restored["env"]["CUSTOM_FLAG"].as_str(), Some("1"));
        assert!(!claude_cli_env_snapshot_path(&paths).exists());
    }

    #[test]
    fn claude_cli_official_does_not_clobber_third_party_switch_after_tako() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_test"), Some("tester"), None).unwrap();

        let settings_path = claude_cli_settings_path(&paths);
        write_atomic(
            &settings_path,
            br#"{"env":{"ANTHROPIC_BASE_URL":"https://old.example","ANTHROPIC_AUTH_TOKEN":"sk-old","ANTHROPIC_MODEL":"claude-old"}}"#,
            false,
        )
        .unwrap();

        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Tako).unwrap();
        // CC Switch switches to a new provider while Tako still has a snapshot.
        write_atomic(
            &settings_path,
            br#"{"env":{"ANTHROPIC_BASE_URL":"https://new.example","ANTHROPIC_AUTH_TOKEN":"sk-new","ANTHROPIC_MODEL":"claude-new"}}"#,
            false,
        )
        .unwrap();

        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Official).unwrap();
        let after = read_json_object_or_empty(&settings_path).unwrap();
        assert_eq!(
            after["env"]["ANTHROPIC_BASE_URL"].as_str(),
            Some("https://new.example")
        );
        assert_eq!(after["env"]["ANTHROPIC_AUTH_TOKEN"].as_str(), Some("sk-new"));
        assert_eq!(after["env"]["ANTHROPIC_MODEL"].as_str(), Some("claude-new"));
        assert!(!claude_cli_env_snapshot_path(&paths).exists());
    }

    #[test]
    fn claude_cli_update_model_in_official_mode_does_not_touch_settings() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_test"), Some("tester"), None).unwrap();

        let settings_path = claude_cli_settings_path(&paths);
        let original = br#"{"env":{"ANTHROPIC_BASE_URL":"https://cc-switch.example","ANTHROPIC_AUTH_TOKEN":"sk-cc","ANTHROPIC_MODEL":"claude-cc-model"}}"#;
        write_atomic(&settings_path, original, false).unwrap();

        update_cli_tool_config_for_paths(
            &paths,
            CliToolId::ClaudeCli,
            Some("claude-opus-5-5".to_string()),
            None,
            None,
        )
        .unwrap();

        assert_eq!(fs::read(&settings_path).unwrap(), original.to_vec());
    }

    #[test]
    fn claude_cli_legacy_without_snapshot_only_strips_tako_owned_values() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_test"), Some("tester"), None).unwrap();

        let settings_path = claude_cli_settings_path(&paths);
        write_atomic(
            &settings_path,
            format!(
                r#"{{"env":{{"ANTHROPIC_BASE_URL":"{}","ANTHROPIC_AUTH_TOKEN":"{}","ANTHROPIC_MODEL":"claude-foreign-model","CUSTOM_FLAG":"1"}}}}"#,
                claude_code_proxy_base_url(),
                CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN
            )
            .as_bytes(),
            false,
        )
        .unwrap();
        assert!(!claude_cli_env_snapshot_path(&paths).exists());

        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Official).unwrap();
        let after = read_json_object_or_empty(&settings_path).unwrap();
        assert!(after["env"].get("ANTHROPIC_BASE_URL").is_none());
        assert!(after["env"].get("ANTHROPIC_AUTH_TOKEN").is_none());
        // A non-Tako model written by another switcher is never deleted.
        assert_eq!(
            after["env"]["ANTHROPIC_MODEL"].as_str(),
            Some("claude-foreign-model")
        );
        assert_eq!(after["env"]["CUSTOM_FLAG"].as_str(), Some("1"));
    }

    #[test]
    fn claude_cli_third_party_provider_takeover_never_leaks_previous_credentials() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_test"), Some("tester"), None).unwrap();

        let settings_path = claude_cli_settings_path(&paths);
        write_atomic(
            &settings_path,
            br#"{"env":{"ANTHROPIC_BASE_URL":"https://provider-a.example","ANTHROPIC_AUTH_TOKEN":"sk-a-secret","ANTHROPIC_API_KEY":"sk-a-key","ANTHROPIC_MODEL":"claude-a"}}"#,
            false,
        )
        .unwrap();
        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Tako).unwrap();
        let tako = read_json_object_or_empty(&settings_path).unwrap();
        assert!(tako["env"].get("ANTHROPIC_API_KEY").is_none());
        let tako_model = tako["env"]["ANTHROPIC_MODEL"].as_str().unwrap().to_string();

        // CC Switch switches to provider B: new base URL + API_KEY, leaves the
        // stale Tako placeholder token and a model name equal to Tako's written value.
        write_atomic(
            &settings_path,
            format!(
                r#"{{"env":{{"ANTHROPIC_BASE_URL":"https://provider-b.example","ANTHROPIC_AUTH_TOKEN":"{}","ANTHROPIC_API_KEY":"sk-b-key","ANTHROPIC_MODEL":"{}"}}}}"#,
                CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN, tako_model
            )
            .as_bytes(),
            false,
        )
        .unwrap();

        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Official).unwrap();
        let after = read_json_object_or_empty(&settings_path).unwrap();
        assert_eq!(
            after["env"]["ANTHROPIC_BASE_URL"].as_str(),
            Some("https://provider-b.example")
        );
        assert_eq!(after["env"]["ANTHROPIC_API_KEY"].as_str(), Some("sk-b-key"));
        assert_eq!(after["env"]["ANTHROPIC_MODEL"].as_str(), Some(tako_model.as_str()));
        assert!(after["env"].get("ANTHROPIC_AUTH_TOKEN").is_none());
        let raw = fs::read_to_string(&settings_path).unwrap();
        assert!(!raw.contains("sk-a-secret"));
        assert!(!raw.contains("sk-a-key"));
    }

    #[test]
    fn claude_cli_tako_stashes_and_restores_anthropic_api_key() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_test"), Some("tester"), None).unwrap();

        let settings_path = claude_cli_settings_path(&paths);
        write_atomic(
            &settings_path,
            br#"{"env":{"ANTHROPIC_BASE_URL":"https://provider-a.example","ANTHROPIC_AUTH_TOKEN":"sk-a","ANTHROPIC_API_KEY":"sk-a-key","ANTHROPIC_MODEL":"claude-a"}}"#,
            false,
        )
        .unwrap();
        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Tako).unwrap();
        let tako = read_json_object_or_empty(&settings_path).unwrap();
        assert!(tako["env"].get("ANTHROPIC_API_KEY").is_none());

        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Official).unwrap();
        let after = read_json_object_or_empty(&settings_path).unwrap();
        assert_eq!(after["env"]["ANTHROPIC_BASE_URL"].as_str(), Some("https://provider-a.example"));
        assert_eq!(after["env"]["ANTHROPIC_AUTH_TOKEN"].as_str(), Some("sk-a"));
        assert_eq!(after["env"]["ANTHROPIC_API_KEY"].as_str(), Some("sk-a-key"));
        assert_eq!(after["env"]["ANTHROPIC_MODEL"].as_str(), Some("claude-a"));
    }

    #[test]
    fn claude_cli_snapshot_mode_prefers_disk_over_stale_pref() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_test"), Some("tester"), None).unwrap();

        let settings_path = claude_cli_settings_path(&paths);
        write_atomic(
            &settings_path,
            br#"{"env":{"ANTHROPIC_BASE_URL":"https://provider-a.example"}}"#,
            false,
        )
        .unwrap();
        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Tako).unwrap();
        assert_eq!(
            get_cli_tools_snapshot_for_paths(&paths)
                .tools
                .iter()
                .find(|t| t.id == CliToolId::ClaudeCli)
                .unwrap()
                .mode,
            AppMode::Tako
        );

        // CC Switch switches the provider directly on disk.
        write_atomic(
            &settings_path,
            br#"{"env":{"ANTHROPIC_BASE_URL":"https://provider-b.example","ANTHROPIC_AUTH_TOKEN":"sk-b"}}"#,
            false,
        )
        .unwrap();
        assert_eq!(
            get_cli_tools_snapshot_for_paths(&paths)
                .tools
                .iter()
                .find(|t| t.id == CliToolId::ClaudeCli)
                .unwrap()
                .mode,
            AppMode::Official
        );
    }

    #[test]
    fn claude_cli_retakeover_after_direct_switch_resets_stashed_api_key() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_test"), Some("tester"), None).unwrap();

        let settings_path = claude_cli_settings_path(&paths);
        write_atomic(
            &settings_path,
            br#"{"env":{"ANTHROPIC_BASE_URL":"https://provider-a.example","ANTHROPIC_API_KEY":"sk-a-key","ANTHROPIC_MODEL":"claude-a"}}"#,
            false,
        )
        .unwrap();
        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Tako).unwrap();

        // CC Switch switches directly to provider B without going through Official.
        write_atomic(
            &settings_path,
            br#"{"env":{"ANTHROPIC_BASE_URL":"https://provider-b.example","ANTHROPIC_AUTH_TOKEN":"sk-b","ANTHROPIC_MODEL":"claude-b"}}"#,
            false,
        )
        .unwrap();
        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Tako).unwrap();

        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Official).unwrap();
        let after = read_json_object_or_empty(&settings_path).unwrap();
        assert_eq!(
            after["env"]["ANTHROPIC_BASE_URL"].as_str(),
            Some("https://provider-b.example")
        );
        assert_eq!(after["env"]["ANTHROPIC_AUTH_TOKEN"].as_str(), Some("sk-b"));
        assert_eq!(after["env"]["ANTHROPIC_MODEL"].as_str(), Some("claude-b"));
        assert!(
            after["env"].get("ANTHROPIC_API_KEY").is_none(),
            "provider A's stashed API key must not be resurrected into provider B"
        );
        assert!(!fs::read_to_string(&settings_path).unwrap().contains("sk-a-key"));
    }

    #[test]
    fn claude_cli_external_token_rewrite_is_preserved_on_official() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_test"), Some("tester"), None).unwrap();

        let settings_path = claude_cli_settings_path(&paths);
        write_atomic(
            &settings_path,
            br#"{"env":{"ANTHROPIC_BASE_URL":"https://provider-a.example","ANTHROPIC_AUTH_TOKEN":"sk-a","ANTHROPIC_MODEL":"claude-a"}}"#,
            false,
        )
        .unwrap();
        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Tako).unwrap();

        // External tool rewrites only the auth token, leaving Tako's base URL.
        let mut root = read_json_object_or_empty(&settings_path).unwrap();
        root["env"]
            .as_object_mut()
            .unwrap()
            .insert("ANTHROPIC_AUTH_TOKEN".to_string(), Value::String("sk-b".to_string()));
        fs::write(
            &settings_path,
            serde_json::to_vec_pretty(&Value::Object(root)).unwrap(),
        )
        .unwrap();

        set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Official).unwrap();
        let after = read_json_object_or_empty(&settings_path).unwrap();
        assert_eq!(after["env"]["ANTHROPIC_AUTH_TOKEN"].as_str(), Some("sk-b"));
        assert!(after["env"].get("ANTHROPIC_BASE_URL").is_none());
    }

    #[test]
    fn tako_cli_windows_install_cmd_enables_tls_before_same_origin_download() {
        let tls = TAKO_CLI_WINDOWS_INSTALL_CMD
            .find("[Net.ServicePointManager]::SecurityProtocol")
            .expect("Windows install command must enable TLS explicitly");
        let tls12 = TAKO_CLI_WINDOWS_INSTALL_CMD
            .find("[Net.SecurityProtocolType]::Tls12")
            .expect("Windows install command must enable TLS 1.2");
        let irm = TAKO_CLI_WINDOWS_INSTALL_CMD
            .find("irm https://tako.shiroha.tech/cli/install.ps1")
            .expect("Windows install command must use the same-origin installer mirror");
        assert!(tls < tls12 && tls12 < irm);
        assert!(!TAKO_CLI_WINDOWS_INSTALL_CMD.contains("gitee.com"));
    }
}
