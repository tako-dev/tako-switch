use crate::adapters::{AppId, AppMode};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

pub const DEFAULT_TAKO_BASE_URL: &str = "https://tako.shiroha.tech";
pub const DEFAULT_TAKO_HUB_URL: &str = "https://tako.shiroha.tech/hub";
pub const DEFAULT_GATEWAY_DISPLAY_NAME: &str = "Tako";
pub const DEFAULT_GATEWAY_DISPLAY_SUBTITLE: &str = "Tako AI Gateway";
pub const DEFAULT_MANIFEST_URL: &str =
    "https://dl.lven.asia/tako-switch/manifest.json";
pub const DEFAULT_FALLBACK_MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/tako-dev/tako-switch/main/manifest/manifest.json";
pub const DEFAULT_CANARY_MANIFEST_URL: &str =
    "https://dl.lven.asia/tako-switch/manifest-canary.json";
pub const DEFAULT_FALLBACK_CANARY_MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/tako-dev/tako-switch/main/manifest/manifest-canary.json";
pub const DEFAULT_TELEMETRY_URL: &str = "https://telemetry.lven.asia";

pub const MIN_USER_MAX_CONTEXT_WINDOW: u64 = 32_000;
pub const MAX_USER_MAX_CONTEXT_WINDOW: u64 = 1_000_000;

pub const DEFAULT_CLAUDE_HAIKU_MODEL: &str = "claude-haiku-5-5";

pub const DEFAULT_CLAUDE_RECOMMENDED_MODELS: &[&str] = &[
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "claude-fable-5-2",
    DEFAULT_CLAUDE_HAIKU_MODEL,
    "gpt-6.2-sol",
    "gpt-6.2-astra",
    "swe-2-1",
    "deepseek-v4.1-flash",
    "glm-5.3",
    "kimi-k3.1-pro",
    "grok-4.7",
];
pub const DEFAULT_CODEX_RECOMMENDED_MODELS: &[&str] = &[
    "gpt-6.2-sol",
    "gpt-6.2-astra",
    "swe-2-1",
    "deepseek-v4.1-flash",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
];
pub const DEFAULT_ANTIGRAVITY_RECOMMENDED_MODELS: &[&str] = &[
    "gemini-4-neon",
    "gemini-4-hydrogen",
    "gemini-4-carbon",
    "gemini-helium",
    "gemini-3.8-flash",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "gpt-6.2-sol",
    "gpt-6.2-astra",
    "deepseek-v4.1-flash",
    "swe-2-1",
    "gemini-3.1-flash-image",
];
pub const DEFAULT_WORKBUDDY_RECOMMENDED_MODELS: &[&str] = &[
    "gemini-4-neon",
    "gemini-4-hydrogen",
    "gemini-4-carbon",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "gpt-6.2-sol",
    "gpt-6.2-astra",
    "deepseek-v4.1-flash",
    "swe-2-1",
];

/// Curated Simple Mode offline fallback models per desktop client (used only when
/// neither server `client_presets.desktop.<app>.recommended_models` nor a live
/// catalog is available). Keeps flagship + cost-effective daily tiers (such as
/// `deepseek-v4.1-flash` and `gemini-3.8-flash`):
/// - Antigravity: Gemini 4 series + Gemini Helium + Gemini 3.8 Flash + Claude 5.5 duo + image
/// - Claude Desktop: Claude flagship/workhorse/light tiers + DeepSeek Flash
/// - Codex: latest astra/sol/terra/luna in this fallback list + DeepSeek Flash;
///   live catalogs collapse older GPT series while preserving non-series models
/// - WorkBuddy: Balanced flagship + cost-effective roster led by Gemini 4 Neon
pub const SIMPLE_MODE_ANTIGRAVITY_MODELS: &[&str] = &[
    "gemini-4-neon",
    "gemini-4-hydrogen",
    "gemini-4-carbon",
    "gemini-helium",
    "gemini-3.8-flash",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "gemini-3.1-flash-image",
];
pub const OFFLINE_AGY_GOOGLE_LEVELS: &[(&str, &[&str])] = &[
    ("gemini-3.1-pro-preview", &["low", "high"]),
    ("gemini-4-neon", &["low", "medium", "high", "xhigh"]),
    ("gemini-4-hydrogen", &["low", "medium", "high", "xhigh"]),
    ("gemini-4-carbon", &["low", "medium", "high"]),
    ("gemini-helium", &["low", "medium", "high", "xhigh"]),
];
pub const OFFLINE_AGY_BUILTINS: &[&str] = &[
    "gemini-3.1-pro-preview", "gemini-3.1-pro-preview-customtools",
    "gemini-3.1-flash-lite-preview", "gemini-3.1-flash-image", "gemini-3-pro-image",
];
const LEGACY_AGY_ALIASES: &[(&str, &str)] = &[("gemini-3.1-pro-preview", "gemini-3.1-pro")];

pub fn legacy_agy_alias(base: &str) -> Option<&'static str> {
    LEGACY_AGY_ALIASES.iter().find(|entry| entry.0 == base).map(|entry| entry.1)
}

pub fn legacy_agy_base(alias: &str) -> Option<&'static str> {
    LEGACY_AGY_ALIASES.iter().find(|entry| entry.1 == alias).map(|entry| entry.0)
}
pub const SIMPLE_MODE_CLAUDE_MODELS: &[&str] = &[
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "claude-fable-5-2",
    DEFAULT_CLAUDE_HAIKU_MODEL,
    "deepseek-v4.1-flash",
];
pub const SIMPLE_MODE_CODEX_MODELS: &[&str] = &[
    "gpt-6.2-sol",
    "gpt-6.2-astra",
    "gpt-6.1-sol",
    "gpt-6.1-terra",
    "gpt-6-sol",
    "gpt-6-astra",
    "gpt-6-luna",
    "gpt-5.6-sol",
    "gpt-5.6-terra",
    "gpt-5.6-luna",
    "deepseek-v4.1-flash",
];
pub const SIMPLE_MODE_WORKBUDDY_MODELS: &[&str] = &[
    "gemini-4-neon",
    "gemini-4-hydrogen",
    "gemini-4-carbon",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "gpt-6.2-sol",
    "gpt-6.2-astra",
    "deepseek-v4.1-flash",
];

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub home: PathBuf,
    pub tako_dir: PathBuf,
    pub dsh_tako_dir: PathBuf,
    pub codex_dir: PathBuf,
    pub claude_1p_dir: PathBuf,
    pub claude_3p_dir: PathBuf,
    pub agy_gemini_config_dir: PathBuf,
    pub agy_user_data_dir: PathBuf,
    pub workbuddy_dir: PathBuf,
    pub launch_agents_dir: PathBuf,
    pub agy_app_override_dir: Option<PathBuf>,
    pub claude_app_override_dir: Option<PathBuf>,
    pub is_test: bool,
}

impl AppPaths {
    pub fn detect() -> Result<Self, String> {
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(dirs::home_dir)
            .ok_or_else(|| "无法解析用户 Home 目录".to_string())?;

        let tako_dir = std::env::var_os("TAKO_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".tako"));

        let dsh_tako_dir = std::env::var_os("DSH_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".dsh-tako"));

        let codex_dir = std::env::var_os("CODEX_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"));

        let (claude_1p_dir, claude_3p_dir) = detect_claude_dirs(&home);
        let agy_gemini_config_dir = home.join(".gemini").join("config");
        let agy_user_data_dir = detect_agy_user_data_dir(&home);
        let workbuddy_dir = std::env::var_os("WORKBUDDY_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".workbuddy"));
        let launch_agents_dir = home.join("Library").join("LaunchAgents");

        let paths = Self {
            home,
            tako_dir,
            dsh_tako_dir,
            codex_dir,
            claude_1p_dir,
            claude_3p_dir,
            agy_gemini_config_dir,
            agy_user_data_dir,
            workbuddy_dir,
            launch_agents_dir,
            agy_app_override_dir: None,
            claude_app_override_dir: None,
            is_test: false,
        };
        crate::agy_proxy::sync_active_gateway_port(&paths);
        Ok(paths)
    }

    pub fn for_test(root: &Path) -> Self {
        Self {
            home: root.to_path_buf(),
            tako_dir: root.join(".tako"),
            dsh_tako_dir: root.join(".dsh-tako"),
            codex_dir: root.join(".codex"),
            claude_1p_dir: root.join("claude_1p"),
            claude_3p_dir: root.join("claude_3p"),
            agy_gemini_config_dir: root.join(".gemini").join("config"),
            agy_user_data_dir: root.join("antigravity_user_data"),
            workbuddy_dir: root.join(".workbuddy"),
            launch_agents_dir: root.join("LaunchAgents"),
            agy_app_override_dir: None,
            claude_app_override_dir: None,
            is_test: true,
        }
    }

    /// Isolated sandbox paths for headless release-lab patching/verification.
    /// Keeps all state & backups strictly inside `root` while setting `is_test = false`
    /// so production codesign, Info.plist ASAR integrity, and Windows PE integrity checks run for real.
    pub fn for_sandbox(root: &Path) -> Self {
        let mut p = Self::for_test(root);
        p.is_test = false;
        p
    }

    pub fn switch_dir(&self) -> PathBuf {
        self.tako_dir.join("switch")
    }

    pub fn auth_path(&self) -> PathBuf {
        self.switch_dir().join("auth.json")
    }

    pub fn state_path(&self) -> PathBuf {
        self.switch_dir().join("state.json")
    }

    pub fn balance_cache_path(&self) -> PathBuf {
        self.switch_dir().join("balance-cache.json")
    }

    pub fn growth_cache_path(&self) -> PathBuf {
        self.switch_dir().join("growth-cache.json")
    }

    pub fn catalog_cache_path(&self) -> PathBuf {
        self.switch_dir().join("catalog-cache.json")
    }

    pub fn device_id_path(&self) -> PathBuf {
        self.switch_dir().join("device-id")
    }

    /// Written by the Windows installer hook with the installer file name, which
    /// carries the invite code for downloads that came from an invite link.
    pub fn install_invite_path(&self) -> PathBuf {
        self.switch_dir().join("install-invite.txt")
    }

    pub fn backups_dir(&self, app_id: &str) -> PathBuf {
        self.switch_dir().join("backups").join(app_id)
    }

    pub fn default_media_output_dir(&self) -> PathBuf {
        self.home.join("Downloads").join("Tako")
    }

    pub fn mcp_server_exe(&self) -> PathBuf {
        std::env::current_exe().unwrap_or_else(|_| PathBuf::from("tako-switch"))
    }
}

fn detect_agy_user_data_dir(home: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home.join("Library")
            .join("Application Support")
            .join("Antigravity")
    }
    #[cfg(target_os = "windows")]
    {
        let roaming_app_data = std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Roaming"));
        roaming_app_data.join("Antigravity")
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let cfg = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        cfg.join("Antigravity")
    }
}

fn detect_claude_dirs(home: &Path) -> (PathBuf, PathBuf) {
    #[cfg(target_os = "macos")]
    {
        let app_support = home.join("Library").join("Application Support");
        (app_support.join("Claude"), app_support.join("Claude-3p"))
    }
    #[cfg(target_os = "windows")]
    {
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Local"));
        let roaming_app_data = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Roaming"));

        // Windows 1p: prefer MSIX LocalCache\Roaming\Claude when present, else %APPDATA%\Claude.
        let msix_candidates = ["Claude_pzs8sxrjxfjjc", "AnthropicPBC.Claude_fnn82j28hfe8t"];
        let one_p = msix_candidates
            .iter()
            .map(|pfn| {
                local_app_data
                    .join("Packages")
                    .join(pfn)
                    .join("LocalCache")
                    .join("Roaming")
                    .join("Claude")
            })
            .find(|p| p.exists())
            .unwrap_or_else(|| roaming_app_data.join("Claude"));

        // Per Claude Desktop index.pre.js su(): 3p on Windows always resolves to %LOCALAPPDATA%\Claude-3p.
        (one_p, local_app_data.join("Claude-3p"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let cfg = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        (cfg.join("Claude"), cfg.join("Claude-3p"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolsConfig {
    #[serde(default = "default_true")]
    pub image: bool,
    #[serde(default = "default_true")]
    pub video: bool,
    #[serde(default = "default_true")]
    pub audio: bool,
    #[serde(default = "default_true")]
    pub search: bool,
    #[serde(default = "default_true")]
    pub consult: bool,
    #[serde(default)]
    pub web_page: bool,
    #[serde(default)]
    pub edgeone_api_token: Option<String>,
    #[serde(default)]
    pub edgeone_project_name: Option<String>,
    #[serde(default)]
    pub output_dir: String,
    #[serde(default)]
    pub consult_model: String,
}

impl McpToolsConfig {
    pub fn with_default_dir(paths: &AppPaths) -> Self {
        Self {
            image: true,
            video: true,
            audio: true,
            search: true,
            consult: true,
            web_page: false,
            edgeone_api_token: None,
            edgeone_project_name: None,
            output_dir: paths.default_media_output_dir().to_string_lossy().to_string(),
            consult_model: "gpt-6.2-sol".to_string(),
        }
    }

    pub fn normalize_optional_field(raw: Option<String>) -> Option<String> {
        raw.and_then(|s| {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })
    }

    pub fn normalize(&mut self) {
        self.edgeone_api_token = Self::normalize_optional_field(self.edgeone_api_token.take());
        self.edgeone_project_name =
            Self::normalize_optional_field(self.edgeone_project_name.take());
    }

    pub fn normalized_edgeone_api_token(&self) -> Option<&str> {
        self.edgeone_api_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn normalized_edgeone_project_name(&self) -> Option<&str> {
        self.edgeone_project_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

impl Default for McpToolsConfig {
    fn default() -> Self {
        Self {
            image: true,
            video: true,
            audio: true,
            search: true,
            consult: true,
            web_page: false,
            edgeone_api_token: None,
            edgeone_project_name: None,
            output_dir: "~/Downloads/Tako".to_string(),
            consult_model: "gpt-6.2-sol".to_string(),
        }
    }
}

fn default_gateway_display_name() -> String {
    DEFAULT_GATEWAY_DISPLAY_NAME.to_string()
}

fn default_gateway_display_subtitle() -> String {
    DEFAULT_GATEWAY_DISPLAY_SUBTITLE.to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelFilterMode {
    Recommended,
    Custom,
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientModelFilter {
    pub mode: ModelFilterMode,
    #[serde(default)]
    pub enabled_ids: Vec<String>,
}

impl ClientModelFilter {
    pub fn default_for_app(app_id: AppId) -> Self {
        match app_id {
            AppId::DshTako => Self::default_dsh_tako(),
            AppId::Claude => Self::default_claude(),
            AppId::Codex => Self::default_codex(),
            AppId::Antigravity => Self::default_antigravity(),
            AppId::WorkBuddy => Self::default_workbuddy(),
        }
    }

    pub fn default_dsh_tako() -> Self {
        Self {
            mode: ModelFilterMode::All,
            enabled_ids: Vec::new(),
        }
    }

    pub fn default_claude() -> Self {
        Self {
            mode: ModelFilterMode::Recommended,
            enabled_ids: DEFAULT_CLAUDE_RECOMMENDED_MODELS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }

    pub fn default_codex() -> Self {
        Self {
            mode: ModelFilterMode::All,
            enabled_ids: DEFAULT_CODEX_RECOMMENDED_MODELS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }

    pub fn default_antigravity() -> Self {
        Self {
            mode: ModelFilterMode::All,
            enabled_ids: DEFAULT_ANTIGRAVITY_RECOMMENDED_MODELS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }

    pub fn default_workbuddy() -> Self {
        Self {
            mode: ModelFilterMode::Recommended,
            enabled_ids: DEFAULT_WORKBUDDY_RECOMMENDED_MODELS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }

    pub fn recommended_ids_for(app_id: AppId) -> &'static [&'static str] {
        match app_id {
            AppId::DshTako => &[],
            AppId::Claude => DEFAULT_CLAUDE_RECOMMENDED_MODELS,
            AppId::Codex => DEFAULT_CODEX_RECOMMENDED_MODELS,
            AppId::Antigravity => DEFAULT_ANTIGRAVITY_RECOMMENDED_MODELS,
            AppId::WorkBuddy => DEFAULT_WORKBUDDY_RECOMMENDED_MODELS,
        }
    }

    pub fn simple_mode_ids_for(app_id: AppId) -> &'static [&'static str] {
        match app_id {
            AppId::DshTako => &[],
            AppId::Claude => SIMPLE_MODE_CLAUDE_MODELS,
            AppId::Codex => SIMPLE_MODE_CODEX_MODELS,
            AppId::Antigravity => SIMPLE_MODE_ANTIGRAVITY_MODELS,
            AppId::WorkBuddy => SIMPLE_MODE_WORKBUDDY_MODELS,
        }
    }

    pub fn desktop_preset_slot(app_id: AppId) -> Option<&'static str> {
        match app_id {
            AppId::DshTako => None,
            AppId::Claude => Some("claude"),
            AppId::Codex => Some("codex"),
            AppId::Antigravity => Some("antigravity"),
            AppId::WorkBuddy => Some("workbuddy"),
        }
    }

    pub fn pinned_ids_with_presets(
        app_id: AppId,
        client_presets: Option<&serde_json::Value>,
    ) -> Vec<String> {
        if let (Some(slot), Some(presets)) = (Self::desktop_preset_slot(app_id), client_presets) {
            return extract_preset_string_list(presets, "desktop", slot, "pinned_models");
        }
        Vec::new()
    }

    pub fn recommended_ids_with_presets(
        app_id: AppId,
        client_presets: Option<&serde_json::Value>,
    ) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut push_unique = |items: Vec<String>| {
            for id in items {
                if seen.insert(id.to_ascii_lowercase()) {
                    out.push(id);
                }
            }
        };

        push_unique(Self::pinned_ids_with_presets(app_id, client_presets));
        if let (Some(slot), Some(presets)) = (Self::desktop_preset_slot(app_id), client_presets) {
            let list = extract_preset_string_list(presets, "desktop", slot, "recommended_models");
            if !list.is_empty() {
                push_unique(list);
                return out;
            }
        }
        push_unique(
            Self::recommended_ids_for(app_id)
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        );
        out
    }

    pub fn simple_mode_ids_with_presets(
        app_id: AppId,
        client_presets: Option<&serde_json::Value>,
    ) -> Vec<String> {
        let mut pinned_out = Vec::new();
        let mut seen = HashSet::new();
        for id in Self::pinned_ids_with_presets(app_id, client_presets) {
            if !crate::agy_proxy::is_non_chat_or_noise_model(&id, &[])
                && seen.insert(id.to_ascii_lowercase())
            {
                pinned_out.push(id);
            }
        }

        if let (Some(slot), Some(presets)) = (Self::desktop_preset_slot(app_id), client_presets) {
            // Prefer server-authoritative `recommended_models` so flagship + cost-effective
            // daily models (e.g. deepseek-v4.1-flash, glm-5.4, minimax-m4, kimi-k3.1-pro,
            // gemini-3.8-flash) can be tuned server-side without shipping a new client build.
            let recommended: Vec<String> =
                extract_preset_string_list(presets, "desktop", slot, "recommended_models")
                    .into_iter()
                    .filter(|id| !crate::agy_proxy::is_non_chat_or_noise_model(id, &[]))
                    .filter(|id| seen.insert(id.to_ascii_lowercase()))
                    .collect();
            if !recommended.is_empty() {
                let mut sorted_rec = recommended;
                sort_simple_ids_by_family(app_id, &mut sorted_rec);
                let mut combined = pinned_out;
                combined.extend(sorted_rec);
                return Self::collapse_codex_simple_series(app_id, combined);
            }

            let featured: Vec<String> =
                extract_preset_string_list(presets, "desktop", slot, "featured_models")
                    .into_iter()
                    .filter(|id| !crate::agy_proxy::is_non_chat_or_noise_model(id, &[]))
                    .filter(|id| seen.insert(id.to_ascii_lowercase()))
                    .collect();
            if !featured.is_empty() {
                let mut combined = pinned_out;
                combined.extend(featured);
                return Self::collapse_codex_simple_series(app_id, combined);
            }
        }

        let mut combined = pinned_out;
        for id in Self::simple_mode_ids_for(app_id) {
            if seen.insert(id.to_ascii_lowercase()) {
                combined.push((*id).to_string());
            }
        }
        Self::collapse_codex_simple_series(app_id, combined)
    }

    /// Codex simple mode shows one row per astra/sol/terra/luna series: the
    /// highest version present in the candidate list. Non-series ids (SWE,
    /// Claude, pinned extras) stay. An empty catalog falls back unchanged.
    fn collapse_codex_simple_series(app_id: AppId, ids: Vec<String>) -> Vec<String> {
        if app_id != AppId::Codex {
            return ids;
        }
        let latest = crate::agy_proxy::latest_codex_series_ids(ids.iter().map(String::as_str));
        if latest.is_empty() {
            return ids;
        }
        let latest_keys: HashSet<String> = latest.iter().map(|id| id.to_ascii_lowercase()).collect();
        let mut out = Vec::with_capacity(ids.len());
        let mut seen = HashSet::new();
        for id in latest {
            if seen.insert(id.to_ascii_lowercase()) {
                out.push(id);
            }
        }
        for id in ids {
            let key = id.to_ascii_lowercase();
            if latest_keys.contains(&key) {
                continue;
            }
            if crate::agy_proxy::codex_series_id(&id).is_some() {
                continue;
            }
            if seen.insert(key) {
                out.push(id);
            }
        }
        out
    }

    /// Simple Mode roster resolution with an optional cloud-catalog-derived roster.
    ///
    /// When the caller supplies a non-empty roster (built from the live `/api/catalog`
    /// model list + server `client_presets.desktop.<app>.recommended_models`, or the
    /// deterministic family fallback), it takes precedence so Simple Mode stays in
    /// sync with server flagship and cost-effective recommendations. When the roster
    /// is unavailable (offline, first launch), the preset/static fallback keeps the
    /// UI usable.
    pub fn simple_mode_ids_with_presets_and_roster(
        app_id: AppId,
        client_presets: Option<&serde_json::Value>,
        simple_roster: Option<&[String]>,
    ) -> Vec<String> {
        if let Some(roster) = simple_roster.filter(|ids| !ids.is_empty()) {
            return roster.to_vec();
        }
        Self::simple_mode_ids_with_presets(app_id, client_presets)
    }

    pub fn normalized(self) -> Self {
        let mut seen = HashSet::new();
        let mut enabled_ids = Vec::with_capacity(self.enabled_ids.len());
        for raw in self.enabled_ids {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let effective =
                if self.mode == ModelFilterMode::Recommended && trimmed.eq_ignore_ascii_case("swe-2")
                {
                    "swe-2-1"
                } else {
                    trimmed
                };
            let lower = effective.to_ascii_lowercase();
            if seen.insert(lower) {
                enabled_ids.push(effective.to_string());
            }
        }
        Self {
            mode: self.mode,
            enabled_ids,
        }
    }
}

/// Flagship + cost-effective tiers rendered in Simple Mode offline fallback,
/// ordered by product priority within each family.
pub const SIMPLE_GPT_TIERS: &[&str] = &["astra", "sol", "terra", "luna"];
pub const SIMPLE_CLAUDE_TIERS: &[&str] = &["opus", "sonnet", "haiku"];
pub const SIMPLE_GEMINI_TIERS: &[&str] = &["neon", "carbon", "hydrogen", "flash"];
pub const SIMPLE_DEEPSEEK_TIERS: &[&str] = &["flash"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SimpleModelFamily {
    Gpt,
    Claude,
    Gemini,
    DeepSeek,
}

fn simple_family_rank(app_id: AppId, id: &str) -> usize {
    let lower = id.trim().to_ascii_lowercase();
    let fam = if lower.starts_with("claude-") {
        Some(SimpleModelFamily::Claude)
    } else if lower.starts_with("gpt-")
        || lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
    {
        Some(SimpleModelFamily::Gpt)
    } else if lower.starts_with("gemini-") {
        Some(SimpleModelFamily::Gemini)
    } else {
        None
    };

    let order: &[SimpleModelFamily] = match app_id {
        AppId::Claude => &[
            SimpleModelFamily::Claude,
            SimpleModelFamily::Gpt,
            SimpleModelFamily::Gemini,
        ],
        AppId::Codex => &[
            SimpleModelFamily::Gpt,
            SimpleModelFamily::Claude,
            SimpleModelFamily::Gemini,
        ],
        AppId::WorkBuddy => &[
            SimpleModelFamily::Gemini,
            SimpleModelFamily::Gpt,
            SimpleModelFamily::Claude,
        ],
        AppId::Antigravity => &[SimpleModelFamily::Gemini, SimpleModelFamily::Claude],
        AppId::DshTako => &[],
    };

    match fam.and_then(|f| order.iter().position(|item| *item == f)) {
        Some(pos) => pos,
        None => order.len(),
    }
}

/// Stable-sorts Simple Mode model IDs into native-family-first order while
/// preserving server-provided relative ordering within each family and among
/// cost-effective/other models (`deepseek-*`, `glm-*`, `minimax-*`, `kimi-*`, etc.).
fn sort_simple_ids_by_family(app_id: AppId, ids: &mut [String]) {
    ids.sort_by_key(|id| simple_family_rank(app_id, id));
}

fn parse_two_part_version(raw: &str) -> Option<(u32, u32)> {
    let mut parts = raw.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = match parts.next() {
        Some(minor) => minor.parse::<u32>().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor))
}

/// Parses `gpt-<major>[.<minor>]-<tier>` (e.g. `gpt-6.3-astra`, `gpt-6-luna`).
fn parse_simple_gpt_id(id: &str) -> Option<(u32, u32, usize)> {
    let lower = id.trim().to_ascii_lowercase();
    let rest = lower.strip_prefix("gpt-")?;
    let (version, tier) = rest.split_once('-')?;
    if tier.contains('-') {
        return None;
    }
    let (major, minor) = parse_two_part_version(version)?;
    let tier_rank = SIMPLE_GPT_TIERS.iter().position(|t| *t == tier)?;
    Some((major, minor, tier_rank))
}

/// Parses `claude-<tier>-<major>[.<minor>]` (e.g. `claude-opus-5-5`), tolerating a
/// trailing `YYYYMMDD` snapshot suffix. `dated` lets the caller prefer the stable
/// alias when both `claude-haiku-4-5` and `claude-haiku-4-5-20251001` are listed.
fn parse_simple_claude_id(id: &str) -> Option<(u32, u32, usize, bool)> {
    let lower = id.trim().to_ascii_lowercase();
    let lower = lower.strip_suffix("[1m]").unwrap_or(&lower);
    let rest = lower.strip_prefix("claude-")?;
    let mut segs: Vec<&str> = rest.split('-').collect();
    let mut dated = false;
    if segs.len() >= 3 {
        if let Some(last) = segs.last() {
            if last.len() == 8 && last.chars().all(|c| c.is_ascii_digit()) {
                dated = true;
                segs.pop();
            }
        }
    }
    if segs.len() < 2 || segs.len() > 3 {
        return None;
    }
    let tier_rank = SIMPLE_CLAUDE_TIERS.iter().position(|t| *t == segs[0])?;
    let (major, minor) = if segs.len() == 2 {
        parse_two_part_version(segs[1])?
    } else {
        (
            segs[1].parse::<u32>().ok()?,
            segs[2].parse::<u32>().ok()?,
        )
    };
    Some((major, minor, tier_rank, dated))
}

/// Parses `gemini-<major>[.<minor>]-<tier>` or `gemini-<major>-<minor>-<tier>`
/// (e.g. `gemini-4-neon`, `gemini-4.5-neon`, `gemini-4-5-carbon`, `gemini-3.8-flash`).
pub(crate) fn parse_simple_gemini_id(id: &str) -> Option<(u32, u32, usize)> {
    let lower = id.trim().to_ascii_lowercase();
    let rest = lower.strip_prefix("gemini-")?;
    let segs: Vec<&str> = rest.split('-').collect();
    if segs.len() < 2 || segs.len() > 3 {
        return None;
    }
    let tier_rank = SIMPLE_GEMINI_TIERS
        .iter()
        .position(|t| *t == segs[segs.len() - 1])?;
    let (major, minor) = if segs.len() == 2 {
        parse_two_part_version(segs[0])?
    } else {
        (
            segs[0].parse::<u32>().ok()?,
            segs[1].parse::<u32>().ok()?,
        )
    };
    Some((major, minor, tier_rank))
}

/// Parses `deepseek-v<major>[.<minor>]-<tier>` (e.g. `deepseek-v4.1-flash`),
/// tolerating trailing `-MMDD` or `-YYYYMMDD` dated snapshot suffixes so the
/// stable floating alias wins over locked snapshot variants.
fn parse_simple_deepseek_id(id: &str) -> Option<(u32, u32, usize, bool)> {
    let lower = id.trim().to_ascii_lowercase();
    let rest = lower.strip_prefix("deepseek-")?;
    let mut segs: Vec<&str> = rest.split('-').collect();
    let mut dated = false;
    if segs.len() == 3 {
        let last = segs[2];
        let is_yyyymmdd = last.len() == 8 && last.chars().all(|c| c.is_ascii_digit());
        let is_mmdd = last.len() == 4
            && last.chars().all(|c| c.is_ascii_digit())
            && last[..2]
                .parse::<u32>()
                .is_ok_and(|mm| (1..=12).contains(&mm))
            && last[2..]
                .parse::<u32>()
                .is_ok_and(|dd| (1..=31).contains(&dd));
        if is_yyyymmdd || is_mmdd {
            dated = true;
            segs.pop();
        }
    }
    if segs.len() != 2 {
        return None;
    }
    let ver_raw = segs[0].strip_prefix('v')?;
    let (major, minor) = parse_two_part_version(ver_raw)?;
    let tier_rank = SIMPLE_DEEPSEEK_TIERS.iter().position(|t| *t == segs[1])?;
    Some((major, minor, tier_rank, dated))
}

fn prefer_simple_candidate(
    current: &Option<(u32, u32, bool, String)>,
    major: u32,
    minor: u32,
    dated: bool,
    id: &str,
) -> Option<(u32, u32, bool, String)> {
    let candidate = (major, minor, dated, id.to_ascii_lowercase());
    match current {
        None => Some(candidate),
        Some(existing) => {
            let better_version = (major, minor) > (existing.0, existing.1);
            let same_version = (major, minor) == (existing.0, existing.1);
            // Stable aliases beat dated snapshots; otherwise keep the shorter,
            // lexicographically smaller id for deterministic output.
            let better_alias = same_version && existing.2 && !dated;
            let better_id = same_version
                && existing.2 == dated
                && (candidate.3.len(), &candidate.3) < (existing.3.len(), &existing.3);
            if better_version || better_alias || better_id {
                Some(candidate)
            } else {
                None
            }
        }
    }
}

/// Ensures Claude Desktop's recommended/simple roster always retains a Haiku tier
/// model when one is available. Claude Desktop 3p resets `ANTHROPIC_DEFAULT_HAIKU_MODEL`
/// to `""` and enforces `availableModelsMatch: "exact"` from `inferenceModels`, so
/// omitting Haiku causes `model: "haiku"` / Explore subagents to silently fall back
/// to the main session model (e.g. Opus).
fn ensure_claude_haiku_in_ids(
    app_id: AppId,
    ids: &mut Vec<String>,
    available_ids: Option<&HashSet<String>>,
) {
    if app_id != AppId::Claude {
        return;
    }
    let has_haiku = ids
        .iter()
        .any(|id| id.trim().to_ascii_lowercase().starts_with("claude-haiku-"));
    if has_haiku {
        return;
    }
    let haiku_id = match available_ids {
        Some(avail) => {
            let haiku_rank = SIMPLE_CLAUDE_TIERS
                .iter()
                .position(|t| *t == "haiku")
                .unwrap_or(2);
            let mut best: Option<(u32, u32, bool, String)> = None;
            for raw in avail {
                let lower = raw.trim().to_ascii_lowercase();
                if let Some((major, minor, rank, dated)) = parse_simple_claude_id(&lower) {
                    if rank == haiku_rank {
                        if let Some(next) =
                            prefer_simple_candidate(&best, major, minor, dated, &lower)
                        {
                            best = Some(next);
                        }
                    }
                }
            }
            match best {
                Some((_, _, _, id)) => id,
                None => return,
            }
        }
        None => DEFAULT_CLAUDE_HAIKU_MODEL.to_string(),
    };
    let insert_pos = ids
        .iter()
        .rposition(|id| id.trim().to_ascii_lowercase().starts_with("claude-"))
        .map(|idx| idx + 1)
        .unwrap_or(0);
    ids.insert(insert_pos, haiku_id);
}

/// Derives the Simple Mode roster from the live catalog + server `client_presets`.
///
/// Priority order:
/// 1. Server `client_presets.desktop.<app>.recommended_models` (with optional
///    `pinned_models` ahead), intersected with `available_ids` (which already
///    excludes non-chat/noise and client-incompatible models), stably ordered
///    native-family-first while preserving server ordering among cost-effective
///    models (`deepseek-v4.1-flash`, `glm-5.4`, `minimax-m4`, `kimi-k3.1-pro`,
///    `gemini-3.8-flash`, `swe-2-1`, etc.) and collapsing older Codex GPT series.
/// 2. Deterministic family fallback ([`derive_latest_simple_roster`]) when
///    server `recommended_models` is absent or has no overlap with `available_ids`.
pub fn derive_simple_roster_with_presets(
    app_id: AppId,
    available_ids: &HashSet<String>,
    client_presets: Option<&serde_json::Value>,
) -> Vec<String> {
    if app_id == AppId::DshTako || available_ids.is_empty() {
        return Vec::new();
    }

    if let (Some(slot), Some(presets)) = (
        ClientModelFilter::desktop_preset_slot(app_id),
        client_presets,
    ) {
        let recommended_raw =
            extract_preset_string_list(presets, "desktop", slot, "recommended_models");
        if !recommended_raw.is_empty() {
            let mut seen = HashSet::new();
            let mut pinned_kept = Vec::new();
            for id in ClientModelFilter::pinned_ids_with_presets(app_id, Some(presets)) {
                let lower = id.trim().to_ascii_lowercase();
                if available_ids.contains(&lower) && seen.insert(lower.clone()) {
                    pinned_kept.push(lower);
                }
            }
            let mut rec_kept = Vec::new();
            for id in recommended_raw {
                let lower = id.trim().to_ascii_lowercase();
                if available_ids.contains(&lower) && seen.insert(lower.clone()) {
                    rec_kept.push(lower);
                }
            }
            if !pinned_kept.is_empty() || !rec_kept.is_empty() {
                sort_simple_ids_by_family(app_id, &mut rec_kept);
                let mut combined = pinned_kept;
                combined.extend(rec_kept);
                ensure_claude_haiku_in_ids(app_id, &mut combined, Some(available_ids));
                return ClientModelFilter::collapse_codex_simple_series(app_id, combined);
            }
        }
    }

    derive_latest_simple_roster(app_id, available_ids)
}

/// Derives the deterministic Simple Mode fallback roster from the live catalog
/// when server `client_presets.<app>.recommended_models` is absent: latest
/// flagship + cost-effective daily tiers (including Gemini Flash and DeepSeek
/// latest Flash), native family first.
///
/// `available_ids` must already be filtered to chat-capable models that the
/// target client can actually reach.
pub fn derive_latest_simple_roster(
    app_id: AppId,
    available_ids: &HashSet<String>,
) -> Vec<String> {
    let family_order: &[SimpleModelFamily] = match app_id {
        AppId::Claude => &[
            SimpleModelFamily::Claude,
            SimpleModelFamily::Gpt,
            SimpleModelFamily::Gemini,
            SimpleModelFamily::DeepSeek,
        ],
        AppId::Codex => &[
            SimpleModelFamily::Gpt,
            SimpleModelFamily::Claude,
            SimpleModelFamily::Gemini,
            SimpleModelFamily::DeepSeek,
        ],
        AppId::WorkBuddy => &[
            SimpleModelFamily::Gemini,
            SimpleModelFamily::Gpt,
            SimpleModelFamily::Claude,
            SimpleModelFamily::DeepSeek,
        ],
        AppId::Antigravity => &[SimpleModelFamily::Gemini, SimpleModelFamily::Claude],
        AppId::DshTako => return Vec::new(),
    };

    let mut gpt: Vec<Option<(u32, u32, bool, String)>> =
        vec![None; SIMPLE_GPT_TIERS.len()];
    let mut claude: Vec<Option<(u32, u32, bool, String)>> =
        vec![None; SIMPLE_CLAUDE_TIERS.len()];
    let mut gemini: Vec<Option<(u32, u32, bool, String)>> =
        vec![None; SIMPLE_GEMINI_TIERS.len()];
    let mut deepseek: Vec<Option<(u32, u32, bool, String)>> =
        vec![None; SIMPLE_DEEPSEEK_TIERS.len()];

    for raw in available_ids {
        let lower = raw.trim().to_ascii_lowercase();
        if lower.is_empty() {
            continue;
        }
        if let Some((major, minor, rank)) = parse_simple_gpt_id(&lower) {
            if let Some(next) =
                prefer_simple_candidate(&gpt[rank], major, minor, false, &lower)
            {
                gpt[rank] = Some(next);
            }
        }
        if let Some((major, minor, rank, dated)) = parse_simple_claude_id(&lower) {
            if let Some(next) =
                prefer_simple_candidate(&claude[rank], major, minor, dated, &lower)
            {
                claude[rank] = Some(next);
            }
        }
        if let Some((major, minor, rank)) = parse_simple_gemini_id(&lower) {
            if let Some(next) =
                prefer_simple_candidate(&gemini[rank], major, minor, false, &lower)
            {
                gemini[rank] = Some(next);
            }
        }
        if let Some((major, minor, rank, dated)) = parse_simple_deepseek_id(&lower) {
            if let Some(next) =
                prefer_simple_candidate(&deepseek[rank], major, minor, dated, &lower)
            {
                deepseek[rank] = Some(next);
            }
        }
    }

    let mut out = Vec::with_capacity(
        SIMPLE_GPT_TIERS.len()
            + SIMPLE_CLAUDE_TIERS.len()
            + SIMPLE_GEMINI_TIERS.len()
            + SIMPLE_DEEPSEEK_TIERS.len(),
    );
    for family in family_order {
        let buckets: &[Option<(u32, u32, bool, String)>] = match family {
            SimpleModelFamily::Gpt => &gpt,
            SimpleModelFamily::Claude => &claude,
            SimpleModelFamily::Gemini => &gemini,
            SimpleModelFamily::DeepSeek => &deepseek,
        };
        for candidate in buckets.iter().flatten() {
            if !out.iter().any(|id: &String| id.eq_ignore_ascii_case(&candidate.3)) {
                out.push(candidate.3.clone());
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelFiltersConfig {
    #[serde(default = "ClientModelFilter::default_dsh_tako")]
    pub dsh_tako: ClientModelFilter,
    #[serde(default = "ClientModelFilter::default_claude")]
    pub claude: ClientModelFilter,
    #[serde(default = "ClientModelFilter::default_codex")]
    pub codex: ClientModelFilter,
    #[serde(default = "ClientModelFilter::default_antigravity")]
    pub antigravity: ClientModelFilter,
    #[serde(default = "ClientModelFilter::default_workbuddy")]
    pub workbuddy: ClientModelFilter,
}

impl Default for ModelFiltersConfig {
    fn default() -> Self {
        Self {
            dsh_tako: ClientModelFilter::default_dsh_tako(),
            claude: ClientModelFilter::default_claude(),
            codex: ClientModelFilter::default_codex(),
            antigravity: ClientModelFilter::default_antigravity(),
            workbuddy: ClientModelFilter::default_workbuddy(),
        }
    }
}

impl ModelFiltersConfig {
    pub fn for_app(&self, app_id: AppId) -> &ClientModelFilter {
        match app_id {
            AppId::DshTako => &self.dsh_tako,
            AppId::Claude => &self.claude,
            AppId::Codex => &self.codex,
            AppId::Antigravity => &self.antigravity,
            AppId::WorkBuddy => &self.workbuddy,
        }
    }

    pub fn for_app_mut(&mut self, app_id: AppId) -> &mut ClientModelFilter {
        match app_id {
            AppId::DshTako => &mut self.dsh_tako,
            AppId::Claude => &mut self.claude,
            AppId::Codex => &mut self.codex,
            AppId::Antigravity => &mut self.antigravity,
            AppId::WorkBuddy => &mut self.workbuddy,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UiDensity {
    #[default]
    Compact,
    Comfortable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeWorkspaceMode {
    /// Default: `desktopHome: "off"` (Code / Agent only, avoiding the file-restricted Chat tab).
    #[default]
    AgentOnly,
    /// Full desktop home (`desktopHome: "standard"`): exposes Chat, Cowork, and Code tabs.
    Full,
}

impl ClaudeWorkspaceMode {
    pub fn desktop_home_value(self) -> &'static str {
        match self {
            Self::AgentOnly => "off",
            Self::Full => "standard",
        }
    }
}

/// Workbench presentation mode (`simple` = 2x2 client quick launch, `developer` = full workbench).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UiMode {
    #[default]
    Simple,
    Developer,
}

/// Active view mode for the homepage multi-entry workbench.
/// Legacy `"all"` values deserialize directly into `Desktop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HomeEntryView {
    #[default]
    #[serde(alias = "all")]
    Desktop,
    Cli,
    Ide,
}

/// User-selectable default permission mode for Claude Code sessions
/// (Desktop Code sessions via the 3p deployment profile and CLI sessions via
/// `~/.claude/settings.json` → `permissions.defaultMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ClaudePermissionMode {
    /// Auto-approve file edits (`acceptEdits`); Tako default before the all-allow default release.
    #[serde(rename = "acceptEdits")]
    AcceptEdits,
    /// Official ask-every-time behavior (`default`).
    #[serde(rename = "default")]
    Standard,
    /// Sessions start in Plan mode (`plan`).
    #[serde(rename = "plan")]
    Plan,
    /// Sessions start in Bypass Permissions mode (`bypassPermissions`) — Tako default
    /// since the all-allow default release: every operation (including command execution and file edits) runs
    /// without per-item confirmation.
    #[default]
    #[serde(rename = "bypassPermissions")]
    BypassPermissions,
    /// Never manage the default permission mode: keep whatever the user configured
    /// locally and leave any existing `defaultMode` untouched.
    #[serde(rename = "follow_local")]
    FollowLocal,
}

impl ClaudePermissionMode {
    /// Wire value written into the Claude 3p deployment profile
    /// (`codeDefaultPermissionMode`) and `~/.claude/settings.json`
    /// (`permissions.defaultMode`). `None` for `FollowLocal`, which strips the
    /// key instead of writing it.
    pub fn settings_value(self) -> Option<&'static str> {
        match self {
            Self::AcceptEdits => Some("acceptEdits"),
            Self::Standard => Some("default"),
            Self::Plan => Some("plan"),
            Self::BypassPermissions => Some("bypassPermissions"),
            Self::FollowLocal => None,
        }
    }
}

/// Per-CLI persisted preferences (default model, mode, reasoning effort, skip-permissions flag).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliToolPref {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<AppMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default)]
    pub skip_permissions: bool,
}

/// Top-level entry groups that can be reordered on the homepage when `HomeEntryView::All` is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HomeEntryGroup {
    Desktop,
    Cli,
    Ide,
}

impl HomeEntryGroup {
    pub fn default_order() -> Vec<Self> {
        vec![Self::Desktop, Self::Cli, Self::Ide]
    }
}

/// Supported VS Code-family IDE editors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IdeEditorId {
    TraeCn,
    Vscode,
    VscodeInsiders,
    Cursor,
    Windsurf,
}

impl IdeEditorId {
    pub fn all() -> &'static [Self] {
        &[
            Self::TraeCn,
            Self::Vscode,
            Self::Cursor,
            Self::Windsurf,
            Self::VscodeInsiders,
        ]
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TraeCn => "trae-cn",
            Self::Vscode => "vscode",
            Self::VscodeInsiders => "vscode-insiders",
            Self::Cursor => "cursor",
            Self::Windsurf => "windsurf",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::TraeCn => "Trae CN",
            Self::Vscode => "VS Code",
            Self::VscodeInsiders => "VS Code Insiders",
            Self::Cursor => "Cursor",
            Self::Windsurf => "Windsurf",
        }
    }
}

/// Network proxy routing mode for Tako Switch API calls and local gateway upstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProxyMode {
    /// Smart routing: probes direct vs system proxy and picks the healthy faster route
    /// with smooth fallback on transport failure.
    #[default]
    Auto,
    /// Always bypass system proxy and connect directly to Tako gateway.
    Direct,
    /// Always follow OS system proxy / proxy environment variables.
    System,
}

impl ProxyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Direct => "direct",
            Self::System => "system",
        }
    }

    pub fn compat_bypass_system_proxy(self) -> bool {
        !matches!(self, Self::System)
    }
}

/// Supported AI IDE extensions managed by Tako Switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IdePluginId {
    ClaudeCode,
    Codex,
    Antigravity,
}

impl IdePluginId {
    pub fn all() -> &'static [Self] {
        &[Self::ClaudeCode, Self::Codex, Self::Antigravity]
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
        }
    }

    pub fn extension_id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "anthropic.claude-code",
            Self::Codex => "openai.chatgpt",
            Self::Antigravity => "Google.google-antigravity",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
        }
    }
}

pub fn default_desktop_app_order() -> Vec<AppId> {
    vec![
        AppId::Claude,
        AppId::Codex,
        AppId::Antigravity,
        AppId::WorkBuddy,
        AppId::DshTako,
    ]
}

fn default_home_entry_order() -> Vec<HomeEntryGroup> {
    HomeEntryGroup::default_order()
}

/// Software manifest release channel (`stable` default, or `canary` for post-smoke pre-release testing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseChannel {
    #[default]
    Stable,
    Canary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchState {
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_hub_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agy_api_key: Option<String>,
    pub manifest_url: String,
    pub fallback_manifest_url: String,
    #[serde(default)]
    pub release_channel: ReleaseChannel,
    pub auto_check_updates: bool,
    #[serde(default)]
    pub codex_preserve_official_auth: bool,
    /// Open Codex Desktop directly into the pure Codex home view (`[desktop].conversationDetailMode = "STEPS_COMMANDS"`).
    /// Defaults to false so existing desktop startup behavior is unchanged unless opted in.
    #[serde(default)]
    pub codex_default_pure_view: bool,
    #[serde(default = "default_gateway_display_name")]
    pub gateway_display_name: String,
    #[serde(default = "default_gateway_display_subtitle")]
    pub gateway_display_subtitle: String,
    #[serde(default = "default_true")]
    pub prefer_chinese_ui: bool,
    /// Antigravity progress-feedback preset (`~/.gemini/GEMINI.md` managed block).
    /// Default-on: the client otherwise works through a task without reporting back.
    #[serde(default = "default_true")]
    pub agy_feedback_preset: bool,
    #[serde(default = "default_true")]
    pub show_tray_balance: bool,
    #[serde(default = "default_true")]
    pub bypass_system_proxy: bool,
    /// Three-state connection mode (`auto` | `direct` | `system`).
    /// Kept synchronized with legacy `bypass_system_proxy` (`system` <=> `false`).
    #[serde(default)]
    pub proxy_mode: ProxyMode,
    #[serde(default = "default_true")]
    pub telemetry_enabled: bool,
    /// Launch Tako Switch automatically when the user logs in.
    /// Default-on per product spec (Issue #17); reconciled against the OS-level
    /// registration at every GUI startup and on every settings toggle.
    #[serde(default = "default_true")]
    pub auto_launch_at_login: bool,
    #[serde(default)]
    pub ui_density: UiDensity,
    #[serde(default)]
    pub theme_pref: ThemePref,
    #[serde(default)]
    pub mcp: McpToolsConfig,
    #[serde(default)]
    pub model_filters: ModelFiltersConfig,
    /// Apps where the user explicitly chose Official / Standalone mode.
    /// When logged into Tako, apps absent from this list default to Tako intent
    /// and lazily switch to Tako right before launch/restart so active sessions are never disrupted.
    #[serde(default)]
    pub explicit_official_apps: Vec<AppId>,
    /// Apps hidden from the home overview and tray menu by the user.
    /// Empty by default so all tools are shown unless explicitly hidden in settings.
    #[serde(default)]
    pub hidden_apps: Vec<AppId>,
    /// Optional preferred default model ID for WorkBuddy (raw ID without `custom-local:` prefix).
    /// When None, automatically selects the first enabled Tako model in WorkBuddy's new-task selector.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workbuddy_default_model: Option<String>,
    /// Claude Desktop workspace surface mode in Tako 3p profile.
    /// Defaults to `AgentOnly` (`desktopHome: "off"`) so users land straight in Agent/Code mode.
    #[serde(default)]
    pub claude_workspace_mode: ClaudeWorkspaceMode,
    /// User-selectable default permission mode for Claude Code sessions (Desktop + CLI).
    /// Defaults to `BypassPermissions` since the all-allow default release; `FollowLocal` never touches
    /// the user's own `defaultMode` configuration.
    #[serde(default)]
    pub claude_permission_mode: ClaudePermissionMode,
    /// One-shot upgrade marker: existing installs whose persisted preference is exactly
    /// the legacy default `acceptEdits` are migrated once to `bypassPermissions` (the new
    /// Tako default). Users who picked any other mode — or follow_local — are untouched.
    #[serde(default)]
    pub claude_permission_mode_bypass_upgraded: bool,
    /// Hide the homepage "Usage & Invite" banner card when set to true.
    #[serde(default)]
    pub hide_growth_card: bool,
    /// Active homepage multi-entry view mode (`desktop` | `cli` | `ide`).
    #[serde(default)]
    pub home_entry_view: HomeEntryView,
    /// Order of homepage entry groups (kept for backward compatibility).
    #[serde(default = "default_home_entry_order")]
    pub home_entry_order: Vec<HomeEntryGroup>,
    /// Custom display order for desktop clients (empty = default canonical order).
    #[serde(default)]
    pub desktop_app_order: Vec<AppId>,
    /// Custom display order for IDE plugins (empty = default canonical order).
    #[serde(default)]
    pub ide_plugin_order: Vec<IdePluginId>,
    /// Last actively selected IDE editor (`trae-cn` | `vscode` | `cursor` | `windsurf` | `vscode-insiders`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_ide_editor: Option<IdeEditorId>,
    /// Workbench UI mode (`simple` | `developer`).
    #[serde(default)]
    pub ui_mode: UiMode,
    /// Whether the user has completed the initial Simple vs Developer mode chooser.
    #[serde(default)]
    pub ui_mode_selected: bool,
    /// Preferred local terminal identifier for one-click CLI launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_terminal: Option<String>,
    /// Default working directory used when launching CLI tools in a terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_work_dir: Option<String>,
    /// Per-CLI persisted preferences keyed by CliToolId kebab-case string.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cli_tool_prefs: BTreeMap<String, CliToolPref>,
    /// Server-pinned desktop models that the user explicitly unchecked, keyed by desktop slot
    /// (`claude` | `codex` | `antigravity` | `workbuddy`), so user removals are respected.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dismissed_pinned_models: BTreeMap<String, Vec<String>>,
    /// Tako in-app announcements the user has already acknowledged locally
    /// (`GET /api/status` → `data.announcements[].id`). Used to suppress the
    /// startup popup, the top banner, and the header unread badge.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read_announcement_ids: Vec<String>,
    /// Optional user-configured maximum context window (in tokens, range 32K–1M).
    /// `None` means automatic (follow server recommended default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub series_overrides: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_overrides: BTreeMap<String, u64>,
    /// Optional user-preferred loopback port for the local Tako gateway.
    /// When unset (default), the gateway prefers 18419 and automatically falls back
    /// to the next free loopback port if another local process occupies it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway_port: Option<u16>,
}

impl SwitchState {
    pub fn default_for(paths: &AppPaths) -> Self {
        Self {
            base_url: DEFAULT_TAKO_BASE_URL.to_string(),
            remote_hub_url: None,
            agy_api_key: None,
            manifest_url: DEFAULT_MANIFEST_URL.to_string(),
            fallback_manifest_url: DEFAULT_FALLBACK_MANIFEST_URL.to_string(),
            release_channel: ReleaseChannel::Stable,
            auto_check_updates: true,
            codex_preserve_official_auth: false,
            codex_default_pure_view: false,
            gateway_display_name: DEFAULT_GATEWAY_DISPLAY_NAME.to_string(),
            gateway_display_subtitle: DEFAULT_GATEWAY_DISPLAY_SUBTITLE.to_string(),
            prefer_chinese_ui: true,
            agy_feedback_preset: true,
            show_tray_balance: true,
            bypass_system_proxy: true,
            proxy_mode: ProxyMode::Auto,
            telemetry_enabled: true,
            auto_launch_at_login: true,
            ui_density: UiDensity::Compact,
            theme_pref: ThemePref::System,
            mcp: McpToolsConfig::with_default_dir(paths),
            model_filters: ModelFiltersConfig::default(),
            explicit_official_apps: Vec::new(),
            hidden_apps: Vec::new(),
            workbuddy_default_model: None,
            claude_workspace_mode: ClaudeWorkspaceMode::AgentOnly,
            claude_permission_mode: ClaudePermissionMode::BypassPermissions,
            claude_permission_mode_bypass_upgraded: true,
            hide_growth_card: false,
            home_entry_view: HomeEntryView::Desktop,
            home_entry_order: HomeEntryGroup::default_order(),
            desktop_app_order: Vec::new(),
            ide_plugin_order: Vec::new(),
            selected_ide_editor: None,
            ui_mode: UiMode::Simple,
            ui_mode_selected: true,
            preferred_terminal: None,
            cli_work_dir: None,
            cli_tool_prefs: BTreeMap::new(),
            dismissed_pinned_models: BTreeMap::new(),
            read_announcement_ids: Vec::new(),
            max_context_window: None,
            series_overrides: BTreeMap::new(),
            model_overrides: BTreeMap::new(),
            gateway_port: None,
        }
    }

    pub fn normalize_layout_preferences(&mut self) {
        let mut entry_order = Vec::with_capacity(HomeEntryGroup::default_order().len());
        for &g in &self.home_entry_order {
            if !entry_order.contains(&g) {
                entry_order.push(g);
            }
        }
        for g in HomeEntryGroup::default_order() {
            if !entry_order.contains(&g) {
                entry_order.push(g);
            }
        }
        self.home_entry_order = entry_order;

        if !self.desktop_app_order.is_empty() {
            let mut deduped = Vec::with_capacity(default_desktop_app_order().len());
            for &id in &self.desktop_app_order {
                if !deduped.contains(&id) {
                    deduped.push(id);
                }
            }
            for id in default_desktop_app_order() {
                if !deduped.contains(&id) {
                    deduped.push(id);
                }
            }
            self.desktop_app_order = deduped;
        }

        if !self.ide_plugin_order.is_empty() {
            let mut deduped = Vec::with_capacity(IdePluginId::all().len());
            for &id in &self.ide_plugin_order {
                if !deduped.contains(&id) {
                    deduped.push(id);
                }
            }
            for &id in IdePluginId::all() {
                if !deduped.contains(&id) {
                    deduped.push(id);
                }
            }
            self.ide_plugin_order = deduped;
        }
    }

    pub fn is_app_hidden(&self, app_id: AppId) -> bool {
        self.hidden_apps.contains(&app_id)
    }

    /// Returns the effective model filter for a desktop client without mutating
    /// persisted Developer Mode `model_filters`. In Simple Mode, each client receives
    /// its curated default models; switching back to Developer Mode restores the
    /// user's saved `model_filters` automatically.
    pub fn effective_model_filter_for(&self, app_id: AppId) -> ClientModelFilter {
        self.effective_model_filter_with_presets(app_id, None)
    }

    pub fn effective_model_filter_for_paths(
        &self,
        paths: &AppPaths,
        app_id: AppId,
    ) -> ClientModelFilter {
        let cred_tag = if app_id == AppId::Antigravity {
            self.agy_api_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| read_main_api_key(paths))
        } else {
            read_main_api_key(paths)
        }
        .as_deref()
        .map(catalog_credential_tag);
        let presets = read_persisted_client_presets(
            paths,
            &self.normalized_base_url(),
            cred_tag.as_deref(),
        );
        // Adapters apply modes without network I/O; reuse the persisted cloud
        // catalog so Simple Mode still resolves the latest flagship roster.
        let roster = if self.ui_mode == UiMode::Simple {
            read_any_persisted_catalog_body(
                paths,
                &self.normalized_base_url(),
                cred_tag.as_deref(),
            )
            .map(|body| crate::agy_proxy::simple_mode_roster_from_catalog_body(app_id, &body))
        } else {
            None
        };
        self.effective_model_filter_with_catalog(app_id, presets.as_ref(), roster.as_deref())
    }

    /// Resolves the runtime model selection filter for a desktop client, merging
    /// server-delivered `ClientModelPresets` (`featured_models`, `recommended_models`,
    /// and `pinned_models`) while honoring any pinned models the user explicitly dismissed.
    pub fn effective_model_filter_with_presets(
        &self,
        app_id: AppId,
        client_presets: Option<&serde_json::Value>,
    ) -> ClientModelFilter {
        self.effective_model_filter_with_catalog(app_id, client_presets, None)
    }

    /// Same as [`Self::effective_model_filter_with_presets`], but Simple Mode uses
    /// the deterministic cloud-catalog roster when one is available so only the
    /// latest flagship per family/tier is shown.
    pub fn effective_model_filter_with_catalog(
        &self,
        app_id: AppId,
        client_presets: Option<&serde_json::Value>,
        simple_roster: Option<&[String]>,
    ) -> ClientModelFilter {
        let dismissed_set: HashSet<String> = ClientModelFilter::desktop_preset_slot(app_id)
            .and_then(|slot| self.dismissed_pinned_models.get(slot))
            .map(|list| list.iter().map(|s| s.trim().to_ascii_lowercase()).collect())
            .unwrap_or_default();

        if self.ui_mode == UiMode::Simple {
            let ids: Vec<String> = ClientModelFilter::simple_mode_ids_with_presets_and_roster(
                app_id,
                client_presets,
                simple_roster,
            )
            .into_iter()
            .filter(|id| !dismissed_set.contains(&id.to_ascii_lowercase()))
            .collect();
            if !ids.is_empty() {
                return ClientModelFilter {
                    mode: ModelFilterMode::Custom,
                    enabled_ids: ids,
                };
            }
        }

        let saved = self.model_filters.for_app(app_id);
        match saved.mode {
            ModelFilterMode::All => saved.clone(),
            ModelFilterMode::Recommended => {
                if client_presets.is_some() {
                    let ids: Vec<String> =
                        ClientModelFilter::recommended_ids_with_presets(app_id, client_presets)
                            .into_iter()
                            .filter(|id| !dismissed_set.contains(&id.to_ascii_lowercase()))
                            .collect();
                    if !ids.is_empty() {
                        return ClientModelFilter {
                            mode: ModelFilterMode::Custom,
                            enabled_ids: ids,
                        };
                    }
                }
                saved.clone()
            }
            ModelFilterMode::Custom => {
                let pinned = ClientModelFilter::pinned_ids_with_presets(app_id, client_presets);
                if pinned.is_empty() {
                    return saved.clone();
                }
                let mut seen: HashSet<String> = saved
                    .enabled_ids
                    .iter()
                    .map(|s| s.trim().to_ascii_lowercase())
                    .collect();
                let mut merged = Vec::with_capacity(pinned.len() + saved.enabled_ids.len());
                for pin in pinned {
                    let lower = pin.to_ascii_lowercase();
                    if !dismissed_set.contains(&lower) && seen.insert(lower) {
                        merged.push(pin);
                    }
                }
                merged.extend(saved.enabled_ids.iter().cloned());
                ClientModelFilter {
                    mode: ModelFilterMode::Custom,
                    enabled_ids: merged,
                }
            }
        }
    }

    pub fn record_pinned_dismissals_on_custom_save(
        &mut self,
        app_id: AppId,
        submitted: &ClientModelFilter,
        client_presets: Option<&serde_json::Value>,
    ) {
        let Some(slot) = ClientModelFilter::desktop_preset_slot(app_id) else {
            return;
        };
        if submitted.mode == ModelFilterMode::All {
            self.dismissed_pinned_models.remove(slot);
            return;
        }
        let pinned = ClientModelFilter::pinned_ids_with_presets(app_id, client_presets);
        if pinned.is_empty() {
            return;
        }
        let active_ids: HashSet<String> = if submitted.mode == ModelFilterMode::Recommended {
            ClientModelFilter::recommended_ids_with_presets(app_id, client_presets)
                .into_iter()
                .map(|s| s.to_ascii_lowercase())
                .collect()
        } else {
            submitted
                .enabled_ids
                .iter()
                .map(|s| s.trim().to_ascii_lowercase())
                .collect()
        };
        let mut dismissed: Vec<String> = self
            .dismissed_pinned_models
            .get(slot)
            .cloned()
            .unwrap_or_default();
        for pin in pinned {
            let lower = pin.to_ascii_lowercase();
            if active_ids.contains(&lower) {
                dismissed.retain(|d| !d.eq_ignore_ascii_case(&pin));
            } else if !dismissed.iter().any(|d| d.eq_ignore_ascii_case(&pin)) {
                dismissed.push(pin);
            }
        }
        if dismissed.is_empty() {
            self.dismissed_pinned_models.remove(slot);
        } else {
            self.dismissed_pinned_models.insert(slot.to_string(), dismissed);
        }
    }

    pub fn normalize_hidden_apps(&mut self) {
        let mut deduped = Vec::with_capacity(self.hidden_apps.len());
        for &id in &self.hidden_apps {
            if !deduped.contains(&id) {
                deduped.push(id);
            }
        }
        // Never allow every desktop client to disappear simultaneously.
        if AppId::all().iter().all(|id| deduped.contains(id)) {
            deduped.clear();
        }
        self.hidden_apps = deduped;
    }

    pub fn is_explicit_official(&self, app_id: AppId) -> bool {
        self.explicit_official_apps.contains(&app_id)
    }

    pub fn set_explicit_official(&mut self, app_id: AppId, official: bool) {
        if official {
            if !self.explicit_official_apps.contains(&app_id) {
                self.explicit_official_apps.push(app_id);
            }
        } else {
            self.explicit_official_apps.retain(|id| *id != app_id);
        }
    }

    pub fn normalized_base_url(&self) -> String {
        let trimmed = self.base_url.trim().trim_end_matches('/');
        if let Some(stripped) = trimmed.strip_suffix("/v1") {
            stripped.to_string()
        } else if trimmed.is_empty() {
            DEFAULT_TAKO_BASE_URL.to_string()
        } else {
            trimmed.to_string()
        }
    }

    pub fn normalized_remote_hub_url(&self) -> String {
        let env_val = std::env::var("TAKO_HUB_URL").ok();
        self.normalized_remote_hub_url_with_env(env_val.as_deref())
    }

    pub(crate) fn normalized_remote_hub_url_with_env(&self, env_override: Option<&str>) -> String {
        if let Some(valid) = env_override.and_then(normalize_http_hub_url) {
            return valid;
        }
        if let Some(valid) = self.remote_hub_url.as_deref().and_then(normalize_http_hub_url) {
            return valid;
        }
        DEFAULT_TAKO_HUB_URL.to_string()
    }

    pub fn normalized_gateway_name(&self) -> String {
        let trimmed = self.gateway_display_name.trim();
        let effective = if trimmed.is_empty() {
            DEFAULT_GATEWAY_DISPLAY_NAME
        } else {
            trimmed
        };
        effective.chars().take(60).collect()
    }

    pub fn set_proxy_mode(&mut self, mode: ProxyMode) {
        self.proxy_mode = mode;
        self.bypass_system_proxy = mode.compat_bypass_system_proxy();
    }

    pub fn reconcile_proxy_mode(&mut self) {
        if !self.bypass_system_proxy && self.proxy_mode != ProxyMode::System {
            self.proxy_mode = ProxyMode::System;
        } else if self.bypass_system_proxy && self.proxy_mode == ProxyMode::System {
            self.proxy_mode = ProxyMode::Direct;
        }
    }

    pub fn normalized_gateway_subtitle(&self) -> Option<String> {
        let trimmed = self.gateway_display_subtitle.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.chars().take(60).collect())
        }
    }
}

fn normalize_http_hub_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let parsed = reqwest::Url::parse(trimmed).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    if parsed.host_str().is_none()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    Some(parsed.as_str().trim_end_matches('/').to_string())
}

pub fn apply_proxy_policy(
    builder: reqwest::ClientBuilder,
    bypass_system_proxy: bool,
) -> reqwest::ClientBuilder {
    if bypass_system_proxy {
        builder.no_proxy()
    } else {
        builder
    }
}

fn atomic_write_lock() -> std::sync::MutexGuard<'static, ()> {
    static WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(windows)]
fn move_file_replace(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let from_w: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to_w: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: both pointers are valid NUL-terminated UTF-16 buffers that outlive the call.
    let ok = unsafe {
        MoveFileExW(
            from_w.as_ptr(),
            to_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        return Err(format!(
            "MoveFileExW {} -> {} 失败: {}",
            from.display(),
            to.display(),
            io::Error::last_os_error()
        ));
    }
    Ok(())
}

/// Replace `to` with `from` atomically: same-volume rename with brief retries for
/// transient Windows antivirus/indexer locks, `MoveFileExW` overwrite semantics on
/// Windows (std `fs::rename` refuses to clobber there).
fn replace_file_atomic(from: &Path, to: &Path) -> Result<(), String> {
    let mut last_err: Option<String> = None;
    for attempt in 0..4 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(20 * attempt as u64));
        }
        #[cfg(windows)]
        let result = move_file_replace(from, to).err();
        #[cfg(not(windows))]
        let result = fs::rename(from, to).err().map(|e| e.to_string());
        match result {
            None => return Ok(()),
            Some(err) => last_err = Some(err),
        }
    }
    // Windows last-resort fallback for exotic filesystems where MoveFileExW refuses
    // an existing destination: brief non-atomic window, better than failing outright.
    #[cfg(windows)]
    if to.exists() {
        let _ = fs::remove_file(to);
        if let Err(err) = fs::rename(from, to) {
            let _ = fs::remove_file(from);
            return Err(format!("原子替换 {} 失败: {err}", to.display()));
        }
        return Ok(());
    }
    let _ = fs::remove_file(from);
    Err(format!(
        "原子替换 {} 失败: {}",
        to.display(),
        last_err.unwrap_or_else(|| "未知错误".to_string())
    ))
}

/// Filename-safe UTC timestamp slug like `20251130T151049Z` (no external date crate).
pub fn utc_timestamp_slug() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (hour, min, sec) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // civil-from-days (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}{m:02}{d:02}T{hour:02}{min:02}{sec:02}Z")
}

pub fn write_atomic(path: &Path, content: &[u8], secret_mode: bool) -> Result<(), String> {
    let _guard = atomic_write_lock();
    let parent = path
        .parent()
        .ok_or_else(|| format!("路径缺少父目录: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|e| format!("创建目录 {} 失败: {e}", parent.display()))?;

    let nonce: u32 = rand::thread_rng().gen();
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("config");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{}", std::process::id(), nonce));

    let write_res = (|| -> Result<(), String> {
        let mut file = fs::File::create(&tmp_path)
            .map_err(|e| format!("写入临时文件 {} 失败: {e}", tmp_path.display()))?;
        file.write_all(content)
            .map_err(|e| format!("写入临时文件 {} 失败: {e}", tmp_path.display()))?;
        file.sync_all()
            .map_err(|e| format!("落盘临时文件 {} 失败: {e}", tmp_path.display()))?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    #[cfg(unix)]
    if secret_mode {
        let perms = fs::Permissions::from_mode(0o600);
        if let Err(e) = fs::set_permissions(&tmp_path, perms) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("设置权限 {} 失败: {e}", tmp_path.display()));
        }
    }
    #[cfg(not(unix))]
    let _ = secret_mode;

    replace_file_atomic(&tmp_path, path)
}

pub fn copy_file_atomic(
    src_path: &Path,
    dst_path: &Path,
    secret_mode: bool,
) -> Result<(), String> {
    let parent = dst_path
        .parent()
        .ok_or_else(|| format!("路径缺少父目录: {}", dst_path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|e| format!("创建目录 {} 失败: {e}", parent.display()))?;

    let nonce: u32 = rand::thread_rng().gen();
    let file_name = dst_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("config");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{}", std::process::id(), nonce));

    let copy_res = (|| -> Result<(), String> {
        let src_file = fs::File::open(src_path)
            .map_err(|e| format!("读取待备份文件 {} 失败: {e}", src_path.display()))?;
        let dst_file = fs::File::create(&tmp_path)
            .map_err(|e| format!("写入临时文件 {} 失败: {e}", tmp_path.display()))?;
        let mut reader = BufReader::with_capacity(64 * 1024, src_file);
        let mut writer = BufWriter::with_capacity(64 * 1024, dst_file);
        io::copy(&mut reader, &mut writer)
            .map_err(|e| format!("写入临时文件 {} 失败: {e}", tmp_path.display()))?;
        writer
            .flush()
            .map_err(|e| format!("刷新临时文件 {} 失败: {e}", tmp_path.display()))?;
        writer
            .get_ref()
            .sync_all()
            .map_err(|e| format!("落盘临时文件 {} 失败: {e}", tmp_path.display()))?;
        Ok(())
    })();
    if let Err(err) = copy_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    #[cfg(unix)]
    if secret_mode {
        let perms = fs::Permissions::from_mode(0o600);
        if let Err(e) = fs::set_permissions(&tmp_path, perms) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("设置权限 {} 失败: {e}", tmp_path.display()));
        }
    }
    #[cfg(not(unix))]
    let _ = secret_mode;

    replace_file_atomic(&tmp_path, dst_path)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavedApiKey {
    pub id: String,
    pub api_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_at_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at_unix: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct UpsertSavedKeyInput<'a> {
    pub api_key: &'a str,
    pub api_id: Option<&'a str>,
    pub token_id: Option<&'a str>,
    pub user_name: Option<&'a str>,
    pub key_name: Option<&'a str>,
    pub alias: Option<Option<&'a str>>,
    pub auth_source: Option<&'a str>,
    pub activate: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SwitchAuth {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved_keys: Vec<SavedApiKey>,
}

fn unix_now_secs_config() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn clean_opt_str(raw: Option<&str>, max_chars: usize) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(max_chars).collect())
}

/// Deterministic, non-reversible identifier derived from raw API key content.
/// Ensures keys are deduplicated by key identity rather than account identity.
pub fn key_profile_id(raw_key: &str) -> String {
    let trimmed = raw_key.trim();
    let digest = Sha256::digest(format!("tako-key:{trimmed}").as_bytes());
    hex::encode(&digest[..6])
}

fn normalize_switch_auth(mut auth: SwitchAuth) -> SwitchAuth {
    auth.api_key = clean_opt_str(auth.api_key.as_deref(), 512);
    auth.api_id = clean_opt_str(auth.api_id.as_deref(), 128);
    auth.auth_source = clean_opt_str(auth.auth_source.as_deref(), 64);
    auth.active_key_id = clean_opt_str(auth.active_key_id.as_deref(), 64);

    let mut seen_ids = HashSet::new();
    let mut normalized_keys = Vec::with_capacity(auth.saved_keys.len());
    for mut item in auth.saved_keys.drain(..) {
        let Some(trimmed_key) = clean_opt_str(Some(item.api_key.as_str()), 512) else {
            continue;
        };
        let derived_id = key_profile_id(&trimmed_key);
        if !seen_ids.insert(derived_id.clone()) {
            continue;
        }
        item.id = derived_id;
        item.api_key = trimmed_key;
        item.api_id = clean_opt_str(item.api_id.as_deref(), 128);
        item.token_id = clean_opt_str(item.token_id.as_deref(), 128);
        item.user_name = clean_opt_str(item.user_name.as_deref(), 120);
        item.key_name = clean_opt_str(item.key_name.as_deref(), 120);
        item.alias = clean_opt_str(item.alias.as_deref(), 40);
        item.auth_source = clean_opt_str(item.auth_source.as_deref(), 64);
        normalized_keys.push(item);
    }

    if let Some(ref active_key) = auth.api_key {
        let derived_id = key_profile_id(active_key);
        if let Some(existing) = normalized_keys.iter_mut().find(|k| k.id == derived_id) {
            if existing.api_id.is_none() && auth.api_id.is_some() {
                existing.api_id = auth.api_id.clone();
            } else if auth.api_id.is_none() && existing.api_id.is_some() {
                auth.api_id = existing.api_id.clone();
            }
            if existing.auth_source.is_none() && auth.auth_source.is_some() {
                existing.auth_source = auth.auth_source.clone();
            } else if auth.auth_source.is_none() && existing.auth_source.is_some() {
                auth.auth_source = existing.auth_source.clone();
            }
        } else {
            normalized_keys.insert(
                0,
                SavedApiKey {
                    id: derived_id.clone(),
                    api_key: active_key.clone(),
                    api_id: auth.api_id.clone(),
                    token_id: None,
                    user_name: None,
                    key_name: None,
                    alias: None,
                    auth_source: auth.auth_source.clone(),
                    added_at_unix: None,
                    last_used_at_unix: None,
                },
            );
        }
        auth.active_key_id = Some(derived_id);
    } else {
        auth.active_key_id = None;
    }

    auth.saved_keys = normalized_keys;
    auth
}

pub fn read_switch_auth(paths: &AppPaths) -> SwitchAuth {
    let path = paths.auth_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return SwitchAuth::default();
    };
    let parsed = serde_json::from_str::<SwitchAuth>(&raw).unwrap_or_default();
    normalize_switch_auth(parsed)
}

pub fn write_switch_auth(paths: &AppPaths, auth: &SwitchAuth) -> Result<(), String> {
    let mut revisions = crate::catalog_sync::lock();
    let normalized = normalize_switch_auth(auth.clone());
    if read_main_api_key(paths) != normalized.api_key {
        revisions.invalidate_all(paths);
    }
    if normalized.api_key.is_none() && normalized.saved_keys.is_empty() {
        let path = paths.auth_path();
        if path.exists() {
            fs::remove_file(&path)
                .map_err(|e| format!("清理凭据文件 {} 失败: {e}", path.display()))?;
        }
        return Ok(());
    }
    let serialized = serde_json::to_vec_pretty(&normalized)
        .map_err(|e| format!("序列化 Tako Switch 凭据失败: {e}"))?;
    write_atomic(&paths.auth_path(), &serialized, true)
}

pub fn save_switch_auth(
    paths: &AppPaths,
    api_key: Option<&str>,
    api_id: Option<&str>,
    auth_source: Option<&str>,
) -> Result<(), String> {
    let Some(key) = api_key.map(str::trim).filter(|s| !s.is_empty()) else {
        let path = paths.auth_path();
        if path.exists() {
            fs::remove_file(&path)
                .map_err(|e| format!("清理凭据文件 {} 失败: {e}", path.display()))?;
        }
        return Ok(());
    };

    upsert_saved_key(
        paths,
        UpsertSavedKeyInput {
            api_key: key,
            api_id,
            token_id: None,
            user_name: None,
            key_name: None,
            alias: None,
            auth_source,
            activate: true,
        },
    )?;
    Ok(())
}

pub fn upsert_saved_key(
    paths: &AppPaths,
    input: UpsertSavedKeyInput<'_>,
) -> Result<SavedApiKey, String> {
    let key = input.api_key.trim();
    if key.is_empty() {
        return Err("API Key 不能为空".to_string());
    }
    let now = unix_now_secs_config();
    let id = key_profile_id(key);
    let mut auth = read_switch_auth(paths);

    let api_id = clean_opt_str(input.api_id, 128);
    let token_id = clean_opt_str(input.token_id, 128);
    let user_name = clean_opt_str(input.user_name, 120);
    let key_name = clean_opt_str(input.key_name, 120);
    let auth_source = clean_opt_str(input.auth_source, 64);

    // OAuth re-login on the same device revokes/replaces the previous OAuth token for the same user.
    // Remove superseded OAuth entries for the same user so dead OAuth keys don't pile up, while never touching manual keys.
    if auth_source.as_deref() == Some("oauth") {
        if let Some(ref uid) = api_id {
            auth.saved_keys.retain(|k| {
                k.id == id
                    || k.auth_source.as_deref() != Some("oauth")
                    || k.api_id.as_deref() != Some(uid.as_str())
            });
        }
    }

    let should_activate = input.activate || auth.api_key.is_none();

    let updated = if let Some(existing) = auth.saved_keys.iter_mut().find(|k| k.id == id) {
        if api_id.is_some() {
            existing.api_id = api_id;
        }
        if token_id.is_some() {
            existing.token_id = token_id;
        }
        if user_name.is_some() {
            existing.user_name = user_name;
        }
        if key_name.is_some() {
            existing.key_name = key_name;
        }
        if let Some(alias_opt) = input.alias {
            existing.alias = clean_opt_str(alias_opt, 40);
        }
        if auth_source.is_some() {
            existing.auth_source = auth_source;
        }
        if existing.added_at_unix.is_none() {
            existing.added_at_unix = Some(now);
        }
        if should_activate {
            existing.last_used_at_unix = Some(now);
        }
        existing.clone()
    } else {
        let entry = SavedApiKey {
            id: id.clone(),
            api_key: key.to_string(),
            api_id,
            token_id,
            user_name,
            key_name,
            alias: input.alias.and_then(|v| clean_opt_str(v, 40)),
            auth_source,
            added_at_unix: Some(now),
            last_used_at_unix: should_activate.then_some(now),
        };
        auth.saved_keys.push(entry.clone());
        entry
    };

    if should_activate {
        auth.api_key = Some(updated.api_key.clone());
        auth.api_id = updated.api_id.clone();
        auth.auth_source = updated.auth_source.clone();
        auth.active_key_id = Some(updated.id.clone());
    }

    write_switch_auth(paths, &auth)?;
    Ok(updated)
}

pub fn activate_saved_key(paths: &AppPaths, key_id: &str) -> Result<SavedApiKey, String> {
    let target_id = key_id.trim();
    if target_id.is_empty() {
        return Err("密钥 ID 不能为空".to_string());
    }
    let mut auth = read_switch_auth(paths);
    let now = unix_now_secs_config();
    let Some(entry) = auth.saved_keys.iter_mut().find(|k| k.id == target_id) else {
        return Err("未找到对应的本地保存密钥".to_string());
    };
    entry.last_used_at_unix = Some(now);
    let activated = entry.clone();
    auth.api_key = Some(activated.api_key.clone());
    auth.api_id = activated.api_id.clone();
    auth.auth_source = activated.auth_source.clone();
    auth.active_key_id = Some(activated.id.clone());
    write_switch_auth(paths, &auth)?;
    Ok(activated)
}

pub fn remove_saved_key_entry(
    paths: &AppPaths,
    key_id: &str,
) -> Result<(SavedApiKey, Option<SavedApiKey>), String> {
    let target_id = key_id.trim();
    let mut auth = read_switch_auth(paths);
    let Some(pos) = auth.saved_keys.iter().position(|k| k.id == target_id) else {
        return Err("未找到对应的本地保存密钥".to_string());
    };
    let removed = auth.saved_keys.remove(pos);
    let was_active = auth.active_key_id.as_deref() == Some(removed.id.as_str())
        || auth.api_key.as_deref() == Some(removed.api_key.as_str());

    let next_active = if was_active {
        if let Some(first) = auth.saved_keys.first_mut() {
            first.last_used_at_unix = Some(unix_now_secs_config());
            let next = first.clone();
            auth.api_key = Some(next.api_key.clone());
            auth.api_id = next.api_id.clone();
            auth.auth_source = next.auth_source.clone();
            auth.active_key_id = Some(next.id.clone());
            Some(next)
        } else {
            auth.api_key = None;
            auth.api_id = None;
            auth.auth_source = None;
            auth.active_key_id = None;
            None
        }
    } else {
        None
    };

    write_switch_auth(paths, &auth)?;
    Ok((removed, next_active))
}

pub fn update_saved_key_alias(
    paths: &AppPaths,
    key_id: &str,
    alias: Option<&str>,
) -> Result<SavedApiKey, String> {
    let target_id = key_id.trim();
    let mut auth = read_switch_auth(paths);
    let Some(entry) = auth.saved_keys.iter_mut().find(|k| k.id == target_id) else {
        return Err("未找到对应的本地保存密钥".to_string());
    };
    entry.alias = clean_opt_str(alias, 40);
    let updated = entry.clone();
    write_switch_auth(paths, &auth)?;
    Ok(updated)
}

pub fn update_saved_key_metadata(
    paths: &AppPaths,
    raw_key: &str,
    api_id: Option<&str>,
    token_id: Option<&str>,
    user_name: Option<&str>,
    key_name: Option<&str>,
) -> Result<(), String> {
    let id = key_profile_id(raw_key);
    let mut auth = read_switch_auth(paths);
    let Some(entry) = auth.saved_keys.iter_mut().find(|k| k.id == id) else {
        return Ok(());
    };
    let mut changed = false;
    if let Some(v) = clean_opt_str(api_id, 128) {
        if entry.api_id.as_deref() != Some(v.as_str()) {
            entry.api_id = Some(v.clone());
            changed = true;
        }
        if auth.active_key_id.as_deref() == Some(id.as_str())
            && auth.api_id.as_deref() != Some(v.as_str())
        {
            auth.api_id = Some(v);
            changed = true;
        }
    }
    if let Some(v) = clean_opt_str(token_id, 128) {
        if entry.token_id.as_deref() != Some(v.as_str()) {
            entry.token_id = Some(v);
            changed = true;
        }
    }
    if let Some(v) = clean_opt_str(user_name, 120) {
        if entry.user_name.as_deref() != Some(v.as_str()) {
            entry.user_name = Some(v);
            changed = true;
        }
    }
    if let Some(v) = clean_opt_str(key_name, 120) {
        if entry.key_name.as_deref() != Some(v.as_str()) {
            entry.key_name = Some(v);
            changed = true;
        }
    }
    if changed {
        write_switch_auth(paths, &auth)?;
    }
    Ok(())
}

/// Logs out the currently active key:
/// - If the active key was an OAuth device token (just revoked on the server), removes it from `saved_keys`.
/// - If it was a manually added key, keeps it in `saved_keys` so the user can switch back with one click.
/// - Clears `api_key` / `active_key_id` so the app enters the logged-out state; deletes `auth.json` if no saved keys remain.
pub fn deactivate_current_auth(paths: &AppPaths, remove_if_oauth: bool) -> Result<(), String> {
    let mut auth = read_switch_auth(paths);
    if remove_if_oauth && auth.auth_source.as_deref() == Some("oauth") {
        if let Some(active_id) = auth.active_key_id.clone() {
            auth.saved_keys.retain(|k| k.id != active_id);
        }
    }
    auth.api_key = None;
    auth.api_id = None;
    auth.auth_source = None;
    auth.active_key_id = None;
    write_switch_auth(paths, &auth)
}

pub fn read_active_saved_key(paths: &AppPaths) -> Option<SavedApiKey> {
    let auth = read_switch_auth(paths);
    let active_id = auth.active_key_id.as_deref()?;
    auth.saved_keys.into_iter().find(|k| k.id == active_id)
}

pub fn read_main_api_key(paths: &AppPaths) -> Option<String> {
    read_switch_auth(paths)
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn read_main_api_id(paths: &AppPaths) -> Option<String> {
    let auth = read_switch_auth(paths);
    if let Some(id) = auth
        .api_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(id.to_string());
    }
    let active_id = auth
        .active_key_id
        .clone()
        .or_else(|| auth.api_key.as_deref().map(key_profile_id))?;
    auth.saved_keys
        .into_iter()
        .find(|k| k.id == active_id)
        .and_then(|k| k.api_id)
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn read_switch_state(paths: &AppPaths) -> SwitchState {
    let path = paths.state_path();
    let default = SwitchState::default_for(paths);
    let raw_bytes = fs::read(&path).unwrap_or_default();
    let raw_str = String::from_utf8_lossy(&raw_bytes);
    // Tolerate UTF-8 BOMs written by Windows editors before any JSON parsing.
    let raw = raw_str.strip_prefix('\u{feff}').unwrap_or(&raw_str);
    let parsed = serde_json::from_str::<serde_json::Value>(raw).ok();
    let mut state = parsed
        .as_ref()
        .and_then(|_| serde_json::from_str::<SwitchState>(raw).ok())
        .unwrap_or_else(|| default.clone());

    // Permission-mode migration: decide once, then persist so the preference never
    // re-derives from a moving target. Applies to (a) legacy state files written before
    // the preference existed, (b) unparsable state files, and (c) fresh installs without
    // any state file. A pre-existing local `defaultMode` that is NOT one Tako itself
    // wrote means the user manages their own permission mode -> `follow_local`.
    let key_present = parsed
        .as_ref()
        .and_then(|v| v.as_object())
        .is_some_and(|obj| obj.contains_key("claudePermissionMode"));
    // Only persist the migration when the previous state was parsed successfully (or the
    // file did not exist at all). A corrupt existing state file must never be overwritten
    // with factory defaults — the migrated preference applies in memory only for that case.
    let migration_needs_persist = !key_present && (!path.exists() || parsed.is_some());
    if !key_present {
        state.claude_permission_mode = detect_initial_claude_permission_mode(paths);
    }

    // Default upgrade (first release with all-allow default): installs whose persisted preference is exactly the legacy
    // default `acceptEdits` move once to the new Tako default `bypassPermissions`. The
    // one-shot marker keeps the migration idempotent: after it runs, the user can still
    // re-pick `acceptEdits` (or any other mode) without being upgraded again. Any other
    // persisted value is treated as a deliberate user choice and left untouched.
    // The actual `~/.claude/settings.json` rewrite stays owned by the background sync,
    // which never overwrites user hand-edits.
    let mut bypass_upgrade_applied = false;
    if !state.claude_permission_mode_bypass_upgraded {
        if key_present && state.claude_permission_mode == ClaudePermissionMode::AcceptEdits {
            state.claude_permission_mode = ClaudePermissionMode::BypassPermissions;
        }
        state.claude_permission_mode_bypass_upgraded = true;
        bypass_upgrade_applied = true;
    }

    if state.base_url.trim().is_empty() {
        state.base_url = default.base_url;
    }
    if state.gateway_display_name.trim().is_empty() {
        state.gateway_display_name = default.gateway_display_name;
    }
    if state.manifest_url.trim().is_empty() {
        state.manifest_url = default.manifest_url;
    }
    if state.fallback_manifest_url.trim().is_empty() {
        state.fallback_manifest_url = default.fallback_manifest_url;
    }
    if state.mcp.output_dir.trim().is_empty() {
        state.mcp.output_dir = default.mcp.output_dir;
    }
    if state.mcp.consult_model.trim().is_empty() {
        state.mcp.consult_model = default.mcp.consult_model;
    }
    // Migrate legacy installs that never explicitly picked a mode (v2.4.0/v2.4.1 default
    // was Developer with ui_mode_selected=false) into Simple Mode without showing an onboarding modal.
    // Users who explicitly selected Developer (ui_mode_selected=true) keep Developer untouched.
    if !state.ui_mode_selected {
        state.ui_mode = UiMode::Simple;
        state.ui_mode_selected = true;
    }
    // Proxy-mode backward-compatible migration:
    // - Modern state with explicit `proxyMode`: honor `proxyMode` and sync `bypassSystemProxy`.
    // - Legacy state without `proxyMode`:
    //   - `bypassSystemProxy: false` -> `ProxyMode::System` (preserves explicit proxy preference)
    //   - `bypassSystemProxy: true`  -> `ProxyMode::Direct` (preserves explicit direct preference)
    //   - `bypassSystemProxy` absent -> `ProxyMode::Auto` (same as fresh install)
    let proxy_mode_key_present = parsed
        .as_ref()
        .and_then(|v| v.as_object())
        .is_some_and(|obj| obj.contains_key("proxyMode"));
    let bypass_key_present = parsed
        .as_ref()
        .and_then(|v| v.as_object())
        .is_some_and(|obj| obj.contains_key("bypassSystemProxy"));
    if proxy_mode_key_present {
        state.bypass_system_proxy = state.proxy_mode.compat_bypass_system_proxy();
    } else if bypass_key_present {
        state.proxy_mode = if state.bypass_system_proxy {
            ProxyMode::Direct
        } else {
            ProxyMode::System
        };
    } else {
        state.proxy_mode = ProxyMode::Auto;
        state.bypass_system_proxy = true;
    }

    state.codex_preserve_official_auth = false;
    state.mcp.normalize();
    state.normalize_hidden_apps();
    state.normalize_layout_preferences();
    if migration_needs_persist || (bypass_upgrade_applied && (!path.exists() || parsed.is_some())) {
        // Persist the migrated preference: without this, the next read would re-probe a
        // settings.json that Tako may have since written itself, flipping the preference
        // back and forth. The bypass-upgrade marker must also persist in one write, or a
        // user who re-picks acceptEdits before the next save would be upgraded again.
        let _ = save_switch_state(paths, &state);
    }
    state
}

/// Read `~/.claude/settings.json` tolerantly (UTF-8 BOM stripped, unparsable content
/// treated as absent) and return `permissions.defaultMode` when it is a non-empty string.
fn read_local_default_mode(paths: &AppPaths) -> Option<String> {
    let cli_settings_path = paths.home.join(".claude").join("settings.json");
    let bytes = fs::read(&cli_settings_path).ok()?;
    let raw_str = String::from_utf8_lossy(&bytes);
    let raw = raw_str.strip_prefix('\u{feff}').unwrap_or(&raw_str);
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()?
        .get("permissions")?
        .get("defaultMode")?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Read the tracked `managedValue` from `claude-permission-mode.json` without depending on
/// the adapters module (which is not linked into pure config helpers in every build flavor).
fn read_managed_permission_mode_value(paths: &AppPaths) -> Option<String> {
    let meta_path = paths.switch_dir().join("claude-permission-mode.json");
    let bytes = fs::read(&meta_path).ok()?;
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()?
        .get("managedValue")?
        .as_str()
        .map(str::to_string)
}

/// Initial permission-mode preference when the state file carries no explicit choice:
/// `follow_local` whenever the user pinned a `defaultMode` themselves (any value that is
/// not the one Tako currently owns), `bypassPermissions` (Tako default since the all-allow default release) otherwise.
fn detect_initial_claude_permission_mode(paths: &AppPaths) -> ClaudePermissionMode {
    let local = read_local_default_mode(paths);
    match (local, read_managed_permission_mode_value(paths)) {
        (Some(local_value), Some(managed)) if local_value == managed => {
            ClaudePermissionMode::BypassPermissions
        }
        (Some(_), _) => ClaudePermissionMode::FollowLocal,
        (None, _) => ClaudePermissionMode::BypassPermissions,
    }
}

pub fn save_switch_state(paths: &AppPaths, state: &SwitchState) -> Result<(), String> {
    let mut normalized = state.clone();
    normalized.reconcile_proxy_mode();
    normalized.codex_preserve_official_auth = false;
    normalized.mcp.normalize();
    normalized.normalize_hidden_apps();
    normalized.normalize_layout_preferences();
    let bytes = serde_json::to_vec_pretty(&normalized)
        .map_err(|e| format!("序列化 switch state 失败: {e}"))?;
    write_atomic(&paths.state_path(), &bytes, true)
}

pub fn effective_agy_api_key(paths: &AppPaths) -> Option<String> {
    let state = read_switch_state(paths);
    state
        .agy_api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| read_main_api_key(paths))
}

pub fn resolve_output_dir(paths: &AppPaths, raw_dir: &str) -> PathBuf {
    let trimmed = raw_dir.trim();
    if trimmed.is_empty() {
        return paths.default_media_output_dir();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return paths.home.join(rest);
    }
    if trimmed == "~" {
        return paths.home.clone();
    }
    PathBuf::from(trimmed)
}

pub fn backup_file_once(
    paths: &AppPaths,
    app_id: &str,
    backup_key: &str,
    src_path: &Path,
) -> Result<(), String> {
    let bdir = paths.backups_dir(app_id);
    let bfile = bdir.join(backup_key);
    let missing_marker = bdir.join(format!("{backup_key}.absent"));
    if bfile.exists() || missing_marker.exists() {
        return Ok(());
    }
    if src_path.exists() {
        copy_file_atomic(src_path, &bfile, true)
    } else {
        write_atomic(&missing_marker, b"absent", false)
    }
}

pub fn read_backup(paths: &AppPaths, app_id: &str, backup_key: &str) -> Option<Vec<u8>> {
    let bfile = paths.backups_dir(app_id).join(backup_key);
    fs::read(bfile).ok()
}

pub fn has_backup(paths: &AppPaths, app_id: &str) -> bool {
    let bdir = paths.backups_dir(app_id);
    fs::read_dir(bdir)
        .map(|mut rd| rd.next().is_some())
        .unwrap_or(false)
}

fn is_valid_device_id(id: &str) -> bool {
    (8..=16).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

pub fn read_or_create_device_id(paths: &AppPaths) -> String {
    let path = paths.device_id_path();
    if let Ok(raw) = fs::read_to_string(&path) {
        let trimmed = raw.trim();
        if is_valid_device_id(trimmed) {
            return trimmed.to_string();
        }
    }
    let id = format!("{:08x}", rand::thread_rng().gen::<u32>());
    let _ = write_atomic(&path, id.as_bytes(), false);
    id
}

pub fn sanitize_host_label(raw: &str) -> Option<String> {
    let first_label = raw.trim().split('.').next().unwrap_or("");
    let mut out = String::with_capacity(first_label.len());
    let mut prev_dash = false;
    for ch in first_label.chars() {
        let mapped = if ch.is_whitespace() {
            Some('-')
        } else if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '+' | '-') {
            Some(ch)
        } else {
            None
        };
        if let Some(c) = mapped {
            if c == '-' {
                if !prev_dash {
                    out.push('-');
                    prev_dash = true;
                }
            } else {
                out.push(c);
                prev_dash = false;
            }
        }
    }
    let cleaned = out.trim_matches(['-', '.', '_', '+']);
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.to_string())
    }
}

pub fn detect_raw_hostname() -> Option<String> {
    for key in ["HOSTNAME", "COMPUTERNAME"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    let mut cmd = crate::win_quiet::quiet(std::process::Command::new("hostname"));
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let host = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

pub fn build_desktop_device_name_with_host(paths: &AppPaths, raw_host: Option<&str>) -> String {
    let device_id = read_or_create_device_id(paths);
    let max_host_len = 32usize.saturating_sub(1 + device_id.len());
    let candidate = raw_host
        .and_then(sanitize_host_label)
        .unwrap_or_else(|| std::env::consts::OS.to_string());
    let mut host = candidate
        .chars()
        .take(max_host_len)
        .collect::<String>()
        .trim_end_matches(['-', '.', '_', '+'])
        .to_string();
    if host.is_empty() {
        host = std::env::consts::OS
            .chars()
            .take(max_host_len)
            .collect::<String>()
            .trim_end_matches(['-', '.', '_', '+'])
            .to_string();
    }
    format!("{host}-{device_id}")
}

pub fn build_desktop_device_name(paths: &AppPaths) -> String {
    let raw_host = detect_raw_hostname();
    build_desktop_device_name_with_host(paths, raw_host.as_deref())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogCapabilityDef {
    pub id: String,
    pub label_zh: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_en: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playground_tab: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_tool: Option<String>,
    #[serde(default)]
    pub order: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogCapabilityTagDef {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability: Option<String>,
    pub label_zh: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_en: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedCatalogBucket {
    pub base_url: String,
    pub cred_tag: String,
    #[serde(default)]
    pub etag: Option<String>,
    pub saved_at_unix: u64,
    pub body: serde_json::Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PersistedCatalogFile {
    #[serde(default = "default_catalog_cache_version")]
    version: u32,
    #[serde(default)]
    buckets: BTreeMap<String, PersistedCatalogBucket>,
}

fn default_catalog_cache_version() -> u32 {
    2
}

/// Deterministic SHA-256 credential tag aligned with `key_profile_id`, safe to persist across
/// Rust toolchain upgrades. Empty/blank credentials map to the public `"anon"` bucket.
pub fn catalog_credential_tag(raw_key: &str) -> String {
    let trimmed = raw_key.trim();
    if trimmed.is_empty() {
        return "anon".to_string();
    }
    key_profile_id(trimmed)
}

pub fn catalog_cred_tag_for_main_key(paths: &AppPaths) -> Option<String> {
    read_main_api_key(paths).map(|k| catalog_credential_tag(&k))
}

pub fn catalog_cred_tag_for_app(paths: &AppPaths, app_id: AppId) -> Option<String> {
    let key = if app_id == AppId::Antigravity {
        effective_agy_api_key(paths)
    } else {
        read_main_api_key(paths)
    };
    key.map(|k| catalog_credential_tag(&k))
}

pub fn catalog_bucket_key(base_url: &str, cred_tag: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(base_url.trim().trim_end_matches('/').as_bytes());
    hasher.update(b"|");
    hasher.update(cred_tag.as_bytes());
    format!("{:x}", hasher.finalize())[..24].to_string()
}

pub fn read_persisted_catalog_bucket(
    paths: &AppPaths,
    base_url: &str,
    cred_tag: &str,
) -> Option<PersistedCatalogBucket> {
    let path = paths.catalog_cache_path();
    let raw = fs::read_to_string(&path).ok()?;
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let parsed: PersistedCatalogFile = serde_json::from_str(raw).ok()?;
    let key = catalog_bucket_key(base_url, cred_tag);
    parsed.buckets.get(&key).cloned()
}

/// Reads a persisted unified catalog body strictly scoped to the caller's credential:
/// - Logged-in (`Some(tag)`): reads that credential's bucket first, falling back only to the
///   public `"anon"` bucket (or `None`). Never reads another account's bucket.
/// - Logged-out (`None` or `"anon"`): reads only the public `"anon"` bucket.
pub fn read_any_persisted_catalog_body(
    paths: &AppPaths,
    base_url: &str,
    preferred_cred_tag: Option<&str>,
) -> Option<serde_json::Value> {
    let normalized_tag = preferred_cred_tag
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "anon");
    if let Some(tag) = normalized_tag {
        if let Some(hit) = read_persisted_catalog_bucket(paths, base_url, tag) {
            return Some(hit.body);
        }
    }
    read_persisted_catalog_bucket(paths, base_url, "anon").map(|anon| anon.body)
}

pub fn remove_persisted_catalog_bucket(
    paths: &AppPaths,
    base_url: &str,
    cred_tag: &str,
) -> Result<bool, String> {
    let path = paths.catalog_cache_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return Ok(false);
    };
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let Ok(mut file_data) = serde_json::from_str::<PersistedCatalogFile>(trimmed) else {
        return Ok(false);
    };
    let key = catalog_bucket_key(base_url, cred_tag);
    if file_data.buckets.remove(&key).is_none() {
        return Ok(false);
    }
    file_data.version = 2;
    let bytes = serde_json::to_vec(&file_data)
        .map_err(|e| format!("序列化 catalog-cache.json 失败: {e}"))?;
    write_atomic(&path, &bytes, true)?;
    Ok(true)
}

/// Removes persisted catalog buckets belonging to keys that are no longer active/saved (or were
/// explicitly evicted on logout/key removal), while always keeping the public `"anon"` bucket.
/// Returns the `(base_url, cred_tag)` pairs removed from disk.
pub fn prune_orphan_catalog_buckets(
    paths: &AppPaths,
    extra_evict_keys: &[&str],
) -> Vec<(String, String)> {
    let auth = read_switch_auth(paths);
    let state = read_switch_state(paths);
    let mut valid_tags: HashSet<String> = HashSet::new();
    valid_tags.insert("anon".to_string());
    if let Some(key) = auth.api_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        valid_tags.insert(catalog_credential_tag(key));
    }
    for saved in &auth.saved_keys {
        let trimmed = saved.api_key.trim();
        if !trimmed.is_empty() {
            valid_tags.insert(catalog_credential_tag(trimmed));
        }
    }
    let agy_tag = state
        .agy_api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(catalog_credential_tag);
    if let Some(ref tag) = agy_tag {
        valid_tags.insert(tag.clone());
    }

    let mut evict_tags: HashSet<String> = HashSet::new();
    for raw in extra_evict_keys {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let tag = catalog_credential_tag(trimmed);
            if agy_tag.as_deref() != Some(tag.as_str()) {
                evict_tags.insert(tag);
            }
        }
    }

    let path = paths.catalog_cache_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let Ok(mut file_data) = serde_json::from_str::<PersistedCatalogFile>(trimmed) else {
        return Vec::new();
    };

    let mut removed = Vec::new();
    file_data.buckets.retain(|_, bucket| {
        let keep = valid_tags.contains(&bucket.cred_tag) && !evict_tags.contains(&bucket.cred_tag);
        if !keep {
            removed.push((bucket.base_url.clone(), bucket.cred_tag.clone()));
        }
        keep
    });

    if !removed.is_empty() {
        file_data.version = 2;
        if let Ok(bytes) = serde_json::to_vec(&file_data) {
            let _ = write_atomic(&path, &bytes, true);
        }
    }
    removed
}

pub fn write_persisted_catalog_bucket(
    paths: &AppPaths,
    base_url: &str,
    cred_tag: &str,
    etag: Option<String>,
    body: serde_json::Value,
) -> Result<(), String> {
    let path = paths.catalog_cache_path();
    let mut file_data: PersistedCatalogFile = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| {
            let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
            serde_json::from_str(trimmed).ok()
        })
        .unwrap_or_default();
    file_data.version = 2;

    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let key = catalog_bucket_key(base_url, cred_tag);
    file_data.buckets.insert(
        key,
        PersistedCatalogBucket {
            base_url: base_url.trim().trim_end_matches('/').to_string(),
            cred_tag: cred_tag.to_string(),
            etag,
            saved_at_unix: now_unix,
            body,
        },
    );

    // Keep at most 8 recent buckets so disk footprint stays bounded.
    while file_data.buckets.len() > 8 {
        if let Some(oldest_key) = file_data
            .buckets
            .iter()
            .min_by_key(|(_, b)| b.saved_at_unix)
            .map(|(k, _)| k.clone())
        {
            file_data.buckets.remove(&oldest_key);
        } else {
            break;
        }
    }

    let bytes = serde_json::to_vec(&file_data)
        .map_err(|e| format!("序列化 catalog-cache.json 失败: {e}"))?;
    write_atomic(&path, &bytes, true)
}

pub fn read_persisted_client_presets(
    paths: &AppPaths,
    base_url: &str,
    preferred_cred_tag: Option<&str>,
) -> Option<serde_json::Value> {
    let body = read_any_persisted_catalog_body(paths, base_url, preferred_cred_tag)?;
    body.get("client_presets")
        .or_else(|| body.pointer("/data/client_presets"))
        .filter(|v| v.is_object())
        .cloned()
}

pub fn extract_preset_default_model(
    client_presets: &serde_json::Value,
    group: &str,
    slot: &str,
) -> Option<String> {
    let slot_val = client_presets.get(group)?.get(slot)?;
    if let Some(s) = slot_val.as_str() {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    slot_val
        .get("default_model")
        .or_else(|| slot_val.get("defaultModel"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn extract_preset_string_list(
    client_presets: &serde_json::Value,
    group: &str,
    slot: &str,
    field: &str,
) -> Vec<String> {
    let camel_field = match field {
        "featured_models" => "featuredModels",
        "recommended_models" => "recommendedModels",
        "pinned_models" => "pinnedModels",
        "allowed_capabilities" => "allowedCapabilities",
        "excluded_families" => "excludedFamilies",
        "extra_allowed_models" => "extraAllowedModels",
        _ => field,
    };
    let Some(arr) = client_presets
        .get(group)
        .and_then(|g| g.get(slot))
        .and_then(|s| s.get(field).or_else(|| s.get(camel_field)))
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(arr.len());
    for v in arr {
        if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            if seen.insert(s.to_ascii_lowercase()) {
                out.push(s.to_string());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn switch_auth_is_isolated_from_tako_cli_config() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.tako_dir).unwrap();
        let cli_cfg_path = paths.tako_dir.join("config.json");
        let original_cli = r#"{"apiKey":"cr_cli_only_key","recentProjects":[]}"#;
        fs::write(&cli_cfg_path, original_cli).unwrap();

        assert!(read_main_api_key(&paths).is_none());

        save_switch_auth(&paths, Some("cr_switch_key"), Some("7"), Some("oauth")).unwrap();
        assert_eq!(read_main_api_key(&paths).as_deref(), Some("cr_switch_key"));
        assert_eq!(read_main_api_id(&paths).as_deref(), Some("7"));
        assert_eq!(
            read_switch_auth(&paths).auth_source.as_deref(),
            Some("oauth")
        );
        assert_eq!(fs::read_to_string(&cli_cfg_path).unwrap(), original_cli);

        save_switch_auth(&paths, None, None, None).unwrap();
        assert!(read_main_api_key(&paths).is_none());
        assert!(!paths.auth_path().exists());
        assert_eq!(fs::read_to_string(&cli_cfg_path).unwrap(), original_cli);
    }

    #[test]
    fn agy_key_falls_back_to_main_key() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_main_key"), Some("1"), Some("oauth")).unwrap();
        assert_eq!(effective_agy_api_key(&paths).as_deref(), Some("cr_main_key"));

        let mut st = read_switch_state(&paths);
        st.agy_api_key = Some("cr_dedicated_agy".to_string());
        save_switch_state(&paths, &st).unwrap();
        assert_eq!(
            effective_agy_api_key(&paths).as_deref(),
            Some("cr_dedicated_agy")
        );
    }

    #[test]
    fn legacy_switch_state_defaults_model_filters_and_normalizes() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let legacy_json = serde_json::json!({
            "baseUrl": "https://tako.shiroha.tech",
            "manifestUrl": DEFAULT_MANIFEST_URL,
            "fallbackManifestUrl": DEFAULT_FALLBACK_MANIFEST_URL,
            "autoCheckUpdates": true,
            "mcp": McpToolsConfig::default(),
        });
        write_atomic(
            &paths.state_path(),
            serde_json::to_string(&legacy_json).unwrap().as_bytes(),
            false,
        )
        .unwrap();

        let loaded = read_switch_state(&paths);
        assert!(loaded.bypass_system_proxy);
        assert_eq!(loaded.proxy_mode, ProxyMode::Auto);
        // Auto launch at login must default to true even for legacy state files
        // written before the field existed (Issue #17: default-on).
        assert!(loaded.auto_launch_at_login);
        assert_eq!(
            loaded.model_filters.claude.mode,
            ModelFilterMode::Recommended
        );
        assert_eq!(
            loaded.model_filters.claude.enabled_ids,
            DEFAULT_CLAUDE_RECOMMENDED_MODELS
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(loaded.model_filters.codex.mode, ModelFilterMode::All);
        assert_eq!(loaded.model_filters.antigravity.mode, ModelFilterMode::All);

        let normalized = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec![
                " claude-opus-5-5 ".to_string(),
                "".to_string(),
                "   ".to_string(),
                "Claude-Opus-5-5".to_string(),
                "claude-sonnet-5-5".to_string(),
            ],
        }
        .normalized();
        assert_eq!(
            normalized.enabled_ids,
            vec!["claude-opus-5-5", "claude-sonnet-5-5"]
        );

        // Recommended mode migrates legacy `swe-2` -> `swe-2-1` (deduped), while Custom mode preserves explicit `swe-2`.
        let rec_migrated = ClientModelFilter {
            mode: ModelFilterMode::Recommended,
            enabled_ids: vec![
                "gpt-6.2-sol".to_string(),
                "swe-2".to_string(),
                "swe-2-1".to_string(),
            ],
        }
        .normalized();
        assert_eq!(rec_migrated.enabled_ids, vec!["gpt-6.2-sol", "swe-2-1"]);

        let custom_kept = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec!["swe-2".to_string()],
        }
        .normalized();
        assert_eq!(custom_kept.enabled_ids, vec!["swe-2"]);
    }

    #[test]
    fn device_id_is_persisted_reused_and_preserved_across_auth_clear() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let id1 = read_or_create_device_id(&paths);
        assert_eq!(id1.len(), 8);
        assert!(id1
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        assert!(paths.device_id_path().exists());

        let id2 = read_or_create_device_id(&paths);
        assert_eq!(id1, id2);

        save_switch_auth(&paths, Some("cr_switch_key"), Some("7"), Some("oauth")).unwrap();
        save_switch_auth(&paths, None, None, None).unwrap();
        assert!(paths.device_id_path().exists());
        assert_eq!(read_or_create_device_id(&paths), id1);

        // Pre-existing valid 8..=16 lowercase alphanumeric ID is trimmed and reused
        write_atomic(&paths.device_id_path(), b"  abc123def456  \n", false).unwrap();
        assert_eq!(read_or_create_device_id(&paths), "abc123def456");

        // Invalid existing ID (too short / uppercase / punctuation) is regenerated
        for invalid in [b"short".as_slice(), b"ABC12345", b"bad-id12", b"12345678901234567"] {
            write_atomic(&paths.device_id_path(), invalid, false).unwrap();
            let regen = read_or_create_device_id(&paths);
            assert_eq!(regen.len(), 8);
            assert!(regen
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        }
    }

    #[test]
    fn sanitize_host_label_and_device_name_enforce_contract() {
        assert_eq!(
            sanitize_host_label("  MacBook-Pro.local "),
            Some("MacBook-Pro".to_string())
        );
        assert_eq!(
            sanitize_host_label("Alice's  MacBook\tPro.corp.internal"),
            Some("Alices-MacBook-Pro".to_string())
        );
        assert_eq!(
            sanitize_host_label("--__++team_box+1--."),
            Some("team_box+1".to_string())
        );
        assert_eq!(sanitize_host_label("  ---._+  "), None);
        assert_eq!(sanitize_host_label("中文主机名.local"), None);
        assert_eq!(sanitize_host_label(".local"), None);

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        write_atomic(&paths.device_id_path(), b"a1b2c3d4", false).unwrap();

        let name = build_desktop_device_name_with_host(&paths, Some("MacBook-Pro.local"));
        assert_eq!(name, "MacBook-Pro-a1b2c3d4");
        assert!((1..=32).contains(&name.len()));

        // Long hostname truncates cleanly without leaving trailing separators before -device_id
        let boundary = build_desktop_device_name_with_host(
            &paths,
            Some("1234567890123456789012-rest.local"),
        );
        assert_eq!(boundary, "1234567890123456789012-a1b2c3d4");
        assert_eq!(boundary.len(), 31);

        let very_long = build_desktop_device_name_with_host(
            &paths,
            Some("super-long-workstations-hostname-for-engineering.corp"),
        );
        assert_eq!(very_long, "super-long-workstations-a1b2c3d4");
        assert_eq!(very_long.len(), 32);
        assert!(very_long.ends_with("-a1b2c3d4"));
        assert!(very_long
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'@' | b'+' | b'-')));

        // Fallback to OS when host is None or sanitizes to None
        let fallback_none = build_desktop_device_name_with_host(&paths, None);
        assert_eq!(fallback_none, format!("{}-a1b2c3d4", std::env::consts::OS));
        let fallback_cn = build_desktop_device_name_with_host(&paths, Some("我的电脑"));
        assert_eq!(fallback_cn, format!("{}-a1b2c3d4", std::env::consts::OS));

        // Longer 16-char device-id still respects total 32-char cap
        write_atomic(&paths.device_id_path(), b"0123456789abcdef", false).unwrap();
        let long_id_name = build_desktop_device_name_with_host(
            &paths,
            Some("abcdefghijklmnopqrstuvwxyz.local"),
        );
        assert_eq!(long_id_name, "abcdefghijklmno-0123456789abcdef");
        assert_eq!(long_id_name.len(), 32);
    }

    #[test]
    fn legacy_mcp_config_deserializes_with_edgeone_defaults_and_trims_blank_fields() {
        let legacy_mcp_json = r#"{
            "image": true,
            "video": false,
            "audio": true,
            "search": true,
            "consult": false,
            "outputDir": "~/Downloads/Tako",
            "consultModel": "gpt-6.2-sol"
        }"#;
        let parsed: McpToolsConfig = serde_json::from_str(legacy_mcp_json).unwrap();
        assert!(parsed.image);
        assert!(!parsed.video);
        assert!(!parsed.consult);
        assert!(!parsed.web_page);
        assert_eq!(parsed.edgeone_api_token, None);
        assert_eq!(parsed.edgeone_project_name, None);

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let legacy_state = serde_json::json!({
            "baseUrl": "https://tako.shiroha.tech",
            "manifestUrl": DEFAULT_MANIFEST_URL,
            "fallbackManifestUrl": DEFAULT_FALLBACK_MANIFEST_URL,
            "autoCheckUpdates": true,
            "mcp": {
                "image": true,
                "video": true,
                "audio": true,
                "search": true,
                "consult": true,
                "outputDir": "~/Downloads/Tako",
                "consultModel": "gpt-6.2-sol"
            }
        });
        write_atomic(
            &paths.state_path(),
            serde_json::to_string(&legacy_state).unwrap().as_bytes(),
            false,
        )
        .unwrap();

        let loaded = read_switch_state(&paths);
        assert!(!loaded.mcp.web_page);
        assert_eq!(loaded.mcp.edgeone_api_token, None);
        assert_eq!(loaded.mcp.edgeone_project_name, None);

        let mut st = loaded;
        st.mcp.web_page = true;
        st.mcp.edgeone_api_token = Some("   \t ".to_string());
        st.mcp.edgeone_project_name = Some("  my-site  ".to_string());
        save_switch_state(&paths, &st).unwrap();

        let reloaded = read_switch_state(&paths);
        assert!(reloaded.mcp.web_page);
        assert_eq!(reloaded.mcp.edgeone_api_token, None);
        assert_eq!(
            reloaded.mcp.edgeone_project_name.as_deref(),
            Some("my-site")
        );

        let raw_on_disk = fs::read_to_string(paths.state_path()).unwrap();
        let val_on_disk: serde_json::Value = serde_json::from_str(&raw_on_disk).unwrap();
        assert!(val_on_disk["mcp"]["edgeoneApiToken"].is_null());
        assert_eq!(val_on_disk["mcp"]["edgeoneProjectName"], "my-site");
        assert_eq!(val_on_disk["uiDensity"], "compact");
        assert_eq!(val_on_disk["themePref"], "system");
    }

    #[test]
    fn ui_density_and_theme_pref_default_to_compact_system_and_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let default_state = read_switch_state(&paths);
        assert_eq!(default_state.ui_density, UiDensity::Compact);
        assert_eq!(default_state.theme_pref, ThemePref::System);

        let mut updated = default_state;
        updated.ui_density = UiDensity::Comfortable;
        updated.theme_pref = ThemePref::Dark;
        save_switch_state(&paths, &updated).unwrap();

        let reloaded = read_switch_state(&paths);
        assert_eq!(reloaded.ui_density, UiDensity::Comfortable);
        assert_eq!(reloaded.theme_pref, ThemePref::Dark);

        let val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(paths.state_path()).unwrap()).unwrap();
        assert_eq!(val["uiDensity"], "comfortable");
        assert_eq!(val["themePref"], "dark");
    }

    #[test]
    fn hidden_apps_defaults_empty_dedupes_and_never_hides_all_tools() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let default_state = read_switch_state(&paths);
        assert!(default_state.hidden_apps.is_empty());

        let mut updated = default_state;
        updated.hidden_apps = vec![AppId::Codex, AppId::Codex, AppId::DshTako];
        save_switch_state(&paths, &updated).unwrap();

        let reloaded = read_switch_state(&paths);
        assert_eq!(reloaded.hidden_apps, vec![AppId::Codex, AppId::DshTako]);
        assert!(reloaded.is_app_hidden(AppId::Codex));
        assert!(!reloaded.is_app_hidden(AppId::Claude));

        // Manually corrupted state hiding every client resets to all visible on load/save.
        let mut all_hidden = reloaded;
        all_hidden.hidden_apps = AppId::all().to_vec();
        save_switch_state(&paths, &all_hidden).unwrap();
        let recovered = read_switch_state(&paths);
        assert!(recovered.hidden_apps.is_empty());
    }

    #[test]
    fn layout_preferences_normalize_dedupe_and_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let mut state = read_switch_state(&paths);
        assert_eq!(state.home_entry_view, HomeEntryView::Desktop);
        // Legacy "all" deserializes transparently to Desktop.
        let legacy: HomeEntryView = serde_json::from_str("\"all\"").unwrap();
        assert_eq!(legacy, HomeEntryView::Desktop);
        assert_eq!(
            state.home_entry_order,
            vec![
                HomeEntryGroup::Desktop,
                HomeEntryGroup::Cli,
                HomeEntryGroup::Ide
            ]
        );
        assert!(state.desktop_app_order.is_empty());
        assert!(state.ide_plugin_order.is_empty());
        assert_eq!(state.selected_ide_editor, None);
        assert_eq!(state.ui_mode, UiMode::Simple);
        assert!(state.ui_mode_selected);

        state.home_entry_view = HomeEntryView::Cli;
        state.home_entry_order = vec![HomeEntryGroup::Ide, HomeEntryGroup::Ide];
        state.desktop_app_order = vec![AppId::Antigravity, AppId::Codex, AppId::Codex];
        state.ide_plugin_order = vec![IdePluginId::Antigravity, IdePluginId::ClaudeCode];
        state.selected_ide_editor = Some(IdeEditorId::TraeCn);
        state.ui_mode = UiMode::Developer;
        state.ui_mode_selected = true;
        save_switch_state(&paths, &state).unwrap();

        let reloaded = read_switch_state(&paths);
        assert_eq!(reloaded.home_entry_view, HomeEntryView::Cli);
        assert_eq!(
            reloaded.home_entry_order,
            vec![
                HomeEntryGroup::Ide,
                HomeEntryGroup::Desktop,
                HomeEntryGroup::Cli
            ]
        );
        assert_eq!(
            reloaded.desktop_app_order,
            vec![
                AppId::Antigravity,
                AppId::Codex,
                AppId::Claude,
                AppId::WorkBuddy,
                AppId::DshTako,
            ]
        );
        assert_eq!(
            reloaded.ide_plugin_order,
            vec![
                IdePluginId::Antigravity,
                IdePluginId::ClaudeCode,
                IdePluginId::Codex,
            ]
        );
        assert_eq!(reloaded.selected_ide_editor, Some(IdeEditorId::TraeCn));
        assert_eq!(reloaded.ui_mode, UiMode::Developer);
        assert!(reloaded.ui_mode_selected);
    }

    #[test]
    fn legacy_unselected_developer_mode_migrates_to_simple_while_explicit_developer_is_preserved() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        // Legacy v2.4.1 state where user never explicitly picked a mode -> migrates to Simple
        let mut legacy = SwitchState::default_for(&paths);
        legacy.base_url = "https://custom.tako.example".to_string();
        legacy.ui_mode = UiMode::Developer;
        legacy.ui_mode_selected = false;
        save_switch_state(&paths, &legacy).unwrap();

        let migrated = read_switch_state(&paths);
        assert_eq!(migrated.base_url, "https://custom.tako.example");
        assert_eq!(migrated.ui_mode, UiMode::Simple);
        assert!(migrated.ui_mode_selected);

        // User who explicitly picked Developer -> preserved
        let mut explicit_dev = SwitchState::default_for(&paths);
        explicit_dev.base_url = "https://custom.tako.example".to_string();
        explicit_dev.ui_mode = UiMode::Developer;
        explicit_dev.ui_mode_selected = true;
        save_switch_state(&paths, &explicit_dev).unwrap();

        let preserved = read_switch_state(&paths);
        assert_eq!(preserved.base_url, "https://custom.tako.example");
        assert_eq!(preserved.ui_mode, UiMode::Developer);
        assert!(preserved.ui_mode_selected);
    }

    #[test]
    fn simple_mode_effective_model_filter_overrides_non_destructively() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut state = SwitchState::default_for(&paths);
        state.model_filters.claude = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec!["claude-opus-5-5".to_string(), "deepseek-v4.1-flash".to_string()],
        };
        state.model_filters.antigravity = ClientModelFilter {
            mode: ModelFilterMode::All,
            enabled_ids: vec![],
        };

        // In Simple Mode, each client receives curated defaults without mutating saved Developer filters
        state.ui_mode = UiMode::Simple;
        let agy_simple = state.effective_model_filter_for(AppId::Antigravity);
        assert_eq!(agy_simple.mode, ModelFilterMode::Custom);
        assert!(agy_simple.enabled_ids.iter().any(|id| id == "gemini-4-neon"));
        assert!(agy_simple.enabled_ids.iter().any(|id| id == "gemini-4-hydrogen"));
        assert!(agy_simple.enabled_ids.iter().any(|id| id == "gemini-4-carbon"));
        assert!(agy_simple.enabled_ids.iter().any(|id| id == "gemini-helium"));
        assert!(DEFAULT_ANTIGRAVITY_RECOMMENDED_MODELS.contains(&"gemini-helium"));
        assert!(agy_simple.enabled_ids.iter().any(|id| id == "gemini-3.8-flash"));
        assert!(agy_simple.enabled_ids.iter().any(|id| id == "claude-sonnet-5-5"));
        assert!(agy_simple.enabled_ids.iter().any(|id| id == "claude-opus-5-5"));
        assert!(DEFAULT_ANTIGRAVITY_RECOMMENDED_MODELS.contains(&"gemini-4-carbon"));
        assert!(DEFAULT_ANTIGRAVITY_RECOMMENDED_MODELS.contains(&"gemini-3.8-flash"));

        let claude_simple = state.effective_model_filter_for(AppId::Claude);
        assert_eq!(
            claude_simple.enabled_ids,
            vec![
                "claude-opus-5-5".to_string(),
                "claude-sonnet-5-5".to_string(),
                "claude-fable-5-2".to_string(),
                "claude-haiku-5-5".to_string(),
                "deepseek-v4.1-flash".to_string(),
            ]
        );

        let codex_simple = state.effective_model_filter_for(AppId::Codex);
        assert_eq!(
            codex_simple.enabled_ids,
            vec![
                "gpt-6.2-astra".to_string(),
                "gpt-6.2-sol".to_string(),
                "gpt-6.1-terra".to_string(),
                "gpt-6-luna".to_string(),
                "deepseek-v4.1-flash".to_string(),
            ]
        );

        let wb_simple = state.effective_model_filter_for(AppId::WorkBuddy);
        assert_eq!(wb_simple.enabled_ids.first().map(String::as_str), Some("gemini-4-neon"));
        assert!(wb_simple.enabled_ids.iter().any(|id| id.starts_with("gemini-4-")));
        assert!(wb_simple.enabled_ids.iter().any(|id| id.starts_with("claude-")));
        assert!(wb_simple.enabled_ids.iter().any(|id| id.starts_with("gpt-")));
        assert!(wb_simple.enabled_ids.iter().any(|id| id == "deepseek-v4.1-flash"));

        // Switching back to Developer Mode restores original saved filters untouched
        state.ui_mode = UiMode::Developer;
        assert_eq!(
            state.effective_model_filter_for(AppId::Claude).enabled_ids,
            vec!["claude-opus-5-5".to_string(), "deepseek-v4.1-flash".to_string()]
        );
        assert_eq!(
            state.effective_model_filter_for(AppId::Antigravity).mode,
            ModelFilterMode::All
        );
    }

    #[test]
    fn simple_roster_keeps_latest_flagships_and_cost_effective_flash_fallback() {
        let available: HashSet<String> = [
            "gpt-6.3-astra",
            "gpt-6.2-astra",
            "gpt-6.2-sol",
            "gpt-6.1-sol",
            "gpt-6.1-terra",
            "gpt-6-sol",
            "gpt-6-astra",
            "gpt-6-luna",
            "gpt-5.6",
            "gpt-4o-mini",
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
            "claude-fable-5-2",
            "claude-opus-4-8",
            "claude-haiku-4-5",
            "claude-haiku-4-5-20251001",
            "gemini-4-neon",
            "gemini-4-carbon",
            "gemini-4-hydrogen",
            "gemini-3.8-flash",
            "gemini-3.5-flash",
            "gemini-3.1-flash-image",
            "deepseek-v4.1-flash",
            "deepseek-v4.1-flash-1214",
            "deepseek-v4.1-flash-1017",
            "deepseek-v4-flash",
            "deepseek-v4-pro",
            "gpt-4o-mini-tts",
            "whisper-1",
            "lyria-3.5",
            "grok-imagine-video-1.5",
        ]
        .iter()
        .map(|id| (*id).to_string())
        .collect();

        let claude = derive_latest_simple_roster(AppId::Claude, &available);
        assert_eq!(
            claude,
            vec![
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-haiku-5-5",
                "gpt-6.3-astra",
                "gpt-6.2-sol",
                "gpt-6.1-terra",
                "gpt-6-luna",
                "gemini-4-neon",
                "gemini-4-carbon",
                "gemini-4-hydrogen",
                "gemini-3.8-flash",
                "deepseek-v4.1-flash",
            ]
        );

        let codex = derive_latest_simple_roster(AppId::Codex, &available);
        assert_eq!(codex.first().map(String::as_str), Some("gpt-6.3-astra"));
        assert_eq!(codex[1], "gpt-6.2-sol");
        assert_eq!(codex[2], "gpt-6.1-terra");
        assert_eq!(codex[3], "gpt-6-luna");
        assert!(codex.contains(&"claude-opus-5-5".to_string()));
        assert!(codex.contains(&"gemini-4-neon".to_string()));
        assert!(codex.contains(&"gemini-3.8-flash".to_string()));
        assert!(codex.contains(&"deepseek-v4.1-flash".to_string()));
        assert!(!codex.iter().any(|id| id == "gpt-6.2-astra"));
        assert!(!codex.iter().any(|id| id == "claude-fable-5-2"));
        assert!(!codex.iter().any(|id| id == "deepseek-v4-flash"));
        assert!(!codex.iter().any(|id| id == "deepseek-v4.1-flash-1214"));

        let workbuddy = derive_latest_simple_roster(AppId::WorkBuddy, &available);
        assert_eq!(workbuddy.first().map(String::as_str), Some("gemini-4-neon"));
        assert!(workbuddy.contains(&"gpt-6.3-astra".to_string()));
        assert!(workbuddy.contains(&"claude-opus-5-5".to_string()));
        assert!(workbuddy.contains(&"deepseek-v4.1-flash".to_string()));

        let agy = derive_latest_simple_roster(AppId::Antigravity, &available);
        assert_eq!(
            agy,
            vec![
                "gemini-4-neon",
                "gemini-4-carbon",
                "gemini-4-hydrogen",
                "gemini-3.8-flash",
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-haiku-5-5",
            ]
        );
        assert!(derive_latest_simple_roster(AppId::DshTako, &available).is_empty());
    }

    #[test]
    fn derive_simple_roster_with_presets_follows_server_recommended_models_first() {
        let available: HashSet<String> = [
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-fable-5-2",
            "gpt-6.3-astra",
            "gpt-6.2-sol",
            "gpt-6.2-astra",
            "gemini-4-neon",
            "gemini-4-hydrogen",
            "gemini-4-carbon",
            "gemini-3.8-flash",
            "swe-2-1",
            "deepseek-v4.1-flash",
            "glm-5.4",
            "minimax-m4",
            "kimi-k3.1-pro",
            "grok-4.7",
        ]
        .iter()
        .map(|id| (*id).to_string())
        .collect();

        let presets = serde_json::json!({
            "desktop": {
                "antigravity": {
                    "featured_models": ["gemini-4-neon"],
                    "recommended_models": [
                        "gemini-4-neon",
                        "gemini-4-hydrogen",
                        "gemini-4-carbon",
                        "gemini-3.8-flash",
                        "claude-opus-5-5",
                        "claude-sonnet-5-5"
                    ]
                },
                "claude": {
                    "featured_models": ["claude-opus-5-5"],
                    "recommended_models": [
                        "claude-opus-5-5",
                        "claude-sonnet-5-5",
                        "claude-fable-5-2",
                        "gpt-6.3-astra",
                        "gemini-4-neon",
                        "gpt-6.2-sol",
                        "swe-2-1",
                        "deepseek-v4.1-flash",
                        "glm-5.4",
                        "minimax-m4",
                        "kimi-k3.1-pro",
                        "grok-4.7",
                        "not-in-catalog-model"
                    ]
                },
                "codex": {
                    "recommended_models": [
                        "gpt-6.3-astra",
                        "gpt-6.2-sol",
                        "gpt-6.2-astra",
                        "claude-opus-5-5",
                        "gemini-4-neon",
                        "swe-2-1",
                        "deepseek-v4.1-flash",
                        "glm-5.4",
                        "minimax-m4"
                    ]
                },
                "workbuddy": {
                    "recommended_models": [
                        "gemini-4-neon",
                        "claude-opus-5-5",
                        "gpt-6.3-astra",
                        "glm-5.4",
                        "minimax-m4",
                        "deepseek-v4.1-flash",
                        "swe-2-1"
                    ]
                }
            }
        });

        // Antigravity follows recommended_models (including gemini-3.8-flash)
        assert_eq!(
            derive_simple_roster_with_presets(AppId::Antigravity, &available, Some(&presets)),
            vec![
                "gemini-4-neon",
                "gemini-4-hydrogen",
                "gemini-4-carbon",
                "gemini-3.8-flash",
                "claude-opus-5-5",
                "claude-sonnet-5-5",
            ]
        );

        // Claude groups native family first while keeping all cost-effective models in server order
        assert_eq!(
            derive_simple_roster_with_presets(AppId::Claude, &available, Some(&presets)),
            vec![
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-fable-5-2",
                "gpt-6.3-astra",
                "gpt-6.2-sol",
                "gemini-4-neon",
                "swe-2-1",
                "deepseek-v4.1-flash",
                "glm-5.4",
                "minimax-m4",
                "kimi-k3.1-pro",
                "grok-4.7",
            ]
        );

        // Codex folds older gpt-6.2-astra (#84) while retaining cost-effective models
        assert_eq!(
            derive_simple_roster_with_presets(AppId::Codex, &available, Some(&presets)),
            vec![
                "gpt-6.3-astra",
                "gpt-6.2-sol",
                "claude-opus-5-5",
                "gemini-4-neon",
                "swe-2-1",
                "deepseek-v4.1-flash",
                "glm-5.4",
                "minimax-m4",
            ]
        );

        // WorkBuddy keeps Gemini -> GPT -> Claude -> cost-effective models in server order
        assert_eq!(
            derive_simple_roster_with_presets(AppId::WorkBuddy, &available, Some(&presets)),
            vec![
                "gemini-4-neon",
                "gpt-6.3-astra",
                "claude-opus-5-5",
                "glm-5.4",
                "minimax-m4",
                "deepseek-v4.1-flash",
                "swe-2-1",
            ]
        );
    }

    #[test]
    fn simple_roster_auto_picks_future_versions_without_client_release() {
        let available: HashSet<String> = [
            "gpt-7.1-astra",
            "gpt-6.3-astra",
            "gpt-6.4-sol",
            "gpt-6.2-sol",
            "claude-opus-6-1",
            "claude-opus-5-5",
            "gemini-5-neon",
            "gemini-4-neon",
            "deepseek-v5-flash",
            "deepseek-v4.1-flash",
        ]
        .iter()
        .map(|id| (*id).to_string())
        .collect();
        let codex = derive_latest_simple_roster(AppId::Codex, &available);
        assert_eq!(
            &codex[..3],
            ["gpt-7.1-astra", "gpt-6.4-sol", "claude-opus-6-1"]
        );
        assert!(codex.contains(&"gemini-5-neon".to_string()));
        assert!(codex.contains(&"deepseek-v5-flash".to_string()));
        assert!(!codex.contains(&"deepseek-v4.1-flash".to_string()));
    }

    #[test]
    fn simple_mode_uses_cloud_roster_over_stale_presets() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut state = SwitchState::default_for(&paths);
        state.ui_mode = UiMode::Simple;
        let presets = serde_json::json!({
            "desktop": {
                "codex": {
                    "featured_models": ["gpt-6.2-sol", "gpt-6.2-astra", "gpt-6.1-sol"]
                }
            }
        });
        let roster = vec![
            "gpt-6.3-astra".to_string(),
            "gpt-6.2-sol".to_string(),
            "claude-opus-5-5".to_string(),
            "gemini-4-neon".to_string(),
        ];
        let filter =
            state.effective_model_filter_with_catalog(AppId::Codex, Some(&presets), Some(&roster));
        assert_eq!(filter.mode, ModelFilterMode::Custom);
        assert_eq!(filter.enabled_ids, roster);

        // Without a roster (offline first launch) the server preset still applies
        // and #84 Codex series collapsing still folds older generations.
        let fallback = state.effective_model_filter_with_catalog(AppId::Codex, Some(&presets), None);
        assert!(fallback.enabled_ids.iter().any(|id| id == "gpt-6.2-astra"));
        assert!(!fallback.enabled_ids.iter().any(|id| id == "gpt-6.1-sol"));
    }

    #[test]
    fn simple_roster_handles_dotted_gemini_and_three_part_dated_claude_snapshots() {
        let available: HashSet<String> = [
            "claude-opus-5-5",
            "claude-opus-5-20260501",
            "claude-sonnet-5-5",
            "claude-sonnet-4-20250514",
            "claude-haiku-5-5",
            "gemini-4-neon",
            "gemini-4.5-neon",
            "gemini-4-carbon",
            "gemini-4-5-carbon",
            "gemini-4-hydrogen",
            "gemini-5.1-hydrogen",
        ]
        .iter()
        .map(|id| (*id).to_string())
        .collect();

        let claude = derive_latest_simple_roster(AppId::Claude, &available);
        assert_eq!(
            claude,
            vec![
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-haiku-5-5",
                "gemini-4.5-neon",
                "gemini-4-5-carbon",
                "gemini-5.1-hydrogen",
            ]
        );
    }

    #[test]
    fn server_pinned_and_recommended_presets_inject_into_simple_recommended_and_custom_pickers_with_dismissal() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut state = SwitchState::default_for(&paths);

        let presets = serde_json::json!({
            "desktop": {
                "claude": {
                    "featured_models": ["claude-opus-6-0", "claude-opus-5-5", "claude-sonnet-5-5"],
                    "recommended_models": ["claude-opus-6-0", "claude-opus-5-5", "gpt-6.5-sol"],
                    "pinned_models": ["claude-opus-6-0"]
                }
            }
        });

        // 1. Simple Mode prioritizes server `recommended_models` (with pinned ahead),
        //    and falls back to `featured_models` when `recommended_models` is omitted.
        state.ui_mode = UiMode::Simple;
        let simple = state.effective_model_filter_with_presets(AppId::Claude, Some(&presets));
        assert_eq!(
            simple.enabled_ids,
            vec!["claude-opus-6-0", "claude-opus-5-5", "gpt-6.5-sol"]
        );
        let featured_only_presets = serde_json::json!({
            "desktop": {
                "claude": {
                    "featured_models": ["claude-opus-6-0", "claude-opus-5-5", "claude-sonnet-5-5"]
                }
            }
        });
        let simple_featured =
            state.effective_model_filter_with_presets(AppId::Claude, Some(&featured_only_presets));
        assert_eq!(
            simple_featured.enabled_ids,
            vec!["claude-opus-6-0", "claude-opus-5-5", "claude-sonnet-5-5"]
        );

        // 2. Developer Recommended Mode uses server recommended_models instead of hardcoded static array.
        state.ui_mode = UiMode::Developer;
        state.model_filters.claude = ClientModelFilter::default_claude();
        let rec = state.effective_model_filter_with_presets(AppId::Claude, Some(&presets));
        assert_eq!(
            rec.enabled_ids,
            vec!["claude-opus-6-0", "claude-opus-5-5", "gpt-6.5-sol"]
        );

        // 3. Developer Custom Mode ALSO receives newly server-pinned `claude-opus-6-0` prepended!
        state.model_filters.claude = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec!["claude-opus-5-5".to_string()],
        };
        let custom_injected =
            state.effective_model_filter_with_presets(AppId::Claude, Some(&presets));
        assert_eq!(
            custom_injected.enabled_ids,
            vec!["claude-opus-6-0".to_string(), "claude-opus-5-5".to_string()]
        );

        // 4. If the user explicitly unchecks `claude-opus-6-0` and saves Custom filter,
        // dismissal is recorded and respected on subsequent evaluations, while a future
        // brand-new pinned model (`claude-opus-6-1`) still injects cleanly!
        let user_unchecked = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec!["claude-opus-5-5".to_string()],
        };
        state.record_pinned_dismissals_on_custom_save(
            AppId::Claude,
            &user_unchecked,
            Some(&presets),
        );
        state.model_filters.claude = user_unchecked;
        let after_dismiss =
            state.effective_model_filter_with_presets(AppId::Claude, Some(&presets));
        assert_eq!(after_dismiss.enabled_ids, vec!["claude-opus-5-5".to_string()]);

        let next_wave_presets = serde_json::json!({
            "desktop": {
                "claude": {
                    "pinned_models": ["claude-opus-6-1", "claude-opus-6-0"]
                }
            }
        });
        let next_wave =
            state.effective_model_filter_with_presets(AppId::Claude, Some(&next_wave_presets));
        assert_eq!(
            next_wave.enabled_ids,
            vec!["claude-opus-6-1".to_string(), "claude-opus-5-5".to_string()]
        );

        // Codex simple mode collapses a server featured list to the latest of
        // each series. A saved custom selection of an older model is not rewritten.
        let codex_presets = serde_json::json!({
            "desktop": {
                "codex": {
                    "featured_models": [
                        "gpt-6.3-astra",
                        "gpt-6.2-astra",
                        "gpt-6.2-sol",
                        "gpt-6.1-sol",
                        "gpt-6.1-terra",
                        "gpt-6-luna",
                        "swe-2-1"
                    ]
                }
            }
        });
        state.ui_mode = UiMode::Simple;
        let codex_simple =
            state.effective_model_filter_with_presets(AppId::Codex, Some(&codex_presets));
        assert_eq!(
            codex_simple.enabled_ids,
            vec![
                "gpt-6.3-astra".to_string(),
                "gpt-6.2-sol".to_string(),
                "gpt-6.1-terra".to_string(),
                "gpt-6-luna".to_string(),
                "swe-2-1".to_string(),
            ]
        );
        state.ui_mode = UiMode::Developer;
        state.model_filters.codex = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec!["gpt-6.1-sol".to_string()],
        };
        let saved_older =
            state.effective_model_filter_with_presets(AppId::Codex, Some(&codex_presets));
        assert_eq!(saved_older.enabled_ids, vec!["gpt-6.1-sol".to_string()]);
    }

    #[test]
    fn persisted_catalog_strictly_isolates_accounts_and_writes_secret_mode() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let base_url = "https://catalog.tako.example";

        let key_a = "cr_account_a_11112222";
        let key_b = "cr_account_b_33334444";
        let key_c = "cr_account_c_55556666";
        let agy_key = "cr_agy_dedicated_7777";

        let tag_a = catalog_credential_tag(key_a);
        let tag_b = catalog_credential_tag(key_b);
        let tag_c = catalog_credential_tag(key_c);
        let tag_agy = catalog_credential_tag(agy_key);

        // Deterministic SHA-256 fingerprint matches key_profile_id.
        assert_eq!(tag_a, key_profile_id(key_a));
        assert_eq!(catalog_credential_tag("   "), "anon");
        assert_ne!(tag_a, tag_b);

        let anon_body = serde_json::json!({
            "models": [{"id": "anon-model"}],
            "client_presets": {
                "desktop": {
                    "claude": {"featured_models": ["claude-anon-1"]}
                }
            }
        });
        let acct_a_body = serde_json::json!({
            "models": [{"id": "acct-a-model"}],
            "client_presets": {
                "desktop": {
                    "claude": {"featured_models": ["claude-acct-a-1"]},
                    "antigravity": {"featured_models": ["gemini-acct-a"]}
                }
            }
        });
        let agy_body = serde_json::json!({
            "models": [{"id": "agy-only-model"}],
            "client_presets": {
                "desktop": {
                    "antigravity": {"featured_models": ["gemini-agy-dedicated"]}
                }
            }
        });

        write_persisted_catalog_bucket(&paths, base_url, "anon", Some("e-anon".into()), anon_body)
            .unwrap();
        write_persisted_catalog_bucket(&paths, base_url, &tag_a, Some("e-a".into()), acct_a_body)
            .unwrap();
        write_persisted_catalog_bucket(&paths, base_url, &tag_agy, Some("e-agy".into()), agy_body)
            .unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(paths.catalog_cache_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "catalog-cache.json must be owner-only (0600)");
        }

        // Logged-in account A gets A's bucket even when anon exists.
        let hit_a = read_any_persisted_catalog_body(&paths, base_url, Some(&tag_a)).unwrap();
        assert_eq!(hit_a["models"][0]["id"], "acct-a-model");

        // Logged-in account C (missing bucket) falls back to anon, never to A.
        let hit_c_anon = read_any_persisted_catalog_body(&paths, base_url, Some(&tag_c)).unwrap();
        assert_eq!(hit_c_anon["models"][0]["id"], "anon-model");

        // Logged-out reads only anon.
        let hit_logged_out = read_any_persisted_catalog_body(&paths, base_url, None).unwrap();
        assert_eq!(hit_logged_out["models"][0]["id"], "anon-model");

        // Remove anon: neither logged-out nor account B/C may ever read account A's bucket!
        assert!(remove_persisted_catalog_bucket(&paths, base_url, "anon").unwrap());
        assert!(read_any_persisted_catalog_body(&paths, base_url, None).is_none());
        assert!(read_any_persisted_catalog_body(&paths, base_url, Some(&tag_b)).is_none());
        assert!(read_any_persisted_catalog_body(&paths, base_url, Some(&tag_c)).is_none());

        // effective_model_filter_for_paths scopes Claude to main key and Antigravity to agy_api_key.
        save_switch_auth(&paths, Some(key_a), None, Some("manual_key")).unwrap();
        let mut state = SwitchState::default_for(&paths);
        state.base_url = base_url.to_string();
        state.ui_mode = UiMode::Simple;
        state.agy_api_key = Some(agy_key.to_string());
        save_switch_state(&paths, &state).unwrap();

        assert_eq!(
            state.effective_model_filter_for_paths(&paths, AppId::Claude).enabled_ids,
            vec!["claude-acct-a-1".to_string()]
        );
        assert_eq!(
            state.effective_model_filter_for_paths(&paths, AppId::Antigravity).enabled_ids,
            vec!["gemini-agy-dedicated".to_string()]
        );

        // Switch to account B (no bucket, no anon): falls back to built-in defaults, never account A.
        save_switch_auth(&paths, Some(key_b), None, Some("manual_key")).unwrap();
        let claude_b = state.effective_model_filter_for_paths(&paths, AppId::Claude);
        assert!(!claude_b.enabled_ids.iter().any(|id| id == "claude-acct-a-1"));

        // Pruning orphan/evicted buckets drops key_a while keeping agy_key and anon.
        write_persisted_catalog_bucket(
            &paths,
            base_url,
            "anon",
            None,
            serde_json::json!({"models": [{"id": "anon-kept"}]}),
        )
        .unwrap();
        let removed = prune_orphan_catalog_buckets(&paths, &[key_a]);
        assert!(removed.iter().any(|(_, tag)| tag == &tag_a));
        assert!(read_persisted_catalog_bucket(&paths, base_url, &tag_a).is_none());
        assert!(read_persisted_catalog_bucket(&paths, base_url, &tag_agy).is_some());
        assert!(read_persisted_catalog_bucket(&paths, base_url, "anon").is_some());
    }

    #[test]
    fn proxy_mode_migration_and_bypass_system_proxy_backward_compatibility() {
        // 1. Fresh install (no state.json) defaults to Auto + compat bypassSystemProxy=true.
        let tmp_fresh = TempDir::new().unwrap();
        let fresh_paths = AppPaths::for_test(tmp_fresh.path());
        let fresh = read_switch_state(&fresh_paths);
        assert_eq!(fresh.proxy_mode, ProxyMode::Auto);
        assert!(fresh.bypass_system_proxy);

        // 2. Legacy state.json with bypassSystemProxy=false (no proxyMode) -> System (preserves user pref).
        let tmp_sys = TempDir::new().unwrap();
        let sys_paths = AppPaths::for_test(tmp_sys.path());
        let legacy_sys = serde_json::json!({
            "baseUrl": "https://tako.shiroha.tech",
            "manifestUrl": DEFAULT_MANIFEST_URL,
            "fallbackManifestUrl": DEFAULT_FALLBACK_MANIFEST_URL,
            "autoCheckUpdates": true,
            "bypassSystemProxy": false,
            "mcp": McpToolsConfig::default(),
        });
        write_atomic(
            &sys_paths.state_path(),
            serde_json::to_string(&legacy_sys).unwrap().as_bytes(),
            false,
        )
        .unwrap();
        let loaded_sys = read_switch_state(&sys_paths);
        assert_eq!(loaded_sys.proxy_mode, ProxyMode::System);
        assert!(!loaded_sys.bypass_system_proxy);

        // 3. Legacy state.json with bypassSystemProxy=true (no proxyMode) -> Direct (preserves user pref).
        let tmp_dir = TempDir::new().unwrap();
        let dir_paths = AppPaths::for_test(tmp_dir.path());
        let legacy_dir = serde_json::json!({
            "baseUrl": "https://tako.shiroha.tech",
            "manifestUrl": DEFAULT_MANIFEST_URL,
            "fallbackManifestUrl": DEFAULT_FALLBACK_MANIFEST_URL,
            "autoCheckUpdates": true,
            "bypassSystemProxy": true,
            "mcp": McpToolsConfig::default(),
        });
        write_atomic(
            &dir_paths.state_path(),
            serde_json::to_string(&legacy_dir).unwrap().as_bytes(),
            false,
        )
        .unwrap();
        let loaded_dir = read_switch_state(&dir_paths);
        assert_eq!(loaded_dir.proxy_mode, ProxyMode::Direct);
        assert!(loaded_dir.bypass_system_proxy);

        // 4. Modern state with explicit proxyMode syncs bypassSystemProxy and roundtrips cleanly.
        let mut st = loaded_dir;
        st.set_proxy_mode(ProxyMode::Auto);
        save_switch_state(&dir_paths, &st).unwrap();
        let re_auto = read_switch_state(&dir_paths);
        assert_eq!(re_auto.proxy_mode, ProxyMode::Auto);
        assert!(re_auto.bypass_system_proxy);

        st.set_proxy_mode(ProxyMode::System);
        save_switch_state(&dir_paths, &st).unwrap();
        let re_sys = read_switch_state(&dir_paths);
        assert_eq!(re_sys.proxy_mode, ProxyMode::System);
        assert!(!re_sys.bypass_system_proxy);

        // 5. Legacy direct mutation of `bypass_system_proxy` reconciles `proxy_mode` on save.
        let mut legacy_mut = re_sys;
        legacy_mut.bypass_system_proxy = true;
        save_switch_state(&dir_paths, &legacy_mut).unwrap();
        let re_dir = read_switch_state(&dir_paths);
        assert_eq!(re_dir.proxy_mode, ProxyMode::Direct);
        assert!(re_dir.bypass_system_proxy);
    }

    #[test]
    fn read_main_api_id_backfills_from_active_saved_key_when_top_level_missing() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let key = "cr_active_saved_only_uid";
        let key_id = key_profile_id(key);
        let raw = serde_json::json!({
            "apiKey": key,
            "activeKeyId": key_id,
            "savedKeys": [
                {
                    "id": key_id,
                    "apiKey": key,
                    "apiId": "7788",
                    "authSource": "manual_key"
                }
            ]
        });
        write_atomic(
            &paths.auth_path(),
            serde_json::to_string(&raw).unwrap().as_bytes(),
            true,
        )
        .unwrap();

        let normalized = read_switch_auth(&paths);
        assert_eq!(normalized.api_id.as_deref(), Some("7788"));
        assert_eq!(normalized.auth_source.as_deref(), Some("manual_key"));
        assert_eq!(read_main_api_id(&paths).as_deref(), Some("7788"));
    }

    #[test]
    fn normalized_remote_hub_url_preserves_subpath_and_validates_scheme() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut state = SwitchState::default_for(&paths);

        assert_eq!(
            state.normalized_remote_hub_url_with_env(None),
            "https://tako.shiroha.tech/hub"
        );
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("  https://tako.shiroha.tech/hub///  ")),
            "https://tako.shiroha.tech/hub"
        );

        state.remote_hub_url = Some("https://tako.shiroha.tech/hub-preview///".to_string());
        assert_eq!(
            state.normalized_remote_hub_url_with_env(None),
            "https://tako.shiroha.tech/hub-preview"
        );
        // 非法 scheme、query、fragment、userinfo 或畸形 URL 自动回落
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("ftp://tako.shiroha.tech/hub")),
            "https://tako.shiroha.tech/hub-preview"
        );
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("javascript:alert(1)")),
            "https://tako.shiroha.tech/hub-preview"
        );
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("https://tako.shiroha.tech/hub?foo=1")),
            "https://tako.shiroha.tech/hub-preview"
        );
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("https://tako.shiroha.tech/hub#top")),
            "https://tako.shiroha.tech/hub-preview"
        );
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("https://user:pass@tako.shiroha.tech/hub")),
            "https://tako.shiroha.tech/hub-preview"
        );
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("https://user@tako.shiroha.tech/hub")),
            "https://tako.shiroha.tech/hub-preview"
        );
        state.remote_hub_url = Some("https://bad host/hub".to_string());
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("wss://tako.shiroha.tech/hub")),
            "https://tako.shiroha.tech/hub"
        );
    }

    #[test]
    fn legacy_v24x_state_auth_and_gateway_endpoint_json_deserialize_losslessly() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.switch_dir()).unwrap();

        // Real v2.4.x camelCase state.json missing optional fields
        fs::write(
            paths.state_path(),
            r#"{
                "baseUrl": "https://custom.tako.example",
                "manifestUrl": "https://dl.lven.asia/tako-switch/manifest.json",
                "fallbackManifestUrl": "https://raw.githubusercontent.com/tako-dev/tako-switch/main/manifest/manifest.json",
                "autoCheckUpdates": false,
                "preferChineseUi": false,
                "bypassSystemProxy": false,
                "mcp": {
                    "image": true,
                    "video": false,
                    "audio": true,
                    "search": true,
                    "consult": true
                }
            }"#,
        )
        .unwrap();
        let state = read_switch_state(&paths);
        assert_eq!(state.normalized_base_url(), "https://custom.tako.example");
        assert!(!state.auto_check_updates);
        assert!(!state.prefer_chinese_ui);
        assert!(!state.bypass_system_proxy);
        assert!(state.mcp.image);
        assert!(!state.mcp.video);

        // Real v2.4.x camelCase auth.json
        fs::write(
            paths.auth_path(),
            r#"{
                "apiKey": "cr_legacy_v24_user_key",
                "apiId": "1024",
                "authSource": "oauth"
            }"#,
        )
        .unwrap();
        assert_eq!(
            read_main_api_key(&paths).as_deref(),
            Some("cr_legacy_v24_user_key")
        );
        assert_eq!(read_main_api_id(&paths).as_deref(), Some("1024"));

        // Minimal v2.4.x gateway-endpoint.json
        let gw_ep = paths.switch_dir().join("gateway-endpoint.json");
        fs::write(&gw_ep, r#"{"port":18422,"preferred":18419}"#).unwrap();
        assert_eq!(crate::agy_proxy::sync_active_gateway_port(&paths), 18422);
    }
}
