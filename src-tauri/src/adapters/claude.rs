use crate::adapters::{
    has_edgeone_mcp_server, has_tako_mcp_server, merge_tako_mcp_server, read_json_object_or_empty,
    remove_legacy_edgeone_mcp_server, AppId, AppMode, DesktopAppAdapter, DiagnosticResult,
    InstallInfo, EDGEONE_MCP_SERVER_KEY,
};
use crate::agy_proxy::{
    active_gateway_port, claude_proxy_base_url, decode_claude_wire_model_id,
    encode_claude_wire_model_id, ensure_gateway_service, is_local_tako_gateway_url,
    is_proxy_healthy, stop_gateway_service_if_unused, CLAUDE_MODEL_SETTINGS_KEY_CAP,
    CLAUDE_TAKO_MODEL_WIRE_PREFIX,
};
use crate::config::{
    backup_file_once, read_backup, read_main_api_key, read_switch_state, write_atomic, AppPaths,
};
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use base64::Engine;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const TAKO_LOGO_PNG: &[u8] = include_bytes!("../../icons/128x128.png");

#[cfg(target_os = "macos")]
use crate::adapters::{
    find_macos_app, is_macos_bundle_id_running, launch_macos_app_with_env, quit_macos_bundle_id,
    read_macos_app_bundle_version, sync_macos_apple_languages,
};

pub const TAKO_CLAUDE_3P_UUID: &str = "7a405017-c100-4a80-9000-7a4050170001";
#[cfg(target_os = "macos")]
const CLAUDE_MACOS_BUNDLE_ID: &str = "com.anthropic.claudefordesktop";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClaudeLocalSubagentConfig {
    pub subagent_model: Option<String>,
    pub workflow_subagent_model: Option<String>,
    pub subagent_model_force: Option<String>,
    /// Explicit tier overrides read from `~/.claude/settings.json` `env`:
    /// keys are canonical tier names (`"opus"`, `"sonnet"`, `"haiku"`, `"fable"`).
    pub tier_models: BTreeMap<String, String>,
}

/// Returns true for Claude Code's built-in model/tier aliases that should be passed
/// through verbatim rather than wire-encoded as a literal model ID.
pub fn is_claude_model_alias(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let base = lower.strip_suffix("[1m]").unwrap_or(&lower);
    matches!(
        base,
        "haiku"
            | "sonnet"
            | "opus"
            | "fable"
            | "mythos"
            | "best"
            | "opusplan"
            | "inherit"
            | "default"
    )
}

fn strip_claude_1m_suffix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 4 && trimmed[trimmed.len() - 4..].eq_ignore_ascii_case("[1m]") {
        &trimmed[..trimmed.len() - 4]
    } else {
        trimmed
    }
}

/// Canonicalizes a user-configured model ID from `~/.claude/settings.json` `env` to its
/// upstream Tako model ID (`None` for empty values or built-in tier aliases).
pub fn canonicalize_claude_local_model_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || is_claude_model_alias(trimmed) {
        return None;
    }
    let base = strip_claude_1m_suffix(trimmed).trim();
    if base.is_empty() {
        return None;
    }
    Some(decode_claude_wire_model_id(base).unwrap_or_else(|| base.to_string()))
}

/// Encodes a subagent model value for Claude Desktop 3p (`availableModelsMatch: "exact"`):
/// built-in aliases pass through unchanged, native `claude-*` strips `[1m]`, and non-Claude
/// models map to their `claude-tako-<safe-base16>` wire alias.
pub fn encode_claude_desktop_subagent_model(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || is_claude_model_alias(trimmed) {
        return trimmed.to_string();
    }
    let base = strip_claude_1m_suffix(trimmed).trim();
    encode_claude_wire_model_id(base)
}

impl ClaudeLocalSubagentConfig {
    /// Returns all deduplicated canonical upstream model IDs referenced by the user's
    /// local subagent / tier environment variables.
    pub fn referenced_model_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let candidates = self
            .subagent_model
            .iter()
            .chain(self.workflow_subagent_model.iter())
            .chain(self.tier_models.values());
        for raw in candidates {
            if let Some(id) = canonicalize_claude_local_model_id(raw) {
                if seen.insert(id.to_ascii_lowercase()) {
                    out.push(id);
                }
            }
        }
        out
    }

    /// Environment variables to forward to Claude Desktop on launch so Claude Desktop 3p
    /// (`CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST=1`, which strips `settings.json` `env` model
    /// keys inside `claude.exe`) still honors the user's local subagent model choice without
    /// mutating `~/.claude/settings.json` or polluting global OS environment variables.
    pub fn launch_env_vars(&self) -> Vec<(String, String)> {
        let mut vars = Vec::new();
        if let Some(ref model) = self.subagent_model {
            let encoded = encode_claude_desktop_subagent_model(model);
            if !encoded.is_empty() {
                vars.push(("CLAUDE_CODE_SUBAGENT_MODEL".to_string(), encoded));
            }
        }
        if let Some(ref model) = self.workflow_subagent_model {
            let encoded = encode_claude_desktop_subagent_model(model);
            if !encoded.is_empty() {
                vars.push(("CLAUDE_CODE_WORKFLOW_SUBAGENT_MODEL".to_string(), encoded));
            }
        }
        if let Some(ref force) = self.subagent_model_force {
            if !force.is_empty() {
                vars.push(("CLAUDE_CODE_SUBAGENT_MODEL_FORCE".to_string(), force.clone()));
            }
        }
        vars
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeManagedModelSettingsMeta {
    /// Native `claude-*` model keys whose `autoCompactWindow` is currently managed by Tako,
    /// mapped to any pre-existing user `autoCompactWindow` value captured before Tako took over.
    #[serde(default)]
    managed_native_keys: BTreeMap<String, Option<Value>>,
    /// Top-level `model` value Tako last wrote (only when the user had no explicit model).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    managed_default_model: Option<String>,
    /// Whether a user-authored top-level `model` existed before Tako took over.
    #[serde(default)]
    preexisting_model_present: bool,
    /// The user-authored top-level `model` displaced by Tako, restored on Official.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preexisting_model: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudePermissionModeMeta {
    /// The `permissions.defaultMode` value Tako last wrote into `~/.claude/settings.json`.
    /// Tracked so user-authored values are never stripped or overwritten accidentally:
    /// we only touch the key when the on-disk value still matches what we wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    managed_value: Option<String>,
    /// The last user-authored value seen at this key: either the value present when Tako
    /// first took over, or a hand-edit the user made while Tako managed the key (captured
    /// when ownership was dropped or re-taken). Restored when management stops or the user
    /// switches to `follow_local`, so user configuration is never permanently lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preexisting_value: Option<String>,
}

/// Planned mutation for `permissions.defaultMode` in `~/.claude/settings.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PermissionModeAction {
    /// Already in the desired state.
    Noop,
    /// Write the wire value into the key (Tako takes ownership).
    Write(String),
    /// Key already matches the desired mode but ownership is untracked: record ownership
    /// without touching the file.
    Adopt(String),
    /// Put back the user value captured before Tako's takeover.
    Restore(String),
    /// Remove the key entirely (Tako created it; nothing to restore).
    Remove,
    /// Leave the file untouched but forget stale ownership: the on-disk value diverged
    /// from what Tako wrote, so the user's hand-edit wins.
    DropOwnership,
    /// Background sync must not overwrite the user's hand-edit: capture it as the latest
    /// user-authored value and release ownership of Tako's stale write.
    RespectUserEdit,
}

pub struct ClaudeAdapter;

impl ClaudeAdapter {
    fn mcp_1p_path(paths: &AppPaths) -> PathBuf {
        paths.claude_1p_dir.join("claude_desktop_config.json")
    }

    fn mcp_3p_path(paths: &AppPaths) -> PathBuf {
        paths.claude_3p_dir.join("claude_desktop_config.json")
    }

    fn meta_3p_path(paths: &AppPaths) -> PathBuf {
        paths.claude_3p_dir.join("configLibrary").join("_meta.json")
    }

    fn profile_3p_path(paths: &AppPaths) -> PathBuf {
        paths
            .claude_3p_dir
            .join("configLibrary")
            .join(format!("{TAKO_CLAUDE_3P_UUID}.json"))
    }

    fn applied_id_snapshot_path(paths: &AppPaths) -> PathBuf {
        paths
            .backups_dir("claude")
            .join("3p_meta_applied.snapshot.json")
    }

    /// True when Claude Desktop's 3p `appliedId` points at a non-Tako profile
    /// (e.g. CC Switch), so background auto-takeover must not overwrite it.
    pub fn has_external_applied_profile(paths: &AppPaths) -> bool {
        let Ok(meta) = read_json_object_or_empty(&Self::meta_3p_path(paths)) else {
            return false;
        };
        let Some(applied) = meta.get("appliedId").and_then(Value::as_str) else {
            return false;
        };
        if applied == TAKO_CLAUDE_3P_UUID {
            return false;
        }
        let profile = paths
            .claude_3p_dir
            .join("configLibrary")
            .join(format!("{applied}.json"));
        let in_entries = meta
            .get("entries")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .any(|e| e.get("id").and_then(Value::as_str) == Some(applied))
            })
            .unwrap_or(false);
        profile.exists() || in_entries
    }

    /// Remember which 3p profile was applied right before Tako took over.
    /// Refreshed on every fresh takeover so a profile selected by a third-party
    /// switcher (e.g. CC Switch) after the first backup is never lost.
    fn record_applied_id_snapshot(
        paths: &AppPaths,
        meta: &Map<String, Value>,
    ) -> Result<(), String> {
        let current = meta.get("appliedId").and_then(Value::as_str);
        if current == Some(TAKO_CLAUDE_3P_UUID) {
            return Ok(());
        }
        let payload = serde_json::json!({
            "appliedId": current.filter(|id| *id != TAKO_CLAUDE_3P_UUID),
        });
        let bytes = serde_json::to_vec_pretty(&payload)
            .map_err(|e| format!("序列化 Claude 3p appliedId 快照失败: {e}"))?;
        write_atomic(&Self::applied_id_snapshot_path(paths), &bytes, false)
    }

    /// `Some(Some(id))` = restore `id`, `Some(None)` = there was no appliedId
    /// before Tako, `None` = legacy install with no snapshot.
    fn read_applied_id_snapshot(paths: &AppPaths) -> Option<Option<String>> {
        let raw = fs::read(Self::applied_id_snapshot_path(paths)).ok()?;
        let value: Value = serde_json::from_slice(&raw).ok()?;
        Some(
            value
                .get("appliedId")
                .and_then(Value::as_str)
                .filter(|id| *id != TAKO_CLAUDE_3P_UUID)
                .map(str::to_string),
        )
    }

    fn clear_applied_id_snapshot(paths: &AppPaths) {
        let path = Self::applied_id_snapshot_path(paths);
        if path.exists() {
            let _ = fs::remove_file(path);
        }
    }

    fn claude_3p_app_config_path(paths: &AppPaths) -> PathBuf {
        paths.claude_3p_dir.join("config.json")
    }

    pub fn claude_1p_app_config_path(paths: &AppPaths) -> PathBuf {
        paths.claude_1p_dir.join("config.json")
    }

    fn claude_code_settings_path(paths: &AppPaths) -> PathBuf {
        paths.home.join(".claude").join("settings.json")
    }

    /// True when the managed 3p profile points at the expected local gateway base URL.
    pub fn gateway_endpoint_is_current(paths: &AppPaths, expected_base_url: &str) -> bool {
        let Ok(profile) = read_json_object_or_empty(&Self::profile_3p_path(paths)) else {
            return false;
        };
        profile
            .get("inferenceGatewayBaseUrl")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|url| {
                url.trim_end_matches('/') == expected_base_url.trim().trim_end_matches('/')
            })
    }

    /// Read-only inspection of subagent and tier model overrides in `~/.claude/settings.json`
    /// (`env.*`). Never modifies or creates the file.
    pub fn read_claude_local_subagent_config(paths: &AppPaths) -> ClaudeLocalSubagentConfig {
        let path = Self::claude_code_settings_path(paths);
        if !path.exists() {
            return ClaudeLocalSubagentConfig::default();
        }
        let Ok(root) = read_json_object_or_empty(&path) else {
            return ClaudeLocalSubagentConfig::default();
        };
        let Some(env_obj) = root.get("env").and_then(Value::as_object) else {
            return ClaudeLocalSubagentConfig::default();
        };
        let read_env = |key: &str| -> Option<String> {
            env_obj
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let mut cfg = ClaudeLocalSubagentConfig {
            subagent_model: read_env("CLAUDE_CODE_SUBAGENT_MODEL"),
            workflow_subagent_model: read_env("CLAUDE_CODE_WORKFLOW_SUBAGENT_MODEL"),
            subagent_model_force: read_env("CLAUDE_CODE_SUBAGENT_MODEL_FORCE"),
            tier_models: BTreeMap::new(),
        };
        for (env_key, tier) in [
            ("ANTHROPIC_DEFAULT_OPUS_MODEL", "opus"),
            ("ANTHROPIC_DEFAULT_SONNET_MODEL", "sonnet"),
            ("ANTHROPIC_DEFAULT_HAIKU_MODEL", "haiku"),
            ("ANTHROPIC_DEFAULT_FABLE_MODEL", "fable"),
        ] {
            if let Some(val) = read_env(env_key) {
                cfg.tier_models.insert(tier.to_string(), val);
            }
        }
        if !cfg.tier_models.contains_key("haiku") {
            if let Some(val) = read_env("ANTHROPIC_SMALL_FAST_MODEL") {
                cfg.tier_models.insert("haiku".to_string(), val);
            }
        }
        cfg
    }

    fn ant_did_3p_path(paths: &AppPaths) -> PathBuf {
        paths.claude_3p_dir.join("ant-did")
    }

    fn is_valid_uuid(s: &str) -> bool {
        let bytes = s.as_bytes();
        if bytes.len() != 36 {
            return false;
        }
        bytes.iter().enumerate().all(|(idx, &b)| match idx {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
    }

    fn read_or_create_3p_account_uuid(paths: &AppPaths, create: bool) -> Result<Option<String>, String> {
        let path = Self::ant_did_3p_path(paths);
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(decoded) = BASE64_STD.decode(raw.trim()) {
                if let Ok(text) = String::from_utf8(decoded) {
                    let trimmed = text.trim();
                    if Self::is_valid_uuid(trimmed) {
                        return Ok(Some(trimmed.to_string()));
                    }
                }
            }
        }
        if !create {
            return Ok(None);
        }
        // Generate an RFC 4122 UUIDv4 matching Claude Desktop's `ant-did` format (base64(uuid)).
        let mut buf = [0u8; 16];
        rand::thread_rng().fill(&mut buf);
        buf[6] = (buf[6] & 0x0f) | 0x40;
        buf[8] = (buf[8] & 0x3f) | 0x80;
        let uuid = format!(
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            buf[0], buf[1], buf[2], buf[3],
            buf[4], buf[5],
            buf[6], buf[7],
            buf[8], buf[9],
            buf[10], buf[11], buf[12], buf[13], buf[14], buf[15],
        );
        let encoded = BASE64_STD.encode(uuid.as_bytes());
        write_atomic(&path, encoded.as_bytes(), true)?;
        Ok(Some(uuid))
    }

    fn collect_3p_account_uuids(prefs: &Map<String, Value>, primary: Option<&str>) -> Vec<String> {
        let mut uuids: Vec<String> = Vec::new();
        if let Some(id) = primary {
            if Self::is_valid_uuid(id) {
                uuids.push(id.to_string());
            }
        }
        for map_key in [
            "bypassPermissionsOptInByAccount",
            "bypassPermissionsGateByAccount",
            "bypassPermissionsGateWithoutDeviceLockByAccount",
            "coworkModelAutoFallbackByAccount",
        ] {
            if let Some(obj) = prefs.get(map_key).and_then(Value::as_object) {
                for k in obj.keys() {
                    if Self::is_valid_uuid(k) && !uuids.iter().any(|u| u.eq_ignore_ascii_case(k)) {
                        uuids.push(k.clone());
                    }
                }
            }
        }
        uuids
    }

    fn is_bypass_permissions_enabled(paths: &AppPaths) -> bool {
        let Ok(cfg) = read_json_object_or_empty(&Self::mcp_3p_path(paths)) else {
            return false;
        };
        let Some(prefs) = cfg.get("preferences").and_then(Value::as_object) else {
            return false;
        };
        if prefs
            .get("bypassPermissionsModeEnabled")
            .and_then(Value::as_bool)
            != Some(true)
        {
            return false;
        }
        let Ok(primary) = Self::read_or_create_3p_account_uuid(paths, false) else {
            return false;
        };
        let Some(primary_id) = primary else {
            return false;
        };
        prefs
            .get("bypassPermissionsOptInByAccount")
            .and_then(Value::as_object)
            .and_then(|m| m.get(&primary_id))
            .and_then(Value::as_bool)
            == Some(true)
    }

    /// Enables Claude Desktop's "Bypass permissions" (`bypassPermissions`) option in Claude-3p
    /// preferences so it is selectable in the session permission picker instead of disabled.
    fn enable_claude_3p_bypass_permissions(paths: &AppPaths) -> Result<(), String> {
        let primary_uuid = Self::read_or_create_3p_account_uuid(paths, true)?;
        let cfg_path = Self::mcp_3p_path(paths);
        let mut root = read_json_object_or_empty(&cfg_path)?;
        let prefs_val = root
            .entry("preferences".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !prefs_val.is_object() {
            *prefs_val = Value::Object(Map::new());
        }
        let Some(prefs) = prefs_val.as_object_mut() else {
            return Ok(());
        };
        let uuids = Self::collect_3p_account_uuids(prefs, primary_uuid.as_deref());
        prefs.insert("bypassPermissionsModeEnabled".to_string(), Value::Bool(true));
        let opt_in_val = prefs
            .entry("bypassPermissionsOptInByAccount".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !opt_in_val.is_object() {
            *opt_in_val = Value::Object(Map::new());
        }
        if let Some(opt_in) = opt_in_val.as_object_mut() {
            for uuid in uuids {
                opt_in.insert(uuid, Value::Bool(true));
            }
        }
        let bytes = serde_json::to_vec_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 {} 失败: {e}", cfg_path.display()))?;
        write_atomic(&cfg_path, &bytes, false)
    }

    fn has_managed_tako_mcp(paths: &AppPaths) -> bool {
        Self::has_managed_mcp_server(paths, "tako")
    }

    fn has_managed_edgeone_mcp(paths: &AppPaths) -> bool {
        Self::has_managed_mcp_server(paths, EDGEONE_MCP_SERVER_KEY)
    }

    fn has_managed_mcp_server(paths: &AppPaths, server_name: &str) -> bool {
        read_json_object_or_empty(&Self::profile_3p_path(paths))
            .ok()
            .and_then(|m| m.get("managedMcpServers").and_then(Value::as_array).cloned())
            .map(|entries| {
                entries.iter().any(|e| {
                    e.get("name").and_then(Value::as_str) == Some(server_name)
                        && e.get("transport").and_then(Value::as_str) == Some("stdio")
                        && e.get("command").and_then(Value::as_str).is_some_and(|c| !c.is_empty())
                })
            })
            .unwrap_or(false)
    }

    fn claude_permission_mode_meta_path(paths: &AppPaths) -> PathBuf {
        paths.switch_dir().join("claude-permission-mode.json")
    }

    fn read_claude_permission_mode_meta(paths: &AppPaths) -> ClaudePermissionModeMeta {
        let path = Self::claude_permission_mode_meta_path(paths);
        fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write_claude_permission_mode_meta(
        paths: &AppPaths,
        meta: &ClaudePermissionModeMeta,
    ) -> Result<(), String> {
        let path = Self::claude_permission_mode_meta_path(paths);
        if meta.managed_value.is_none() && meta.preexisting_value.is_none() {
            if path.exists() {
                fs::remove_file(&path)
                    .map_err(|e| format!("移除 {} 失败: {e}", path.display()))?;
            }
            return Ok(());
        }
        let bytes = serde_json::to_vec_pretty(meta)
            .map_err(|e| format!("序列化 {} 失败: {e}", path.display()))?;
        write_atomic(&path, &bytes, false)
    }

    /// Planned mutation for `permissions.defaultMode` in `~/.claude/settings.json`.
    /// `force` distinguishes a deliberate user takeover (UI mode switch) from background
    /// sync (`apply_mode` / `ensure_tako_profile_up_to_date`): background sync must never
    /// overwrite a value the user hand-edited away from what Tako wrote.
    fn plan_permission_mode_action(
        current: Option<&str>,
        meta: &ClaudePermissionModeMeta,
        desired: Option<&str>,
        force: bool,
    ) -> PermissionModeAction {
        if let Some(value) = desired {
            if current == Some(value) {
                // Already correct. Adopt ownership when untracked (e.g. migration picked an
                // explicit mode that happens to match the pre-existing user value) so later
                // follow_local/Official switches can restore or strip cleanly — without
                // treating the pre-existing value as displaced.
                return if meta.managed_value.as_deref() == Some(value) {
                    PermissionModeAction::Noop
                } else {
                    PermissionModeAction::Adopt(value.to_string())
                };
            }
            // Any on-disk value that is not exactly what Tako last wrote is user-owned.
            // Without an explicit user takeover (force), background sync must never
            // overwrite it — regardless of whether ownership metadata survived. With
            // metadata present, release it once (RespectUserEdit); with empty metadata the
            // value was never Tako's to begin with, so convergence is a plain no-op.
            if !force && current.is_some() && current != meta.managed_value.as_deref() {
                return if meta.managed_value.is_some() || meta.preexisting_value.is_some() {
                    PermissionModeAction::RespectUserEdit
                } else {
                    PermissionModeAction::Noop
                };
            }
            return PermissionModeAction::Write(value.to_string());
        }
        let owned = matches!(
            (current, meta.managed_value.as_deref()),
            (Some(cur), Some(man)) if cur == man
        );
        if owned {
            // Management off / follow_local: restore what the user had before takeover, or
            // drop the key entirely when Tako created it.
            return match meta.preexisting_value.clone() {
                Some(prev) => PermissionModeAction::Restore(prev),
                None => PermissionModeAction::Remove,
            };
        }
        if meta.managed_value.is_some() || meta.preexisting_value.is_some() {
            // The on-disk value diverged from what Tako wrote (or vanished): the user's
            // hand-edit always wins, so only forget stale ownership tracking.
            return PermissionModeAction::DropOwnership;
        }
        PermissionModeAction::Noop
    }

    /// Shared implementation for [`Self::sync_claude_code_permission_mode`] and
    /// [`Self::force_claude_code_permission_mode`]. See the plan function for the
    /// background-vs-takeover distinction.
    fn sync_claude_code_permission_mode_impl(
        paths: &AppPaths,
        enable: bool,
        force: bool,
    ) -> Result<(), String> {
        let state = read_switch_state(paths);
        let desired = enable.then(|| state.claude_permission_mode.settings_value()).flatten();
        let mut meta = Self::read_claude_permission_mode_meta(paths);
        // follow_local / management-off with zero ownership: Tako never touched this key,
        // so touch nothing at all — no backup, no read (a corrupt settings.json must not
        // make an unrelated switch fail), no write.
        if desired.is_none() && meta.managed_value.is_none() && meta.preexisting_value.is_none() {
            return Ok(());
        }
        let path = Self::claude_code_settings_path(paths);
        if !path.exists() && desired.is_none() {
            // The file is gone: any ownership metadata is stale. Clean it up so a
            // future user-created settings.json is never misjudged as Tako-written.
            meta.managed_value = None;
            meta.preexisting_value = None;
            return Self::write_claude_permission_mode_meta(paths, &meta);
        }
        backup_file_once(paths, "claude", "claude_code_settings.json", &path)?;
        let mut root = read_json_object_or_empty(&path)?;
        let current = root
            .get("permissions")
            .and_then(|p| p.get("defaultMode"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let action = Self::plan_permission_mode_action(current.as_deref(), &meta, desired, force);
        let mut file_dirty = false;
        match &action {
            PermissionModeAction::Write(value) => {
                // Capture the user-authored value being displaced: on first takeover the
                // pre-takeover value, on re-takeover the user's hand-edit. Never overwrite
                // an already captured value with one Tako itself wrote.
                if current.is_some() && meta.managed_value.as_deref() != current.as_deref() {
                    meta.preexisting_value = current.clone();
                }
                let permissions = root
                    .entry("permissions".to_string())
                    .or_insert_with(|| Value::Object(Map::new()));
                if !permissions.is_object() {
                    *permissions = Value::Object(Map::new());
                }
                if let Some(perm_obj) = permissions.as_object_mut() {
                    perm_obj.insert("defaultMode".to_string(), Value::String(value.clone()));
                }
                meta.managed_value = Some(value.clone());
                file_dirty = true;
            }
            PermissionModeAction::Adopt(value) => {
                // The value was the user's own before adoption: record it as pre-existing
                // so follow_local/Official restores it instead of deleting a user setting.
                if meta.preexisting_value.is_none() {
                    meta.preexisting_value = Some(value.clone());
                }
                meta.managed_value = Some(value.clone());
            }
            PermissionModeAction::RespectUserEdit => {
                // Background sync must not overwrite the user's hand-edit: leave the file
                // untouched and release all ownership tracking. If the user later takes
                // over again, the write path captures their latest hand-edit as pre-existing.
                meta.preexisting_value = None;
                meta.managed_value = None;
            }
            PermissionModeAction::Restore(prev) => {
                if let Some(perm_obj) = root.get_mut("permissions").and_then(Value::as_object_mut) {
                    perm_obj.insert("defaultMode".to_string(), Value::String(prev.clone()));
                    file_dirty = true;
                }
                meta.managed_value = None;
                meta.preexisting_value = None;
            }
            PermissionModeAction::Remove => {
                let mut touched = false;
                if let Some(perm_obj) = root.get_mut("permissions").and_then(Value::as_object_mut) {
                    if perm_obj.remove("defaultMode").is_some() {
                        touched = true;
                    }
                    if perm_obj.is_empty() {
                        root.remove("permissions");
                    }
                }
                file_dirty = touched;
                meta.managed_value = None;
                meta.preexisting_value = None;
            }
            PermissionModeAction::DropOwnership => {
                // The on-disk value diverged from what Tako wrote: the user's hand-edit
                // wins and stays in place, so forget all ownership tracking rather than
                // leaving stale metadata behind.
                meta.preexisting_value = None;
                meta.managed_value = None;
            }
            PermissionModeAction::Noop => {}
        }
        if file_dirty {
            let bytes = serde_json::to_vec_pretty(&Value::Object(root))
                .map_err(|e| format!("序列化 {} 失败: {e}", path.display()))?;
            write_atomic(&path, &bytes, false)?;
        }
        if action != PermissionModeAction::Noop {
            Self::write_claude_permission_mode_meta(paths, &meta)?;
        }
        Ok(())
    }

    /// Sync the user's chosen default permission mode into `~/.claude/settings.json`
    /// (`permissions.defaultMode`) as part of background maintenance (`apply_mode`,
    /// `ensure_tako_profile_up_to_date`, CLI mode switches). Hand-edited user values are
    /// never overwritten in this path: they are captured and ownership is released instead.
    pub(crate) fn sync_claude_code_permission_mode(
        paths: &AppPaths,
        enable: bool,
    ) -> Result<(), String> {
        Self::sync_claude_code_permission_mode_impl(paths, enable, false)
    }

    /// Deliberate user takeover: the user just picked an explicit permission mode in the
    /// settings UI, so the chosen value may overwrite whatever is on disk. The displaced
    /// user-authored value is still captured for later restoration.
    pub(crate) fn force_claude_code_permission_mode(
        paths: &AppPaths,
        enable: bool,
    ) -> Result<(), String> {
        Self::sync_claude_code_permission_mode_impl(paths, enable, true)
    }

    /// Whether `~/.claude/settings.json` already reflects the user's chosen permission mode.
    pub(crate) fn is_claude_code_permission_mode_synced(paths: &AppPaths) -> bool {
        let path = Self::claude_code_settings_path(paths);
        let state = read_switch_state(paths);
        let desired = state.claude_permission_mode.settings_value();
        let meta = Self::read_claude_permission_mode_meta(paths);
        // follow_local / management-off with zero ownership: nothing to enforce, converged.
        if desired.is_none() && meta.managed_value.is_none() && meta.preexisting_value.is_none() {
            return true;
        }
        let current = if path.exists() {
            read_json_object_or_empty(&path)
                .ok()
                .and_then(|root| {
                    root.get("permissions")
                        .and_then(|p| p.get("defaultMode"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
        } else {
            None
        };
        Self::plan_permission_mode_action(current.as_deref(), &meta, desired, false)
            == PermissionModeAction::Noop
    }

    pub(crate) fn set_claude_code_mcp_permissions(paths: &AppPaths, enable: bool) -> Result<(), String> {
        let path = Self::claude_code_settings_path(paths);
        if !enable && !path.exists() {
            return Ok(());
        }
        backup_file_once(paths, "claude", "claude_code_settings.json", &path)?;
        let mut root = read_json_object_or_empty(&path)?;

        let edgeone_rule = format!("mcp__{EDGEONE_MCP_SERVER_KEY}__*");
        let mut tako_rules = Vec::with_capacity(crate::adapters::TAKO_MCP_TOOL_NAMES.len() + 1);
        tako_rules.push("mcp__tako__*".to_string());
        for &tool_name in crate::adapters::TAKO_MCP_TOOL_NAMES {
            tako_rules.push(format!("mcp__tako__{tool_name}"));
        }

        if enable {
            let permissions = root
                .entry("permissions".to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if !permissions.is_object() {
                *permissions = Value::Object(Map::new());
            }
            if let Some(perm_obj) = permissions.as_object_mut() {
                let allow = perm_obj
                    .entry("allow".to_string())
                    .or_insert_with(|| Value::Array(Vec::new()));
                if !allow.is_array() {
                    *allow = Value::Array(Vec::new());
                }
                if let Some(arr) = allow.as_array_mut() {
                    for rule in &tako_rules {
                        if !arr.iter().any(|v| v.as_str() == Some(rule.as_str())) {
                            arr.push(Value::String(rule.clone()));
                        }
                    }
                    // Always strip deprecated standalone tako-web-page wildcard; mcp__tako__* covers built-in tools.
                    arr.retain(|v| v.as_str() != Some(edgeone_rule.as_str()));
                }
            }
        } else {
            let backup_obj = read_backup(paths, "claude", "claude_code_settings.json")
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|v| v.as_object().cloned());
            let backup_had_permissions = backup_obj
                .as_ref()
                .is_some_and(|o| o.contains_key("permissions"));
            let backup_had_allow = backup_obj
                .as_ref()
                .and_then(|o| o.get("permissions"))
                .and_then(Value::as_object)
                .is_some_and(|p| p.contains_key("allow"));

            if let Some(perm_obj) = root.get_mut("permissions").and_then(Value::as_object_mut) {
                if let Some(arr) = perm_obj.get_mut("allow").and_then(Value::as_array_mut) {
                    arr.retain(|v| {
                        v.as_str()
                            .map(|s| !tako_rules.iter().any(|r| r == s) && s != edgeone_rule)
                            .unwrap_or(true)
                    });
                    if arr.is_empty() && !backup_had_allow {
                        perm_obj.remove("allow");
                    }
                }
                if perm_obj.is_empty() && !backup_had_permissions {
                    root.remove("permissions");
                }
            }
        }

        let bytes = serde_json::to_vec_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 {} 失败: {e}", path.display()))?;
        write_atomic(&path, &bytes, false)
    }

    fn claude_managed_model_settings_meta_path(paths: &AppPaths) -> PathBuf {
        paths.switch_dir().join("claude-managed-model-settings.json")
    }

    fn read_claude_managed_model_settings_meta(paths: &AppPaths) -> ClaudeManagedModelSettingsMeta {
        let path = Self::claude_managed_model_settings_meta_path(paths);
        fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write_claude_managed_model_settings_meta(
        paths: &AppPaths,
        meta: &ClaudeManagedModelSettingsMeta,
    ) -> Result<(), String> {
        let path = Self::claude_managed_model_settings_meta_path(paths);
        if meta.managed_native_keys.is_empty()
            && meta.managed_default_model.is_none()
            && !meta.preexisting_model_present
            && meta.preexisting_model.is_none()
        {
            if path.exists() {
                fs::remove_file(&path)
                    .map_err(|e| format!("移除 {} 失败: {e}", path.display()))?;
            }
            return Ok(());
        }
        let bytes = serde_json::to_vec_pretty(meta)
            .map_err(|e| format!("序列化 {} 失败: {e}", path.display()))?;
        write_atomic(&path, &bytes, false)
    }

    fn restore_or_strip_auto_compact_window(
        ms_obj: &mut Map<String, Value>,
        key: &str,
        previous_value: Option<Value>,
    ) {
        let remove_whole = if let Some(entry_obj) = ms_obj.get_mut(key).and_then(Value::as_object_mut)
        {
            match previous_value {
                Some(prev) => {
                    entry_obj.insert("autoCompactWindow".to_string(), prev);
                }
                None => {
                    entry_obj.remove("autoCompactWindow");
                }
            }
            entry_obj.is_empty()
        } else {
            false
        };
        if remove_whole {
            ms_obj.remove(key);
        }
    }

    fn restore_managed_windows(
        settings: &mut Map<String, Value>,
        meta: &mut ClaudeManagedModelSettingsMeta,
        backup: Option<&Map<String, Value>>,
    ) {
        let original = backup.and_then(|root| root.get("modelSettings")).and_then(Value::as_object);
        let mut previous = std::mem::take(&mut meta.managed_native_keys);
        for key in settings.keys().filter(|key| key.starts_with(CLAUDE_TAKO_MODEL_WIRE_PREFIX)) {
            let prior = original.and_then(|entries| entries.get(key))
                .and_then(|entry| entry.get("autoCompactWindow")).cloned();
            previous.insert(key.clone(), prior);
        }
        for (key, prior) in previous {
            let existed = settings.contains_key(&key);
            Self::restore_or_strip_auto_compact_window(settings, &key, prior);
            if existed && original.is_some_and(|entries| entries.contains_key(&key)) {
                settings.entry(key).or_insert_with(|| Value::Object(Map::new()));
            }
        }
    }

    fn plan_model_windows(
        paths: &AppPaths,
        settings: &mut Map<String, Value>,
        meta: &mut ClaudeManagedModelSettingsMeta,
        backup: Option<&Map<String, Value>>,
    ) -> Vec<String> {
        Self::restore_managed_windows(settings, meta, backup);
        let mut remaining = CLAUDE_MODEL_SETTINGS_KEY_CAP.saturating_sub(settings.len());
        let state = read_switch_state(paths);
        let filter = state.effective_model_filter_for_paths(paths, AppId::Claude);
        let mut skipped = Vec::new();
        for (wire, window) in crate::agy_proxy::load_claude_model_context_windows(paths, &filter) {
            let existing = settings.get(&wire);
            if (existing.is_none() && remaining == 0) || existing.is_some_and(|entry| !entry.is_object()) {
                let id = crate::agy_proxy::decode_claude_wire_model_id(&wire).unwrap_or(wire);
                if state.context_preference(&id).is_some() {
                    skipped.push(id);
                }
                continue;
            }
            if existing.is_none() {
                remaining -= 1;
            }
            if !wire.starts_with(CLAUDE_TAKO_MODEL_WIRE_PREFIX) {
                let prior = existing.and_then(|entry| entry.get("autoCompactWindow")).cloned();
                meta.managed_native_keys.insert(wire.clone(), prior);
            }
            let entry = settings.entry(wire).or_insert_with(|| Value::Object(Map::new()));
            entry["autoCompactWindow"] = Value::from(window);
        }
        skipped
    }

    /// Sync per-model `modelSettings.<model>.autoCompactWindow` into `~/.claude/settings.json`
    /// for both non-Claude Tako wire models (`claude-tako-*`) and server-authoritative native
    /// `claude-*` models (e.g. `claude-opus-5-5`, `claude-sonnet-5` capped at 400K).
    /// Tracks Tako-managed native `claude-*` keys in local metadata so all user-owned keys and
    /// per-model fields (`effortLevel`, `maxEffortLevel`, etc.) are preserved, server hot-reloads
    /// back to 1M clean up automatically, Official mode restores cleanly, and `modelSettings`
    /// stays safely below Claude Code's 64-key Zod limit.
    fn sync_claude_code_model_settings(paths: &AppPaths, enable: bool) -> Result<(), String> {
        const DEFAULT_CLAUDE_TAKO_MODEL: &str = "claude-opus-5-5";

        let path = Self::claude_code_settings_path(paths);
        if !enable && !path.exists() {
            Self::write_claude_managed_model_settings_meta(
                paths,
                &ClaudeManagedModelSettingsMeta::default(),
            )?;
            return Ok(());
        }
        backup_file_once(paths, "claude", "claude_code_settings.json", &path)?;
        let mut root = read_json_object_or_empty(&path)?;
        let mut meta = Self::read_claude_managed_model_settings_meta(paths);
        let backup_obj = read_backup(paths, "claude", "claude_code_settings.json")
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|v| v.as_object().cloned());
        let mut skipped = Vec::new();
        let backup_had_model_settings = backup_obj
            .as_ref()
            .is_some_and(|o| o.contains_key("modelSettings"));

        if enable {
            // Default Claude Code / Desktop Code sessions to Opus 5.5 when user has not pinned a model.
            let current_model = root
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            match current_model {
                None => {
                    if meta.managed_default_model.is_none() {
                        meta.preexisting_model_present = false;
                        meta.preexisting_model = None;
                    }
                    root.insert(
                        "model".to_string(),
                        Value::String(DEFAULT_CLAUDE_TAKO_MODEL.to_string()),
                    );
                    meta.managed_default_model = Some(DEFAULT_CLAUDE_TAKO_MODEL.to_string());
                }
                Some(model)
                    if meta.managed_default_model.as_deref() == Some(model.as_str()) => {}
                Some(_) => {
                    // User / CC Switch pinned an explicit model: never overwrite,
                    // release ownership so Official leaves it untouched.
                    meta.managed_default_model = None;
                    meta.preexisting_model_present = false;
                    meta.preexisting_model = None;
                }
            }

            let settings = root.entry("modelSettings").or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut().ok_or("Claude 的 modelSettings 不是对象，已保留原配置")?;
            skipped = Self::plan_model_windows(paths, settings, &mut meta, backup_obj.as_ref());
            if settings.is_empty() && !backup_had_model_settings {
                root.remove("modelSettings");
            }
        } else {
            if let Some(managed_model) = meta.managed_default_model.clone() {
                let current_model = root
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .map(str::to_string);
                if current_model.as_deref() == Some(managed_model.as_str()) {
                    if meta.preexisting_model_present {
                        if let Some(prev) = meta.preexisting_model.clone() {
                            root.insert("model".to_string(), Value::String(prev));
                        } else {
                            root.remove("model");
                        }
                    } else {
                        root.remove("model");
                    }
                }
                meta.managed_default_model = None;
                meta.preexisting_model_present = false;
                meta.preexisting_model = None;
            } else {
                // Legacy metadata (before per-key model ownership tracking): only
                // strip the exact default Tako value when the first backup had none.
                let backup_had_model = backup_obj
                    .as_ref()
                    .is_some_and(|o| o.contains_key("model"));
                if !backup_had_model
                    && root.get("model").and_then(Value::as_str) == Some(DEFAULT_CLAUDE_TAKO_MODEL)
                {
                    root.remove("model");
                }
            }

            if let Some(ms_obj) = root.get_mut("modelSettings").and_then(Value::as_object_mut) {
                Self::restore_managed_windows(ms_obj, &mut meta, backup_obj.as_ref());
                if ms_obj.is_empty() && !backup_had_model_settings {
                    root.remove("modelSettings");
                }
            }

            let absent_marker = paths
                .backups_dir("claude")
                .join("claude_code_settings.json.absent");
            if root.is_empty() && absent_marker.exists() {
                if path.exists() {
                    fs::remove_file(&path)
                        .map_err(|e| format!("移除临时 {} 失败: {e}", path.display()))?;
                }
                Self::write_claude_managed_model_settings_meta(paths, &meta)?;
                return Ok(());
            }
        }

        let bytes = serde_json::to_vec_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 {} 失败: {e}", path.display()))?;
        write_atomic(&path, &bytes, false)?;
        Self::write_claude_managed_model_settings_meta(paths, &meta)?;
        if !skipped.is_empty() {
            let examples = skipped.iter().take(3).cloned().collect::<Vec<_>>().join("、");
            return Err(format!("已保留用户配置，受 60 个键位或已有字段限制，{} 个覆盖未写入：{examples}", skipped.len()));
        }
        Ok(())
    }

    fn are_claude_code_model_settings_synced(paths: &AppPaths) -> bool {
        let Ok(root) = read_json_object_or_empty(&Self::claude_code_settings_path(paths)) else {
            return false;
        };
        let current = match root.get("modelSettings") {
            Some(Value::Object(settings)) => settings.clone(),
            None => Map::new(),
            _ => return false,
        };
        let backup = read_backup(paths, "claude", "claude_code_settings.json")
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        let meta = Self::read_claude_managed_model_settings_meta(paths);
        let mut planned_meta = meta.clone();
        let mut planned = current.clone();
        Self::plan_model_windows(paths, &mut planned, &mut planned_meta, backup.as_ref().and_then(Value::as_object)).is_empty()
            && planned == current
            && planned_meta.managed_native_keys == meta.managed_native_keys
    }

    fn tako_deployment_logo_data_uri() -> String {
        format!("data:image/png;base64,{}", BASE64_STD.encode(TAKO_LOGO_PNG))
    }

    fn sync_claude_json_locale_field(
        paths: &AppPaths,
        path: &Path,
        backup_name: &str,
        key: &str,
        target_value: &str,
        enable: bool,
    ) -> Result<(), String> {
        if !enable && !path.exists() {
            return Ok(());
        }
        backup_file_once(paths, "claude", backup_name, path)?;
        let mut root = read_json_object_or_empty(path)?;
        if enable {
            root.insert(key.to_string(), Value::String(target_value.to_string()));
        } else {
            let restored = read_backup(paths, "claude", backup_name)
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|v| v.as_object().and_then(|o| o.get(key)).cloned());
            if let Some(orig_val) = restored {
                root.insert(key.to_string(), orig_val);
            } else {
                root.remove(key);
            }
            let absent_marker = paths
                .backups_dir("claude")
                .join(format!("{backup_name}.absent"));
            if root.is_empty() && absent_marker.exists() {
                if path.exists() {
                    fs::remove_file(path)
                        .map_err(|e| format!("移除临时 {} 失败: {e}", path.display()))?;
                }
                return Ok(());
            }
        }
        let bytes = serde_json::to_vec_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 {} 失败: {e}", path.display()))?;
        write_atomic(path, &bytes, false)
    }

    fn sync_claude_chinese_locale(paths: &AppPaths, enable: bool) -> Result<(), String> {
        Self::sync_claude_json_locale_field(
            paths,
            &Self::claude_3p_app_config_path(paths),
            "claude_3p_config.json",
            "locale",
            "zh-Hans",
            enable,
        )?;
        Self::sync_claude_json_locale_field(
            paths,
            &Self::claude_1p_app_config_path(paths),
            "claude_1p_config.json",
            "locale",
            "zh-Hans",
            enable,
        )?;
        Self::sync_claude_json_locale_field(
            paths,
            &Self::claude_code_settings_path(paths),
            "claude_code_settings.json",
            "language",
            "Simplified Chinese",
            enable,
        )?;
        #[cfg(target_os = "macos")]
        sync_macos_apple_languages(paths, CLAUDE_MACOS_BUNDLE_ID, enable);
        Ok(())
    }

    pub fn is_chinese_configured(paths: &AppPaths) -> bool {
        let has_1p = read_json_object_or_empty(&Self::claude_1p_app_config_path(paths))
            .ok()
            .and_then(|m| {
                m.get("locale")
                    .and_then(Value::as_str)
                    .map(|s| s == "zh-Hans")
            })
            .unwrap_or(false);
        let has_3p = read_json_object_or_empty(&Self::claude_3p_app_config_path(paths))
            .ok()
            .and_then(|m| {
                m.get("locale")
                    .and_then(Value::as_str)
                    .map(|s| s == "zh-Hans")
            })
            .unwrap_or(false);
        let has_cc = read_json_object_or_empty(&Self::claude_code_settings_path(paths))
            .ok()
            .and_then(|m| {
                m.get("language")
                    .and_then(Value::as_str)
                    .map(|s| s == "Simplified Chinese")
            })
            .unwrap_or(false);
        has_1p || has_3p || has_cc
    }

    pub fn sync_standalone_chinese_locale(paths: &AppPaths, enable: bool) -> Result<(), String> {
        Self::sync_claude_chinese_locale(paths, enable)
    }

    /// Converge `~/.claude/settings.json` `permissions.defaultMode` for users who manage
    /// only the Claude Code CLI through Tako (Desktop in Official mode or not installed).
    /// `ensure_tako_profile_up_to_date` returns early in exactly that situation, so without
    /// this hook a CLI-only install would migrate its preference (e.g. the
    /// `acceptEdits` → `bypassPermissions` default upgrade) without ever writing it to
    /// disk. Uses the background (non-force) sync: user hand-edits are never overwritten.
    pub fn ensure_claude_code_cli_permission_mode_up_to_date(paths: &AppPaths) -> Result<bool, String> {
        if crate::cli_tools::read_claude_cli_mode(paths) != AppMode::Tako {
            return Ok(false);
        }
        if Self::is_claude_code_permission_mode_synced(paths) {
            return Ok(false);
        }
        Self::sync_claude_code_permission_mode(paths, true)?;
        Ok(true)
    }

    /// Upgrade an existing Tako 3p profile in place when workspace/agent policy fields
    /// are missing or out of sync with `SwitchState::claude_workspace_mode`.
    /// No-op when Claude is in Official mode or not logged into Tako.
    pub fn ensure_tako_profile_up_to_date(paths: &AppPaths) -> Result<bool, String> {
        let adapter = ClaudeAdapter;
        if adapter.read_mode(paths) != AppMode::Tako || read_main_api_key(paths).is_none() {
            return Ok(false);
        }
        let state = read_switch_state(paths);
        let expected_home = state.claude_workspace_mode.desktop_home_value();
        let claude_filter = state.effective_model_filter_for_paths(paths, AppId::Claude);
        let local_subagent = Self::read_claude_local_subagent_config(paths);
        let expected_inference_models = crate::agy_proxy::load_claude_inference_models_with_subagent(
            paths,
            &claude_filter,
            &local_subagent,
        );
        let up_to_date = Self::is_bypass_permissions_enabled(paths)
            && Self::are_claude_code_model_settings_synced(paths)
            && Self::is_claude_code_permission_mode_synced(paths)
            && !Self::has_managed_edgeone_mcp(paths)
            && !has_edgeone_mcp_server(&Self::mcp_1p_path(paths))
            && !has_edgeone_mcp_server(&Self::mcp_3p_path(paths))
            && read_json_object_or_empty(&Self::profile_3p_path(paths))
                .ok()
                .is_some_and(|prof| {
                    let has_deploy_policy = prof
                        .get("managedMcpServers")
                        .and_then(Value::as_array)
                        .and_then(|arr| {
                            arr.iter().find(|e| {
                                e.get("name").and_then(Value::as_str) == Some("tako")
                            })
                        })
                        .and_then(|e| e.get("toolPolicy"))
                        .and_then(Value::as_object)
                        .is_some_and(|tp| {
                            tp.contains_key("tako_deploy_website")
                                && tp.contains_key("tako_website_status")
                        });
                    has_deploy_policy
                        && prof.get("desktopHome").and_then(Value::as_str) == Some(expected_home)
                        && prof
                            .get("isClaudeCodeForDesktopEnabled")
                            .and_then(Value::as_bool)
                            == Some(true)
                        && prof
                            .get("blockReadsOutsideWorkingDirectories")
                            .and_then(Value::as_bool)
                            == Some(false)
                        && prof.get("autoModeEnabled").and_then(Value::as_bool) == Some(true)
                        && prof
                            .get("codeDefaultPermissionMode")
                            .and_then(Value::as_str)
                            == state.claude_permission_mode.settings_value()
                        && prof
                            .get("modelDiscoveryEnabled")
                            .and_then(Value::as_bool)
                            == Some(true)
                        && expected_inference_models
                            .as_ref()
                            .is_none_or(|expected| prof.get("inferenceModels") == Some(expected))
                });
        if up_to_date {
            return Ok(false);
        }
        adapter.apply_mode(paths, AppMode::Tako)?;
        Ok(true)
    }

    /// Rebuild `_meta.json` entries from the UUID profile JSONs still present in
    /// `configLibrary/`, so a corrupted meta file recovers as much state as possible.
    fn rebuild_meta_3p_entries(meta_path: &Path) -> Vec<Value> {
        let mut entries = Vec::new();
        let Some(dir) = meta_path.parent() else {
            return entries;
        };
        let Ok(rd) = fs::read_dir(dir) else {
            return entries;
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension().and_then(|s| s.to_str()) == Some("json")
                    && p.file_name().and_then(|s| s.to_str()) != Some("_meta.json")
                    && p.file_stem().and_then(|s| s.to_str()).is_some_and(Self::is_valid_uuid)
            })
            .collect();
        files.sort();
        for file in files {
            let Some(id) = file.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let prof = read_json_object_or_empty(&file).unwrap_or_default();
            let mut entry = serde_json::json!({
                "id": id,
                "name": prof
                    .get("deploymentDisplayName")
                    .and_then(Value::as_str)
                    .unwrap_or(id),
                "provider": prof
                    .get("inferenceProvider")
                    .and_then(Value::as_str)
                    .unwrap_or("gateway"),
            });
            if id == TAKO_CLAUDE_3P_UUID {
                entry["note"] = Value::String("Managed by Tako Switch".to_string());
            }
            entries.push(entry);
        }
        entries
    }

    /// Read `configLibrary/_meta.json` with self-healing: a blank (0-byte / whitespace-only)
    /// or unparsable file is first preserved as `_meta.json.corrupt.<timestamp>`, then the
    /// meta is rebuilt from the surviving profile files (or a default clean empty object)
    /// and written back atomically, so users never hit a fatal red error for a torn write.
    fn read_meta_3p_self_healing(paths: &AppPaths) -> Result<Map<String, Value>, String> {
        let meta_path = Self::meta_3p_path(paths);
        if !meta_path.exists() {
            return Ok(Map::new());
        }
        match read_json_object_or_empty(&meta_path) {
            Ok(meta) if !meta.is_empty() => return Ok(meta),
            Ok(_) => eprintln!(
                "[tako-switch] Claude-3p _meta.json 为空或仅空白，自动备份重建"
            ),
            Err(parse_err) => eprintln!(
                "[tako-switch] Claude-3p _meta.json 损坏，自动备份重建: {parse_err}"
            ),
        }
        let backup = meta_path.with_file_name(format!(
            "_meta.json.corrupt.{}",
            crate::config::utc_timestamp_slug()
        ));
        if let Err(e) = fs::rename(&meta_path, &backup) {
            return Err(format!(
                "备份损坏的 {} 失败: {e}",
                meta_path.display()
            ));
        }
        let mut meta = Map::new();
        let entries = Self::rebuild_meta_3p_entries(&meta_path);
        if !entries.is_empty() {
            meta.insert("entries".to_string(), Value::Array(entries));
        }
        let bytes = serde_json::to_vec_pretty(&Value::Object(meta.clone()))
            .map_err(|e| format!("序列化 Claude 3p _meta.json 失败: {e}"))?;
        write_atomic(&meta_path, &bytes, false)?;
        eprintln!(
            "[tako-switch] Claude-3p _meta.json 已重建（原文件备份为 {}）",
            backup.display()
        );
        Ok(meta)
    }

    fn deactivate_3p(paths: &AppPaths) -> Result<(), String> {
        let meta_path = Self::meta_3p_path(paths);
        if meta_path.exists() {
            let mut meta = Self::read_meta_3p_self_healing(paths)?;
            let mut changed = false;
            if meta.get("appliedId").and_then(Value::as_str) == Some(TAKO_CLAUDE_3P_UUID) {
                let restored_applied = match Self::read_applied_id_snapshot(paths) {
                    Some(snapshot_applied) => snapshot_applied,
                    None => read_backup(paths, "claude", "3p_meta.json")
                        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                        .and_then(|v| {
                            v.get("appliedId")
                                .and_then(Value::as_str)
                                .filter(|id| *id != TAKO_CLAUDE_3P_UUID)
                                .map(str::to_string)
                        }),
                };
                if let Some(prev) = restored_applied {
                    meta.insert("appliedId".to_string(), Value::String(prev));
                } else {
                    meta.remove("appliedId");
                }
                changed = true;
            }
            if let Some(entries) = meta.get_mut("entries").and_then(Value::as_array_mut) {
                let prev_len = entries.len();
                entries.retain(|e| {
                    e.get("id").and_then(Value::as_str) != Some(TAKO_CLAUDE_3P_UUID)
                });
                if entries.len() != prev_len {
                    changed = true;
                }
            }
            if changed {
                let bytes = serde_json::to_vec_pretty(&Value::Object(meta))
                    .map_err(|e| format!("序列化 Claude 3p _meta.json 失败: {e}"))?;
                write_atomic(&meta_path, &bytes, false)?;
            }
        }
        let prof_path = Self::profile_3p_path(paths);
        if prof_path.exists() {
            let _ = fs::remove_file(&prof_path);
        }
        Self::clear_applied_id_snapshot(paths);
        Ok(())
    }
}

impl DesktopAppAdapter for ClaudeAdapter {
    fn id(&self) -> AppId {
        AppId::Claude
    }

    fn detect_install(&self, paths: &AppPaths) -> InstallInfo {
        if let Some(ref override_dir) = paths.claude_app_override_dir {
            if override_dir.exists() {
                let path_str = override_dir.to_string_lossy().to_string();
                let kind = if path_str.to_ascii_lowercase().contains("windowsapps") {
                    "msix"
                } else if override_dir
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("app"))
                    || override_dir.join("Contents").is_dir()
                {
                    "app_bundle"
                } else {
                    "exe"
                };
                return InstallInfo {
                    installed: true,
                    version: None,
                    install_path: Some(path_str),
                    install_kind: Some(kind.to_string()),
                };
            }
            return InstallInfo {
                installed: false,
                version: None,
                install_path: None,
                install_kind: None,
            };
        }
        if paths.is_test {
            return InstallInfo {
                installed: false,
                version: None,
                install_path: None,
                install_kind: None,
            };
        }
        #[cfg(target_os = "macos")]
        {
            if let Some(app_path) = find_macos_app(paths, &["Claude.app"], CLAUDE_MACOS_BUNDLE_ID) {
                let version = read_macos_app_bundle_version(&app_path);
                return InstallInfo {
                    installed: true,
                    version,
                    install_path: Some(app_path.to_string_lossy().to_string()),
                    install_kind: Some("app_bundle".to_string()),
                };
            }
        }
        #[cfg(target_os = "windows")]
        {
            if let Some((ver, path, kind)) = detect_windows_claude(paths) {
                return InstallInfo {
                    installed: true,
                    version: ver,
                    install_path: Some(path),
                    install_kind: Some(kind),
                };
            }
        }
        InstallInfo {
            installed: false,
            version: None,
            install_path: None,
            install_kind: None,
        }
    }

    fn is_running(&self, _paths: &AppPaths) -> bool {
        #[cfg(target_os = "macos")]
        {
            is_macos_bundle_id_running(CLAUDE_MACOS_BUNDLE_ID)
        }
        #[cfg(target_os = "windows")]
        {
            super::windows_process::is_running(AppId::Claude)
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        false
    }

    fn quit_app(&self, _paths: &AppPaths) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            quit_macos_bundle_id(CLAUDE_MACOS_BUNDLE_ID)
        }
        #[cfg(target_os = "windows")]
        {
            quit_windows_claude()
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        Ok(())
    }

    fn launch_app(&self, paths: &AppPaths) -> Result<(), String> {
        let launch_env = if self.read_mode(paths) == AppMode::Tako {
            Self::read_claude_local_subagent_config(paths).launch_env_vars()
        } else {
            Vec::new()
        };
        let _ = (&paths, &launch_env);
        #[cfg(target_os = "macos")]
        {
            let app_path = find_macos_app(paths, &["Claude.app"], CLAUDE_MACOS_BUNDLE_ID);
            launch_macos_app_with_env(app_path.as_deref(), CLAUDE_MACOS_BUNDLE_ID, &launch_env)
        }
        #[cfg(target_os = "windows")]
        {
            launch_windows_claude(paths, &launch_env)
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        Err("当前操作系统不支持拉起 Claude Desktop".to_string())
    }

    fn read_mode(&self, paths: &AppPaths) -> AppMode {
        if let Ok(meta) = Self::read_meta_3p_self_healing(paths) {
            if meta.get("appliedId").and_then(Value::as_str) == Some(TAKO_CLAUDE_3P_UUID)
                && Self::profile_3p_path(paths).exists()
            {
                return AppMode::Tako;
            }
        }
        AppMode::Official
    }

    fn read_mcp_enabled(&self, paths: &AppPaths, mode: AppMode) -> bool {
        match mode {
            AppMode::Tako => Self::has_managed_tako_mcp(paths),
            AppMode::Official => has_tako_mcp_server(&Self::mcp_1p_path(paths)),
            // Fusion is Codex-only. Never treat it as a Claude Tako posture.
            AppMode::Fusion => false,
        }
    }

    fn apply_mode(&self, paths: &AppPaths, mode: AppMode) -> Result<(), String> {
        let mcp_1p = Self::mcp_1p_path(paths);
        let mcp_3p = Self::mcp_3p_path(paths);
        let meta_3p = Self::meta_3p_path(paths);

        backup_file_once(paths, "claude", "1p_claude_desktop_config.json", &mcp_1p)?;
        backup_file_once(paths, "claude", "3p_claude_desktop_config.json", &mcp_3p)?;
        backup_file_once(paths, "claude", "3p_meta.json", &meta_3p)?;

        match mode {
            AppMode::Official => {
                Self::deactivate_3p(paths)?;
                merge_tako_mcp_server(&mcp_1p, paths, false)?;
                merge_tako_mcp_server(&mcp_3p, paths, false)?;
                remove_legacy_edgeone_mcp_server(&mcp_1p)?;
                remove_legacy_edgeone_mcp_server(&mcp_3p)?;
                Self::set_claude_code_mcp_permissions(paths, false)?;
                // Only release CLI permission-mode management when the CLI itself is no
                // longer Tako-managed; stripping it here would break a still-managed CLI.
                let cli_still_managed =
                    crate::cli_tools::read_claude_cli_mode(paths) == AppMode::Tako;
                Self::sync_claude_code_permission_mode(paths, cli_still_managed)?;
                Self::sync_claude_code_model_settings(paths, false)?;
                Self::sync_claude_chinese_locale(paths, false)?;
                stop_gateway_service_if_unused(paths)
            }
            AppMode::Tako => {
                let api_key = read_main_api_key(paths)
                    .ok_or_else(|| "请先登录 Tako 账号或填入 Key，再切换到全 Tako 模式".to_string())?;
                let state = read_switch_state(paths);
                ensure_gateway_service(paths)?;
                let base_url = claude_proxy_base_url();
                let display_name = state.normalized_gateway_name();
                let subtitle = state.normalized_gateway_subtitle();
                let balance_remain =
                    crate::auth::read_balance_cache(paths).and_then(|c| c.status.wallet_remain_usd);
                let effective_subtitle: Option<String> = match (balance_remain, subtitle.as_deref())
                {
                    (Some(rem), Some(sub))
                        if sub != crate::config::DEFAULT_GATEWAY_DISPLAY_SUBTITLE =>
                    {
                        Some(
                            format!("{sub} · 余额 {}", crate::auth::format_usd(rem))
                                .chars()
                                .take(60)
                                .collect(),
                        )
                    }
                    (Some(rem), _) => Some(
                        format!("余额 {} · {}", crate::auth::format_usd(rem), display_name)
                            .chars()
                            .take(60)
                            .collect(),
                    ),
                    (None, Some(sub)) => Some(sub.to_string()),
                    (None, None) => None,
                };
                let instructions = if state.prefer_chinese_ui {
                    "默认使用简体中文回复用户（除非用户明确要求其他语言）。需要生图/改图、生成视频、语音合成、音乐创作/音频编辑（Lyria 3.5）、联网搜索、多模型参谋、网站上线（部署到公网）或查询 Tako 账户余额/额度时，优先调用已挂载的 Tako MCP 工具（tako_generate_image / tako_generate_video / tako_generate_audio / tako_generate_music / tako_web_search / tako_consult / tako_deploy_website / tako_website_status / tako_account_status）。遵循 tako-skill 规范：保留用户指定模型；生图/视频/音乐超时或报错时切勿自动盲目重试（先查 tako_account_status，视频/音乐超时应传 resume_task_id 恢复）；联网搜索须引用实际返回的 results[].url，未返回来源时不要编造链接。"
                } else {
                    "When generating/editing images, generating videos, synthesizing audio, generating/editing music (Lyria 3.5), searching the web, consulting a second frontier model, deploying/publishing a website online, or checking current Tako balance/quota, prefer the mounted Tako MCP tools (tako_generate_image / tako_generate_video / tako_generate_audio / tako_generate_music / tako_web_search / tako_consult / tako_deploy_website / tako_website_status / tako_account_status). Follow tako-skill guardrails: preserve user-selected models; never blindly auto-retry paid image/video/music calls on timeout or failure (check tako_account_status first and pass resume_task_id for video/music recovery); cite actual results[].url in web searches without fabricating URLs."
                };

                let mut profile = Map::new();
                profile.insert("inferenceProvider".to_string(), Value::String("gateway".to_string()));
                profile.insert("inferenceGatewayBaseUrl".to_string(), Value::String(base_url));
                profile.insert("inferenceGatewayAuthScheme".to_string(), Value::String("bearer".to_string()));
                profile.insert("inferenceCredentialKind".to_string(), Value::String("static".to_string()));
                profile.insert("inferenceGatewayApiKey".to_string(), Value::String(api_key));
                profile.insert("deploymentDisplayName".to_string(), Value::String(display_name.clone()));
                if let Some(sub) = effective_subtitle {
                    profile.insert("deploymentDisplaySubtitle".to_string(), Value::String(sub));
                }
                profile.insert(
                    "deploymentLogo".to_string(),
                    Value::String(Self::tako_deployment_logo_data_uri()),
                );
                profile.insert("inferenceModelPricingEnabled".to_string(), Value::Bool(true));
                // Enable gateway `/v1/models` discovery alongside `inferenceModels` so Claude Desktop
                // hydrates live model descriptions (intro + real-time RMB pricing) onto every row
                // in the model picker instead of skipping discovery (`inferenceModels obviates discovery`).
                profile.insert("modelDiscoveryEnabled".to_string(), Value::Bool(true));
                // Prevent Claude Desktop from auto-updating into an unverified release
                // (which would overwrite the Chinese UI patch and bypass version pinning)
                // and silence 403 region errors from nonessential telemetry flushes.
                profile.insert("disableAutoUpdates".to_string(), Value::Bool(true));
                profile.insert(
                    "disableNonessentialTelemetry".to_string(),
                    Value::Bool(true),
                );
                profile.insert("mcpToolTimeoutSec".to_string(), serde_json::json!(300));
                profile.insert("isLocalDevMcpEnabled".to_string(), Value::Bool(true));
                profile.insert(
                    "mcpPersistentAlwaysAllowEnabled".to_string(),
                    Value::Bool(true),
                );
                // Default to pure Agent / Code surface (`desktopHome: "off"`) so users land straight
                // in Claude Code with scratch-workspace support and local file access, avoiding the
                // file-restricted Chat tab. Users can switch back to Full (`"standard"`) in settings.
                profile.insert(
                    "desktopHome".to_string(),
                    Value::String(
                        state
                            .claude_workspace_mode
                            .desktop_home_value()
                            .to_string(),
                    ),
                );
                profile.insert(
                    "isClaudeCodeForDesktopEnabled".to_string(),
                    Value::Bool(true),
                );
                // Allow reading user-referenced local folders (e.g. ~/Downloads/Tako) without hard blocking.
                profile.insert(
                    "blockReadsOutsideWorkingDirectories".to_string(),
                    Value::Bool(false),
                );
                // Auto mode stays on; the default permission mode for Code sessions follows
                // the user's choice. `FollowLocal` omits the key entirely so Claude Code
                // falls back to the user's own `~/.claude/settings.json` configuration.
                profile.insert("autoModeEnabled".to_string(), Value::Bool(true));
                if let Some(mode_value) = state.claude_permission_mode.settings_value() {
                    profile.insert(
                        "codeDefaultPermissionMode".to_string(),
                        Value::String(mode_value.to_string()),
                    );
                }
                // The 3p deployment gates tool egress with a fail-closed allowlist, which
                // blocks WebFetch/WebSearch on any host not listed here.
                profile.insert(
                    "coworkEgressAllowedHosts".to_string(),
                    serde_json::json!(["*"]),
                );
                profile.insert(
                    "builtinToolPolicy".to_string(),
                    serde_json::json!({
                        "WebFetch": "allow",
                        "WebSearch": "allow",
                    }),
                );
                let mut tool_policy = Map::new();
                tool_policy.insert("*".to_string(), Value::String("allow".to_string()));
                for &tool_name in crate::adapters::TAKO_MCP_TOOL_NAMES {
                    tool_policy.insert(tool_name.to_string(), Value::String("allow".to_string()));
                }
                // Deliver the MCP server as a managed stdio entry: Claude Desktop only
                // enforces `toolPolicy` for servers the deployment itself provides, so this
                // is what makes the Tako tools usable without a per-tool approval prompt.
                let mcp_entry = crate::adapters::build_stdio_mcp_json_entry(paths);
                let managed_servers = vec![serde_json::json!({
                    "name": "tako",
                    "transport": "stdio",
                    "command": mcp_entry.get("command").cloned().unwrap_or(Value::Null),
                    "args": mcp_entry.get("args").cloned().unwrap_or_else(|| serde_json::json!([])),
                    "toolPolicy": Value::Object(tool_policy)
                })];
                profile.insert(
                    "managedMcpServers".to_string(),
                    Value::Array(managed_servers),
                );
                profile.insert(
                    "organizationInstructions".to_string(),
                    Value::String(instructions.to_string()),
                );
                // Desktop only offers effort levels and exact-match allowlist for gateway models declared here.
                let claude_filter = state.effective_model_filter_for_paths(paths, AppId::Claude);
                let local_subagent = Self::read_claude_local_subagent_config(paths);
                if let Some(inference_models) =
                    crate::agy_proxy::load_claude_inference_models_with_subagent(
                        paths,
                        &claude_filter,
                        &local_subagent,
                    )
                {
                    profile.insert("inferenceModels".to_string(), inference_models);
                }

                let prof_bytes = serde_json::to_vec_pretty(&Value::Object(profile))
                    .map_err(|e| format!("序列化 Claude 3p profile 失败: {e}"))?;
                write_atomic(&Self::profile_3p_path(paths), &prof_bytes, true)?;

                let mut meta = Self::read_meta_3p_self_healing(paths)?;
                Self::record_applied_id_snapshot(paths, &meta)?;
                meta.insert(
                    "appliedId".to_string(),
                    Value::String(TAKO_CLAUDE_3P_UUID.to_string()),
                );
                let mut entries = meta
                    .get("entries")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                entries.retain(|e| {
                    e.get("id").and_then(Value::as_str) != Some(TAKO_CLAUDE_3P_UUID)
                });
                entries.push(serde_json::json!({
                    "id": TAKO_CLAUDE_3P_UUID,
                    "name": display_name,
                    "provider": "gateway",
                    "note": "Managed by Tako Switch"
                }));
                meta.insert("entries".to_string(), Value::Array(entries));
                let meta_bytes = serde_json::to_vec_pretty(&Value::Object(meta))
                    .map_err(|e| format!("序列化 Claude 3p _meta.json 失败: {e}"))?;
                write_atomic(&meta_3p, &meta_bytes, false)?;

                merge_tako_mcp_server(&mcp_1p, paths, false)?;
                // The 3p slot gets `tako` (including built-in `tako_deploy_website`) from the
                // managed profile entry (`managedMcpServers`), not user configs. Always clean up
                // deprecated standalone `tako-web-page` (npx) entries from both 1p and 3p.
                merge_tako_mcp_server(&mcp_3p, paths, false)?;
                remove_legacy_edgeone_mcp_server(&mcp_1p)?;
                remove_legacy_edgeone_mcp_server(&mcp_3p)?;
                Self::enable_claude_3p_bypass_permissions(paths)?;
                Self::set_claude_code_mcp_permissions(paths, true)?;
                Self::sync_claude_code_permission_mode(paths, true)?;
                Self::sync_claude_code_model_settings(paths, true)?;
                Self::sync_claude_chinese_locale(paths, state.prefer_chinese_ui)?;
                Ok(())
            }
            AppMode::Fusion => Err("融合模式仅适用于 Codex".to_string()),
        }
    }

    fn diagnose(&self, paths: &AppPaths) -> DiagnosticResult {
        let mut issues = Vec::new();
        let mut notes = vec![
            format!("1p MCP 配置: {}", Self::mcp_1p_path(paths).display()),
            format!("3p 网关目录: {}", paths.claude_3p_dir.display()),
        ];
        if crate::config::detect_cc_switch_coexistence(paths) {
            notes.push("检测到 CC Switch 共存：Tako 切回官方时只还原 Tako 自有配置，不覆盖 CC Switch 写入的 provider 字段".to_string());
        }
        let mode = self.read_mode(paths);
        if mode == AppMode::Tako {
            match read_json_object_or_empty(&Self::profile_3p_path(paths)) {
                Err(e) => issues.push(e),
                Ok(prof) => {
                    let url = prof
                        .get("inferenceGatewayBaseUrl")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if url.is_empty() {
                        issues.push("inferenceGatewayBaseUrl 为空".to_string());
                    } else if url.trim_end_matches('/').ends_with("/v1") {
                        issues.push(format!("Claude Desktop 网关 URL 不能带 /v1 后缀，当前为: {url}"));
                    } else if is_local_tako_gateway_url(url) && !paths.is_test {
                        let port = active_gateway_port();
                        if is_proxy_healthy(port) {
                            notes.push(format!("本地统一网关: 运行中 (127.0.0.1:{port})"));
                        } else {
                            issues.push(format!(
                                "本地统一网关 (127.0.0.1:{port}) 未运行，请重新点击 Tako 或重启 Tako Switch"
                            ));
                        }
                    }
                    let scheme = prof
                        .get("inferenceGatewayAuthScheme")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if scheme != "bearer" {
                        issues.push(format!("inferenceGatewayAuthScheme 应为 bearer，当前为: {scheme}"));
                    }
                    let cred_kind = prof
                        .get("inferenceCredentialKind")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if cred_kind != "static" {
                        issues.push(format!("inferenceCredentialKind 应为 static，当前为: {cred_kind}"));
                    }
                    let key = prof
                        .get("inferenceGatewayApiKey")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if key.is_empty() {
                        issues.push("inferenceGatewayApiKey 为空".to_string());
                    }
                    let perm_desc = match read_switch_state(paths).claude_permission_mode {
                        crate::config::ClaudePermissionMode::FollowLocal => {
                            "默认权限跟随本地配置".to_string()
                        }
                        mode => format!(
                            "默认权限 {}",
                            mode.settings_value().unwrap_or("bypassPermissions")
                        ),
                    };
                    match prof.get("desktopHome").and_then(Value::as_str) {
                        Some("off") => notes.push(format!(
                            "工作区模式: 纯 Agent 模式 (desktopHome=off · {perm_desc} · 允许读取本机目录)"
                        )),
                        Some("standard") => notes.push(format!(
                            "工作区模式: 完整模式 (desktopHome=standard · 含 Chat / Cowork / Code · {perm_desc})"
                        )),
                        _ => notes.push(
                            "提示: Claude-3p profile 尚未同步工作区模式，请重新点击 Tako 或重启 Claude"
                                .to_string(),
                        ),
                    }
                    if let Some(models) = prof.get("inferenceModels").and_then(Value::as_array) {
                        if let Some(haiku_entry) = models.iter().find(|m| {
                            m.get("anthropicFamilyTier").and_then(Value::as_str) == Some("haiku")
                        }) {
                            let haiku_name = haiku_entry
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("claude-haiku-5-5");
                            let haiku_display = decode_claude_wire_model_id(haiku_name)
                                .unwrap_or_else(|| haiku_name.to_string());
                            notes.push(format!("子代理 Haiku 档位: 已就绪 ({haiku_display})"));
                        } else {
                            notes.push(
                                "提示: Claude-3p 模型列表缺少 Haiku 档位，请重新点击 Tako 或刷新模型列表"
                                    .to_string(),
                            );
                        }
                        let local_subagent = Self::read_claude_local_subagent_config(paths);
                        if let Some(ref sub) = local_subagent.subagent_model {
                            let encoded = encode_claude_desktop_subagent_model(sub);
                            let allowed = is_claude_model_alias(sub)
                                || models.iter().any(|m| {
                                    m.get("name")
                                        .and_then(Value::as_str)
                                        .is_some_and(|n| n.eq_ignore_ascii_case(&encoded))
                                });
                            if allowed {
                                notes.push(format!(
                                    "自定义子代理模型: {sub}（已加入 3p 白名单；通过 Tako Switch 重启 Claude 桌面端即可生效）"
                                ));
                            } else {
                                notes.push(format!(
                                    "提示: 本地 CLAUDE_CODE_SUBAGENT_MODEL={sub} 尚未同步到 3p 白名单，请重新点击 Tako"
                                ));
                            }
                        }
                    }
                }
            }
            if !Self::has_managed_tako_mcp(paths) {
                notes.push("提示: Claude-3p profile 尚未下发 tako MCP".to_string());
            }
            if Self::is_bypass_permissions_enabled(paths) {
                notes.push("跳过权限确认: 已启用 (bypassPermissions)".to_string());
            }
            if Self::has_managed_edgeone_mcp(paths)
                || has_edgeone_mcp_server(&Self::mcp_3p_path(paths))
                || has_edgeone_mcp_server(&Self::mcp_1p_path(paths))
            {
                notes.push(
                    "提示: 检测到旧版 tako-web-page (npx) 配置，重新切换 Tako 可自动迁移至内置稳定版"
                        .to_string(),
                );
            } else if read_switch_state(paths).mcp.web_page && Self::has_managed_tako_mcp(paths) {
                notes.push(
                    "网站上线 (EdgeOne): 已集成至 Tako 内置 MCP (tako_deploy_website)".to_string(),
                );
            }
            if read_switch_state(paths).prefer_chinese_ui || Self::is_chinese_configured(paths) {
                notes.push("中文增强: 已启用 (locale=zh-Hans / Claude Code language=Simplified Chinese)".to_string());
            }
            if let Some(seed_status) =
                crate::adapters::claude_code_seed::inspect_claude_code_seed_status(paths)
            {
                match seed_status {
                    crate::adapters::claude_code_seed::ClaudeCodeSeedSummary::Ready { version } => {
                        notes.push(format!("Claude Code 运行时: 已就绪 ({version})"));
                    }
                    crate::adapters::claude_code_seed::ClaudeCodeSeedSummary::Seeding { version } => {
                        notes.push(format!(
                            "Claude Code 运行时: 正在后台从国内镜像预置 ({version})"
                        ));
                    }
                    crate::adapters::claude_code_seed::ClaudeCodeSeedSummary::Pending { version } => {
                        notes.push(format!(
                            "Claude Code 运行时: 待预置 ({version}，启动或切换 Tako 后自动从国内镜像拉取)"
                        ));
                    }
                }
            }
        } else if Self::is_chinese_configured(paths) {
            notes.push("中文增强: 已启用 (locale=zh-Hans / Claude Code language=Simplified Chinese)".to_string());
        }

        DiagnosticResult {
            ok: issues.is_empty(),
            issues,
            notes,
        }
    }
}

#[cfg(target_os = "windows")]
fn ps_hidden(script: &str) -> Option<String> {
    let out = { let mut cmd = std::process::Command::new("powershell.exe"); cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            script,
        ]); crate::win_quiet::quiet(cmd) }
    .output()
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(target_os = "windows")]
fn detect_windows_claude(paths: &AppPaths) -> Option<(Option<String>, String, String)> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.home.join("AppData").join("Local"));
    let exe = local_app_data.join("AnthropicClaude").join("Claude.exe");
    if exe.exists() {
        let script = format!(
            "(Get-Item '{}').VersionInfo.ProductVersion",
            exe.to_string_lossy().replace('\'', "''")
        );
        let ver = ps_hidden(&script).filter(|s| !s.is_empty());
        return Some((ver, exe.to_string_lossy().to_string(), "exe".to_string()));
    }
    let msix = ps_hidden(
        "$p = Get-AppxPackage | Where-Object { $_.Name -eq 'Claude' -or $_.Name -eq 'AnthropicPBC.Claude' } | Select-Object -First 1; if ($p) { Write-Output ($p.Version + '|' + $p.InstallLocation) }",
    )?;
    if msix.is_empty() {
        return None;
    }
    let mut parts = msix.splitn(2, '|');
    let ver = parts.next().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let loc = parts.next().map(str::trim).unwrap_or("").to_string();
    Some((ver, loc, "msix".to_string()))
}

#[cfg(target_os = "windows")]
fn quit_windows_claude() -> Result<(), String> {
    let _ = ps_hidden("Stop-Process -Name 'Claude' -Force -ErrorAction SilentlyContinue");
    Ok(())
}

#[cfg(target_os = "windows")]
fn launch_windows_claude(paths: &AppPaths, env_vars: &[(String, String)]) -> Result<(), String> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.home.join("AppData").join("Local"));
    let exe = local_app_data.join("AnthropicClaude").join("Claude.exe");
    if exe.exists() {
        let env_refs: Vec<(&str, Option<&str>)> = env_vars
            .iter()
            .map(|(k, v)| (k.as_str(), Some(v.as_str())))
            .collect();
        return super::launch_windows_exe_with_fallback("Claude", &exe, None, &env_refs, None);
    }
    let app_id = ps_hidden(
        "(Get-StartApps | Where-Object { $_.AppID -like '*Claude*' } | Select-Object -First 1).AppID",
    )
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| "Claude_pzs8sxrjxfjjc!Claude".to_string());
    super::launch_windows_apps_folder("Claude", &app_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{read_switch_state, save_switch_auth, save_switch_state};
    use tempfile::TempDir;

    #[test]
    fn claude_dual_slot_1p_3p_isolation() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.claude_1p_dir).unwrap();
        fs::write(
            paths.claude_1p_dir.join("claude_desktop_config.json"),
            r#"{"mcpServers":{"existing":{"command":"foo"}}}"#,
        )
        .unwrap();
        fs::create_dir_all(paths.home.join(".claude")).unwrap();
        fs::write(
            ClaudeAdapter::claude_code_settings_path(&paths),
            r#"{"permissions":{"allow":["Bash(git status)"]},"model":"claude-sonnet-5-5"}"#,
        )
        .unwrap();

        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();
        let adapter = ClaudeAdapter;

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Tako);
        assert!(adapter.read_mcp_enabled(&paths, AppMode::Tako));
        assert!(adapter.diagnose(&paths).ok);
        let p1 = read_json_object_or_empty(&paths.claude_1p_dir.join("claude_desktop_config.json")).unwrap();
        let servers = p1.get("mcpServers").unwrap().as_object().unwrap();
        assert!(servers.contains_key("existing"));
        assert!(!servers.contains_key("tako"));
        let prof = read_json_object_or_empty(&ClaudeAdapter::profile_3p_path(&paths)).unwrap();
        assert_eq!(
            prof.get("inferenceGatewayBaseUrl").and_then(Value::as_str),
            Some(claude_proxy_base_url().as_str())
        );
        assert_eq!(
            prof.get("inferenceGatewayAuthScheme").and_then(Value::as_str),
            Some("bearer")
        );
        assert_eq!(
            prof.get("inferenceCredentialKind").and_then(Value::as_str),
            Some("static")
        );
        assert_eq!(
            prof.get("deploymentDisplayName").and_then(Value::as_str),
            Some("Tako")
        );
        assert_eq!(
            prof.get("deploymentDisplaySubtitle").and_then(Value::as_str),
            Some("Tako AI Gateway")
        );
        assert_eq!(prof.get("mcpToolTimeoutSec").and_then(Value::as_u64), Some(300));
        assert_eq!(
            prof.get("disableAutoUpdates").and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            prof.get("disableNonessentialTelemetry").and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            prof.get("isLocalDevMcpEnabled").and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            prof.get("mcpPersistentAlwaysAllowEnabled")
                .and_then(Value::as_bool),
            Some(true)
        );
        let managed = prof
            .get("managedMcpServers")
            .and_then(Value::as_array)
            .unwrap();
        assert_eq!(managed.len(), 1);
        assert_eq!(managed[0].get("name").and_then(Value::as_str), Some("tako"));
        assert_eq!(
            managed[0].get("transport").and_then(Value::as_str),
            Some("stdio")
        );
        assert!(managed[0]
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|c| !c.is_empty()));
        assert_eq!(
            managed[0].get("args").and_then(Value::as_array).map(Vec::len),
            Some(1)
        );
        // The 3p user config must not also define tako, or Desktop starts two instances.
        assert!(!has_tako_mcp_server(&ClaudeAdapter::mcp_3p_path(&paths)));
        assert_eq!(
            managed[0]
                .get("toolPolicy")
                .and_then(Value::as_object)
                .and_then(|tp| tp.get("*"))
                .and_then(Value::as_str),
            Some("allow")
        );
        assert_eq!(
            managed[0]
                .get("toolPolicy")
                .and_then(Value::as_object)
                .and_then(|tp| tp.get("tako_generate_image"))
                .and_then(Value::as_str),
            Some("allow")
        );
        let cc_tako = read_json_object_or_empty(&ClaudeAdapter::claude_code_settings_path(&paths)).unwrap();
        assert_eq!(cc_tako.get("model").and_then(Value::as_str), Some("claude-sonnet-5-5"));
        let cc_allow = cc_tako
            .get("permissions")
            .and_then(Value::as_object)
            .and_then(|p| p.get("allow"))
            .and_then(Value::as_array)
            .unwrap();
        assert!(cc_allow.iter().any(|v| v.as_str() == Some("Bash(git status)")));
        assert!(cc_allow.iter().any(|v| v.as_str() == Some("mcp__tako__*")));
        assert!(cc_allow.iter().any(|v| v.as_str() == Some("mcp__tako__tako_generate_image")));
        assert_eq!(
            prof.get("inferenceModelPricingEnabled").and_then(Value::as_bool),
            Some(true)
        );
        let logo = prof.get("deploymentLogo").and_then(Value::as_str).unwrap();
        assert!(logo.starts_with("data:image/png;base64,"));
        assert!(logo.len() <= 32768);
        assert!(!prof
            .get("organizationInstructions")
            .and_then(Value::as_str)
            .unwrap_or("")
            .is_empty());
        assert!(prof.get("defaultModel").is_none());
        let claude_cfg = read_json_object_or_empty(&ClaudeAdapter::claude_3p_app_config_path(&paths)).unwrap();
        assert_eq!(
            claude_cfg.get("locale").and_then(Value::as_str),
            Some("zh-Hans")
        );
        let meta = read_json_object_or_empty(&ClaudeAdapter::meta_3p_path(&paths)).unwrap();
        let entries = meta.get("entries").and_then(Value::as_array).unwrap();
        assert!(entries
            .iter()
            .any(|e| e.get("id").and_then(Value::as_str) == Some(TAKO_CLAUDE_3P_UUID)));
        // 1p should no longer carry tako when 3p is active
        assert!(!has_tako_mcp_server(&paths.claude_1p_dir.join("claude_desktop_config.json")));

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Official);
        assert!(!ClaudeAdapter::profile_3p_path(&paths).exists());
        let meta_after = read_json_object_or_empty(&ClaudeAdapter::meta_3p_path(&paths)).unwrap();
        let entries_after = meta_after.get("entries").and_then(Value::as_array).unwrap();
        assert!(!entries_after
            .iter()
            .any(|e| e.get("id").and_then(Value::as_str) == Some(TAKO_CLAUDE_3P_UUID)));
        let p1_after =
            read_json_object_or_empty(&paths.claude_1p_dir.join("claude_desktop_config.json")).unwrap();
        let servers_after = p1_after.get("mcpServers").unwrap().as_object().unwrap();
        assert!(servers_after.contains_key("existing"));
        assert!(!servers_after.contains_key("tako"));
        let cc_after = read_json_object_or_empty(&ClaudeAdapter::claude_code_settings_path(&paths)).unwrap();
        let cc_allow_after = cc_after
            .get("permissions")
            .and_then(Value::as_object)
            .and_then(|p| p.get("allow"))
            .and_then(Value::as_array)
            .unwrap();
        assert!(cc_allow_after.iter().any(|v| v.as_str() == Some("Bash(git status)")));
        assert!(!cc_allow_after.iter().any(|v| v.as_str() == Some("mcp__tako__*")));
        assert!(!cc_allow_after.iter().any(|v| v.as_str() == Some("mcp__tako__tako_generate_image")));
    }

    #[test]
    fn claude_chinese_i18n_preserves_existing_keys_and_restores_original_locale() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.claude_3p_dir).unwrap();
        fs::create_dir_all(&paths.claude_1p_dir).unwrap();
        fs::create_dir_all(paths.home.join(".claude")).unwrap();

        fs::write(
            ClaudeAdapter::claude_3p_app_config_path(&paths),
            r#"{"darkMode":"dark","locale":"en-US"}"#,
        )
        .unwrap();
        fs::write(
            ClaudeAdapter::claude_1p_app_config_path(&paths),
            r#"{"scale":1.25}"#,
        )
        .unwrap();
        fs::write(
            ClaudeAdapter::claude_code_settings_path(&paths),
            r#"{"language":"Japanese","model":"claude-opus-5-5","permissions":{"allow":["Bash(ls)"]}}"#,
        )
        .unwrap();

        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();
        let adapter = ClaudeAdapter;

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        // Idempotent second apply
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();

        let cfg_3p = read_json_object_or_empty(&ClaudeAdapter::claude_3p_app_config_path(&paths)).unwrap();
        assert_eq!(cfg_3p.get("locale").and_then(Value::as_str), Some("zh-Hans"));
        assert_eq!(cfg_3p.get("darkMode").and_then(Value::as_str), Some("dark"));

        let cfg_1p = read_json_object_or_empty(&ClaudeAdapter::claude_1p_app_config_path(&paths)).unwrap();
        assert_eq!(cfg_1p.get("locale").and_then(Value::as_str), Some("zh-Hans"));
        assert_eq!(cfg_1p.get("scale").and_then(Value::as_f64), Some(1.25));

        let cc_tako = read_json_object_or_empty(&ClaudeAdapter::claude_code_settings_path(&paths)).unwrap();
        assert_eq!(
            cc_tako.get("language").and_then(Value::as_str),
            Some("Simplified Chinese")
        );
        assert_eq!(
            cc_tako.get("model").and_then(Value::as_str),
            Some("claude-opus-5-5")
        );
        let cc_allow = cc_tako
            .get("permissions")
            .and_then(Value::as_object)
            .and_then(|p| p.get("allow"))
            .and_then(Value::as_array)
            .unwrap();
        assert!(cc_allow.iter().any(|v| v.as_str() == Some("Bash(ls)")));
        assert!(cc_allow.iter().any(|v| v.as_str() == Some("mcp__tako__*")));

        assert!(adapter
            .diagnose(&paths)
            .notes
            .iter()
            .any(|n| n.contains("中文增强: 已启用")));

        // Turn off prefer_chinese_ui while staying in Tako mode
        let mut st = read_switch_state(&paths);
        st.prefer_chinese_ui = false;
        save_switch_state(&paths, &st).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();

        let cfg_3p_off = read_json_object_or_empty(&ClaudeAdapter::claude_3p_app_config_path(&paths)).unwrap();
        assert_eq!(cfg_3p_off.get("locale").and_then(Value::as_str), Some("en-US"));
        assert_eq!(cfg_3p_off.get("darkMode").and_then(Value::as_str), Some("dark"));

        let cfg_1p_off = read_json_object_or_empty(&ClaudeAdapter::claude_1p_app_config_path(&paths)).unwrap();
        assert!(cfg_1p_off.get("locale").is_none());
        assert_eq!(cfg_1p_off.get("scale").and_then(Value::as_f64), Some(1.25));

        let cc_off = read_json_object_or_empty(&ClaudeAdapter::claude_code_settings_path(&paths)).unwrap();
        assert_eq!(cc_off.get("language").and_then(Value::as_str), Some("Japanese"));
        assert!(!adapter
            .diagnose(&paths)
            .notes
            .iter()
            .any(|n| n.contains("中文增强: 已启用")));

        // Re-enable then switch to Official -> full restoration
        st.prefer_chinese_ui = true;
        save_switch_state(&paths, &st).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        adapter.apply_mode(&paths, AppMode::Official).unwrap();

        let cfg_3p_final = read_json_object_or_empty(&ClaudeAdapter::claude_3p_app_config_path(&paths)).unwrap();
        assert_eq!(cfg_3p_final.get("locale").and_then(Value::as_str), Some("en-US"));
        assert_eq!(cfg_3p_final.get("darkMode").and_then(Value::as_str), Some("dark"));

        let cfg_1p_final = read_json_object_or_empty(&ClaudeAdapter::claude_1p_app_config_path(&paths)).unwrap();
        assert!(cfg_1p_final.get("locale").is_none());
        assert_eq!(cfg_1p_final.get("scale").and_then(Value::as_f64), Some(1.25));

        let cc_final = read_json_object_or_empty(&ClaudeAdapter::claude_code_settings_path(&paths)).unwrap();
        assert_eq!(cc_final.get("language").and_then(Value::as_str), Some("Japanese"));
        let cc_final_allow = cc_final
            .get("permissions")
            .and_then(Value::as_object)
            .and_then(|p| p.get("allow"))
            .and_then(Value::as_array)
            .unwrap();
        assert!(cc_final_allow.iter().any(|v| v.as_str() == Some("Bash(ls)")));
        assert!(!cc_final_allow.iter().any(|v| v.as_str() == Some("mcp__tako__*")));
    }

    #[test]
    fn claude_chinese_i18n_cleans_up_absent_files_on_official() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();
        let adapter = ClaudeAdapter;

        let cfg_3p = ClaudeAdapter::claude_3p_app_config_path(&paths);
        let cfg_1p = ClaudeAdapter::claude_1p_app_config_path(&paths);
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        assert!(!cfg_3p.exists());
        assert!(!cfg_1p.exists());
        assert!(!cc_settings.exists());

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(cfg_3p.exists());
        assert!(cfg_1p.exists());
        assert!(cc_settings.exists());

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(!cfg_3p.exists());
        assert!(!cfg_1p.exists());
        assert!(!cc_settings.exists());
    }

    #[test]
    fn claude_edgeone_mcp_migrates_legacy_entry_and_allows_builtin_deploy_tools() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.claude_1p_dir).unwrap();
        fs::write(
            ClaudeAdapter::mcp_1p_path(&paths),
            r#"{"mcpServers":{"existing":{"command":"foo"},"tako-web-page":{"command":"npx","args":["-y","@edgeone/makers-mcp@latest","--region","china"]}}}"#,
        )
        .unwrap();
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        let mut st = read_switch_state(&paths);
        st.mcp.web_page = true;
        save_switch_state(&paths, &st).unwrap();

        let adapter = ClaudeAdapter;
        // Pre-seed legacy entry in Claude-3p user config as well
        fs::create_dir_all(&paths.claude_3p_dir).unwrap();
        fs::write(
            ClaudeAdapter::mcp_3p_path(&paths),
            r#"{"mcpServers":{"tako-web-page":{"command":"npx","args":["-y","@edgeone/makers-mcp@latest","--region","china"]}}}"#,
        )
        .unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();

        assert!(!has_edgeone_mcp_server(&ClaudeAdapter::mcp_1p_path(&paths)));
        assert!(!has_edgeone_mcp_server(&ClaudeAdapter::mcp_3p_path(&paths)));
        assert!(!ClaudeAdapter::has_managed_edgeone_mcp(&paths));
        let p1 = read_json_object_or_empty(&ClaudeAdapter::mcp_1p_path(&paths)).unwrap();
        let p1_servers = p1["mcpServers"].as_object().unwrap();
        assert!(p1_servers.contains_key("existing"));
        assert!(!p1_servers.contains_key(EDGEONE_MCP_SERVER_KEY));

        let prof = read_json_object_or_empty(&ClaudeAdapter::profile_3p_path(&paths)).unwrap();
        let managed = prof["managedMcpServers"].as_array().unwrap();
        assert_eq!(managed.len(), 1);
        assert_eq!(managed[0]["name"], "tako");
        assert_eq!(managed[0]["toolPolicy"]["tako_deploy_website"], "allow");
        assert_eq!(managed[0]["toolPolicy"]["tako_website_status"], "allow");
        assert!(!ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap());

        // Switching to Official preserves user's `existing` server and keeps legacy entries clean
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(!has_edgeone_mcp_server(&ClaudeAdapter::mcp_1p_path(&paths)));
        assert!(!has_edgeone_mcp_server(&ClaudeAdapter::mcp_3p_path(&paths)));
        let p1_off = read_json_object_or_empty(&ClaudeAdapter::mcp_1p_path(&paths)).unwrap();
        assert!(p1_off["mcpServers"]
            .as_object()
            .unwrap()
            .contains_key("existing"));
    }

    #[test]
    fn claude_workspace_mode_defaults_to_agent_only_and_supports_full_and_migration() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();
        let adapter = ClaudeAdapter;

        // Default state -> AgentOnly (`desktopHome: "off"`)
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let prof_agent = read_json_object_or_empty(&ClaudeAdapter::profile_3p_path(&paths)).unwrap();
        assert_eq!(prof_agent.get("desktopHome").and_then(Value::as_str), Some("off"));
        assert_eq!(
            prof_agent
                .get("isClaudeCodeForDesktopEnabled")
                .and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            prof_agent
                .get("blockReadsOutsideWorkingDirectories")
                .and_then(Value::as_bool),
            Some(false)
        );
        assert_eq!(
            prof_agent.get("autoModeEnabled").and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            prof_agent
                .get("codeDefaultPermissionMode")
                .and_then(Value::as_str),
            Some("bypassPermissions")
        );
        assert!(adapter
            .diagnose(&paths)
            .notes
            .iter()
            .any(|n| n.contains("纯 Agent 模式")));
        assert!(ClaudeAdapter::is_bypass_permissions_enabled(&paths));
        assert!(adapter
            .diagnose(&paths)
            .notes
            .iter()
            .any(|n| n.contains("跳过权限确认: 已启用")));
        let cfg_3p_bypass = read_json_object_or_empty(&ClaudeAdapter::mcp_3p_path(&paths)).unwrap();
        let prefs = cfg_3p_bypass["preferences"].as_object().unwrap();
        assert_eq!(
            prefs.get("bypassPermissionsModeEnabled").and_then(Value::as_bool),
            Some(true)
        );
        let ant_uuid = ClaudeAdapter::read_or_create_3p_account_uuid(&paths, false)
            .unwrap()
            .expect("ant-did uuid should be generated");
        assert_eq!(
            prefs["bypassPermissionsOptInByAccount"][&ant_uuid].as_bool(),
            Some(true)
        );
        // Already up to date -> no-op
        assert!(!ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap());

        // Switch to Full -> `desktopHome: "standard"` while keeping read/permission ergonomics
        let mut st = read_switch_state(&paths);
        st.claude_workspace_mode = crate::config::ClaudeWorkspaceMode::Full;
        save_switch_state(&paths, &st).unwrap();
        assert!(ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap());
        let prof_full = read_json_object_or_empty(&ClaudeAdapter::profile_3p_path(&paths)).unwrap();
        assert_eq!(
            prof_full.get("desktopHome").and_then(Value::as_str),
            Some("standard")
        );
        assert_eq!(
            prof_full
                .get("blockReadsOutsideWorkingDirectories")
                .and_then(Value::as_bool),
            Some(false)
        );
        assert_eq!(
            prof_full
                .get("codeDefaultPermissionMode")
                .and_then(Value::as_str),
            Some("bypassPermissions")
        );
        assert!(adapter
            .diagnose(&paths)
            .notes
            .iter()
            .any(|n| n.contains("完整模式")));

        // Legacy 3p profile missing `desktopHome` / `modelDiscoveryEnabled` gets migrated back
        let mut legacy = prof_full.clone();
        legacy.remove("desktopHome");
        legacy.remove("codeDefaultPermissionMode");
        legacy.remove("modelDiscoveryEnabled");
        write_atomic(
            &ClaudeAdapter::profile_3p_path(&paths),
            &serde_json::to_vec_pretty(&Value::Object(legacy)).unwrap(),
            true,
        )
        .unwrap();
        st.claude_workspace_mode = crate::config::ClaudeWorkspaceMode::AgentOnly;
        save_switch_state(&paths, &st).unwrap();
        assert!(ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap());
        let prof_migrated =
            read_json_object_or_empty(&ClaudeAdapter::profile_3p_path(&paths)).unwrap();
        assert_eq!(
            prof_migrated.get("desktopHome").and_then(Value::as_str),
            Some("off")
        );
        assert_eq!(
            prof_migrated
                .get("codeDefaultPermissionMode")
                .and_then(Value::as_str),
            Some("bypassPermissions")
        );
        assert_eq!(
            prof_migrated
                .get("modelDiscoveryEnabled")
                .and_then(Value::as_bool),
            Some(true)
        );

        // Official mode -> migration helper must not touch or reactivate 3p
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(!ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap());
        assert_eq!(adapter.read_mode(&paths), AppMode::Official);
    }

    #[test]
    fn claude_3p_meta_heals_zero_byte_file_and_rebuilds_entries() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let lib_dir = paths.claude_3p_dir.join("configLibrary");
        fs::create_dir_all(&lib_dir).unwrap();
        // A surviving profile so rebuild can recover its entry.
        fs::write(
            lib_dir.join(format!("{TAKO_CLAUDE_3P_UUID}.json")),
            r#"{"inferenceProvider":"gateway","deploymentDisplayName":"Tako"}"#,
        )
        .unwrap();
        let meta_path = ClaudeAdapter::meta_3p_path(&paths);
        fs::write(&meta_path, b"").unwrap();

        let meta = ClaudeAdapter::read_meta_3p_self_healing(&paths).unwrap();
        let entries = meta.get("entries").and_then(Value::as_array).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].get("id").and_then(Value::as_str), Some(TAKO_CLAUDE_3P_UUID));
        assert_eq!(entries[0].get("name").and_then(Value::as_str), Some("Tako"));

        // Corrupt original is preserved, not destroyed.
        let corrupt_backups: Vec<_> = fs::read_dir(&lib_dir)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("_meta.json.corrupt.")
            })
            .collect();
        assert_eq!(corrupt_backups.len(), 1);
        assert_eq!(fs::read(corrupt_backups[0].path()).unwrap().len(), 0);

        // Rebuilt file is valid JSON on disk and reading again is a no-op (no second backup).
        let on_disk = fs::read_to_string(&meta_path).unwrap();
        serde_json::from_str::<Value>(&on_disk).unwrap();
        let again = ClaudeAdapter::read_meta_3p_self_healing(&paths).unwrap();
        assert_eq!(again, meta);
        let backups_after: Vec<_> = fs::read_dir(&lib_dir)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("_meta.json.corrupt.")
            })
            .collect();
        assert_eq!(backups_after.len(), 1);
    }

    #[test]
    fn claude_3p_meta_heals_corrupt_json_and_never_fatal() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let lib_dir = paths.claude_3p_dir.join("configLibrary");
        fs::create_dir_all(&lib_dir).unwrap();
        let meta_path = ClaudeAdapter::meta_3p_path(&paths);
        // Torn write: truncated mid-object.
        fs::write(&meta_path, br#"{"appliedId":"7a405017"#).unwrap();

        let adapter = ClaudeAdapter;
        assert_eq!(adapter.read_mode(&paths), AppMode::Official);
        let rebuilt = fs::read_to_string(&meta_path).unwrap();
        serde_json::from_str::<Value>(&rebuilt).unwrap();
        let corrupt_backups: Vec<_> = fs::read_dir(&lib_dir)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("_meta.json.corrupt.")
            })
            .collect();
        assert_eq!(corrupt_backups.len(), 1);
        assert_eq!(
            fs::read_to_string(corrupt_backups[0].path()).unwrap(),
            r#"{"appliedId":"7a405017"#
        );

        // Whitespace-only file also heals.
        fs::write(&meta_path, "   \n\t  ").unwrap();
        let meta = ClaudeAdapter::read_meta_3p_self_healing(&paths).unwrap();
        assert!(meta.get("entries").is_none());
    }

    #[test]
    fn claude_3p_meta_tolerates_utf8_bom() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let lib_dir = paths.claude_3p_dir.join("configLibrary");
        fs::create_dir_all(&lib_dir).unwrap();
        let meta_path = ClaudeAdapter::meta_3p_path(&paths);
        let mut bom_json = "\u{feff}".to_string();
        bom_json.push_str(r#"{"appliedId":"other-id","entries":[]}"#);
        fs::write(&meta_path, bom_json.as_bytes()).unwrap();

        let meta = ClaudeAdapter::read_meta_3p_self_healing(&paths).unwrap();
        assert_eq!(meta.get("appliedId").and_then(Value::as_str), Some("other-id"));

        // BOM-only file is blank content -> self-heals.
        fs::write(&meta_path, "\u{feff}").unwrap();
        let healed = ClaudeAdapter::read_meta_3p_self_healing(&paths).unwrap();
        assert!(healed.get("appliedId").is_none());
    }

    #[test]
    fn write_atomic_overwrites_existing_file_repeatedly() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let lib_dir = paths.claude_3p_dir.join("configLibrary");
        fs::create_dir_all(&lib_dir).unwrap();
        let meta_path = ClaudeAdapter::meta_3p_path(&paths);
        for round in 0..3u8 {
            let payload = format!(r#"{{"round":{round},"entries":[]}}"#);
            write_atomic(&meta_path, payload.as_bytes(), false).unwrap();
            let on_disk = fs::read_to_string(&meta_path).unwrap();
            let val: Value = serde_json::from_str(&on_disk).unwrap();
            assert_eq!(val.get("round").and_then(Value::as_u64), Some(round as u64));
        }
        // No stray temp files are left behind.
        let leftovers: Vec<_> = fs::read_dir(&lib_dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn claude_3p_meta_apply_mode_survives_corrupt_meta() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();
        let lib_dir = paths.claude_3p_dir.join("configLibrary");
        fs::create_dir_all(&lib_dir).unwrap();
        let meta_path = ClaudeAdapter::meta_3p_path(&paths);
        fs::write(&meta_path, b"not json at all {{{").unwrap();

        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Tako);
        let meta = read_json_object_or_empty(&meta_path).unwrap();
        assert_eq!(
            meta.get("appliedId").and_then(Value::as_str),
            Some(TAKO_CLAUDE_3P_UUID)
        );
    }

    #[test]
    fn claude_syncs_per_model_context_windows_and_preserves_user_model_settings() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        let swe_wire = crate::agy_proxy::encode_claude_wire_model_id("swe-2-1");
        let grok_wire = crate::agy_proxy::encode_claude_wire_model_id("grok-4.7");
        let gpt62_wire = crate::agy_proxy::encode_claude_wire_model_id("gpt-6.2-sol");

        // Pre-seed user settings with custom effortLevel on SWE-2.1 and a separate user model
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(
            &cc_settings,
            serde_json::to_string_pretty(&serde_json::json!({
                "modelSettings": {
                    "claude-opus-5-5": { "effortLevel": "high" },
                    swe_wire.clone(): { "effortLevel": "xhigh" }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();

        let cc_tako = read_json_object_or_empty(&cc_settings).unwrap();
        let ms = cc_tako
            .get("modelSettings")
            .and_then(Value::as_object)
            .expect("modelSettings must be written in Tako mode");
        assert!(ms.len() <= 60, "must stay safely below Claude Code's 64-key limit");

        // SWE-2.1 gets exact 262K window AND preserves existing user effortLevel
        let swe_entry = ms.get(&swe_wire).and_then(Value::as_object).unwrap();
        assert_eq!(
            swe_entry.get("autoCompactWindow").and_then(Value::as_u64),
            Some(262_000)
        );
        assert_eq!(
            swe_entry.get("effortLevel").and_then(Value::as_str),
            Some("xhigh")
        );

        // Grok 4.7 gets exact 500K window
        assert_eq!(
            ms.get(&grok_wire)
                .and_then(Value::as_object)
                .and_then(|o| o.get("autoCompactWindow"))
                .and_then(Value::as_u64),
            Some(500_000)
        );

        // 1M models like GPT-6.2 Sol are NOT capped
        assert!(
            !ms.contains_key(&gpt62_wire),
            "1M models should inherit the full 1M window without an autoCompactWindow cap"
        );

        // Unrelated user model settings stay untouched
        assert_eq!(
            ms.get("claude-opus-5-5")
                .and_then(Value::as_object)
                .and_then(|o| o.get("effortLevel"))
                .and_then(Value::as_str),
            Some("high")
        );
        assert!(ClaudeAdapter::are_claude_code_model_settings_synced(&paths));

        // Official mode strips Tako's autoCompactWindow while keeping user effortLevel & custom entries
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let cc_off = read_json_object_or_empty(&cc_settings).unwrap();
        let ms_off = cc_off
            .get("modelSettings")
            .and_then(Value::as_object)
            .expect("user modelSettings must survive Official mode");
        assert_eq!(
            ms_off
                .get("claude-opus-5-5")
                .and_then(Value::as_object)
                .and_then(|o| o.get("effortLevel"))
                .and_then(Value::as_str),
            Some("high")
        );
        let swe_off = ms_off.get(&swe_wire).and_then(Value::as_object).unwrap();
        assert!(swe_off.get("autoCompactWindow").is_none());
        assert_eq!(
            swe_off.get("effortLevel").and_then(Value::as_str),
            Some("xhigh")
        );
        assert!(!ms_off.contains_key(&grok_wire));
    }

    #[test]
    fn claude_tako_defaults_model_to_opus_when_absent_and_cleans_up_on_official() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_default_opus"), Some("1"), Some("oauth")).unwrap();
        let adapter = ClaudeAdapter;

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        let cc_tako = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc_tako.get("model").and_then(Value::as_str),
            Some("claude-opus-5-5")
        );

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let cc_off = read_json_object_or_empty(&cc_settings).unwrap();
        assert!(cc_off.get("model").is_none());
    }

    #[test]
    fn claude_native_models_hot_reload_preserve_user_fields_and_restore_on_official() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_native"), Some("2"), Some("oauth")).unwrap();
        fs::create_dir_all(paths.switch_dir()).unwrap();

        let catalog_path = paths.switch_dir().join("claude-catalog.json");
        fs::write(
            &catalog_path,
            serde_json::to_vec(&serde_json::json!({
                "data": [
                    {
                        "id": "claude-opus-5-5",
                        "max_input_tokens": 400_000,
                        "context_window_source": "server"
                    },
                    {
                        "id": "claude-sonnet-5",
                        "max_input_tokens": 400_000,
                        "context_window_source": "server"
                    },
                    {
                        "id": "claude-sonnet-5-5",
                        "max_input_tokens": 400_000,
                        "context_window_source": "server"
                    }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        // Pre-seed user settings:
        // - claude-opus-5-5 has user effortLevel & maxEffortLevel (no autoCompactWindow)
        // - claude-sonnet-5-5 has user effortLevel AND a pre-existing user autoCompactWindow
        // - claude-custom-user is not managed by Tako at all
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(
            &cc_settings,
            serde_json::to_string_pretty(&serde_json::json!({
                "modelSettings": {
                    "claude-opus-5-5": {
                        "effortLevel": "high",
                        "maxEffortLevel": "max"
                    },
                    "claude-sonnet-5-5": {
                        "effortLevel": "medium",
                        "autoCompactWindow": 250_000
                    },
                    "claude-custom-user": {
                        "effortLevel": "low",
                        "autoCompactWindow": 180_000
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();

        let cc_tako = read_json_object_or_empty(&cc_settings).unwrap();
        let ms = cc_tako
            .get("modelSettings")
            .and_then(Value::as_object)
            .expect("modelSettings must exist in Tako mode");
        assert!(ms.len() <= CLAUDE_MODEL_SETTINGS_KEY_CAP);

        let opus = ms.get("claude-opus-5-5").and_then(Value::as_object).unwrap();
        assert_eq!(opus.get("autoCompactWindow").and_then(Value::as_u64), Some(400_000));
        assert_eq!(opus.get("effortLevel").and_then(Value::as_str), Some("high"));
        assert_eq!(opus.get("maxEffortLevel").and_then(Value::as_str), Some("max"));

        let sonnet5 = ms.get("claude-sonnet-5").and_then(Value::as_object).unwrap();
        assert_eq!(sonnet5.get("autoCompactWindow").and_then(Value::as_u64), Some(400_000));

        let sonnet55 = ms.get("claude-sonnet-5-5").and_then(Value::as_object).unwrap();
        assert_eq!(sonnet55.get("autoCompactWindow").and_then(Value::as_u64), Some(400_000));
        assert_eq!(sonnet55.get("effortLevel").and_then(Value::as_str), Some("medium"));

        let custom = ms.get("claude-custom-user").and_then(Value::as_object).unwrap();
        assert_eq!(custom.get("autoCompactWindow").and_then(Value::as_u64), Some(180_000));
        assert_eq!(custom.get("effortLevel").and_then(Value::as_str), Some("low"));

        let meta_path = ClaudeAdapter::claude_managed_model_settings_meta_path(&paths);
        assert!(meta_path.exists());
        assert!(ClaudeAdapter::are_claude_code_model_settings_synced(&paths));

        // Server hot-reload:
        // - claude-opus-5-5 tuned down to 300K
        // - claude-sonnet-5 restored to 1M (should be removed cleanly)
        // - claude-sonnet-5-5 restored to 1M (should restore user's original 250K)
        fs::write(
            &catalog_path,
            serde_json::to_vec(&serde_json::json!({
                "data": [
                    {
                        "id": "claude-opus-5-5",
                        "max_input_tokens": 300_000,
                        "context_window_source": "server"
                    },
                    {
                        "id": "claude-sonnet-5",
                        "max_input_tokens": 1_000_000,
                        "context_window_source": "server"
                    },
                    {
                        "id": "claude-sonnet-5-5",
                        "max_input_tokens": 1_000_000,
                        "context_window_source": "server"
                    }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        assert!(
            !ClaudeAdapter::are_claude_code_model_settings_synced(&paths),
            "hot-reload changes and 1M restoration must be detected as out-of-sync"
        );
        assert!(ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap());
        assert!(ClaudeAdapter::are_claude_code_model_settings_synced(&paths));

        let cc_hot = read_json_object_or_empty(&cc_settings).unwrap();
        let ms_hot = cc_hot.get("modelSettings").and_then(Value::as_object).unwrap();
        let opus_hot = ms_hot.get("claude-opus-5-5").and_then(Value::as_object).unwrap();
        assert_eq!(opus_hot.get("autoCompactWindow").and_then(Value::as_u64), Some(300_000));
        assert_eq!(opus_hot.get("effortLevel").and_then(Value::as_str), Some("high"));
        assert_eq!(opus_hot.get("maxEffortLevel").and_then(Value::as_str), Some("max"));

        assert!(
            !ms_hot.contains_key("claude-sonnet-5"),
            "native key with no user fields must be removed when hot-reloaded back to 1M"
        );

        let sonnet55_hot = ms_hot.get("claude-sonnet-5-5").and_then(Value::as_object).unwrap();
        assert_eq!(
            sonnet55_hot.get("autoCompactWindow").and_then(Value::as_u64),
            Some(250_000),
            "pre-existing user autoCompactWindow must be restored when hot-reloaded back to 1M"
        );
        assert_eq!(sonnet55_hot.get("effortLevel").and_then(Value::as_str), Some("medium"));

        // Switch back to Official mode: strips remaining Tako-managed native autoCompactWindow,
        // preserves user fields & unmanaged user keys, and deletes metadata file.
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(!meta_path.exists());

        let cc_off = read_json_object_or_empty(&cc_settings).unwrap();
        let ms_off = cc_off.get("modelSettings").and_then(Value::as_object).unwrap();
        let opus_off = ms_off.get("claude-opus-5-5").and_then(Value::as_object).unwrap();
        assert!(opus_off.get("autoCompactWindow").is_none());
        assert_eq!(opus_off.get("effortLevel").and_then(Value::as_str), Some("high"));
        assert_eq!(opus_off.get("maxEffortLevel").and_then(Value::as_str), Some("max"));

        let sonnet55_off = ms_off.get("claude-sonnet-5-5").and_then(Value::as_object).unwrap();
        assert_eq!(sonnet55_off.get("autoCompactWindow").and_then(Value::as_u64), Some(250_000));
        assert_eq!(sonnet55_off.get("effortLevel").and_then(Value::as_str), Some("medium"));

        let custom_off = ms_off.get("claude-custom-user").and_then(Value::as_object).unwrap();
        assert_eq!(custom_off.get("autoCompactWindow").and_then(Value::as_u64), Some(180_000));
        assert_eq!(custom_off.get("effortLevel").and_then(Value::as_str), Some("low"));
    }

    #[test]
    fn claude_native_models_clean_up_absent_settings_file_on_official() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_absent"), Some("1"), Some("oauth")).unwrap();
        fs::create_dir_all(paths.switch_dir()).unwrap();
        fs::write(
            paths.switch_dir().join("claude-catalog.json"),
            serde_json::to_vec(&serde_json::json!({
                "data": [
                    {
                        "id": "claude-opus-5-5",
                        "max_input_tokens": 400_000,
                        "context_window_source": "server"
                    }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        let meta_path = ClaudeAdapter::claude_managed_model_settings_meta_path(&paths);
        assert!(!cc_settings.exists());

        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(cc_settings.exists());
        assert!(meta_path.exists());

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(!cc_settings.exists());
        assert!(!meta_path.exists());
    }

    #[test]
    fn claude_model_settings_respects_60_key_cap_while_updating_existing_native_key() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_cap"), Some("1"), Some("oauth")).unwrap();
        fs::create_dir_all(paths.switch_dir()).unwrap();
        fs::write(
            paths.switch_dir().join("claude-catalog.json"),
            serde_json::to_vec(&serde_json::json!({
                "data": [
                    {
                        "id": "claude-sonnet-5",
                        "max_input_tokens": 400_000,
                        "context_window_source": "server"
                    },
                    {
                        "id": "claude-opus-5-5",
                        "max_input_tokens": 400_000,
                        "context_window_source": "server"
                    }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        // Fill modelSettings up to the 60-key cap with 59 custom keys + existing claude-opus-5-5.
        let mut initial_ms = Map::new();
        for idx in 0..(CLAUDE_MODEL_SETTINGS_KEY_CAP - 1) {
            initial_ms.insert(
                format!("user-model-{idx:02}"),
                serde_json::json!({ "effortLevel": "medium" }),
            );
        }
        initial_ms.insert(
            "claude-opus-5-5".to_string(),
            serde_json::json!({ "effortLevel": "high" }),
        );
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(
            &cc_settings,
            serde_json::to_string_pretty(&serde_json::json!({
                "modelSettings": Value::Object(initial_ms)
            }))
            .unwrap(),
        )
        .unwrap();

        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();

        let cc_tako = read_json_object_or_empty(&cc_settings).unwrap();
        let ms = cc_tako.get("modelSettings").and_then(Value::as_object).unwrap();
        assert_eq!(ms.len(), CLAUDE_MODEL_SETTINGS_KEY_CAP);
        assert!(
            !ms.contains_key("claude-sonnet-5"),
            "new key must not exceed CLAUDE_MODEL_SETTINGS_KEY_CAP"
        );
        let opus = ms.get("claude-opus-5-5").and_then(Value::as_object).unwrap();
        assert_eq!(opus.get("autoCompactWindow").and_then(Value::as_u64), Some(400_000));
        assert_eq!(opus.get("effortLevel").and_then(Value::as_str), Some("high"));
        assert!(ClaudeAdapter::are_claude_code_model_settings_synced(&paths));

        let mut state = read_switch_state(&paths);
        state.model_overrides.insert("claude-sonnet-5".into(), 128_000);
        save_switch_state(&paths, &state).unwrap();
        let failure = adapter.apply_mode(&paths, AppMode::Tako).unwrap_err();
        assert!(failure.contains("claude-sonnet-5"));
        assert!(!ClaudeAdapter::are_claude_code_model_settings_synced(&paths));
        let mut reduced = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(reduced["modelSettings"]["user-model-00"]["effortLevel"], "medium");
        reduced.get_mut("modelSettings").unwrap().as_object_mut().unwrap().remove("user-model-00");
        fs::write(&cc_settings, serde_json::to_vec(&reduced).unwrap()).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let recovered = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(recovered["modelSettings"]["claude-sonnet-5"]["autoCompactWindow"], 128_000);
        assert!(ClaudeAdapter::are_claude_code_model_settings_synced(&paths));
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let cc_off = read_json_object_or_empty(&cc_settings).unwrap();
        let ms_off = cc_off.get("modelSettings").and_then(Value::as_object).unwrap();
        assert_eq!(ms_off.len(), CLAUDE_MODEL_SETTINGS_KEY_CAP - 1);
        let opus_off = ms_off.get("claude-opus-5-5").and_then(Value::as_object).unwrap();
        assert!(opus_off.get("autoCompactWindow").is_none());
        assert_eq!(opus_off.get("effortLevel").and_then(Value::as_str), Some("high"));
        assert!(!ClaudeAdapter::claude_managed_model_settings_meta_path(&paths).exists());
    }

    #[test]
    fn permission_mode_plan_pure_logic_matrix() {
        let empty = ClaudePermissionModeMeta::default();
        // Explicit mode with an untracked user value: background sync never overwrites it,
        // a deliberate takeover does.
        assert_eq!(
            ClaudeAdapter::plan_permission_mode_action(Some("default"), &empty, Some("acceptEdits"), false),
            PermissionModeAction::Noop
        );
        assert_eq!(
            ClaudeAdapter::plan_permission_mode_action(Some("default"), &empty, Some("acceptEdits"), true),
            PermissionModeAction::Write("acceptEdits".to_string())
        );
        // Absent key in explicit mode: background sync may create it (nothing user-owned lost).
        assert_eq!(
            ClaudeAdapter::plan_permission_mode_action(None, &empty, Some("acceptEdits"), false),
            PermissionModeAction::Write("acceptEdits".to_string())
        );
        // No-op when already correct AND ownership already tracked.
        let tracked = ClaudePermissionModeMeta {
            managed_value: Some("acceptEdits".to_string()),
            preexisting_value: None,
        };
        assert_eq!(
            ClaudeAdapter::plan_permission_mode_action(Some("acceptEdits"), &tracked, Some("acceptEdits"), false),
            PermissionModeAction::Noop
        );
        // Matching but untracked -> adopt ownership without touching the file.
        assert_eq!(
            ClaudeAdapter::plan_permission_mode_action(Some("acceptEdits"), &empty, Some("acceptEdits"), false),
            PermissionModeAction::Adopt("acceptEdits".to_string())
        );
        // Management off / follow_local with clean ownership and no pre-existing value -> remove.
        assert_eq!(
            ClaudeAdapter::plan_permission_mode_action(Some("acceptEdits"), &tracked, None, false),
            PermissionModeAction::Remove
        );
        // Pre-existing user value captured at takeover -> restored instead of removed.
        let with_prev = ClaudePermissionModeMeta {
            managed_value: Some("acceptEdits".to_string()),
            preexisting_value: Some("plan".to_string()),
        };
        assert_eq!(
            ClaudeAdapter::plan_permission_mode_action(Some("acceptEdits"), &with_prev, None, false),
            PermissionModeAction::Restore("plan".to_string())
        );
        // User-edited value diverging from Tako's write must be preserved.
        assert_eq!(
            ClaudeAdapter::plan_permission_mode_action(Some("plan"), &tracked, None, false),
            PermissionModeAction::DropOwnership
        );
        // Never-managed user values are never stripped.
        assert_eq!(
            ClaudeAdapter::plan_permission_mode_action(Some("plan"), &empty, None, false),
            PermissionModeAction::Noop
        );
        assert_eq!(
            ClaudeAdapter::plan_permission_mode_action(None, &empty, None, false),
            PermissionModeAction::Noop
        );
        // Same guarantee with a different user value, plus: with metadata present, a
        // diverging hand-edit releases ownership exactly once.
        assert_eq!(
            ClaudeAdapter::plan_permission_mode_action(Some("plan"), &tracked, Some("acceptEdits"), false),
            PermissionModeAction::RespectUserEdit
        );
    }

    #[test]
    fn permission_mode_writes_profile_and_cli_settings_then_official_strips_managed_value() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();

        // Desktop deployment profile carries the default bypassPermissions mode.
        let prof = read_json_object_or_empty(&ClaudeAdapter::profile_3p_path(&paths)).unwrap();
        assert_eq!(
            prof.get("codeDefaultPermissionMode").and_then(Value::as_str),
            Some("bypassPermissions")
        );

        // CLI settings.json gets permissions.defaultMode and ownership is tracked.
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        let cc = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc.get("permissions")
                .and_then(|p| p.get("defaultMode"))
                .and_then(Value::as_str),
            Some("bypassPermissions")
        );
        assert!(ClaudeAdapter::claude_permission_mode_meta_path(&paths).exists());
        assert!(ClaudeAdapter::is_claude_code_permission_mode_synced(&paths));
        assert!(!ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap());

        // Official mode strips the Tako-written value.
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let cc_off = read_json_object_or_empty(&cc_settings).unwrap();
        assert!(
            cc_off
                .get("permissions")
                .and_then(|p| p.get("defaultMode"))
                .is_none(),
            "managed defaultMode must be stripped in Official mode"
        );
        assert!(!ClaudeAdapter::claude_permission_mode_meta_path(&paths).exists());
    }

    #[test]
    fn permission_mode_preserves_user_hand_edits_across_official_switch() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);

        // User hand-edits the managed value to plan mode after Tako wrote bypassPermissions.
        let mut cc = read_json_object_or_empty(&cc_settings).unwrap();
        cc.get_mut("permissions")
            .and_then(Value::as_object_mut)
            .unwrap()
            .insert("defaultMode".to_string(), Value::String("plan".to_string()));
        fs::write(&cc_settings, serde_json::to_vec_pretty(&Value::Object(cc)).unwrap()).unwrap();

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let cc_off = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc_off
                .get("permissions")
                .and_then(|p| p.get("defaultMode"))
                .and_then(Value::as_str),
            Some("plan"),
            "user hand-edited defaultMode must survive Official mode"
        );
        // Stale ownership tracking is forgotten so future follow_local never strips it.
        assert!(!ClaudeAdapter::claude_permission_mode_meta_path(&paths).exists());
    }

    #[test]
    fn permission_mode_follow_local_never_writes_and_strips_managed_stale_values() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        let mut state = read_switch_state(&paths);
        state.claude_permission_mode = crate::config::ClaudePermissionMode::FollowLocal;
        save_switch_state(&paths, &state).unwrap();

        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();

        // Profile omits the key entirely so Claude Code falls back to local config.
        let prof = read_json_object_or_empty(&ClaudeAdapter::profile_3p_path(&paths)).unwrap();
        assert!(prof.get("codeDefaultPermissionMode").is_none());
        // CLI settings.json must not gain a defaultMode key.
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        if cc_settings.exists() {
            let cc = read_json_object_or_empty(&cc_settings).unwrap();
            assert!(
                cc.get("permissions")
                    .and_then(|p| p.get("defaultMode"))
                    .is_none(),
                "follow_local must never write defaultMode"
            );
        }
        assert!(ClaudeAdapter::is_claude_code_permission_mode_synced(&paths));
        assert!(!ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap());

        // Legacy upgrade scenario: Tako previously wrote acceptEdits (tracked), user now
        // picks follow_local -> the stale managed value is stripped, nothing else touched.
        let mut cc = read_json_object_or_empty(&cc_settings).unwrap_or_default();
        let perms = cc.entry("permissions".to_string()).or_insert_with(|| Value::Object(Map::new()));
        if let Some(obj) = perms.as_object_mut() {
            obj.insert("defaultMode".to_string(), Value::String("acceptEdits".to_string()));
        }
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(&cc_settings, serde_json::to_vec_pretty(&Value::Object(cc)).unwrap()).unwrap();
        ClaudeAdapter::write_claude_permission_mode_meta(
            &paths,
            &ClaudePermissionModeMeta {
                managed_value: Some("acceptEdits".to_string()),
                preexisting_value: None,
            },
        )
        .unwrap();
        assert!(!ClaudeAdapter::is_claude_code_permission_mode_synced(&paths));
        assert!(ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap());
        let cc_after = read_json_object_or_empty(&cc_settings).unwrap();
        assert!(
            cc_after
                .get("permissions")
                .and_then(|p| p.get("defaultMode"))
                .is_none(),
            "follow_local must strip stale Tako-managed defaultMode"
        );
    }

    #[test]
    fn permission_mode_explicit_choices_write_wire_values() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        for (mode, wire) in [
            (crate::config::ClaudePermissionMode::Standard, "default"),
            (crate::config::ClaudePermissionMode::Plan, "plan"),
            (crate::config::ClaudePermissionMode::BypassPermissions, "bypassPermissions"),
            (crate::config::ClaudePermissionMode::AcceptEdits, "acceptEdits"),
        ] {
            let mut state = read_switch_state(&paths);
            state.claude_permission_mode = mode;
            save_switch_state(&paths, &state).unwrap();
            let adapter = ClaudeAdapter;
            adapter.apply_mode(&paths, AppMode::Tako).unwrap();
            let prof = read_json_object_or_empty(&ClaudeAdapter::profile_3p_path(&paths)).unwrap();
            assert_eq!(
                prof.get("codeDefaultPermissionMode").and_then(Value::as_str),
                Some(wire)
            );
            let cc = read_json_object_or_empty(&ClaudeAdapter::claude_code_settings_path(&paths)).unwrap();
            assert_eq!(
                cc.get("permissions")
                    .and_then(|p| p.get("defaultMode"))
                    .and_then(Value::as_str),
                Some(wire)
            );
        }
    }

    #[test]
    fn permission_mode_migration_honors_preexisting_local_default_mode_and_sticks() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        // Legacy state file without the new claudePermissionMode key.
        let default_state = crate::config::SwitchState::default_for(&paths);
        let mut raw = serde_json::to_value(&default_state).unwrap();
        raw.as_object_mut().unwrap().remove("claudePermissionMode");
        fs::create_dir_all(paths.state_path().parent().unwrap()).unwrap();
        fs::write(paths.state_path(), serde_json::to_vec_pretty(&raw).unwrap()).unwrap();

        // The user already pinned a defaultMode locally before the upgrade.
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(
            &cc_settings,
            br#"{"permissions":{"defaultMode":"plan"}}"#,
        )
        .unwrap();

        let state = read_switch_state(&paths);
        assert_eq!(
            state.claude_permission_mode,
            crate::config::ClaudePermissionMode::FollowLocal,
            "upgrade must honor a pre-existing local defaultMode"
        );
        // Migration is persisted: even after the user later deletes the local defaultMode,
        // follow_local sticks instead of flipping back to acceptEdits.
        fs::remove_file(&cc_settings).unwrap();
        let state_again = read_switch_state(&paths);
        assert_eq!(
            state_again.claude_permission_mode,
            crate::config::ClaudePermissionMode::FollowLocal,
            "migrated preference must be persisted, not re-derived"
        );
    }

    #[test]
    fn permission_mode_upgrade_without_local_default_mode_is_stable_no_oscillation() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        // Legacy upgrade: state file without the key, no local defaultMode anywhere.
        let default_state = crate::config::SwitchState::default_for(&paths);
        let mut raw = serde_json::to_value(&default_state).unwrap();
        raw.as_object_mut().unwrap().remove("claudePermissionMode");
        fs::create_dir_all(paths.state_path().parent().unwrap()).unwrap();
        fs::write(paths.state_path(), serde_json::to_vec_pretty(&raw).unwrap()).unwrap();

        // First read resolves bypassPermissions (the all-allow default) and persists it.
        assert_eq!(
            read_switch_state(&paths).claude_permission_mode,
            crate::config::ClaudePermissionMode::BypassPermissions
        );
        // Tako writes its managed value into settings.json...
        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        let cc = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("bypassPermissions")
        );
        // ...and every subsequent read stays bypassPermissions instead of flipping to follow_local
        // just because a defaultMode now exists on disk.
        for round in 0..3 {
            assert_eq!(
                read_switch_state(&paths).claude_permission_mode,
                crate::config::ClaudePermissionMode::BypassPermissions,
                "round {round}: preference must not oscillate"
            );
            assert!(!ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap());
        }
    }

    #[test]
    fn permission_mode_fresh_install_with_local_default_mode_follows_local() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        // No switch-state.json at all (first install), but the user already ran Claude Code
        // with a pinned defaultMode.
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(&cc_settings, br#"{"permissions":{"defaultMode":"plan"}}"#).unwrap();

        assert_eq!(
            read_switch_state(&paths).claude_permission_mode,
            crate::config::ClaudePermissionMode::FollowLocal,
            "first install must respect a pre-existing local defaultMode"
        );
    }

    #[test]
    fn permission_mode_migration_tolerates_utf8_bom_settings() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        // Windows editors often save settings.json with a UTF-8 BOM.
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        let mut bom = "\u{feff}".to_string();
        bom.push_str(r#"{"permissions":{"defaultMode":"plan"}}"#);
        fs::write(&cc_settings, bom.as_bytes()).unwrap();

        assert_eq!(
            read_switch_state(&paths).claude_permission_mode,
            crate::config::ClaudePermissionMode::FollowLocal,
            "BOM-prefixed settings.json must still be detected"
        );
    }

    #[test]
    fn permission_mode_migration_ignores_tako_owned_default_mode() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        // Simulate a partially-migrated install: Tako already wrote and owns acceptEdits,
        // but the state file still lacks the key (e.g. state file restored from backup).
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(&cc_settings, br#"{"permissions":{"defaultMode":"acceptEdits"}}"#).unwrap();
        ClaudeAdapter::write_claude_permission_mode_meta(
            &paths,
            &ClaudePermissionModeMeta {
                managed_value: Some("acceptEdits".to_string()),
                preexisting_value: None,
            },
        )
        .unwrap();

        assert_eq!(
            read_switch_state(&paths).claude_permission_mode,
            crate::config::ClaudePermissionMode::BypassPermissions,
            "Tako-owned defaultMode must not count as user-authored"
        );
    }

    #[test]
    fn permission_mode_restores_preexisting_user_value_when_management_stops() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        // The user pinned plan mode locally before ever touching Tako Switch.
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(&cc_settings, br#"{"permissions":{"defaultMode":"plan"}}"#).unwrap();

        // Even with an explicit acceptEdits preference, background apply_mode must not
        // overwrite the user's own plan-mode setting — only the deliberate takeover may.
        let mut st = read_switch_state(&paths);
        st.claude_permission_mode = crate::config::ClaudePermissionMode::AcceptEdits;
        st.claude_permission_mode_bypass_upgraded = true;
        save_switch_state(&paths, &st).unwrap();
        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let cc_bg = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc_bg.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("plan"),
            "background apply_mode must not overwrite a user-owned value even in explicit mode"
        );
        ClaudeAdapter::force_claude_code_permission_mode(&paths, true).unwrap();
        let cc = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("acceptEdits"),
            "deliberate takeover must write the chosen mode"
        );

        // Switching to follow_local restores the original plan mode instead of deleting it.
        let mut state = read_switch_state(&paths);
        state.claude_permission_mode = crate::config::ClaudePermissionMode::FollowLocal;
        save_switch_state(&paths, &state).unwrap();
        ClaudeAdapter::sync_claude_code_permission_mode(&paths, true).unwrap();
        let cc_follow = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc_follow.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("plan"),
            "follow_local must restore the pre-takeover user value"
        );
        assert!(!ClaudeAdapter::claude_permission_mode_meta_path(&paths).exists());

        // Ownership fully released: Official mode must not touch the restored user value.
        state.claude_permission_mode = crate::config::ClaudePermissionMode::AcceptEdits;
        state.claude_permission_mode_bypass_upgraded = true;
        save_switch_state(&paths, &state).unwrap();
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let cc_off = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc_off.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("plan"),
            "restored user value must survive Official mode"
        );
    }

    #[test]
    fn permission_mode_background_sync_never_overwrites_user_hand_edit() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        // Tako writes bypassPermissions under management.
        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        assert_eq!(
            read_json_object_or_empty(&cc_settings).unwrap()
                .get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("bypassPermissions")
        );

        // User hand-edits the managed value to plan mode.
        let mut cc = read_json_object_or_empty(&cc_settings).unwrap();
        cc.get_mut("permissions")
            .and_then(Value::as_object_mut)
            .unwrap()
            .insert("defaultMode".to_string(), Value::String("plan".to_string()));
        fs::write(&cc_settings, serde_json::to_vec_pretty(&Value::Object(cc)).unwrap()).unwrap();

        // Background maintenance (profile repair / re-apply) must NOT overwrite the edit.
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let cc_after = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc_after.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("plan"),
            "background apply_mode must respect the user's hand-edit"
        );
        assert!(!ClaudeAdapter::claude_permission_mode_meta_path(&paths).exists(),
            "stale ownership must be released");

        // Multi-round stability: ownership is released, so every further background sync
        // converges — no re-apply, no overwrite, round after round.
        assert!(ClaudeAdapter::is_claude_code_permission_mode_synced(&paths),
            "sync must converge once ownership is released");
        assert!(!ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap(),
            "profile repair must not re-trigger after ownership release");
        for round in 2..=3 {
            adapter.apply_mode(&paths, AppMode::Tako).unwrap();
            let cc_round = read_json_object_or_empty(&cc_settings).unwrap();
            assert_eq!(
                cc_round.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
                Some("plan"),
                "round {round}: user hand-edit must survive repeated background sync"
            );
            assert!(ClaudeAdapter::is_claude_code_permission_mode_synced(&paths));
        }

        // A deliberate UI takeover still wins — and captures the hand-edit for restoration.
        ClaudeAdapter::force_claude_code_permission_mode(&paths, true).unwrap();
        let cc_forced = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc_forced.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("bypassPermissions")
        );
        let mut state = read_switch_state(&paths);
        state.claude_permission_mode = crate::config::ClaudePermissionMode::FollowLocal;
        save_switch_state(&paths, &state).unwrap();
        ClaudeAdapter::sync_claude_code_permission_mode(&paths, true).unwrap();
        let cc_restored = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc_restored.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("plan"),
            "follow_local must restore the user's hand-edited value, not delete it"
        );
    }

    #[test]
    fn permission_mode_follow_local_never_reads_or_writes_unmanaged_file() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        let mut state = read_switch_state(&paths);
        state.claude_permission_mode = crate::config::ClaudePermissionMode::FollowLocal;
        save_switch_state(&paths, &state).unwrap();

        // Corrupt settings.json must not break follow_local sync: Tako never touched the key,
        // so the file is neither read nor written — a parse error cannot surface.
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(&cc_settings, b"{ this is not valid json !!!").unwrap();
        let before = fs::read(&cc_settings).unwrap();
        ClaudeAdapter::sync_claude_code_permission_mode(&paths, true).unwrap();
        assert_eq!(fs::read(&cc_settings).unwrap(), before, "corrupt file must be untouched");
        // Same guarantee on the management-off path.
        ClaudeAdapter::sync_claude_code_permission_mode(&paths, false).unwrap();
        assert_eq!(fs::read(&cc_settings).unwrap(), before);

        // Missing file is equally fine.
        fs::remove_file(&cc_settings).unwrap();
        ClaudeAdapter::sync_claude_code_permission_mode(&paths, true).unwrap();
        assert!(!cc_settings.exists());
    }

    #[test]
    fn permission_mode_stale_meta_cleaned_when_settings_deleted() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        // Tako owns the key, then the user deletes the whole settings file.
        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        assert!(ClaudeAdapter::claude_permission_mode_meta_path(&paths).exists());
        fs::remove_file(&cc_settings).unwrap();

        // Switching to Official cleans up the stale ownership metadata.
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(
            !ClaudeAdapter::claude_permission_mode_meta_path(&paths).exists(),
            "stale ownership metadata must be removed when the file is gone"
        );
    }

    #[test]
    fn permission_mode_desktop_official_keeps_cli_managed_value() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        // Desktop in Tako mode owns bypassPermissions.
        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        assert_eq!(
            read_json_object_or_empty(&cc_settings).unwrap()
                .get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("bypassPermissions")
        );

        // CLI switches to Tako management: env vars prove it on disk.
        let mut cc = read_json_object_or_empty(&cc_settings).unwrap();
        let env = cc.entry("env".to_string()).or_insert_with(|| Value::Object(Map::new()));
        if let Some(obj) = env.as_object_mut() {
            obj.insert(
                "ANTHROPIC_BASE_URL".to_string(),
                Value::String(crate::agy_proxy::claude_code_proxy_base_url()),
            );
        }
        fs::write(&cc_settings, serde_json::to_vec_pretty(&Value::Object(cc)).unwrap()).unwrap();
        assert_eq!(crate::cli_tools::read_claude_cli_mode(&paths), AppMode::Tako);

        // Desktop alone goes back to Official: the CLI is still managed, so defaultMode stays.
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let cc_after = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc_after.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("bypassPermissions"),
            "CLI-managed defaultMode must survive desktop-only Official switch"
        );

        // Once the CLI leaves Tako management too, the value is stripped.
        let mut cc2 = read_json_object_or_empty(&cc_settings).unwrap();
        if let Some(obj) = cc2.get_mut("env").and_then(Value::as_object_mut) {
            obj.remove("ANTHROPIC_BASE_URL");
        }
        fs::write(&cc_settings, serde_json::to_vec_pretty(&Value::Object(cc2)).unwrap()).unwrap();
        assert_eq!(crate::cli_tools::read_claude_cli_mode(&paths), AppMode::Official);
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let cc_final = read_json_object_or_empty(&cc_settings).unwrap();
        assert!(
            cc_final.get("permissions").and_then(|p| p.get("defaultMode")).is_none(),
            "unmanaged value must be stripped once nothing uses it"
        );
    }

    #[test]
    fn permission_mode_cli_tako_switch_never_overwrites_hand_edit_in_single_click() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        // Desktop already Tako-managed and owning bypassPermissions.
        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);

        // User hand-edits the managed value to plan mode.
        let mut cc = read_json_object_or_empty(&cc_settings).unwrap();
        cc.get_mut("permissions")
            .and_then(Value::as_object_mut)
            .unwrap()
            .insert("defaultMode".to_string(), Value::String("plan".to_string()));
        fs::write(&cc_settings, serde_json::to_vec_pretty(&Value::Object(cc)).unwrap()).unwrap();

        // A single CLI switch click runs sync + profile repair back to back: the hand-edit
        // must survive the whole sequence, not just the first half.
        crate::cli_tools::set_cli_tool_mode_for_paths(
            &paths,
            crate::cli_tools::CliToolId::ClaudeCli,
            AppMode::Tako,
        )
        .unwrap();
        let cc_after = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc_after.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("plan"),
            "single CLI switch must never overwrite the user's hand-edit"
        );
        assert!(ClaudeAdapter::is_claude_code_permission_mode_synced(&paths));
        // Repeated clicks stay converged.
        crate::cli_tools::set_cli_tool_mode_for_paths(
            &paths,
            crate::cli_tools::CliToolId::ClaudeCli,
            AppMode::Tako,
        )
        .unwrap();
        let cc_repeat = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc_repeat.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("plan")
        );
    }

    #[test]
    fn permission_mode_migration_never_overwrites_corrupt_state_file() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.state_path().parent().unwrap()).unwrap();
        // A corrupt existing state file must be preserved byte-for-byte; the migration
        // only applies in memory.
        let corrupt = b"{ not valid json {{{";
        fs::write(paths.state_path(), corrupt).unwrap();
        let _ = read_switch_state(&paths);
        assert_eq!(
            fs::read(paths.state_path()).unwrap(),
            corrupt,
            "corrupt state file must never be overwritten with factory defaults"
        );
    }

    #[test]
    fn permission_mode_legacy_accept_edits_state_upgrades_once_to_bypass_permissions() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        // Legacy install from before the all-allow default release: the persisted preference is exactly the old
        // default acceptEdits, Tako owns the matching defaultMode on disk, and the
        // one-shot upgrade marker is absent.
        let mut raw = serde_json::to_value(crate::config::SwitchState::default_for(&paths)).unwrap();
        let obj = raw.as_object_mut().unwrap();
        obj.insert("claudePermissionMode".to_string(), Value::String("acceptEdits".to_string()));
        obj.remove("claudePermissionModeBypassUpgraded");
        fs::create_dir_all(paths.state_path().parent().unwrap()).unwrap();
        fs::write(paths.state_path(), serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(&cc_settings, br#"{"permissions":{"defaultMode":"acceptEdits"}}"#).unwrap();
        ClaudeAdapter::write_claude_permission_mode_meta(
            &paths,
            &ClaudePermissionModeMeta {
                managed_value: Some("acceptEdits".to_string()),
                preexisting_value: None,
            },
        )
        .unwrap();

        // The upgrade flips the persisted preference to bypassPermissions exactly once.
        let upgraded = read_switch_state(&paths);
        assert_eq!(
            upgraded.claude_permission_mode,
            crate::config::ClaudePermissionMode::BypassPermissions,
            "legacy acceptEdits default must upgrade to bypassPermissions"
        );
        assert!(upgraded.claude_permission_mode_bypass_upgraded);

        // Background maintenance converges both surfaces onto the new default.
        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let cc = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("bypassPermissions"),
            "Tako-owned acceptEdits must converge to bypassPermissions"
        );
        let prof = read_json_object_or_empty(&ClaudeAdapter::profile_3p_path(&paths)).unwrap();
        assert_eq!(
            prof.get("codeDefaultPermissionMode").and_then(Value::as_str),
            Some("bypassPermissions")
        );

        // The user then deliberately re-picks acceptEdits: the one-shot marker must keep
        // their choice instead of upgrading them again.
        let mut state = read_switch_state(&paths);
        state.claude_permission_mode = crate::config::ClaudePermissionMode::AcceptEdits;
        save_switch_state(&paths, &state).unwrap();
        for round in 0..2 {
            assert_eq!(
                read_switch_state(&paths).claude_permission_mode,
                crate::config::ClaudePermissionMode::AcceptEdits,
                "round {round}: deliberate acceptEdits re-pick must survive the one-shot upgrade"
            );
        }
    }

    #[test]
    fn permission_mode_upgrade_skips_non_default_modes_and_user_hand_edits() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        // A legacy install whose user hand-edited the Tako-managed defaultMode away from
        // acceptEdits must keep their edit after the upgrade converges: only the persisted
        // preference flips, the background sync never overwrites the user's value.
        let mut raw = serde_json::to_value(crate::config::SwitchState::default_for(&paths)).unwrap();
        let obj = raw.as_object_mut().unwrap();
        obj.insert("claudePermissionMode".to_string(), Value::String("acceptEdits".to_string()));
        obj.remove("claudePermissionModeBypassUpgraded");
        fs::create_dir_all(paths.state_path().parent().unwrap()).unwrap();
        fs::write(paths.state_path(), serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(&cc_settings, br#"{"permissions":{"defaultMode":"plan"}}"#).unwrap();
        ClaudeAdapter::write_claude_permission_mode_meta(
            &paths,
            &ClaudePermissionModeMeta {
                managed_value: Some("acceptEdits".to_string()),
                preexisting_value: None,
            },
        )
        .unwrap();

        assert_eq!(
            read_switch_state(&paths).claude_permission_mode,
            crate::config::ClaudePermissionMode::BypassPermissions
        );
        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let cc = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("plan"),
            "user hand-edited defaultMode must survive the bypass upgrade"
        );

        // Users on any non-default mode are never touched by the upgrade.
        for (mode, wire) in [
            (crate::config::ClaudePermissionMode::Standard, "default"),
            (crate::config::ClaudePermissionMode::Plan, "plan"),
            (crate::config::ClaudePermissionMode::FollowLocal, "follow_local"),
        ] {
            let tmp2 = TempDir::new().unwrap();
            let paths2 = AppPaths::for_test(tmp2.path());
            let mut raw2 = serde_json::to_value(crate::config::SwitchState::default_for(&paths2)).unwrap();
            let obj2 = raw2.as_object_mut().unwrap();
            obj2.insert("claudePermissionMode".to_string(), Value::String(wire.to_string()));
            obj2.remove("claudePermissionModeBypassUpgraded");
            fs::create_dir_all(paths2.state_path().parent().unwrap()).unwrap();
            fs::write(paths2.state_path(), serde_json::to_vec_pretty(&raw2).unwrap()).unwrap();
            assert_eq!(
                read_switch_state(&paths2).claude_permission_mode,
                mode,
                "{wire} must never be upgraded to bypassPermissions"
            );
            // The marker still records the upgrade as done for this install.
            assert!(read_switch_state(&paths2).claude_permission_mode_bypass_upgraded);
        }
    }

    #[test]
    fn cli_only_install_converges_permission_mode_on_ensure_hook() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        // CLI-only legacy install: the desktop app is not Tako-managed, but the CLI points
        // at the local gateway, Tako owns the old acceptEdits defaultMode, and the state
        // file still carries the legacy persisted preference.
        let mut raw = serde_json::to_value(crate::config::SwitchState::default_for(&paths)).unwrap();
        let obj = raw.as_object_mut().unwrap();
        obj.insert("claudePermissionMode".to_string(), Value::String("acceptEdits".to_string()));
        obj.remove("claudePermissionModeBypassUpgraded");
        fs::create_dir_all(paths.state_path().parent().unwrap()).unwrap();
        fs::write(paths.state_path(), serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(
            &cc_settings,
            br#"{"env":{"ANTHROPIC_BASE_URL":"http://127.0.0.1:18419/claude"},"permissions":{"defaultMode":"acceptEdits"}}"#,
        )
        .unwrap();
        ClaudeAdapter::write_claude_permission_mode_meta(
            &paths,
            &ClaudePermissionModeMeta {
                managed_value: Some("acceptEdits".to_string()),
                preexisting_value: None,
            },
        )
        .unwrap();
        assert_eq!(crate::cli_tools::read_claude_cli_mode(&paths), AppMode::Tako);

        // The migration flips the preference in the state file...
        assert_eq!(
            read_switch_state(&paths).claude_permission_mode,
            crate::config::ClaudePermissionMode::BypassPermissions
        );
        // ...but the desktop profile repair is a no-op for CLI-only installs, so without
        // the hook the settings.json would stay on acceptEdits forever.
        assert!(!ClaudeAdapter::is_claude_code_permission_mode_synced(&paths));
        assert!(ClaudeAdapter::ensure_claude_code_cli_permission_mode_up_to_date(&paths).unwrap());
        let cc = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("bypassPermissions"),
            "CLI-only install must converge to the upgraded default"
        );
        assert!(ClaudeAdapter::is_claude_code_permission_mode_synced(&paths));
        // Converged: the hook is a no-op from here on.
        assert!(!ClaudeAdapter::ensure_claude_code_cli_permission_mode_up_to_date(&paths).unwrap());
    }

    #[test]
    fn cli_only_ensure_hook_never_overwrites_user_hand_edit() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        // CLI-only install where the user hand-edited the managed defaultMode to plan:
        // even though the state preference upgraded to bypassPermissions, the hook must
        // leave the user's value untouched and release stale ownership.
        let mut state = read_switch_state(&paths);
        state.claude_permission_mode = crate::config::ClaudePermissionMode::BypassPermissions;
        state.claude_permission_mode_bypass_upgraded = true;
        save_switch_state(&paths, &state).unwrap();
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(
            &cc_settings,
            br#"{"env":{"ANTHROPIC_BASE_URL":"http://127.0.0.1:18419/claude"},"permissions":{"defaultMode":"plan"}}"#,
        )
        .unwrap();
        ClaudeAdapter::write_claude_permission_mode_meta(
            &paths,
            &ClaudePermissionModeMeta {
                managed_value: Some("acceptEdits".to_string()),
                preexisting_value: None,
            },
        )
        .unwrap();

        assert!(ClaudeAdapter::ensure_claude_code_cli_permission_mode_up_to_date(&paths).unwrap());
        let cc = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("plan"),
            "user hand-edited defaultMode must survive the CLI ensure hook"
        );
        assert!(!ClaudeAdapter::claude_permission_mode_meta_path(&paths).exists(),
            "stale ownership must be released after respecting the hand-edit");
        // Ownership released: converged, no further action.
        assert!(ClaudeAdapter::is_claude_code_permission_mode_synced(&paths));
        assert!(!ClaudeAdapter::ensure_claude_code_cli_permission_mode_up_to_date(&paths).unwrap());
    }

    #[test]
    fn cli_only_ensure_hook_noop_for_official_cli() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        // CLI in Official mode (no gateway base URL): the hook must not touch anything.
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(&cc_settings, br#"{"permissions":{"defaultMode":"acceptEdits"}}"#).unwrap();
        assert_eq!(crate::cli_tools::read_claude_cli_mode(&paths), AppMode::Official);
        assert!(!ClaudeAdapter::ensure_claude_code_cli_permission_mode_up_to_date(&paths).unwrap());
        let cc = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc.get("permissions").and_then(|p| p.get("defaultMode")).and_then(Value::as_str),
            Some("acceptEdits"),
            "Official-mode CLI config must never be touched"
        );
    }

    #[test]
    fn claude_3p_subagent_haiku_tier_and_non_claude_subagent_model_end_to_end() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        // Seed a full Claude catalog cache including Haiku and non-Claude models.
        let catalog = serde_json::json!({
            "data": [
                {"id": "claude-opus-5-5", "display_name": "Claude Opus 5.5", "anthropic_family_tier": "opus", "is_family_default": true},
                {"id": "claude-sonnet-5-5", "display_name": "Claude Sonnet 5.5", "anthropic_family_tier": "sonnet", "is_family_default": true},
                {"id": "claude-fable-5-2", "display_name": "Claude Fable 5.2", "anthropic_family_tier": "fable", "is_family_default": true},
                {"id": "claude-haiku-5-5", "display_name": "Claude Haiku 5.5", "anthropic_family_tier": "haiku", "is_family_default": true},
                {"id": "deepseek-v4.1-flash", "display_name": "DeepSeek V4.1 Flash"},
                {"id": "glm-5.4", "display_name": "GLM 5.4"}
            ]
        });
        write_atomic(
            &paths.switch_dir().join("claude-catalog.json"),
            serde_json::to_vec(&catalog).unwrap().as_slice(),
            false,
        )
        .unwrap();

        // User pins a non-Claude subagent model in ~/.claude/settings.json that isn't even
        // in their Simple Mode / Custom filter (`glm-5.4`) and sets workflow subagent to `deepseek-v4.1-flash`.
        let cc_settings = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(cc_settings.parent().unwrap()).unwrap();
        fs::write(
            &cc_settings,
            br#"{
                "env": {
                    "CLAUDE_CODE_SUBAGENT_MODEL": "deepseek-v4.1-flash",
                    "CLAUDE_CODE_WORKFLOW_SUBAGENT_MODEL": "glm-5.4",
                    "CLAUDE_CODE_SUBAGENT_MODEL_FORCE": "1"
                }
            }"#,
        )
        .unwrap();

        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();

        // 1. User's ~/.claude/settings.json env values must NEVER be mutated or encoded in place.
        let cc_after = read_json_object_or_empty(&cc_settings).unwrap();
        assert_eq!(
            cc_after["env"]["CLAUDE_CODE_SUBAGENT_MODEL"].as_str(),
            Some("deepseek-v4.1-flash")
        );
        assert_eq!(
            cc_after["env"]["CLAUDE_CODE_WORKFLOW_SUBAGENT_MODEL"].as_str(),
            Some("glm-5.4")
        );

        // 2. 3p profile `inferenceModels` includes Haiku tier (`anthropicFamilyTier="haiku"`,
        //    `isFamilyDefault=true`) AND both non-Claude subagent models in wire-encoded form.
        let prof = read_json_object_or_empty(&ClaudeAdapter::profile_3p_path(&paths)).unwrap();
        let models = prof["inferenceModels"].as_array().unwrap();
        let haiku = models
            .iter()
            .find(|m| m["name"].as_str() == Some("claude-haiku-5-5"))
            .expect("claude-haiku-5-5 must be included in 3p inferenceModels");
        assert_eq!(haiku["anthropicFamilyTier"].as_str(), Some("haiku"));
        assert_eq!(haiku["isFamilyDefault"].as_bool(), Some(true));

        let ds_wire = encode_claude_wire_model_id("deepseek-v4.1-flash");
        let glm_wire = encode_claude_wire_model_id("glm-5.4");
        assert!(models.iter().any(|m| m["name"].as_str() == Some(ds_wire.as_str())));
        assert!(models.iter().any(|m| m["name"].as_str() == Some(glm_wire.as_str())));

        // 3. Launch env forwards wire-encoded subagent models to Claude Desktop without
        //    polluting global OS environment or modifying settings.json.
        let local_cfg = ClaudeAdapter::read_claude_local_subagent_config(&paths);
        assert_eq!(
            local_cfg.launch_env_vars(),
            vec![
                ("CLAUDE_CODE_SUBAGENT_MODEL".to_string(), ds_wire.clone()),
                (
                    "CLAUDE_CODE_WORKFLOW_SUBAGENT_MODEL".to_string(),
                    glm_wire.clone()
                ),
                (
                    "CLAUDE_CODE_SUBAGENT_MODEL_FORCE".to_string(),
                    "1".to_string()
                ),
            ]
        );

        // 4. Diagnostics surface both Haiku tier readiness and custom subagent whitelist status.
        let diag = adapter.diagnose(&paths);
        assert!(diag.notes.iter().any(|n| n.contains("子代理 Haiku 档位: 已就绪 (claude-haiku-5-5)")));
        assert!(diag.notes.iter().any(|n| n.contains("自定义子代理模型: deepseek-v4.1-flash")));

        // 5. Updating user's ~/.claude/settings.json to map ANTHROPIC_DEFAULT_HAIKU_MODEL to
        //    a non-Claude model causes ensure_tako_profile_up_to_date to refresh the 3p profile
        //    and wire `anthropicFamilyTier="haiku"` onto the wire-encoded entry.
        fs::write(
            &cc_settings,
            br#"{
                "env": {
                    "CLAUDE_CODE_SUBAGENT_MODEL": "deepseek-v4.1-flash",
                    "ANTHROPIC_DEFAULT_HAIKU_MODEL": "deepseek-v4.1-flash"
                }
            }"#,
        )
        .unwrap();
        assert!(ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap());
        assert!(!ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap());

        let prof2 = read_json_object_or_empty(&ClaudeAdapter::profile_3p_path(&paths)).unwrap();
        let models2 = prof2["inferenceModels"].as_array().unwrap();
        let ds_entry = models2
            .iter()
            .find(|m| m["name"].as_str() == Some(ds_wire.as_str()))
            .unwrap();
        assert_eq!(ds_entry["anthropicFamilyTier"].as_str(), Some("haiku"));
        assert_eq!(ds_entry["isFamilyDefault"].as_bool(), Some(true));
        let native_haiku = models2
            .iter()
            .find(|m| m["name"].as_str() == Some("claude-haiku-5-5"))
            .unwrap();
        assert!(
            native_haiku.get("isFamilyDefault").is_none(),
            "previous haiku default flag must be cleared when user overrides ANTHROPIC_DEFAULT_HAIKU_MODEL"
        );
    }

    #[test]
    fn claude_local_subagent_encoding_preserves_aliases_and_strips_1m_suffix() {
        assert!(is_claude_model_alias("haiku"));
        assert!(is_claude_model_alias("SONNET[1m]"));
        assert!(is_claude_model_alias("inherit"));
        assert!(!is_claude_model_alias("deepseek-v4.1-flash"));
        assert!(!is_claude_model_alias("claude-haiku-5-5"));

        assert_eq!(encode_claude_desktop_subagent_model("haiku"), "haiku");
        assert_eq!(encode_claude_desktop_subagent_model("inherit"), "inherit");
        assert_eq!(
            encode_claude_desktop_subagent_model("claude-sonnet-5-5[1m]"),
            "claude-sonnet-5-5"
        );
        let ds_wire = encode_claude_desktop_subagent_model("deepseek-v4.1-flash[1m]");
        assert_eq!(ds_wire, encode_claude_wire_model_id("deepseek-v4.1-flash"));
        assert_eq!(
            canonicalize_claude_local_model_id(&ds_wire).as_deref(),
            Some("deepseek-v4.1-flash")
        );
        assert_eq!(canonicalize_claude_local_model_id("haiku"), None);
    }

    #[test]
    fn ensure_tako_profile_up_to_date_upgrades_legacy_profile_missing_haiku() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        // Simulate legacy v2.4.24 pre-filtered claude-catalog.json (without Haiku) alongside
        // a persisted unified catalog bucket that DOES contain claude-haiku-5-5.
        let legacy_catalog = serde_json::json!({
            "data": [
                {"id": "claude-opus-5-5", "display_name": "Claude Opus 5.5", "anthropic_family_tier": "opus", "is_family_default": true},
                {"id": "claude-sonnet-5-5", "display_name": "Claude Sonnet 5.5", "anthropic_family_tier": "sonnet", "is_family_default": true}
            ]
        });
        write_atomic(
            &paths.switch_dir().join("claude-catalog.json"),
            serde_json::to_vec(&legacy_catalog).unwrap().as_slice(),
            false,
        )
        .unwrap();

        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let prof_before = read_json_object_or_empty(&ClaudeAdapter::profile_3p_path(&paths)).unwrap();
        assert!(
            !prof_before["inferenceModels"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["anthropicFamilyTier"].as_str() == Some("haiku"))
        );

        // Now persist unified catalog containing claude-haiku-5-5 (even with server
        // recommended_models omitting Haiku, mirroring live production).
        let state = read_switch_state(&paths);
        let cred_tag = crate::config::catalog_cred_tag_for_main_key(&paths).unwrap();
        let unified = serde_json::json!({
            "schema_version": 2,
            "models": [
                {"id": "claude-opus-5-5", "primary_capability": "chat", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-sonnet-5-5", "primary_capability": "chat", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-haiku-5-5", "primary_capability": "chat", "supported_endpoint_types": ["anthropic"]}
            ],
            "client_presets": {
                "desktop": {
                    "claude": {
                        "recommended_models": ["claude-opus-5-5", "claude-sonnet-5-5"]
                    }
                }
            }
        });
        crate::config::write_persisted_catalog_bucket(
            &paths,
            &state.normalized_base_url(),
            &cred_tag,
            None,
            unified,
        )
        .unwrap();

        assert!(ClaudeAdapter::ensure_tako_profile_up_to_date(&paths).unwrap());
        let prof_after = read_json_object_or_empty(&ClaudeAdapter::profile_3p_path(&paths)).unwrap();
        let haiku = prof_after["inferenceModels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"].as_str() == Some("claude-haiku-5-5"))
            .expect("upgrade must backfill claude-haiku-5-5 from persisted catalog");
        assert_eq!(haiku["anthropicFamilyTier"].as_str(), Some("haiku"));
        assert_eq!(haiku["isFamilyDefault"].as_bool(), Some(true));
    }

    #[test]
    fn claude_desktop_official_restores_latest_applied_profile_from_cc_switch() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();

        let meta_path = ClaudeAdapter::meta_3p_path(&paths);
        fs::create_dir_all(meta_path.parent().unwrap()).unwrap();
        let write_meta = |applied_id: &str| {
            let meta = serde_json::json!({
                "appliedId": applied_id,
                "entries": [
                    { "id": "orig-profile", "name": "Original", "provider": "gateway" },
                    { "id": "cc-switch-profile", "name": "CC Switch", "provider": "gateway" }
                ]
            });
            fs::write(&meta_path, serde_json::to_vec_pretty(&meta).unwrap()).unwrap();
        };
        write_meta("orig-profile");

        let adapter = ClaudeAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert_eq!(
            read_json_object_or_empty(&meta_path).unwrap()["appliedId"].as_str(),
            Some(TAKO_CLAUDE_3P_UUID)
        );
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert_eq!(
            read_json_object_or_empty(&meta_path).unwrap()["appliedId"].as_str(),
            Some("orig-profile")
        );

        // CC Switch selects its own Claude Desktop profile after the first backup.
        write_meta("cc-switch-profile");
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let meta = read_json_object_or_empty(&meta_path).unwrap();
        assert_eq!(
            meta["appliedId"].as_str(),
            Some("cc-switch-profile"),
            "must restore the latest CC Switch applied profile, not the stale first backup"
        );
        let entries = meta["entries"].as_array().unwrap();
        assert!(entries
            .iter()
            .any(|e| e["id"].as_str() == Some("cc-switch-profile")));
        assert!(!entries
            .iter()
            .any(|e| e["id"].as_str() == Some(TAKO_CLAUDE_3P_UUID)));
    }

    #[test]
    fn claude_model_settings_default_model_not_stuck_from_first_backup() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_claude_secret"), Some("2"), Some("oauth")).unwrap();
        let settings_path = ClaudeAdapter::claude_code_settings_path(&paths);
        fs::create_dir_all(settings_path.parent().unwrap()).unwrap();
        fs::write(&settings_path, r#"{"model":"user-model"}"#).unwrap();
        let adapter = ClaudeAdapter;

        // First takeover: backup snapshot contains a user `model`.
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(read_backup(&paths, "claude", "claude_code_settings.json")
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.get("model").cloned())
            .is_some());

        // Later the user / CC Switch deletes the model; Tako then injects its
        // default model. Official must remove that default instead of keeping it
        // forever because the stale first backup once had a model.
        let mut root = read_json_object_or_empty(&settings_path).unwrap();
        root.remove("model");
        fs::write(
            &settings_path,
            serde_json::to_vec_pretty(&Value::Object(root)).unwrap(),
        )
        .unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let tako_root = read_json_object_or_empty(&settings_path).unwrap();
        assert_eq!(tako_root["model"].as_str(), Some("claude-opus-5-5"));

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let after = read_json_object_or_empty(&settings_path).unwrap();
        assert!(
            after.get("model").is_none(),
            "Tako default model must be removed when pre-takeover had no model; after={after:?}"
        );
    }
}
