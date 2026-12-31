pub mod adapters;
pub mod agy_proxy;
pub mod agy_stop_hook;
pub mod stop_guard;
pub mod stop_guard_judge;
pub mod announcements;
pub mod auth;
mod catalog_sync;
pub mod cli_tools;
pub mod client_monitor;
pub mod cloud_seats;
pub mod config;
mod context_limits;
pub mod edgeone;
pub mod edgeone_sites;
pub mod extensions;
pub mod growth;
pub mod ide_plugins;
pub mod installer;
pub mod keep_awake;
pub mod manifest;
pub mod local_sync;
pub mod mcp_bridge;
pub mod mcp_server;
pub mod module_host;
pub mod network;
pub mod doctor_chat;
pub(crate) mod doctor_chat_handlers;
pub mod doctor_harness;
pub mod gateway;
#[cfg(test)]
mod gateway_e2e_tests;
pub mod ipc_wave234;
pub mod kernel_hotswap;
pub mod migration;
pub mod pack_registry;
pub mod plan_types;
pub mod plans;
pub mod rollout_telemetry;
pub mod swap_helper;
pub mod usage_ledger;
pub mod remote_bridge;
pub mod remote_control;
pub mod session_mesh;
pub mod telemetry;
pub mod window_lifecycle;
pub mod worktree_approval;
pub mod win_quiet;

use adapters::{
    get_adapter, snapshot_app, AppId, AppMode, AppSnapshot, DesktopAppAdapter, DiagnosticResult,
};
use auth::{
    add_saved_key as auth_add_saved_key, build_local_account_status,
    detect_invite_hint_for_paths, fetch_account_status, format_usd, list_saved_key_summaries,
    login_with_key as auth_login_with_key, logout as auth_logout, open_external_url,
    read_balance_cache, read_clipboard_invite_code_local, read_install_invite_code,
    register_account as auth_register_account, remove_saved_key as auth_remove_saved_key,
    rename_saved_key_alias as auth_rename_saved_key_alias, start_oauth_login_with_fallback,
    switch_saved_key as auth_switch_saved_key, AccountStatus, InviteHint, RegisterRequirements,
};
use config::{
    read_switch_state, save_switch_state, AppPaths, McpToolsConfig, SwitchState,
};
use installer::InstallOutcome;
use manifest::{
    compute_updates, compute_updates_from_snapshots, fetch_manifest, load_cached_manifest,
    resolve_platform_artifact, supported_platform_keys, AppUpdateStatus, Manifest,
    ManifestCheckResult,
};
use serde::{Deserialize, Serialize};
use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt as AutostartManagerExt;
use tauri_plugin_updater::UpdaterExt;
use tokio::sync::Mutex;

pub(crate) const TRAY_ID: &str = "main-tray";
const SELF_UPDATE_GATEWAY_ENDPOINT: &str =
    "https://tako.shiroha.tech/tako-switch/updater.json";
const SELF_UPDATE_OSS_ENDPOINT: &str =
    "https://dl.lven.asia/tako-switch/latest.json";
const SELF_UPDATE_GITHUB_ENDPOINT: &str =
    "https://github.com/tako-dev/tako-switch/releases/latest/download/latest.json";
const SELF_UPDATE_BG_INTERVAL_SECS: u64 = 1800;
const SELF_UPDATE_OSS_CACHE_BUCKET_SECS: u64 = 120;
const UI_PATCH_IDLE_SYNC_INTERVAL_SECS: u64 = 20;
/// Upper bound for waiting on another UI patch/restore operation before surfacing a readable
/// "busy" error instead of blocking a worker thread forever (e.g. after repeated clicks).
const UI_PATCH_LOCK_WAIT_TIMEOUT_SECS: u64 = 180;

static UI_PATCH_OP_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();

fn ui_patch_op_lock() -> &'static std::sync::Mutex<()> {
    UI_PATCH_OP_LOCK.get_or_init(|| std::sync::Mutex::new(()))
}

/// Acquire the global UI patch lock with a bounded wait. A poisoned lock is recovered (a
/// previous panic must never permanently wedge localization), and a timeout returns a readable
/// error instead of hanging forever.
fn acquire_ui_patch_op_lock(
    timeout: std::time::Duration,
) -> Result<std::sync::MutexGuard<'static, ()>, String> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match ui_patch_op_lock().try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                if std::time::Instant::now() >= deadline {
                    return Err(
                        "另一个界面汉化/还原任务仍在进行中，请稍候再试".to_string()
                    );
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
}

/// Non-blocking lock attempt that also recovers poisoned locks (used by background auto-sync,
/// which must silently skip when a manual operation is already in progress).
fn try_acquire_ui_patch_op_lock() -> Option<std::sync::MutexGuard<'static, ()>> {
    match ui_patch_op_lock().try_lock() {
        Ok(guard) => Some(guard),
        Err(std::sync::TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

/// Convert an internal UI patch error into a user-readable message (unwrapping the structured
/// permission-block payload when present).
pub(crate) fn readable_ui_patch_error(err: &str) -> String {
    adapters::parse_ui_patch_block_error(err)
        .map(|p| p.message)
        .unwrap_or_else(|| err.to_string())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoUiSyncReport {
    pub updated: Vec<AppId>,
    pub deferred_running: Vec<AppId>,
    pub failed: Vec<(AppId, String)>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPatchFailureEvent {
    pub app_id: AppId,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPatchAutoSyncEvent {
    pub updated_apps: Vec<AppId>,
    pub deferred_running_apps: Vec<AppId>,
    #[serde(default)]
    pub failures: Vec<UiPatchFailureEvent>,
}

pub struct InstallGuard {
    cancels: std::sync::Mutex<
        std::collections::HashMap<AppId, std::sync::Arc<std::sync::atomic::AtomicBool>>,
    >,
    install_step_lock: Mutex<()>,
}

impl Default for InstallGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl InstallGuard {
    pub fn new() -> Self {
        Self {
            cancels: std::sync::Mutex::new(std::collections::HashMap::new()),
            install_step_lock: Mutex::new(()),
        }
    }

    /// Registers an active download/install task for `app_id`.
    /// Allows different apps to download concurrently while rejecting duplicate calls
    /// for the same `app_id`.
    fn try_begin(&self, app_id: AppId) -> Result<std::sync::Arc<std::sync::atomic::AtomicBool>, String> {
        let cancel_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut map = self
            .cancels
            .lock()
            .map_err(|_| "安装状态锁异常，请重试".to_string())?;
        if map.contains_key(&app_id) {
            return Err(format!("{} 正在下载或安装中", app_id.display_name()));
        }
        map.insert(app_id, cancel_flag.clone());
        Ok(cancel_flag)
    }

    fn cancel(&self, app_id: AppId) {
        if let Ok(map) = self.cancels.lock() {
            if let Some(flag) = map.get(&app_id) {
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    fn finish(&self, app_id: AppId) {
        if let Ok(mut map) = self.cancels.lock() {
            map.remove(&app_id);
        }
    }
}

struct InstallTaskPermit<'a> {
    guard: &'a InstallGuard,
    app_id: AppId,
}

impl Drop for InstallTaskPermit<'_> {
    fn drop(&mut self) {
        self.guard.finish(self.app_id);
    }
}

pub struct CachedAccount(std::sync::Mutex<Option<AccountStatus>>);

#[derive(Clone)]
struct SelfUpdateInstallTelemetryCtx {
    paths: Option<AppPaths>,
    from_version: String,
    to_version: String,
    source: String,
    started_at: std::time::Instant,
}

/// Coordinates at-most-once `self_update_install_done(ok=true)` telemetry across
/// Windows (`UpdaterBuilder::on_before_exit`, invoked before `std::process::exit(0)`)
/// and macOS/Linux (post-`Update::install` path before `app.restart()`).
#[derive(Default)]
struct SelfUpdatePreExitHook {
    active: std::sync::Mutex<Option<SelfUpdateInstallTelemetryCtx>>,
    reported_ok: std::sync::atomic::AtomicBool,
}

impl SelfUpdatePreExitHook {
    fn arm(&self, ctx: SelfUpdateInstallTelemetryCtx) {
        self.reported_ok
            .store(false, std::sync::atomic::Ordering::Release);
        if let Ok(mut guard) = self.active.lock() {
            *guard = Some(ctx);
        }
    }

    fn disarm(&self) {
        if let Ok(mut guard) = self.active.lock() {
            *guard = None;
        }
    }

    fn try_claim_ok_report(&self) -> bool {
        !self
            .reported_ok
            .swap(true, std::sync::atomic::Ordering::AcqRel)
    }

    fn flush_on_before_exit(&self) {
        self.flush_on_before_exit_with(|ctx, duration_ms| {
            if let Some(ref paths) = ctx.paths {
                telemetry::track_self_update_install_done_blocking(
                    paths,
                    true,
                    &ctx.from_version,
                    &ctx.to_version,
                    &ctx.source,
                    duration_ms,
                    None,
                );
            }
        });
    }

    fn flush_on_before_exit_with<F>(&self, emit: F)
    where
        F: FnOnce(&SelfUpdateInstallTelemetryCtx, u64),
    {
        let ctx = self.active.lock().ok().and_then(|mut guard| guard.take());
        let Some(ctx) = ctx else {
            return;
        };
        if !self.try_claim_ok_report() {
            return;
        }
        let duration_ms = ctx.started_at.elapsed().as_millis() as u64;
        emit(&ctx, duration_ms);
    }
}

#[derive(Clone)]
struct PendingSelfUpdateEntry {
    update: tauri_plugin_updater::Update,
    source: String,
    pre_exit_hook: std::sync::Arc<SelfUpdatePreExitHook>,
}

pub struct PendingSelfUpdate(Mutex<Option<PendingSelfUpdateEntry>>);

pub struct TrayUpdateNotice(std::sync::Mutex<Option<String>>);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfUpdateCheckResult {
    pub available: bool,
    pub version: Option<String>,
    pub notes: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPatchProgressEvent {
    pub scope: String,
    pub action: String,
    pub stage: String,
    pub percent: u8,
    pub message: String,
    pub current_app: Option<AppId>,
}

fn ui_patch_app_label(app_id: AppId) -> &'static str {
    match app_id {
        AppId::Claude => "Claude Desktop",
        AppId::Codex => "Codex",
        AppId::Antigravity => "Antigravity",
        AppId::DshTako => "DeepSeek",
        AppId::WorkBuddy => "WorkBuddy",
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SelfUpdateProgressEvent {
    stage: String,
    downloaded: u64,
    total: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardPayload {
    pub account: AccountStatus,
    pub state: SwitchState,
    pub apps: Vec<AppSnapshot>,
    pub cached_manifest: Option<Manifest>,
    #[serde(default)]
    pub cached_updates: Vec<AppUpdateStatus>,
    pub local_gateway_healthy: bool,
    pub local_gateway_url: String,
    pub app_version: String,
    pub os: String,
    pub arch: String,
    #[serde(default)]
    pub ui_patch_prompts: Vec<adapters::UiPatchPermissionPrompt>,
}

fn deserialize_nullable_u64<'de, D>(deserializer: D) -> Result<Option<Option<u64>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<u64>::deserialize(deserializer)?))
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    pub base_url: Option<String>,
    pub agy_api_key: Option<String>,
    pub manifest_url: Option<String>,
    pub fallback_manifest_url: Option<String>,
    pub release_channel: Option<config::ReleaseChannel>,
    pub auto_check_updates: Option<bool>,
    pub codex_default_pure_view: Option<bool>,
    pub gateway_display_name: Option<String>,
    pub gateway_display_subtitle: Option<String>,
    pub prefer_chinese_ui: Option<bool>,
    pub agy_feedback_preset: Option<bool>,
    pub show_tray_balance: Option<bool>,
    pub bypass_system_proxy: Option<bool>,
    pub proxy_mode: Option<config::ProxyMode>,
    pub telemetry_enabled: Option<bool>,
    pub auto_launch_at_login: Option<bool>,
    pub ui_density: Option<config::UiDensity>,
    pub theme_pref: Option<config::ThemePref>,
    pub mcp: Option<McpToolsConfig>,
    pub hidden_apps: Option<Vec<AppId>>,
    pub workbuddy_default_model: Option<String>,
    pub claude_workspace_mode: Option<config::ClaudeWorkspaceMode>,
    pub claude_permission_mode: Option<config::ClaudePermissionMode>,
    pub hide_growth_card: Option<bool>,
    pub home_entry_view: Option<config::HomeEntryView>,
    pub home_entry_order: Option<Vec<config::HomeEntryGroup>>,
    pub desktop_app_order: Option<Vec<AppId>>,
    pub ide_plugin_order: Option<Vec<config::IdePluginId>>,
    pub selected_ide_editor: Option<config::IdeEditorId>,
    pub ui_mode: Option<config::UiMode>,
    pub ui_mode_selected: Option<bool>,
    pub preferred_terminal: Option<String>,
    pub cli_work_dir: Option<String>,
    pub read_announcement_ids: Option<Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_u64")]
    pub max_context_window: Option<Option<u64>>,
    pub series_overrides: Option<std::collections::BTreeMap<String, u64>>,
    pub model_overrides: Option<std::collections::BTreeMap<String, u64>>,
}

fn current_cached_account(app: &AppHandle, paths: &AppPaths) -> Option<AccountStatus> {
    if let Some(cache) = app.try_state::<CachedAccount>() {
        if let Ok(guard) = cache.0.lock() {
            if let Some(ref st) = *guard {
                return Some(st.clone());
            }
        }
    }
    read_balance_cache(paths).map(|c| c.status)
}

fn current_tray_update_version(app: &AppHandle) -> Option<String> {
    app.try_state::<TrayUpdateNotice>()
        .and_then(|st| st.0.lock().ok().and_then(|g| g.clone()))
        .filter(|v| v != env!("CARGO_PKG_VERSION"))
}

fn set_tray_update_version(app: &AppHandle, version: Option<String>) {
    if let Some(st) = app.try_state::<TrayUpdateNotice>() {
        if let Ok(mut guard) = st.0.lock() {
            *guard = version;
        }
    }
}

fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?.trim();
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

fn choose_self_update_endpoints(
    oss_ver: Option<(u64, u64, u64)>,
    gh_ver: Option<(u64, u64, u64)>,
) -> (&'static str, Vec<&'static str>) {
    match (oss_ver, gh_ver) {
        (Some(o), Some(g)) if g > o => (
            "github",
            vec![SELF_UPDATE_GITHUB_ENDPOINT, SELF_UPDATE_OSS_ENDPOINT],
        ),
        (None, Some(_)) => (
            "github",
            vec![SELF_UPDATE_GITHUB_ENDPOINT, SELF_UPDATE_OSS_ENDPOINT],
        ),
        _ => (
            "oss",
            vec![SELF_UPDATE_OSS_ENDPOINT, SELF_UPDATE_GITHUB_ENDPOINT],
        ),
    }
}

/// Append a coarse 2-minute time-bucket query parameter (`_cb=<unix_secs / 120>`) to
/// the China CDN `latest.json` endpoint so clients bypass stale multi-hour CDN edge
/// caches while keeping origin-pull load bounded to at most one miss per 2-minute window.
fn build_oss_self_update_endpoint_for_timestamp(unix_secs: u64) -> String {
    let bucket = unix_secs / SELF_UPDATE_OSS_CACHE_BUCKET_SECS;
    format!("{SELF_UPDATE_OSS_ENDPOINT}?_cb={bucket}")
}

fn build_oss_self_update_endpoint() -> String {
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    build_oss_self_update_endpoint_for_timestamp(now_secs)
}

fn resolve_self_update_endpoint_urls(
    ordered_urls: &[&str],
    oss_endpoint: &str,
) -> Vec<tauri::Url> {
    ordered_urls
        .iter()
        .filter_map(|u| {
            let effective = if *u == SELF_UPDATE_OSS_ENDPOINT {
                oss_endpoint
            } else {
                *u
            };
            tauri::Url::parse(effective).ok()
        })
        .collect()
}

/// Build the staged-rollout gateway feed URL using only the anonymous `device_id`
/// and non-PII platform/version metadata (never attaches API keys or PII).
fn build_gateway_self_update_endpoint(
    base_endpoint: &str,
    device_id: &str,
    current: &str,
    os: &str,
    arch: &str,
    channel: &str,
) -> Option<String> {
    let mut url = tauri::Url::parse(base_endpoint).ok()?;
    let ch = channel.trim();
    url.query_pairs_mut()
        .append_pair("device_id", device_id.trim())
        .append_pair("current", current.trim())
        .append_pair("os", os.trim())
        .append_pair("arch", arch.trim())
        .append_pair("channel", if ch.is_empty() { "stable" } else { ch });
    Some(url.to_string())
}

/// Validates that a JSON payload conforms to Tauri updater manifest structure
/// (`version` semver + non-empty `platforms` map with `url` & `signature` entries).
fn validate_tauri_updater_manifest(body: &serde_json::Value) -> Option<(u64, u64, u64)> {
    let version = body
        .get("version")
        .and_then(|v| v.as_str())
        .and_then(parse_semver_tuple)?;
    let platforms = body.get("platforms").and_then(|v| v.as_object())?;
    if platforms.is_empty() {
        return None;
    }
    let all_valid = platforms.values().all(|entry| {
        let Some(obj) = entry.as_object() else {
            return false;
        };
        let has_url = obj
            .get("url")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty());
        let has_sig = obj
            .get("signature")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty());
        has_url && has_sig
    });
    if !all_valid {
        return None;
    }
    Some(version)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedSelfUpdatePlan {
    source: &'static str,
    endpoints: Vec<tauri::Url>,
    authoritative_gateway: bool,
}

fn plan_self_update_endpoints(
    gateway_url: Option<&str>,
    gateway_valid: bool,
    oss_ver: Option<(u64, u64, u64)>,
    gh_ver: Option<(u64, u64, u64)>,
    oss_endpoint: &str,
) -> ResolvedSelfUpdatePlan {
    if gateway_valid {
        if let Some(parsed) = gateway_url.and_then(|u| tauri::Url::parse(u).ok()) {
            return ResolvedSelfUpdatePlan {
                source: "gateway",
                endpoints: vec![parsed],
                authoritative_gateway: true,
            };
        }
    }
    let (source, ordered_urls) = choose_self_update_endpoints(oss_ver, gh_ver);
    let endpoints = resolve_self_update_endpoint_urls(&ordered_urls, oss_endpoint);
    ResolvedSelfUpdatePlan {
        source,
        endpoints,
        authoritative_gateway: false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GatewayManifestProbeOutcome {
    /// HTTP 200 with a valid Tauri updater manifest.
    Valid((u64, u64, u64)),
    /// Server responded over HTTP, but status != 200 or payload was invalid/non-manifest.
    /// Direct retry would be redundant and add unnecessary latency.
    InvalidResponse,
    /// Transport failure (timeout, DNS, connect, TLS, broken proxy) before receiving HTTP response.
    TransportError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GatewayProbeResolution {
    valid: bool,
    use_direct: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TauriUpdaterCheckConfig {
    endpoints: Vec<tauri::Url>,
    use_direct: bool,
    cache_control: &'static str,
    timeout: std::time::Duration,
}

impl TauriUpdaterCheckConfig {
    fn new(endpoints: Vec<tauri::Url>, use_direct: bool) -> Self {
        Self {
            endpoints,
            use_direct,
            cache_control: "no-cache",
            timeout: std::time::Duration::from_secs(15),
        }
    }
}

fn self_update_probe_client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(4))
        .user_agent(concat!("tako-switch/", env!("CARGO_PKG_VERSION")))
}

fn extract_url_origin(url: &str) -> Option<String> {
    let parsed = tauri::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    let port = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
    Some(format!("{}://{host}{port}", parsed.scheme()))
}

async fn build_self_update_probe_client(
    paths_opt: Option<&AppPaths>,
    target_url: &str,
) -> Result<(reqwest::Client, bool), String> {
    let Some(paths) = paths_opt else {
        let client = self_update_probe_client_builder()
            .no_proxy()
            .build()
            .map_err(|e| format!("创建更新探测客户端失败: {e}"))?;
        return Ok((client, true));
    };

    let state = read_switch_state(paths);
    let base_for_route =
        extract_url_origin(target_url).unwrap_or_else(|| state.normalized_base_url());
    let route = network::resolve_effective_route(paths, &base_for_route, state.proxy_mode).await;
    match route {
        network::EffectiveRoute::Direct => {
            let client = network::build_client_for_route(
                self_update_probe_client_builder(),
                route,
                None,
                false,
                paths.is_test,
            )
            .map_err(|e| format!("创建更新探测客户端失败: {e}"))?;
            Ok((client, true))
        }
        network::EffectiveRoute::System => {
            let (_, raw_proxy, bypassed, _) =
                network::current_system_proxy_signature(paths, &base_for_route).await;
            match network::build_client_for_route(
                self_update_probe_client_builder(),
                route,
                raw_proxy.as_deref(),
                bypassed,
                paths.is_test,
            ) {
                Ok(client) => {
                    let is_direct = !paths.is_test && bypassed;
                    Ok((client, is_direct))
                }
                Err(_) => {
                    let client = self_update_probe_client_builder()
                        .no_proxy()
                        .build()
                        .map_err(|e| format!("创建更新探测客户端失败: {e}"))?;
                    Ok((client, true))
                }
            }
        }
    }
}

async fn probe_gateway_updater_manifest(
    client: &reqwest::Client,
    url: &str,
) -> GatewayManifestProbeOutcome {
    let resp = match tokio::time::timeout(
        std::time::Duration::from_secs(4),
        client
            .get(url)
            .header(reqwest::header::CACHE_CONTROL, "no-cache")
            .send(),
    )
    .await
    {
        Ok(Ok(resp)) => resp,
        Ok(Err(_)) | Err(_) => return GatewayManifestProbeOutcome::TransportError,
    };
    if resp.status() != reqwest::StatusCode::OK {
        return GatewayManifestProbeOutcome::InvalidResponse;
    }
    let body_bytes = match tokio::time::timeout(std::time::Duration::from_secs(4), resp.bytes()).await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) | Err(_) => return GatewayManifestProbeOutcome::TransportError,
    };
    let Ok(body) = serde_json::from_slice::<serde_json::Value>(&body_bytes) else {
        return GatewayManifestProbeOutcome::InvalidResponse;
    };
    match validate_tauri_updater_manifest(&body) {
        Some(ver) => GatewayManifestProbeOutcome::Valid(ver),
        None => GatewayManifestProbeOutcome::InvalidResponse,
    }
}

async fn probe_gateway_with_optional_direct_fallback(
    probe_client: &reqwest::Client,
    probe_is_direct: bool,
    direct_client: Option<&reqwest::Client>,
    gw_url: &str,
) -> GatewayProbeResolution {
    match probe_gateway_updater_manifest(probe_client, gw_url).await {
        GatewayManifestProbeOutcome::Valid(_) => GatewayProbeResolution {
            valid: true,
            use_direct: probe_is_direct,
        },
        GatewayManifestProbeOutcome::InvalidResponse => GatewayProbeResolution {
            valid: false,
            use_direct: probe_is_direct,
        },
        GatewayManifestProbeOutcome::TransportError => {
            if !probe_is_direct {
                if let Some(dc) = direct_client {
                    if matches!(
                        probe_gateway_updater_manifest(dc, gw_url).await,
                        GatewayManifestProbeOutcome::Valid(_)
                    ) {
                        return GatewayProbeResolution {
                            valid: true,
                            use_direct: true,
                        };
                    }
                }
            }
            GatewayProbeResolution {
                valid: false,
                use_direct: probe_is_direct,
            }
        }
    }
}

async fn probe_release_version(client: &reqwest::Client, url: &str) -> Option<(u64, u64, u64)> {
    let resp = tokio::time::timeout(
        std::time::Duration::from_secs(4),
        client
            .get(url)
            .header(reqwest::header::CACHE_CONTROL, "no-cache")
            .send(),
    )
    .await
    .ok()?
    .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body = resp.json::<serde_json::Value>().await.ok()?;
    body.get("version")
        .and_then(|v| v.as_str())
        .and_then(parse_semver_tuple)
}

async fn probe_legacy_self_update_endpoints(
    probe_client: &reqwest::Client,
    probe_is_direct: bool,
    direct_client: Option<&reqwest::Client>,
    oss_endpoint: &str,
    gh_endpoint: &str,
) -> (ResolvedSelfUpdatePlan, bool) {
    let (mut oss_ver, mut gh_ver) = tokio::join!(
        probe_release_version(probe_client, oss_endpoint),
        probe_release_version(probe_client, gh_endpoint),
    );
    let mut use_direct = probe_is_direct;
    // Dead-port safety fallback: if both probes failed via non-direct client, retry once direct.
    if oss_ver.is_none() && gh_ver.is_none() && !probe_is_direct {
        if let Some(dc) = direct_client {
            let (d_oss, d_gh) = tokio::join!(
                probe_release_version(dc, oss_endpoint),
                probe_release_version(dc, gh_endpoint),
            );
            if d_oss.is_some() || d_gh.is_some() {
                oss_ver = d_oss;
                gh_ver = d_gh;
                use_direct = true;
            }
        }
    }
    let plan = plan_self_update_endpoints(None, false, oss_ver, gh_ver, oss_endpoint);
    (plan, use_direct)
}

async fn run_tauri_updater_check(
    app: &AppHandle,
    endpoints: Vec<tauri::Url>,
    use_direct: bool,
) -> Result<
    (
        Option<tauri_plugin_updater::Update>,
        std::sync::Arc<SelfUpdatePreExitHook>,
    ),
    String,
> {
    let config = TauriUpdaterCheckConfig::new(endpoints, use_direct);
    let pre_exit_hook = std::sync::Arc::new(SelfUpdatePreExitHook::default());
    let hook_for_exit = std::sync::Arc::clone(&pre_exit_hook);
    let app_for_exit = app.clone();

    let mut builder = app
        .updater_builder()
        .endpoints(config.endpoints)
        .map_err(|e| format!("配置软件更新源失败: {e}"))?
        .header("Cache-Control", config.cache_control)
        .map_err(|e| format!("配置软件更新请求头失败: {e}"))?
        .timeout(config.timeout)
        .on_before_exit(move || {
            hook_for_exit.flush_on_before_exit();
            // On Windows, `tauri-plugin-updater` spawns NSIS and calls `std::process::exit(0)`
            // directly, bypassing `AppHandle::cleanup_before_exit`. Release the single-instance
            // lock here so the upgraded app can launch cleanly without colliding.
            tauri_plugin_single_instance::destroy(&app_for_exit);
        });
    if config.use_direct {
        builder = builder.no_proxy();
    }

    let updater = builder
        .build()
        .map_err(|e| format!("初始化软件更新器失败: {e}"))?;

    let update_opt = updater
        .check()
        .await
        .map_err(|e| format!("检查 Tako Switch 更新失败: {e}"))?;

    Ok((update_opt, pre_exit_hook))
}

async fn perform_self_update_check(app: &AppHandle) -> Result<SelfUpdateCheckResult, String> {
    let paths_opt = AppPaths::detect().ok();
    let device_id = paths_opt
        .as_ref()
        .map(config::read_or_create_device_id)
        .unwrap_or_default();
    let gateway_endpoint = build_gateway_self_update_endpoint(
        SELF_UPDATE_GATEWAY_ENDPOINT,
        &device_id,
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        "stable",
    );
    let oss_endpoint = build_oss_self_update_endpoint();
    let gateway_probe_target = gateway_endpoint.as_deref().unwrap_or(&oss_endpoint);
    let (probe_client, probe_is_direct) =
        build_self_update_probe_client(paths_opt.as_ref(), gateway_probe_target).await?;
    let direct_client = if probe_is_direct {
        None
    } else {
        self_update_probe_client_builder().no_proxy().build().ok()
    };

    // 1. Prefer the staged-rollout gateway feed as authoritative when it returns HTTP 200
    //    with a valid Tauri updater manifest. Only retry direct on transport failure when
    //    the initial client was not already direct, and propagate `use_direct` + `no-cache`
    //    into `UpdaterBuilder`.
    let mut gateway_outcome = None;
    if let Some(ref gw_url) = gateway_endpoint {
        let resolution = probe_gateway_with_optional_direct_fallback(
            &probe_client,
            probe_is_direct,
            direct_client.as_ref(),
            gw_url,
        )
        .await;
        if resolution.valid {
            let gw_plan = plan_self_update_endpoints(
                Some(gw_url.as_str()),
                true,
                None,
                None,
                &oss_endpoint,
            );
            if let Ok((update_opt, pre_exit_hook)) =
                run_tauri_updater_check(app, gw_plan.endpoints, resolution.use_direct).await
            {
                gateway_outcome = Some((gw_plan.source, update_opt, pre_exit_hook));
            }
        }
    }

    // 2. Gateway unreachable / non-200 / invalid JSON / transient updater check failure:
    //    seamlessly fall back to the legacy dl.lven.asia latest.json + GitHub latest.json race.
    let (source, update_opt, pre_exit_hook) = match gateway_outcome {
        Some(ok) => ok,
        None => {
            let (fallback_plan, fallback_use_direct) = probe_legacy_self_update_endpoints(
                &probe_client,
                probe_is_direct,
                direct_client.as_ref(),
                &oss_endpoint,
                SELF_UPDATE_GITHUB_ENDPOINT,
            )
            .await;
            let (update_opt, pre_exit_hook) =
                run_tauri_updater_check(app, fallback_plan.endpoints, fallback_use_direct).await?;
            (fallback_plan.source, update_opt, pre_exit_hook)
        }
    };

    if let Some(pending) = app.try_state::<PendingSelfUpdate>() {
        let mut guard = pending.0.lock().await;
        *guard = update_opt.clone().map(|update| PendingSelfUpdateEntry {
            update,
            source: source.to_string(),
            pre_exit_hook: std::sync::Arc::clone(&pre_exit_hook),
        });
    }

    let result = match update_opt {
        Some(ref upd) => {
            set_tray_update_version(app, Some(upd.version.clone()));
            SelfUpdateCheckResult {
                available: true,
                version: Some(upd.version.clone()),
                notes: upd.body.clone(),
                source: source.to_string(),
            }
        }
        None => {
            set_tray_update_version(app, None);
            SelfUpdateCheckResult {
                available: false,
                version: None,
                notes: None,
                source: source.to_string(),
            }
        }
    };

    if let Some(paths) = paths_opt {
        refresh_tray(app, &paths);
        telemetry::track_self_update_check(
            &paths,
            result.available,
            result.version.as_deref(),
            &result.source,
        );
    }

    Ok(result)
}

fn pct_round(used: f64, limit: f64) -> u64 {
    if limit <= 0.0 || used <= 0.0 {
        return 0;
    }
    ((used / limit) * 100.0).round().clamp(0.0, 100.0) as u64
}

fn build_tray_menu(app: &AppHandle, paths: &AppPaths) -> Result<Menu<tauri::Wry>, String> {
    let cached_acc = current_cached_account(app, paths);
    let local_acc = build_local_account_status(paths, cached_acc);
    let has_key = local_acc.logged_in;
    let acc_opt = if has_key { Some(&local_acc) } else { None };

    let active_key_item = acc_opt
        .and_then(|acc| acc.display_label.as_deref())
        .and_then(|label| {
            let text = match acc_opt.and_then(|a| a.active_key_alias.as_deref()) {
                Some(alias) if !alias.trim().is_empty() => format!("当前密钥: {label} [{alias}]"),
                _ => format!("当前密钥: {label}"),
            };
            MenuItem::with_id(app, "tray:active-key", text, false, None::<&str>).ok()
        });

    let is_enterprise = acc_opt.map(|acc| acc.is_enterprise_mode()).unwrap_or(false);
    let summary_text = if let Some(acc) = acc_opt {
        if acc.is_enterprise_mode() {
            if acc.is_token_unlimited() {
                if let Some(used) = acc
                    .wallet_used_usd
                    .or_else(|| acc.token_quota.as_ref().map(|t| t.used_usd))
                {
                    format!("企业密钥 · 无限额  (已用 {})", format_usd(used))
                } else {
                    "企业密钥 · 无限额".to_string()
                }
            } else if let Some(rem) = acc.wallet_remain_usd {
                if let Some(used) = acc.wallet_used_usd {
                    format!(
                        "企业密钥额度: {}  (已用 {})",
                        format_usd(rem),
                        format_usd(used)
                    )
                } else {
                    format!("企业密钥额度: {}", format_usd(rem))
                }
            } else {
                "Tako 企业模式 · 已登录".to_string()
            }
        } else if let Some(rem) = acc.wallet_remain_usd {
            if let Some(used) = acc.wallet_used_usd {
                format!("Tako 余额: {}  (已用 {})", format_usd(rem), format_usd(used))
            } else {
                format!("Tako 余额: {}", format_usd(rem))
            }
        } else {
            "Tako: 已登录 (刷新获取余额)".to_string()
        }
    } else {
        "Tako: 未登录 (点击打开登录)".to_string()
    };

    let acct_summary = MenuItem::with_id(app, "tray:account-summary", summary_text, false, None::<&str>)
        .map_err(|e| format!("创建账户摘要项失败: {e}"))?;

    let plan_summary = acc_opt.and_then(|acc| {
        if acc.is_enterprise_mode() {
            return None;
        }
        acc.quota
            .as_ref()
            .filter(|q| q.window_cost_limit > 0.0 || q.weekly_cost_limit > 0.0)
            .and_then(|q| {
                let p5h = pct_round(q.window_used, q.window_cost_limit);
                let p7d = pct_round(q.weekly_used, q.weekly_cost_limit);
                let plan_label = acc
                    .plan_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("套餐");
                MenuItem::with_id(
                    app,
                    "tray:plan-summary",
                    format!("{plan_label} · 5h {p5h}% / 7d {p7d}%"),
                    false,
                    None::<&str>,
                )
                .ok()
            })
    });

    let saved_keys = list_saved_key_summaries(paths);
    let key_switch_submenu = if saved_keys.len() >= 2 || (!has_key && !saved_keys.is_empty()) {
        let mut key_items = Vec::with_capacity(saved_keys.len());
        for item in &saved_keys {
            let mark = if item.active { "● " } else { "○ " };
            let label = match item.alias.as_deref() {
                Some(alias) if !alias.trim().is_empty() => {
                    format!("{mark}{} [{alias}]", item.display_label)
                }
                _ => format!("{mark}{}", item.display_label),
            };
            let menu_item = MenuItem::with_id(
                app,
                format!("key:{}", item.id),
                label,
                true,
                None::<&str>,
            )
            .map_err(|e| format!("创建密钥切换菜单项失败: {e}"))?;
            key_items.push(menu_item);
        }
        let refs: Vec<&dyn IsMenuItem<tauri::Wry>> = key_items
            .iter()
            .map(|m| m as &dyn IsMenuItem<tauri::Wry>)
            .collect();
        Some(
            Submenu::with_items(
                app,
                format!("切换密钥 ({})", saved_keys.len()),
                true,
                &refs,
            )
            .map_err(|e| format!("创建密钥切换子菜单失败: {e}"))?,
        )
    } else {
        None
    };

    let sep0 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let show = MenuItem::with_id(app, "tray:show", "打开 Tako Switch", true, None::<&str>)
        .map_err(|e| format!("创建托盘菜单失败: {e}"))?;
    let refresh_bal = MenuItem::with_id(
        app,
        "tray:refresh-balance",
        if is_enterprise { "刷新密钥额度" } else { "刷新余额" },
        true,
        None::<&str>,
    )
    .map_err(|e| format!("创建刷新余额菜单失败: {e}"))?;

    let switch_state = read_switch_state(paths);
    let visible_tray_apps: Vec<AppId> = {
        let filtered: Vec<AppId> = AppId::all()
            .iter()
            .copied()
            .filter(|id| !switch_state.is_app_hidden(*id))
            .collect();
        if filtered.is_empty() {
            AppId::all().to_vec()
        } else {
            filtered
        }
    };
    let mut submenus = Vec::new();
    for app_id in visible_tray_apps {
        let mode = get_adapter(app_id).read_mode(paths);
        let mark = |m: AppMode| if mode == m { "● " } else { "○ " };
        let (off_label, tako_label) = if app_id == AppId::DshTako {
            ("独立登录", "同步密钥 (免二次登录)")
        } else {
            ("官方直连", "Tako 全接管 (免官方登录)")
        };
        let off = MenuItem::with_id(
            app,
            format!("mode:{}:official", app_id.as_str()),
            format!("{}{off_label}", mark(AppMode::Official)),
            true,
            None::<&str>,
        )
        .map_err(|e| format!("创建子菜单失败: {e}"))?;
        let tako = MenuItem::with_id(
            app,
            format!("mode:{}:tako", app_id.as_str()),
            format!("{}{tako_label}", mark(AppMode::Tako)),
            true,
            None::<&str>,
        )
        .map_err(|e| format!("创建子菜单失败: {e}"))?;

        let sub = Submenu::with_items(
            app,
            format!(
                "{} ({})",
                app_id.display_name(),
                mode_label_for(app_id, mode)
            ),
            true,
            &[&off, &tako],
        )
        .map_err(|e| format!("创建应用子菜单失败: {e}"))?;
        submenus.push(sub);
    }

    let pending_update_ver = current_tray_update_version(app);
    let update_banner_item = pending_update_ver.as_deref().and_then(|ver| {
        MenuItem::with_id(
            app,
            "tray:updates",
            format!("⬆ 发现新版 Tako Switch v{ver} · 点击更新"),
            true,
            None::<&str>,
        )
        .ok()
    });
    let check_upd = MenuItem::with_id(app, "tray:updates-check", "检查更新", true, None::<&str>)
        .map_err(|e| format!("创建菜单项失败: {e}"))?;
    let quit = MenuItem::with_id(app, "tray:quit", "退出 Tako Switch", true, None::<&str>)
        .map_err(|e| format!("创建退出菜单失败: {e}"))?;

    let sep1 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let sep2 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;

    let mut items: Vec<&dyn IsMenuItem<tauri::Wry>> = Vec::new();
    if let Some(ref key_item) = active_key_item {
        items.push(key_item);
    }
    items.push(&acct_summary);
    if let Some(ref p_item) = plan_summary {
        items.push(p_item);
    }
    items.push(&sep0);
    if let Some(ref upd_item) = update_banner_item {
        items.push(upd_item);
    }
    items.push(&show);
    items.push(&refresh_bal);
    if let Some(ref ks_sub) = key_switch_submenu {
        items.push(ks_sub);
    }
    items.push(&sep1);
    for sub in &submenus {
        items.push(sub);
    }
    items.push(&sep2);
    items.push(&check_upd);
    items.push(&quit);

    Menu::with_items(app, &items).map_err(|e| format!("组装托盘菜单失败: {e}"))
}

fn mode_label_for(app_id: AppId, mode: AppMode) -> &'static str {
    if app_id == AppId::DshTako {
        return match mode {
            AppMode::Official => "独立",
            AppMode::Tako => "同步",
            // Fusion is Codex-only; DSH Tako has no fusion posture.
            AppMode::Fusion => "独立",
        };
    }
    match mode {
        AppMode::Official => "官方",
        AppMode::Tako => "Tako",
        AppMode::Fusion => "融合",
    }
}

struct TrayRefreshGate {
    scheduled: std::sync::atomic::AtomicBool,
    dirty: std::sync::atomic::AtomicBool,
    rebuild_menu: std::sync::atomic::AtomicBool,
    in_progress: std::sync::atomic::AtomicBool,
}

impl TrayRefreshGate {
    const fn new() -> Self {
        Self {
            scheduled: std::sync::atomic::AtomicBool::new(false),
            dirty: std::sync::atomic::AtomicBool::new(false),
            rebuild_menu: std::sync::atomic::AtomicBool::new(false),
            in_progress: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Record a tray update request. Returns `true` when the caller should
    /// enqueue a main-thread drain task via `app.run_on_main_thread`.
    fn request(&self, rebuild_menu: bool) -> bool {
        use std::sync::atomic::Ordering;
        if rebuild_menu {
            self.rebuild_menu.store(true, Ordering::SeqCst);
        }
        self.dirty.store(true, Ordering::SeqCst);
        !self.scheduled.swap(true, Ordering::SeqCst)
    }

    /// Release the scheduled slot if enqueueing onto the main thread failed.
    fn on_schedule_failed(&self) {
        self.scheduled
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// Enter the main-thread tray update critical section.
    /// Returns `None` if a reentrant call is detected (keeping `dirty` set so
    /// a follow-up drain will be scheduled once the outer frame finishes).
    fn try_begin(&self) -> Option<bool> {
        use std::sync::atomic::Ordering;
        if self.in_progress.swap(true, Ordering::SeqCst) {
            self.dirty.store(true, Ordering::SeqCst);
            return None;
        }
        self.dirty.store(false, Ordering::SeqCst);
        Some(self.rebuild_menu.swap(false, Ordering::SeqCst))
    }

    /// Leave the main-thread tray update critical section.
    /// Returns `true` when another request arrived during execution and the
    /// caller should enqueue one follow-up drain task on the next event-loop tick.
    fn finish(&self) -> bool {
        use std::sync::atomic::Ordering;
        self.in_progress.store(false, Ordering::SeqCst);
        self.scheduled.store(false, Ordering::SeqCst);
        if self.dirty.load(Ordering::SeqCst) {
            !self.scheduled.swap(true, Ordering::SeqCst)
        } else {
            false
        }
    }
}

struct TrayFinishGuard<'a> {
    gate: &'a TrayRefreshGate,
    completed: bool,
}

impl Drop for TrayFinishGuard<'_> {
    fn drop(&mut self) {
        if !self.completed {
            use std::sync::atomic::Ordering;
            self.gate.in_progress.store(false, Ordering::SeqCst);
            self.gate.scheduled.store(false, Ordering::SeqCst);
        }
    }
}

static TRAY_REFRESH_GATE: TrayRefreshGate = TrayRefreshGate::new();

fn refresh_tray(app: &AppHandle, paths: &AppPaths) {
    update_tray(app, paths, true);
}

fn schedule_tray_drain(app: AppHandle, paths: AppPaths) {
    let app_for_main = app.clone();
    if app
        .run_on_main_thread(move || {
            let Some(rebuild_menu) = TRAY_REFRESH_GATE.try_begin() else {
                return;
            };
            let mut guard = TrayFinishGuard {
                gate: &TRAY_REFRESH_GATE,
                completed: false,
            };
            apply_tray_update_on_main_thread(&app_for_main, &paths, rebuild_menu);
            guard.completed = true;
            if TRAY_REFRESH_GATE.finish() {
                schedule_tray_drain(app_for_main, paths);
            }
        })
        .is_err()
    {
        TRAY_REFRESH_GATE.on_schedule_failed();
    }
}

fn update_tray(app: &AppHandle, paths: &AppPaths, rebuild_menu: bool) {
    if TRAY_REFRESH_GATE.request(rebuild_menu) {
        schedule_tray_drain(app.clone(), paths.clone());
    }
}

fn apply_tray_update_on_main_thread(app: &AppHandle, paths: &AppPaths, rebuild_menu: bool) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if rebuild_menu {
            if let Ok(menu) = build_tray_menu(app, paths) {
                let _ = tray.set_menu(Some(menu));
            }
        }
        let st = read_switch_state(paths);
        let has_key = config::read_main_api_key(paths).is_some();
        let cached_acc = if has_key {
            current_cached_account(app, paths).filter(|a| a.logged_in)
        } else {
            None
        };
        let is_enterprise = cached_acc
            .as_ref()
            .map(|a| a.is_enterprise_mode())
            .unwrap_or(false);
        let is_unlimited = cached_acc
            .as_ref()
            .map(|a| a.is_token_unlimited())
            .unwrap_or(false);
        let rem_opt = cached_acc
            .as_ref()
            .filter(|_| !(is_enterprise && is_unlimited))
            .and_then(|a| a.wallet_remain_usd);
        let used_opt = cached_acc
            .as_ref()
            .and_then(|a| a.wallet_used_usd.or_else(|| a.token_quota.as_ref().map(|t| t.used_usd)));
        let update_ver = current_tray_update_version(app);

        #[cfg(target_os = "macos")]
        {
            if st.show_tray_balance {
                if let Some(rem) = rem_opt {
                    let _ = tray.set_title(Some(format!(" {}", format_usd(rem))));
                } else {
                    let _ = tray.set_title(Some(""));
                }
            } else {
                let _ = tray.set_title(Some(""));
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = st.show_tray_balance;

        let tip = if is_enterprise {
            let detail = if is_unlimited {
                match used_opt {
                    Some(u) => format!("企业密钥 (已用 {})", format_usd(u)),
                    None => "企业密钥 (无限额)".to_string(),
                }
            } else if let Some(rem) = rem_opt {
                format!("企业密钥余 {}", format_usd(rem))
            } else {
                "企业模式".to_string()
            };
            match update_ver.as_deref() {
                Some(v) => format!("Tako Switch (可更新 v{v}) · {detail}"),
                None => format!("Tako Switch · {detail}"),
            }
        } else {
            match (update_ver.as_deref(), rem_opt) {
                (Some(v), Some(rem)) => {
                    format!("Tako Switch (可更新 v{v}) · 余额 {}", format_usd(rem))
                }
                (Some(v), None) => format!("Tako Switch · 发现新版 v{v}"),
                (None, Some(rem)) => format!("Tako Switch · 余额 {}", format_usd(rem)),
                (None, None) => "Tako Switch".to_string(),
            }
        };
        let _ = tray.set_tooltip(Some(tip));
    }
}

fn update_account_and_tray(
    app: &AppHandle,
    paths: &AppPaths,
    status: AccountStatus,
    emit_event: bool,
) {
    let status_sig = |s: &AccountStatus| {
        (
            s.is_enterprise_mode(),
            s.is_token_unlimited(),
            s.wallet_remain_usd.map(format_usd),
            s.wallet_used_usd.map(format_usd),
        )
    };
    let prev_sig = if let Some(cache) = app.try_state::<CachedAccount>() {
        if let Ok(mut guard) = cache.0.lock() {
            let prev = guard.as_ref().map(status_sig);
            *guard = Some(status.clone());
            prev
        } else {
            None
        }
    } else {
        None
    };

    let next_sig = Some(status_sig(&status));
    let has_status_value = status.wallet_remain_usd.is_some() || status.is_enterprise_mode();
    if prev_sig != next_sig && status.logged_in && has_status_value {
        let _guard = catalog_sync::lock();
        if adapters::claude::ClaudeAdapter.read_mode(paths) == AppMode::Tako {
            let _ = adapters::claude::ClaudeAdapter.apply_mode(paths, AppMode::Tako);
        }
    }

    refresh_tray(app, paths);
    if emit_event {
        let _ = app.emit("account-updated", &status);
    }
}

trait FocusableWindow {
    fn is_minimized_state(&self) -> bool;
    fn restore_unminimize(&self);
    fn restore_show(&self);
    fn restore_focus(&self);
}

impl<R: tauri::Runtime> FocusableWindow for tauri::WebviewWindow<R> {
    fn is_minimized_state(&self) -> bool {
        self.is_minimized().unwrap_or(false)
    }

    fn restore_unminimize(&self) {
        let _ = self.unminimize();
    }

    fn restore_show(&self) {
        let _ = self.show();
    }

    fn restore_focus(&self) {
        let _ = self.set_focus();
    }
}

fn restore_and_focus_window<W: FocusableWindow>(win: &W) {
    if win.is_minimized_state() {
        win.restore_unminimize();
    }
    win.restore_show();
    win.restore_focus();
}

/// Bring the existing Tako Switch main window to the foreground, or seamlessly
/// recreate it from config (~100ms) if it was destroyed after 30s idle in tray.
pub fn focus_existing_main_window<R: tauri::Runtime>(app: &AppHandle<R>) {
    let was_visible = window_lifecycle::is_main_window_visible(app);
    window_lifecycle::mark_main_window_shown();
    window_lifecycle::cancel_pending_destroy();

    #[cfg(target_os = "macos")]
    let _ = app.show();

    let existing_win = {
        let _op = window_lifecycle::lock_lifecycle_op();
        if !window_lifecycle::is_destroying_main() {
            app.get_webview_window("main")
                .or_else(|| app.webview_windows().into_values().next())
        } else {
            None
        }
    };
    if let Some(win) = existing_win {
        restore_and_focus_window(&win);
        if !was_visible {
            window_lifecycle::notify_main_window_reopened();
        }
        return;
    }

    // Never call WebviewWindowBuilder::build() synchronously inside Windows WM_COPYDATA
    // (single-instance) or tray menu/icon event handlers (wry#583 deadlock).
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(600);
        while std::time::Instant::now() < deadline {
            if !window_lifecycle::is_destroying_main()
                && app_clone.get_webview_window("main").is_none()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let _op = window_lifecycle::lock_lifecycle_op();
        let target_win = app_clone
            .get_webview_window("main")
            .or_else(|| app_clone.webview_windows().into_values().next())
            .or_else(|| window_lifecycle::recreate_main_window_if_configured(&app_clone));
        if let Some(win) = target_win {
            restore_and_focus_window(&win);
            window_lifecycle::notify_main_window_reopened();
        }
    });
}

fn show_main_window(app: &AppHandle) {
    focus_existing_main_window(app);
}

/// Event emitted on the running primary instance whenever a duplicate launch is
/// intercepted and redirected to focus the existing window.
pub const SINGLE_INSTANCE_FOCUSED_EVENT: &str = "single-instance-focused";

/// Build the single-instance plugin used by Tako Switch's desktop GUI entry point.
///
/// Registered first in `tauri::Builder` so duplicate GUI launches immediately notify
/// the running instance to focus its main window and exit before initializing trays,
/// background pollers, or local services.
pub fn build_single_instance_plugin<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri_plugin_single_instance::init(|app, _args, _cwd| {
        focus_existing_main_window(app);
        let _ = app.emit(SINGLE_INSTANCE_FOCUSED_EVENT, ());
    })
}

/// Handle top-level Tauri runtime lifecycle events.
pub fn handle_run_event<R: tauri::Runtime>(app_handle: &AppHandle<R>, event: &tauri::RunEvent) {
    match event {
        tauri::RunEvent::ExitRequested { api, code, .. } => {
            let has_tray_host = window_lifecycle::is_tray_host_armed()
                || app_handle.tray_by_id(TRAY_ID).is_some();
            if window_lifecycle::should_prevent_exit(has_tray_host, *code) {
                api.prevent_exit();
            }
        }
        tauri::RunEvent::Exit => {
            keep_awake::release_keep_awake();
        }
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen { .. } => {
            focus_existing_main_window(app_handle);
        }
        _ => {}
    }
}

fn parse_tray_mode_id(id: &str) -> Option<(AppId, AppMode)> {
    let mut parts = id.split(':');
    if parts.next()? != "mode" {
        return None;
    }
    let app_id = match parts.next()? {
        "dsh-tako" => AppId::DshTako,
        "codex" => AppId::Codex,
        "claude" => AppId::Claude,
        "antigravity" => AppId::Antigravity,
        "workbuddy" => AppId::WorkBuddy,
        _ => return None,
    };
    let mode = match parts.next()? {
        "official" => AppMode::Official,
        "tako" => AppMode::Tako,
        "fusion" => AppMode::Fusion,
        _ => return None,
    };
    Some((app_id, mode))
}

#[tauri::command]
async fn get_dashboard(app: AppHandle, refresh_account: bool) -> Result<DashboardPayload, String> {
    let paths = AppPaths::detect()?;
    let paths_for_local = paths.clone();
    let local_task = tauri::async_runtime::spawn_blocking(move || {
        (
            read_switch_state(&paths_for_local),
            AppId::all()
                .iter()
                .map(|&id| snapshot_app(&paths_for_local, id))
                .collect::<Vec<_>>(),
            load_cached_manifest(&paths_for_local),
            agy_proxy::is_proxy_healthy(agy_proxy::active_gateway_port()),
        )
    });

    let account_task = async {
        if refresh_account {
            let status = fetch_account_status(&paths).await;
            update_account_and_tray(&app, &paths, status.clone(), false);
            status
        } else {
            build_local_account_status(&paths, current_cached_account(&app, &paths))
        }
    };

    let (account, local_res) = tokio::join!(account_task, local_task);
    let (state, apps, cached_manifest, local_gateway_healthy) =
        local_res.map_err(|err| format!("读取客户端状态失败: {err}"))?;
    let cached_updates = cached_manifest
        .as_ref()
        .map(|m| compute_updates_from_snapshots(&apps, m))
        .unwrap_or_default();

    if window_lifecycle::take_pending_tray_update_check() {
        let app_emit = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            let _ = app_emit.emit("request-check-updates", ());
        });
    }

    Ok(DashboardPayload {
        account,
        state,
        apps,
        cached_manifest,
        cached_updates,
        local_gateway_healthy,
        local_gateway_url: agy_proxy::local_gateway_url(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        ui_patch_prompts: Vec::new(),
    })
}

fn sync_after_account_login(paths: &AppPaths) {
    let _guard = catalog_sync::lock();
    for &app_id in AppId::all() {
        let adapter = get_adapter(app_id);
        let should_sync = adapter.read_mode(paths) == AppMode::Tako
            || (app_id == AppId::DshTako
                && adapter.detect_install(paths).installed
                && !adapters::dsh_tako::has_any_dsh_tako_key(paths));
        if should_sync {
            let _ = adapter.apply_mode(paths, AppMode::Tako);
        }
    }
}

async fn sync_after_key_change(paths: &AppPaths) {
    if config::read_main_api_key(paths).is_some() {
        let claude_tako = get_adapter(AppId::Claude).read_mode(paths) == AppMode::Tako;
        let wb_tako = get_adapter(AppId::WorkBuddy).read_mode(paths) == AppMode::Tako;
        let codex_mode = get_adapter(AppId::Codex).read_mode(paths);
        let _ = tokio::join!(
            async {
                if claude_tako {
                    let _ = agy_proxy::refresh_claude_catalog_cache(paths).await;
                }
            },
            async {
                if wb_tako {
                    let _ = agy_proxy::refresh_workbuddy_catalog_cache(paths).await;
                }
            },
            async {
                match codex_mode {
                    AppMode::Fusion => {
                        let _ = agy_proxy::refresh_codex_fusion_catalog(paths).await;
                    }
                    AppMode::Tako => {
                        let _ = agy_proxy::refresh_codex_managed_catalog(paths).await;
                    }
                    AppMode::Official => {}
                }
            },
        );
        sync_after_account_login(paths);
    }
    remote_bridge::notify_auth_changed(paths.clone()).await;
}

#[tauri::command]
async fn login_oauth(app: AppHandle) -> Result<AccountStatus, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let started_at = std::time::Instant::now();
    let paths = AppPaths::detect()?;
    let ui_mode = read_switch_state(&paths).ui_mode;
    let started = match start_oauth_login_with_fallback(&paths).await {
        Ok(started) => started,
        Err(err) => {
            let (cancelled, error_kind) = telemetry::classify_auth_error(&err);
            telemetry::track_auth_login_done(
                &paths,
                telemetry::AuthLoginTelemetry {
                    method: telemetry::AuthLoginMethod::OAuth,
                    ok: false,
                    cancelled,
                    error_kind: Some(error_kind),
                    duration_ms: started_at.elapsed().as_millis() as u64,
                    ui_mode,
                    manual_fallback: false,
                    was_logged_in: None,
                },
            );
            return Err(err);
        }
    };
    if let Some(manual) = started.manual_completion {
        let app_for_manual = app.clone();
        let paths_for_manual = paths.clone();
        tokio::spawn(async move {
            let _manual_tx_guard = window_lifecycle::SwitchTxGuard::acquire();
            let manual_res = manual.await;
            let elapsed_ms = started_at.elapsed().as_millis() as u64;
            match manual_res {
                Ok(Ok(status)) => {
                    sync_after_key_change(&paths_for_manual).await;
                    telemetry::track_auth_login_done(
                        &paths_for_manual,
                        telemetry::AuthLoginTelemetry {
                            method: telemetry::AuthLoginMethod::OAuth,
                            ok: true,
                            cancelled: false,
                            error_kind: None,
                            duration_ms: elapsed_ms,
                            ui_mode,
                            manual_fallback: true,
                            was_logged_in: None,
                        },
                    );
                    update_account_and_tray(&app_for_manual, &paths_for_manual, status, true);
                }
                Ok(Err(err)) => {
                    let (cancelled, error_kind) = telemetry::classify_auth_error(&err);
                    telemetry::track_auth_login_done(
                        &paths_for_manual,
                        telemetry::AuthLoginTelemetry {
                            method: telemetry::AuthLoginMethod::OAuth,
                            ok: false,
                            cancelled,
                            error_kind: Some(error_kind),
                            duration_ms: elapsed_ms,
                            ui_mode,
                            manual_fallback: true,
                            was_logged_in: None,
                        },
                    );
                }
                Err(_) => {
                    telemetry::track_auth_login_done(
                        &paths_for_manual,
                        telemetry::AuthLoginTelemetry {
                            method: telemetry::AuthLoginMethod::OAuth,
                            ok: false,
                            cancelled: false,
                            error_kind: Some("callback_interrupted"),
                            duration_ms: elapsed_ms,
                            ui_mode,
                            manual_fallback: true,
                            was_logged_in: None,
                        },
                    );
                }
            }
        });
        return started.result;
    }
    let elapsed_ms = started_at.elapsed().as_millis() as u64;
    match started.result {
        Ok(status) => {
            sync_after_key_change(&paths).await;
            telemetry::track_auth_login_done(
                &paths,
                telemetry::AuthLoginTelemetry {
                    method: telemetry::AuthLoginMethod::OAuth,
                    ok: true,
                    cancelled: false,
                    error_kind: None,
                    duration_ms: elapsed_ms,
                    ui_mode,
                    manual_fallback: false,
                    was_logged_in: None,
                },
            );
            update_account_and_tray(&app, &paths, status.clone(), false);
            Ok(status)
        }
        Err(err) => {
            let (cancelled, error_kind) = telemetry::classify_auth_error(&err);
            telemetry::track_auth_login_done(
                &paths,
                telemetry::AuthLoginTelemetry {
                    method: telemetry::AuthLoginMethod::OAuth,
                    ok: false,
                    cancelled,
                    error_kind: Some(error_kind),
                    duration_ms: elapsed_ms,
                    ui_mode,
                    manual_fallback: false,
                    was_logged_in: None,
                },
            );
            Err(err)
        }
    }
}

#[tauri::command]
fn get_install_invite_code() -> Result<Option<String>, String> {
    let paths = AppPaths::detect()?;
    Ok(read_install_invite_code(&paths))
}

#[tauri::command]
async fn detect_invite_hint(inspect_clipboard: Option<bool>) -> Result<InviteHint, String> {
    let paths = AppPaths::detect()?;
    Ok(detect_invite_hint_for_paths(&paths, inspect_clipboard.unwrap_or(true)).await)
}

#[tauri::command]
fn read_clipboard_invite_code() -> Result<Option<String>, String> {
    Ok(read_clipboard_invite_code_local())
}

#[tauri::command]
async fn get_register_requirements() -> Result<RegisterRequirements, String> {
    let paths = AppPaths::detect()?;
    auth::fetch_register_requirements(&paths).await
}

#[tauri::command]
async fn send_register_verification_code(
    email: String,
    turnstile_token: Option<String>,
) -> Result<(), String> {
    let paths = AppPaths::detect()?;
    auth::send_register_verification_code(
        &paths,
        email.trim(),
        turnstile_token
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty()),
    )
    .await
}

#[tauri::command]
async fn register_account(
    app: AppHandle,
    username: Option<String>,
    password: String,
    email: Option<String>,
    verification_code: Option<String>,
    aff_code: Option<String>,
    turnstile_token: Option<String>,
) -> Result<AccountStatus, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let started_at = std::time::Instant::now();
    let paths = AppPaths::detect()?;
    let ui_mode = read_switch_state(&paths).ui_mode;
    let res = auth_register_account(
        &paths,
        username.as_deref().map(str::trim).filter(|v| !v.is_empty()),
        &password,
        email.as_deref().map(str::trim).filter(|v| !v.is_empty()),
        verification_code
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty()),
        aff_code
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty()),
        turnstile_token
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty()),
    )
    .await;
    let elapsed_ms = started_at.elapsed().as_millis() as u64;
    match res {
        Ok(status) => {
            sync_after_key_change(&paths).await;
            telemetry::track_auth_login_done(
                &paths,
                telemetry::AuthLoginTelemetry {
                    method: telemetry::AuthLoginMethod::Register,
                    ok: true,
                    cancelled: false,
                    error_kind: None,
                    duration_ms: elapsed_ms,
                    ui_mode,
                    manual_fallback: false,
                    was_logged_in: Some(false),
                },
            );
            update_account_and_tray(&app, &paths, status.clone(), false);
            Ok(status)
        }
        Err(err) => {
            let (cancelled, error_kind) = telemetry::classify_auth_error(&err);
            telemetry::track_auth_login_done(
                &paths,
                telemetry::AuthLoginTelemetry {
                    method: telemetry::AuthLoginMethod::Register,
                    ok: false,
                    cancelled,
                    error_kind: Some(error_kind),
                    duration_ms: elapsed_ms,
                    ui_mode,
                    manual_fallback: false,
                    was_logged_in: Some(false),
                },
            );
            Err(err)
        }
    }
}

#[tauri::command]
async fn login_with_key(app: AppHandle, key: String) -> Result<AccountStatus, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let started_at = std::time::Instant::now();
    let paths = AppPaths::detect()?;
    let ui_mode = read_switch_state(&paths).ui_mode;
    let was_logged_in = config::read_main_api_key(&paths).is_some();
    let res = auth_login_with_key(&paths, &key).await;
    let elapsed_ms = started_at.elapsed().as_millis() as u64;
    match res {
        Ok(status) => {
            sync_after_key_change(&paths).await;
            telemetry::track_auth_login_done(
                &paths,
                telemetry::AuthLoginTelemetry {
                    method: telemetry::AuthLoginMethod::ApiKey,
                    ok: true,
                    cancelled: false,
                    error_kind: None,
                    duration_ms: elapsed_ms,
                    ui_mode,
                    manual_fallback: false,
                    was_logged_in: Some(was_logged_in),
                },
            );
            update_account_and_tray(&app, &paths, status.clone(), false);
            Ok(status)
        }
        Err(err) => {
            let (cancelled, error_kind) = telemetry::classify_auth_error(&err);
            telemetry::track_auth_login_done(
                &paths,
                telemetry::AuthLoginTelemetry {
                    method: telemetry::AuthLoginMethod::ApiKey,
                    ok: false,
                    cancelled,
                    error_kind: Some(error_kind),
                    duration_ms: elapsed_ms,
                    ui_mode,
                    manual_fallback: false,
                    was_logged_in: Some(was_logged_in),
                },
            );
            Err(err)
        }
    }
}

#[tauri::command]
async fn add_saved_key(
    app: AppHandle,
    key: String,
    alias: Option<String>,
    activate: Option<bool>,
) -> Result<AccountStatus, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let started_at = std::time::Instant::now();
    let paths = AppPaths::detect()?;
    let ui_mode = read_switch_state(&paths).ui_mode;
    let was_logged_in = config::read_main_api_key(&paths).is_some();
    let should_activate = activate.unwrap_or(true);
    let is_login_attempt = !was_logged_in || should_activate;
    let res = auth_add_saved_key(&paths, &key, alias.as_deref(), should_activate).await;
    let elapsed_ms = started_at.elapsed().as_millis() as u64;
    let status = match res {
        Ok(status) => status,
        Err(err) => {
            if is_login_attempt {
                let (cancelled, error_kind) = telemetry::classify_auth_error(&err);
                telemetry::track_auth_login_done(
                    &paths,
                    telemetry::AuthLoginTelemetry {
                        method: telemetry::AuthLoginMethod::ApiKey,
                        ok: false,
                        cancelled,
                        error_kind: Some(error_kind),
                        duration_ms: elapsed_ms,
                        ui_mode,
                        manual_fallback: false,
                        was_logged_in: Some(was_logged_in),
                    },
                );
            }
            return Err(err);
        }
    };
    if should_activate || status.logged_in {
        sync_after_key_change(&paths).await;
    }
    if is_login_attempt {
        telemetry::track_auth_login_done(
            &paths,
            telemetry::AuthLoginTelemetry {
                method: telemetry::AuthLoginMethod::ApiKey,
                ok: true,
                cancelled: false,
                error_kind: None,
                duration_ms: elapsed_ms,
                ui_mode,
                manual_fallback: false,
                was_logged_in: Some(was_logged_in),
            },
        );
    }
    telemetry::track_event(
        &paths,
        "key_added",
        "tako-switch",
        true,
        0,
        serde_json::json!({
            "saved_keys_count": status.saved_keys.len(),
            "activated": should_activate,
        }),
    );
    update_account_and_tray(&app, &paths, status.clone(), true);
    Ok(status)
}

#[tauri::command]
async fn switch_saved_key(app: AppHandle, key_id: String) -> Result<AccountStatus, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    let status = auth_switch_saved_key(&paths, &key_id).await?;
    sync_after_key_change(&paths).await;
    telemetry::track_event(
        &paths,
        "key_switch",
        "tako-switch",
        true,
        0,
        serde_json::json!({
            "saved_keys_count": status.saved_keys.len(),
            "via": "ui",
        }),
    );
    update_account_and_tray(&app, &paths, status.clone(), true);
    Ok(status)
}

#[tauri::command]
async fn remove_saved_key(app: AppHandle, key_id: String) -> Result<AccountStatus, String> {
    let paths = AppPaths::detect()?;
    let prev_active = config::read_switch_auth(&paths).active_key_id;
    let status = auth_remove_saved_key(&paths, &key_id).await?;
    if prev_active.as_deref() == Some(key_id.trim()) {
        if status.logged_in {
            sync_after_key_change(&paths).await;
        } else {
            remote_bridge::notify_auth_changed(paths.clone()).await;
        }
    }
    telemetry::track_event(
        &paths,
        "key_removed",
        "tako-switch",
        true,
        0,
        serde_json::json!({
            "saved_keys_count": status.saved_keys.len(),
        }),
    );
    update_account_and_tray(&app, &paths, status.clone(), true);
    Ok(status)
}

#[tauri::command]
async fn rename_saved_key_alias(
    app: AppHandle,
    key_id: String,
    alias: Option<String>,
) -> Result<AccountStatus, String> {
    let paths = AppPaths::detect()?;
    let status = auth_rename_saved_key_alias(&paths, &key_id, alias.as_deref()).await?;
    update_account_and_tray(&app, &paths, status.clone(), true);
    Ok(status)
}

#[tauri::command]
async fn logout_account(app: AppHandle) -> Result<AccountStatus, String> {
    let paths = AppPaths::detect()?;
    let status = auth_logout(&paths).await?;
    remote_bridge::notify_auth_changed(paths.clone()).await;
    update_account_and_tray(&app, &paths, status.clone(), true);
    Ok(status)
}

#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    open_external_url(&url)
}

#[tauri::command]
async fn get_growth_snapshot(refresh: bool, days: u32) -> Result<growth::GrowthSnapshot, String> {
    let paths = AppPaths::detect()?;
    Ok(growth::get_growth_snapshot_for_paths(&paths, refresh, days).await)
}

#[tauri::command]
async fn get_growth_summary() -> Result<growth::GrowthSnapshot, String> {
    let paths = AppPaths::detect()?;
    Ok(growth::get_growth_summary_for_paths(&paths).await)
}

#[tauri::command]
async fn bind_referral_inviter(code: String) -> Result<growth::GrowthSnapshot, String> {
    let paths = AppPaths::detect()?;
    growth::bind_referral_inviter_for_paths(&paths, &code).await
}

#[tauri::command]
async fn save_share_poster(png_base64: String) -> Result<String, String> {
    tokio::task::spawn_blocking(move || growth::save_share_poster(&png_base64))
        .await
        .map_err(|e| format!("保存分享图片失败: {e}"))?
}

#[tauri::command]
async fn reveal_path(path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || growth::reveal_path(&path))
        .await
        .map_err(|e| format!("打开文件目录失败: {e}"))?
}

#[tauri::command]
fn track_growth_share(medium: String) -> Result<(), String> {
    let allowed = matches!(
        medium.as_str(),
        "copy_link" | "copy_text" | "qr" | "poster_copy" | "poster_save"
    );
    if !allowed {
        return Ok(());
    }
    let paths = AppPaths::detect()?;
    telemetry::track_event(
        &paths,
        "growth_share",
        "tako-switch",
        true,
        0,
        serde_json::json!({ "medium": medium }),
    );
    Ok(())
}

#[tauri::command]
async fn get_ide_plugins_snapshot() -> Result<ide_plugins::IdePluginsSnapshot, String> {
    tokio::task::spawn_blocking(|| {
        let paths = AppPaths::detect()?;
        Ok(ide_plugins::get_ide_plugins_snapshot_for_paths(&paths))
    })
    .await
    .map_err(|e| format!("读取 IDE 插件状态失败: {e}"))?
}

#[tauri::command]
async fn set_ide_plugin_mode(
    app: AppHandle,
    editor_id: config::IdeEditorId,
    plugin_id: config::IdePluginId,
    mode: AppMode,
) -> Result<ide_plugins::IdeActionOutcome, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let outcome = tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        let res = ide_plugins::set_ide_plugin_mode_for_paths(&paths, editor_id, plugin_id, mode)?;
        telemetry::track_event(
            &paths,
            "ide_plugin_mode",
            editor_id.as_str(),
            true,
            0,
            serde_json::json!({
                "plugin": plugin_id.as_str(),
                "mode": format!("{mode:?}").to_ascii_lowercase(),
            }),
        );
        Ok::<_, String>((paths, res))
    })
    .await
    .map_err(|e| format!("切换 IDE 插件模式失败: {e}"))??;
    let (paths, res) = outcome;
    update_tray(&app, &paths, false);
    let _ = app.emit("state-changed", ());
    Ok(res)
}

#[tauri::command]
async fn apply_ide_claude_code_all_editors(
    app: AppHandle,
    mode: AppMode,
) -> Result<ide_plugins::IdeBatchApplyResult, String> {
    let outcome = tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        let res = ide_plugins::apply_claude_code_to_all_installed_editors_for_paths(&paths, mode)?;
        Ok::<_, String>((paths, res))
    })
    .await
    .map_err(|e| format!("批量配置 IDE 插件失败: {e}"))??;
    let (paths, res) = outcome;
    update_tray(&app, &paths, false);
    let _ = app.emit("state-changed", ());
    Ok(res)
}

#[tauri::command]
async fn install_ide_plugin(
    app: AppHandle,
    editor_id: config::IdeEditorId,
    plugin_id: config::IdePluginId,
) -> Result<ide_plugins::IdeActionOutcome, String> {
    let res = tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        ide_plugins::install_or_uninstall_ide_plugin_for_paths(&paths, editor_id, plugin_id, true)
    })
    .await
    .map_err(|e| format!("安装 IDE 插件失败: {e}"))??;
    let _ = app.emit("state-changed", ());
    Ok(res)
}

#[tauri::command]
async fn uninstall_ide_plugin(
    app: AppHandle,
    editor_id: config::IdeEditorId,
    plugin_id: config::IdePluginId,
) -> Result<ide_plugins::IdeActionOutcome, String> {
    let res = tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        ide_plugins::install_or_uninstall_ide_plugin_for_paths(&paths, editor_id, plugin_id, false)
    })
    .await
    .map_err(|e| format!("卸载 IDE 插件失败: {e}"))??;
    let _ = app.emit("state-changed", ());
    Ok(res)
}

#[tauri::command]
async fn launch_ide_editor(
    editor_id: config::IdeEditorId,
) -> Result<ide_plugins::IdeActionOutcome, String> {
    tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        ide_plugins::launch_ide_editor_for_paths(&paths, editor_id)
    })
    .await
    .map_err(|e| format!("启动编辑器失败: {e}"))?
}

#[tauri::command]
async fn restart_ide_editor(
    app: AppHandle,
    editor_id: config::IdeEditorId,
) -> Result<ide_plugins::IdeActionOutcome, String> {
    let res = tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        ide_plugins::restart_ide_editor_for_paths(&paths, editor_id)
    })
    .await
    .map_err(|e| format!("重启编辑器失败: {e}"))??;
    let _ = app.emit("state-changed", ());
    Ok(res)
}

#[tauri::command]
async fn restore_ide_editor_backup(
    app: AppHandle,
    editor_id: config::IdeEditorId,
) -> Result<ide_plugins::IdeActionOutcome, String> {
    let (paths, res) = tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        let res = ide_plugins::restore_editor_settings_backup_for_paths(&paths, editor_id)?;
        Ok::<_, String>((paths, res))
    })
    .await
    .map_err(|e| format!("恢复编辑器配置备份失败: {e}"))??;
    update_tray(&app, &paths, false);
    let _ = app.emit("state-changed", ());
    Ok(res)
}

#[tauri::command]
async fn get_cli_tools_snapshot() -> Result<cli_tools::CliToolsSnapshot, String> {
    tokio::task::spawn_blocking(|| {
        let paths = AppPaths::detect()?;
        Ok(cli_tools::get_cli_tools_snapshot_for_paths(&paths))
    })
    .await
    .map_err(|e| format!("读取 CLI 工具状态失败: {e}"))?
}

#[tauri::command]
async fn set_cli_tool_mode(
    app: AppHandle,
    tool_id: cli_tools::CliToolId,
    mode: AppMode,
) -> Result<cli_tools::CliActionOutcome, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let (paths, res) = tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        let res = cli_tools::set_cli_tool_mode_for_paths(&paths, tool_id, mode)?;
        Ok::<_, String>((paths, res))
    })
    .await
    .map_err(|e| format!("切换 CLI 工具模式失败: {e}"))??;
    update_tray(&app, &paths, false);
    let _ = app.emit("state-changed", ());
    Ok(res)
}

#[tauri::command]
async fn update_cli_tool_config(
    app: AppHandle,
    tool_id: cli_tools::CliToolId,
    model: Option<String>,
    effort: Option<String>,
    skip_permissions: Option<bool>,
) -> Result<cli_tools::CliActionOutcome, String> {
    let res = tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        let ui_mode = read_switch_state(&paths).ui_mode;
        let requested_model = model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let outcome = cli_tools::update_cli_tool_config_for_paths(
            &paths,
            tool_id,
            model,
            effort,
            skip_permissions,
        );
        if let Some(req_model) = requested_model {
            match &outcome {
                Ok(_) => telemetry::track_model_switch_done(
                    &paths,
                    telemetry::ModelSwitchTelemetry {
                        target_app: tool_id.as_str(),
                        model: &req_model,
                        ui_mode,
                        ok: true,
                        surface: "cli_tool",
                        filter_mode: None,
                        enabled_count: None,
                        error_kind: None,
                    },
                ),
                Err(err) => telemetry::track_model_switch_done(
                    &paths,
                    telemetry::ModelSwitchTelemetry {
                        target_app: tool_id.as_str(),
                        model: &req_model,
                        ui_mode,
                        ok: false,
                        surface: "cli_tool",
                        filter_mode: None,
                        enabled_count: None,
                        error_kind: Some(telemetry::classify_operation_error(err)),
                    },
                ),
            }
        }
        outcome
    })
    .await
    .map_err(|e| format!("更新 CLI 工具配置失败: {e}"))??;
    let _ = app.emit("state-changed", ());
    Ok(res)
}

#[tauri::command]
async fn install_or_update_tako_cli(
    app: AppHandle,
) -> Result<cli_tools::CliActionOutcome, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let res = tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        cli_tools::install_or_update_tako_cli_for_paths(&paths)
    })
    .await
    .map_err(|e| format!("安装或更新 Tako CLI 失败: {e}"))??;
    let _ = app.emit("state-changed", ());
    Ok(res)
}

#[tauri::command]
async fn install_or_update_cli_tool(
    app: AppHandle,
    tool_id: cli_tools::CliToolId,
) -> Result<cli_tools::CliActionOutcome, String> {
    let res = tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        cli_tools::install_or_update_cli_tool_for_paths(&paths, tool_id)
    })
    .await
    .map_err(|e| format!("安装或更新 CLI 工具失败: {e}"))??;
    let _ = app.emit("state-changed", ());
    Ok(res)
}

#[tauri::command]
async fn sync_tako_cli_auth(app: AppHandle) -> Result<cli_tools::CliActionOutcome, String> {
    let res = tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        cli_tools::sync_tako_cli_auth_for_paths(&paths)
    })
    .await
    .map_err(|e| format!("同步 Tako CLI 密钥失败: {e}"))??;
    let _ = app.emit("state-changed", ());
    Ok(res)
}

#[tauri::command]
async fn check_cli_updates() -> Result<cli_tools::CliUpdatesCheckResult, String> {
    let paths = tokio::task::spawn_blocking(AppPaths::detect)
        .await
        .map_err(|e| format!("检测 CLI 更新失败: {e}"))??;
    Ok(cli_tools::check_cli_updates_for_paths(&paths).await)
}

#[tauri::command]
async fn update_all_cli_tools(app: AppHandle) -> Result<cli_tools::CliToolsUpdateAllResult, String> {
    let res = tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        Ok::<_, String>(cli_tools::update_all_cli_tools_for_paths(&paths))
    })
    .await
    .map_err(|e| format!("一键更新 CLI 工具失败: {e}"))??;
    let _ = app.emit("state-changed", ());
    Ok(res)
}

#[tauri::command]
async fn launch_cli_in_terminal(
    tool_id: cli_tools::CliToolId,
    terminal_id: Option<String>,
    work_dir: Option<String>,
    override_model: Option<String>,
    use_secondary: Option<bool>,
) -> Result<cli_tools::CliActionOutcome, String> {
    tokio::task::spawn_blocking(move || {
        let paths = AppPaths::detect()?;
        cli_tools::launch_cli_in_terminal_for_paths(
            &paths,
            tool_id,
            terminal_id,
            work_dir,
            override_model,
            use_secondary,
        )
    })
    .await
    .map_err(|e| format!("启动终端失败: {e}"))?
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextSync {
    failures: std::collections::BTreeMap<String, String>,
    codex_updated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSave {
    #[serde(flatten)]
    state: SwitchState,
    #[serde(skip_serializing_if = "Option::is_none")]
    context_sync: Option<ContextSync>,
}

impl std::ops::Deref for SettingsSave {
    type Target = SwitchState;
    fn deref(&self) -> &Self::Target {
        &self.state
    }
}

pub fn apply_settings_patch_for_paths(
    paths: &AppPaths,
    input: SettingsPatch,
) -> Result<SettingsSave, String> {
    let mut revisions = catalog_sync::lock();
    let sync_context = input.max_context_window.is_some()
        || input.series_overrides.is_some()
        || input.model_overrides.is_some();
    let mut state = read_switch_state(paths);
    let prev_base = state.normalized_base_url();
    let prev_agy_key = state.agy_api_key.clone();
    let prev_codex_default_pure_view = state.codex_default_pure_view;
    let prev_workbuddy_default_model = state.workbuddy_default_model.clone();
    let prev_claude_workspace_mode = state.claude_workspace_mode;
    let prev_claude_permission_mode = state.claude_permission_mode;
    context_limits::apply_overrides(
        paths, &mut state, input.series_overrides, input.model_overrides,
    )?;
    let prev_ui_mode = state.ui_mode;
    let prev_name = state.normalized_gateway_name();
    let prev_subtitle = state.normalized_gateway_subtitle();
    let prev_zh = state.prefer_chinese_ui;
    let prev_agy_feedback = state.agy_feedback_preset;
    let prev_consult_model = state.mcp.consult_model.clone();
    let prev_mcp_flags = [
        ("image", state.mcp.image),
        ("video", state.mcp.video),
        ("audio", state.mcp.audio),
        ("search", state.mcp.search),
        ("consult", state.mcp.consult),
        ("web_page", state.mcp.web_page),
    ];
    let prev_edgeone = (
        state.mcp.web_page,
        state.mcp.normalized_edgeone_api_token().map(str::to_string),
        state
            .mcp
            .normalized_edgeone_project_name()
            .map(str::to_string),
    );

    let prev_base_url = state.normalized_base_url();
    let prev_proxy_mode = state.proxy_mode;
    if let Some(url) = input.base_url {
        let trimmed = url.trim().trim_end_matches('/').to_string();
        if !trimmed.is_empty() {
            state.base_url = trimmed;
        }
    }
    if let Some(agy_key_raw) = input.agy_api_key {
        let trimmed = agy_key_raw.trim().to_string();
        state.agy_api_key = (!trimmed.is_empty()).then_some(trimmed);
    }
    if let Some(murl) = input.manifest_url {
        if !murl.trim().is_empty() {
            state.manifest_url = murl.trim().to_string();
        }
    }
    if let Some(furl) = input.fallback_manifest_url {
        if !furl.trim().is_empty() {
            state.fallback_manifest_url = furl.trim().to_string();
        }
    }
    if let Some(channel) = input.release_channel {
        state.release_channel = channel;
    }
    if let Some(auto_chk) = input.auto_check_updates {
        state.auto_check_updates = auto_chk;
    }
    if let Some(pure_view) = input.codex_default_pure_view {
        state.codex_default_pure_view = pure_view;
    }
    if let Some(name) = input.gateway_display_name {
        let trimmed = name.trim();
        state.gateway_display_name = if trimmed.is_empty() {
            crate::config::DEFAULT_GATEWAY_DISPLAY_NAME.to_string()
        } else {
            trimmed.chars().take(60).collect()
        };
    }
    if let Some(subtitle) = input.gateway_display_subtitle {
        state.gateway_display_subtitle = subtitle.trim().chars().take(60).collect();
    }
    if let Some(prefer_zh) = input.prefer_chinese_ui {
        state.prefer_chinese_ui = prefer_zh;
    }
    if let Some(agy_feedback) = input.agy_feedback_preset {
        state.agy_feedback_preset = agy_feedback;
    }
    if let Some(show_tray) = input.show_tray_balance {
        state.show_tray_balance = show_tray;
    }
    if let Some(mode) = input.proxy_mode {
        state.set_proxy_mode(mode);
    } else if let Some(bypass_proxy) = input.bypass_system_proxy {
        state.set_proxy_mode(if bypass_proxy {
            config::ProxyMode::Direct
        } else {
            config::ProxyMode::System
        });
    }
    if state.proxy_mode != prev_proxy_mode || state.normalized_base_url() != prev_base_url {
        network::invalidate_auto_route_cache();
    }
    if let Some(telemetry_on) = input.telemetry_enabled {
        state.telemetry_enabled = telemetry_on;
    }
    if let Some(auto_launch) = input.auto_launch_at_login {
        state.auto_launch_at_login = auto_launch;
    }
    if let Some(density) = input.ui_density {
        state.ui_density = density;
    }
    if let Some(theme) = input.theme_pref {
        state.theme_pref = theme;
    }
    if let Some(mut mcp) = input.mcp {
        mcp.normalize();
        state.mcp = mcp;
    }
    if let Some(raw_hidden) = input.hidden_apps {
        let mut deduped = Vec::with_capacity(raw_hidden.len());
        for id in raw_hidden {
            if !deduped.contains(&id) {
                deduped.push(id);
            }
        }
        if AppId::all().iter().all(|id| deduped.contains(id)) {
            return Err("至少需要保留一个可见的桌面工具".to_string());
        }
        state.hidden_apps = deduped;
    }
    if let Some(raw_wb_default) = input.workbuddy_default_model {
        let trimmed = raw_wb_default.trim();
        let clean = trimmed
            .strip_prefix(adapters::workbuddy::WORKBUDDY_CUSTOM_LOCAL_PREFIX)
            .unwrap_or(trimmed)
            .trim();
        state.workbuddy_default_model = (!clean.is_empty()).then(|| clean.to_string());
    }
    if let Some(claude_ws) = input.claude_workspace_mode {
        state.claude_workspace_mode = claude_ws;
    }
    if let Some(claude_perm) = input.claude_permission_mode {
        state.claude_permission_mode = claude_perm;
    }
    if let Some(hide_growth) = input.hide_growth_card {
        state.hide_growth_card = hide_growth;
    }
    if let Some(view) = input.home_entry_view {
        state.home_entry_view = view;
    }
    if let Some(entry_order) = input.home_entry_order {
        state.home_entry_order = entry_order;
    }
    if let Some(app_order) = input.desktop_app_order {
        state.desktop_app_order = app_order;
    }
    if let Some(plugin_order) = input.ide_plugin_order {
        state.ide_plugin_order = plugin_order;
    }
    if let Some(editor) = input.selected_ide_editor {
        state.selected_ide_editor = Some(editor);
    }
    if let Some(mode) = input.ui_mode {
        state.ui_mode = mode;
    }
    if let Some(selected) = input.ui_mode_selected {
        state.ui_mode_selected = selected;
    }
    if let Some(term) = input.preferred_terminal {
        let clean = term.trim();
        state.preferred_terminal = (!clean.is_empty()).then(|| clean.to_string());
    }
    if let Some(wd) = input.cli_work_dir {
        let clean = wd.trim();
        state.cli_work_dir = (!clean.is_empty()).then(|| clean.to_string());
    }
    if let Some(raw_ids) = input.read_announcement_ids {
        let mut deduped: Vec<String> = Vec::with_capacity(raw_ids.len());
        for raw in raw_ids {
            let id = raw.trim();
            if !id.is_empty() && !deduped.iter().any(|existing| existing.eq_ignore_ascii_case(id)) {
                deduped.push(id.to_string());
            }
        }
        if deduped.len() > 200 {
            deduped.drain(..deduped.len() - 200);
        }
        state.read_announcement_ids = deduped;
    }
    if let Some(next_ctx_opt) = input.max_context_window {
        match next_ctx_opt {
            None => {
                state.max_context_window = None;
            }
            Some(tokens) => {
                if !(config::MIN_USER_MAX_CONTEXT_WINDOW..=config::MAX_USER_MAX_CONTEXT_WINDOW)
                    .contains(&tokens)
                {
                    return Err(
                        "最大上下文长度须在 32,000 至 1,000,000 tokens 之间".to_string(),
                    );
                }
                state.max_context_window = Some(tokens);
            }
        }
    }

    if prev_codex_default_pure_view != state.codex_default_pure_view {
        adapters::codex::CodexAdapter::sync_default_pure_view(
            paths,
            state.codex_default_pure_view,
        )?;
    }

    let next_mcp_flags = [
        ("image", state.mcp.image),
        ("video", state.mcp.video),
        ("audio", state.mcp.audio),
        ("search", state.mcp.search),
        ("consult", state.mcp.consult),
        ("web_page", state.mcp.web_page),
    ];
    let mcp_changes: Vec<(&'static str, bool)> = prev_mcp_flags
        .iter()
        .zip(next_mcp_flags.iter())
        .filter_map(|((name, prev), (_, next))| (*prev != *next).then_some((*name, *next)))
        .collect();
    let workbuddy_default_changed = prev_workbuddy_default_model != state.workbuddy_default_model;
    let consult_model_changed = prev_consult_model != state.mcp.consult_model;

    if let Err(err) = save_switch_state(paths, &state) {
        let error_kind = telemetry::classify_operation_error(&err);
        if !mcp_changes.is_empty() {
            let enabled_mcps = telemetry::enabled_mcp_names(&state);
            let batch = mcp_changes.len() > 1;
            for &(mcp_name, enabled) in &mcp_changes {
                telemetry::track_mcp_toggle(
                    paths,
                    telemetry::McpToggleTelemetry {
                        mcp_name,
                        enabled,
                        target_app: "tako-switch",
                        ok: false,
                        scope: "builtin",
                        ui_mode: state.ui_mode,
                        batch,
                        enabled_mcps: Some(&enabled_mcps),
                        web_page: Some(state.mcp.web_page),
                        error_kind: Some(error_kind),
                    },
                );
            }
        }
        if workbuddy_default_changed {
            telemetry::track_model_switch_done(
                paths,
                telemetry::ModelSwitchTelemetry {
                    target_app: "workbuddy",
                    model: state.workbuddy_default_model.as_deref().unwrap_or("auto"),
                    ui_mode: state.ui_mode,
                    ok: false,
                    surface: "desktop_default_model",
                    filter_mode: None,
                    enabled_count: None,
                    error_kind: Some(error_kind),
                },
            );
        }
        if consult_model_changed {
            telemetry::track_model_switch_done(
                paths,
                telemetry::ModelSwitchTelemetry {
                    target_app: "mcp_consult",
                    model: &state.mcp.consult_model,
                    ui_mode: state.ui_mode,
                    ok: false,
                    surface: "mcp_consult",
                    filter_mode: None,
                    enabled_count: None,
                    error_kind: Some(error_kind),
                },
            );
        }
        return Err(err);
    }

    let next_edgeone = (
        state.mcp.web_page,
        state.mcp.normalized_edgeone_api_token().map(str::to_string),
        state
            .mcp
            .normalized_edgeone_project_name()
            .map(str::to_string),
    );
    let edgeone_mcp_changed = prev_edgeone != next_edgeone;
    if prev_edgeone.1 != next_edgeone.1 {
        edgeone::invalidate_status_cache(paths);
    }
    let endpoint_or_profile_changed = prev_base != state.normalized_base_url()
        || prev_agy_key != state.agy_api_key
        || prev_name != state.normalized_gateway_name()
        || prev_subtitle != state.normalized_gateway_subtitle()
        || prev_zh != state.prefer_chinese_ui
        || prev_agy_feedback != state.agy_feedback_preset
        || edgeone_mcp_changed;
    let claude_workspace_changed = prev_claude_workspace_mode != state.claude_workspace_mode;
    let claude_permission_changed = prev_claude_permission_mode != state.claude_permission_mode;
    let mut report = ContextSync::default();
    // CLI `~/.claude/settings.json` follows the same preference for any Tako-managed surface
    // (Desktop or CLI). This is a deliberate user takeover (the user just picked the mode),
    // so the chosen value may overwrite the file — while the displaced user-authored value
    // is still captured for later restoration. Management state is derived from disk
    // (`read_claude_cli_mode` / 3p applied profile), not just persisted preferences.
    if claude_permission_changed {
        let cli_managed = crate::cli_tools::read_claude_cli_mode(paths) == AppMode::Tako;
        let desktop_managed = get_adapter(AppId::Claude).read_mode(paths) == AppMode::Tako;
        let enable = cli_managed || desktop_managed;
        if let Err(err) = adapters::claude::ClaudeAdapter::force_claude_code_permission_mode(paths, enable) {
            report.failures.insert("claude".into(), err);
        }
    }
    if sync_context || endpoint_or_profile_changed || prev_ui_mode != state.ui_mode {
        revisions.invalidate_all(paths);
    }
    for &app_id in AppId::all() {
        let context_target = sync_context && matches!(app_id, AppId::Claude | AppId::WorkBuddy);
        if !app_id.requires_local_gateway()
            || !(endpoint_or_profile_changed || context_target || ((claude_workspace_changed || claude_permission_changed) && app_id == AppId::Claude))
        {
            continue;
        }
        let adapter = get_adapter(app_id);
        if adapter.read_mode(paths) == AppMode::Tako {
            if let Err(err) = adapter.apply_mode(paths, AppMode::Tako) {
                report.failures.insert(app_id.as_str().into(), err);
            }
        }
    }
    if sync_context && get_adapter(AppId::Codex).read_mode(paths) != AppMode::Official {
        match agy_proxy::sync_codex_catalog_context_window_from_cache(paths) {
            Ok(_) => report.codex_updated = true,
            Err(err) => { report.failures.insert("codex".into(), err); }
        }
    }
    if workbuddy_default_changed
        && get_adapter(AppId::WorkBuddy).read_mode(paths) == AppMode::Tako
    {
        let _ = adapters::workbuddy::WorkBuddyAdapter::apply_default_model_preference(paths);
    }
    if prev_zh != state.prefer_chinese_ui {
        sync_standalone_chinese_for_installed(paths, state.prefer_chinese_ui);
        let _ = ide_plugins::sync_ide_chinese_preferences(paths, state.prefer_chinese_ui);
    }

    let sync_failed = !sync_context && !report.failures.is_empty();
    if !mcp_changes.is_empty() {
        let enabled_mcps = telemetry::enabled_mcp_names(&state);
        let batch = mcp_changes.len() > 1;
        let mcp_ok = !(sync_failed && edgeone_mcp_changed);
        for &(mcp_name, enabled) in &mcp_changes {
            telemetry::track_mcp_toggle(
                paths,
                telemetry::McpToggleTelemetry {
                    mcp_name,
                    enabled,
                    target_app: "tako-switch",
                    ok: mcp_ok,
                    scope: "builtin",
                    ui_mode: state.ui_mode,
                    batch,
                    enabled_mcps: Some(&enabled_mcps),
                    web_page: Some(state.mcp.web_page),
                    error_kind: (!mcp_ok).then_some("client_sync_failed"),
                },
            );
        }
    }
    if workbuddy_default_changed {
        telemetry::track_model_switch_done(
            paths,
            telemetry::ModelSwitchTelemetry {
                target_app: "workbuddy",
                model: state.workbuddy_default_model.as_deref().unwrap_or("auto"),
                ui_mode: state.ui_mode,
                ok: !sync_failed,
                surface: "desktop_default_model",
                filter_mode: None,
                enabled_count: None,
                error_kind: sync_failed.then_some("client_sync_failed"),
            },
        );
    }
    if consult_model_changed {
        telemetry::track_model_switch_done(
            paths,
            telemetry::ModelSwitchTelemetry {
                target_app: "mcp_consult",
                model: &state.mcp.consult_model,
                ui_mode: state.ui_mode,
                ok: !sync_failed,
                surface: "mcp_consult",
                filter_mode: None,
                enabled_count: None,
                error_kind: sync_failed.then_some("client_sync_failed"),
            },
        );
    }
    if prev_ui_mode != state.ui_mode {
        telemetry::track_ui_mode_switch(paths, prev_ui_mode, state.ui_mode);
    }

    if sync_failed {
        return Err(format!("配置已保存，但客户端同步失败：{}", report.failures.into_values().collect::<Vec<_>>().join("；")));
    }
    Ok(SettingsSave { state, context_sync: sync_context.then_some(report) })
}

fn apply_auto_launch_registration(app: &AppHandle, enabled: bool) -> Result<(), String> {
    let manager = app.autolaunch();
    let result = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };
    result.map_err(|e| format!("更新开机自动启动注册失败: {e}"))
}

#[tauri::command]
async fn save_settings(app: AppHandle, input: SettingsPatch) -> Result<SettingsSave, String> {
    let paths = AppPaths::detect()?;
    let prev_state = read_switch_state(&paths);
    let prev_ui_mode = prev_state.ui_mode;
    let prev_bypass_proxy = prev_state.bypass_system_proxy;
    let prev_proxy_mode = prev_state.proxy_mode;
    let prev_base_url = prev_state.base_url.clone();
    let theme_changed = input.theme_pref.is_some();
    // Apply the OS-level autostart registration first so a failing platform
    // operation aborts the whole save without persisting a divergent preference.
    if let Some(desired) = input.auto_launch_at_login {
        apply_auto_launch_registration(&app, desired)?;
    }
    let state = apply_settings_patch_for_paths(&paths, input)?;
    if prev_bypass_proxy != state.bypass_system_proxy
        || prev_proxy_mode != state.proxy_mode
        || prev_base_url != state.base_url
    {
        remote_bridge::clear_remote_hub_access_cache();
    }
    if prev_ui_mode != state.ui_mode {
        let paths_bg = paths.clone();
        tauri::async_runtime::spawn(async move {
            for id in [AppId::Claude, AppId::WorkBuddy, AppId::Codex] {
                let _ = refresh_active_client(&paths_bg, id).await;
            }
        });
    }
    if theme_changed {
        if let Some(win) = app.get_webview_window("main") {
            apply_native_window_appearance(&win, state.theme_pref, None);
        }
    }
    refresh_tray(&app, &paths);
    Ok(state)
}

/// Fetches the public Tako announcement feed (`GET /api/status` → `data.announcements`).
/// Network errors are surfaced to the caller so the UI can degrade silently.
#[tauri::command]
async fn fetch_tako_announcements(
    force_refresh: Option<bool>,
) -> Result<Vec<announcements::TakoAnnouncement>, String> {
    let paths = AppPaths::detect()?;
    let state = read_switch_state(&paths);
    let bypass = network::resolve_bypass_for_state(&paths, &state).await;
    announcements::fetch_announcements(
        &state.normalized_base_url(),
        bypass,
        force_refresh.unwrap_or(false),
    )
    .await
}

#[tauri::command]
async fn run_network_diagnostics() -> Result<network::NetworkDiagnosticsReport, String> {
    let paths = AppPaths::detect()?;
    Ok(network::run_network_diagnostics(&paths).await)
}

#[tauri::command]
async fn get_network_runtime_status() -> Result<network::NetworkRuntimeStatus, String> {
    let paths = AppPaths::detect()?;
    Ok(network::get_network_runtime_status(&paths).await)
}

/// Marks one or more announcements as read in the local SwitchState ledger.
#[tauri::command]
fn mark_announcements_read(ids: Vec<String>) -> Result<SwitchState, String> {
    let paths = AppPaths::detect()?;
    let mut state = read_switch_state(&paths);
    let mut changed = false;
    for raw in ids {
        let id = raw.trim();
        if id.is_empty() {
            continue;
        }
        if !state
            .read_announcement_ids
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(id))
        {
            state.read_announcement_ids.push(id.to_string());
            changed = true;
        }
    }
    if state.read_announcement_ids.len() > 200 {
        let keep_from = state.read_announcement_ids.len() - 200;
        state.read_announcement_ids.drain(..keep_from);
    }
    if changed {
        save_switch_state(&paths, &state)?;
    }
    Ok(state)
}

#[cfg(target_os = "windows")]
fn apply_windows_dwm_frame_attributes<R: tauri::Runtime>(
    win: &tauri::WebviewWindow<R>,
    is_dark: bool,
) {
    let Ok(hwnd_raw) = win.hwnd() else { return };
    let hwnd = hwnd_raw.0;
    if hwnd.is_null() {
        return;
    }
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWCP_ROUND: u32 = 2;
    const DWMWA_BORDER_COLOR: u32 = 34;

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: *mut std::ffi::c_void,
            attribute: u32,
            pv_attribute: *const std::ffi::c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    let corner_pref: u32 = DWMWCP_ROUND;
    // COLORREF uses 0x00BBGGRR: light #e1e5ec -> 0x00ECE5E1, dark #242b3d -> 0x003D2B24
    let border_color: u32 = if is_dark { 0x003D_2B24 } else { 0x00EC_E5E1 };

    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner_pref as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border_color as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

pub(crate) fn apply_native_window_appearance<R: tauri::Runtime>(
    win: &tauri::WebviewWindow<R>,
    theme_pref: config::ThemePref,
    resolved_dark: Option<bool>,
) {
    let native_theme = match theme_pref {
        config::ThemePref::Light => Some(tauri::Theme::Light),
        config::ThemePref::Dark => Some(tauri::Theme::Dark),
        config::ThemePref::System => None,
    };
    let _ = win.set_theme(native_theme);

    let is_dark = match theme_pref {
        config::ThemePref::Dark => true,
        config::ThemePref::Light => false,
        config::ThemePref::System => {
            resolved_dark.unwrap_or_else(|| matches!(win.theme(), Ok(tauri::Theme::Dark)))
        }
    };
    let bg_color = if is_dark {
        tauri::window::Color(15, 18, 25, 255)
    } else {
        tauri::window::Color(247, 248, 251, 255)
    };
    let _ = win.set_background_color(Some(bg_color));

    #[cfg(target_os = "windows")]
    apply_windows_dwm_frame_attributes(win, is_dark);
}

#[tauri::command]
fn sync_window_theme(app: AppHandle, theme_pref: config::ThemePref, is_dark: bool) {
    if let Some(win) = app.get_webview_window("main") {
        apply_native_window_appearance(&win, theme_pref, Some(is_dark));
    }
}

#[tauri::command]
fn show_window_system_menu(window: tauri::WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        let Ok(hwnd_raw) = window.hwnd() else { return };
        let hwnd = hwnd_raw.0;
        if hwnd.is_null() {
            return;
        }
        #[repr(C)]
        struct Point {
            x: i32,
            y: i32,
        }
        const TPM_LEFTALIGN: u32 = 0x0000;
        const TPM_TOPALIGN: u32 = 0x0000;
        const TPM_RIGHTBUTTON: u32 = 0x0002;
        const TPM_RETURNCMD: u32 = 0x0100;
        const WM_SYSCOMMAND: u32 = 0x0112;
        const MF_BYCOMMAND: u32 = 0x0000;
        const MF_ENABLED: u32 = 0x0000;
        const MF_GRAYED: u32 = 0x0001;
        const SC_RESTORE: u32 = 0xF120;
        const SC_MOVE: u32 = 0xF010;
        const SC_SIZE: u32 = 0xF000;
        const SC_MINIMIZE: u32 = 0xF020;
        const SC_MAXIMIZE: u32 = 0xF030;
        const SC_CLOSE: u32 = 0xF060;

        #[link(name = "user32")]
        extern "system" {
            fn GetSystemMenu(hwnd: *mut std::ffi::c_void, revert: i32) -> *mut std::ffi::c_void;
            fn EnableMenuItem(hmenu: *mut std::ffi::c_void, id: u32, enable: u32) -> i32;
            fn GetCursorPos(point: *mut Point) -> i32;
            fn SetForegroundWindow(hwnd: *mut std::ffi::c_void) -> i32;
            fn TrackPopupMenu(
                hmenu: *mut std::ffi::c_void,
                flags: u32,
                x: i32,
                y: i32,
                reserved: i32,
                hwnd: *mut std::ffi::c_void,
                rect: *const std::ffi::c_void,
            ) -> i32;
            fn PostMessageW(
                hwnd: *mut std::ffi::c_void,
                msg: u32,
                wparam: usize,
                lparam: isize,
            ) -> i32;
        }

        let maximized = window.is_maximized().unwrap_or(false);
        unsafe {
            let hmenu = GetSystemMenu(hwnd, 0);
            if hmenu.is_null() {
                return;
            }
            let _ = EnableMenuItem(
                hmenu,
                SC_RESTORE,
                MF_BYCOMMAND | if maximized { MF_ENABLED } else { MF_GRAYED },
            );
            let _ = EnableMenuItem(
                hmenu,
                SC_MOVE,
                MF_BYCOMMAND | if maximized { MF_GRAYED } else { MF_ENABLED },
            );
            let _ = EnableMenuItem(
                hmenu,
                SC_SIZE,
                MF_BYCOMMAND | if maximized { MF_GRAYED } else { MF_ENABLED },
            );
            let _ = EnableMenuItem(hmenu, SC_MINIMIZE, MF_BYCOMMAND | MF_ENABLED);
            let _ = EnableMenuItem(
                hmenu,
                SC_MAXIMIZE,
                MF_BYCOMMAND | if maximized { MF_GRAYED } else { MF_ENABLED },
            );
            let _ = EnableMenuItem(hmenu, SC_CLOSE, MF_BYCOMMAND | MF_ENABLED);

            let mut pt = Point { x: 0, y: 0 };
            if GetCursorPos(&mut pt) == 0 {
                return;
            }
            let _ = SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                hmenu,
                TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            );
            if cmd != 0 {
                let _ = PostMessageW(hwnd, WM_SYSCOMMAND, cmd as usize, 0);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
    }
}

#[tauri::command]
async fn check_node_runtime() -> Result<adapters::NodeRuntimeInfo, String> {
    Ok(tokio::task::spawn_blocking(adapters::detect_node_runtime)
        .await
        .unwrap_or_else(|_| adapters::NodeRuntimeInfo::unavailable()))
}

fn sync_legacy_edgeone_mcp_for_tako_clients(paths: &AppPaths) {
    let _ = adapters::claude::ClaudeAdapter::ensure_tako_profile_up_to_date(paths);
    // CLI-only Tako installs (Desktop in Official mode or absent) never pass through the
    // profile repair above, so converge their permission-mode default here instead.
    let _ = adapters::claude::ClaudeAdapter::ensure_claude_code_cli_permission_mode_up_to_date(paths);
    if config::read_main_api_key(paths).is_some() {
        let codex = adapters::codex::CodexAdapter;
        let legacy_managed = codex.read_mode(paths) == AppMode::Tako
            && adapters::codex::CodexAdapter::read_doc(paths)
                .map(|doc| {
                    !adapters::codex::CodexAdapter::is_managed_config_doc(&doc)
                        || adapters::codex::CodexAdapter::needs_managed_work_hardening(paths, &doc)
                })
                .unwrap_or(false);
        {
            let _guard = catalog_sync::lock();
            if codex.read_mode(paths) == AppMode::Tako
                && (adapters::codex::CodexAdapter::needs_mcp_refresh(paths) || legacy_managed)
            {
                // needs_mcp_refresh covers MCP drift; legacy_managed migrates the
                // retired custom-provider full-managed config onto the built-in
                // provider detour (fixes threads pinned to the official provider
                // leaking the hijacked key to api.openai.com — the 401 report).
                let _ = codex.apply_mode(paths, AppMode::Tako);
            }
            let wb = adapters::workbuddy::WorkBuddyAdapter;
            if wb.read_mode(paths) == AppMode::Tako
                && adapters::workbuddy::WorkBuddyAdapter::needs_mcp_refresh(paths)
            {
                let _ = wb.apply_mode(paths, AppMode::Tako);
            }
        }
    }
    if config::effective_agy_api_key(paths).is_some() {
        let _guard = catalog_sync::lock();
        let agy = adapters::antigravity::AntigravityAdapter;
        if agy.read_mode(paths) == AppMode::Tako
            && adapters::antigravity::AntigravityAdapter::needs_mcp_refresh(paths)
        {
            let _ = agy.apply_mode(paths, AppMode::Tako);
        }
    }
}

#[tauri::command]
async fn get_edgeone_status(
    refresh_account: Option<bool>,
    cache_only: Option<bool>,
) -> Result<edgeone::EdgeOneStatus, String> {
    let paths = AppPaths::detect()?;
    if cache_only.unwrap_or(false) {
        return tokio::task::spawn_blocking(move || edgeone::get_status_cached_only(&paths))
            .await
            .map_err(|e| format!("读取 EdgeOne 缓存状态失败: {e}"));
    }
    Ok(edgeone::get_status(&paths, refresh_account.unwrap_or(true)).await)
}

#[tauri::command]
async fn list_edgeone_sites() -> Result<Vec<edgeone::EdgeOneSiteRecord>, String> {
    let paths = AppPaths::detect()?;
    tokio::task::spawn_blocking(move || edgeone_sites::list_sites(&paths))
        .await
        .map_err(|e| format!("读取本地站点列表失败: {e}"))
}

#[tauri::command]
async fn inspect_edgeone_source(
    path: String,
) -> Result<edgeone::EdgeOneSourceInspection, String> {
    let paths = AppPaths::detect()?;
    tokio::task::spawn_blocking(move || edgeone_sites::inspect_deploy_source(&paths, &path))
        .await
        .map_err(|e| format!("检测待部署目录失败: {e}"))?
}

#[tauri::command]
async fn pick_edgeone_source(kind: Option<String>) -> Result<Option<String>, String> {
    let kind_str = kind.unwrap_or_else(|| "folder".to_string());
    tokio::task::spawn_blocking(move || edgeone_sites::pick_deploy_source(&kind_str))
        .await
        .map_err(|e| format!("打开文件选择器失败: {e}"))?
}

#[tauri::command]
async fn create_edgeone_sample_site() -> Result<edgeone::EdgeOneSourceInspection, String> {
    let paths = AppPaths::detect()?;
    tokio::task::spawn_blocking(move || edgeone_sites::create_sample_site(&paths))
        .await
        .map_err(|e| format!("创建演示站点失败: {e}"))?
}

#[tauri::command]
async fn deploy_edgeone_website(
    app: AppHandle,
    req: edgeone::EdgeOneDeployRequest,
    deploy_guard: tauri::State<'_, edgeone::EdgeOneDeployGuard>,
) -> Result<edgeone::EdgeOneDeployResult, String> {
    let paths = AppPaths::detect()?;
    let handle = app.clone();
    let started = std::time::Instant::now();
    let mut deploy_req = req;
    if deploy_req.source.is_none() {
        deploy_req.source = Some("ui".to_string());
    }
    let env_label = deploy_req
        .environment
        .clone()
        .unwrap_or_else(|| "production".to_string());
    let res = edgeone::deploy_website_with_progress(
        &paths,
        deploy_req,
        Some(deploy_guard.inner()),
        move |ev| {
            let _ = handle.emit("edgeone-deploy-progress", &ev);
        },
    )
    .await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match res {
        Ok(outcome) => {
            telemetry::track_event(
                &paths,
                "edgeone_deploy",
                "tako-switch",
                true,
                elapsed_ms,
                serde_json::json!({ "environment": env_label }),
            );
            let _ = app.emit("edgeone-sites-changed", ());
            Ok(outcome)
        }
        Err(err) => {
            telemetry::track_event(
                &paths,
                "edgeone_deploy",
                "tako-switch",
                false,
                elapsed_ms,
                serde_json::json!({ "environment": env_label }),
            );
            Err(err)
        }
    }
}

#[tauri::command]
fn cancel_edgeone_deploy(
    deploy_guard: tauri::State<'_, edgeone::EdgeOneDeployGuard>,
) -> Result<bool, String> {
    Ok(deploy_guard.cancel())
}

#[tauri::command]
async fn update_edgeone_site_meta(
    app: AppHandle,
    patch: edgeone::EdgeOneSiteMetaPatch,
) -> Result<Vec<edgeone::EdgeOneSiteRecord>, String> {
    let paths = AppPaths::detect()?;
    let sites = tokio::task::spawn_blocking(move || edgeone_sites::update_site_meta(&paths, patch))
        .await
        .map_err(|e| format!("更新站点信息失败: {e}"))??;
    let _ = app.emit("edgeone-sites-changed", ());
    Ok(sites)
}

#[tauri::command]
async fn remove_edgeone_site_record(
    app: AppHandle,
    id: String,
) -> Result<Vec<edgeone::EdgeOneSiteRecord>, String> {
    let paths = AppPaths::detect()?;
    let sites = tokio::task::spawn_blocking(move || edgeone_sites::remove_site_record(&paths, &id))
        .await
        .map_err(|e| format!("移除站点记录失败: {e}"))??;
    let _ = app.emit("edgeone-sites-changed", ());
    Ok(sites)
}

#[tauri::command]
async fn check_edgeone_sites_health(
    urls: Vec<String>,
) -> Result<Vec<edgeone::EdgeOneSiteHealth>, String> {
    let paths = AppPaths::detect()?;
    Ok(edgeone_sites::check_sites_health(&paths, urls).await)
}

#[tauri::command]
async fn open_local_path(path: String) -> Result<(), String> {
    let paths = AppPaths::detect()?;
    tokio::task::spawn_blocking(move || edgeone_sites::open_local_path(&paths, &path))
        .await
        .map_err(|e| format!("打开本地目录失败: {e}"))?
}

#[tauri::command]
async fn edgeone_env_list(
    project_path: String,
    project_name: Option<String>,
    environment: Option<String>,
) -> Result<Vec<edgeone::EdgeOneEnvVar>, String> {
    let paths = AppPaths::detect()?;
    edgeone_sites::env_list(
        &paths,
        &project_path,
        project_name.as_deref(),
        environment.as_deref(),
    )
    .await
}

#[tauri::command]
async fn edgeone_env_set(
    project_path: String,
    project_name: Option<String>,
    key: String,
    value: String,
    environment: Option<String>,
) -> Result<Vec<edgeone::EdgeOneEnvVar>, String> {
    let paths = AppPaths::detect()?;
    edgeone_sites::env_set(
        &paths,
        &project_path,
        project_name.as_deref(),
        &key,
        &value,
        environment.as_deref(),
    )
    .await
}

#[tauri::command]
async fn edgeone_env_remove(
    project_path: String,
    project_name: Option<String>,
    key: String,
    environment: Option<String>,
) -> Result<Vec<edgeone::EdgeOneEnvVar>, String> {
    let paths = AppPaths::detect()?;
    edgeone_sites::env_remove(
        &paths,
        &project_path,
        project_name.as_deref(),
        &key,
        environment.as_deref(),
    )
    .await
}

#[tauri::command]
async fn edgeone_env_pull(
    project_path: String,
    project_name: Option<String>,
    environment: Option<String>,
) -> Result<String, String> {
    let paths = AppPaths::detect()?;
    edgeone_sites::env_pull(
        &paths,
        &project_path,
        project_name.as_deref(),
        environment.as_deref(),
    )
    .await
}

#[tauri::command]
async fn install_edgeone_runtime(
    app: AppHandle,
    force_upgrade: Option<bool>,
    op_lock: tauri::State<'_, edgeone::EdgeOneOpLock>,
) -> Result<edgeone::EdgeOneStatus, String> {
    let _guard = op_lock.0.lock().await;
    let paths = AppPaths::detect()?;
    let handle = app.clone();
    edgeone::ensure_edgeone_cli(&paths, force_upgrade.unwrap_or(false), &move |ev| {
        let _ = handle.emit("edgeone-progress", &ev);
    })
    .await?;
    Ok(edgeone::get_status(&paths, true).await)
}

#[tauri::command]
async fn login_edgeone(
    app: AppHandle,
    site: Option<String>,
    login_guard: tauri::State<'_, edgeone::EdgeOneLoginGuard>,
    op_lock: tauri::State<'_, edgeone::EdgeOneOpLock>,
) -> Result<edgeone::EdgeOneStatus, String> {
    let _guard = op_lock.0.lock().await;
    let paths = AppPaths::detect()?;
    let handle = app.clone();
    let started = std::time::Instant::now();
    let site_str = site.unwrap_or_else(|| "china".to_string());
    let res = edgeone::start_login(&paths, &site_str, login_guard.inner(), move |ev| {
        let _ = handle.emit("edgeone-progress", &ev);
    })
    .await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match res {
        Ok(status) => {
            sync_legacy_edgeone_mcp_for_tako_clients(&paths);
            telemetry::track_event(
                &paths,
                "edgeone_login",
                "tako-switch",
                true,
                elapsed_ms,
                serde_json::json!({ "site": site_str }),
            );
            let _ = app.emit("state-changed", ());
            Ok(status)
        }
        Err(err) => {
            telemetry::track_event(
                &paths,
                "edgeone_login",
                "tako-switch",
                false,
                elapsed_ms,
                serde_json::json!({ "site": site_str }),
            );
            Err(err)
        }
    }
}

#[tauri::command]
fn cancel_edgeone_login(
    login_guard: tauri::State<'_, edgeone::EdgeOneLoginGuard>,
) -> Result<bool, String> {
    Ok(login_guard.cancel())
}

#[tauri::command]
async fn switch_edgeone_workspace(
    workspace: String,
    op_lock: tauri::State<'_, edgeone::EdgeOneOpLock>,
) -> Result<edgeone::EdgeOneStatus, String> {
    let _guard = op_lock.0.lock().await;
    let paths = AppPaths::detect()?;
    edgeone::switch_workspace(&paths, &workspace).await
}

#[tauri::command]
async fn logout_edgeone(
    op_lock: tauri::State<'_, edgeone::EdgeOneOpLock>,
) -> Result<edgeone::EdgeOneStatus, String> {
    let _guard = op_lock.0.lock().await;
    let paths = AppPaths::detect()?;
    edgeone::logout(&paths).await
}

fn should_sync_standalone_locale(paths: &AppPaths, app_id: AppId, enable: bool) -> bool {
    if !enable {
        return true;
    }
    let adapter = get_adapter(app_id);
    if adapter.detect_install(paths).installed || adapter.read_mode(paths) == AppMode::Tako {
        return true;
    }
    match app_id {
        AppId::DshTako | AppId::WorkBuddy => false,
        AppId::Codex => paths.codex_dir.exists(),
        AppId::Claude => {
            paths.claude_1p_dir.exists()
                || paths.claude_3p_dir.exists()
                || paths.home.join(".claude").exists()
                || paths.claude_app_override_dir.is_some()
        }
        AppId::Antigravity => {
            paths.home.join(".gemini").exists() || paths.agy_app_override_dir.is_some()
        }
    }
}

pub fn sync_standalone_chinese_for_installed(paths: &AppPaths, enable: bool) {
    if should_sync_standalone_locale(paths, AppId::Codex, enable) {
        let _ = adapters::codex::CodexAdapter::sync_standalone_chinese_locale(paths, enable);
    }
    if should_sync_standalone_locale(paths, AppId::Claude, enable) {
        let _ = adapters::claude::ClaudeAdapter::sync_standalone_chinese_locale(paths, enable);
    }
    if should_sync_standalone_locale(paths, AppId::Antigravity, enable) {
        let _ =
            adapters::antigravity::AntigravityAdapter::sync_standalone_chinese_locale(paths, enable);
    }
}

fn inspect_ui_patch_for_app(paths: &AppPaths, app_id: AppId) -> adapters::UiPatchInfo {
    match app_id {
        AppId::Claude => adapters::inspect_claude_ui_patch(paths),
        AppId::Antigravity => adapters::inspect_antigravity_ui_patch(paths),
        _ => adapters::UiPatchInfo::not_applicable(),
    }
}

fn run_raw_ui_patch_action(
    paths: &AppPaths,
    app_id: AppId,
    action: &str,
) -> Result<adapters::UiPatchInfo, String> {
    match (app_id, action) {
        (AppId::Claude, "patch") => adapters::patch_claude_ui_for_paths(paths),
        (AppId::Claude, "restore") => adapters::restore_claude_ui_for_paths(paths),
        (AppId::Antigravity, "patch") => adapters::patch_antigravity_ui_for_paths(paths),
        (AppId::Antigravity, "restore") => adapters::restore_antigravity_ui_for_paths(paths),
        (_, "patch" | "restore") => Err(format!("{} 不支持界面资源包补丁操作", app_id.display_name())),
        _ => Err(format!("不支持的界面补丁动作: {action}")),
    }
}

/// Run a raw patch/restore while isolating panics so one malformed bundle can never poison the
/// global UI patch lock or silently abort the background sync loop.
fn run_raw_ui_patch_action_catching(
    paths: &AppPaths,
    app_id: AppId,
    action: &str,
) -> Result<adapters::UiPatchInfo, String> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_raw_ui_patch_action(paths, app_id, action)
    })) {
        Ok(res) => res,
        Err(payload) => {
            let detail = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "未知内部错误".to_string());
            Err(format!(
                "{} 界面补丁内部异常: {detail}",
                ui_patch_app_label(app_id)
            ))
        }
    }
}

#[cfg(target_os = "windows")]
fn try_windows_elevated_ui_patch(
    paths: &AppPaths,
    app_id: AppId,
    action: &str,
) -> Result<bool, String> {
    if paths.is_test || std::env::var("TAKO_SWITCH_ELEVATED").as_deref() == Ok("1") {
        return Ok(false);
    }
    let exe = std::env::current_exe().map_err(|e| format!("无法定位当前程序路径: {e}"))?;
    let exe_escaped = exe.to_string_lossy().replace('\'', "''");
    let app_str = app_id.as_str();
    let script = format!(
        "$p = Start-Process -FilePath '{exe_escaped}' -ArgumentList 'ui-patch-worker','--app','{app_str}','--action','{action}' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; if ($null -eq $p) {{ exit 1 }}; exit $p.ExitCode"
    );
    let out = { let mut cmd = std::process::Command::new("powershell.exe"); cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ]); crate::win_quiet::quiet(cmd) }
    .output()
    .map_err(|e| format!("拉起管理员提权进程失败: {e}"))?;
    Ok(out.status.success())
}

fn quit_app_and_wait_for_ui_patch(
    paths: &AppPaths,
    app_id: AppId,
    force_on_windows: bool,
    auto_restart: bool,
) -> Result<bool, String> {
    if paths.is_test {
        return Ok(false);
    }
    let adapter = get_adapter(app_id);
    let was_running = adapter.is_running(paths);
    if !was_running {
        return Ok(false);
    }
    let should_quit = auto_restart || (cfg!(target_os = "windows") && force_on_windows);
    if !should_quit {
        return Ok(false);
    }
    adapter.quit_app(paths)?;
    let max_polls = if cfg!(target_os = "windows") { 20 } else { 3 };
    let poll_ms = if cfg!(target_os = "windows") { 200 } else { 150 };
    for _ in 0..max_polls {
        if !adapter.is_running(paths) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(poll_ms));
    }
    Ok(true)
}

fn execute_ui_patch_action_for_paths(
    paths: &AppPaths,
    app_id: AppId,
    action: &str,
    auto_restart: bool,
) -> Result<adapters::UiPatchInfo, String> {
    if action == "patch" {
        if pack_registry::is_pack_explicitly_disabled(paths, pack_registry::PackId::ClientHarness) {
            return Err(
                "外部客户端 Harness 增强包（ClientHarness）已卸载或禁用，请先在「模块盒」中重新启用后再执行界面汉化"
                    .to_string(),
            );
        }
        let detected_ver = get_adapter(app_id).detect_install(paths).version;
        pack_registry::check_client_harness_if_recipes_configured(
            paths,
            app_id.as_str(),
            detected_ver.as_deref(),
        )?;
    }
    let _op_guard = acquire_ui_patch_op_lock(std::time::Duration::from_secs(
        UI_PATCH_LOCK_WAIT_TIMEOUT_SECS,
    ))?;
    let quit_for_patch = quit_app_and_wait_for_ui_patch(paths, app_id, true, auto_restart)?;

    let res = {
        #[cfg(target_os = "windows")]
        {
            match run_raw_ui_patch_action_catching(paths, app_id, action) {
                Ok(info) => Ok(info),
                Err(err) => {
                    if !paths.is_test
                        && adapters::parse_ui_patch_block_error(&err)
                            .is_some_and(|p| p.kind == adapters::UiPatchBlockKind::WindowsUac)
                    {
                        if let Ok(true) = try_windows_elevated_ui_patch(paths, app_id, action) {
                            Ok(inspect_ui_patch_for_app(paths, app_id))
                        } else {
                            Err(err)
                        }
                    } else {
                        Err(err)
                    }
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            run_raw_ui_patch_action_catching(paths, app_id, action)
        }
    };

    if quit_for_patch && !paths.is_test {
        let _ = client_monitor::launch_and_monitor(paths, app_id, "ui_patch_relaunch");
    }
    res
}

/// Silently upgrades outdated / post-upgrade UI localization patches for installed apps
/// when `prefer_chinese_ui` is enabled. Never kills a running client; running apps are
/// recorded in `deferred_running` so they can be synced automatically once closed.
pub fn auto_sync_pending_ui_patches_for_paths(
    paths: &AppPaths,
    include_unpatched_for: Option<AppId>,
) -> AutoUiSyncReport {
    auto_sync_pending_ui_patches_for_paths_impl(paths, include_unpatched_for, true, |_| {})
}

pub fn auto_sync_pending_ui_patches_for_paths_with_progress<F>(
    paths: &AppPaths,
    include_unpatched_for: Option<AppId>,
    on_progress: F,
) -> AutoUiSyncReport
where
    F: FnMut(UiPatchProgressEvent),
{
    auto_sync_pending_ui_patches_for_paths_impl(paths, include_unpatched_for, false, on_progress)
}

fn auto_sync_pending_ui_patches_for_paths_impl<F>(
    paths: &AppPaths,
    include_unpatched_for: Option<AppId>,
    wait_for_lock: bool,
    mut on_progress: F,
) -> AutoUiSyncReport
where
    F: FnMut(UiPatchProgressEvent),
{
    let mut report = AutoUiSyncReport::default();
    if !read_switch_state(paths).prefer_chinese_ui
        || !pack_registry::is_pack_enabled(paths, pack_registry::PackId::ClientHarness)
    {
        return report;
    }
    let _guard = if wait_for_lock {
        // Explicit install/upgrade sync waits briefly so the freshly installed client gets its
        // patch before launch; background auto-sync skips when another op is in progress.
        match acquire_ui_patch_op_lock(std::time::Duration::from_secs(60)) {
            Ok(guard) => guard,
            Err(_) => return report,
        }
    } else {
        match try_acquire_ui_patch_op_lock() {
            Some(guard) => guard,
            None => return report,
        }
    };

    let mut pending_targets: Vec<AppId> = Vec::new();
    for &app_id in &[AppId::Claude, AppId::Antigravity] {
        let info = inspect_ui_patch_for_app(paths, app_id);
        let needs_sync = info.status == adapters::UiPatchStatus::OutdatedAfterUpgrade
            || (info.status == adapters::UiPatchStatus::Patched && info.update_available)
            || (include_unpatched_for == Some(app_id)
                && info.status == adapters::UiPatchStatus::Unpatched);
        if !needs_sync {
            continue;
        }
        if !paths.is_test && get_adapter(app_id).is_running(paths) {
            report.deferred_running.push(app_id);
            continue;
        }
        let detected_ver = get_adapter(app_id).detect_install(paths).version;
        if let Err(err) = pack_registry::check_client_harness_if_recipes_configured(
            paths,
            app_id.as_str(),
            detected_ver.as_deref(),
        ) {
            report.failed.push((app_id, err));
            continue;
        }
        pending_targets.push(app_id);
    }

    let total = pending_targets.len();
    for (idx, app_id) in pending_targets.into_iter().enumerate() {
        let label = ui_patch_app_label(app_id);
        let start_pct = 18u8
            .saturating_add(((idx as u16) * 72 / (total.max(1) as u16)) as u8)
            .min(86);
        let done_pct = 18u8
            .saturating_add((((idx + 1) as u16) * 72 / (total.max(1) as u16)) as u8)
            .min(94);
        on_progress(UiPatchProgressEvent {
            scope: "auto".into(),
            action: "patch".into(),
            stage: "patching".into(),
            percent: start_pct,
            message: format!("检测到汉化版本更新，正在自动为 {label} 汉化中..."),
            current_app: Some(app_id),
        });
        match run_raw_ui_patch_action_catching(paths, app_id, "patch") {
            Ok(_) => {
                match app_id {
                    AppId::Claude => {
                        let _ = adapters::claude::ClaudeAdapter::sync_standalone_chinese_locale(
                            paths, true,
                        );
                    }
                    AppId::Antigravity => {
                        let _ = adapters::antigravity::AntigravityAdapter::sync_standalone_chinese_locale(
                            paths, true,
                        );
                    }
                    _ => {}
                }
                report.updated.push(app_id);
                on_progress(UiPatchProgressEvent {
                    scope: "auto".into(),
                    action: "patch".into(),
                    stage: "patching".into(),
                    percent: done_pct,
                    message: format!("{label} 简体中文已自动更新"),
                    current_app: Some(app_id),
                });
            }
            Err(err) => {
                let message = readable_ui_patch_error(&err);
                report.failed.push((app_id, message));
            }
        }
    }

    if !report.failed.is_empty() {
        let summary = report
            .failed
            .iter()
            .map(|(id, msg)| format!("{}：{msg}", ui_patch_app_label(*id)))
            .collect::<Vec<_>>()
            .join("；");
        let failed_app = report.failed.last().map(|(id, _)| *id);
        on_progress(UiPatchProgressEvent {
            scope: "auto".into(),
            action: "patch".into(),
            stage: "error".into(),
            percent: 100,
            message: format!("自动更新汉化未完成：{summary}"),
            current_app: failed_app,
        });
    } else if !report.updated.is_empty() {
        let names = report
            .updated
            .iter()
            .map(|id| ui_patch_app_label(*id))
            .collect::<Vec<_>>()
            .join("、");
        on_progress(UiPatchProgressEvent {
            scope: "auto".into(),
            action: "patch".into(),
            stage: "done".into(),
            percent: 100,
            message: format!("汉化版本已自动更新完成（{names}）"),
            current_app: None,
        });
    }

    report
}

static AUTO_UI_SYNC_LAST_ERROR: std::sync::OnceLock<std::sync::Mutex<Option<String>>> =
    std::sync::OnceLock::new();

fn auto_ui_sync_last_error() -> &'static std::sync::Mutex<Option<String>> {
    AUTO_UI_SYNC_LAST_ERROR.get_or_init(|| std::sync::Mutex::new(None))
}

/// Decide whether an auto-sync round's buffered progress events should be delivered to the UI.
///
/// An identical repeated failure is suppressed as a **whole round** (including the initial
/// 18% "patching" event) so the progress card is never reopened without a matching terminal
/// event. When the round did not actually attempt anything (lock busy or nothing to sync),
/// the previous failure signature is kept so the next real retry still dedupes correctly.
fn auto_sync_should_emit_progress(
    previous_error: Option<&str>,
    events: &[UiPatchProgressEvent],
    report: &AutoUiSyncReport,
) -> (Option<String>, bool) {
    let attempted =
        !events.is_empty() || !report.updated.is_empty() || !report.failed.is_empty();
    if !attempted {
        return (previous_error.map(str::to_string), false);
    }
    let current_error = events
        .iter()
        .rev()
        .find(|evt| evt.stage == "error")
        .map(|evt| evt.message.clone());
    let identical_failure = current_error.is_some()
        && previous_error == current_error.as_deref()
        && report.updated.is_empty()
        && report.deferred_running.is_empty();
    (current_error, !identical_failure)
}

/// Run one auto-sync round, buffering its progress events until the outcome is known so an
/// identical repeated failure can be dropped as a whole instead of flashing the progress card
/// at 40% with no terminal event. Returns `(report, next_failure_signature, progress_emitted)`.
pub(crate) fn execute_auto_sync_round_with_dedupe<E>(
    paths: &AppPaths,
    previous_error: Option<String>,
    mut emit: E,
) -> (AutoUiSyncReport, Option<String>, bool)
where
    E: FnMut(&UiPatchProgressEvent),
{
    let mut buffered: Vec<UiPatchProgressEvent> = Vec::new();
    let report = auto_sync_pending_ui_patches_for_paths_with_progress(paths, None, |evt| {
        buffered.push(evt);
    });
    let (next_error, should_emit) =
        auto_sync_should_emit_progress(previous_error.as_deref(), &buffered, &report);
    let progress_emitted = should_emit && !buffered.is_empty();
    if should_emit {
        for evt in &buffered {
            emit(evt);
        }
    }
    (report, next_error, progress_emitted)
}

async fn run_background_ui_patch_auto_sync(app: &AppHandle, fetch_remote_packs: bool) {
    let Ok(paths) = AppPaths::detect() else {
        return;
    };
    if !read_switch_state(&paths).prefer_chinese_ui
        || !pack_registry::is_pack_enabled(&paths, pack_registry::PackId::ClientHarness)
    {
        return;
    }
    let fetched_packs = if fetch_remote_packs {
        adapters::refresh_remote_i18n_packs(&paths).await
    } else {
        Vec::new()
    };

    let paths_for_sync = paths.clone();
    let app_for_progress = app.clone();
    let sync_result = tauri::async_runtime::spawn_blocking(move || {
        let previous_error = auto_ui_sync_last_error()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let (report, next_error, progress_emitted) = execute_auto_sync_round_with_dedupe(
            &paths_for_sync,
            previous_error,
            |evt| {
                let _ = app_for_progress.emit("ui-patch-progress", evt);
            },
        );
        *auto_ui_sync_last_error()
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = next_error;
        (report, progress_emitted)
    })
    .await;

    let (report, progress_emitted) = match sync_result {
        Ok(pair) => pair,
        Err(join_err) => {
            let message = format!("自动更新汉化任务异常中断：{join_err}");
            let _ = app.emit(
                "ui-patch-progress",
                UiPatchProgressEvent {
                    scope: "auto".into(),
                    action: "patch".into(),
                    stage: "error".into(),
                    percent: 100,
                    message,
                    current_app: None,
                },
            );
            return;
        }
    };

    if !report.updated.is_empty() || !fetched_packs.is_empty() || progress_emitted {
        refresh_tray(app, &paths);
        let _ = app.emit("state-changed", ());
    }
    if !report.updated.is_empty()
        || !report.deferred_running.is_empty()
        || (progress_emitted && !report.failed.is_empty())
    {
        let failures = report
            .failed
            .into_iter()
            .map(|(app_id, message)| UiPatchFailureEvent { app_id, message })
            .collect::<Vec<_>>();
        let _ = app.emit(
            "ui-patch-auto-synced",
            &UiPatchAutoSyncEvent {
                updated_apps: report.updated,
                deferred_running_apps: report.deferred_running,
                failures,
            },
        );
    }
}

/// Decoupled Chinese UI toggle & ASAR synchronization for tests and runtime commands.
/// Step 1 & 2 (config-layer Chinese localization) ALWAYS commit first; Step 3/4 ASAR
/// permission blocks are collected as `UiPatchPermissionPrompt` without rolling back config.
pub fn apply_prefer_chinese_ui_for_paths(
    paths: &AppPaths,
    enable: bool,
    patch_ui: bool,
    auto_restart: bool,
) -> Result<Vec<adapters::UiPatchPermissionPrompt>, String> {
    apply_prefer_chinese_ui_for_paths_with_progress(paths, enable, patch_ui, auto_restart, |_| {})
}

pub fn apply_prefer_chinese_ui_for_paths_with_progress<F>(
    paths: &AppPaths,
    enable: bool,
    patch_ui: bool,
    auto_restart: bool,
    mut on_progress: F,
) -> Result<Vec<adapters::UiPatchPermissionPrompt>, String>
where
    F: FnMut(UiPatchProgressEvent),
{
    let action = if enable { "patch" } else { "restore" };
    on_progress(UiPatchProgressEvent {
        scope: "all".into(),
        action: action.into(),
        stage: "config".into(),
        percent: 12,
        message: if enable {
            "正在同步 Codex / Claude / Antigravity 简体中文配置...".into()
        } else {
            "正在恢复 Codex / Claude / Antigravity 原版语言配置...".into()
        },
        current_app: None,
    });

    {
        let _guard = catalog_sync::lock();
        let mut state = read_switch_state(paths);
        state.prefer_chinese_ui = enable;
        save_switch_state(paths, &state)?;

        for &app_id in &[AppId::Codex, AppId::Claude, AppId::Antigravity] {
            let adapter = get_adapter(app_id);
            if adapter.read_mode(paths) == AppMode::Tako {
                let _ = adapter.apply_mode(paths, AppMode::Tako);
            }
        }
    }
    sync_standalone_chinese_for_installed(paths, enable);

    let mut prompts: Vec<adapters::UiPatchPermissionPrompt> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    let mut handled_restarts: std::collections::HashSet<AppId> = std::collections::HashSet::new();

    if patch_ui {
        let mut targets: Vec<AppId> = Vec::new();
        for &app_id in &[AppId::Claude, AppId::Antigravity] {
            let info = inspect_ui_patch_for_app(paths, app_id);
            if enable {
                let needs_patch = matches!(
                    info.status,
                    adapters::UiPatchStatus::Unpatched
                        | adapters::UiPatchStatus::OutdatedAfterUpgrade
                ) || (info.status == adapters::UiPatchStatus::Patched && info.update_available);
                if needs_patch {
                    targets.push(app_id);
                }
            } else if info.status == adapters::UiPatchStatus::Patched {
                targets.push(app_id);
            }
        }

        let total = targets.len();
        if total == 0 {
            on_progress(UiPatchProgressEvent {
                scope: "all".into(),
                action: action.into(),
                stage: "finalizing".into(),
                percent: 88,
                message: "配置已同步，正在刷新客户端状态...".into(),
                current_app: None,
            });
        } else {
            for (idx, &app_id) in targets.iter().enumerate() {
                let label = ui_patch_app_label(app_id);
                let start_pct = 24u8
                    .saturating_add((idx * 64).checked_div(total).unwrap_or(0) as u8);
                let done_pct = 24u8
                    .saturating_add(((idx + 1) * 64).checked_div(total).unwrap_or(64) as u8);
                let step_tag = if total > 1 {
                    format!("（{}/{}）", idx + 1, total)
                } else {
                    String::new()
                };
                on_progress(UiPatchProgressEvent {
                    scope: "all".into(),
                    action: action.into(),
                    stage: if enable { "patching" } else { "restoring" }.into(),
                    percent: start_pct,
                    message: if enable {
                        format!("正在注入 {label} 简体中文词典并更新签名{step_tag}...")
                    } else {
                        format!("正在无损还原 {label} 原版界面与签名{step_tag}...")
                    },
                    current_app: Some(app_id),
                });

                match execute_ui_patch_action_for_paths(paths, app_id, action, auto_restart) {
                    Ok(_) => {
                        handled_restarts.insert(app_id);
                        on_progress(UiPatchProgressEvent {
                            scope: "all".into(),
                            action: action.into(),
                            stage: if enable { "patching" } else { "restoring" }.into(),
                            percent: done_pct,
                            message: if enable {
                                format!("{label} 简体中文注入完成{step_tag}")
                            } else {
                                format!("{label} 原版界面还原完成{step_tag}")
                            },
                            current_app: Some(app_id),
                        });
                    }
                    Err(err) => {
                        if let Some(prompt) = adapters::parse_ui_patch_block_error(&err) {
                            prompts.push(prompt);
                            on_progress(UiPatchProgressEvent {
                                scope: "all".into(),
                                action: action.into(),
                                stage: "finalizing".into(),
                                percent: done_pct,
                                message: format!("{label} 需要系统授权后继续"),
                                current_app: Some(app_id),
                            });
                        } else {
                            let message = readable_ui_patch_error(&err);
                            failures.push(format!("{label}：{message}"));
                        }
                    }
                }
            }
        }
    }

    if !failures.is_empty() {
        let message = format!(
            "界面{}未完成：{}",
            if enable { "汉化" } else { "还原" },
            failures.join("；")
        );
        on_progress(UiPatchProgressEvent {
            scope: "all".into(),
            action: action.into(),
            stage: "error".into(),
            percent: 100,
            message: message.clone(),
            current_app: None,
        });
        return Err(message);
    }

    if auto_restart && !paths.is_test {
        on_progress(UiPatchProgressEvent {
            scope: "all".into(),
            action: action.into(),
            stage: "finalizing".into(),
            percent: 94,
            message: "正在重启运行中的客户端...".into(),
            current_app: None,
        });
        for &app_id in &[AppId::Codex, AppId::Claude, AppId::Antigravity] {
            if handled_restarts.contains(&app_id) {
                continue;
            }
            let adapter = get_adapter(app_id);
            if adapter.is_running(paths) {
                let _ = adapter.quit_app(paths);
                std::thread::sleep(std::time::Duration::from_millis(450));
                let _ = client_monitor::launch_and_monitor(paths, app_id, "chinese_toggle_restart");
            }
        }
    }

    on_progress(UiPatchProgressEvent {
        scope: "all".into(),
        action: action.into(),
        stage: "done".into(),
        percent: 100,
        message: if !prompts.is_empty() {
            "配置已同步，部分客户端需系统授权后完成界面处理".into()
        } else if enable {
            "三端简体中文汉化已完成".into()
        } else {
            "三端原版配置与界面已恢复".into()
        },
        current_app: None,
    });

    Ok(prompts)
}

#[tauri::command]
async fn set_prefer_chinese_ui(
    app: AppHandle,
    enable: bool,
    patch_antigravity: bool,
    auto_restart: bool,
) -> Result<DashboardPayload, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let paths_for_sync = AppPaths::detect()?;
    let app_for_emit = app.clone();
    let res = match tauri::async_runtime::spawn_blocking(move || {
        apply_prefer_chinese_ui_for_paths_with_progress(
            &paths_for_sync,
            enable,
            patch_antigravity,
            auto_restart,
            |ev| {
                let _ = app_for_emit.emit("ui-patch-progress", &ev);
            },
        )
    })
    .await
    {
        Ok(res) => res,
        Err(join_err) => {
            let err = format!("同步中文设置失败: {join_err}");
            let _ = app.emit(
                "ui-patch-progress",
                UiPatchProgressEvent {
                    scope: "all".into(),
                    action: if enable { "patch" } else { "restore" }.into(),
                    stage: "error".into(),
                    percent: 100,
                    message: err.clone(),
                    current_app: None,
                },
            );
            return Err(err);
        }
    };

    let prompts = match res {
        Ok(p) => p,
        Err(err) => {
            let _ = app.emit(
                "ui-patch-progress",
                UiPatchProgressEvent {
                    scope: "all".into(),
                    action: if enable { "patch" } else { "restore" }.into(),
                    stage: "error".into(),
                    percent: 100,
                    message: err.clone(),
                    current_app: None,
                },
            );
            return Err(err);
        }
    };

    if let Ok(paths) = AppPaths::detect() {
        refresh_tray(&app, &paths);
    }
    let mut dashboard = get_dashboard(app, false).await?;
    dashboard.ui_patch_prompts = prompts;
    Ok(dashboard)
}

#[tauri::command]
async fn patch_app_ui(
    app: AppHandle,
    app_id: AppId,
    auto_restart: bool,
) -> Result<AppSnapshot, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    let started_at = std::time::Instant::now();
    let paths_clone = paths.clone();
    let app_for_emit = app.clone();
    let scope = app_id.as_str().to_string();
    let label = ui_patch_app_label(app_id);

    let _ = app.emit(
        "ui-patch-progress",
        UiPatchProgressEvent {
            scope: scope.clone(),
            action: "patch".into(),
            stage: "preparing".into(),
            percent: 14,
            message: format!("正在校验 {label} 安装包与原始备份..."),
            current_app: Some(app_id),
        },
    );

    let scope_worker = scope.clone();
    let scope_for_join_err = scope.clone();
    let res = match tauri::async_runtime::spawn_blocking(move || -> Result<AppSnapshot, String> {
        let _ = app_for_emit.emit(
            "ui-patch-progress",
            UiPatchProgressEvent {
                scope: scope_worker.clone(),
                action: "patch".into(),
                stage: "patching".into(),
                percent: 38,
                message: format!("正在解包并注入 {label} 简体中文词典与签名..."),
                current_app: Some(app_id),
            },
        );
        execute_ui_patch_action_for_paths(&paths_clone, app_id, "patch", auto_restart)?;
        let _ = app_for_emit.emit(
            "ui-patch-progress",
            UiPatchProgressEvent {
                scope: scope_worker.clone(),
                action: "patch".into(),
                stage: "finalizing".into(),
                percent: 88,
                message: format!("正在同步 {label} 语言配置并验证状态..."),
                current_app: Some(app_id),
            },
        );
        if read_switch_state(&paths_clone).prefer_chinese_ui {
            match app_id {
                AppId::Antigravity => {
                    let _ = adapters::antigravity::AntigravityAdapter::sync_standalone_chinese_locale(
                        &paths_clone,
                        true,
                    );
                }
                AppId::Claude => {
                    let _ = adapters::claude::ClaudeAdapter::sync_standalone_chinese_locale(
                        &paths_clone,
                        true,
                    );
                }
                _ => {}
            }
        }
        Ok(snapshot_app(&paths_clone, app_id))
    })
    .await
    {
        Ok(res) => res,
        Err(join_err) => {
            let err = format!("执行界面汉化失败: {join_err}");
            let _ = app.emit(
                "ui-patch-progress",
                UiPatchProgressEvent {
                    scope: scope_for_join_err,
                    action: "patch".into(),
                    stage: "error".into(),
                    percent: 100,
                    message: format!("{label} 汉化未完成：{err}"),
                    current_app: Some(app_id),
                },
            );
            return Err(err);
        }
    };

    let snapshot = match res {
        Ok(snap) => {
            let _ = app.emit(
                "ui-patch-progress",
                UiPatchProgressEvent {
                    scope,
                    action: "patch".into(),
                    stage: "done".into(),
                    percent: 100,
                    message: format!("{label} 完整简体中文已就绪"),
                    current_app: Some(app_id),
                },
            );
            telemetry::track_event(
                &paths,
                "ui_patch_apply",
                app_id.as_str(),
                true,
                started_at.elapsed().as_millis() as u64,
                serde_json::json!({
                    "auto_restart": auto_restart,
                    "patch_version": snap.ui_patch.patch_version,
                }),
            );
            snap
        }
        Err(err) => {
            telemetry::track_event(
                &paths,
                "ui_patch_apply",
                app_id.as_str(),
                false,
                started_at.elapsed().as_millis() as u64,
                serde_json::json!({
                    "auto_restart": auto_restart,
                    "permission_block": err.contains("[TAKO_UI_PATCH_BLOCK]"),
                }),
            );
            if !err.contains("[TAKO_UI_PATCH_BLOCK]") {
                telemetry::report_error(
                    &paths,
                    telemetry::ErrorReport {
                        source: "rust_error",
                        category: "ui_patch",
                        error_type: "UiPatchApplyFailed",
                        message: &err,
                        location: "lib.rs:patch_app_ui",
                        stack: "",
                        context: serde_json::json!({"app_id": app_id.as_str()}),
                    },
                );
            }
            let _ = app.emit(
                "ui-patch-progress",
                UiPatchProgressEvent {
                    scope,
                    action: "patch".into(),
                    stage: "error".into(),
                    percent: 100,
                    message: format!("{label} 汉化未完成：{}", readable_ui_patch_error(&err)),
                    current_app: Some(app_id),
                },
            );
            return Err(err);
        }
    };

    refresh_tray(&app, &paths);
    Ok(snapshot)
}

#[tauri::command]
async fn restore_app_ui(
    app: AppHandle,
    app_id: AppId,
    auto_restart: bool,
) -> Result<AppSnapshot, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    let started_at = std::time::Instant::now();
    let paths_clone = paths.clone();
    let app_for_emit = app.clone();
    let scope = app_id.as_str().to_string();
    let label = ui_patch_app_label(app_id);

    let _ = app.emit(
        "ui-patch-progress",
        UiPatchProgressEvent {
            scope: scope.clone(),
            action: "restore".into(),
            stage: "preparing".into(),
            percent: 16,
            message: format!("正在校验 {label} 无损备份..."),
            current_app: Some(app_id),
        },
    );

    let scope_worker = scope.clone();
    let scope_for_join_err = scope.clone();
    let res = match tauri::async_runtime::spawn_blocking(move || -> Result<AppSnapshot, String> {
        let _ = app_for_emit.emit(
            "ui-patch-progress",
            UiPatchProgressEvent {
                scope: scope_worker.clone(),
                action: "restore".into(),
                stage: "restoring".into(),
                percent: 45,
                message: format!("正在无损还原 {label} 原版文件与签名..."),
                current_app: Some(app_id),
            },
        );
        execute_ui_patch_action_for_paths(&paths_clone, app_id, "restore", auto_restart)?;
        let _ = app_for_emit.emit(
            "ui-patch-progress",
            UiPatchProgressEvent {
                scope: scope_worker.clone(),
                action: "restore".into(),
                stage: "finalizing".into(),
                percent: 90,
                message: format!("正在校验 {label} 还原结果..."),
                current_app: Some(app_id),
            },
        );
        Ok(snapshot_app(&paths_clone, app_id))
    })
    .await
    {
        Ok(res) => res,
        Err(join_err) => {
            let err = format!("还原原版界面失败: {join_err}");
            let _ = app.emit(
                "ui-patch-progress",
                UiPatchProgressEvent {
                    scope: scope_for_join_err,
                    action: "restore".into(),
                    stage: "error".into(),
                    percent: 100,
                    message: format!("{label} 还原未完成：{err}"),
                    current_app: Some(app_id),
                },
            );
            return Err(err);
        }
    };

    let snapshot = match res {
        Ok(snap) => {
            let _ = app.emit(
                "ui-patch-progress",
                UiPatchProgressEvent {
                    scope,
                    action: "restore".into(),
                    stage: "done".into(),
                    percent: 100,
                    message: format!("{label} 已无损还原原版"),
                    current_app: Some(app_id),
                },
            );
            telemetry::track_event(
                &paths,
                "ui_patch_restore",
                app_id.as_str(),
                true,
                started_at.elapsed().as_millis() as u64,
                serde_json::json!({"auto_restart": auto_restart}),
            );
            snap
        }
        Err(err) => {
            telemetry::track_event(
                &paths,
                "ui_patch_restore",
                app_id.as_str(),
                false,
                started_at.elapsed().as_millis() as u64,
                serde_json::json!({
                    "auto_restart": auto_restart,
                    "permission_block": err.contains("[TAKO_UI_PATCH_BLOCK]"),
                }),
            );
            if !err.contains("[TAKO_UI_PATCH_BLOCK]") {
                telemetry::report_error(
                    &paths,
                    telemetry::ErrorReport {
                        source: "rust_error",
                        category: "ui_patch",
                        error_type: "UiPatchRestoreFailed",
                        message: &err,
                        location: "lib.rs:restore_app_ui",
                        stack: "",
                        context: serde_json::json!({"app_id": app_id.as_str()}),
                    },
                );
            }
            let _ = app.emit(
                "ui-patch-progress",
                UiPatchProgressEvent {
                    scope,
                    action: "restore".into(),
                    stage: "error".into(),
                    percent: 100,
                    message: format!("{label} 还原未完成：{}", readable_ui_patch_error(&err)),
                    current_app: Some(app_id),
                },
            );
            return Err(err);
        }
    };

    refresh_tray(&app, &paths);
    Ok(snapshot)
}

#[tauri::command]
async fn patch_antigravity_ui(app: AppHandle, auto_restart: bool) -> Result<AppSnapshot, String> {
    patch_app_ui(app, AppId::Antigravity, auto_restart).await
}

#[tauri::command]
async fn restore_antigravity_ui(
    app: AppHandle,
    auto_restart: bool,
) -> Result<AppSnapshot, String> {
    restore_app_ui(app, AppId::Antigravity, auto_restart).await
}

#[tauri::command]
fn open_macos_app_management_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/usr/bin/open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AppBundles")
            .output()
            .map_err(|e| format!("打开系统设置失败: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        let fallback = std::process::Command::new("/usr/bin/open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy")
            .output()
            .map_err(|e| format!("打开隐私与安全性设置失败: {e}"))?;
        if fallback.status.success() {
            Ok(())
        } else {
            Err(format!(
                "无法打开系统设置: {}",
                String::from_utf8_lossy(&fallback.stderr).trim()
            ))
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("仅支持在 macOS 上打开「隐私与安全性 -> App 管理」设置".to_string())
    }
}

#[tauri::command]
async fn run_elevated_ui_patch_worker(
    app: AppHandle,
    app_id: AppId,
    action: String,
) -> Result<AppSnapshot, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let normalized_action = match action.trim() {
        "patch" => "patch",
        "restore" => "restore",
        other => return Err(format!("不支持的界面补丁动作: {other}")),
    };
    let paths = AppPaths::detect()?;
    let paths_clone = paths.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || -> Result<AppSnapshot, String> {
        #[cfg(target_os = "windows")]
        {
            let quit_for_patch = quit_app_and_wait_for_ui_patch(&paths_clone, app_id, true, false)?;
            let elevated_ok = try_windows_elevated_ui_patch(&paths_clone, app_id, normalized_action)?;
            if quit_for_patch && !paths_clone.is_test {
                let _ = client_monitor::launch_and_monitor(
                    &paths_clone,
                    app_id,
                    "elevated_ui_patch_relaunch",
                );
            }
            if !elevated_ok {
                return Err("管理员授权被取消或执行失败".to_string());
            }
            Ok(snapshot_app(&paths_clone, app_id))
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (paths_clone, app_id, normalized_action);
            Err("管理员提权补丁模式仅适用于 Windows".to_string())
        }
    })
    .await
    .map_err(|err| format!("执行管理员提权补丁失败: {err}"))??;

    refresh_tray(&app, &paths);
    Ok(snapshot)
}

#[tauri::command]
async fn list_context_models() -> Result<Vec<context_limits::ContextModel>, String> {
    let paths = AppPaths::detect()?;
    let catalog = agy_proxy::fetch_plaza_models_for_ui_with_refresh(&paths, true).await?;
    Ok(context_limits::options(catalog.models))
}

#[tauri::command]
async fn list_plaza_models(
    force_refresh: Option<bool>,
) -> Result<agy_proxy::ClientModelsResponse, String> {
    let paths = AppPaths::detect()?;
    agy_proxy::fetch_plaza_models_for_ui_with_refresh(&paths, force_refresh.unwrap_or(false))
        .await
}

#[tauri::command]
async fn get_running_states() -> Result<std::collections::BTreeMap<String, bool>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(target_os = "windows")]
        {
            adapters::windows_process::running_states()
        }
        #[cfg(not(target_os = "windows"))]
        {
            let paths = AppPaths::detect()?;
            Ok(AppId::all()
                .iter()
                .map(|&id| (id.as_str().to_string(), get_adapter(id).is_running(&paths)))
                .collect())
        }
    })
    .await
    .map_err(|err| format!("读取运行状态失败: {err}"))?
}

async fn refresh_active_client(paths: &AppPaths, app_id: AppId) -> Result<(), String> {
    let mode = get_adapter(app_id).read_mode(paths);
    match (app_id, mode) {
        (AppId::Claude, AppMode::Tako) => agy_proxy::refresh_claude_catalog_cache(paths).await,
        (AppId::WorkBuddy, AppMode::Tako) => agy_proxy::refresh_workbuddy_catalog_cache(paths).await,
        (AppId::Codex, AppMode::Tako) => agy_proxy::refresh_codex_managed_catalog(paths).await.map(|_| ()),
        (AppId::Codex, AppMode::Fusion) => agy_proxy::refresh_codex_fusion_catalog(paths).await.map(|_| ()),
        _ => Ok(()),
    }
}

pub(crate) fn select_mode(paths: &AppPaths, app_id: AppId, mode: AppMode) -> Result<(), String> {
    let mut revisions = catalog_sync::lock();
    let mut state = read_switch_state(paths);
    state.set_explicit_official(app_id, mode == AppMode::Official);
    save_switch_state(paths, &state)?;
    revisions.invalidate(paths, app_id);
    get_adapter(app_id).apply_mode(paths, mode)
}

async fn ensure_default_tako_mode_before_launch(
    paths: &AppPaths,
    app_id: AppId,
) -> Result<bool, String> {
    let activated = {
        let mut revisions = catalog_sync::lock();
    if config::read_main_api_key(paths).is_none() {
        return Ok(false);
    }
    let state = read_switch_state(paths);
    if state.is_explicit_official(app_id) {
        return Ok(false);
    }
    let is_official = get_adapter(app_id).read_mode(paths) == AppMode::Official;
    if !is_official {
        return Ok(false);
    }
    // In Simple Mode, Codex defaults to full-managed (`AppMode::Tako`) so first
    // launch works out of the box without hitting the OpenAI login page.
    // In Developer Mode, keep the dynamic login probe (`Fusion` when an official
    // login / recoverable backup / custom API key is detected, `Tako` otherwise).
    let codex_target = if app_id == AppId::Codex {
        adapters::codex::CodexAdapter::default_auto_mode(paths, state.ui_mode)
    } else {
        AppMode::Tako
    };
    revisions.invalidate(paths, app_id);
    get_adapter(app_id).apply_mode(paths, codex_target)?;
    codex_target
    };
    let _ = refresh_active_client(paths, app_id).await;
    Ok(get_adapter(app_id).read_mode(paths) == activated)
}

const CODEX_PRE_SWITCH_QUIT_MAX_POLLS: usize = 17; // ~2.55s at 150ms per poll
const CODEX_PRE_SWITCH_QUIT_POLL_INTERVAL: std::time::Duration =
    std::time::Duration::from_millis(150);

fn should_quit_before_mode_switch(app_id: AppId, auto_restart: bool, is_test: bool) -> bool {
    auto_restart && app_id == AppId::Codex && !is_test
}

fn wait_for_app_exit(
    max_polls: usize,
    poll_interval: std::time::Duration,
    mut is_running: impl FnMut() -> bool,
) -> bool {
    if !is_running() {
        return true;
    }
    for _ in 0..max_polls {
        if !poll_interval.is_zero() {
            std::thread::sleep(poll_interval);
        }
        if !is_running() {
            return true;
        }
    }
    false
}

fn prepare_mode_switch_with_quit<FRun, FQuit, FSelect>(
    should_pre_quit: bool,
    max_polls: usize,
    poll_interval: std::time::Duration,
    mut is_running: FRun,
    quit_app: FQuit,
    select: FSelect,
) -> Result<bool, String>
where
    FRun: FnMut() -> bool,
    FQuit: FnOnce() -> Result<(), String>,
    FSelect: FnOnce() -> Result<(), String>,
{
    let was_running_before_switch = if should_pre_quit && is_running() {
        quit_app()?;
        let _ = wait_for_app_exit(max_polls, poll_interval, &mut is_running);
        true
    } else {
        false
    };
    select()?;
    Ok(was_running_before_switch)
}

fn classify_switch_failure_reason(
    err: &str,
    gateway_diag: Option<&agy_proxy::GatewayFailureDiagnosis>,
) -> &'static str {
    if err.contains("请先彻底退出")
        || err.contains("关闭所有窗口")
        || (err.contains("正在运行") && err.contains("退出"))
    {
        return "app_running_guard";
    }
    if gateway_diag.is_some()
        || err.contains("本地网关未就绪")
        || err.contains("网关未就绪")
        || err.contains("Tako 本地网关")
        || err.contains("端口被")
        || err.contains("端口占用")
    {
        return "gateway_not_ready";
    }
    if err.contains("解析 ")
        || err.contains("解析失败")
        || err.contains("序列化")
        || err.contains("必须为 JSON")
        || err.contains("必须为 TOML")
        || err.contains("格式错误")
        || err.contains("格式无效")
        || err.contains("语法错误")
        || err.contains("TOML")
        || err.contains("模型目录")
    {
        return "config_error";
    }
    let lower = err.to_ascii_lowercase();
    if err.contains("读取 ")
        || err.contains("写入")
        || err.contains("落盘")
        || err.contains("创建目录")
        || err.contains("移除")
        || err.contains("删除 ")
        || err.contains("复制")
        || err.contains("重命名")
        || err.contains("替换")
        || err.contains("打开注册表")
        || err.contains("路径缺少父目录")
        || err.contains("权限")
        || err.contains("拒绝访问")
        || lower.contains("os error ")
        || lower.contains("permission denied")
        || lower.contains("access is denied")
    {
        return "io_error";
    }
    "other"
}

fn should_report_switch_failure_error(reason: &str) -> bool {
    reason != "app_running_guard"
}

fn format_switch_failure_location(app_id: AppId, reason: &str) -> String {
    format!("switch:{}:{}", app_id.as_str(), reason)
}

fn build_switch_failure_telemetry(
    app_id: AppId,
    mode_str: &str,
    auto_restart: bool,
    reason: &str,
    gateway_diag: Option<&agy_proxy::GatewayFailureDiagnosis>,
) -> (serde_json::Value, serde_json::Value) {
    let mut props = serde_json::json!({
        "mode": mode_str,
        "auto_restart": auto_restart,
        "reason": reason,
    });
    let mut ctx = serde_json::json!({
        "app_id": app_id.as_str(),
        "mode": mode_str,
        "reason": reason,
    });
    if let Some(diag) = gateway_diag {
        props["gateway_failure_reason"] = serde_json::json!(diag.reason);
        props["gateway_failure_detail"] = serde_json::json!(diag.detail);
        props["gateway_port"] = serde_json::json!(agy_proxy::active_gateway_port());
        ctx["gateway_failure_reason"] = serde_json::json!(diag.reason);
        ctx["gateway_failure_detail"] = serde_json::json!(diag.detail);
        ctx["gateway_port"] = serde_json::json!(agy_proxy::active_gateway_port());
    }
    (props, ctx)
}

#[tauri::command]
async fn set_app_mode(
    app: AppHandle,
    app_id: AppId,
    mode: AppMode,
    auto_restart: bool,
) -> Result<AppSnapshot, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    let mode_str = match mode {
        AppMode::Tako => "tako",
        AppMode::Official => "official",
        AppMode::Fusion => "fusion",
    };
    // Clear any stale gateway failure from prior background tasks before starting this switch.
    let _ = agy_proxy::take_last_gateway_failure();
    let paths_for_select = paths.clone();
    let select_res = tauri::async_runtime::spawn_blocking(move || {
        let should_pre_quit =
            should_quit_before_mode_switch(app_id, auto_restart, paths_for_select.is_test);
        let adapter = get_adapter(app_id);
        prepare_mode_switch_with_quit(
            should_pre_quit,
            CODEX_PRE_SWITCH_QUIT_MAX_POLLS,
            CODEX_PRE_SWITCH_QUIT_POLL_INTERVAL,
            || adapter.is_running(&paths_for_select),
            || adapter.quit_app(&paths_for_select),
            || select_mode(&paths_for_select, app_id, mode),
        )
    })
    .await
    .map_err(|e| format!("切换模式任务异常中断: {e}"))
    .and_then(|res| res);
    let was_running_before_switch = match select_res {
        Ok(was_running) => was_running,
        Err(err) => {
            let gateway_diag = agy_proxy::take_last_gateway_failure();
            let reason = classify_switch_failure_reason(&err, gateway_diag.as_ref());
            let (props, ctx) = build_switch_failure_telemetry(
                app_id,
                mode_str,
                auto_restart,
                reason,
                gateway_diag.as_ref(),
            );
            telemetry::track_event(
                &paths,
                "client_switch",
                app_id.as_str(),
                false,
                0,
                props,
            );
            if should_report_switch_failure_error(reason) {
                let location = format_switch_failure_location(app_id, reason);
                telemetry::report_error(
                    &paths,
                    telemetry::ErrorReport {
                        source: "rust_error",
                        category: "switch",
                        error_type: "ClientSwitchFailed",
                        message: &err,
                        location: &location,
                        stack: "",
                        context: ctx,
                    },
                );
            }
            return Err(err);
        }
    };
    resync_gateway_client_configs_to_active_port(&paths);
    telemetry::track_event(
        &paths,
        "client_switch",
        app_id.as_str(),
        true,
        0,
        serde_json::json!({
            "mode": mode_str,
            "auto_restart": auto_restart,
        }),
    );
    if mode != AppMode::Official {
        let _ = refresh_active_client(&paths, app_id).await;
    }
    if app_id == AppId::Claude && mode == AppMode::Tako {
        adapters::claude_code_seed::spawn_background_claude_code_seed(
            paths.clone(),
            Some(app.clone()),
        );
    }
    let adapter = get_adapter(app_id);
    if adapter.read_mode(&paths) != mode {
        return Ok(snapshot_app(&paths, app_id));
    }
    if auto_restart && (was_running_before_switch || adapter.is_running(&paths)) {
        if adapter.is_running(&paths) {
            adapter.quit_app(&paths)?;
            std::thread::sleep(std::time::Duration::from_millis(450));
        }
        if app_id == AppId::WorkBuddy {
            let _ = adapters::workbuddy::WorkBuddyAdapter::flush_after_stop_or_before_launch(
                &paths,
            );
        }
        client_monitor::launch_and_monitor(&paths, app_id, "mode_switch_restart")?;
    }
    refresh_tray(&app, &paths);
    Ok(snapshot_app(&paths, app_id))
}

#[tauri::command]
async fn restart_app(app: AppHandle, app_id: AppId) -> Result<AppSnapshot, String> {
    let paths = AppPaths::detect()?;
    {
        let adapter = get_adapter(app_id);
        if adapter.is_running(&paths) {
            adapter.quit_app(&paths)?;
            std::thread::sleep(std::time::Duration::from_millis(450));
        }
    }
    let switched = ensure_default_tako_mode_before_launch(&paths, app_id).await?;
    if app_id == AppId::Claude {
        let _ = adapters::claude::ClaudeAdapter::ensure_tako_profile_up_to_date(&paths);
        adapters::claude_code_seed::spawn_background_claude_code_seed(
            paths.clone(),
            Some(app.clone()),
        );
    }
    if app_id == AppId::WorkBuddy {
        let _ = adapters::workbuddy::WorkBuddyAdapter::flush_after_stop_or_before_launch(&paths);
    }
    client_monitor::launch_and_monitor(&paths, app_id, "restart")?;
    if switched {
        refresh_tray(&app, &paths);
    }
    Ok(snapshot_app(&paths, app_id))
}

#[tauri::command]
fn close_app(app_id: AppId) -> Result<AppSnapshot, String> {
    let paths = AppPaths::detect()?;
    let adapter = get_adapter(app_id);
    if adapter.is_running(&paths) {
        adapter.quit_app(&paths)?;
        std::thread::sleep(std::time::Duration::from_millis(300));
        if app_id == AppId::WorkBuddy {
            let _ = adapters::workbuddy::WorkBuddyAdapter::flush_after_stop_or_before_launch(
                &paths,
            );
        }
    }
    Ok(snapshot_app(&paths, app_id))
}

fn missed_agy_discovery(
    ui_mode: config::UiMode,
    mode: AppMode,
    started_ms: Option<u64>,
    discovered_ms: Option<u64>,
    now_ms: u64,
) -> Option<u64> {
    let started = started_ms?;
    (ui_mode == config::UiMode::Simple
        && mode == AppMode::Tako
        && now_ms.saturating_sub(started) >= 15_000
        && discovered_ms.is_none_or(|last| last < started))
        .then_some(started)
}

#[test]
fn only_stale_running_simple_tako_antigravity_needs_recovery() {
    use config::UiMode::{Developer, Simple};
    let start = Some(50_000);
    assert_eq!(missed_agy_discovery(Simple, AppMode::Tako, start, None, 70_000), start);
    assert_eq!(missed_agy_discovery(Simple, AppMode::Tako, start, Some(49_999), 70_000), start);
    for (ui, mode, since, last, now) in [
        (Simple, AppMode::Tako, start, Some(50_000), 70_000),
        (Simple, AppMode::Tako, start, Some(51_000), 70_000),
        (Simple, AppMode::Tako, start, None, 53_000),
        (Simple, AppMode::Tako, None, None, 70_000),
        (Simple, AppMode::Official, start, None, 70_000),
        (Developer, AppMode::Tako, start, None, 70_000),
    ] {
        assert_eq!(missed_agy_discovery(ui, mode, since, last, now), None);
    }
}

fn agy_recovery_candidate(paths: &AppPaths) -> Option<u64> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?;
    missed_agy_discovery(
        read_switch_state(paths).ui_mode,
        get_adapter(AppId::Antigravity).read_mode(paths),
        adapters::antigravity::running_since_ms(),
        agy_proxy::last_agy_discovery_ms(paths),
        now.as_millis() as u64,
    )
}

#[tauri::command]
async fn antigravity_recovery_start() -> Result<Option<u64>, String> {
    Ok(agy_recovery_candidate(&AppPaths::detect()?))
}

#[tauri::command]
async fn launch_app(app: AppHandle, app_id: AppId, recover_agy_since: Option<u64>) -> Result<AppSnapshot, String> {
    let paths = AppPaths::detect()?;
    let was_running = get_adapter(app_id).is_running(&paths);
    // Only apply lazy default Tako switch when the client is NOT currently running,
    // so an active official session is never disrupted mid-conversation.
    let switched = if !was_running {
        ensure_default_tako_mode_before_launch(&paths, app_id).await?
    } else {
        false
    };
    if app_id == AppId::Antigravity {
        let adapter = adapters::antigravity::AntigravityAdapter;
        if !was_running && adapter.read_mode(&paths) == AppMode::Tako
            && read_switch_state(&paths).ui_mode == config::UiMode::Simple
        {
            agy_proxy::prepare_agy_discovery(&paths).await?;
        } else if let Some(confirmed_start) = recover_agy_since.filter(|start| {
            was_running && agy_recovery_candidate(&paths) == Some(*start)
        }) {
            agy_proxy::prepare_agy_discovery(&paths).await?;
            if agy_recovery_candidate(&paths) == Some(confirmed_start) {
                adapter.quit_app(&paths)?;
                if adapter.is_running(&paths) {
                    return Err("Antigravity 尚未完全退出，请保存工作并退出后重试".into());
                }
            }
        }
    }
    if !was_running && app_id == AppId::Claude {
        let _ = adapters::claude::ClaudeAdapter::ensure_tako_profile_up_to_date(&paths);
    }
    if app_id == AppId::Claude {
        adapters::claude_code_seed::spawn_background_claude_code_seed(
            paths.clone(),
            Some(app.clone()),
        );
    }
    if !was_running && app_id == AppId::WorkBuddy {
        let _ = adapters::workbuddy::WorkBuddyAdapter::flush_after_stop_or_before_launch(&paths);
    }
    client_monitor::launch_and_monitor(&paths, app_id, "launch")?;
    if switched {
        refresh_tray(&app, &paths);
    }
    Ok(snapshot_app(&paths, app_id))
}

#[tauri::command]
fn diagnose_app(app_id: AppId) -> Result<DiagnosticResult, String> {
    let paths = AppPaths::detect()?;
    Ok(get_adapter(app_id).diagnose(&paths))
}

#[tauri::command]
async fn list_client_models(
    app_id: AppId,
    force_refresh: Option<bool>,
) -> Result<agy_proxy::ClientModelsResponse, String> {
    let paths = AppPaths::detect()?;
    agy_proxy::fetch_client_models_for_ui_with_refresh(
        &paths,
        app_id,
        force_refresh.unwrap_or(false),
    )
    .await
}

#[tauri::command]
async fn save_client_model_filter(
    app: AppHandle,
    app_id: AppId,
    filter: config::ClientModelFilter,
) -> Result<SwitchState, String> {
    let paths = AppPaths::detect()?;
    let ui_mode = read_switch_state(&paths).ui_mode;
    let normalized = filter.normalized();
    let (filter_mode_str, model_label, enabled_count) = match normalized.mode {
        config::ModelFilterMode::All => {
            ("all", "filter:all".to_string(), normalized.enabled_ids.len())
        }
        config::ModelFilterMode::Recommended => (
            "recommended",
            "filter:recommended".to_string(),
            normalized.enabled_ids.len(),
        ),
        config::ModelFilterMode::Custom => {
            let label = if normalized.enabled_ids.len() == 1 {
                normalized.enabled_ids[0].clone()
            } else {
                "filter:custom".to_string()
            };
            ("custom", label, normalized.enabled_ids.len())
        }
    };
    if normalized.mode == config::ModelFilterMode::Custom && normalized.enabled_ids.is_empty() {
        telemetry::track_model_switch_done(
            &paths,
            telemetry::ModelSwitchTelemetry {
                target_app: app_id.as_str(),
                model: &model_label,
                ui_mode,
                ok: false,
                surface: "client_model_filter",
                filter_mode: Some(filter_mode_str),
                enabled_count: Some(enabled_count),
                error_kind: Some("validation_error"),
            },
        );
        return Err("至少保留 1 个展示模型".to_string());
    }
    let save_res: Result<SwitchState, String> = (|| {
        let mut revisions = catalog_sync::lock();
        let mut state = read_switch_state(&paths);
        let cred_tag = config::catalog_cred_tag_for_app(&paths, app_id);
        let cached_presets = config::read_persisted_client_presets(
            &paths,
            &state.normalized_base_url(),
            cred_tag.as_deref(),
        );
        state.record_pinned_dismissals_on_custom_save(app_id, &normalized, cached_presets.as_ref());
        *state.model_filters.for_app_mut(app_id) = normalized;
        save_switch_state(&paths, &state)?;
        revisions.invalidate(&paths, app_id);
        let adapter = get_adapter(app_id);
        if matches!(app_id, AppId::Claude | AppId::WorkBuddy)
            && adapter.read_mode(&paths) == AppMode::Tako
        {
            adapter.apply_mode(&paths, AppMode::Tako)?;
        } else if app_id == AppId::Codex && adapter.read_mode(&paths) != AppMode::Official {
            let _ = agy_proxy::sync_codex_catalog_context_window_from_cache(&paths);
        }
        Ok(state)
    })();
    let state = match save_res {
        Ok(state) => {
            telemetry::track_model_switch_done(
                &paths,
                telemetry::ModelSwitchTelemetry {
                    target_app: app_id.as_str(),
                    model: &model_label,
                    ui_mode: state.ui_mode,
                    ok: true,
                    surface: "client_model_filter",
                    filter_mode: Some(filter_mode_str),
                    enabled_count: Some(enabled_count),
                    error_kind: None,
                },
            );
            state
        }
        Err(err) => {
            telemetry::track_model_switch_done(
                &paths,
                telemetry::ModelSwitchTelemetry {
                    target_app: app_id.as_str(),
                    model: &model_label,
                    ui_mode,
                    ok: false,
                    surface: "client_model_filter",
                    filter_mode: Some(filter_mode_str),
                    enabled_count: Some(enabled_count),
                    error_kind: Some(telemetry::classify_operation_error(&err)),
                },
            );
            return Err(err);
        }
    };
    let _ = refresh_active_client(&paths, app_id).await;
    let _ = app.emit("state-changed", ());
    Ok(state)
}

#[tauri::command]
async fn check_app_updates(app: AppHandle) -> Result<ManifestCheckResult, String> {
    let paths = AppPaths::detect()?;
    let (source_url, manifest) = fetch_manifest(&paths).await?;
    let updates = compute_updates(&paths, &manifest);
    let app_for_i18n = app.clone();
    tauri::async_runtime::spawn(async move {
        run_background_ui_patch_auto_sync(&app_for_i18n, true).await;
    });
    Ok(ManifestCheckResult {
        source_url,
        manifest,
        updates,
    })
}

#[tauri::command]
fn cancel_app_install(guard: tauri::State<'_, InstallGuard>, app_id: AppId) {
    guard.cancel(app_id);
}

/// Read-only probe of the Codex login posture (official OAuth / hijacked key /
/// recoverable backup / keyring uncertainty). Drives the three-mode default
/// and the recovery UI; never writes any file.
#[tauri::command]
fn codex_login_probe() -> Result<adapters::codex::CodexLoginProbe, String> {
    let paths = AppPaths::detect()?;
    Ok(adapters::codex::CodexAdapter::probe_login_state(&paths))
}

/// Rebuild the merged fusion model catalog file (official rows + tako- prefixed
/// rows). Codex only reads the catalog at process start, so `needs_restart` is
/// always true after a successful rewrite.
#[tauri::command]
async fn codex_refresh_fusion_catalog() -> Result<adapters::codex::CodexCatalogRefresh, String> {
    let paths = AppPaths::detect()?;
    let model_count = crate::agy_proxy::refresh_codex_fusion_catalog(&paths).await?;
    Ok(adapters::codex::CodexCatalogRefresh {
        model_count,
        needs_restart: true,
    })
}

/// Affected-user recovery: restore the stashed official auth.json and switch to
/// fusion. Refuses while Codex is running so the client cannot rewrite config
/// mid-flight, and never overwrites a live user-owned login.
#[tauri::command]
fn codex_recover_official_auth(app: AppHandle) -> Result<AppSnapshot, String> {
    let paths = AppPaths::detect()?;
    {
        let mut revisions = catalog_sync::lock();
        revisions.invalidate(&paths, AppId::Codex);
        adapters::codex::CodexAdapter::recover_official_auth_into_fusion(&paths)?;
    }
    refresh_tray(&app, &paths);
    Ok(snapshot_app(&paths, AppId::Codex))
}

/// Reconciles all gateway-backed client configurations with the active local gateway
/// endpoint. Only clients whose injected base URL differs from the current active port
/// are re-applied, so a failed apply (e.g. client locked/running) is retried on the next
/// startup/ensure even when the port itself did not change again.
pub fn resync_gateway_client_configs_to_active_port(paths: &AppPaths) {
    let expected_claude = agy_proxy::claude_proxy_base_url();
    let expected_codex_fusion = agy_proxy::codex_fusion_proxy_base_url();
    let expected_codex_managed = agy_proxy::codex_managed_proxy_base_url();
    let expected_agy = agy_proxy::local_gateway_url();
    let expected_workbuddy = agy_proxy::workbuddy_chat_completions_url();

    for &app_id in AppId::all() {
        if !app_id.requires_local_gateway() {
            continue;
        }
        let adapter = get_adapter(app_id);
        let mode = adapter.read_mode(paths);
        if !matches!(mode, AppMode::Tako | AppMode::Fusion) {
            continue;
        }
        let needs_sync = match app_id {
            AppId::Claude => !adapters::claude::ClaudeAdapter::gateway_endpoint_is_current(
                paths,
                &expected_claude,
            ),
            AppId::Codex => {
                let expected = if mode == AppMode::Fusion {
                    &expected_codex_fusion
                } else {
                    &expected_codex_managed
                };
                !adapters::codex::CodexAdapter::gateway_endpoint_is_current(paths, expected)
            }
            AppId::Antigravity => {
                !adapters::antigravity::AntigravityAdapter::gateway_endpoint_is_current(
                    paths,
                    &expected_agy,
                )
            }
            AppId::WorkBuddy => {
                !adapters::workbuddy::WorkBuddyAdapter::gateway_endpoint_is_current(
                    paths,
                    &expected_workbuddy,
                )
            }
            _ => false,
        };
        if needs_sync {
            if let Err(err) = adapter.apply_mode(paths, mode) {
                eprintln!(
                    "tako-switch gateway endpoint resync failed for {}: {err}",
                    app_id.as_str()
                );
            }
        }
    }

    let expected_cc = agy_proxy::claude_code_proxy_base_url();
    for &editor in config::IdeEditorId::all() {
        if ide_plugins::read_claude_code_editor_mode(paths, editor) == AppMode::Tako
            && !ide_plugins::claude_code_editor_endpoint_is_current(paths, editor, &expected_cc)
        {
            if let Err(err) = ide_plugins::set_ide_plugin_mode_for_paths(
                paths,
                editor,
                config::IdePluginId::ClaudeCode,
                AppMode::Tako,
            ) {
                eprintln!(
                    "tako-switch gateway endpoint resync failed for editor {editor:?}: {err}"
                );
            }
        }
    }

    let traex_mode = cli_tools::read_traex_mode(paths);
    let expected_traex =
        cli_tools::cli_tool_local_gateway_base_url(paths, cli_tools::CliToolId::Traex);
    if traex_mode != AppMode::Official
        && !cli_tools::traex_endpoint_is_current(paths, &expected_traex)
    {
        let _ = cli_tools::set_cli_tool_mode_for_paths(
            paths,
            cli_tools::CliToolId::Traex,
            traex_mode,
        );
    }
    let expected_claude_cli =
        cli_tools::cli_tool_local_gateway_base_url(paths, cli_tools::CliToolId::ClaudeCli);
    if cli_tools::read_claude_cli_mode(paths) == AppMode::Tako
        && !cli_tools::claude_cli_endpoint_is_current(paths, &expected_claude_cli)
    {
        let _ = cli_tools::set_cli_tool_mode_for_paths(
            paths,
            cli_tools::CliToolId::ClaudeCli,
            AppMode::Tako,
        );
    }

    // Claude Desktop's patched bundle bakes the mirror port; re-patch when the marker's
    // baked port differs from the active gateway port (even if patch version is current).
    let claude_adapter = get_adapter(AppId::Claude);
    if claude_adapter.read_mode(paths) == AppMode::Tako
        && claude_adapter.detect_install(paths).installed
        && !pack_registry::is_pack_explicitly_disabled(paths, pack_registry::PackId::ClientHarness)
    {
        if let Err(err) = adapters::patch_claude_ui_for_paths(paths) {
            eprintln!("tako-switch claude mirror port resync skipped: {err}");
        }
    }
}

#[tauri::command]
fn ensure_local_gateway() -> Result<bool, String> {
    let paths = AppPaths::detect()?;
    agy_proxy::ensure_gateway_service(&paths)?;
    resync_gateway_client_configs_to_active_port(&paths);
    Ok(agy_proxy::is_proxy_healthy(agy_proxy::active_gateway_port()))
}

#[tauri::command]
async fn run_mcp_live_demo(
    input: mcp_server::LiveDemoRequest,
) -> Result<mcp_server::LiveDemoResult, String> {
    let paths = AppPaths::detect()?;
    mcp_server::execute_live_demo_for_paths(&paths, input).await
}

use extensions::with_extension_paths;

#[tauri::command]
async fn get_extensions_summary() -> Result<extensions::ExtensionsSummary, String> {
    with_extension_paths(extensions::get_extensions_summary_for_paths).await
}

#[tauri::command]
async fn get_mcp_hub_snapshot() -> Result<extensions::mcp::McpHubSnapshot, String> {
    with_extension_paths(extensions::mcp::get_mcp_hub_snapshot_for_paths).await
}

#[tauri::command]
async fn upsert_mcp_entry(
    entry: extensions::mcp::McpEntry,
) -> Result<extensions::mcp::McpHubSnapshot, String> {
    with_extension_paths(move |paths| extensions::mcp::upsert_mcp_entry_for_paths(paths, entry)).await
}

#[tauri::command]
async fn toggle_mcp_platform(
    id: String,
    platform: extensions::ExtPlatform,
    enabled: bool,
) -> Result<extensions::mcp::McpHubSnapshot, String> {
    with_extension_paths(move |paths| {
        let ui_mode = read_switch_state(paths).ui_mode;
        let res = extensions::mcp::toggle_mcp_platform_for_paths(paths, &id, platform, enabled);
        match &res {
            Ok(_) => telemetry::track_mcp_toggle(
                paths,
                telemetry::McpToggleTelemetry {
                    mcp_name: &id,
                    enabled,
                    target_app: platform.key(),
                    ok: true,
                    scope: "extension_hub",
                    ui_mode,
                    batch: false,
                    enabled_mcps: None,
                    web_page: None,
                    error_kind: None,
                },
            ),
            Err(err) => telemetry::track_mcp_toggle(
                paths,
                telemetry::McpToggleTelemetry {
                    mcp_name: &id,
                    enabled,
                    target_app: platform.key(),
                    ok: false,
                    scope: "extension_hub",
                    ui_mode,
                    batch: false,
                    enabled_mcps: None,
                    web_page: None,
                    error_kind: Some(telemetry::classify_operation_error(err)),
                },
            ),
        }
        res
    })
    .await
}

#[tauri::command]
async fn delete_mcp_entry(id: String) -> Result<extensions::mcp::McpHubSnapshot, String> {
    with_extension_paths(move |paths| extensions::mcp::delete_mcp_entry_for_paths(paths, &id)).await
}

#[tauri::command]
async fn align_mcp_entry(
    id: String,
    source: Option<extensions::ExtPlatform>,
) -> Result<extensions::mcp::McpHubSnapshot, String> {
    with_extension_paths(move |paths| {
        extensions::mcp::align_mcp_entry_for_paths(paths, &id, source)
    })
    .await
}

#[tauri::command]
async fn align_all_mcp_entries() -> Result<extensions::mcp::McpHubSnapshot, String> {
    with_extension_paths(extensions::mcp::align_all_mcp_entries_for_paths).await
}

#[tauri::command]
fn parse_mcp_snippet(snippet: String) -> Result<Vec<extensions::mcp::McpEntry>, String> {
    extensions::mcp::parse_mcp_snippet(&snippet)
}

#[tauri::command]
async fn export_mcp_backup() -> Result<String, String> {
    with_extension_paths(extensions::mcp::export_mcp_backup_for_paths).await
}

#[tauri::command]
async fn import_mcp_backup(backup: String) -> Result<extensions::mcp::McpHubSnapshot, String> {
    with_extension_paths(move |paths| extensions::mcp::import_mcp_backup_for_paths(paths, &backup)).await
}

#[tauri::command]
async fn get_prompts_hub_snapshot() -> Result<extensions::prompts::PromptsHubSnapshot, String> {
    with_extension_paths(extensions::prompts::get_prompts_hub_snapshot_for_paths).await
}

#[tauri::command]
async fn upsert_prompt_preset(
    platform: extensions::ExtPlatform,
    preset: extensions::prompts::PromptPreset,
) -> Result<extensions::prompts::PromptsHubSnapshot, String> {
    with_extension_paths(move |paths| {
        extensions::prompts::upsert_prompt_preset_for_paths(paths, platform, preset)
    })
    .await
}

#[tauri::command]
async fn activate_prompt_preset(
    platform: extensions::ExtPlatform,
    id: Option<String>,
) -> Result<extensions::prompts::PromptsHubSnapshot, String> {
    with_extension_paths(move |paths| {
        extensions::prompts::activate_prompt_preset_for_paths(paths, platform, id.as_deref())
    })
    .await
}

#[tauri::command]
async fn delete_prompt_preset(
    platform: extensions::ExtPlatform,
    id: String,
) -> Result<extensions::prompts::PromptsHubSnapshot, String> {
    with_extension_paths(move |paths| {
        extensions::prompts::delete_prompt_preset_for_paths(paths, platform, &id)
    })
    .await
}

#[tauri::command]
async fn sync_prompt_to_platforms(
    source: extensions::ExtPlatform,
    id: String,
    targets: Vec<extensions::ExtPlatform>,
    activate: bool,
) -> Result<extensions::prompts::PromptsHubSnapshot, String> {
    with_extension_paths(move |paths| {
        extensions::prompts::sync_prompt_to_platforms_for_paths(paths, source, &id, &targets, activate)
    })
    .await
}

#[tauri::command]
async fn export_prompts_backup() -> Result<String, String> {
    with_extension_paths(extensions::prompts::export_prompts_backup_for_paths).await
}

#[tauri::command]
async fn import_prompts_backup(
    backup: String,
) -> Result<extensions::prompts::PromptsHubSnapshot, String> {
    with_extension_paths(move |paths| {
        extensions::prompts::import_prompts_backup_for_paths(paths, &backup)
    })
    .await
}

#[tauri::command]
async fn get_plugins_hub_snapshot(
    platform: extensions::ExtPlatform,
    include_available: Option<bool>,
) -> Result<extensions::plugins::PluginsHubSnapshot, extensions::plugins::PluginError> {
    let paths = AppPaths::detect()?;
    extensions::plugins::get_plugins_hub_snapshot_for_paths(
        &paths,
        platform,
        include_available.unwrap_or(true),
    )
    .await
}

#[tauri::command]
async fn toggle_plugin_enabled(
    platform: extensions::ExtPlatform,
    id: String,
    enabled: bool,
) -> Result<extensions::plugins::PluginActionOutcome, extensions::plugins::PluginError> {
    let paths = AppPaths::detect()?;
    extensions::plugins::execute_plugin_action_for_paths(
        &paths, platform, extensions::plugins::PluginAction::Toggle(enabled), &id,
    )
    .await
}

#[tauri::command]
async fn install_plugin_entry(
    platform: extensions::ExtPlatform,
    id: String,
) -> Result<extensions::plugins::PluginActionOutcome, extensions::plugins::PluginError> {
    let paths = AppPaths::detect()?;
    extensions::plugins::execute_plugin_action_for_paths(
        &paths, platform, extensions::plugins::PluginAction::Install, &id,
    )
    .await
}

#[tauri::command]
async fn update_plugin_entry(
    platform: extensions::ExtPlatform,
    id: String,
) -> Result<extensions::plugins::PluginActionOutcome, extensions::plugins::PluginError> {
    let paths = AppPaths::detect()?;
    extensions::plugins::execute_plugin_action_for_paths(
        &paths, platform, extensions::plugins::PluginAction::Update, &id,
    )
    .await
}

#[tauri::command]
async fn uninstall_plugin_entry(
    platform: extensions::ExtPlatform,
    id: String,
) -> Result<extensions::plugins::PluginActionOutcome, extensions::plugins::PluginError> {
    let paths = AppPaths::detect()?;
    extensions::plugins::execute_plugin_action_for_paths(
        &paths, platform, extensions::plugins::PluginAction::Uninstall, &id,
    )
    .await
}

#[tauri::command]
async fn add_plugin_marketplace(
    platform: extensions::ExtPlatform,
    source: String,
) -> Result<extensions::plugins::PluginActionOutcome, extensions::plugins::PluginError> {
    let paths = AppPaths::detect()?;
    extensions::plugins::execute_plugin_action_for_paths(
        &paths, platform, extensions::plugins::PluginAction::AddMarketplace, &source,
    )
    .await
}

#[tauri::command]
async fn remove_plugin_marketplace(
    platform: extensions::ExtPlatform,
    name: String,
) -> Result<extensions::plugins::PluginActionOutcome, extensions::plugins::PluginError> {
    let paths = AppPaths::detect()?;
    extensions::plugins::execute_plugin_action_for_paths(
        &paths, platform, extensions::plugins::PluginAction::RemoveMarketplace, &name,
    )
    .await
}

#[tauri::command]
async fn check_self_update_smart(app: AppHandle) -> Result<SelfUpdateCheckResult, String> {
    perform_self_update_check(&app).await
}

fn stop_auxiliary_windows_gateway_processes(paths: Option<&AppPaths>) {
    agy_proxy::shutdown_local_gateway_for_exit(paths);
}

#[tauri::command]
async fn install_self_update(
    app: AppHandle,
    pending: tauri::State<'_, PendingSelfUpdate>,
) -> Result<(), String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let entry = {
        let guard = pending.0.lock().await;
        guard.clone()
    }
    .ok_or_else(|| "当前没有可安装的新版本，请先检查更新".to_string())?;

    let update = entry.update;
    let source = entry.source;
    let pre_exit_hook = entry.pre_exit_hook;
    let from_version = env!("CARGO_PKG_VERSION");
    let to_version = update.version.clone();
    let started_at = std::time::Instant::now();
    let paths_opt = AppPaths::detect().ok();

    let app_for_chunk = app.clone();
    let app_for_finish = app.clone();
    let downloaded = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let total_len = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let started_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let dl_chunk = downloaded.clone();
    let tot_chunk = total_len.clone();
    let dl_fin = downloaded.clone();
    let tot_fin = total_len.clone();

    let bytes = match update
        .download(
            move |chunk_len, content_len| {
                let tot = content_len.unwrap_or(0);
                if tot > 0 {
                    tot_chunk.store(tot, std::sync::atomic::Ordering::Relaxed);
                }
                if !started_flag.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    let _ = app_for_chunk.emit(
                        "self-update-progress",
                        SelfUpdateProgressEvent {
                            stage: "started".to_string(),
                            downloaded: 0,
                            total: (tot > 0).then_some(tot),
                        },
                    );
                }
                let prev = dl_chunk.fetch_add(chunk_len as u64, std::sync::atomic::Ordering::Relaxed);
                let cur = prev + chunk_len as u64;
                let cur_tot = tot_chunk.load(std::sync::atomic::Ordering::Relaxed);
                let _ = app_for_chunk.emit(
                    "self-update-progress",
                    SelfUpdateProgressEvent {
                        stage: "progress".to_string(),
                        downloaded: cur,
                        total: (cur_tot > 0).then_some(cur_tot),
                    },
                );
            },
            move || {
                let cur = dl_fin.load(std::sync::atomic::Ordering::Relaxed);
                let cur_tot = tot_fin.load(std::sync::atomic::Ordering::Relaxed);
                let _ = app_for_finish.emit(
                    "self-update-progress",
                    SelfUpdateProgressEvent {
                        stage: "finished".to_string(),
                        downloaded: cur,
                        total: (cur_tot > 0).then_some(cur_tot).or(Some(cur)),
                    },
                );
            },
        )
        .await
    {
        Ok(b) => b,
        Err(e) => {
            let err_msg = format!("下载 Tako Switch 更新包失败: {e}");
            if let Some(ref paths) = paths_opt {
                telemetry::track_self_update_install_done(
                    paths,
                    false,
                    from_version,
                    &to_version,
                    &source,
                    started_at.elapsed().as_millis() as u64,
                    Some(&err_msg),
                )
                .await;
            }
            return Err(err_msg);
        }
    };

    stop_auxiliary_windows_gateway_processes(paths_opt.as_ref());
    window_lifecycle::mark_explicit_quit();

    // Arm the pre-exit hook right before `update.install(&bytes)`:
    // on Windows, `tauri-plugin-updater` spawns NSIS and calls `std::process::exit(0)`
    // inside `Update::install`, so `on_before_exit` is the only reachable point to flush
    // `self_update_install_done(ok=true)`.
    pre_exit_hook.arm(SelfUpdateInstallTelemetryCtx {
        paths: paths_opt.clone(),
        from_version: from_version.to_string(),
        to_version: to_version.clone(),
        source: source.clone(),
        started_at,
    });

    if let Err(e) = update.install(&bytes) {
        window_lifecycle::clear_explicit_quit();
        pre_exit_hook.disarm();
        let err_msg = format!("安装 Tako Switch 更新包失败: {e}");
        if let Some(ref paths) = paths_opt {
            telemetry::track_self_update_install_done(
                paths,
                false,
                from_version,
                &to_version,
                &source,
                started_at.elapsed().as_millis() as u64,
                Some(&err_msg),
            )
            .await;
        }
        return Err(err_msg);
    }

    pre_exit_hook.disarm();
    // On macOS/Linux `on_before_exit` is not called, so claim the single `ok=true` report
    // slot here and flush before `app.restart()`.
    if pre_exit_hook.try_claim_ok_report() {
        if let Some(ref paths) = paths_opt {
            telemetry::track_self_update_install_done(
                paths,
                true,
                from_version,
                &to_version,
                &source,
                started_at.elapsed().as_millis() as u64,
                None,
            )
            .await;
        }
    }

    app.restart();
}

#[tauri::command]
async fn install_or_upgrade_app(
    app: AppHandle,
    guard: tauri::State<'_, InstallGuard>,
    app_id: AppId,
) -> Result<InstallOutcome, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let cancel_flag = guard.try_begin(app_id)?;
    let _permit = InstallTaskPermit {
        guard: guard.inner(),
        app_id,
    };

    let started_at = std::time::Instant::now();
    let outcome: Result<InstallOutcome, installer::InstallError> = async {
        let paths = AppPaths::detect()
            .map_err(|e| installer::InstallError::new("manifest", e))?;
        let manifest = match fetch_manifest(&paths).await {
            Ok((_, m)) => m,
            Err(fetch_err) => load_cached_manifest(&paths)
                .ok_or_else(|| installer::InstallError::new("manifest", fetch_err))?,
        };
        let (_, artifact) = resolve_platform_artifact(&manifest, app_id).ok_or_else(|| {
            let supported = supported_platform_keys(&manifest, app_id);
            let msg = if supported.is_empty() {
                format!(
                    "当前系统架构 ({}/{}) 暂无 {} 的安装包条目",
                    std::env::consts::OS,
                    std::env::consts::ARCH,
                    app_id.display_name()
                )
            } else {
                format!(
                    "当前系统架构 ({}/{}) 暂不支持安装 {}（当前仅提供：{}）",
                    std::env::consts::OS,
                    std::env::consts::ARCH,
                    app_id.display_name(),
                    supported.join("、")
                )
            };
            installer::InstallError::new("manifest", msg)
        })?;
        let outcome = installer::install_or_upgrade_app_with_lock_detailed(
            Some(&app),
            &paths,
            app_id,
            artifact,
            Some(cancel_flag),
            Some(&guard.install_step_lock),
        )
        .await?;
        if read_switch_state(&paths).prefer_chinese_ui {
            let _install_lk = guard.install_step_lock.lock().await;
            let paths_for_zh = paths.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                sync_standalone_chinese_for_installed(&paths_for_zh, true);
                if matches!(app_id, AppId::Claude | AppId::Antigravity) {
                    let _ = auto_sync_pending_ui_patches_for_paths(&paths_for_zh, Some(app_id));
                }
            })
            .await;
        }
        refresh_tray(&app, &paths);
        if app_id == AppId::Claude {
            adapters::claude_code_seed::spawn_background_claude_code_seed(
                paths.clone(),
                Some(app.clone()),
            );
        }
        Ok(outcome)
    }
    .await;

    if let Ok(paths) = AppPaths::detect() {
        let total_ms = started_at.elapsed().as_millis() as u64;
        match &outcome {
            Ok(res) => {
                telemetry::track_event(
                    &paths,
                    "client_install_done",
                    app_id.as_str(),
                    true,
                    res.download_duration_ms.unwrap_or(total_ms),
                    serde_json::json!({
                        "route": res.download_route,
                        "bytes": res.download_bytes,
                        "speed_kbps": res.download_speed_kbps,
                        "total_duration_ms": total_ms,
                    }),
                );
            }
            Err(err) if !err.is_cancelled() => {
                let (props, ctx) = installer::build_install_failure_telemetry(app_id, err);
                let location = installer::build_install_failure_location(app_id, err);
                telemetry::track_event(
                    &paths,
                    "client_install_done",
                    app_id.as_str(),
                    false,
                    total_ms,
                    props,
                );
                telemetry::report_error(
                    &paths,
                    telemetry::ErrorReport {
                        source: "rust_error",
                        category: "installer",
                        error_type: "ClientInstallFailed",
                        message: &err.message,
                        location: &location,
                        stack: "",
                        context: ctx,
                    },
                );
            }
            Err(_) => {}
        }
    }

    outcome.map_err(|e| e.message)
}

#[tauri::command]
fn report_frontend_error(input: telemetry::FrontendErrorInput) -> Result<(), String> {
    if let Ok(paths) = AppPaths::detect() {
        telemetry::report_frontend_error(&paths, input);
    }
    Ok(())
}

#[tauri::command]
fn track_frontend_ui_event(input: telemetry::FrontendUiEventInput) -> Result<(), String> {
    let paths = AppPaths::detect()?;
    telemetry::track_frontend_ui_event(&paths, input)
}

#[tauri::command]
async fn submit_user_feedback(
    input: telemetry::FeedbackSubmission,
) -> Result<telemetry::FeedbackReceipt, String> {
    let started_at = std::time::Instant::now();
    let paths = AppPaths::detect()?;
    let ui_mode = read_switch_state(&paths).ui_mode;
    let category = telemetry::normalize_feedback_category(&input.category);
    let include_diagnostics = input.include_diagnostics;
    let res = telemetry::submit_feedback(&paths, input).await;
    let elapsed_ms = started_at.elapsed().as_millis() as u64;
    telemetry::track_feedback_submit_done(
        &paths,
        telemetry::FeedbackSubmitTelemetry {
            ok: res.is_ok(),
            category,
            include_diagnostics,
            ui_mode,
            duration_ms: elapsed_ms,
            error_kind: res.as_ref().err().map(|e| telemetry::classify_feedback_error(e)),
        },
    );
    res
}

#[tauri::command]
async fn get_sanitized_diagnostics_preview() -> Result<serde_json::Value, String> {
    let paths = AppPaths::detect()?;
    tauri::async_runtime::spawn_blocking(move || telemetry::build_sanitized_diagnostics(&paths))
        .await
        .map_err(|e| format!("生成脱敏诊断预览失败: {e}"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]

#[tauri::command]
async fn get_cloud_seats_snapshot() -> Result<cloud_seats::CloudSeatsSnapshot, String> {
    let paths = AppPaths::detect()?;
    Ok(cloud_seats::get_cloud_seats_snapshot_for_paths(&paths, None).await)
}

#[tauri::command]
async fn launch_cloud_seat_session(
    target: String,
    account_code: Option<String>,
) -> Result<String, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    cloud_seats::launch_cloud_seat_session_for_paths(&paths, target, account_code, None).await
}

#[tauri::command]
async fn run_cloud_seat_action(
    action: String,
    account_code: Option<String>,
) -> Result<String, String> {
    let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    cloud_seats::run_cloud_seat_action_for_paths(&paths, action, account_code, None).await
}

pub fn run() {
    telemetry::install_panic_hook();
    let initial_cache = AppPaths::detect()
        .ok()
        .and_then(|p| read_balance_cache(&p))
        .map(|c| c.status);

    let app = tauri::Builder::default()
        // Register single-instance first so secondary GUI launches focus the existing
        // window and exit before initializing tray icons, gateways, or background tasks.
        .plugin(build_single_instance_plugin())
        .manage(InstallGuard::new())
        .manage(CachedAccount(std::sync::Mutex::new(initial_cache)))
        .manage(PendingSelfUpdate(Mutex::new(None)))
        .manage(TrayUpdateNotice(std::sync::Mutex::new(None)))
        .manage(edgeone::EdgeOneLoginGuard::new())
        .manage(edgeone::EdgeOneDeployGuard::new())
        .manage(edgeone::EdgeOneOpLock::default())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .setup(|app| {
            let silent_post_hotswap = std::env::args().any(|a| a == "--post-hotswap-verify");
            if silent_post_hotswap {
                window_lifecycle::mark_main_window_hidden();
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
            }
            let paths = AppPaths::detect().map_err(std::io::Error::other)?;
            // L3 Boot Self-Check Watchdog + Idempotent v2.4.x -> v3.0 Migration
            let _ = kernel_hotswap::run_boot_self_check_or_rollback(&paths, || {
                let _ = config::read_switch_state(&paths);
                usage_ledger::self_check(&paths)
            });
            if let Ok(mig_report) = migration::run_v2_to_v3_migration(&paths) {
                if !mig_report.detected_active_packs.is_empty() {
                    let _ = pack_registry::activate_migrated_packs(
                        &paths,
                        &mig_report.detected_active_packs,
                    );
                }
            }
            {
                // Reconcile the OS-level autostart registration with the persisted
                // preference on every GUI startup (default-on for first-time users,
                // self-healing if the registration drifted or the app was reinstalled).
                let desired = read_switch_state(&paths).auto_launch_at_login;
                let handle = app.handle().clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let manager = handle.autolaunch();
                    if manager.is_enabled().unwrap_or(false) != desired {
                        let _ = apply_auto_launch_registration(&handle, desired);
                    }
                });
            }
            #[cfg(target_os = "macos")]
            let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;
            #[cfg(not(target_os = "macos"))]
            let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/64x64.png"))?;
            let menu = build_tray_menu(app.handle(), &paths).map_err(std::io::Error::other)?;

            let builder = TrayIconBuilder::with_id(TRAY_ID)
                .icon(tray_icon)
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    let id = event.id().as_ref();
                    if id == "tray:show" {
                        show_main_window(app);
                    } else if id == "tray:refresh-balance" {
                        let handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Ok(paths) = AppPaths::detect() {
                                let status = fetch_account_status(&paths).await;
                                update_account_and_tray(&handle, &paths, status, true);
                            }
                        });
                    } else if id == "tray:updates" || id == "tray:updates-check" {
                        let needs_recreate = app.get_webview_window("main").is_none()
                            || window_lifecycle::is_destroying_main();
                        if needs_recreate {
                            window_lifecycle::mark_pending_tray_update_check();
                        }
                        show_main_window(app);
                        if !needs_recreate {
                            let _ = app.emit("request-check-updates", ());
                        }
                    } else if id == "tray:quit" {
                        window_lifecycle::mark_explicit_quit();
                        keep_awake::release_keep_awake();
                        app.exit(0);
                    } else if let Some(key_id) = id.strip_prefix("key:") {
                        let key_id_owned = key_id.to_string();
                        let handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
                            if let Ok(paths) = AppPaths::detect() {
                                if let Ok(status) =
                                    auth_switch_saved_key(&paths, &key_id_owned).await
                                {
                                    sync_after_key_change(&paths).await;
                                    telemetry::track_event(
                                        &paths,
                                        "key_switch",
                                        "tako-switch",
                                        true,
                                        0,
                                        serde_json::json!({
                                            "saved_keys_count": status.saved_keys.len(),
                                            "via": "tray",
                                        }),
                                    );
                                    update_account_and_tray(&handle, &paths, status, true);
                                    let _ = handle.emit("state-changed", ());
                                }
                            }
                        });
                    } else if let Some((app_id, mode)) = parse_tray_mode_id(id) {
                        let handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let _tx_guard = window_lifecycle::SwitchTxGuard::acquire();
                            let Ok(paths) = AppPaths::detect() else {
                                return;
                            };
                            let paths_for_select = paths.clone();
                            let ok = tauri::async_runtime::spawn_blocking(move || {
                                select_mode(&paths_for_select, app_id, mode)
                            })
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .is_some();
                            if ok {
                                let mode_str = match mode {
                                    AppMode::Tako => "tako",
                                    AppMode::Official => "official",
                                    AppMode::Fusion => "fusion",
                                };
                                telemetry::track_event(
                                    &paths,
                                    "client_switch",
                                    app_id.as_str(),
                                    true,
                                    0,
                                    serde_json::json!({
                                        "mode": mode_str,
                                        "via": "tray",
                                    }),
                                );
                                refresh_tray(&handle, &paths);
                                if app_id == AppId::Claude && mode == AppMode::Tako {
                                    adapters::claude_code_seed::spawn_background_claude_code_seed(
                                        paths.clone(),
                                        Some(handle.clone()),
                                    );
                                }
                                let _ = handle.emit("state-changed", ());
                            }
                        });
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                });

            #[cfg(target_os = "macos")]
            let builder = builder.icon_as_template(true);

            builder.build(app)?;
            update_tray(app.handle(), &paths, false);

            let any_gateway = agy_proxy::any_client_uses_local_gateway(&paths);
            if any_gateway {
                let gw_paths = paths.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if agy_proxy::ensure_gateway_service(&gw_paths).is_ok() {
                        resync_gateway_client_configs_to_active_port(&gw_paths);
                    }
                });
            }
            adapters::claude_code_seed::spawn_background_claude_code_seed(
                paths.clone(),
                Some(app.handle().clone()),
            );
            sync_legacy_edgeone_mcp_for_tako_clients(&paths);

            // Silently pre-warm EdgeOne status cache in the background when credentials exist
            // so navigating to Tako Web Page renders instantaneously (<1ms).
            {
                let eo_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    if let Ok(eo_paths) = AppPaths::detect() {
                        let st = config::read_switch_state(&eo_paths);
                        let has_creds = edgeone::has_local_edgeone_credentials(&eo_paths)
                            || st.mcp.normalized_edgeone_api_token().is_some();
                        if has_creds && edgeone::resolve_edgeone_runtime(&eo_paths).is_some() {
                            let _ = edgeone::get_status(&eo_paths, true).await;
                            let _ = eo_handle.emit("edgeone-status-updated", ());
                        }
                    }
                });
            }

            // Refresh Claude 3p and WorkBuddy model catalog caches shortly after startup so
            // upgraded clients automatically pick up updated recommended models (e.g. swe-2-1)
            // and newly supported multi-vendor Tako models without manual re-saving.
            tauri::async_runtime::spawn(async move {
                if let Ok(sync_paths) = AppPaths::detect() {
                    // Hydrate remote server client upgrade manifest on startup without requiring login.
                    let _ = fetch_manifest(&sync_paths).await;
                    if config::read_main_api_key(&sync_paths).is_some() {
                        for id in [AppId::Claude, AppId::WorkBuddy, AppId::Codex] {
                            let _ = refresh_active_client(&sync_paths, id).await;
                        }
                    }
                }
            });

            let bg_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                loop {
                    if let Ok(bg_paths) = AppPaths::detect() {
                        if config::read_main_api_key(&bg_paths).is_some() {
                            let visible = window_lifecycle::is_main_window_visible(&bg_handle);
                            let status = fetch_account_status(&bg_paths).await;
                            update_account_and_tray(&bg_handle, &bg_paths, status, visible);
                        }
                    }
                    let visible = window_lifecycle::is_main_window_visible(&bg_handle);
                    let wait_dur = window_lifecycle::balance_poll_interval(visible);
                    if visible {
                        tokio::time::sleep(wait_dur).await;
                    } else {
                        tokio::select! {
                            _ = tokio::time::sleep(wait_dur) => {}
                            _ = window_lifecycle::wait_for_window_reopen() => {}
                        }
                    }
                }
            });

            // Background self-update watcher so tray badge updates even when window is hidden.
            let upd_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(SELF_UPDATE_BG_INTERVAL_SECS))
                    .await;
                loop {
                    if let Ok(upd_paths) = AppPaths::detect() {
                        if read_switch_state(&upd_paths).auto_check_updates {
                            if let Ok(res) = perform_self_update_check(&upd_handle).await {
                                let _ = upd_handle.emit("self-update-status", &res);
                            }
                            let _ = kernel_hotswap::check_and_stage_kernel_manifest_from_env_or_url(
                                &upd_paths,
                                env!("CARGO_PKG_VERSION"),
                                None,
                            )
                            .await;
                            run_background_ui_patch_auto_sync(&upd_handle, true).await;
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(
                        SELF_UPDATE_BG_INTERVAL_SECS,
                    ))
                    .await;
                }
            });

            // Startup & idle UI localization auto-sync:
            // 1. After startup, check remote i18n overlay packs and silently upgrade outdated patches.
            // 2. While running, periodically sync any deferred app once the user closes it.
            let i18n_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
                if AppPaths::detect().ok().is_some_and(|p| {
                    read_switch_state(&p).prefer_chinese_ui
                        && pack_registry::is_pack_enabled(&p, pack_registry::PackId::ClientHarness)
                }) {
                    run_background_ui_patch_auto_sync(&i18n_handle, true).await;
                }
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(
                        UI_PATCH_IDLE_SYNC_INTERVAL_SECS,
                    ))
                    .await;
                    if AppPaths::detect().ok().is_some_and(|p| {
                        read_switch_state(&p).prefer_chinese_ui
                            && pack_registry::is_pack_enabled(
                                &p,
                                pack_registry::PackId::ClientHarness,
                            )
                    }) {
                        run_background_ui_patch_auto_sync(&i18n_handle, false).await;
                    }
                }
            });

            // Startup anonymous launch heartbeat (runs once shortly after boot if telemetry is enabled).
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                let _ = tauri::async_runtime::spawn_blocking(|| {
                    if let Ok(hb_paths) = AppPaths::detect() {
                        telemetry::track_launch_heartbeat(&hb_paths);
                    }
                })
                .await;
            });

            // Initialize Tako Mobile <-> Switch remote bridge (outbound WSS & controlled local doc sync),
            // gated on `PackId::RemoteAndHub` so uninstalling it prevents auto-start.
            tauri::async_runtime::spawn(async move {
                if let Ok(rb_paths) = AppPaths::detect() {
                    if !pack_registry::is_pack_explicitly_disabled(
                        &rb_paths,
                        pack_registry::PackId::RemoteAndHub,
                    ) {
                        remote_bridge::init_remote_bridge(rb_paths).await;
                    }
                }
            });

            // L3 Background Silent Hot-Swap Idle Check Loop (30s interval, 0 network traffic
            // unless a staged verified kernel already exists in `kernel/state.json`).
            {
                let hotswap_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                        let Ok(hs_paths) = AppPaths::detect() else {
                            continue;
                        };
                        let has_staged = matches!(
                            kernel_hotswap::read_kernel_slot_state(&hs_paths),
                            Some(kernel_hotswap::KernelSlotState::Staged { .. })
                        );
                        if !has_staged {
                            continue;
                        }
                        let webview_destroyed =
                            !window_lifecycle::is_main_window_visible(&hotswap_handle)
                                && hotswap_handle.get_webview_window("main").is_none();
                        let paths_probe = hs_paths.clone();
                        let daemon_activity = tauri::async_runtime::spawn_blocking(move || {
                            agy_proxy::query_gateway_daemon_activity(&paths_probe)
                        })
                        .await
                        .ok()
                        .flatten();
                        let local_in_flight = gateway::router::in_flight_stream_count();
                        let local_idle_secs = gateway::router::gateway_idle_duration().as_secs();
                        let (combined_in_flight, combined_idle_secs) = match daemon_activity {
                            Some((daemon_in_flight, daemon_idle_ms)) => (
                                local_in_flight.saturating_add(daemon_in_flight),
                                local_idle_secs.min(daemon_idle_ms / 1000),
                            ),
                            None => (local_in_flight, local_idle_secs),
                        };
                        let idle_snap = kernel_hotswap::capture_live_idle_snapshot(
                            webview_destroyed,
                            combined_in_flight,
                            combined_idle_secs,
                        );
                        if kernel_hotswap::can_execute_silent_hotswap(&idle_snap).is_ok() {
                            if let Ok(target_exe) = std::env::current_exe() {
                                #[cfg(target_os = "windows")]
                                {
                                    let paths_swap = hs_paths.clone();
                                    let swapped = tauri::async_runtime::spawn_blocking(move || {
                                        kernel_hotswap::spawn_windows_out_of_process_hotswap(
                                            &paths_swap,
                                            env!("CARGO_PKG_VERSION"),
                                            &target_exe,
                                            &idle_snap,
                                        )
                                    })
                                    .await
                                    .ok()
                                    .and_then(Result::ok)
                                    .unwrap_or(false);
                                    if swapped {
                                        window_lifecycle::mark_explicit_quit();
                                        keep_awake::release_keep_awake();
                                        hotswap_handle.exit(0);
                                        break;
                                    }
                                }
                                #[cfg(not(target_os = "windows"))]
                                {
                                    let paths_swap = hs_paths.clone();
                                    let _ = tauri::async_runtime::spawn_blocking(move || {
                                        let _ = kernel_hotswap::apply_staged_hotswap_if_idle_with_verify(
                                            &paths_swap,
                                            env!("CARGO_PKG_VERSION"),
                                            &target_exe,
                                            &idle_snap,
                                            true,
                                        );
                                    })
                                    .await;
                                }
                            }
                        }
                    }
                });
            }

            window_lifecycle::arm_tray_host();
            if silent_post_hotswap {
                window_lifecycle::mark_main_window_hidden();
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                    let _ = win.destroy();
                }
            } else if let Some(win) = app.get_webview_window("main") {
                window_lifecycle::attach_main_window_handlers(app.handle(), &win);
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_dashboard,
            get_cloud_seats_snapshot,
            launch_cloud_seat_session,
            run_cloud_seat_action,
            get_running_states,
            login_oauth,
            login_with_key,
            get_install_invite_code,
            detect_invite_hint,
            read_clipboard_invite_code,
            get_register_requirements,
            send_register_verification_code,
            register_account,
            add_saved_key,
            switch_saved_key,
            remove_saved_key,
            rename_saved_key_alias,
            logout_account,
            open_url,
            save_settings,
            run_network_diagnostics,
            get_network_runtime_status,
            fetch_tako_announcements,
            mark_announcements_read,
            sync_window_theme,
            show_window_system_menu,
            set_prefer_chinese_ui,
            patch_app_ui,
            restore_app_ui,
            patch_antigravity_ui,
            restore_antigravity_ui,
            open_macos_app_management_settings,
            run_elevated_ui_patch_worker,
            codex_login_probe,
            codex_refresh_fusion_catalog,
            codex_recover_official_auth,
            set_app_mode,
            restart_app,
            antigravity_recovery_start,
            close_app,
            launch_app,
            diagnose_app,
            list_client_models,
            list_plaza_models,
            list_context_models,
            save_client_model_filter,
            check_app_updates,
            install_or_upgrade_app,
            cancel_app_install,
            ensure_local_gateway,
            check_self_update_smart,
            install_self_update,
            run_mcp_live_demo,
            check_node_runtime,
            get_edgeone_status,
            install_edgeone_runtime,
            login_edgeone,
            cancel_edgeone_login,
            switch_edgeone_workspace,
            logout_edgeone,
            list_edgeone_sites,
            inspect_edgeone_source,
            pick_edgeone_source,
            create_edgeone_sample_site,
            deploy_edgeone_website,
            cancel_edgeone_deploy,
            update_edgeone_site_meta,
            remove_edgeone_site_record,
            check_edgeone_sites_health,
            open_local_path,
            edgeone_env_list,
            edgeone_env_set,
            edgeone_env_remove,
            edgeone_env_pull,
            get_extensions_summary,
            get_mcp_hub_snapshot,
            upsert_mcp_entry,
            toggle_mcp_platform,
            delete_mcp_entry,
            align_mcp_entry,
            align_all_mcp_entries,
            parse_mcp_snippet,
            export_mcp_backup,
            import_mcp_backup,
            get_prompts_hub_snapshot,
            upsert_prompt_preset,
            activate_prompt_preset,
            delete_prompt_preset,
            sync_prompt_to_platforms,
            export_prompts_backup,
            import_prompts_backup,
            extensions::skills::get_skills_hub_snapshot,
            extensions::skills::toggle_skill_platform,
            extensions::skills::align_skill_platforms,
            extensions::skills::uninstall_skill,
            extensions::skills::set_skill_sync_method,
            extensions::skills::set_skill_default_targets,
            extensions::skills::stage_skill_zip_chunk,
            extensions::skills::discard_skill_zip_upload,
            extensions::skills::import_local_skill,
            extensions::skills::scan_adopt_local_skills,
            extensions::skills::upsert_skill_repo,
            extensions::skills::remove_skill_repo,
            extensions::skills::discover_repo_skills,
            extensions::skills::install_discovered_skill,
            extensions::skills::update_installed_skill,
            extensions::notes::get_extension_notes,
            extensions::notes::save_extension_note,
            extensions::notes::delete_extension_note,
            extensions::notes::preview_extension_notes,
            extensions::notes::apply_extension_notes,
            extensions::notes::undo_extension_notes,
            get_plugins_hub_snapshot,
            toggle_plugin_enabled,
            install_plugin_entry,
            update_plugin_entry,
            uninstall_plugin_entry,
            add_plugin_marketplace,
            remove_plugin_marketplace,
            report_frontend_error,
            track_frontend_ui_event,
            submit_user_feedback,
            get_sanitized_diagnostics_preview,
            get_growth_snapshot,
            get_growth_summary,
            bind_referral_inviter,
            save_share_poster,
            reveal_path,
            track_growth_share,
            get_ide_plugins_snapshot,
            set_ide_plugin_mode,
            apply_ide_claude_code_all_editors,
            install_ide_plugin,
            uninstall_ide_plugin,
            launch_ide_editor,
            restart_ide_editor,
            restore_ide_editor_backup,
            get_cli_tools_snapshot,
            set_cli_tool_mode,
            update_cli_tool_config,
            install_or_update_tako_cli,
            install_or_update_cli_tool,
            check_cli_updates,
            update_all_cli_tools,
            sync_tako_cli_auth,
            launch_cli_in_terminal,
            session_mesh::get_tako_mesh_status,
            session_mesh::list_tako_mesh_sessions,
            session_mesh::set_tako_mesh_enabled,
            session_mesh::configure_tako_mesh_hub,
            remote_bridge::get_remote_state,
            remote_bridge::refresh_remote_access,
            remote_bridge::set_remote_prefs,
            remote_bridge::cancel_remote_task,
            remote_bridge::pick_and_add_sync_dir,
            remote_bridge::remove_sync_dir,
            remote_bridge::trigger_local_sync,
            remote_control::remote_get_control_status,
            remote_control::remote_set_control_prefs,
            remote_control::remote_emergency_disconnect,
            ipc_wave234::get_plan_registry,
            ipc_wave234::upsert_compute_plan,
            ipc_wave234::remove_compute_plan,
            ipc_wave234::set_default_compute_plan,
            ipc_wave234::bind_client_compute_plan,
            ipc_wave234::probe_plan_quota,
            ipc_wave234::get_usage_ledger_summary,
            ipc_wave234::get_usage_recent_events,
            ipc_wave234::clear_usage_ledger,
            ipc_wave234::doctor_analyze_plan_doc,
            ipc_wave234::doctor_diagnose_clients,
            ipc_wave234::doctor_repair_client_config,
            ipc_wave234::doctor_list_undo_snapshots,
            ipc_wave234::doctor_undo_repair,
            ipc_wave234::doctor_chat_turn,
            ipc_wave234::list_dynamic_packs,
            ipc_wave234::enable_dynamic_pack,
            ipc_wave234::uninstall_dynamic_pack,
            ipc_wave234::get_kernel_hotswap_status,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Tako Switch");

    app.run(|app_handle, event| {
        handle_run_event(app_handle, &event);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeWindow {
        minimized: std::cell::Cell<bool>,
        visible: std::cell::Cell<bool>,
        maximized: std::cell::Cell<bool>,
        focused: std::cell::Cell<bool>,
        calls: std::cell::RefCell<Vec<&'static str>>,
    }

    impl FakeWindow {
        fn new(minimized: bool, visible: bool, maximized: bool) -> Self {
            Self {
                minimized: std::cell::Cell::new(minimized),
                visible: std::cell::Cell::new(visible),
                maximized: std::cell::Cell::new(maximized),
                focused: std::cell::Cell::new(false),
                calls: std::cell::RefCell::new(Vec::new()),
            }
        }
    }

    impl FocusableWindow for FakeWindow {
        fn is_minimized_state(&self) -> bool {
            self.minimized.get()
        }

        fn restore_unminimize(&self) {
            self.calls.borrow_mut().push("unminimize");
            self.minimized.set(false);
            self.maximized.set(false);
        }

        fn restore_show(&self) {
            self.calls.borrow_mut().push("show");
            self.visible.set(true);
        }

        fn restore_focus(&self) {
            self.calls.borrow_mut().push("focus");
            self.focused.set(true);
        }
    }

    #[test]
    fn restore_and_focus_window_preserves_maximized_and_unminimizes_only_when_minimized() {
        // Hidden in tray, not minimized -> show then focus without touching unminimize.
        let tray_hidden = FakeWindow::new(false, false, false);
        restore_and_focus_window(&tray_hidden);
        assert_eq!(*tray_hidden.calls.borrow(), vec!["show", "focus"]);
        assert!(tray_hidden.visible.get());
        assert!(tray_hidden.focused.get());

        // Minimized and hidden -> unminimize first, then show, then focus.
        let minimized = FakeWindow::new(true, false, false);
        restore_and_focus_window(&minimized);
        assert_eq!(*minimized.calls.borrow(), vec!["unminimize", "show", "focus"]);
        assert!(!minimized.minimized.get());
        assert!(minimized.visible.get());
        assert!(minimized.focused.get());

        // Maximized and visible -> must NOT call unminimize (which would unmaximize on Windows).
        let maximized = FakeWindow::new(false, true, true);
        restore_and_focus_window(&maximized);
        assert_eq!(*maximized.calls.borrow(), vec!["show", "focus"]);
        assert!(maximized.maximized.get());
        assert!(maximized.focused.get());
    }

    #[test]
    fn choose_self_update_endpoints_prefers_github_when_ahead() {
        assert_eq!(parse_semver_tuple("v2.0.3"), Some((2, 0, 3)));
        assert_eq!(parse_semver_tuple("2.0.2-beta.1"), Some((2, 0, 2)));

        let (src, urls) = choose_self_update_endpoints(Some((2, 0, 2)), Some((2, 0, 3)));
        assert_eq!(src, "github");
        assert_eq!(urls[0], SELF_UPDATE_GITHUB_ENDPOINT);

        let (src_equal, urls_equal) =
            choose_self_update_endpoints(Some((2, 0, 3)), Some((2, 0, 3)));
        assert_eq!(src_equal, "oss");
        assert_eq!(urls_equal[0], SELF_UPDATE_OSS_ENDPOINT);

        let (src_oss_only, urls_oss_only) = choose_self_update_endpoints(Some((2, 0, 3)), None);
        assert_eq!(src_oss_only, "oss");
        assert_eq!(urls_oss_only[0], SELF_UPDATE_OSS_ENDPOINT);

        let (src_gh_only, urls_gh_only) = choose_self_update_endpoints(None, Some((2, 0, 3)));
        assert_eq!(src_gh_only, "github");
        assert_eq!(urls_gh_only[0], SELF_UPDATE_GITHUB_ENDPOINT);
    }

    #[test]
    fn oss_self_update_endpoint_uses_2min_cache_bucket_and_preserves_github() {
        let ep_a = build_oss_self_update_endpoint_for_timestamp(1_700_000_040);
        let ep_b = build_oss_self_update_endpoint_for_timestamp(1_700_000_159);
        let ep_next = build_oss_self_update_endpoint_for_timestamp(1_700_000_160);
        assert_eq!(ep_a, ep_b);
        assert_ne!(ep_a, ep_next);
        assert!(ep_a.starts_with("https://dl.lven.asia/tako-switch/latest.json?_cb="));

        let (_, ordered) = choose_self_update_endpoints(Some((2, 4, 27)), None);
        let resolved = resolve_self_update_endpoint_urls(&ordered, &ep_a);
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved[0].as_str(), ep_a);
        assert_eq!(resolved[1].as_str(), SELF_UPDATE_GITHUB_ENDPOINT);

        let (_, ordered_gh) = choose_self_update_endpoints(Some((2, 4, 26)), Some((2, 4, 27)));
        let resolved_gh = resolve_self_update_endpoint_urls(&ordered_gh, &ep_a);
        assert_eq!(resolved_gh[0].as_str(), SELF_UPDATE_GITHUB_ENDPOINT);
        assert_eq!(resolved_gh[1].as_str(), ep_a);
    }

    #[test]
    fn gateway_self_update_endpoint_encodes_anonymous_params_only() {
        let built = build_gateway_self_update_endpoint(
            SELF_UPDATE_GATEWAY_ENDPOINT,
            "dev-anon-123",
            "2.4.27",
            "macos",
            "aarch64",
            "stable",
        )
        .unwrap();
        let parsed = tauri::Url::parse(&built).unwrap();
        assert_eq!(parsed.scheme(), "https");
        assert_eq!(parsed.host_str(), Some("tako.shiroha.tech"));
        assert_eq!(parsed.path(), "/tako-switch/updater.json");
        let params: std::collections::HashMap<String, String> = parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(params.len(), 5);
        assert_eq!(params.get("device_id").map(String::as_str), Some("dev-anon-123"));
        assert_eq!(params.get("current").map(String::as_str), Some("2.4.27"));
        assert_eq!(params.get("os").map(String::as_str), Some("macos"));
        assert_eq!(params.get("arch").map(String::as_str), Some("aarch64"));
        assert_eq!(params.get("channel").map(String::as_str), Some("stable"));
    }

    #[test]
    fn plan_self_update_endpoints_uses_authoritative_gateway_and_falls_back_cleanly() {
        let gw_url = build_gateway_self_update_endpoint(
            SELF_UPDATE_GATEWAY_ENDPOINT,
            "dev-1",
            "2.4.27",
            "macos",
            "aarch64",
            "stable",
        )
        .unwrap();
        let oss_ep = build_oss_self_update_endpoint_for_timestamp(1_700_000_040);

        // When gateway returns 200 with valid manifest, gateway is sole authoritative endpoint.
        let gw_plan = plan_self_update_endpoints(
            Some(&gw_url),
            true,
            Some((2, 4, 29)),
            Some((2, 4, 30)),
            &oss_ep,
        );
        assert!(gw_plan.authoritative_gateway);
        assert_eq!(gw_plan.source, "gateway");
        assert_eq!(gw_plan.endpoints.len(), 1);
        assert_eq!(gw_plan.endpoints[0].as_str(), gw_url);

        // When gateway fails or returns non-200, fall back to OSS vs GitHub race.
        let fb_oss = plan_self_update_endpoints(
            Some(&gw_url),
            false,
            Some((2, 4, 27)),
            Some((2, 4, 27)),
            &oss_ep,
        );
        assert!(!fb_oss.authoritative_gateway);
        assert_eq!(fb_oss.source, "oss");
        assert_eq!(fb_oss.endpoints[0].as_str(), oss_ep);
        assert_eq!(fb_oss.endpoints[1].as_str(), SELF_UPDATE_GITHUB_ENDPOINT);

        let fb_gh = plan_self_update_endpoints(
            Some(&gw_url),
            false,
            Some((2, 4, 26)),
            Some((2, 4, 27)),
            &oss_ep,
        );
        assert!(!fb_gh.authoritative_gateway);
        assert_eq!(fb_gh.source, "github");
        assert_eq!(fb_gh.endpoints[0].as_str(), SELF_UPDATE_GITHUB_ENDPOINT);
        assert_eq!(fb_gh.endpoints[1].as_str(), oss_ep);
    }

    #[test]
    fn validate_tauri_updater_manifest_accepts_valid_and_rejects_incomplete() {
        let valid = serde_json::json!({
            "version": "2.4.28",
            "notes": "release",
            "platforms": {
                "darwin-aarch64": {
                    "signature": "dGVzdA==",
                    "url": "https://dl.lven.asia/tako-switch/releases/v2.4.28/app.tar.gz"
                }
            }
        });
        assert_eq!(validate_tauri_updater_manifest(&valid), Some((2, 4, 28)));

        assert_eq!(
            validate_tauri_updater_manifest(&serde_json::json!({
                "version": "2.4.28",
                "platforms": {}
            })),
            None
        );
        assert_eq!(
            validate_tauri_updater_manifest(&serde_json::json!({
                "version": "2.4.28",
                "platforms": {
                    "darwin-aarch64": { "url": "https://example.com/a.tar.gz" }
                }
            })),
            None
        );
        assert_eq!(
            validate_tauri_updater_manifest(&serde_json::json!({
                "version": "not-semver",
                "platforms": {
                    "darwin-aarch64": { "signature": "sig", "url": "https://example.com/a.tar.gz" }
                }
            })),
            None
        );
    }

    #[tokio::test]
    async fn probe_gateway_updater_manifest_checks_status_json_and_no_auth_headers() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        async fn serve_once(
            status_line: &'static str,
            body: &'static str,
        ) -> (String, tokio::sync::oneshot::Receiver<String>) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (tx, rx) = tokio::sync::oneshot::channel();
            tokio::spawn(async move {
                if let Ok((mut sock, _)) = listener.accept().await {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let _ = tx.send(String::from_utf8_lossy(&buf[..n]).to_string());
                    let resp = format!(
                        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                }
            });
            (format!("http://{addr}/tako-switch/updater.json"), rx)
        }

        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        // 1. Valid 200 Tauri updater JSON -> Some((2, 4, 28)), zero auth/PII headers.
        let valid_body = r#"{"version":"2.4.28","platforms":{"darwin-aarch64":{"signature":"sig","url":"https://dl.lven.asia/tako-switch/releases/v2.4.28/app.tar.gz"}}}"#;
        let (ok_base, ok_rx) = serve_once("200 OK", valid_body).await;
        let ok_url = build_gateway_self_update_endpoint(
            &ok_base,
            "anon-device-1",
            "2.4.27",
            "macos",
            "aarch64",
            "stable",
        )
        .unwrap();
        assert_eq!(
            probe_gateway_updater_manifest(&client, &ok_url).await,
            GatewayManifestProbeOutcome::Valid((2, 4, 28))
        );
        let raw_req = ok_rx.await.unwrap();
        let lower_req = raw_req.to_ascii_lowercase();
        assert!(raw_req.contains("device_id=anon-device-1"));
        assert!(lower_req.contains("cache-control: no-cache"));
        assert!(!lower_req.contains("authorization:"));
        assert!(!lower_req.contains("api_key"));

        // 2. Non-200 response -> InvalidResponse (distinct from transport error; no direct retry).
        let (err_base, _err_rx) = serve_once("502 Bad Gateway", valid_body).await;
        assert_eq!(
            probe_gateway_updater_manifest(&client, &err_base).await,
            GatewayManifestProbeOutcome::InvalidResponse
        );

        // 3. 200 with invalid updater JSON (missing platforms) -> InvalidResponse.
        let (bad_base, _bad_rx) = serve_once("200 OK", r#"{"version":"2.4.28"}"#).await;
        assert_eq!(
            probe_gateway_updater_manifest(&client, &bad_base).await,
            GatewayManifestProbeOutcome::InvalidResponse
        );

        // 4. Connection refused on dead local port -> TransportError.
        let dead_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead_listener.local_addr().unwrap();
        drop(dead_listener);
        let dead_url = format!("http://{dead_addr}/tako-switch/updater.json");
        assert_eq!(
            probe_gateway_updater_manifest(&client, &dead_url).await,
            GatewayManifestProbeOutcome::TransportError
        );
    }

    #[tokio::test]
    async fn gateway_probe_skips_redundant_double_probe_and_propagates_direct_fallback() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        async fn spawn_counting_server(
            status_line: &'static str,
            body: &'static str,
        ) -> (String, std::sync::Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let hits = std::sync::Arc::new(AtomicUsize::new(0));
            let hits_bg = std::sync::Arc::clone(&hits);
            let handle = tokio::spawn(async move {
                while let Ok((mut sock, _)) = listener.accept().await {
                    hits_bg.fetch_add(1, Ordering::SeqCst);
                    let mut buf = vec![0u8; 4096];
                    let _ = sock.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                }
            });
            (format!("http://{addr}/tako-switch/updater.json"), hits, handle)
        }

        let direct_client = reqwest::Client::builder().no_proxy().build().unwrap();
        let valid_body = r#"{"version":"2.4.28","platforms":{"darwin-aarch64":{"signature":"sig","url":"https://dl.lven.asia/tako-switch/releases/v2.4.28/app.tar.gz"}}}"#;

        // 1. Non-200 HTTP response from gateway: NEVER double-probes even when probe_is_direct=false.
        let (err_url, err_hits, err_task) = spawn_counting_server("502 Bad Gateway", valid_body).await;
        let res_err = probe_gateway_with_optional_direct_fallback(
            &direct_client,
            false,
            Some(&direct_client),
            &err_url,
        )
        .await;
        assert_eq!(
            res_err,
            GatewayProbeResolution {
                valid: false,
                use_direct: false,
            }
        );
        assert_eq!(err_hits.load(Ordering::SeqCst), 1);
        err_task.abort();

        // 2. Non-direct client routed through a dead proxy fails at transport layer ->
        //    retries ONCE with direct_client and marks `use_direct=true` for UpdaterBuilder.
        let (ok_url, ok_hits, ok_task) = spawn_counting_server("200 OK", valid_body).await;
        let dead_proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_proxy_addr = dead_proxy_listener.local_addr().unwrap();
        drop(dead_proxy_listener);
        let broken_proxy_client = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all(format!("http://{dead_proxy_addr}")).unwrap())
            .timeout(std::time::Duration::from_secs(2))
            .build()
            .unwrap();

        let res_recovered = probe_gateway_with_optional_direct_fallback(
            &broken_proxy_client,
            false,
            Some(&direct_client),
            &ok_url,
        )
        .await;
        assert_eq!(
            res_recovered,
            GatewayProbeResolution {
                valid: true,
                use_direct: true,
            }
        );
        assert_eq!(ok_hits.load(Ordering::SeqCst), 1);

        // 3. When initial probe is already direct and hits a transport error, do NOT retry again.
        let res_direct_fail = probe_gateway_with_optional_direct_fallback(
            &broken_proxy_client,
            true,
            Some(&direct_client),
            &ok_url,
        )
        .await;
        assert_eq!(
            res_direct_fail,
            GatewayProbeResolution {
                valid: false,
                use_direct: true,
            }
        );
        // `direct_client` was never invoked, so server hit count stays at 1.
        assert_eq!(ok_hits.load(Ordering::SeqCst), 1);
        ok_task.abort();

        // 4. Updater config propagates `use_direct` and `Cache-Control: no-cache`.
        let cfg = TauriUpdaterCheckConfig::new(
            vec![tauri::Url::parse(&ok_url).unwrap()],
            res_recovered.use_direct,
        );
        assert!(cfg.use_direct);
        assert_eq!(cfg.cache_control, "no-cache");
        assert_eq!(cfg.timeout, std::time::Duration::from_secs(15));
    }

    #[tokio::test]
    async fn legacy_self_update_probe_recovers_via_direct_fallback_and_propagates_no_proxy() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        async fn spawn_manifest_server(
            body: &'static str,
        ) -> (String, std::sync::Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let hits = std::sync::Arc::new(AtomicUsize::new(0));
            let hits_bg = std::sync::Arc::clone(&hits);
            let handle = tokio::spawn(async move {
                while let Ok((mut sock, _)) = listener.accept().await {
                    hits_bg.fetch_add(1, Ordering::SeqCst);
                    let mut buf = vec![0u8; 4096];
                    let _ = sock.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                }
            });
            (format!("http://{addr}/latest.json"), hits, handle)
        }

        let (oss_url, oss_hits, oss_task) = spawn_manifest_server(r#"{"version":"2.4.28"}"#).await;
        let (gh_url, gh_hits, gh_task) = spawn_manifest_server(r#"{"version":"2.4.29"}"#).await;

        let dead_proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_proxy_addr = dead_proxy_listener.local_addr().unwrap();
        drop(dead_proxy_listener);
        let broken_proxy_client = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all(format!("http://{dead_proxy_addr}")).unwrap())
            .timeout(std::time::Duration::from_secs(2))
            .build()
            .unwrap();
        let direct_client = reqwest::Client::builder().no_proxy().build().unwrap();

        let (plan, use_direct) = probe_legacy_self_update_endpoints(
            &broken_proxy_client,
            false,
            Some(&direct_client),
            &oss_url,
            &gh_url,
        )
        .await;
        assert!(use_direct);
        assert_eq!(plan.source, "github");
        assert_eq!(oss_hits.load(Ordering::SeqCst), 1);
        assert_eq!(gh_hits.load(Ordering::SeqCst), 1);

        oss_task.abort();
        gh_task.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn self_update_pre_exit_hook_flushes_once_and_deduplicates_with_post_install_path() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let _ = tx.send(String::from_utf8_lossy(&buf[..n]).to_string());
                let body = r#"{"ok":true,"accepted":1}"#;
                let resp = format!(
                    "HTTP/1.1 202 Accepted\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let hook = SelfUpdatePreExitHook::default();

        // 1. Unarmed hook is a safe no-op and does not consume the report slot.
        let mut called = 0usize;
        hook.flush_on_before_exit_with(|_, _| called += 1);
        assert_eq!(called, 0);

        // 2. Windows path: armed -> `on_before_exit` flushes synchronously within <= 1500ms
        //    and prevents duplicate post-install reporting.
        hook.arm(SelfUpdateInstallTelemetryCtx {
            paths: Some(paths.clone()),
            from_version: "2.4.27".to_string(),
            to_version: "2.4.28".to_string(),
            source: "gateway".to_string(),
            started_at: std::time::Instant::now(),
        });
        let base_url = format!("http://{addr}");
        let mut flushed = false;
        hook.flush_on_before_exit_with(|ctx, duration_ms| {
            flushed = telemetry::flush_self_update_install_done_blocking_to_url(
                ctx.paths.as_ref().unwrap(),
                &base_url,
                telemetry::SelfUpdateInstallFlushRequest {
                    ok: true,
                    from_version: &ctx.from_version,
                    to_version: &ctx.to_version,
                    source: &ctx.source,
                    duration_ms,
                    error: None,
                },
                std::time::Duration::from_millis(telemetry::SELF_UPDATE_INSTALL_FLUSH_TIMEOUT_MS),
            );
        });
        assert!(flushed);
        let req = rx.await.unwrap();
        assert!(req.contains("self_update_install_done"));
        assert!(req.contains(r#""ok":true"#));
        assert!(req.contains("2.4.28"));
        // Post-install path must NOT duplicate-report after pre-exit hook already flushed.
        assert!(!hook.try_claim_ok_report());

        // 3. macOS/Linux path (and retries after re-arm): `on_before_exit` never fires,
        //    so disarm + `try_claim_ok_report()` claims exactly once.
        hook.arm(SelfUpdateInstallTelemetryCtx {
            paths: Some(paths),
            from_version: "2.4.27".to_string(),
            to_version: "2.4.28".to_string(),
            source: "gateway".to_string(),
            started_at: std::time::Instant::now(),
        });
        hook.disarm();
        assert!(hook.try_claim_ok_report());
        assert!(!hook.try_claim_ok_report());
    }

    #[test]
    fn auto_launch_at_login_defaults_on_and_persists_through_settings_patch() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        // First run: no state file yet -> default-on.
        assert!(read_switch_state(&paths).auto_launch_at_login);

        // Toggling off persists the preference across reloads.
        let saved_off = apply_settings_patch_for_paths(
            &paths,
            SettingsPatch {
                auto_launch_at_login: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!saved_off.auto_launch_at_login);
        assert!(!read_switch_state(&paths).auto_launch_at_login);

        // Toggling back on persists as well.
        let saved_on = apply_settings_patch_for_paths(
            &paths,
            SettingsPatch {
                auto_launch_at_login: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(saved_on.auto_launch_at_login);
        assert!(read_switch_state(&paths).auto_launch_at_login);

        // Patches that do not mention autostart never clobber the preference.
        let untouched = apply_settings_patch_for_paths(
            &paths,
            SettingsPatch {
                telemetry_enabled: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(untouched.auto_launch_at_login);
    }

    #[test]
    fn save_settings_syncs_edgeone_mcp_to_tako_clients_only_and_normalizes_blank_fields() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        config::save_switch_auth(&paths, Some("cr_main_key"), Some("1"), Some("oauth")).unwrap();

        // Put Claude & Codex in Tako mode; leave Antigravity in Official mode
        get_adapter(AppId::Claude)
            .apply_mode(&paths, AppMode::Tako)
            .unwrap();
        get_adapter(AppId::Codex)
            .apply_mode(&paths, AppMode::Tako)
            .unwrap();

        // Pre-seed legacy npx tako-web-page entries to verify automatic migration on settings save
        std::fs::write(
            paths.claude_1p_dir.join("claude_desktop_config.json"),
            r#"{"mcpServers":{"tako-web-page":{"command":"npx","args":["-y","@edgeone/makers-mcp@latest","--region","china"]}}}"#,
        )
        .unwrap();

        let mut next_mcp = read_switch_state(&paths).mcp;
        next_mcp.web_page = true;
        next_mcp.edgeone_api_token = Some("   ".to_string());
        next_mcp.edgeone_project_name = Some("  demo-site  ".to_string());

        let saved = apply_settings_patch_for_paths(
            &paths,
            SettingsPatch {
                mcp: Some(next_mcp),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(saved.mcp.web_page);
        assert_eq!(saved.mcp.edgeone_api_token, None);
        assert_eq!(saved.mcp.edgeone_project_name.as_deref(), Some("demo-site"));

        // Claude & Codex migrate away from legacy npx `tako-web-page` and approve built-in
        // `tako_deploy_website` / `tako_website_status` inside the managed `tako` MCP server.
        assert!(!adapters::has_edgeone_mcp_server(
            &paths.claude_1p_dir.join("claude_desktop_config.json")
        ));
        assert!(!adapters::has_edgeone_mcp_server(
            &paths.claude_3p_dir.join("claude_desktop_config.json")
        ));
        let claude_3p_profile = std::fs::read_to_string(
            paths
                .claude_3p_dir
                .join("configLibrary")
                .join("7a405017-c100-4a80-9000-7a4050170001.json"),
        )
        .unwrap();
        assert!(!claude_3p_profile.contains(adapters::EDGEONE_MCP_SERVER_KEY));
        assert!(claude_3p_profile.contains("tako_deploy_website"));
        assert!(claude_3p_profile.contains("tako_website_status"));
        let codex_toml = std::fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(!codex_toml.contains(adapters::EDGEONE_MCP_SERVER_KEY));
        assert!(codex_toml.contains("tako_deploy_website"));
        assert!(codex_toml.contains("tako_website_status"));

        // Antigravity (Official) was NOT touched
        assert!(!adapters::has_edgeone_mcp_server(
            &paths.agy_gemini_config_dir.join("mcp_config.json")
        ));
        assert!(!adapters::has_tako_mcp_server(
            &paths.agy_gemini_config_dir.join("mcp_config.json")
        ));

        // Update token -> stored normalized in SwitchState only (never leaked into client config files)
        let mut with_token = saved.mcp.clone();
        with_token.edgeone_api_token = Some("  eo_live_tok  ".to_string());
        let saved_tok = apply_settings_patch_for_paths(
            &paths,
            SettingsPatch {
                mcp: Some(with_token),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            saved_tok.mcp.edgeone_api_token.as_deref(),
            Some("eo_live_tok")
        );
        let codex_toml_tok = std::fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(!codex_toml_tok.contains("eo_live_tok"));

        // Disable web_page -> saved cleanly
        let mut disabled = saved_tok.mcp.clone();
        disabled.web_page = false;
        let saved_off = apply_settings_patch_for_paths(
            &paths,
            SettingsPatch {
                mcp: Some(disabled),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!saved_off.mcp.web_page);
    }

    #[test]
    fn lazy_default_tako_switch_respects_explicit_official_opt_out() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        // Without login: must NOT auto-switch
        let rt = tokio::runtime::Runtime::new().unwrap();
        assert!(!rt
            .block_on(ensure_default_tako_mode_before_launch(&paths, AppId::Codex))
            .unwrap());
        assert_eq!(get_adapter(AppId::Codex).read_mode(&paths), AppMode::Official);

        // After login: Codex defaults to Tako on launch
        config::save_switch_auth(&paths, Some("cr_lazy_test"), Some("1"), Some("oauth")).unwrap();
        assert!(rt
            .block_on(ensure_default_tako_mode_before_launch(&paths, AppId::Codex))
            .unwrap());
        assert_eq!(get_adapter(AppId::Codex).read_mode(&paths), AppMode::Tako);

        // If user explicitly chooses Official for Antigravity, launch must NOT override it
        let mut st = read_switch_state(&paths);
        st.set_explicit_official(AppId::Antigravity, true);
        save_switch_state(&paths, &st).unwrap();
        assert!(!rt
            .block_on(ensure_default_tako_mode_before_launch(
                &paths,
                AppId::Antigravity
            ))
            .unwrap());
        assert_eq!(
            get_adapter(AppId::Antigravity).read_mode(&paths),
            AppMode::Official
        );
    }

    #[test]
    fn ui_appearance_settings_patch_persists_without_touching_client_configs() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        config::save_switch_auth(&paths, Some("cr_ui_test"), Some("1"), Some("oauth")).unwrap();

        // Put Codex in Tako mode, then mutate config.toml with a custom comment marker
        get_adapter(AppId::Codex)
            .apply_mode(&paths, AppMode::Tako)
            .unwrap();
        let codex_cfg_path = paths.codex_dir.join("config.toml");
        let mut raw_toml = std::fs::read_to_string(&codex_cfg_path).unwrap();
        raw_toml.push_str("\n# untouched-marker\n");
        std::fs::write(&codex_cfg_path, &raw_toml).unwrap();

        let saved = apply_settings_patch_for_paths(
            &paths,
            SettingsPatch {
                ui_density: Some(config::UiDensity::Comfortable),
                theme_pref: Some(config::ThemePref::Dark),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(saved.ui_density, config::UiDensity::Comfortable);
        assert_eq!(saved.theme_pref, config::ThemePref::Dark);

        // Codex config was not rewritten by pure UI appearance patch
        let after_toml = std::fs::read_to_string(&codex_cfg_path).unwrap();
        assert_eq!(after_toml, raw_toml);
    }

    #[test]
    fn hidden_apps_settings_patch_persists_deduped_and_blocks_hiding_all() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let saved = apply_settings_patch_for_paths(
            &paths,
            SettingsPatch {
                hidden_apps: Some(vec![AppId::Antigravity, AppId::Antigravity, AppId::DshTako]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(saved.hidden_apps, vec![AppId::Antigravity, AppId::DshTako]);
        assert_eq!(
            read_switch_state(&paths).hidden_apps,
            vec![AppId::Antigravity, AppId::DshTako]
        );

        let err = apply_settings_patch_for_paths(
            &paths,
            SettingsPatch {
                hidden_apps: Some(AppId::all().to_vec()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.contains("至少需要保留一个"));

        let restored = apply_settings_patch_for_paths(
            &paths,
            SettingsPatch {
                hidden_apps: Some(vec![]),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(restored.hidden_apps.is_empty());
    }

    #[test]
    fn install_guard_allows_concurrent_different_apps_and_blocks_duplicate_same_app() {
        let guard = InstallGuard::new();

        let flag_agy = guard.try_begin(AppId::Antigravity).unwrap();
        let flag_claude = guard.try_begin(AppId::Claude).unwrap();
        let flag_codex = guard.try_begin(AppId::Codex).unwrap();

        // Duplicate active install for the same app is rejected immediately.
        let dup_err = guard.try_begin(AppId::Antigravity).unwrap_err();
        assert!(dup_err.contains("正在下载或安装中"));

        // Cancelling one app only flips its own cancel flag.
        guard.cancel(AppId::Claude);
        assert!(!flag_agy.load(std::sync::atomic::Ordering::Relaxed));
        assert!(flag_claude.load(std::sync::atomic::Ordering::Relaxed));
        assert!(!flag_codex.load(std::sync::atomic::Ordering::Relaxed));

        // Finishing releases the slot for that app without affecting others.
        guard.finish(AppId::Claude);
        assert!(guard.try_begin(AppId::Claude).is_ok());

        // Permit Drop also releases the slot cleanly.
        {
            let _wb_flag = guard.try_begin(AppId::WorkBuddy).unwrap();
            let _permit = InstallTaskPermit {
                guard: &guard,
                app_id: AppId::WorkBuddy,
            };
            assert!(guard.try_begin(AppId::WorkBuddy).is_err());
        }
        assert!(guard.try_begin(AppId::WorkBuddy).is_ok());
    }

    #[tokio::test]
    async fn ensure_default_tako_mode_uses_full_managed_for_codex_in_simple_mode_without_breaking_existing_configs() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        std::fs::create_dir_all(&paths.codex_dir).unwrap();
        config::save_switch_auth(&paths, Some("cr_launch_default"), Some("1"), Some("oauth"))
            .unwrap();

        // 1. Simple Mode (default) + unconfigured Codex with official auth.json -> switches to full-managed Tako
        // and backs up the official auth.json so nothing is lost.
        std::fs::write(
            paths.codex_dir.join("auth.json"),
            r#"{"auth_mode":"chatgpt","tokens":{"access_token":"official_tok"}}"#,
        )
        .unwrap();
        let switched = ensure_default_tako_mode_before_launch(&paths, AppId::Codex)
            .await
            .unwrap();
        assert!(switched);
        assert_eq!(get_adapter(AppId::Codex).read_mode(&paths), AppMode::Tako);
        assert!(paths.backups_dir("codex").join("auth.json").exists());

        // 2. Existing user already in Fusion -> Simple Mode launch never overwrites Fusion!
        get_adapter(AppId::Codex)
            .apply_mode(&paths, AppMode::Fusion)
            .unwrap();
        assert_eq!(get_adapter(AppId::Codex).read_mode(&paths), AppMode::Fusion);
        let switched_again = ensure_default_tako_mode_before_launch(&paths, AppId::Codex)
            .await
            .unwrap();
        assert!(!switched_again);
        assert_eq!(get_adapter(AppId::Codex).read_mode(&paths), AppMode::Fusion);

        // 3. Developer Mode + unconfigured Codex with official auth.json -> keeps dynamic Fusion default.
        get_adapter(AppId::Codex)
            .apply_mode(&paths, AppMode::Official)
            .unwrap();
        let mut st = read_switch_state(&paths);
        st.ui_mode = config::UiMode::Developer;
        st.set_explicit_official(AppId::Codex, false);
        save_switch_state(&paths, &st).unwrap();
        let switched_dev = ensure_default_tako_mode_before_launch(&paths, AppId::Codex)
            .await
            .unwrap();
        assert!(switched_dev);
        assert_eq!(get_adapter(AppId::Codex).read_mode(&paths), AppMode::Fusion);

        // 4. Explicit Official opt-out -> untouched in Simple Mode too.
        get_adapter(AppId::Codex)
            .apply_mode(&paths, AppMode::Official)
            .unwrap();
        let mut st = read_switch_state(&paths);
        st.ui_mode = config::UiMode::Simple;
        st.set_explicit_official(AppId::Codex, true);
        save_switch_state(&paths, &st).unwrap();
        let switched_explicit = ensure_default_tako_mode_before_launch(&paths, AppId::Codex)
            .await
            .unwrap();
        assert!(!switched_explicit);
        assert_eq!(
            get_adapter(AppId::Codex).read_mode(&paths),
            AppMode::Official
        );
    }

    #[test]
    fn max_context_window_settings_patch_persists_validates_and_syncs_three_clients() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        std::fs::create_dir_all(&paths.codex_dir).unwrap();
        std::fs::create_dir_all(&paths.workbuddy_dir).unwrap();
        config::save_switch_auth(&paths, Some("cr_ctx_sync_key"), Some("1"), Some("oauth"))
            .unwrap();

        // Seed persisted catalog v2 snapshot with real max_context_window fields.
        let base_url = read_switch_state(&paths).normalized_base_url();
        let cred_tag = agy_proxy::credential_fingerprint("cr_ctx_sync_key");
        let catalog_v2 = serde_json::json!({
            "schema_version": 2,
            "models": [
                {
                    "id": "claude-opus-5-5",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "max_context_window": 1_000_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                },
                {
                    "id": "claude-haiku-4-5",
                    "capability": "chat",
                    "context_window": 200_000,
                    "effective_context_window": 200_000,
                    "max_context_window": 200_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                },
                {
                    "id": "gpt-6.2-sol",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "max_context_window": 1_050_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                },
                {
                    "id": "gemini-4-neon",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "max_context_window": 400_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                }
            ]
        });
        config::write_persisted_catalog_bucket(
            &paths,
            &base_url,
            &cred_tag,
            Some("etag-v2".to_string()),
            catalog_v2.clone(),
        )
        .unwrap();

        // Seed workbuddy catalog cache and enable Tako mode on Claude, Codex, WorkBuddy.
        let wb_cache = serde_json::json!([
            {
                "id": "claude-opus-5-5",
                "displayName": "Claude Opus 5.5",
                "contextWindow": 400_000,
                "maxContextWindow": 1_000_000,
                "supportsImages": true,
                "supportsReasoning": true,
                "effortLevels": ["high"]
            },
            {
                "id": "claude-haiku-4-5",
                "displayName": "Claude Haiku 4.5",
                "contextWindow": 200_000,
                "maxContextWindow": 200_000,
                "supportsImages": true,
                "supportsReasoning": false,
                "effortLevels": []
            },
            {
                "id": "gemini-4-neon",
                "displayName": "Gemini 4 Neon",
                "contextWindow": 400_000,
                "maxContextWindow": 400_000,
                "supportsImages": true,
                "supportsReasoning": true,
                "effortLevels": ["high"]
            }
        ]);
        std::fs::write(
            paths.switch_dir().join("workbuddy-catalog.json"),
            serde_json::to_vec(&wb_cache).unwrap(),
        )
        .unwrap();

        // Use All filter so all test models are synced across all 3 clients.
        let mut st = read_switch_state(&paths);
        st.ui_mode = config::UiMode::Developer;
        st.model_filters.claude.mode = config::ModelFilterMode::All;
        st.model_filters.codex.mode = config::ModelFilterMode::All;
        st.model_filters.workbuddy.mode = config::ModelFilterMode::All;
        save_switch_state(&paths, &st).unwrap();

        get_adapter(AppId::Claude)
            .apply_mode(&paths, AppMode::Tako)
            .unwrap();
        get_adapter(AppId::Codex)
            .apply_mode(&paths, AppMode::Tako)
            .unwrap();
        get_adapter(AppId::WorkBuddy)
            .apply_mode(&paths, AppMode::Tako)
            .unwrap();

        // 1. Out-of-range values are rejected without mutating state.
        let err_low = apply_settings_patch_for_paths(
            &paths,
            SettingsPatch {
                max_context_window: Some(Some(16_000)),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err_low.contains("32,000"));
        assert!(apply_settings_patch_for_paths(
            &paths,
            SettingsPatch {
                max_context_window: Some(Some(1_500_000)),
                ..Default::default()
            },
        )
        .is_err());
        assert_eq!(read_switch_state(&paths).max_context_window, None);

        // 2. Apply 600K via JSON SettingsPatch deserialization -> persists & syncs all 3 clients.
        let patch_600k: SettingsPatch =
            serde_json::from_str(r#"{"maxContextWindow":600000}"#).unwrap();
        let saved_600k = apply_settings_patch_for_paths(&paths, patch_600k).unwrap();
        assert_eq!(saved_600k.max_context_window, Some(600_000));

        // Partial patch omitting maxContextWindow leaves it intact.
        let partial: SettingsPatch = serde_json::from_str(r#"{"telemetryEnabled":false}"#).unwrap();
        let saved_partial = apply_settings_patch_for_paths(&paths, partial).unwrap();
        assert_eq!(saved_partial.max_context_window, Some(600_000));

        // Verify Claude settings.json modelSettings.autoCompactWindow
        let claude_json: serde_json::Value = serde_json::from_slice(
            &std::fs::read(paths.home.join(".claude").join("settings.json")).unwrap(),
        )
        .unwrap();
        let ms = claude_json["modelSettings"].as_object().unwrap();
        assert!(ms.len() <= agy_proxy::CLAUDE_MODEL_SETTINGS_KEY_CAP);
        let sol_wire = agy_proxy::encode_claude_wire_model_id("gpt-6.2-sol");
        let neon_wire = agy_proxy::encode_claude_wire_model_id("gemini-4-neon");
        assert_eq!(ms["claude-opus-5-5"]["autoCompactWindow"].as_u64(), Some(600_000));
        assert_eq!(ms["claude-haiku-4-5"]["autoCompactWindow"].as_u64(), Some(200_000));
        assert_eq!(ms[&sol_wire]["autoCompactWindow"].as_u64(), Some(600_000));
        assert_eq!(ms[&neon_wire]["autoCompactWindow"].as_u64(), Some(400_000));

        // Verify Codex managed catalog context_window
        let codex_managed: serde_json::Value = serde_json::from_slice(
            &std::fs::read(adapters::codex::CodexAdapter::managed_catalog_path(&paths)).unwrap(),
        )
        .unwrap();
        let codex_map: std::collections::HashMap<&str, u64> = codex_managed["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| Some((m["slug"].as_str()?, m["context_window"].as_u64()?)))
            .collect();
        assert_eq!(codex_map.get("claude-opus-5-5"), Some(&600_000));
        assert_eq!(codex_map.get("gpt-6.2-sol"), Some(&600_000));
        assert_eq!(codex_map.get("claude-haiku-4-5"), Some(&200_000));
        assert_eq!(codex_map.get("gemini-4-neon"), Some(&400_000));

        // Verify WorkBuddy models.json maxInputTokens
        let wb_models: serde_json::Value = serde_json::from_slice(
            &std::fs::read(paths.workbuddy_dir.join("models.json")).unwrap(),
        )
        .unwrap();
        let wb_map: std::collections::HashMap<&str, u64> = wb_models["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| Some((m["id"].as_str()?, m["maxInputTokens"].as_u64()?)))
            .collect();
        assert_eq!(wb_map.get("claude-opus-5-5"), Some(&600_000));
        assert_eq!(wb_map.get("claude-haiku-4-5"), Some(&200_000));
        assert_eq!(wb_map.get("gemini-4-neon"), Some(&400_000));

        // 3. Apply 1M -> unlocks 1M on 1M models (Claude strips autoCompactWindow cap) while keeping Gemini 4 at 400K and Haiku at 200K.
        let patch_1m: SettingsPatch =
            serde_json::from_str(r#"{"maxContextWindow":1000000}"#).unwrap();
        apply_settings_patch_for_paths(&paths, patch_1m).unwrap();
        let claude_1m: serde_json::Value = serde_json::from_slice(
            &std::fs::read(paths.home.join(".claude").join("settings.json")).unwrap(),
        )
        .unwrap();
        let ms_1m = claude_1m["modelSettings"].as_object().unwrap();
        assert!(ms_1m.get("claude-opus-5-5").is_none());
        assert!(ms_1m.get(&sol_wire).is_none());
        assert_eq!(ms_1m["claude-haiku-4-5"]["autoCompactWindow"].as_u64(), Some(200_000));
        assert_eq!(ms_1m[&neon_wire]["autoCompactWindow"].as_u64(), Some(400_000));

        // Also test Codex Fusion catalog sync when in Fusion mode.
        get_adapter(AppId::Codex)
            .apply_mode(&paths, AppMode::Fusion)
            .unwrap();
        let patch_64k: SettingsPatch =
            serde_json::from_str(r#"{"maxContextWindow":64000}"#).unwrap();
        apply_settings_patch_for_paths(&paths, patch_64k).unwrap();

        // Claude clamps <100K to Claude Code's safe 100K floor instead of dropping the cap.
        let claude_64k: serde_json::Value = serde_json::from_slice(
            &std::fs::read(paths.home.join(".claude").join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            claude_64k["modelSettings"]["claude-opus-5-5"]["autoCompactWindow"].as_u64(),
            Some(100_000)
        );
        // Codex Fusion catalog gets 64_000 on tako-* rows.
        let codex_fusion: serde_json::Value = serde_json::from_slice(
            &std::fs::read(adapters::codex::CodexAdapter::fusion_catalog_path(&paths)).unwrap(),
        )
        .unwrap();
        let fusion_sol = codex_fusion["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["slug"].as_str() == Some("tako-gpt-6.2-sol"))
            .unwrap();
        assert_eq!(fusion_sol["context_window"].as_u64(), Some(64_000));

        // 4. Reset to Auto (null) via JSON -> reverts back to 400K defaults cleanly.
        let patch_auto: SettingsPatch =
            serde_json::from_str(r#"{"maxContextWindow":null}"#).unwrap();
        let saved_auto = apply_settings_patch_for_paths(&paths, patch_auto).unwrap();
        assert_eq!(saved_auto.max_context_window, None);
        let claude_auto: serde_json::Value = serde_json::from_slice(
            &std::fs::read(paths.home.join(".claude").join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            claude_auto["modelSettings"]["claude-opus-5-5"]["autoCompactWindow"].as_u64(),
            Some(400_000)
        );

        let check_clients = |expected: u64, fusion: bool| {
            let read = |path| -> serde_json::Value {
                serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
            };
            let claude = read(paths.home.join(".claude").join("settings.json"));
            let settings = &claude["modelSettings"];
            assert!(settings.as_object().unwrap().len() <= agy_proxy::CLAUDE_MODEL_SETTINGS_KEY_CAP);
            assert_eq!(settings["claude-opus-5-5"]["autoCompactWindow"], expected);
            let (path, slug) = if fusion {
                (adapters::codex::CodexAdapter::fusion_catalog_path(&paths), "tako-claude-opus-5-5")
            } else {
                (adapters::codex::CodexAdapter::managed_catalog_path(&paths), "claude-opus-5-5")
            };
            let codex = read(path);
            let row = codex["models"].as_array().unwrap().iter().find(|row| row["slug"] == slug).unwrap();
            assert_eq!(row["context_window"], expected);
            let buddy = read(paths.workbuddy_dir.join("models.json"));
            let row = buddy["models"].as_array().unwrap().iter().find(|row| row["id"] == "claude-opus-5-5").unwrap();
            assert_eq!(row["maxInputTokens"], expected);
        };
        let patch = |input| apply_settings_patch_for_paths(&paths, serde_json::from_value(input).unwrap());
        patch(serde_json::json!({"seriesOverrides":{"claude":600000}})).unwrap();
        check_clients(600_000, true);
        patch(serde_json::json!({"modelOverrides":{"claude-opus-5-5":128000}})).unwrap();
        check_clients(128_000, true);
        assert!(patch(serde_json::json!({"modelOverrides":{"claude-haiku-4-5":400000}})).is_err());
        check_clients(128_000, true);
        get_adapter(AppId::Codex).apply_mode(&paths, AppMode::Tako).unwrap();
        patch(serde_json::json!({"modelOverrides":{}})).unwrap();
        check_clients(600_000, false);
        patch(serde_json::json!({"seriesOverrides":{}})).unwrap();
        check_clients(400_000, false);
    }

    #[test]
    fn save_settings_persists_codex_default_pure_view_and_syncs_config() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        std::fs::create_dir_all(&paths.codex_dir).unwrap();
        std::fs::write(
            paths.codex_dir.join("config.toml"),
            "# keep comment\n[desktop]\nreviewDelivery = \"inline\"\nconversationDetailMode = \"STEPS_PROSE\"\n",
        )
        .unwrap();

        assert!(!read_switch_state(&paths).codex_default_pure_view);

        // Toggle ON via camelCase JSON SettingsPatch
        let patch_on: SettingsPatch =
            serde_json::from_str(r#"{"codexDefaultPureView":true}"#).unwrap();
        let saved_on = apply_settings_patch_for_paths(&paths, patch_on).unwrap();
        assert!(saved_on.codex_default_pure_view);
        assert!(read_switch_state(&paths).codex_default_pure_view);

        let raw_on = std::fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(raw_on.contains("# keep comment"));
        assert!(raw_on.contains("conversationDetailMode = \"STEPS_COMMANDS\""));
        assert!(raw_on.contains("reviewDelivery = \"inline\""));

        // Partial patch omitting codexDefaultPureView must not clobber it
        let partial: SettingsPatch =
            serde_json::from_str(r#"{"telemetryEnabled":false}"#).unwrap();
        let saved_partial = apply_settings_patch_for_paths(&paths, partial).unwrap();
        assert!(saved_partial.codex_default_pure_view);

        // Toggle OFF restores previous conversationDetailMode losslessly
        let patch_off: SettingsPatch =
            serde_json::from_str(r#"{"codexDefaultPureView":false}"#).unwrap();
        let saved_off = apply_settings_patch_for_paths(&paths, patch_off).unwrap();
        assert!(!saved_off.codex_default_pure_view);
        assert!(!read_switch_state(&paths).codex_default_pure_view);

        let raw_off = std::fs::read_to_string(paths.codex_dir.join("config.toml")).unwrap();
        assert!(raw_off.contains("# keep comment"));
        assert!(raw_off.contains("conversationDetailMode = \"STEPS_PROSE\""));
        assert!(raw_off.contains("reviewDelivery = \"inline\""));
    }

    #[test]
    fn context_settings_report_partial_failures_and_recover_on_same_value_retry() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        config::save_switch_auth(&paths, Some("test-partial-key"), None, None).unwrap();
        let mut st = read_switch_state(&paths);
        st.ui_mode = config::UiMode::Developer;
        st.model_filters.claude.mode = config::ModelFilterMode::All;
        st.model_filters.codex.mode = config::ModelFilterMode::All;
        st.model_filters.workbuddy.mode = config::ModelFilterMode::All;
        save_switch_state(&paths, &st).unwrap();

        let base_url = st.normalized_base_url();
        let cred_tag = config::catalog_cred_tag_for_main_key(&paths).unwrap();
        let catalog = serde_json::json!({
            "schema_version": 2,
            "models": [
                {
                    "id": "claude-opus-5-5",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "max_context_window": 1_000_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                }
            ]
        });
        config::write_persisted_catalog_bucket(&paths, &base_url, &cred_tag, None, catalog.clone())
            .unwrap();
        let wb_cache = serde_json::json!([
            {
                "id": "claude-opus-5-5",
                "displayName": "Claude Opus 5.5",
                "contextWindow": 400_000,
                "maxContextWindow": 1_000_000,
                "supportsImages": true,
                "supportsReasoning": true,
                "effortLevels": ["high"]
            }
        ]);
        std::fs::write(
            paths.switch_dir().join("workbuddy-catalog.json"),
            serde_json::to_vec(&wb_cache).unwrap(),
        )
        .unwrap();

        get_adapter(AppId::Claude).apply_mode(&paths, AppMode::Tako).unwrap();
        get_adapter(AppId::Codex).apply_mode(&paths, AppMode::Tako).unwrap();
        get_adapter(AppId::WorkBuddy).apply_mode(&paths, AppMode::Tako).unwrap();

        // 1. Simulate missing persisted catalog (Codex failure) AND unwritable Claude settings path
        // while WorkBuddy stays healthy and succeeds.
        std::fs::remove_file(paths.catalog_cache_path()).unwrap();
        let claude_settings_path = paths.home.join(".claude").join("settings.json");
        std::fs::remove_file(&claude_settings_path).unwrap();
        std::fs::create_dir_all(&claude_settings_path).unwrap();

        let patch_600k: SettingsPatch =
            serde_json::from_str(r#"{"maxContextWindow":600000}"#).unwrap();
        let partial = apply_settings_patch_for_paths(&paths, patch_600k).unwrap();
        assert_eq!(partial.max_context_window, Some(600_000));
        let sync = partial.context_sync.as_ref().expect("context_sync report");
        assert!(!sync.codex_updated);
        assert!(sync.failures.contains_key("codex"), "missing codex failure: {:?}", sync.failures);
        assert!(sync.failures.contains_key("claude"), "missing claude failure: {:?}", sync.failures);
        assert!(!sync.failures.contains_key("workbuddy"), "workbuddy should still succeed: {:?}", sync.failures);

        // WorkBuddy still got synced even though Claude and Codex failed.
        let wb_models_path = paths.workbuddy_dir.join("models.json");
        let wb_models: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&wb_models_path).unwrap()).unwrap();
        assert_eq!(wb_models["models"][0]["maxInputTokens"].as_u64(), Some(600_000));

        // 2. Restore Claude & Codex, block WorkBuddy write (mcp.json replaced by dir while models.json
        // still marks Tako mode), and retry with the EXACT SAME value.
        std::fs::remove_dir(&claude_settings_path).unwrap();
        config::write_persisted_catalog_bucket(&paths, &base_url, &cred_tag, None, catalog)
            .unwrap();
        let wb_mcp_path = paths.workbuddy_dir.join("mcp.json");
        if wb_mcp_path.exists() {
            std::fs::remove_file(&wb_mcp_path).unwrap();
        }
        std::fs::create_dir_all(&wb_mcp_path).unwrap();

        let mid_retry: SettingsPatch =
            serde_json::from_str(r#"{"maxContextWindow":600000}"#).unwrap();
        let mid_result = apply_settings_patch_for_paths(&paths, mid_retry).unwrap();
        let mid_sync = mid_result.context_sync.as_ref().expect("mid retry report");
        assert!(mid_sync.codex_updated);
        assert!(mid_sync.failures.contains_key("workbuddy"), "missing workbuddy failure: {:?}", mid_sync.failures);
        assert!(!mid_sync.failures.contains_key("claude"));
        assert!(!mid_sync.failures.contains_key("codex"));

        // 3. Unblock WorkBuddy and retry with the EXACT SAME value -> all three succeed cleanly.
        std::fs::remove_dir(&wb_mcp_path).unwrap();
        let final_retry: SettingsPatch =
            serde_json::from_str(r#"{"maxContextWindow":600000}"#).unwrap();
        let recovered = apply_settings_patch_for_paths(&paths, final_retry).unwrap();
        let recovered_sync = recovered.context_sync.as_ref().expect("final retry report");
        assert!(recovered_sync.failures.is_empty(), "unexpected failures: {:?}", recovered_sync.failures);
        assert!(recovered_sync.codex_updated);

        let claude_json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&claude_settings_path).unwrap()).unwrap();
        assert_eq!(
            claude_json["modelSettings"]["claude-opus-5-5"]["autoCompactWindow"].as_u64(),
            Some(600_000)
        );
        let codex_managed: serde_json::Value = serde_json::from_slice(
            &std::fs::read(adapters::codex::CodexAdapter::managed_catalog_path(&paths)).unwrap(),
        )
        .unwrap();
        let opus_row = codex_managed["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["slug"].as_str() == Some("claude-opus-5-5"))
            .unwrap();
        assert_eq!(opus_row["context_window"].as_u64(), Some(600_000));
    }

    #[test]
    fn tray_refresh_gate_coalesces_requests_upgrades_rebuild_and_blocks_reentrancy() {
        let gate = TrayRefreshGate::new();

        // First request schedules a main-thread drain; subsequent requests before drain coalesce
        // and upgrade rebuild_menu from false -> true.
        assert!(gate.request(false));
        assert!(!gate.request(true));
        assert!(!gate.request(false));
        assert_eq!(gate.try_begin(), Some(true));

        // Nested reentrant entry while executing is rejected, and a concurrent request
        // marks the gate dirty so `finish()` schedules exactly one follow-up drain.
        assert_eq!(gate.try_begin(), None);
        assert!(!gate.request(false));
        assert!(gate.finish());

        // Follow-up drain executes with rebuild_menu=false and completes cleanly.
        assert_eq!(gate.try_begin(), Some(false));
        assert!(!gate.finish());

        // Schedule failure releases the slot so the next request can re-enqueue.
        assert!(gate.request(true));
        gate.on_schedule_failed();
        assert!(gate.request(false));
        assert_eq!(gate.try_begin(), Some(true));
        assert!(!gate.finish());
    }

    #[test]
    fn switch_failure_classification_and_telemetry_separate_root_causes() {
        let diag = agy_proxy::GatewayFailureDiagnosis {
            reason: "port_occupied",
            detail: "bind 127.0.0.1:18419 AddrInUse".to_string(),
        };
        assert_eq!(
            classify_switch_failure_reason(
                "Tako 本地网关未就绪：18419 端口被其他程序占用",
                Some(&diag),
            ),
            "gateway_not_ready"
        );
        assert_eq!(
            classify_switch_failure_reason(
                "请先彻底退出 Codex（⌘Q / 关闭所有窗口）再切换模式，避免写到一半被客户端改回去",
                Some(&diag),
            ),
            "app_running_guard"
        );
        assert_eq!(
            classify_switch_failure_reason(
                "解析 /Users/u/.codex/config.toml 失败: expected '='",
                None,
            ),
            "config_error"
        );
        assert_eq!(
            classify_switch_failure_reason("userSettings 必须为 JSON object", None),
            "config_error"
        );
        assert_eq!(
            classify_switch_failure_reason(
                "写入临时文件 C:\\Users\\u\\.codex\\config.toml.tmp 失败: 拒绝访问。 (os error 5)",
                None,
            ),
            "io_error"
        );
        assert_eq!(
            classify_switch_failure_reason(
                "请先登录 Tako 账号或填入 Key，再切换到全 Tako 模式",
                None,
            ),
            "other"
        );

        assert!(!should_report_switch_failure_error("app_running_guard"));
        for reported in ["gateway_not_ready", "config_error", "io_error", "other"] {
            assert!(should_report_switch_failure_error(reported));
        }
        assert_eq!(
            format_switch_failure_location(AppId::Codex, "gateway_not_ready"),
            "switch:codex:gateway_not_ready"
        );

        let (props, ctx) = build_switch_failure_telemetry(
            AppId::Codex,
            "tako",
            true,
            "gateway_not_ready",
            Some(&diag),
        );
        assert_eq!(props["mode"], serde_json::json!("tako"));
        assert_eq!(props["auto_restart"], serde_json::json!(true));
        assert_eq!(props["reason"], serde_json::json!("gateway_not_ready"));
        assert_eq!(
            props["gateway_failure_reason"],
            serde_json::json!("port_occupied")
        );
        assert_eq!(
            props["gateway_failure_detail"],
            serde_json::json!("bind 127.0.0.1:18419 AddrInUse")
        );
        assert_eq!(
            props["gateway_port"],
            serde_json::json!(agy_proxy::LOCAL_GATEWAY_PORT)
        );
        assert_eq!(ctx["app_id"], serde_json::json!("codex"));
        assert_eq!(ctx["reason"], serde_json::json!("gateway_not_ready"));
        assert_eq!(
            ctx["gateway_failure_reason"],
            serde_json::json!("port_occupied")
        );
        assert_eq!(
            ctx["gateway_failure_detail"],
            serde_json::json!("bind 127.0.0.1:18419 AddrInUse")
        );
        assert_eq!(
            ctx["gateway_port"],
            serde_json::json!(agy_proxy::LOCAL_GATEWAY_PORT)
        );

        let (plain_props, plain_ctx) = build_switch_failure_telemetry(
            AppId::Codex,
            "official",
            false,
            "app_running_guard",
            None,
        );
        assert_eq!(plain_props["reason"], serde_json::json!("app_running_guard"));
        assert_eq!(plain_ctx["reason"], serde_json::json!("app_running_guard"));
        assert!(plain_props.get("gateway_failure_reason").is_none());
        assert!(plain_ctx.get("gateway_failure_reason").is_none());
    }

    #[test]
    fn codex_mode_switch_quits_running_app_before_applying_when_auto_restart_enabled() {
        assert!(should_quit_before_mode_switch(AppId::Codex, true, false));
        assert!(!should_quit_before_mode_switch(AppId::Codex, false, false));
        assert!(!should_quit_before_mode_switch(AppId::Codex, true, true));
        assert!(!should_quit_before_mode_switch(AppId::Claude, true, false));

        // 1. Running Codex + auto_restart=true -> quits, polls until stopped, then switches,
        // and reports was_running_before_switch=true so caller relaunches it.
        let polls_remaining = std::cell::Cell::new(3usize);
        let quit_called = std::cell::Cell::new(false);
        let selected_while_stopped = std::cell::Cell::new(false);
        let was_running = prepare_mode_switch_with_quit(
            true,
            5,
            std::time::Duration::ZERO,
            || {
                if !quit_called.get() {
                    true
                } else if polls_remaining.get() > 0 {
                    polls_remaining.set(polls_remaining.get() - 1);
                    true
                } else {
                    false
                }
            },
            || {
                quit_called.set(true);
                Ok(())
            },
            || {
                selected_while_stopped.set(polls_remaining.get() == 0);
                Ok(())
            },
        )
        .unwrap();
        assert!(quit_called.get());
        assert!(selected_while_stopped.get());
        assert!(was_running);

        // 2. Stopped Codex + auto_restart=true -> skips quit, returns was_running=false.
        let mut quit_called_2 = false;
        let was_running_2 = prepare_mode_switch_with_quit(
            true,
            5,
            std::time::Duration::ZERO,
            || false,
            || {
                quit_called_2 = true;
                Ok(())
            },
            || Ok(()),
        )
        .unwrap();
        assert!(!quit_called_2);
        assert!(!was_running_2);

        // 3. Running Codex + auto_restart=false -> does not quit, surfaces guard error.
        let mut quit_called_3 = false;
        let err = prepare_mode_switch_with_quit(
            false,
            5,
            std::time::Duration::ZERO,
            || true,
            || {
                quit_called_3 = true;
                Ok(())
            },
            || Err("请先彻底退出 Codex（⌘Q / 关闭所有窗口）再切换模式".to_string()),
        )
        .unwrap_err();
        assert!(!quit_called_3);
        assert_eq!(classify_switch_failure_reason(&err, None), "app_running_guard");
    }

    #[test]
    fn tauri_config_embeds_webview2_bootstrapper_on_windows() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(
            conf["bundle"]["windows"]["webviewInstallMode"]["type"],
            serde_json::json!("embedBootstrapper")
        );
    }

    #[test]
    fn auto_sync_dedupe_suppresses_identical_failure_and_preserves_state_on_busy_round() {
        let error_evt = UiPatchProgressEvent {
            scope: "auto".into(),
            action: "patch".into(),
            stage: "error".into(),
            percent: 100,
            message: "自动更新汉化未完成：Claude Desktop：备份校验失败".into(),
            current_app: Some(AppId::Claude),
        };
        let start_evt = UiPatchProgressEvent {
            scope: "auto".into(),
            action: "patch".into(),
            stage: "patching".into(),
            percent: 18,
            message: "检测到汉化版本更新，正在自动为 Claude Desktop 汉化中...".into(),
            current_app: Some(AppId::Claude),
        };
        let mut report = AutoUiSyncReport::default();
        report
            .failed
            .push((AppId::Claude, "备份校验失败".into()));

        // First failure round: deliver start + terminal error.
        let (stored, emit) = auto_sync_should_emit_progress(
            None,
            &[start_evt.clone(), error_evt.clone()],
            &report,
        );
        assert!(emit);
        assert_eq!(stored.as_deref(), Some(error_evt.message.as_str()));

        // Identical failure round: suppress the whole round (including the 18% start event).
        let (stored2, emit2) = auto_sync_should_emit_progress(
            stored.as_deref(),
            &[start_evt.clone(), error_evt.clone()],
            &report,
        );
        assert!(!emit2, "identical failure must not reopen the progress card");
        assert_eq!(stored2, stored);

        // Busy / no-attempt round (lock held or nothing pending): keep the stored signature.
        let (stored3, emit3) =
            auto_sync_should_emit_progress(stored2.as_deref(), &[], &AutoUiSyncReport::default());
        assert!(!emit3);
        assert_eq!(stored3, stored2);

        // Changed failure message: deliver again and update the stored signature.
        let changed_evt = UiPatchProgressEvent {
            message: "自动更新汉化未完成：Claude Desktop：缺少原始备份".into(),
            ..error_evt.clone()
        };
        let (stored4, emit4) = auto_sync_should_emit_progress(
            stored3.as_deref(),
            &[start_evt, changed_evt.clone()],
            &report,
        );
        assert!(emit4);
        assert_eq!(stored4.as_deref(), Some(changed_evt.message.as_str()));

        // Successful round clears the stored failure signature.
        let done_evt = UiPatchProgressEvent {
            scope: "auto".into(),
            action: "patch".into(),
            stage: "done".into(),
            percent: 100,
            message: "汉化版本已自动更新完成（Claude Desktop）".into(),
            current_app: None,
        };
        let mut ok_report = AutoUiSyncReport::default();
        ok_report.updated.push(AppId::Claude);
        let (stored5, emit5) = auto_sync_should_emit_progress(
            stored4.as_deref(),
            &[
                UiPatchProgressEvent {
                    stage: "patching".into(),
                    percent: 18,
                    ..changed_evt
                },
                done_evt,
            ],
            &ok_report,
        );
        assert!(emit5);
        assert_eq!(stored5, None);
    }

    #[test]
    fn ui_patch_lock_wait_times_out_with_readable_error_and_recovers_poison() {
        // Bounded wait: a held lock must produce a readable busy error instead of hanging.
        let guard = acquire_ui_patch_op_lock(std::time::Duration::from_secs(1))
            .expect("initial lock acquisition must succeed");
        let started = std::time::Instant::now();
        let err = acquire_ui_patch_op_lock(std::time::Duration::from_millis(150))
            .expect_err("held lock must time out");
        assert!(err.contains("另一个界面汉化"), "unexpected error: {err}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "lock wait must be bounded, elapsed {:?}",
            started.elapsed()
        );
        drop(guard);

        // A panic while holding the lock must not permanently wedge localization.
        let panicked = std::thread::spawn(|| {
            let _held = ui_patch_op_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            panic!("simulated patch panic");
        })
        .join();
        assert!(panicked.is_err());
        assert!(
            try_acquire_ui_patch_op_lock().is_some(),
            "poisoned lock must still be recoverable"
        );
        assert!(
            acquire_ui_patch_op_lock(std::time::Duration::from_millis(100)).is_ok(),
            "bounded acquire must recover a poisoned lock"
        );
    }
}
