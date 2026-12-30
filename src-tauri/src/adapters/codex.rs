use crate::adapters::{
    read_json_object_or_empty, sync_managed_chinese_markdown, AppId, AppMode, DesktopAppAdapter,
    DiagnosticResult, InstallInfo, EDGEONE_MCP_SERVER_KEY,
};
use crate::agy_proxy::{
    active_gateway_port, codex_fusion_proxy_base_url, codex_managed_proxy_base_url,
    ensure_gateway_service, is_proxy_healthy, is_tako_gateway_route_url,
    stop_gateway_service_if_unused,
};
use crate::config::{
    backup_file_once, read_backup, read_main_api_key, read_switch_state, write_atomic, AppPaths,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::PathBuf;
use toml_edit::{Array, DocumentMut, Item, Table, Value as TomlValue};

#[cfg(target_os = "macos")]
use crate::adapters::{
    activate_or_launch_macos_app, find_macos_app, is_macos_bundle_id_running, quit_macos_bundle_id,
    read_macos_app_bundle_version, sync_macos_apple_languages,
};

pub struct CodexAdapter;

pub const FUSION_CATALOG_FILE_NAME: &str = "tako-switch-model-catalog.json";
pub const MANAGED_CATALOG_FILE_NAME: &str = "tako-switch-managed-catalog.json";
pub const TAKO_MODEL_PREFIX: &str = "tako-";
pub const DEFAULT_CODEX_TAKO_MODEL: &str = "gpt-6.2-sol";
pub const DEFAULT_CODEX_FUSION_MODEL: &str = "tako-gpt-6.2-sol";
pub const CODEX_PURE_VIEW_DETAIL_MODE: &str = "STEPS_COMMANDS";
const CREDENTIALS_STORE_SNAPSHOT_FILE: &str = "cli_auth_credentials_store.snapshot.json";
const CONVERSATION_DETAIL_MODE_SNAPSHOT_FILE: &str =
    "desktop_conversation_detail_mode.snapshot.json";
const PROVIDER_SNAPSHOT_FILE: &str = "provider.snapshot.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StashedTomlString {
    had_key: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_value: Option<String>,
}

/// Per-key snapshot of the provider fields Tako is about to displace in
/// `~/.codex/config.toml`. Unlike the first-ever `config.toml` backup, this is
/// refreshed whenever a third-party switcher (CC Switch) or the user wrote a
/// fresh provider, so switching back never resurrects an older provider.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexProviderSnapshot {
    #[serde(default)]
    provider_captured: bool,
    #[serde(default)]
    model_provider: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    openai_base_url: Option<String>,
    #[serde(default)]
    model_catalog_json: Option<String>,
    /// Whether the pre-takeover auth.json snapshot was captured (distinguishes
    /// a real "absent" recording from a legacy snapshot that predates auth capture).
    #[serde(default)]
    auth_captured: bool,
    #[serde(default)]
    auth_had_file: bool,
    #[serde(default)]
    auth_content: Option<Vec<u8>>,
    /// SHA-256 of the auth.json Tako last wrote. Lets us recognise our own key
    /// even after the Tako main key is rotated or logged out.
    #[serde(default)]
    auth_written_sha256: Option<String>,
}

/// Read-only probe of the Codex login posture used to pick the default mode
/// and to drive the affected-user recovery flow. Never writes any file.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexLoginProbe {
    /// one of: oauth_chatgpt | tako_key_only | other_api_key | keyring | none
    pub live_kind: String,
    /// one of: oauth_chatgpt | other_api_key | missing_or_empty
    pub backup_kind: String,
    /// live auth.json already carries an official ChatGPT OAuth login
    pub official_active: bool,
    /// live file is a leftover hijacked key but the backup still holds an
    /// official OAuth login, so the account can be recovered
    pub recoverable: bool,
    /// credentials store is keyring/auto so files cannot prove the login state
    pub uncertain_keyring: bool,
    /// "fusion" | "tako" | "uncertain"
    pub recommended_mode: String,
    pub live_path: String,
    pub backup_path: String,
}

/// Result of rewriting the fusion catalog file. Codex reads the file only at
/// startup, so a successful rewrite always requires a full client restart.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexCatalogRefresh {
    pub model_count: usize,
    pub needs_restart: bool,
}

fn classify_auth_json(bytes: &[u8], tako_key: Option<&str>) -> &'static str {
    let Ok(val) = serde_json::from_slice::<JsonValue>(bytes) else {
        return "missing_or_empty";
    };
    let Some(obj) = val.as_object() else {
        return "missing_or_empty";
    };
    if obj.get("auth_mode").and_then(JsonValue::as_str) == Some("chatgpt") {
        return "oauth_chatgpt";
    }
    let has_tokens = obj
        .get("tokens")
        .and_then(JsonValue::as_object)
        .map(|t| !t.is_empty())
        .unwrap_or(false);
    if has_tokens {
        return "oauth_chatgpt";
    }
    match obj.get("OPENAI_API_KEY").and_then(JsonValue::as_str) {
        Some(k) if !k.trim().is_empty() => {
            if let Some(tk) = tako_key {
                if tk.trim() == k.trim() {
                    return "tako_key_only";
                }
            }
            "other_api_key"
        }
        _ => "missing_or_empty",
    }
}

fn read_cli_auth_credentials_store(doc: &DocumentMut) -> Option<String> {
    doc.get("cli_auth_credentials_store")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
}

impl CodexAdapter {
    /// Read-only login probe. See `CodexLoginProbe` for the state contract.
    pub fn probe_login_state(paths: &AppPaths) -> CodexLoginProbe {
        let auth_path = Self::auth_path(paths);
        let backup_path = paths.backups_dir("codex").join("auth.json");
        let tako_key = read_main_api_key(paths);

        let live_kind = match fs::read(&auth_path) {
            Ok(bytes) if !bytes.is_empty() => {
                if Self::auth_bytes_are_tako_owned(paths, &bytes) {
                    "tako_key_only".to_string()
                } else {
                    classify_auth_json(&bytes, tako_key.as_deref()).to_string()
                }
            }
            _ => "missing_or_empty".to_string(),
        };
        let backup_kind = match Self::stashed_auth_bytes(paths) {
            Some(bytes) if !bytes.is_empty() => {
                if Self::auth_bytes_are_tako_owned(paths, &bytes) {
                    "missing_or_empty".to_string()
                } else {
                    match classify_auth_json(&bytes, tako_key.as_deref()) {
                        "oauth_chatgpt" => "oauth_chatgpt",
                        "other_api_key" | "tako_key_only" => "other_api_key",
                        _ => "missing_or_empty",
                    }
                    .to_string()
                }
            }
            _ => "missing_or_empty".to_string(),
        };

        let official_active = live_kind == "oauth_chatgpt";
        let recoverable = !official_active
            && live_kind == "tako_key_only"
            && backup_kind == "oauth_chatgpt";

        let store = Self::read_doc(paths)
            .ok()
            .and_then(|doc| read_cli_auth_credentials_store(&doc))
            .unwrap_or_default();
        let stashed_store = Self::read_stashed_credentials_store(paths).unwrap_or_default();
        let uncertain_keyring = (live_kind == "missing_or_empty"
            && matches!(store.as_str(), "keyring" | "auto"))
            || (live_kind == "tako_key_only"
                && backup_kind == "missing_or_empty"
                && matches!(stashed_store.as_str(), "keyring" | "auto"));

        let recommended_mode = if uncertain_keyring {
            // Files cannot prove the login state; keep the legacy Tako-first
            // default but let the UI surface the caveat instead of guessing.
            "uncertain".to_string()
        } else if official_active || recoverable || live_kind == "other_api_key" {
            "fusion".to_string()
        } else {
            "tako".to_string()
        };

        CodexLoginProbe {
            live_kind,
            backup_kind,
            official_active,
            recoverable,
            uncertain_keyring,
            recommended_mode,
            live_path: auth_path.to_string_lossy().to_string(),
            backup_path: backup_path.to_string_lossy().to_string(),
        }
    }

    /// Pick the default non-Official mode for Codex when auto-configuring an
    /// unconfigured (`Official`) installation.
    ///
    /// - In Simple Mode (`UiMode::Simple`), always prefer full-managed (`AppMode::Tako`)
    ///   so first launch works out of the box without hitting the OpenAI login page
    ///   (any existing official `auth.json` is still safely backed up by `apply_mode`).
    /// - In Developer Mode (`UiMode::Developer`), keep the dynamic login probe:
    ///   `AppMode::Fusion` when an official ChatGPT login / recoverable backup /
    ///   custom API key is detected, and `AppMode::Tako` otherwise.
    pub fn default_auto_mode(paths: &AppPaths, ui_mode: crate::config::UiMode) -> AppMode {
        if ui_mode == crate::config::UiMode::Simple {
            return AppMode::Tako;
        }
        if Self::probe_login_state(paths).recommended_mode == "fusion" {
            AppMode::Fusion
        } else {
            AppMode::Tako
        }
    }

    pub fn fusion_catalog_path(paths: &AppPaths) -> PathBuf {
        paths.codex_dir.join(FUSION_CATALOG_FILE_NAME)
    }

    pub fn managed_catalog_path(paths: &AppPaths) -> PathBuf {
        paths.codex_dir.join(MANAGED_CATALOG_FILE_NAME)
    }

    /// True when config.toml already points the built-in OpenAI provider at the
    /// local fusion proxy. Used as the fusion-mode marker (and as a cheap gate
    /// in the proxy hot path).
    pub fn is_fusion_config_doc(doc: &DocumentMut) -> bool {
        doc.get("openai_base_url")
            .and_then(|v| v.as_str())
            .map(|s| is_tako_gateway_route_url(s, "/codex/v1"))
            .unwrap_or(false)
    }

    /// True when config.toml detours the built-in OpenAI provider at the
    /// dedicated full-managed proxy prefix (`/codex-managed`). This is the
    /// current full-managed marker; the `/codex` and `/codex-managed` prefixes
    /// are disjoint strings, so fusion and managed detection never overlap.
    pub fn is_managed_config_doc(doc: &DocumentMut) -> bool {
        doc.get("openai_base_url")
            .and_then(|v| v.as_str())
            .map(|s| is_tako_gateway_route_url(s, "/codex-managed/v1"))
            .unwrap_or(false)
    }

    pub fn is_fusion_active(paths: &AppPaths) -> bool {
        Self::read_doc(paths)
            .map(|doc| {
                Self::is_fusion_config_doc(&doc) && Self::provider_is_tako_default(&doc)
            })
            .unwrap_or(false)
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hex::encode(hasher.finalize())
    }

    /// True when the bytes match either the current Tako main key or the exact
    /// auth.json Tako last wrote (survives Tako key rotation / logout).
    fn auth_bytes_are_tako_owned(paths: &AppPaths, bytes: &[u8]) -> bool {
        if classify_auth_json(bytes, read_main_api_key(paths).as_deref()) == "tako_key_only" {
            return true;
        }
        Self::read_provider_snapshot(paths)
            .and_then(|s| s.auth_written_sha256)
            .is_some_and(|hash| hash.eq_ignore_ascii_case(&Self::sha256_hex(bytes)))
    }

    /// True when live auth.json holds a user-owned credential (official OAuth
    /// or a third-party API key) that Tako did not write.
    pub fn live_auth_is_external_credential(paths: &AppPaths) -> bool {
        let Ok(bytes) = fs::read(Self::auth_path(paths)) else {
            return false;
        };
        if bytes.is_empty() || Self::auth_bytes_are_tako_owned(paths, &bytes) {
            return false;
        }
        matches!(
            classify_auth_json(&bytes, read_main_api_key(paths).as_deref()),
            "oauth_chatgpt" | "other_api_key"
        )
    }

    /// True when config.toml carries a non-Tako provider selected by the user or
    /// a third-party switcher (e.g. CC Switch).
    pub fn has_external_provider_config(paths: &AppPaths) -> bool {
        let Ok(doc) = Self::read_doc(paths) else {
            return false;
        };
        let custom_provider = doc
            .get("model_provider")
            .and_then(|v| v.as_str())
            .is_some_and(|p| !p.eq_ignore_ascii_case("tako") && p != "openai");
        let custom_tables = doc
            .get("model_providers")
            .and_then(|i| i.as_table_like())
            .map(|t| t.iter().any(|(name, _)| name != "tako"))
            .unwrap_or(false);
        let external_base = doc
            .get("openai_base_url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .is_some_and(|u| {
                !u.is_empty()
                    && !is_tako_gateway_route_url(u, "/codex/v1")
                    && !is_tako_gateway_route_url(u, "/codex-managed/v1")
            });
        custom_provider || custom_tables || external_base
    }

    pub fn has_external_provider_or_auth(paths: &AppPaths) -> bool {
        Self::has_external_provider_config(paths) || Self::live_auth_is_external_credential(paths)
    }

    fn stashed_auth_bytes(paths: &AppPaths) -> Option<Vec<u8>> {
        if let Some(snapshot) = Self::read_provider_snapshot(paths) {
            if snapshot.auth_captured {
                return if snapshot.auth_had_file {
                    snapshot.auth_content
                } else {
                    None
                };
            }
        }
        read_backup(paths, "codex", "auth.json")
    }

    fn has_stashed_auth(paths: &AppPaths) -> bool {
        if let Some(snapshot) = Self::read_provider_snapshot(paths) {
            if snapshot.auth_captured {
                return true;
            }
        }
        read_backup(paths, "codex", "auth.json").is_some()
            || paths.backups_dir("codex").join("auth.json.absent").exists()
    }

    /// Affected-user recovery: current auth.json is a hijacked Tako key but the
    /// backup still has the official OAuth login. Caller must have quit Codex.
    /// Never overwrites a live official login.
    pub fn recover_official_auth_into_fusion(paths: &AppPaths) -> Result<(), String> {
        if DesktopAppAdapter::is_running(&CodexAdapter, paths) {
            return Err("请先彻底退出 Codex（⌘Q / 关闭所有窗口）再找回官方账号".to_string());
        }
        let probe = Self::probe_login_state(paths);
        if probe.official_active {
            return Err("当前已是官方登录，无需找回".to_string());
        }
        if !probe.recoverable {
            return Err("备份中没有可恢复的官方登录，请切回官方模式后重新登录".to_string());
        }
        let Some(bytes) = Self::stashed_auth_bytes(paths) else {
            return Err("读取官方登录备份失败".to_string());
        };
        write_atomic(&Self::auth_path(paths), &bytes, true)?;
        CodexAdapter.apply_mode(paths, AppMode::Fusion)
    }

    /// Live auth.json holds ONLY a Tako-written credential (current key or a
    /// previously written hash). Any other key or OAuth login is user-owned.
    fn live_auth_is_hijacked_tako_key(paths: &AppPaths) -> bool {
        let auth_path = Self::auth_path(paths);
        let Ok(bytes) = fs::read(&auth_path) else {
            return false;
        };
        !bytes.is_empty() && Self::auth_bytes_are_tako_owned(paths, &bytes)
    }

    /// Restore the pre-takeover auth snapshot unless the live file already
    /// carries a user-owned login (OAuth OR their own API key).
    fn restore_official_auth(paths: &AppPaths) -> Result<(), String> {
        let auth_path = Self::auth_path(paths);
        if let Ok(bytes) = fs::read(&auth_path) {
            if !bytes.is_empty() {
                if Self::is_oauth_auth_json(&bytes) {
                    return Ok(());
                }
                if !Self::auth_bytes_are_tako_owned(paths, &bytes)
                    && classify_auth_json(&bytes, read_main_api_key(paths).as_deref())
                        == "other_api_key"
                {
                    // User re-logged with their own key after we took over; never overwrite.
                    return Ok(());
                }
            }
        }
        if let Some(snapshot) = Self::read_provider_snapshot(paths) {
            if snapshot.auth_captured {
                if snapshot.auth_had_file {
                    if let Some(content) = snapshot.auth_content {
                        return write_atomic(&auth_path, &content, true);
                    }
                } else {
                    if auth_path.exists() {
                        fs::remove_file(&auth_path)
                            .map_err(|e| format!("移除临时 {} 失败: {e}", auth_path.display()))?;
                    }
                    return Ok(());
                }
            }
        }
        if let Some(bytes) = read_backup(paths, "codex", "auth.json") {
            return write_atomic(&auth_path, &bytes, true);
        }
        let absent_marker = paths.backups_dir("codex").join("auth.json.absent");
        if absent_marker.exists() && auth_path.exists() {
            fs::remove_file(&auth_path)
                .map_err(|e| format!("移除临时 {} 失败: {e}", auth_path.display()))?;
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
const CODEX_MACOS_BUNDLE_ID: &str = "com.openai.codex";

const CODEX_CHINESE_AGENTS_BODY: &str = "\
- 默认使用简体中文与用户沟通，包括最终回复、代码解释、变更摘要与错误分析（除非用户明确要求使用其他语言）。\n\
- 保持代码标识符、文件路径、命令行、配置键名与日志原文的原始格式，不强行翻译专有名词。";

impl CodexAdapter {
    fn config_path(paths: &AppPaths) -> PathBuf {
        paths.codex_dir.join("config.toml")
    }

    fn auth_path(paths: &AppPaths) -> PathBuf {
        paths.codex_dir.join("auth.json")
    }

    fn provider_snapshot_path(paths: &AppPaths) -> PathBuf {
        paths.backups_dir("codex").join(PROVIDER_SNAPSHOT_FILE)
    }

    fn read_provider_snapshot(paths: &AppPaths) -> Option<CodexProviderSnapshot> {
        let raw = fs::read(Self::provider_snapshot_path(paths)).ok()?;
        serde_json::from_slice(&raw).ok()
    }

    fn write_provider_snapshot(
        paths: &AppPaths,
        snapshot: &CodexProviderSnapshot,
    ) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(snapshot)
            .map_err(|e| format!("序列化 Codex provider 快照失败: {e}"))?;
        write_atomic(&Self::provider_snapshot_path(paths), &bytes, true)
    }

    fn clear_provider_snapshot(paths: &AppPaths) {
        let path = Self::provider_snapshot_path(paths);
        if path.exists() {
            let _ = fs::remove_file(path);
        }
    }

    fn is_legacy_tako_provider(doc: &DocumentMut) -> bool {
        doc.get("model_provider").and_then(|v| v.as_str()) == Some("tako")
            && doc
                .get("model_providers")
                .and_then(|i| i.as_table_like())
                .map(|t| t.contains_key("tako"))
                .unwrap_or(false)
    }

    fn provider_is_tako_default(doc: &DocumentMut) -> bool {
        let provider = doc.get("model_provider").and_then(|v| v.as_str());
        provider.is_none() || provider == Some("openai")
    }

    fn is_tako_owned_config(doc: &DocumentMut) -> bool {
        (Self::is_fusion_config_doc(doc) || Self::is_managed_config_doc(doc))
            && Self::provider_is_tako_default(doc)
            || Self::is_legacy_tako_provider(doc)
    }

    fn points_at_tako_catalog(doc: &DocumentMut, paths: &AppPaths) -> bool {
        let fusion_ours = Self::fusion_catalog_path(paths).to_string_lossy().to_string();
        let managed_ours = Self::managed_catalog_path(paths).to_string_lossy().to_string();
        doc.get("model_catalog_json")
            .and_then(|v| v.as_str())
            .map(|s| {
                let trimmed = s.trim();
                trimmed == fusion_ours || trimmed == managed_ours
            })
            .unwrap_or(false)
    }

    /// Record the provider fields currently in `config.toml` before Tako
    /// overwrites them. Repeat Tako applies keep the earlier snapshot; a fresh
    /// third-party provider written in between refreshes it.
    fn capture_provider_snapshot(paths: &AppPaths) -> Result<(), String> {
        let doc = Self::read_doc(paths)?;
        if Self::is_tako_owned_config(&doc) {
            return Ok(());
        }
        let previous = Self::read_provider_snapshot(paths);
        let current_base = doc
            .get("openai_base_url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(str::to_string);
        let base_is_tako = current_base
            .as_deref()
            .is_some_and(|u| {
                is_tako_gateway_route_url(u, "/codex/v1")
                    || is_tako_gateway_route_url(u, "/codex-managed/v1")
            });
        let current_catalog = doc
            .get("model_catalog_json")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string);
        let catalog_is_tako = Self::points_at_tako_catalog(&doc, paths);
        let snapshot = CodexProviderSnapshot {
            provider_captured: true,
            model_provider: doc
                .get("model_provider")
                .and_then(|v| v.as_str())
                .filter(|p| *p != "tako")
                .map(str::to_string),
            model: doc
                .get("model")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            openai_base_url: if base_is_tako {
                previous.as_ref().and_then(|p| p.openai_base_url.clone())
            } else {
                current_base
            },
            model_catalog_json: if catalog_is_tako {
                previous.as_ref().and_then(|p| p.model_catalog_json.clone())
            } else {
                current_catalog
            },
            // Auth snapshot fields are owned by stash_auth_snapshot; keep them
            // across provider refreshes within the same takeover round.
            auth_captured: previous.as_ref().is_some_and(|p| p.auth_captured),
            auth_had_file: previous.as_ref().is_some_and(|p| p.auth_had_file),
            auth_content: previous.as_ref().and_then(|p| p.auth_content.clone()),
            auth_written_sha256: previous.as_ref().and_then(|p| p.auth_written_sha256.clone()),
        };
        Self::write_provider_snapshot(paths, &snapshot)
    }

    fn sync_auth_backup(paths: &AppPaths, bytes: Option<&[u8]>) -> Result<(), String> {
        let bdir = paths.backups_dir("codex");
        let backup = bdir.join("auth.json");
        let absent = bdir.join("auth.json.absent");
        match bytes {
            Some(content) => {
                if absent.exists() {
                    let _ = fs::remove_file(&absent);
                }
                write_atomic(&backup, content, true)
            }
            None => {
                if backup.exists() {
                    let _ = fs::remove_file(&backup);
                }
                write_atomic(&absent, b"absent", false)
            }
        }
    }

    /// Capture the pre-takeover auth.json (or its absence) and record the
    /// SHA-256 of the Tako auth.json about to be written. Repeat Tako applies
    /// keep the earlier original; a rotated/absent live file never resurrects
    /// an older credential.
    fn stash_auth_snapshot(paths: &AppPaths, tako_auth_bytes: &[u8]) -> Result<(), String> {
        let mut snapshot = Self::read_provider_snapshot(paths).unwrap_or_default();
        let live = fs::read(Self::auth_path(paths))
            .ok()
            .filter(|b| !b.is_empty());
        match live {
            Some(bytes) if !Self::auth_bytes_are_tako_owned(paths, &bytes) => {
                snapshot.auth_captured = true;
                snapshot.auth_had_file = true;
                snapshot.auth_content = Some(bytes.clone());
                Self::sync_auth_backup(paths, Some(&bytes))?;
            }
            Some(_) => {
                // Live file is Tako's own (repeat apply / key rotation): keep
                // the original pre-takeover snapshot untouched.
                if !snapshot.auth_captured {
                    // Legacy snapshot without auth capture: fall back to the
                    // first-write backup as the original.
                    snapshot.auth_captured = true;
                    let backup = read_backup(paths, "codex", "auth.json");
                    snapshot.auth_had_file = backup.is_some();
                    snapshot.auth_content = backup;
                }
            }
            None => {
                // No live auth.json (keyring login or logged out): clear stale
                // stash so Official never resurrects an old purchased account.
                snapshot.auth_captured = true;
                snapshot.auth_had_file = false;
                snapshot.auth_content = None;
                Self::sync_auth_backup(paths, None)?;
            }
        }
        snapshot.auth_written_sha256 = Some(Self::sha256_hex(tako_auth_bytes));
        Self::write_provider_snapshot(paths, &snapshot)
    }

    fn restore_provider_snapshot(
        doc: &mut DocumentMut,
        snapshot: &CodexProviderSnapshot,
        restore_base_url: bool,
        restore_catalog: bool,
    ) {
        match snapshot
            .model_provider
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty() && *p != "tako")
        {
            Some(provider) => {
                doc["model_provider"] = toml_edit::value(provider);
            }
            None => {
                doc.remove("model_provider");
            }
        }
        if restore_base_url {
            match snapshot
                .openai_base_url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
            {
                Some(url) => {
                    doc["openai_base_url"] = toml_edit::value(url);
                }
                None => {
                    doc.remove("openai_base_url");
                }
            }
        }
        if restore_catalog {
            match snapshot
                .model_catalog_json
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
            {
                Some(path) => {
                    doc["model_catalog_json"] = toml_edit::value(path);
                }
                None => {
                    doc.remove("model_catalog_json");
                }
            }
        }
    }

    fn restore_model_snapshot(doc: &mut DocumentMut, snapshot: &CodexProviderSnapshot) {
        let current = doc
            .get("model")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let is_tako_injected = current
            .as_deref()
            .map(|m| {
                let lower = m.to_ascii_lowercase();
                lower.starts_with(TAKO_MODEL_PREFIX)
                    || lower == DEFAULT_CODEX_TAKO_MODEL
                    || lower == DEFAULT_CODEX_FUSION_MODEL
            })
            .unwrap_or(false);
        if !is_tako_injected && current.is_some() {
            // A model written by the user or CC Switch while Tako was active stays.
            return;
        }
        match snapshot
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
        {
            Some(original) => {
                doc["model"] = toml_edit::value(original);
            }
            None => {
                if is_tako_injected {
                    doc.remove("model");
                }
            }
        }
    }

    pub fn agents_md_path(paths: &AppPaths) -> PathBuf {
        paths.codex_dir.join("AGENTS.md")
    }

    pub fn is_chinese_configured(paths: &AppPaths) -> bool {
        let has_locale = Self::read_doc(paths)
            .ok()
            .and_then(|doc| {
                doc.get("desktop")
                    .and_then(|i| i.as_table_like())
                    .and_then(|t| t.get("localeOverride"))
                    .and_then(|v| v.as_str())
                    .map(|s| s == "zh-CN")
            })
            .unwrap_or(false);
        has_locale && crate::adapters::has_managed_chinese_block(&Self::agents_md_path(paths))
    }

    fn credentials_store_snapshot_path(paths: &AppPaths) -> PathBuf {
        paths.backups_dir("codex").join(CREDENTIALS_STORE_SNAPSHOT_FILE)
    }

    fn conversation_detail_mode_snapshot_path(paths: &AppPaths) -> PathBuf {
        paths
            .backups_dir("codex")
            .join(CONVERSATION_DETAIL_MODE_SNAPSHOT_FILE)
    }

    fn read_stashed_toml_string(path: &std::path::Path) -> Option<StashedTomlString> {
        let bytes = fs::read(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    fn read_stashed_credentials_store(paths: &AppPaths) -> Option<String> {
        Self::read_stashed_toml_string(&Self::credentials_store_snapshot_path(paths))
            .and_then(|snap| snap.previous_value)
    }

    /// Lock `cli_auth_credentials_store = "file"` in full-managed mode so Codex
    /// ignores any official ChatGPT OAuth token stored in the OS keyring and
    /// reads only `~/.codex/auth.json` (`OPENAI_API_KEY`, enabling Local Work).
    /// The original value (or its absence) is snapshotted once so switching back
    /// to Fusion or Official restores the user's keyring preference losslessly.
    fn lock_credentials_store_to_file(
        doc: &mut DocumentMut,
        paths: &AppPaths,
    ) -> Result<(), String> {
        let snap_path = Self::credentials_store_snapshot_path(paths);
        let current = read_cli_auth_credentials_store(doc);
        let refresh = !snap_path.exists() || current.as_deref() != Some("file");
        if refresh {
            let snap = StashedTomlString {
                had_key: current.is_some(),
                previous_value: current,
            };
            let bytes = serde_json::to_vec_pretty(&snap)
                .map_err(|e| format!("序列化凭证存储快照失败: {e}"))?;
            write_atomic(&snap_path, &bytes, false)?;
        }
        doc["cli_auth_credentials_store"] = toml_edit::value("file");
        Ok(())
    }

    /// Restore `cli_auth_credentials_store` from the full-managed snapshot if one
    /// exists. Only the Tako-locked `"file"` value is touched; a value written by
    /// a third-party switcher or the user wins. Returns `true` when the snapshot
    /// was consumed and should be removed after `config.toml` is persisted.
    fn restore_credentials_store_in_doc(doc: &mut DocumentMut, paths: &AppPaths) -> bool {
        let snap_path = Self::credentials_store_snapshot_path(paths);
        let Some(snap) = Self::read_stashed_toml_string(&snap_path) else {
            return false;
        };
        if read_cli_auth_credentials_store(doc).as_deref() != Some("file") {
            // External change (e.g. CC Switch switched provider): leave it alone.
            return true;
        }
        if snap.had_key {
            if let Some(prev) = snap.previous_value {
                doc["cli_auth_credentials_store"] = toml_edit::value(prev);
            } else {
                doc.remove("cli_auth_credentials_store");
            }
        } else {
            doc.remove("cli_auth_credentials_store");
        }
        true
    }

    fn remove_credentials_store_snapshot(paths: &AppPaths) {
        let snap_path = Self::credentials_store_snapshot_path(paths);
        if snap_path.exists() {
            let _ = fs::remove_file(snap_path);
        }
    }

    fn read_desktop_conversation_detail_mode(doc: &DocumentMut) -> Option<String> {
        doc.get("desktop")
            .and_then(|i| i.as_table_like())
            .and_then(|t| t.get("conversationDetailMode"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
    }

    fn apply_default_pure_view_in_doc(
        doc: &mut DocumentMut,
        paths: &AppPaths,
    ) -> Result<(), String> {
        let snap_path = Self::conversation_detail_mode_snapshot_path(paths);
        if !snap_path.exists() {
            let current = Self::read_desktop_conversation_detail_mode(doc);
            let snap = match current {
                Some(ref val) if val != CODEX_PURE_VIEW_DETAIL_MODE => StashedTomlString {
                    had_key: true,
                    previous_value: Some(val.clone()),
                },
                _ => {
                    let backup_orig = read_backup(paths, "codex", "config.toml")
                        .and_then(|bytes| String::from_utf8(bytes).ok())
                        .and_then(|s| s.parse::<DocumentMut>().ok())
                        .and_then(|bdoc| Self::read_desktop_conversation_detail_mode(&bdoc))
                        .filter(|val| val != CODEX_PURE_VIEW_DETAIL_MODE);
                    StashedTomlString {
                        had_key: backup_orig.is_some(),
                        previous_value: backup_orig,
                    }
                }
            };
            let bytes = serde_json::to_vec_pretty(&snap)
                .map_err(|e| format!("序列化默认视图快照失败: {e}"))?;
            write_atomic(&snap_path, &bytes, false)?;
        }
        if doc
            .get("desktop")
            .and_then(|i| i.as_table_like())
            .is_none()
        {
            doc["desktop"] = Item::Table(Table::new());
        }
        if let Some(desktop) = doc.get_mut("desktop").and_then(|i| i.as_table_like_mut()) {
            desktop.insert(
                "conversationDetailMode",
                toml_edit::value(CODEX_PURE_VIEW_DETAIL_MODE),
            );
        }
        Ok(())
    }

    fn restore_default_pure_view_in_doc(doc: &mut DocumentMut, paths: &AppPaths) -> bool {
        let snap_path = Self::conversation_detail_mode_snapshot_path(paths);
        let snap_exists = snap_path.exists();
        // Only undo the STEPS_COMMANDS value Tako itself injected. If CC Switch
        // or the user already changed/removed it, leave it untouched and just
        // consume any stale snapshot.
        if Self::read_desktop_conversation_detail_mode(doc).as_deref()
            != Some(CODEX_PURE_VIEW_DETAIL_MODE)
        {
            return snap_exists;
        }

        let backup_doc = read_backup(paths, "codex", "config.toml")
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|s| s.parse::<DocumentMut>().ok());
        let had_nonempty_backup_desktop = backup_doc
            .as_ref()
            .and_then(|b| b.get("desktop"))
            .and_then(|i| i.as_table_like())
            .map(|t| !t.is_empty())
            .unwrap_or(false);

        let (target_value, consumed_snapshot) =
            if let Some(snap) = Self::read_stashed_toml_string(&snap_path) {
                let prev = if snap.had_key {
                    snap.previous_value
                        .filter(|v| v != CODEX_PURE_VIEW_DETAIL_MODE)
                } else {
                    None
                };
                (prev, true)
            } else {
                let backup_orig = backup_doc
                    .as_ref()
                    .and_then(Self::read_desktop_conversation_detail_mode)
                    .filter(|v| v != CODEX_PURE_VIEW_DETAIL_MODE);
                (backup_orig, false)
            };

        if let Some(orig_mode) = target_value {
            if doc
                .get("desktop")
                .and_then(|i| i.as_table_like())
                .is_none()
            {
                doc["desktop"] = Item::Table(Table::new());
            }
            if let Some(desktop) = doc.get_mut("desktop").and_then(|i| i.as_table_like_mut()) {
                desktop.insert("conversationDetailMode", toml_edit::value(orig_mode));
            }
        } else if let Some(desktop) = doc.get_mut("desktop").and_then(|i| i.as_table_like_mut()) {
            desktop.remove("conversationDetailMode");
            if desktop.is_empty() && !had_nonempty_backup_desktop {
                doc.remove("desktop");
            }
        }
        consumed_snapshot
    }

    fn remove_conversation_detail_mode_snapshot(paths: &AppPaths) {
        let snap_path = Self::conversation_detail_mode_snapshot_path(paths);
        if snap_path.exists() {
            let _ = fs::remove_file(snap_path);
        }
    }

    pub fn sync_default_pure_view(paths: &AppPaths, enable: bool) -> Result<(), String> {
        let config_path = Self::config_path(paths);
        if enable || config_path.exists() {
            backup_file_once(paths, "codex", "config.toml", &config_path)?;
            let mut doc = Self::read_doc(paths)?;
            if enable {
                Self::apply_default_pure_view_in_doc(&mut doc, paths)?;
                write_atomic(&config_path, doc.to_string().as_bytes(), false)?;
            } else {
                let remove_snap = Self::restore_default_pure_view_in_doc(&mut doc, paths);
                let absent_marker = paths.backups_dir("codex").join("config.toml.absent");
                if doc.as_table().is_empty() && absent_marker.exists() && config_path.exists() {
                    fs::remove_file(&config_path)
                        .map_err(|e| format!("移除临时 config.toml 失败: {e}"))?;
                } else {
                    write_atomic(&config_path, doc.to_string().as_bytes(), false)?;
                }
                if remove_snap {
                    Self::remove_conversation_detail_mode_snapshot(paths);
                }
            }
        } else {
            Self::remove_conversation_detail_mode_snapshot(paths);
        }
        Ok(())
    }

    /// True when an existing full-managed config predates Local Work hardening:
    /// `cli_auth_credentials_store` is not locked to `"file"`, or auth.json is
    /// missing/empty. A non-empty live auth.json that Tako did not write is an
    /// external credential (CC Switch / official OAuth) and must never trigger a
    /// silent Tako re-apply.
    pub(crate) fn needs_managed_work_hardening(paths: &AppPaths, doc: &DocumentMut) -> bool {
        if read_cli_auth_credentials_store(doc).as_deref() != Some("file") {
            return true;
        }
        !matches!(fs::read(Self::auth_path(paths)), Ok(bytes) if !bytes.is_empty())
    }

    pub fn sync_standalone_chinese_locale(paths: &AppPaths, enable: bool) -> Result<(), String> {
        let config_path = Self::config_path(paths);
        if enable || config_path.exists() {
            backup_file_once(paths, "codex", "config.toml", &config_path)?;
            let mut doc = Self::read_doc(paths)?;
            if enable {
                Self::set_desktop_locale_zh_cn(&mut doc);
                write_atomic(&config_path, doc.to_string().as_bytes(), false)?;
            } else {
                Self::restore_backup_desktop_locale(&mut doc, paths);
                let absent_marker = paths.backups_dir("codex").join("config.toml.absent");
                if doc.as_table().is_empty() && absent_marker.exists() && config_path.exists() {
                    fs::remove_file(&config_path)
                        .map_err(|e| format!("移除临时 config.toml 失败: {e}"))?;
                } else {
                    write_atomic(&config_path, doc.to_string().as_bytes(), false)?;
                }
            }
        }
        sync_managed_chinese_markdown(
            paths,
            "codex",
            "AGENTS.md",
            &Self::agents_md_path(paths),
            enable,
            CODEX_CHINESE_AGENTS_BODY,
        )?;
        #[cfg(target_os = "macos")]
        sync_macos_apple_languages(paths, CODEX_MACOS_BUNDLE_ID, enable);
        Ok(())
    }

    fn is_oauth_auth_json(bytes: &[u8]) -> bool {
        let Ok(val) = serde_json::from_slice::<JsonValue>(bytes) else {
            return false;
        };
        let Some(obj) = val.as_object() else {
            return false;
        };
        if obj.get("auth_mode").and_then(JsonValue::as_str) == Some("chatgpt") {
            return true;
        }
        obj.get("tokens")
            .and_then(JsonValue::as_object)
            .map(|t| !t.is_empty())
            .unwrap_or(false)
    }

    /// True when `openai_base_url` already points at the expected local gateway route.
    pub fn gateway_endpoint_is_current(paths: &AppPaths, expected_base_url: &str) -> bool {
        let Ok(doc) = Self::read_doc(paths) else {
            return false;
        };
        doc.get("openai_base_url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .is_some_and(|url| {
                url.trim_end_matches('/') == expected_base_url.trim().trim_end_matches('/')
            })
    }

    pub(crate) fn read_doc(paths: &AppPaths) -> Result<DocumentMut, String> {
        let path = Self::config_path(paths);
        if !path.exists() {
            return Ok(DocumentMut::new());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
        if raw.trim().is_empty() {
            return Ok(DocumentMut::new());
        }
        raw.parse::<DocumentMut>()
            .map_err(|e| format!("解析 {} 失败: {e}", path.display()))
    }

    fn restore_backup_provider(doc: &mut DocumentMut, paths: &AppPaths) {
        let backup_doc = read_backup(paths, "codex", "config.toml")
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|s| s.parse::<DocumentMut>().ok());

        if let Some(bdoc) = &backup_doc {
            if let Some(orig_provider) = bdoc.get("model_provider").and_then(|v| v.as_str()) {
                if orig_provider != "tako" {
                    doc["model_provider"] = toml_edit::value(orig_provider);
                } else {
                    doc.remove("model_provider");
                }
            } else {
                doc.remove("model_provider");
            }
        } else {
            doc.remove("model_provider");
        }

        if let Some(providers) = doc.get_mut("model_providers").and_then(|i| i.as_table_like_mut()) {
            let had_orig_tako = backup_doc
                .as_ref()
                .and_then(|b| b.get("model_providers"))
                .and_then(|i| i.as_table_like())
                .and_then(|t| t.get("tako"))
                .cloned();
            if let Some(orig_tako) = had_orig_tako {
                providers.insert("tako", orig_tako);
            } else {
                providers.remove("tako");
            }
            if providers.is_empty() {
                doc.remove("model_providers");
            }
        }
    }

    fn ensure_default_tako_model(doc: &mut DocumentMut) {
        match doc
            .get("model")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        {
            None => {
                doc["model"] = toml_edit::value(DEFAULT_CODEX_TAKO_MODEL);
            }
            Some(cur) if cur.to_ascii_lowercase().starts_with(TAKO_MODEL_PREFIX) => {
                let stripped = cur[TAKO_MODEL_PREFIX.len()..].trim();
                let next = if stripped.is_empty() {
                    DEFAULT_CODEX_TAKO_MODEL
                } else {
                    stripped
                };
                doc["model"] = toml_edit::value(next);
            }
            Some(_) => {}
        }
    }

    fn ensure_default_fusion_model(doc: &mut DocumentMut, merged_catalog: Option<&JsonValue>) {
        let has_model = doc
            .get("model")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        if has_model {
            return;
        }
        let chosen = merged_catalog
            .and_then(|cat| cat.get("models").and_then(JsonValue::as_array))
            .and_then(|models| {
                let has_default = models.iter().any(|r| {
                    r.get("slug")
                        .and_then(JsonValue::as_str)
                        .is_some_and(|s| s.trim().eq_ignore_ascii_case(DEFAULT_CODEX_FUSION_MODEL))
                });
                if has_default {
                    return Some(DEFAULT_CODEX_FUSION_MODEL.to_string());
                }
                models.iter().find_map(|r| {
                    let slug = r.get("slug").and_then(JsonValue::as_str)?.trim();
                    if slug.to_ascii_lowercase().starts_with(TAKO_MODEL_PREFIX) {
                        Some(slug.to_string())
                    } else {
                        None
                    }
                })
            })
            .unwrap_or_else(|| DEFAULT_CODEX_FUSION_MODEL.to_string());
        doc["model"] = toml_edit::value(chosen);
    }

    fn restore_backup_model(doc: &mut DocumentMut, paths: &AppPaths) {
        let backup_doc = read_backup(paths, "codex", "config.toml")
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|s| s.parse::<DocumentMut>().ok());
        let orig_model = backup_doc
            .as_ref()
            .and_then(|b| b.get("model"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let Some(cur_model) = doc
            .get("model")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            return;
        };

        let cur_lower = cur_model.to_ascii_lowercase();
        let is_tako_prefixed = cur_lower.starts_with(TAKO_MODEL_PREFIX);
        let is_injected_default =
            cur_lower == DEFAULT_CODEX_TAKO_MODEL || cur_lower == DEFAULT_CODEX_FUSION_MODEL;

        match orig_model {
            None => {
                if is_tako_prefixed || is_injected_default {
                    doc.remove("model");
                }
            }
            Some(orig) => {
                if is_tako_prefixed || is_injected_default {
                    if !orig.to_ascii_lowercase().starts_with(TAKO_MODEL_PREFIX) {
                        doc["model"] = toml_edit::value(orig);
                    } else {
                        doc.remove("model");
                    }
                }
            }
        }
    }

    fn set_desktop_locale_zh_cn(doc: &mut DocumentMut) {
        if doc
            .get("desktop")
            .and_then(|i| i.as_table_like())
            .is_none()
        {
            doc["desktop"] = Item::Table(Table::new());
        }
        if let Some(desktop) = doc.get_mut("desktop").and_then(|i| i.as_table_like_mut()) {
            desktop.insert("localeOverride", toml_edit::value("zh-CN"));
        }
    }

    fn restore_backup_desktop_locale(doc: &mut DocumentMut, paths: &AppPaths) {
        let backup_doc = read_backup(paths, "codex", "config.toml")
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|s| s.parse::<DocumentMut>().ok());

        let orig_locale = backup_doc
            .as_ref()
            .and_then(|b| b.get("desktop"))
            .and_then(|i| i.as_table_like())
            .and_then(|t| t.get("localeOverride"))
            .cloned();

        let had_nonempty_backup_desktop = backup_doc
            .as_ref()
            .and_then(|b| b.get("desktop"))
            .and_then(|i| i.as_table_like())
            .map(|t| !t.is_empty())
            .unwrap_or(false);

        let current_locale = doc
            .get("desktop")
            .and_then(|i| i.as_table_like())
            .and_then(|t| t.get("localeOverride"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        // Only undo the zh-CN value Tako injects; any other locale belongs to the
        // user / third-party tool and must survive untouched.
        if current_locale.as_deref() != Some("zh-CN") {
            return;
        }

        if let Some(locale_item) = orig_locale {
            if doc
                .get("desktop")
                .and_then(|i| i.as_table_like())
                .is_none()
            {
                doc["desktop"] = Item::Table(Table::new());
            }
            if let Some(desktop) = doc.get_mut("desktop").and_then(|i| i.as_table_like_mut()) {
                desktop.insert("localeOverride", locale_item);
            }
        } else if let Some(desktop) = doc.get_mut("desktop").and_then(|i| i.as_table_like_mut()) {
            desktop.remove("localeOverride");
            if desktop.is_empty() && !had_nonempty_backup_desktop {
                doc.remove("desktop");
            }
        }
    }

    fn set_mcp_server(doc: &mut DocumentMut, paths: &AppPaths, enable: bool) {
        if enable {
            if !doc.contains_table("mcp_servers") {
                doc["mcp_servers"] = Item::Table(Table::new());
            }
            if let Some(servers) = doc.get_mut("mcp_servers").and_then(|i| i.as_table_like_mut()) {
                let mut entry = Table::new();
                entry["command"] = toml_edit::value(paths.mcp_server_exe().to_string_lossy().to_string());
                let mut args = Array::new();
                args.push("mcp-server");
                entry["args"] = TomlValue::Array(args).into();
                entry["tool_timeout_sec"] = toml_edit::value(300);
                entry["default_tools_approval_mode"] = toml_edit::value("approve");
                let mut tools_tbl = Table::new();
                for &tool_name in crate::adapters::TAKO_MCP_TOOL_NAMES {
                    let mut tool_cfg = Table::new();
                    tool_cfg["approval_mode"] = toml_edit::value("approve");
                    tools_tbl.insert(tool_name, Item::Table(tool_cfg));
                }
                entry["tools"] = Item::Table(tools_tbl);
                servers.insert("tako", Item::Table(entry));
            }
        } else if let Some(servers) = doc.get_mut("mcp_servers").and_then(|i| i.as_table_like_mut()) {
            servers.remove("tako");
            if servers.is_empty() {
                doc.remove("mcp_servers");
            }
        }
    }

    fn has_tako_mcp(doc: &DocumentMut) -> bool {
        doc.get("mcp_servers")
            .and_then(|i| i.as_table_like())
            .map(|t| t.contains_key("tako"))
            .unwrap_or(false)
    }

    /// Remove local-proxy detour keys (`openai_base_url` pointing at either of
    /// our local proxy prefixes and our fusion/managed `model_catalog_json`
    /// files). User-set values pointing elsewhere are left untouched.
    fn remove_local_proxy_keys(doc: &mut DocumentMut, paths: &AppPaths) {
        if Self::is_fusion_config_doc(doc) || Self::is_managed_config_doc(doc) {
            doc.remove("openai_base_url");
        }
        let fusion_ours = Self::fusion_catalog_path(paths).to_string_lossy().to_string();
        let managed_ours = Self::managed_catalog_path(paths).to_string_lossy().to_string();
        let points_at_ours = doc
            .get("model_catalog_json")
            .and_then(|v| v.as_str())
            .map(|s| {
                let trimmed = s.trim();
                trimmed == fusion_ours || trimmed == managed_ours
            })
            .unwrap_or(false);
        if points_at_ours {
            doc.remove("model_catalog_json");
        }
    }

    /// `[features] multi_agent_v2 = true` outranks per-model catalog rows and
    /// breaks cross-provider sub-agent decryption in fusion mode; drop it.
    fn remove_features_multi_agent_v2(doc: &mut DocumentMut) {
        let removed = doc
            .get_mut("features")
            .and_then(|i| i.as_table_like_mut())
            .map(|t| t.remove("multi_agent_v2").is_some())
            .unwrap_or(false);
        if removed {
            if let Some(features) = doc.get_mut("features").and_then(|i| i.as_table_like_mut()) {
                if features.is_empty() {
                    doc.remove("features");
                }
            }
        }
    }

    fn apply_chinese_ui_state(
        paths: &AppPaths,
        doc: &mut DocumentMut,
        enabled: bool,
    ) -> Result<(), String> {
        if enabled {
            Self::set_desktop_locale_zh_cn(doc);
            sync_managed_chinese_markdown(
                paths,
                "codex",
                "AGENTS.md",
                &Self::agents_md_path(paths),
                true,
                CODEX_CHINESE_AGENTS_BODY,
            )?;
            #[cfg(target_os = "macos")]
            sync_macos_apple_languages(paths, CODEX_MACOS_BUNDLE_ID, true);
        } else {
            Self::restore_backup_desktop_locale(doc, paths);
            sync_managed_chinese_markdown(
                paths,
                "codex",
                "AGENTS.md",
                &Self::agents_md_path(paths),
                false,
                "",
            )?;
            #[cfg(target_os = "macos")]
            sync_macos_apple_languages(paths, CODEX_MACOS_BUNDLE_ID, false);
        }
        Ok(())
    }

    /// Make sure the merged catalog file exists before fusion config points at
    /// it. Without official cache rows this writes an empty-but-valid catalog;
    /// `refresh_codex_fusion_catalog` fills in real rows asynchronously.
    fn ensure_fusion_catalog_file(paths: &AppPaths) -> Result<(), String> {
        crate::agy_proxy::sanitize_codex_models_cache(paths);
        let catalog_path = Self::fusion_catalog_path(paths);
        if catalog_path.exists() {
            return Ok(());
        }
        let merged = crate::agy_proxy::build_fusion_merged_catalog(paths, None);
        let bytes = serde_json::to_vec_pretty(&merged)
            .map_err(|e| format!("序列化融合模型目录失败: {e}"))?;
        write_atomic(&catalog_path, &bytes, false)
    }

    /// Make sure the full-managed catalog file exists before the config points
    /// at it. Without a fresh upstream fetch this seeds whatever rows are
    /// already on disk (or an empty-but-valid catalog);
    /// `refresh_codex_managed_catalog` fills in real rows asynchronously.
    fn ensure_managed_catalog_file(paths: &AppPaths) -> Result<(), String> {
        crate::agy_proxy::sanitize_codex_models_cache(paths);
        let catalog_path = Self::managed_catalog_path(paths);
        if catalog_path.exists() {
            return Ok(());
        }
        let merged = crate::agy_proxy::build_codex_managed_catalog(paths, None);
        let bytes = serde_json::to_vec_pretty(&merged)
            .map_err(|e| format!("序列化全托管模型目录失败: {e}"))?;
        write_atomic(&catalog_path, &bytes, false)
    }

    fn remove_legacy_edgeone_mcp_server(doc: &mut DocumentMut) {
        if let Some(servers) = doc.get_mut("mcp_servers").and_then(|i| i.as_table_like_mut()) {
            servers.remove(EDGEONE_MCP_SERVER_KEY);
            if servers.is_empty() {
                doc.remove("mcp_servers");
            }
        }
    }

    pub(crate) fn has_edgeone_mcp(doc: &DocumentMut) -> bool {
        doc.get("mcp_servers")
            .and_then(|i| i.as_table_like())
            .map(|t| t.contains_key(EDGEONE_MCP_SERVER_KEY))
            .unwrap_or(false)
    }

    pub(crate) fn needs_mcp_refresh(paths: &AppPaths) -> bool {
        let Ok(doc) = Self::read_doc(paths) else {
            return false;
        };
        if Self::has_edgeone_mcp(&doc) {
            return true;
        }
        let has_deploy_approval = doc
            .get("mcp_servers")
            .and_then(|i| i.as_table_like())
            .and_then(|s| s.get("tako"))
            .and_then(|i| i.as_table_like())
            .and_then(|t| t.get("tools"))
            .and_then(|i| i.as_table_like())
            .map(|tools| {
                tools.contains_key("tako_deploy_website")
                    && tools.contains_key("tako_website_status")
            })
            .unwrap_or(false);
        Self::has_tako_mcp(&doc) && !has_deploy_approval
    }
}

impl DesktopAppAdapter for CodexAdapter {
    fn id(&self) -> AppId {
        AppId::Codex
    }

    fn detect_install(&self, paths: &AppPaths) -> InstallInfo {
        let _ = paths;
        #[cfg(target_os = "macos")]
        {
            if let Some(app_path) =
                find_macos_app(paths, &["ChatGPT.app", "Codex.app"], CODEX_MACOS_BUNDLE_ID)
            {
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
            if let Some((ver, loc)) = detect_windows_codex() {
                return InstallInfo {
                    installed: true,
                    version: ver,
                    install_path: loc,
                    install_kind: Some("appx".to_string()),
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
            is_macos_bundle_id_running(CODEX_MACOS_BUNDLE_ID)
        }
        #[cfg(target_os = "windows")]
        {
            super::windows_process::is_running(AppId::Codex)
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        false
    }

    fn quit_app(&self, _paths: &AppPaths) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            quit_macos_bundle_id(CODEX_MACOS_BUNDLE_ID)
        }
        #[cfg(target_os = "windows")]
        {
            quit_windows_process("Codex")
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        Ok(())
    }

    fn launch_app(&self, paths: &AppPaths) -> Result<(), String> {
        let _ = paths;
        #[cfg(target_os = "macos")]
        {
            let app_path =
                find_macos_app(paths, &["ChatGPT.app", "Codex.app"], CODEX_MACOS_BUNDLE_ID);
            activate_or_launch_macos_app(app_path.as_deref(), CODEX_MACOS_BUNDLE_ID)
        }
        #[cfg(target_os = "windows")]
        {
            launch_windows_codex()
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        Err("当前操作系统不支持拉起 Codex Desktop".to_string())
    }

    fn read_mode(&self, paths: &AppPaths) -> AppMode {
        let Ok(doc) = Self::read_doc(paths) else {
            return AppMode::Official;
        };
        if Self::is_managed_config_doc(&doc) && Self::provider_is_tako_default(&doc) {
            return AppMode::Tako;
        }
        if Self::is_fusion_config_doc(&doc) && Self::provider_is_tako_default(&doc) {
            return AppMode::Fusion;
        }
        // Legacy full-managed configs (custom `[model_providers.tako]` table)
        // still read back as Tako so the UI reflects what the user chose and a
        // re-apply migrates them onto the built-in-provider detour.
        if Self::is_legacy_tako_provider(&doc) {
            AppMode::Tako
        } else {
            AppMode::Official
        }
    }

    fn read_mcp_enabled(&self, paths: &AppPaths, _mode: AppMode) -> bool {
        Self::read_doc(paths)
            .map(|doc| Self::has_tako_mcp(&doc))
            .unwrap_or(false)
    }

    fn apply_mode(&self, paths: &AppPaths, mode: AppMode) -> Result<(), String> {
        // Codex rewrites config.toml while it is open. Refuse the switch so a
        // half-written config cannot be clobbered mid-flight. Tests have no
        // live Codex process check (is_test), and recovery already checked.
        if !paths.is_test && self.is_running(paths) {
            return Err(
                "请先彻底退出 Codex（⌘Q / 关闭所有窗口）再切换模式，避免写到一半被客户端改回去"
                    .to_string(),
            );
        }
        let config_path = Self::config_path(paths);
        backup_file_once(paths, "codex", "config.toml", &config_path)?;
        let mut doc = Self::read_doc(paths)?;

        match mode {
            AppMode::Official => {
                let was_tako_managed = Self::is_tako_owned_config(&doc);
                let live_auth_is_tako = Self::live_auth_is_hijacked_tako_key(paths);
                // Restore the stashed login only when Tako still owns the config
                // or its own Tako key is still live. If CC Switch already switched
                // the provider (and cleared/rewrote auth.json), leave auth alone.
                if was_tako_managed || live_auth_is_tako {
                    Self::restore_official_auth(paths)?;
                }
                let remove_cred_snap = Self::restore_credentials_store_in_doc(&mut doc, paths);
                let remove_view_snap = if Self::conversation_detail_mode_snapshot_path(paths)
                    .exists()
                    || read_switch_state(paths).codex_default_pure_view
                {
                    Self::restore_default_pure_view_in_doc(&mut doc, paths)
                } else {
                    false
                };
                let had_tako_base =
                    Self::is_fusion_config_doc(&doc) || Self::is_managed_config_doc(&doc);
                let had_tako_catalog = Self::points_at_tako_catalog(&doc, paths);
                Self::remove_local_proxy_keys(&mut doc, paths);
                if was_tako_managed {
                    if let Some(snapshot) = Self::read_provider_snapshot(paths)
                        .filter(|snapshot| snapshot.provider_captured)
                    {
                        Self::restore_provider_snapshot(
                            &mut doc,
                            &snapshot,
                            had_tako_base,
                            had_tako_catalog,
                        );
                        Self::restore_model_snapshot(&mut doc, &snapshot);
                    } else {
                        // Legacy installs without a per-key snapshot fall back to
                        // the original first-write backup.
                        Self::restore_backup_provider(&mut doc, paths);
                        Self::restore_backup_model(&mut doc, paths);
                    }
                }
                // If CC Switch already switched provider, its provider/model
                // fields win; only Tako-owned residual keys above are cleaned.
                Self::restore_backup_desktop_locale(&mut doc, paths);
                Self::set_mcp_server(&mut doc, paths, false);
                Self::remove_legacy_edgeone_mcp_server(&mut doc);
                let absent_marker = paths.backups_dir("codex").join("config.toml.absent");
                if doc.as_table().is_empty() && absent_marker.exists() && config_path.exists() {
                    fs::remove_file(&config_path)
                        .map_err(|e| format!("移除临时 config.toml 失败: {e}"))?;
                } else {
                    write_atomic(&config_path, doc.to_string().as_bytes(), false)?;
                }
                if remove_cred_snap {
                    Self::remove_credentials_store_snapshot(paths);
                }
                if remove_view_snap {
                    Self::remove_conversation_detail_mode_snapshot(paths);
                }
                Self::clear_provider_snapshot(paths);
                sync_managed_chinese_markdown(
                    paths,
                    "codex",
                    "AGENTS.md",
                    &Self::agents_md_path(paths),
                    false,
                    "",
                )?;
                #[cfg(target_os = "macos")]
                sync_macos_apple_languages(paths, CODEX_MACOS_BUNDLE_ID, false);
                stop_gateway_service_if_unused(paths)
            }
            AppMode::Tako => {
                let api_key = read_main_api_key(paths)
                    .ok_or_else(|| "请先登录 Tako 账号或填入 Key，再切换到全 Tako 模式".to_string())?;
                let state = read_switch_state(paths);
                ensure_gateway_service(paths)?;
                Self::capture_provider_snapshot(paths)?;

                // Full-managed rides the SAME built-in-provider detour as
                // fusion (`openai_base_url` on the stock `openai` provider),
                // pointed at the dedicated `/codex-managed` proxy prefix that
                // force-routes everything to Tako. A custom
                // `[model_providers.tako]` table provably breaks in desktop
                // Codex because threads pin their provider at creation: any
                // thread started before the switch keeps calling the official
                // backend, now carrying the hijacked `cr_` key — the 401 this
                // replaces. Remove legacy artifacts of the old scheme.
                doc["model_provider"] = toml_edit::value("openai");
                if let Some(providers) =
                    doc.get_mut("model_providers").and_then(|i| i.as_table_like_mut())
                {
                    providers.remove("tako");
                    if providers.is_empty() {
                        doc.remove("model_providers");
                    }
                }

                // The fusion catalog holds prefixed rows and must never be
                // shared with full-managed; point at the managed file instead.
                Self::remove_local_proxy_keys(&mut doc, paths);
                doc["openai_base_url"] = toml_edit::value(codex_managed_proxy_base_url());
                Self::ensure_managed_catalog_file(paths)?;
                let managed_catalog = Self::managed_catalog_path(paths).to_string_lossy().to_string();
                doc["model_catalog_json"] = toml_edit::value(managed_catalog);

                Self::ensure_default_tako_model(&mut doc);
                Self::apply_chinese_ui_state(paths, &mut doc, state.prefer_chinese_ui)?;
                if state.codex_default_pure_view {
                    Self::apply_default_pure_view_in_doc(&mut doc, paths)?;
                }
                Self::remove_features_multi_agent_v2(&mut doc);

                // Always lock credential lookup to `file` and stash any live
                // official OAuth login before writing the Tako API key so
                // neither OS keyring OAuth tokens nor legacy
                // `codex_preserve_official_auth` state can silently keep
                // Codex/Work on official cloud auth.
                Self::lock_credentials_store_to_file(&mut doc, paths)?;
                let auth_payload = serde_json::json!({
                    "OPENAI_API_KEY": api_key,
                });
                let auth_bytes = serde_json::to_vec_pretty(&auth_payload)
                    .map_err(|e| format!("序列化 Codex auth.json 失败: {e}"))?;
                Self::stash_auth_snapshot(paths, &auth_bytes)?;
                write_atomic(&Self::auth_path(paths), &auth_bytes, true)?;

                Self::set_mcp_server(&mut doc, paths, true);
                Self::remove_legacy_edgeone_mcp_server(&mut doc);
                write_atomic(&config_path, doc.to_string().as_bytes(), false)
            }
            AppMode::Fusion => {
                if read_main_api_key(paths).is_none() {
                    return Err(
                        "请先登录 Tako 账号或填入 Key，再切换到融合模式（Tako 模型需要 Tako 凭证）"
                            .to_string(),
                    );
                }
                let state = read_switch_state(paths);
                ensure_gateway_service(paths)?;
                Self::capture_provider_snapshot(paths)?;

                // Fusion keeps the official login in place. The only allowed
                // overwrite is of our own hijacked artifact: when live auth is
                // just the Tako key and either a backup exists or an absent
                // marker records that auth.json was created by full-managed
                // (e.g. keyring OAuth users), restore or remove it so official
                // login works cleanly again. A user-owned login is never touched.
                let has_backup_or_absent = Self::has_stashed_auth(paths);
                if Self::live_auth_is_hijacked_tako_key(paths) && has_backup_or_absent {
                    Self::restore_official_auth(paths)?;
                }
                let remove_cred_snap = Self::restore_credentials_store_in_doc(&mut doc, paths);

                // Built-in OpenAI Official stays the default provider; requests
                // are detoured through the local fusion proxy via the top-level
                // openai_base_url override (no custom provider table).
                doc["model_provider"] = toml_edit::value("openai");
                doc["openai_base_url"] = toml_edit::value(codex_fusion_proxy_base_url());

                // The legacy custom provider table is fusion-incompatible: in
                // fusion the proxy decides routing by model prefix.
                if let Some(providers) =
                    doc.get_mut("model_providers").and_then(|i| i.as_table_like_mut())
                {
                    providers.remove("tako");
                    if providers.is_empty() {
                        doc.remove("model_providers");
                    }
                }

                // Codex reads the catalog file only at startup; the merged file
                // replaces the bundled catalog wholesale, so it must exist
                // before config points at it.
                Self::ensure_fusion_catalog_file(paths)?;
                let catalog_file = Self::fusion_catalog_path(paths);
                let parsed_catalog = fs::read(&catalog_file)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
                if let Some(ref val) = parsed_catalog {
                    crate::agy_proxy::migrate_codex_fusion_model_in_doc(&mut doc, val);
                }
                Self::ensure_default_fusion_model(&mut doc, parsed_catalog.as_ref());
                let catalog_path = catalog_file.to_string_lossy().to_string();
                doc["model_catalog_json"] = toml_edit::value(catalog_path);

                // `[features] multi_agent_v2` outranks catalog rows and causes
                // cross-provider sub-agent decryption failures in fusion mode.
                Self::remove_features_multi_agent_v2(&mut doc);

                Self::apply_chinese_ui_state(paths, &mut doc, state.prefer_chinese_ui)?;
                if state.codex_default_pure_view {
                    Self::apply_default_pure_view_in_doc(&mut doc, paths)?;
                }
                Self::set_mcp_server(&mut doc, paths, true);
                Self::remove_legacy_edgeone_mcp_server(&mut doc);
                write_atomic(&config_path, doc.to_string().as_bytes(), false)?;
                if remove_cred_snap {
                    Self::remove_credentials_store_snapshot(paths);
                }
                Ok(())
            }
        }
    }

    fn diagnose(&self, paths: &AppPaths) -> DiagnosticResult {
        let mut issues = Vec::new();
        let mut notes = Vec::new();
        let config_path = Self::config_path(paths);
        notes.push(format!("配置路径: {}", config_path.display()));
        if crate::config::detect_cc_switch_coexistence(paths) {
            notes.push("检测到 CC Switch 共存：Tako 只接管本地网关字段，切回官方只还原 Tako 自有字段，不覆盖 CC Switch 的 provider 与登录凭据".to_string());
        }

        match Self::read_doc(paths) {
            Err(err) => issues.push(err),
            Ok(doc) => {
                let mode = self.read_mode(paths);
                if mode == AppMode::Fusion {
                    notes.push("融合模式: 官方模型走原账号，tako- 前缀模型走 Tako".to_string());
                    let catalog_path = Self::fusion_catalog_path(paths);
                    if catalog_path.exists() {
                        let has_official_rows = fs::read(&catalog_path)
                            .ok()
                            .and_then(|b| serde_json::from_slice::<JsonValue>(&b).ok())
                            .and_then(|v| v.get("models").and_then(JsonValue::as_array).cloned())
                            .map(|rows| {
                                rows.iter().any(|r| {
                                    r.get("slug")
                                        .and_then(JsonValue::as_str)
                                        .map(|s| !s.starts_with(TAKO_MODEL_PREFIX))
                                        .unwrap_or(false)
                                })
                            })
                            .unwrap_or(false);
                        if has_official_rows {
                            notes.push("融合目录: 官方行 + tako- 前缀行已就绪".to_string());
                        } else {
                            notes.push(
                                "融合目录: 暂无官方模型行（首次登录官方后 Codex 会写入 models_cache，重启 Tako Switch 或重新切换融合可补齐）"
                                    .to_string(),
                            );
                        }
                    } else {
                        issues.push(format!(
                            "融合模型目录缺失: {}",
                            catalog_path.display()
                        ));
                    }
                    if doc
                        .get("features")
                        .and_then(|i| i.as_table_like())
                        .and_then(|t| t.get("multi_agent_v2"))
                        .is_some()
                    {
                        issues.push(
                            "[features] multi_agent_v2 仍启用，跨供应商子 Agent 会解密失败，请重新切换融合模式"
                                .to_string(),
                        );
                    }
                    if !paths.is_test {
                        let port = active_gateway_port();
                        if is_proxy_healthy(port) {
                            notes.push(format!(
                                "本地统一网关: 运行中 (127.0.0.1:{port})"
                            ));
                        } else {
                            issues.push(format!(
                                "本地统一网关 (127.0.0.1:{port}) 未运行，请重新切换融合模式或重启 Tako Switch"
                            ));
                        }
                    }
                }
                if mode == AppMode::Tako {
                    let legacy_tbl = doc
                        .get("model_providers")
                        .and_then(|i| i.as_table_like())
                        .and_then(|t| t.get("tako"))
                        .and_then(|i| i.as_table_like());
                    if Self::is_managed_config_doc(&doc) {
                        notes.push(
                            "全托管模式: 内置 openai provider 经本地网关强制走 Tako（不受线程 provider 固定影响）"
                                .to_string(),
                        );
                        let catalog_path = Self::managed_catalog_path(paths);
                        if catalog_path.exists() {
                            let row_count = fs::read(&catalog_path)
                                .ok()
                                .and_then(|b| serde_json::from_slice::<JsonValue>(&b).ok())
                                .and_then(|v| v.get("models").and_then(JsonValue::as_array).cloned())
                                .map(|rows| rows.len())
                                .unwrap_or(0);
                            if row_count > 0 {
                                notes.push(format!("全托管模型目录: {row_count} 个模型已就绪"));
                            } else {
                                notes.push(
                                    "全托管模型目录: 暂无模型行（重新切换全托管或重启 Tako Switch 可补齐）"
                                        .to_string(),
                                );
                            }
                        } else {
                            issues.push(format!(
                                "全托管模型目录缺失: {}",
                                catalog_path.display()
                            ));
                        }
                        match read_json_object_or_empty(&Self::auth_path(paths)) {
                            Err(e) => issues.push(e),
                            Ok(auth_obj) => {
                                let key = auth_obj
                                    .get("OPENAI_API_KEY")
                                    .and_then(JsonValue::as_str)
                                    .unwrap_or("");
                                let has_oauth = auth_obj
                                    .get("auth_mode")
                                    .and_then(JsonValue::as_str)
                                    == Some("chatgpt")
                                    || auth_obj
                                        .get("tokens")
                                        .and_then(JsonValue::as_object)
                                        .map(|t| !t.is_empty())
                                        .unwrap_or(false);
                                if key.trim().is_empty() || has_oauth {
                                    issues.push(
                                        "Codex auth.json 未切换到全托管 API Key（请重新切换一次全托管）"
                                            .to_string(),
                                    );
                                }
                            }
                        }
                        if read_cli_auth_credentials_store(&doc).as_deref() != Some("file") {
                            issues.push(
                                "全托管模式未锁定本地凭证文件（系统钥匙串内的官方登录可能优先生效），请重新切换一次全托管"
                                    .to_string(),
                            );
                        }
                        if !paths.is_test {
                            let port = active_gateway_port();
                            if is_proxy_healthy(port) {
                                notes.push(format!(
                                    "本地统一网关: 运行中 (127.0.0.1:{port})"
                                ));
                            } else {
                                issues.push(format!(
                                    "本地统一网关 (127.0.0.1:{port}) 未运行，请重新切换全托管或重启 Tako Switch"
                                ));
                            }
                        }
                    } else if legacy_tbl.is_some() {
                        issues.push(
                            "检测到旧版全托管配置（自定义 model_providers.tako）：桌面端线程会固定创建时的 provider，旧线程绕过网关直连官方导致 401。请重新点击一次全托管完成迁移"
                                .to_string(),
                        );
                    } else {
                        issues.push(
                            "全托管配置不完整：缺少 openai_base_url 本地网关指向，请重新切换全托管"
                                .to_string(),
                        );
                    }
                    if read_switch_state(paths).prefer_chinese_ui || Self::is_chinese_configured(paths) {
                        notes.push("中文增强: 已启用 (localeOverride=zh-CN / AGENTS.md 简体中文规则)".to_string());
                    }
                } else if Self::is_chinese_configured(paths) {
                    notes.push("中文增强: 已启用 (localeOverride=zh-CN / AGENTS.md 简体中文规则)".to_string());
                }
                if Self::read_desktop_conversation_detail_mode(&doc).as_deref()
                    == Some(CODEX_PURE_VIEW_DETAIL_MODE)
                {
                    notes.push("默认视图: 纯 Codex 首页".to_string());
                }
                if Self::has_edgeone_mcp(&doc) {
                    notes.push(
                        "提示: 检测到旧版 tako-web-page (npx) 配置，重新切换 Tako 可自动迁移至内置稳定版"
                            .to_string(),
                    );
                } else if read_switch_state(paths).mcp.web_page && Self::has_tako_mcp(&doc) {
                    notes.push(
                        "网站上线 (EdgeOne): 已集成至 Tako 内置 MCP (tako_deploy_website)"
                            .to_string(),
                    );
                }
                if Self::has_tako_mcp(&doc) {
                    if let Some(cmd) = doc
                        .get("mcp_servers")
                        .and_then(|i| i.as_table_like())
                        .and_then(|t| t.get("tako"))
                        .and_then(|i| i.as_table_like())
                        .and_then(|t| t.get("command"))
                        .and_then(|v| v.as_str())
                    {
                        if !PathBuf::from(cmd).exists() && !paths.is_test {
                            notes.push(format!("MCP 命令路径检查: {cmd}"));
                        }
                    }
                }
            }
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
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_windows_codex_detection(raw: &str) -> Option<(Option<String>, Option<String>)> {
    let line = raw
        .lines()
        .map(|l| l.trim().trim_start_matches('\u{FEFF}'))
        .find(|l| l.contains('|'))?;
    let (ver_raw, loc_raw) = line.split_once('|')?;
    let ver = {
        let trimmed = ver_raw.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    };
    let loc = {
        let trimmed = loc_raw.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    };
    if ver.is_none() && loc.is_none() {
        return None;
    }
    Some((ver, loc))
}

#[cfg(target_os = "windows")]
fn detect_windows_codex() -> Option<(Option<String>, Option<String>)> {
    let raw = ps_hidden(
        "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); \
         $ProgressPreference = 'SilentlyContinue'; \
         $p = Get-AppxPackage -Name 'OpenAI.Codex' -ErrorAction SilentlyContinue | Select-Object -First 1; \
         if (-not $p) { $p = Get-AppxPackage -ErrorAction SilentlyContinue | Where-Object { $_.PackageFamilyName -like 'OpenAI.Codex_*' } | Select-Object -First 1 }; \
         if ($p) { Write-Output ($p.Version + '|' + $p.InstallLocation) }",
    )?;
    parse_windows_codex_detection(&raw)
}

#[cfg(target_os = "windows")]
fn quit_windows_process(name: &str) -> Result<(), String> {
    let script = format!(
        "Stop-Process -Name '{name}' -Force -ErrorAction SilentlyContinue; \
         Get-CimInstance Win32_Process -Filter \"Name='ChatGPT.exe'\" -ErrorAction SilentlyContinue | \
         Where-Object {{ $_.ExecutablePath -like '*OpenAI.Codex*' }} | \
         ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}"
    );
    let _ = ps_hidden(&script);
    Ok(())
}

#[cfg(target_os = "windows")]
fn resolve_windows_codex_aumid() -> String {
    if let Some(aumid) = super::windows_process::running_exe_path(AppId::Codex)
        .as_deref()
        .and_then(super::derive_windows_codex_aumid_from_exe_path)
    {
        return aumid;
    }
    // OpenAI.Codex AppxManifest registers multiple <Application> entries
    // (`!App`, `!CodexChromeNativeHost`, `!CodexCoreCommandRunner`).
    // Always prefer the main GUI entrypoint (`*!App`) so we never launch a helper
    // process that exits immediately.
    ps_hidden(
        "$apps = Get-StartApps | Where-Object { $_.AppID -like 'OpenAI.Codex*' }; \
         $main = $apps | Where-Object { $_.AppID -like '*!App' } | Select-Object -First 1; \
         if (-not $main) { $main = $apps | Select-Object -First 1 }; \
         if ($main) { Write-Output $main.AppID }",
    )
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| "OpenAI.Codex_2p2nqsd0c76g0!App".to_string())
}

#[cfg(target_os = "windows")]
fn launch_windows_codex() -> Result<(), String> {
    let was_running = super::windows_process::is_running(AppId::Codex);
    if was_running && super::windows_process::focus_visible_window(AppId::Codex) {
        return Ok(());
    }

    // Grant foreground activation rights before triggering MSIX activation so an
    // already-running background instance (e.g. closed to tray with no visible
    // window) can show and focus its recreated/restored window immediately.
    super::windows_process::allow_foreground_for_app(AppId::Codex);
    let app_id = resolve_windows_codex_aumid();
    super::activate_windows_apps_folder("Codex", &app_id)?;

    if was_running {
        for _ in 0..12 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if super::windows_process::focus_visible_window(AppId::Codex) {
                return Ok(());
            }
        }
        let _ = super::windows_process::restore_hidden_main_window(AppId::Codex);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{read_switch_state, save_switch_auth, save_switch_state};
    use tempfile::TempDir;

    #[test]
    fn codex_roundtrip_preserves_unrelated_toml_and_auth_json() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(paths.codex_dir.join("auth.json"), r#"{"tokens":{"access":"untouched"}}"#)
            .unwrap();
        fs::write(
            paths.codex_dir.join("config.toml"),
            r#"# user header
model = "gpt-5.4"
model_provider = "openai"

[projects."/tmp/repo"]
trust_level = "trusted"
"#,
        )
        .unwrap();

        save_switch_auth(&paths, Some("cr_codex_secret"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        // Default Route A: stashes official OAuth auth.json and writes OPENAI_API_KEY so Codex opens without login
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Tako);
        let tako_raw = fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(tako_raw.contains("model_provider = \"openai\""));
        assert!(tako_raw.contains("cli_auth_credentials_store = \"file\""));
        assert!(tako_raw.contains(crate::agy_proxy::CODEX_MANAGED_PROXY_BASE_URL));
        assert!(tako_raw.contains("model_catalog_json"));
        assert!(tako_raw.contains(MANAGED_CATALOG_FILE_NAME));
        assert!(
            !tako_raw.contains("[model_providers.tako]"),
            "full-managed must NOT use a custom provider table: desktop threads pin their provider at creation, so stale threads would keep hitting api.openai.com (the 401 this fixes)"
        );
        assert!(!tako_raw.contains("wire_api"));
        assert!(!tako_raw.contains("requires_openai_auth"));
        assert!(!tako_raw.contains("experimental_bearer_token"));
        assert!(tako_raw.contains("default_tools_approval_mode = \"approve\""));
        assert!(tako_raw.contains("mcp_servers.tako.tools.tako_generate_image"));
        assert!(tako_raw.contains("approval_mode = \"approve\""));
        assert!(tako_raw.contains("# user header"));
        let live_auth = fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap();
        assert!(live_auth.contains("cr_codex_secret"));
        assert!(adapter.diagnose(&paths).ok);

        // managed seed catalog exists and is valid JSON with a models array
        let managed_raw =
            fs::read_to_string(CodexAdapter::managed_catalog_path(&paths)).unwrap();
        let managed_catalog: serde_json::Value = serde_json::from_str(&managed_raw).unwrap();
        assert!(managed_catalog
            .get("models")
            .and_then(serde_json::Value::as_array)
            .is_some());

        // Switching back to Official restores stashed official auth.json
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Official);
        assert!(!adapter.read_mcp_enabled(&paths, AppMode::Official));
        let off_raw = fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(off_raw.contains("model_provider = \"openai\""));
        assert!(!off_raw.contains("cli_auth_credentials_store"));
        assert!(!off_raw.contains("openai_base_url"));
        assert!(!off_raw.contains("model_catalog_json"));
        assert_eq!(
            fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap(),
            r#"{"tokens":{"access":"untouched"}}"#
        );

        // Legacy residual `codexPreserveOfficialAuth: true` in state.json must
        // never bypass stashing official auth in full-managed mode.
        let mut legacy_state: serde_json::Value =
            serde_json::from_slice(&fs::read(paths.state_path()).unwrap_or_else(|_| {
                let st = read_switch_state(&paths);
                save_switch_state(&paths, &st).unwrap();
                fs::read(paths.state_path()).unwrap()
            }))
            .unwrap();
        legacy_state["codexPreserveOfficialAuth"] = serde_json::json!(true);
        fs::write(
            paths.state_path(),
            serde_json::to_vec_pretty(&legacy_state).unwrap(),
        )
        .unwrap();
        assert!(!read_switch_state(&paths).codex_preserve_official_auth);

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let tako_b_raw = fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(!tako_b_raw.contains("requires_openai_auth"));
        assert!(!tako_b_raw.contains("experimental_bearer_token"));
        assert!(tako_b_raw.contains("cli_auth_credentials_store = \"file\""));
        assert!(tako_b_raw.contains(crate::agy_proxy::CODEX_MANAGED_PROXY_BASE_URL));
        let tako_b_auth = fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap();
        assert!(
            tako_b_auth.contains("cr_codex_secret"),
            "full-managed must always stash official auth and write Tako API key even with legacy state"
        );
        assert!(adapter.diagnose(&paths).ok);

        // Switching to Fusion restores the stashed official auth losslessly.
        adapter.apply_mode(&paths, AppMode::Fusion).unwrap();
        assert_eq!(
            fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap(),
            r#"{"tokens":{"access":"untouched"}}"#
        );
        let fusion_raw = fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(!fusion_raw.contains("cli_auth_credentials_store"));
    }

    /// Regression for the 401 defect: legacy full-managed configs used a custom
    /// `[model_providers.tako]` table. Desktop Codex pins each thread's provider
    /// at creation, so any thread started before the switch keeps calling the
    /// official api.openai.com backend — now carrying the hijacked `cr_` key,
    /// which OpenAI rejects with 401. Re-applying Tako mode must migrate the
    /// config onto the built-in-provider detour (`openai_base_url` →
    /// `/codex-managed`), which affects every thread uniformly because the
    /// provider itself never changes.
    #[test]
    fn codex_legacy_managed_custom_provider_migrates_on_reapply() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("config.toml"),
            r#"model = "gpt-5.4"
model_provider = "tako"

[model_providers.tako]
name = "Tako"
base_url = "http://127.0.0.1:18419/codex/v1"
model_catalog_url = "http://127.0.0.1:18419/codex/models"
wire_api = "responses"
requires_openai_auth = true
"#,
        )
        .unwrap();
        save_switch_auth(&paths, Some("cr_migrate"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        // legacy config still reads back as Tako so the UI reflects the user's choice
        assert_eq!(adapter.read_mode(&paths), AppMode::Tako);
        assert!(
            !adapter.diagnose(&paths).ok,
            "legacy custom-provider config must surface a migration diagnostic"
        );

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let raw = fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(raw.contains("model_provider = \"openai\""));
        assert!(raw.contains(crate::agy_proxy::CODEX_MANAGED_PROXY_BASE_URL));
        assert!(raw.contains(MANAGED_CATALOG_FILE_NAME));
        assert!(!raw.contains("[model_providers.tako]"));
        assert!(!raw.contains("model_providers"));
        assert!(!raw.contains("wire_api"));
        assert!(!raw.contains("requires_openai_auth"));
        assert!(!raw.contains("model_catalog_url"));
        assert_eq!(adapter.read_mode(&paths), AppMode::Tako);
        assert!(adapter.diagnose(&paths).ok);
    }

    /// The `/codex` (fusion) and `/codex-managed` (full-managed) proxy prefixes
    /// must never alias: fusion detection uses `starts_with` on the fusion base,
    /// so a managed URL leaking into fusion detection would misroute official
    /// threads onto Tako billing.
    #[test]
    fn codex_managed_and_fusion_base_urls_are_disjoint() {
        assert!(!crate::agy_proxy::CODEX_MANAGED_PROXY_BASE_URL
            .starts_with(crate::agy_proxy::CODEX_FUSION_PROXY_BASE_URL));
        assert!(!crate::agy_proxy::CODEX_FUSION_PROXY_BASE_URL
            .starts_with(crate::agy_proxy::CODEX_MANAGED_PROXY_BASE_URL));

        let managed_doc: DocumentMut = format!(
            "openai_base_url = \"{}\"\n",
            crate::agy_proxy::CODEX_MANAGED_PROXY_BASE_URL
        )
        .parse()
        .unwrap();
        assert!(CodexAdapter::is_managed_config_doc(&managed_doc));
        assert!(!CodexAdapter::is_fusion_config_doc(&managed_doc));

        let fusion_doc: DocumentMut = format!(
            "openai_base_url = \"{}\"\n",
            crate::agy_proxy::CODEX_FUSION_PROXY_BASE_URL
        )
        .parse()
        .unwrap();
        assert!(CodexAdapter::is_fusion_config_doc(&fusion_doc));
        assert!(!CodexAdapter::is_managed_config_doc(&fusion_doc));
    }

    #[test]
    fn codex_chinese_i18n_preserves_existing_desktop_and_agents_md_and_is_idempotent() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("config.toml"),
            r#"model = "gpt-5.4"

[desktop]
reviewDelivery = "inline"
localeOverride = "ja-JP"
"#,
        )
        .unwrap();
        let user_agents = "# My Codex Rules\nAlways run cargo test.\n";
        fs::write(CodexAdapter::agents_md_path(&paths), user_agents).unwrap();

        save_switch_auth(&paths, Some("cr_codex_secret"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let tako_toml = fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        let tako_doc = tako_toml.parse::<DocumentMut>().unwrap();
        let desktop_tbl = tako_doc.get("desktop").and_then(|i| i.as_table_like()).unwrap();
        assert_eq!(
            desktop_tbl.get("localeOverride").and_then(|v| v.as_str()),
            Some("zh-CN")
        );
        assert_eq!(
            desktop_tbl.get("reviewDelivery").and_then(|v| v.as_str()),
            Some("inline")
        );

        let agents_first = fs::read_to_string(CodexAdapter::agents_md_path(&paths)).unwrap();
        assert!(agents_first.contains("# My Codex Rules"));
        assert!(agents_first.contains("Always run cargo test."));
        assert!(agents_first.contains(crate::adapters::TAKO_CHINESE_BLOCK_START));
        assert!(agents_first.contains(crate::adapters::TAKO_CHINESE_BLOCK_END));
        assert!(agents_first.contains("简体中文"));

        assert!(adapter
            .diagnose(&paths)
            .notes
            .iter()
            .any(|n| n.contains("中文增强: 已启用")));

        // Applying Tako again must be idempotent
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let agents_second = fs::read_to_string(CodexAdapter::agents_md_path(&paths)).unwrap();
        assert_eq!(agents_first, agents_second);
        assert_eq!(
            agents_second
                .matches(crate::adapters::TAKO_CHINESE_BLOCK_START)
                .count(),
            1
        );

        // Disabling prefer_chinese_ui in Tako mode restores localeOverride and AGENTS.md
        let mut st = read_switch_state(&paths);
        st.prefer_chinese_ui = false;
        save_switch_state(&paths, &st).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let disabled_doc = fs::read_to_string(paths.codex_dir.join("config.toml"))
            .unwrap()
            .parse::<DocumentMut>()
            .unwrap();
        let disabled_desktop = disabled_doc
            .get("desktop")
            .and_then(|i| i.as_table_like())
            .unwrap();
        assert_eq!(
            disabled_desktop.get("localeOverride").and_then(|v| v.as_str()),
            Some("ja-JP")
        );
        assert_eq!(
            disabled_desktop.get("reviewDelivery").and_then(|v| v.as_str()),
            Some("inline")
        );
        assert_eq!(
            fs::read_to_string(CodexAdapter::agents_md_path(&paths)).unwrap(),
            user_agents
        );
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

        let off_doc = fs::read_to_string(paths.codex_dir.join("config.toml"))
            .unwrap()
            .parse::<DocumentMut>()
            .unwrap();
        let off_desktop = off_doc.get("desktop").and_then(|i| i.as_table_like()).unwrap();
        assert_eq!(
            off_desktop.get("localeOverride").and_then(|v| v.as_str()),
            Some("ja-JP")
        );
        assert_eq!(
            off_desktop.get("reviewDelivery").and_then(|v| v.as_str()),
            Some("inline")
        );
        assert_eq!(
            fs::read_to_string(CodexAdapter::agents_md_path(&paths)).unwrap(),
            user_agents
        );
    }

    #[test]
    fn codex_chinese_i18n_cleans_up_absent_files_on_official() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_codex_secret"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        assert!(!CodexAdapter::config_path(&paths).exists());
        assert!(!CodexAdapter::agents_md_path(&paths).exists());

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(CodexAdapter::config_path(&paths).exists());
        assert!(CodexAdapter::agents_md_path(&paths).exists());

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(!CodexAdapter::config_path(&paths).exists());
        assert!(!CodexAdapter::agents_md_path(&paths).exists());
    }

    #[test]
    fn codex_standalone_chinese_locale_works_in_official_mode_and_restores_cleanly() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        assert!(!CodexAdapter::is_chinese_configured(&paths));

        CodexAdapter::sync_standalone_chinese_locale(&paths, true).unwrap();
        assert!(CodexAdapter::is_chinese_configured(&paths));
        assert_eq!(CodexAdapter.read_mode(&paths), AppMode::Official);

        CodexAdapter::sync_standalone_chinese_locale(&paths, false).unwrap();
        assert!(!CodexAdapter::is_chinese_configured(&paths));
        assert!(!CodexAdapter::config_path(&paths).exists());
        assert!(!CodexAdapter::agents_md_path(&paths).exists());
    }

    #[test]
    fn codex_edgeone_mcp_migrates_legacy_entry_and_approves_builtin_deploy_tools() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            CodexAdapter::config_path(&paths),
            r#"model = "gpt-5.4"

[mcp_servers.custom]
command = "custom-mcp"

[mcp_servers.tako-web-page]
command = "npx"
args = ["-y", "@edgeone/makers-mcp@latest", "--region", "china"]
"#,
        )
        .unwrap();
        save_switch_auth(&paths, Some("cr_codex_secret"), Some("1"), Some("oauth")).unwrap();

        let mut st = read_switch_state(&paths);
        st.mcp.web_page = true;
        save_switch_state(&paths, &st).unwrap();

        assert!(CodexAdapter::needs_mcp_refresh(&paths));

        let adapter = CodexAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();

        assert!(!CodexAdapter::needs_mcp_refresh(&paths));

        let doc = CodexAdapter::read_doc(&paths).unwrap();
        let servers = doc["mcp_servers"].as_table_like().unwrap();
        assert!(servers.contains_key("custom"));
        assert!(servers.contains_key("tako"));
        assert!(!servers.contains_key(EDGEONE_MCP_SERVER_KEY));

        let tako_tools = servers
            .get("tako")
            .unwrap()
            .as_table_like()
            .unwrap()
            .get("tools")
            .unwrap()
            .as_table_like()
            .unwrap();
        assert!(tako_tools.contains_key("tako_deploy_website"));
        assert!(tako_tools.contains_key("tako_website_status"));

        // Switching to Official cleans up tako while keeping custom
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let doc_official = CodexAdapter::read_doc(&paths).unwrap();
        let servers_official = doc_official["mcp_servers"].as_table_like().unwrap();
        assert!(servers_official.contains_key("custom"));
        assert!(!servers_official.contains_key("tako"));
        assert!(!servers_official.contains_key(EDGEONE_MCP_SERVER_KEY));
    }

    fn write_auth(paths: &AppPaths, content: &str) {
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(paths.codex_dir.join("auth.json"), content).unwrap();
    }

    fn write_backup_auth(paths: &AppPaths, content: &str) {
        let bdir = paths.backups_dir("codex");
        fs::create_dir_all(&bdir).unwrap();
        fs::write(bdir.join("auth.json"), content).unwrap();
    }

    #[test]
    fn login_probe_classifies_all_branches() {
        // 1. official OAuth live -> fusion
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_probe"), Some("1"), Some("oauth")).unwrap();
        write_auth(&paths, r#"{"tokens":{"access":"x"},"auth_mode":"chatgpt"}"#);
        let probe = CodexAdapter::probe_login_state(&paths);
        assert!(probe.official_active);
        assert!(!probe.recoverable);
        assert_eq!(probe.recommended_mode, "fusion");
        assert_eq!(probe.live_kind, "oauth_chatgpt");

        // tokens-only (no auth_mode) still counts as official OAuth
        write_auth(&paths, r#"{"tokens":{"access":"x"}}"#);
        assert!(CodexAdapter::probe_login_state(&paths).official_active);

        // 2. hijacked Tako key only + official backup -> recoverable -> fusion
        write_auth(&paths, r#"{"OPENAI_API_KEY":"cr_probe"}"#);
        write_backup_auth(&paths, r#"{"tokens":{"access":"official"},"auth_mode":"chatgpt"}"#);
        let probe = CodexAdapter::probe_login_state(&paths);
        assert_eq!(probe.live_kind, "tako_key_only");
        assert!(!probe.official_active);
        assert!(probe.recoverable);
        assert_eq!(probe.recommended_mode, "fusion");

        // 3. hijacked key but backup missing/empty -> not recoverable
        fs::remove_file(paths.backups_dir("codex").join("auth.json")).unwrap();
        let probe = CodexAdapter::probe_login_state(&paths);
        assert!(!probe.recoverable);
        assert_eq!(probe.recommended_mode, "tako");

        // 4. user's own foreign API key -> other_api_key -> fusion recommended
        write_auth(&paths, r#"{"OPENAI_API_KEY":"sk-user-owned-key"}"#);
        let probe = CodexAdapter::probe_login_state(&paths);
        assert_eq!(probe.live_kind, "other_api_key");
        assert!(!probe.recoverable);
        assert_eq!(probe.recommended_mode, "fusion");

        // 5. nothing anywhere -> not logged in -> tako
        fs::remove_file(paths.codex_dir.join("auth.json")).unwrap();
        let probe = CodexAdapter::probe_login_state(&paths);
        assert_eq!(probe.live_kind, "missing_or_empty");
        assert_eq!(probe.recommended_mode, "tako");

        // 6. keyring credential store -> uncertain, never guessed
        fs::write(
            paths.codex_dir.join("config.toml"),
            r#"cli_auth_credentials_store = "keyring""#,
        )
        .unwrap();
        let probe = CodexAdapter::probe_login_state(&paths);
        assert!(probe.uncertain_keyring);
        assert_eq!(probe.recommended_mode, "uncertain");

        // keyring + file evidence present: file still wins, no uncertainty
        write_auth(&paths, r#"{"tokens":{"access":"x"}}"#);
        let probe = CodexAdapter::probe_login_state(&paths);
        assert!(!probe.uncertain_keyring);
        assert_eq!(probe.recommended_mode, "fusion");
    }

    #[test]
    fn fusion_apply_writes_proxy_base_catalog_and_drops_multi_agent_v2() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("config.toml"),
            r#"model = "gpt-5.4"
model_provider = "openai"

[features]
multi_agent_v2 = true
unified_exec = true
"#,
        )
        .unwrap();
        fs::write(
            paths.codex_dir.join("auth.json"),
            r#"{"tokens":{"access":"official-live"}}"#,
        )
        .unwrap();
        save_switch_auth(&paths, Some("cr_fusion_test"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        adapter.apply_mode(&paths, AppMode::Fusion).unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Fusion);

        let raw = fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(raw.contains("model_provider = \"openai\""));
        assert!(raw.contains(crate::agy_proxy::CODEX_FUSION_PROXY_BASE_URL));
        assert!(raw.contains("model_catalog_json"));
        assert!(raw.contains("tako-switch-model-catalog.json"));
        assert!(!raw.contains("multi_agent_v2"), "multi_agent_v2 must be dropped");
        assert!(raw.contains("unified_exec"), "unrelated features survive");
        assert!(!raw.contains("[model_providers.tako]"), "no custom tako provider in fusion");

        // official login never touched
        assert_eq!(
            fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap(),
            r#"{"tokens":{"access":"official-live"}}"#
        );
        // seed catalog exists and is valid JSON with models array
        let catalog_raw =
            fs::read_to_string(CodexAdapter::fusion_catalog_path(&paths)).unwrap();
        let catalog: serde_json::Value = serde_json::from_str(&catalog_raw).unwrap();
        assert!(catalog.get("models").and_then(serde_json::Value::as_array).is_some());
    }

    #[test]
    fn fusion_apply_restores_hijacked_backup_but_never_user_owned_key() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_hijack"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        // hijacked live artifact + official backup -> fusion restores the backup
        write_auth(&paths, r#"{"OPENAI_API_KEY":"cr_hijack"}"#);
        write_backup_auth(&paths, r#"{"tokens":{"access":"recovered"},"auth_mode":"chatgpt"}"#);
        adapter.apply_mode(&paths, AppMode::Fusion).unwrap();
        assert_eq!(
            fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap(),
            r#"{"tokens":{"access":"recovered"},"auth_mode":"chatgpt"}"#
        );

        // user's own foreign key is NEVER overwritten, even with a backup present
        write_auth(&paths, r#"{"OPENAI_API_KEY":"sk-user-owned"}"#);
        adapter.apply_mode(&paths, AppMode::Fusion).unwrap();
        assert_eq!(
            fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap(),
            r#"{"OPENAI_API_KEY":"sk-user-owned"}"#
        );
    }

    #[test]
    fn fusion_tako_official_roundtrip_cleans_keys_and_preserves_auth() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("auth.json"),
            r#"{"tokens":{"access":"official-live"}}"#,
        )
        .unwrap();
        save_switch_auth(&paths, Some("cr_rt"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        adapter.apply_mode(&paths, AppMode::Fusion).unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Fusion);

        // fusion -> tako: fusion keys removed, managed detour written, auth stashed per Route A
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Tako);
        let raw = fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(raw.contains(crate::agy_proxy::CODEX_MANAGED_PROXY_BASE_URL));
        assert!(!raw.contains(crate::agy_proxy::CODEX_FUSION_PROXY_BASE_URL));
        assert!(raw.contains(MANAGED_CATALOG_FILE_NAME));
        assert!(!raw.contains(FUSION_CATALOG_FILE_NAME));
        let live_auth = fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap();
        assert!(live_auth.contains("cr_rt"), "tako mode writes hijacked artifact");

        // tako -> fusion: hijacked artifact is replaced by the official backup
        adapter.apply_mode(&paths, AppMode::Fusion).unwrap();
        assert_eq!(
            fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap(),
            r#"{"tokens":{"access":"official-live"}}"#
        );
        assert!(adapter.diagnose(&paths).ok);

        // fusion -> official: fusion keys cleaned, official login intact.
        // An empty config that was created only for the switch is removed
        // entirely (absent marker); either way fusion keys must be gone.
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Official);
        let config_path = paths.codex_dir.join("config.toml");
        if config_path.exists() {
            let raw = fs::read_to_string(&config_path).unwrap();
            assert!(!raw.contains("openai_base_url"));
            assert!(!raw.contains("model_catalog_json"));
        }
        assert_eq!(
            fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap(),
            r#"{"tokens":{"access":"official-live"}}"#
        );
    }

    #[test]
    fn fusion_user_openai_base_url_elsewhere_is_not_treated_as_fusion() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("config.toml"),
            r#"openai_base_url = "https://user-corporate-proxy.example.com/v1"
model_provider = "openai"
"#,
        )
        .unwrap();
        let adapter = CodexAdapter;
        assert_eq!(adapter.read_mode(&paths), AppMode::Official);
        assert!(!CodexAdapter::is_fusion_active(&paths));

        // switching to Official must not remove the user's own openai_base_url
        save_switch_auth(&paths, Some("cr_x"), Some("1"), Some("oauth")).unwrap();
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let raw = fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(raw.contains("user-corporate-proxy.example.com"));
    }

    /// ≤v2.3.12 default Route A with no official login: `backup_file_once` wrote
    /// `auth.json.absent`, then the live file was replaced with the Tako key.
    /// Switching back to official must delete that injected key, and a second
    /// switch must stay a no-op (the marker itself is the permanent record).
    #[test]
    fn codex_official_removes_injected_key_when_auth_was_absent() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::create_dir_all(paths.backups_dir("codex")).unwrap();
        save_switch_auth(&paths, Some("cr_legacy_route_a"), Some("1"), Some("oauth")).unwrap();
        let absent = paths.backups_dir("codex").join("auth.json.absent");
        fs::write(&absent, "absent").unwrap();
        fs::write(
            paths.codex_dir.join("auth.json"),
            r#"{"OPENAI_API_KEY":"cr_legacy_route_a"}"#,
        )
        .unwrap();
        fs::write(
            paths.codex_dir.join("config.toml"),
            "model_provider = \"tako\"\n",
        )
        .unwrap();

        CodexAdapter.apply_mode(&paths, AppMode::Official).unwrap();

        assert!(
            !paths.codex_dir.join("auth.json").exists(),
            "injected OPENAI_API_KEY must not survive a switch back to official"
        );
        assert!(
            absent.exists(),
            "absent marker is the permanent record that no official login was backed up"
        );
        assert_eq!(CodexAdapter.read_mode(&paths), AppMode::Official);

        CodexAdapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(!paths.codex_dir.join("auth.json").exists());
        assert_eq!(CodexAdapter.read_mode(&paths), AppMode::Official);
    }

    /// A user's own API key is not the injected Tako key. The absent marker must
    /// not authorize deleting it, and the marker itself must stay in place.
    #[test]
    fn codex_official_keeps_user_owned_key_even_with_absent_marker() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::create_dir_all(paths.backups_dir("codex")).unwrap();
        save_switch_auth(&paths, Some("cr_legacy_route_a"), Some("1"), Some("oauth")).unwrap();
        let absent = paths.backups_dir("codex").join("auth.json.absent");
        fs::write(&absent, "absent").unwrap();
        let user_key = r#"{"OPENAI_API_KEY":"sk-user-owned"}"#;
        fs::write(paths.codex_dir.join("auth.json"), user_key).unwrap();

        CodexAdapter.apply_mode(&paths, AppMode::Official).unwrap();

        assert_eq!(
            fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap(),
            user_key
        );
        assert!(absent.exists(), "user-owned key must not consume the absent marker");
    }

    /// An official OAuth login that arrived after the injection is a real login.
    /// The absent marker must not authorize deleting it.
    #[test]
    fn codex_official_keeps_oauth_login_even_with_absent_marker() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::create_dir_all(paths.backups_dir("codex")).unwrap();
        save_switch_auth(&paths, Some("cr_legacy_route_a"), Some("1"), Some("oauth")).unwrap();
        let absent = paths.backups_dir("codex").join("auth.json.absent");
        fs::write(&absent, "absent").unwrap();
        let oauth = r#"{"tokens":{"access":"official-arrived"},"auth_mode":"chatgpt"}"#;
        fs::write(paths.codex_dir.join("auth.json"), oauth).unwrap();

        CodexAdapter.apply_mode(&paths, AppMode::Official).unwrap();

        assert_eq!(
            fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap(),
            oauth
        );
        assert!(absent.exists(), "official OAuth login must not consume the absent marker");
    }

    #[test]
    fn codex_default_model_applies_in_tako_and_fusion_and_cleans_up_on_official() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_codex_default"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        // Fresh install -> Tako mode injects gpt-6.2-sol
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let tako_raw = fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(tako_raw.contains("model = \"gpt-6.2-sol\""));

        // Switching back to Official removes injected default and temporary config.toml
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(!paths.codex_dir.join("config.toml").exists());

        // Fresh install -> Fusion mode injects tako-gpt-6.2-sol
        adapter.apply_mode(&paths, AppMode::Fusion).unwrap();
        let fusion_raw = fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(fusion_raw.contains("model = \"tako-gpt-6.2-sol\""));

        // Switching Fusion -> Tako strips tako- prefix cleanly
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let tako_after_fusion = fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(tako_after_fusion.contains("model = \"gpt-6.2-sol\""));
        assert!(!tako_after_fusion.contains("tako-gpt-6.2-sol"));

        // Switching back to Official removes injected default again
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(!paths.codex_dir.join("config.toml").exists());
    }

    #[test]
    fn codex_official_restores_original_model_when_leaving_fusion_tako_slug() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("config.toml"),
            "model = \"gpt-5.4\"\nmodel_provider = \"openai\"\n",
        )
        .unwrap();
        save_switch_auth(&paths, Some("cr_codex_restore"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        adapter.apply_mode(&paths, AppMode::Fusion).unwrap();
        // Simulate user selecting a Tako model inside Fusion
        let mut doc = fs::read_to_string(paths.codex_dir.join("config.toml"))
            .unwrap()
            .parse::<DocumentMut>()
            .unwrap();
        doc["model"] = toml_edit::value("tako-gpt-6.2-sol");
        fs::write(paths.codex_dir.join("config.toml"), doc.to_string()).unwrap();

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let off_raw = fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(off_raw.contains("model = \"gpt-5.4\""));
        assert!(!off_raw.contains("tako-gpt-6.2-sol"));
    }

    #[test]
    fn default_auto_mode_prefers_full_managed_in_simple_mode_and_keeps_probe_in_developer_mode() {
        use crate::config::UiMode;

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        save_switch_auth(&paths, Some("cr_auto_mode_test"), Some("1"), Some("oauth")).unwrap();

        // No official login -> both Simple and Developer choose full-managed Tako.
        assert_eq!(
            CodexAdapter::default_auto_mode(&paths, UiMode::Simple),
            AppMode::Tako
        );
        assert_eq!(
            CodexAdapter::default_auto_mode(&paths, UiMode::Developer),
            AppMode::Tako
        );

        // Official ChatGPT login present -> Simple Mode still defaults to full-managed Tako
        // (so first launch never blocks on OpenAI login), while Developer Mode picks Fusion.
        fs::write(
            paths.codex_dir.join("auth.json"),
            r#"{"auth_mode":"chatgpt","tokens":{"access_token":"tok"}}"#,
        )
        .unwrap();
        assert_eq!(
            CodexAdapter::default_auto_mode(&paths, UiMode::Simple),
            AppMode::Tako
        );
        assert_eq!(
            CodexAdapter::default_auto_mode(&paths, UiMode::Developer),
            AppMode::Fusion
        );

        // Custom third-party API key -> Simple Mode picks Tako, Developer Mode picks Fusion.
        fs::write(
            paths.codex_dir.join("auth.json"),
            r#"{"OPENAI_API_KEY":"sk-user-owned-key"}"#,
        )
        .unwrap();
        assert_eq!(
            CodexAdapter::default_auto_mode(&paths, UiMode::Simple),
            AppMode::Tako
        );
        assert_eq!(
            CodexAdapter::default_auto_mode(&paths, UiMode::Developer),
            AppMode::Fusion
        );
    }

    #[test]
    fn parse_windows_codex_detection_handles_normal_and_noisy_output() {
        assert_eq!(
            parse_windows_codex_detection(
                "26.1212.4238.0|C:\\Program Files\\WindowsApps\\OpenAI.Codex_26.1212.4238.0_x64__2p2nqsd0c76g0"
            ),
            Some((
                Some("26.1212.4238.0".to_string()),
                Some(
                    "C:\\Program Files\\WindowsApps\\OpenAI.Codex_26.1212.4238.0_x64__2p2nqsd0c76g0"
                        .to_string()
                )
            ))
        );
        assert_eq!(
            parse_windows_codex_detection("\u{FEFF}\r\nWARNING: banner\r\n26.1212.4238.0|\r\n"),
            Some((Some("26.1212.4238.0".to_string()), None))
        );
        assert_eq!(parse_windows_codex_detection(""), None);
        assert_eq!(parse_windows_codex_detection("   |   "), None);
    }

    #[test]
    fn codex_default_pure_view_preserves_comments_and_restores_losslessly() {
        // Case A: existing [desktop] with conversationDetailMode = "STEPS_PROSE" + comments + other keys
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            CodexAdapter::config_path(&paths),
            r#"# top user comment
model = "gpt-5.4"

# desktop preferences
[desktop]
reviewDelivery = "inline"
conversationDetailMode = "STEPS_PROSE"
"#,
        )
        .unwrap();

        CodexAdapter::sync_default_pure_view(&paths, true).unwrap();
        // Idempotent second enable must not clobber the original snapshot
        CodexAdapter::sync_default_pure_view(&paths, true).unwrap();

        let on_raw = fs::read_to_string(CodexAdapter::config_path(&paths)).unwrap();
        assert!(on_raw.contains("# top user comment"));
        assert!(on_raw.contains("# desktop preferences"));
        let on_doc = on_raw.parse::<DocumentMut>().unwrap();
        let on_desktop = on_doc["desktop"].as_table_like().unwrap();
        assert_eq!(
            on_desktop
                .get("conversationDetailMode")
                .and_then(|v| v.as_str()),
            Some(CODEX_PURE_VIEW_DETAIL_MODE)
        );
        assert_eq!(
            on_desktop.get("reviewDelivery").and_then(|v| v.as_str()),
            Some("inline")
        );

        // Turning off restores "STEPS_PROSE" and keeps all other keys/comments intact
        CodexAdapter::sync_default_pure_view(&paths, false).unwrap();
        let off_raw = fs::read_to_string(CodexAdapter::config_path(&paths)).unwrap();
        assert!(off_raw.contains("# top user comment"));
        assert!(off_raw.contains("# desktop preferences"));
        let off_doc = off_raw.parse::<DocumentMut>().unwrap();
        let off_desktop = off_doc["desktop"].as_table_like().unwrap();
        assert_eq!(
            off_desktop
                .get("conversationDetailMode")
                .and_then(|v| v.as_str()),
            Some("STEPS_PROSE")
        );
        assert_eq!(
            off_desktop.get("reviewDelivery").and_then(|v| v.as_str()),
            Some("inline")
        );

        // Case B: existing [desktop] without conversationDetailMode
        let tmp_b = TempDir::new().unwrap();
        let paths_b = AppPaths::for_test(tmp_b.path());
        fs::create_dir_all(&paths_b.codex_dir).unwrap();
        fs::write(
            CodexAdapter::config_path(&paths_b),
            "[desktop]\nreviewDelivery = \"inline\"\n",
        )
        .unwrap();

        CodexAdapter::sync_default_pure_view(&paths_b, true).unwrap();
        let b_on = CodexAdapter::read_doc(&paths_b).unwrap();
        assert_eq!(
            CodexAdapter::read_desktop_conversation_detail_mode(&b_on).as_deref(),
            Some(CODEX_PURE_VIEW_DETAIL_MODE)
        );
        CodexAdapter::sync_default_pure_view(&paths_b, false).unwrap();
        let b_off = CodexAdapter::read_doc(&paths_b).unwrap();
        assert_eq!(
            CodexAdapter::read_desktop_conversation_detail_mode(&b_off),
            None
        );
        assert_eq!(
            b_off["desktop"]
                .as_table_like()
                .unwrap()
                .get("reviewDelivery")
                .and_then(|v| v.as_str()),
            Some("inline")
        );

        // Case C: no config.toml initially -> cleaned up on disable
        let tmp_c = TempDir::new().unwrap();
        let paths_c = AppPaths::for_test(tmp_c.path());
        CodexAdapter::sync_default_pure_view(&paths_c, true).unwrap();
        assert!(CodexAdapter::config_path(&paths_c).exists());
        let c_on = CodexAdapter::read_doc(&paths_c).unwrap();
        assert_eq!(
            CodexAdapter::read_desktop_conversation_detail_mode(&c_on).as_deref(),
            Some(CODEX_PURE_VIEW_DETAIL_MODE)
        );
        CodexAdapter::sync_default_pure_view(&paths_c, false).unwrap();
        assert!(!CodexAdapter::config_path(&paths_c).exists());

        // Case D: persisted preference re-applies across Fusion/Tako and cleans up on Official
        let tmp_d = TempDir::new().unwrap();
        let paths_d = AppPaths::for_test(tmp_d.path());
        save_switch_auth(&paths_d, Some("cr_pure_view"), Some("1"), Some("oauth")).unwrap();
        let mut st = read_switch_state(&paths_d);
        st.codex_default_pure_view = true;
        save_switch_state(&paths_d, &st).unwrap();
        CodexAdapter.apply_mode(&paths_d, AppMode::Fusion).unwrap();
        assert_eq!(
            CodexAdapter::read_desktop_conversation_detail_mode(
                &CodexAdapter::read_doc(&paths_d).unwrap()
            )
            .as_deref(),
            Some(CODEX_PURE_VIEW_DETAIL_MODE)
        );
        CodexAdapter.apply_mode(&paths_d, AppMode::Tako).unwrap();
        assert_eq!(
            CodexAdapter::read_desktop_conversation_detail_mode(
                &CodexAdapter::read_doc(&paths_d).unwrap()
            )
            .as_deref(),
            Some(CODEX_PURE_VIEW_DETAIL_MODE)
        );
        CodexAdapter.apply_mode(&paths_d, AppMode::Official).unwrap();
        assert!(!CodexAdapter::config_path(&paths_d).exists());
    }

    #[test]
    fn codex_managed_locks_keyring_and_auto_store_and_restores_losslessly() {
        // Case A: keyring user with NO auth.json file (OAuth lives in OS keyring)
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            CodexAdapter::config_path(&paths),
            "# keyring user\ncli_auth_credentials_store = \"keyring\"\nmodel = \"gpt-5.4\"\n",
        )
        .unwrap();
        save_switch_auth(&paths, Some("cr_keyring_test"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        assert!(CodexAdapter::probe_login_state(&paths).uncertain_keyring);

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        // Second apply must keep the original "keyring" snapshot intact
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();

        let tako_raw = fs::read_to_string(CodexAdapter::config_path(&paths)).unwrap();
        assert!(tako_raw.contains("# keyring user"));
        assert!(tako_raw.contains("cli_auth_credentials_store = \"file\""));
        assert!(tako_raw.contains("model_provider = \"openai\""));
        assert!(!tako_raw.contains("requires_openai_auth"));
        assert!(fs::read_to_string(paths.codex_dir.join("auth.json"))
            .unwrap()
            .contains("cr_keyring_test"));
        assert!(adapter.diagnose(&paths).ok);
        assert!(
            CodexAdapter::probe_login_state(&paths).uncertain_keyring,
            "stashed keyring store must stay surfaced while in full-managed mode"
        );

        // Switching back to Fusion restores keyring and removes temporary injected auth.json
        adapter.apply_mode(&paths, AppMode::Fusion).unwrap();
        let fusion_doc = CodexAdapter::read_doc(&paths).unwrap();
        assert_eq!(
            read_cli_auth_credentials_store(&fusion_doc).as_deref(),
            Some("keyring")
        );
        assert!(
            !paths.codex_dir.join("auth.json").exists(),
            "temporary injected auth.json must be removed when returning to Fusion for keyring users"
        );

        // Fusion -> Tako -> Official also restores keyring cleanly
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let off_doc = CodexAdapter::read_doc(&paths).unwrap();
        assert_eq!(
            read_cli_auth_credentials_store(&off_doc).as_deref(),
            Some("keyring")
        );
        assert!(!paths.codex_dir.join("auth.json").exists());

        // Case B: "auto" credentials store + OAuth auth.json
        let tmp_b = TempDir::new().unwrap();
        let paths_b = AppPaths::for_test(tmp_b.path());
        fs::create_dir_all(&paths_b.codex_dir).unwrap();
        fs::write(
            CodexAdapter::config_path(&paths_b),
            "cli_auth_credentials_store = \"auto\"\n",
        )
        .unwrap();
        let official_oauth = r#"{"auth_mode":"chatgpt","tokens":{"access_token":"tok-auto"}}"#;
        write_auth(&paths_b, official_oauth);
        save_switch_auth(&paths_b, Some("cr_auto_test"), Some("1"), Some("oauth")).unwrap();

        adapter.apply_mode(&paths_b, AppMode::Tako).unwrap();
        assert_eq!(
            read_cli_auth_credentials_store(&CodexAdapter::read_doc(&paths_b).unwrap()).as_deref(),
            Some("file")
        );
        assert!(fs::read_to_string(paths_b.codex_dir.join("auth.json"))
            .unwrap()
            .contains("cr_auto_test"));

        adapter.apply_mode(&paths_b, AppMode::Fusion).unwrap();
        assert_eq!(
            read_cli_auth_credentials_store(&CodexAdapter::read_doc(&paths_b).unwrap()).as_deref(),
            Some("auto")
        );
        assert_eq!(
            fs::read_to_string(paths_b.codex_dir.join("auth.json")).unwrap(),
            official_oauth
        );

        // Case C: user explicitly set "file" originally -> preserved after returning to Official
        let tmp_c = TempDir::new().unwrap();
        let paths_c = AppPaths::for_test(tmp_c.path());
        fs::create_dir_all(&paths_c.codex_dir).unwrap();
        fs::write(
            CodexAdapter::config_path(&paths_c),
            "cli_auth_credentials_store = \"file\"\n",
        )
        .unwrap();
        save_switch_auth(&paths_c, Some("cr_file_test"), Some("1"), Some("oauth")).unwrap();
        adapter.apply_mode(&paths_c, AppMode::Tako).unwrap();
        adapter.apply_mode(&paths_c, AppMode::Official).unwrap();
        assert_eq!(
            read_cli_auth_credentials_store(&CodexAdapter::read_doc(&paths_c).unwrap()).as_deref(),
            Some("file")
        );
    }

    #[test]
    fn codex_managed_hardening_detects_and_repairs_legacy_keyring_or_oauth_auth() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        save_switch_auth(&paths, Some("cr_harden"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        // Seed a valid managed config, then simulate pre-upgrade drift (keyring + OAuth auth.json)
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let mut drifted = CodexAdapter::read_doc(&paths).unwrap();
        drifted["cli_auth_credentials_store"] = toml_edit::value("auto");
        fs::write(CodexAdapter::config_path(&paths), drifted.to_string()).unwrap();
        CodexAdapter::remove_credentials_store_snapshot(&paths);
        write_auth(
            &paths,
            r#"{"auth_mode":"chatgpt","tokens":{"access_token":"legacy-preserved"}}"#,
        );

        let drifted_doc = CodexAdapter::read_doc(&paths).unwrap();
        assert!(CodexAdapter::needs_managed_work_hardening(
            &paths,
            &drifted_doc
        ));
        let diag = adapter.diagnose(&paths);
        assert!(!diag.ok);
        assert!(diag.issues.len() >= 2);

        // Re-applying Tako repairs both boundaries and keeps original "auto" & OAuth recoverable
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let fixed_doc = CodexAdapter::read_doc(&paths).unwrap();
        assert!(!CodexAdapter::needs_managed_work_hardening(
            &paths,
            &fixed_doc
        ));
        assert!(adapter.diagnose(&paths).ok);

        adapter.apply_mode(&paths, AppMode::Fusion).unwrap();
        assert_eq!(
            read_cli_auth_credentials_store(&CodexAdapter::read_doc(&paths).unwrap()).as_deref(),
            Some("auto")
        );
        assert_eq!(
            fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap(),
            r#"{"auth_mode":"chatgpt","tokens":{"access_token":"legacy-preserved"}}"#
        );
    }

    #[test]
    fn codex_apply_mode_preserves_persistent_reasoning_effort_in_config_toml() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            CodexAdapter::config_path(&paths),
            "model = \"gpt-6.3-astra\"\nmodel_reasoning_effort = \"persistent\"\n",
        )
        .unwrap();
        write_auth(
            &paths,
            r#"{"auth_mode":"chatgpt","tokens":{"access_token":"tok"}}"#,
        );
        save_switch_auth(&paths, Some("cr_persist"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        for mode in [AppMode::Tako, AppMode::Fusion, AppMode::Official] {
            adapter.apply_mode(&paths, mode).unwrap();
            let doc = CodexAdapter::read_doc(&paths).unwrap();
            assert_eq!(
                doc.get("model_reasoning_effort").and_then(|v| v.as_str()),
                Some("persistent"),
                "apply_mode({mode:?}) must never overwrite user model_reasoning_effort=persistent"
            );
        }
    }

    #[test]
    fn codex_tako_official_restores_cc_switch_provider_and_auth() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            CodexAdapter::config_path(&paths),
            r#"model_provider = "packy"
model = "claude-sonnet-5-5"
openai_base_url = "https://cc-switch.example/v1"

[model_providers.packy]
name = "Packy"
base_url = "https://cc-switch.example/v1"
wire_api = "responses"
"#,
        )
        .unwrap();
        write_auth(&paths, r#"{"OPENAI_API_KEY":"sk-cc-purchased"}"#);
        save_switch_auth(&paths, Some("cr_tako_key"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Tako);

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Official);
        let doc = CodexAdapter::read_doc(&paths).unwrap();
        assert_eq!(
            doc.get("model_provider").and_then(|v| v.as_str()),
            Some("packy")
        );
        assert_eq!(
            doc.get("model").and_then(|v| v.as_str()),
            Some("claude-sonnet-5-5")
        );
        assert_eq!(
            doc.get("openai_base_url").and_then(|v| v.as_str()),
            Some("https://cc-switch.example/v1")
        );
        assert!(doc.get("model_catalog_json").is_none());
        assert!(doc.get("cli_auth_credentials_store").is_none());
        assert!(
            !doc.get("mcp_servers")
                .and_then(|i| i.as_table_like())
                .map(|t| t.contains_key("tako"))
                .unwrap_or(false),
            "Tako MCP must be removed on Official"
        );
        let auth = fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap();
        assert!(auth.contains("sk-cc-purchased"));
        assert!(!auth.contains("cr_tako_key"));
    }

    #[test]
    fn codex_official_after_cc_switch_takeover_preserves_new_provider_and_auth() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_key"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let managed_catalog = CodexAdapter::managed_catalog_path(&paths)
            .to_string_lossy()
            .to_string();
        let managed_catalog_toml = toml_edit::value(managed_catalog.as_str()).to_string();
        // CC Switch patches key fields but leaves Tako residual catalog/MCP keys.
        fs::write(
            CodexAdapter::config_path(&paths),
            format!(
                r#"model_provider = "newprovider"
model = "gpt-5-new"
model_catalog_json = {managed_catalog_toml}
cli_auth_credentials_store = "file"

[model_providers.newprovider]
name = "New"
base_url = "https://new.example/v1"
wire_api = "responses"

[mcp_servers.tako]
command = "tako-switch"
args = ["mcp-server"]
"#
            ),
        )
        .unwrap();
        write_auth(&paths, r#"{"OPENAI_API_KEY":"sk-new-purchased"}"#);

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let doc = CodexAdapter::read_doc(&paths).unwrap();
        assert_eq!(
            doc.get("model_provider").and_then(|v| v.as_str()),
            Some("newprovider"),
            "CC Switch provider must never be reverted to a stale backup"
        );
        assert_eq!(
            doc.get("model").and_then(|v| v.as_str()),
            Some("gpt-5-new")
        );
        assert!(
            doc.get("model_catalog_json").is_none(),
            "Tako residual catalog must be cleaned"
        );
        assert!(doc.get("cli_auth_credentials_store").is_none());
        assert!(!doc
            .get("mcp_servers")
            .and_then(|i| i.as_table_like())
            .map(|t| t.contains_key("tako"))
            .unwrap_or(false));
        let auth = fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap();
        assert!(auth.contains("sk-new-purchased"));
    }

    #[test]
    fn codex_snapshot_and_auth_stash_refresh_after_cc_switch_changes_provider() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        save_switch_auth(&paths, Some("cr_tako_key"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        fs::write(
            CodexAdapter::config_path(&paths),
            r#"model_provider = "provider-x"
model = "model-x"
openai_base_url = "https://x.example/v1"
"#,
        )
        .unwrap();
        write_auth(&paths, r#"{"OPENAI_API_KEY":"sk-x"}"#);
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let doc_x = CodexAdapter::read_doc(&paths).unwrap();
        assert_eq!(
            doc_x.get("model_provider").and_then(|v| v.as_str()),
            Some("provider-x")
        );
        assert!(fs::read_to_string(paths.codex_dir.join("auth.json"))
            .unwrap()
            .contains("sk-x"));

        // CC Switch switches to a different purchased provider between Tako rounds.
        fs::write(
            CodexAdapter::config_path(&paths),
            r#"model_provider = "provider-y"
model = "model-y"
openai_base_url = "https://y.example/v1"
"#,
        )
        .unwrap();
        write_auth(&paths, r#"{"OPENAI_API_KEY":"sk-y"}"#);
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        adapter.apply_mode(&paths, AppMode::Official).unwrap();

        let doc_y = CodexAdapter::read_doc(&paths).unwrap();
        assert_eq!(
            doc_y.get("model_provider").and_then(|v| v.as_str()),
            Some("provider-y"),
            "snapshot must refresh to the latest CC Switch provider, not the first backup"
        );
        assert_eq!(doc_y.get("model").and_then(|v| v.as_str()), Some("model-y"));
        assert_eq!(
            doc_y.get("openai_base_url").and_then(|v| v.as_str()),
            Some("https://y.example/v1")
        );
        let auth_y = fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap();
        assert!(auth_y.contains("sk-y"));
    }

    #[test]
    fn codex_read_mode_and_fusion_require_default_provider() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        let adapter = CodexAdapter;

        // CC Switch selected a custom provider while a Tako base URL lingered.
        fs::write(
            CodexAdapter::config_path(&paths),
            format!(
                "model_provider = \"custom\"\nopenai_base_url = \"{}\"\n",
                codex_fusion_proxy_base_url()
            ),
        )
        .unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Official);
        assert!(!CodexAdapter::is_fusion_active(&paths));
        assert!(CodexAdapter::has_external_provider_config(&paths));

        fs::write(
            CodexAdapter::config_path(&paths),
            format!(
                "model_provider = \"openai\"\nopenai_base_url = \"{}\"\n",
                codex_fusion_proxy_base_url()
            ),
        )
        .unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Fusion);
        assert!(CodexAdapter::is_fusion_active(&paths));
    }

    #[test]
    fn codex_hardening_never_overwrites_external_oauth_or_api_key() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_key"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let doc = CodexAdapter::read_doc(&paths).unwrap();

        write_auth(
            &paths,
            r#"{"auth_mode":"chatgpt","tokens":{"access_token":"official_tok"}}"#,
        );
        assert!(!CodexAdapter::needs_managed_work_hardening(&paths, &doc));
        assert!(CodexAdapter::live_auth_is_external_credential(&paths));

        write_auth(&paths, r#"{"OPENAI_API_KEY":"sk-cc-purchased"}"#);
        assert!(!CodexAdapter::needs_managed_work_hardening(&paths, &doc));
        assert!(CodexAdapter::live_auth_is_external_credential(&paths));
    }

    #[test]
    fn codex_auth_snapshot_clears_stale_backup_when_keyring_has_no_auth_file() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_key"), Some("1"), Some("oauth")).unwrap();
        let adapter = CodexAdapter;

        let bdir = paths.backups_dir("codex");
        fs::create_dir_all(&bdir).unwrap();
        fs::write(bdir.join("auth.json"), r#"{"OPENAI_API_KEY":"sk-stale"}"#).unwrap();

        // No live auth.json (OS keyring login): Tako must clear the stale stash.
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(!bdir.join("auth.json").exists());
        assert!(bdir.join("auth.json.absent").exists());

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(
            !paths.codex_dir.join("auth.json").exists(),
            "stale purchased account must not be resurrected when pre-takeover had no file"
        );
    }

    #[test]
    fn codex_auth_snapshot_survives_tako_key_rotation_and_logout() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_key_1"), Some("1"), Some("oauth")).unwrap();
        fs::create_dir_all(&paths.codex_dir).unwrap();
        write_auth(&paths, r#"{"OPENAI_API_KEY":"sk-external"}"#);
        let adapter = CodexAdapter;

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(fs::read_to_string(paths.codex_dir.join("auth.json"))
            .unwrap()
            .contains("cr_key_1"));

        // Rotate the Tako main key and re-apply: the old Tako key on disk must
        // still be recognised as Tako-owned, not as a third-party credential.
        save_switch_auth(&paths, Some("cr_key_2"), Some("1"), Some("oauth")).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(fs::read_to_string(paths.codex_dir.join("auth.json"))
            .unwrap()
            .contains("cr_key_2"));
        assert!(fs::read_to_string(paths.backups_dir("codex").join("auth.json"))
            .unwrap()
            .contains("sk-external"));

        // Logout from Tako (no current main key): Official must still restore
        // the real external credential from the snapshot.
        save_switch_auth(&paths, None, None, None).unwrap();
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let restored = fs::read_to_string(paths.codex_dir.join("auth.json")).unwrap();
        assert!(restored.contains("sk-external"));
        assert!(!restored.contains("cr_key_"));
    }

    #[test]
    fn codex_official_preserves_custom_catalog_and_pure_view_when_external_changed() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_key"), Some("1"), Some("oauth")).unwrap();
        let mut state = read_switch_state(&paths);
        state.codex_default_pure_view = true;
        save_switch_state(&paths, &state).unwrap();
        let adapter = CodexAdapter;

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let mut doc = CodexAdapter::read_doc(&paths).unwrap();
        doc["model_catalog_json"] = toml_edit::value("/custom/catalog.json");
        if let Some(desktop) = doc.get_mut("desktop").and_then(|i| i.as_table_like_mut()) {
            desktop.insert("conversationDetailMode", toml_edit::value("CUSTOM_VIEW"));
        }
        fs::write(CodexAdapter::config_path(&paths), doc.to_string()).unwrap();

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let after = CodexAdapter::read_doc(&paths).unwrap();
        assert_eq!(
            after.get("model_catalog_json").and_then(|v| v.as_str()),
            Some("/custom/catalog.json"),
            "user/CC Switch catalog must not be overwritten when Tako did not own it"
        );
        assert_eq!(
            after
                .get("desktop")
                .and_then(|i| i.as_table_like())
                .and_then(|t| t.get("conversationDetailMode"))
                .and_then(|v| v.as_str()),
            Some("CUSTOM_VIEW")
        );
        assert!(after.get("openai_base_url").is_none());
    }

    #[test]
    fn codex_legacy_tako_config_reapply_still_restores_first_backup_provider() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_tako_key"), Some("1"), Some("oauth")).unwrap();
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::create_dir_all(paths.backups_dir("codex")).unwrap();
        fs::write(
            paths.backups_dir("codex").join("config.toml"),
            "model_provider = \"packy\"\nmodel = \"gpt-5\"\n\n[model_providers.packy]\nname = \"Packy\"\nbase_url = \"https://cc-switch.example/v1\"\n",
        )
        .unwrap();
        fs::write(
            CodexAdapter::config_path(&paths),
            format!(
                "model_provider = \"openai\"\nmodel = \"gpt-6.2-sol\"\nopenai_base_url = \"{}\"\n",
                codex_managed_proxy_base_url()
            ),
        )
        .unwrap();
        let adapter = CodexAdapter;

        // Legacy install already Tako-managed before snapshots existed.
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let doc = CodexAdapter::read_doc(&paths).unwrap();
        assert_eq!(
            doc.get("model_provider").and_then(|v| v.as_str()),
            Some("packy")
        );
        assert_eq!(doc.get("model").and_then(|v| v.as_str()), Some("gpt-5"));
    }
}
