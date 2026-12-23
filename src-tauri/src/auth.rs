use crate::config::{
    activate_saved_key, deactivate_current_auth, read_active_saved_key, read_main_api_id,
    read_main_api_key, read_switch_auth, read_switch_state, remove_saved_key_entry,
    save_switch_auth, update_saved_key_alias, update_saved_key_metadata, upsert_saved_key,
    write_atomic, AppPaths, SavedApiKey, UpsertSavedKeyInput,
};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const TAKO_QUOTA_PER_USD: f64 = 500_000.0;
pub const DESKTOP_OAUTH_CLIENT_ID: &str = "takoswitch";

pub fn quota_units_to_usd(units: i64) -> f64 {
    (units as f64) / TAKO_QUOTA_PER_USD
}

pub fn format_usd(usd: f64) -> String {
    format!("${usd:.2}")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaSummary {
    pub window_cost_limit: f64,
    pub window_used: f64,
    pub window_minutes: f64,
    pub daily_cost_limit: f64,
    pub daily_used: f64,
    pub weekly_cost_limit: f64,
    pub weekly_used: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavedKeySummary {
    pub id: String,
    pub masked_key: String,
    #[serde(default)]
    pub user_name: Option<String>,
    #[serde(default)]
    pub key_name: Option<String>,
    #[serde(default)]
    pub alias: Option<String>,
    pub display_label: String,
    #[serde(default)]
    pub auth_source: Option<String>,
    pub active: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TokenQuotaInfo {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub unlimited_quota: bool,
    #[serde(default)]
    pub remain_quota: Option<i64>,
    #[serde(default)]
    pub used_quota: i64,
    #[serde(default)]
    pub remain_usd: Option<f64>,
    #[serde(default)]
    pub used_usd: f64,
    #[serde(default)]
    pub expired_time: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountStatus {
    pub logged_in: bool,
    pub base_url: String,
    pub masked_key: Option<String>,
    pub user_name: Option<String>,
    #[serde(default)]
    pub key_name: Option<String>,
    #[serde(default)]
    pub active_key_id: Option<String>,
    #[serde(default)]
    pub active_key_alias: Option<String>,
    #[serde(default)]
    pub display_label: Option<String>,
    #[serde(default)]
    pub saved_keys: Vec<SavedKeySummary>,
    pub plan_name: Option<String>,
    pub wallet_remain: Option<i64>,
    pub wallet_used: Option<i64>,
    #[serde(default)]
    pub wallet_remain_usd: Option<f64>,
    #[serde(default)]
    pub wallet_used_usd: Option<f64>,
    pub quota: Option<QuotaSummary>,
    #[serde(default)]
    pub growth_supported: bool,
    #[serde(default)]
    pub account_mode: Option<String>,
    #[serde(default)]
    pub usage_scope: Option<String>,
    #[serde(default = "default_true")]
    pub referral_enabled: bool,
    #[serde(default)]
    pub token_quota: Option<TokenQuotaInfo>,
    pub error: Option<String>,
}

impl AccountStatus {
    pub fn is_enterprise_mode(&self) -> bool {
        self.logged_in
            && (self
                .account_mode
                .as_deref()
                .map(|s| s.eq_ignore_ascii_case("enterprise"))
                .unwrap_or(false)
                || !self.referral_enabled)
    }

    pub fn is_token_unlimited(&self) -> bool {
        self.token_quota
            .as_ref()
            .map(|t| t.unlimited_quota)
            .unwrap_or(false)
    }
}

pub fn format_key_display_label(
    user_name: Option<&str>,
    key_name: Option<&str>,
    masked_key: &str,
) -> String {
    let user = user_name.map(str::trim).filter(|s| !s.is_empty());
    let key = key_name.map(str::trim).filter(|s| !s.is_empty());
    match (user, key) {
        (Some(u), Some(k)) => format!("{u} - {k}"),
        (Some(u), None) => format!("{u} - {masked_key}"),
        (None, Some(k)) => k.to_string(),
        (None, None) => masked_key.to_string(),
    }
}

pub fn summarize_saved_key(entry: &SavedApiKey, active_key_id: Option<&str>) -> SavedKeySummary {
    let masked = mask_api_key(&entry.api_key);
    let display_label = format_key_display_label(
        entry.user_name.as_deref(),
        entry.key_name.as_deref(),
        &masked,
    );
    SavedKeySummary {
        id: entry.id.clone(),
        masked_key: masked,
        user_name: entry.user_name.clone(),
        key_name: entry.key_name.clone(),
        alias: entry.alias.clone(),
        display_label,
        auth_source: entry.auth_source.clone(),
        active: active_key_id == Some(entry.id.as_str()),
    }
}

pub fn list_saved_key_summaries(paths: &AppPaths) -> Vec<SavedKeySummary> {
    let auth = read_switch_auth(paths);
    let active_id = auth.active_key_id.as_deref();
    auth.saved_keys
        .iter()
        .map(|entry| summarize_saved_key(entry, active_id))
        .collect()
}

pub fn build_local_account_status(
    paths: &AppPaths,
    cached: Option<AccountStatus>,
) -> AccountStatus {
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    let auth = read_switch_auth(paths);
    let active_id = auth.active_key_id.clone();
    let saved_keys: Vec<SavedKeySummary> = auth
        .saved_keys
        .iter()
        .map(|entry| summarize_saved_key(entry, active_id.as_deref()))
        .collect();

    let Some(key) = auth.api_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return AccountStatus {
            logged_in: false,
            base_url,
            masked_key: None,
            user_name: None,
            key_name: None,
            active_key_id: None,
            active_key_alias: None,
            display_label: None,
            saved_keys,
            plan_name: None,
            wallet_remain: None,
            wallet_used: None,
            wallet_remain_usd: None,
            wallet_used_usd: None,
            quota: None,
            growth_supported: false,
            account_mode: None,
            usage_scope: None,
            referral_enabled: true,
            token_quota: None,
            error: None,
        };
    };

    let masked = mask_api_key(key);
    let active_entry = active_id
        .as_deref()
        .and_then(|id| auth.saved_keys.iter().find(|k| k.id == id));
    let matching_cache = cached.filter(|c| {
        c.logged_in
            && c.masked_key.as_deref() == Some(masked.as_str())
            && (c.active_key_id.is_none() || c.active_key_id == active_id)
    });

    if let Some(c) = matching_cache {
        let is_ent = c.is_enterprise_mode();
        let is_ent_unlimited = is_ent && c.is_token_unlimited();
        let user_name = c
            .user_name
            .or_else(|| active_entry.and_then(|e| e.user_name.clone()));
        let key_name = c
            .key_name
            .or_else(|| active_entry.and_then(|e| e.key_name.clone()));
        let active_key_alias = active_entry
            .and_then(|e| e.alias.clone())
            .or(c.active_key_alias);
        let display_label = Some(format_key_display_label(
            user_name.as_deref(),
            key_name.as_deref(),
            &masked,
        ));
        AccountStatus {
            logged_in: true,
            base_url,
            masked_key: Some(masked),
            user_name,
            key_name,
            active_key_id: active_id,
            active_key_alias,
            display_label,
            saved_keys,
            plan_name: if is_ent { None } else { c.plan_name },
            wallet_remain: if is_ent_unlimited {
                None
            } else {
                c.wallet_remain
            },
            wallet_used: c.wallet_used,
            wallet_remain_usd: if is_ent_unlimited {
                None
            } else {
                c.wallet_remain_usd
                    .or_else(|| c.wallet_remain.map(quota_units_to_usd))
            },
            wallet_used_usd: c
                .wallet_used_usd
                .or_else(|| c.wallet_used.map(quota_units_to_usd)),
            quota: if is_ent { None } else { c.quota },
            growth_supported: c.growth_supported,
            account_mode: c.account_mode,
            usage_scope: c.usage_scope,
            referral_enabled: c.referral_enabled,
            token_quota: c.token_quota,
            error: c.error,
        }
    } else {
        let user_name = active_entry.and_then(|e| e.user_name.clone());
        let key_name = active_entry.and_then(|e| e.key_name.clone());
        let active_key_alias = active_entry.and_then(|e| e.alias.clone());
        let display_label = Some(format_key_display_label(
            user_name.as_deref(),
            key_name.as_deref(),
            &masked,
        ));
        AccountStatus {
            logged_in: true,
            base_url,
            masked_key: Some(masked),
            user_name,
            key_name,
            active_key_id: active_id,
            active_key_alias,
            display_label,
            saved_keys,
            plan_name: None,
            wallet_remain: None,
            wallet_used: None,
            wallet_remain_usd: None,
            wallet_used_usd: None,
            quota: None,
            growth_supported: false,
            account_mode: None,
            usage_scope: None,
            referral_enabled: true,
            token_quota: None,
            error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BalanceCache {
    pub cached_at_unix: u64,
    pub status: AccountStatus,
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn read_balance_cache(paths: &AppPaths) -> Option<BalanceCache> {
    let raw = std::fs::read_to_string(paths.balance_cache_path()).ok()?;
    serde_json::from_str::<BalanceCache>(&raw).ok()
}

pub fn write_balance_cache(paths: &AppPaths, status: &AccountStatus) {
    let cache = BalanceCache {
        cached_at_unix: unix_now_secs(),
        status: status.clone(),
    };
    if let Ok(bytes) = serde_json::to_vec_pretty(&cache) {
        let _ = write_atomic(&paths.balance_cache_path(), &bytes, true);
    }
}

pub fn clear_balance_cache(paths: &AppPaths) {
    let p = paths.balance_cache_path();
    if p.exists() {
        let _ = std::fs::remove_file(p);
    }
}

fn calc_pct(used: f64, limit: f64) -> u64 {
    if limit <= 0.0 || used <= 0.0 {
        return 0;
    }
    ((used / limit) * 100.0).round().clamp(0.0, 100.0) as u64
}

pub fn format_status_line_text(status: &AccountStatus, session_cost_usd: Option<f64>) -> String {
    if !status.logged_in {
        return "Tako · 未登录".to_string();
    }
    let mut parts = Vec::new();
    if status.is_enterprise_mode() {
        parts.push("Tako 企业".to_string());
        if status.is_token_unlimited() {
            parts.push("无限额".to_string());
            if let Some(used) = status
                .wallet_used_usd
                .or_else(|| status.token_quota.as_ref().map(|t| t.used_usd))
            {
                parts.push(format!("已用 {}", format_usd(used)));
            }
        } else if let Some(rem) = status.wallet_remain_usd {
            parts.push(format!("额度余 {}", format_usd(rem)));
        }
        if let Some(cost) = session_cost_usd.filter(|c| *c > 0.0001) {
            parts.push(format!("本次 {}", format_usd(cost)));
        }
        return parts.join(" · ");
    }

    let label = status
        .plan_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Tako");
    parts.push(label.to_string());

    if let Some(rem) = status.wallet_remain_usd {
        parts.push(format!("余额 {}", format_usd(rem)));
    }
    if let Some(cost) = session_cost_usd.filter(|c| *c > 0.0001) {
        parts.push(format!("本次 {}", format_usd(cost)));
    }
    if let Some(q) = &status.quota {
        if q.window_cost_limit > 0.0 || q.weekly_cost_limit > 0.0 {
            let p5h = calc_pct(q.window_used, q.window_cost_limit);
            let p7d = calc_pct(q.weekly_used, q.weekly_cost_limit);
            parts.push(format!("5h {p5h}% / 7d {p7d}%"));
        }
    }
    parts.join(" · ")
}

pub async fn render_status_line(paths: &AppPaths, stdin_json: Option<&str>) -> String {
    let session_cost_usd = stdin_json
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .and_then(|v| v.pointer("/cost/total_cost_usd").and_then(|c| c.as_f64()));

    if read_main_api_key(paths).is_none() {
        return "Tako · 未登录".to_string();
    }

    let cached = read_balance_cache(paths);
    if let Some(ref c) = cached {
        if unix_now_secs().saturating_sub(c.cached_at_unix) <= 30 {
            return format_status_line_text(&c.status, session_cost_usd);
        }
    }

    match tokio::time::timeout(Duration::from_secs(4), fetch_account_status(paths)).await {
        Ok(live) if live.logged_in && live.error.is_none() => {
            format_status_line_text(&live, session_cost_usd)
        }
        Ok(live) => match cached {
            Some(c) if c.status.wallet_remain_usd.is_some() || c.status.is_enterprise_mode() => {
                format_status_line_text(&c.status, session_cost_usd)
            }
            _ => format_status_line_text(&live, session_cost_usd),
        },
        Err(_) => match cached {
            Some(c) => format_status_line_text(&c.status, session_cost_usd),
            None => "Tako · 查询超时".to_string(),
        },
    }
}

pub fn mask_api_key(key: &str) -> String {
    let trimmed = key.trim();
    if trimmed.len() <= 10 {
        return "cr_***".to_string();
    }
    let head: String = trimmed.chars().take(7).collect();
    let tail: String = trimmed
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head}…{tail}")
}

pub(crate) fn build_http_client(bypass_system_proxy: bool) -> Result<Client, String> {
    crate::config::apply_proxy_policy(
        Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent(format!("TakoSwitch/{}", env!("CARGO_PKG_VERSION"))),
        bypass_system_proxy,
    )
    .build()
    .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))
}

async fn build_http_client_for_state(
    paths: &AppPaths,
    state: &crate::config::SwitchState,
) -> Result<Client, String> {
    let bypass = crate::network::resolve_bypass_for_state(paths, state).await;
    build_http_client(bypass)
}

fn generate_random_url_safe(num_bytes: usize) -> String {
    let mut buf = vec![0u8; num_bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

fn pkce_s256_challenge(verifier: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(hasher.finalize())
}

fn url_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", byte));
            }
        }
    }
    out
}

fn parse_query_params(query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(percent_decode(k), percent_decode(v));
        }
    }
    map
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Marker returned by [`open_external_url`] when every launcher failed but the
/// caller still has a local listener waiting on this exact URL.
pub const OPEN_URL_MANUAL_MARKER: &str = "OPEN_URL_MANUAL:";

/// Windows child processes that only exist to hand a URL to a browser must not
/// flash a console. `win_quiet::quiet` applies `CREATE_NO_WINDOW` (`0x08000000`).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const BROWSER_APP_PATHS: &[&str] = &[
    "msedge.exe",
    "chrome.exe",
    "firefox.exe",
    "brave.exe",
    "360chrome.exe",
    "360se.exe",
    "QQBrowser.exe",
    "quark.exe",
];

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
enum BrowserLaunchStep {
    ShellExecute,
    Explorer,
    DirectBrowser { label: String, exe: String },
    PowerShell,
}

fn validate_external_http_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed != url {
        return Err("打开浏览器失败：链接为空或含首尾空白".to_string());
    }
    if trimmed.chars().any(|c| c.is_control() || c == '"' || c == '\'') {
        return Err("打开浏览器失败：链接含非法控制字符或引号".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err("打开浏览器失败：仅允许 http/https 链接".to_string());
    }
    Ok(())
}

/// Quote a URL as a PowerShell single-quoted literal. `&`, `%`, `$` and spaces
/// stay inside the quotes, so `Start-Process` cannot split `?state=a&redirect=b`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn powershell_single_quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn powershell_start_process_command(url: &str) -> String {
    format!(
        "Start-Process -FilePath {}",
        powershell_single_quoted(url)
    )
}

/// Shell association is already known broken when ShellExecuteW returns
/// `SE_ERR_NOASSOC` (31). explorer.exe and PowerShell `Start-Process` both
/// re-resolve the same https association and cannot report that failure:
/// explorer is a shell that exits after handing the URL off, so a successful
/// spawn is not evidence the page opened. Direct exe launch is the first
/// step whose spawn actually starts a browser, so it runs before those two.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn browser_launch_plan(url: &str, discovered_exes: &[(String, String)]) -> Vec<BrowserLaunchStep> {
    let mut steps = vec![BrowserLaunchStep::ShellExecute];
    for (label, exe) in discovered_exes {
        steps.push(BrowserLaunchStep::DirectBrowser {
            label: label.clone(),
            exe: exe.clone(),
        });
    }
    // Association-based fallbacks stay last and only matter when no installed
    // browser exe was found. Their spawn success is not treated as an open.
    steps.push(BrowserLaunchStep::Explorer);
    steps.push(BrowserLaunchStep::PowerShell);
    let _ = url;
    steps
}

fn redact_attempt_detail(detail: &str) -> String {
    detail
        .split_whitespace()
        .map(|part| if part.contains("://") { "url" } else { part })
        .collect::<Vec<_>>()
        .join(" ")
}

fn browser_open_failure(url: &str, attempts: &[String]) -> String {
    let detail = if attempts.is_empty() {
        "未尝试任何拉起方式".to_string()
    } else {
        attempts.join("; ")
    };
    format!(
        "打开浏览器失败（{detail}）。未能自动唤起浏览器，请复制链接后手动粘贴到 Chrome/Edge 打开完成登录 {OPEN_URL_MANUAL_MARKER}{url}"
    )
}

#[cfg(target_os = "windows")]
fn shell_execute_open(url: &str) -> isize {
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
    let target: Vec<u16> = OsStr::new(url).encode_wide().chain(Some(0)).collect();
    // SAFETY: both buffers are NUL-terminated and live for the call.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    }
}

#[cfg(target_os = "windows")]
fn spawn_hidden(program: &str, args: &[&str]) -> std::io::Result<std::process::Child> {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    crate::win_quiet::quiet(cmd).spawn()
}

#[cfg(target_os = "windows")]
fn registry_app_path(exe_name: &str) -> Option<String> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    let subkey = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe_name}");
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let root = RegKey::predef(hive);
        if let Ok(key) = root.open_subkey(&subkey) {
            if let Ok(path) = key.get_value::<String, _>("") {
                let trimmed = path.trim().trim_matches('"').to_string();
                if !trimmed.is_empty() && std::path::Path::new(&trimmed).is_file() {
                    return Some(trimmed);
                }
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn standard_browser_install_paths() -> Vec<(String, String)> {
    let program_files = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    let program_files_x86 =
        std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into());
    let local_app_data = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let candidates = [
        (
            "edge",
            format!(r"{program_files_x86}\Microsoft\Edge\Application\msedge.exe"),
        ),
        (
            "edge",
            format!(r"{program_files}\Microsoft\Edge\Application\msedge.exe"),
        ),
        (
            "chrome",
            format!(r"{program_files}\Google\Chrome\Application\chrome.exe"),
        ),
        (
            "chrome",
            format!(r"{local_app_data}\Google\Chrome\Application\chrome.exe"),
        ),
        (
            "firefox",
            format!(r"{program_files}\Mozilla Firefox\firefox.exe"),
        ),
        (
            "brave",
            format!(r"{program_files}\BraveSoftware\Brave-Browser\Application\brave.exe"),
        ),
        (
            "brave",
            format!(r"{local_app_data}\BraveSoftware\Brave-Browser\Application\brave.exe"),
        ),
        (
            "360chrome",
            format!(r"{local_app_data}\360Chrome\Chrome\Application\360chrome.exe"),
        ),
        (
            "360se",
            format!(r"{program_files}\360se6\Application\360se.exe"),
        ),
        (
            "qqbrowser",
            format!(r"{local_app_data}\Tencent\QQBrowser\QQBrowser.exe"),
        ),
        (
            "quark",
            format!(r"{local_app_data}\Quark\quark.exe"),
        ),
    ];
    candidates
        .into_iter()
        .filter(|(_, path)| !path.is_empty() && std::path::Path::new(path).is_file())
        .map(|(label, path)| (label.to_string(), path))
        .collect()
}

#[cfg(target_os = "windows")]
fn discover_installed_browsers() -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for exe_name in BROWSER_APP_PATHS {
        if let Some(path) = registry_app_path(exe_name) {
            let key = path.to_ascii_lowercase();
            if seen.insert(key) {
                let label = exe_name.trim_end_matches(".exe").to_ascii_lowercase();
                found.push((label, path));
            }
        }
    }
    for (label, path) in standard_browser_install_paths() {
        let key = path.to_ascii_lowercase();
        if seen.insert(key) {
            found.push((label, path));
        }
    }
    found
}

#[cfg(target_os = "windows")]
fn open_external_url_windows(url: &str) -> Result<(), String> {
    validate_external_http_url(url)?;
    let discovered = discover_installed_browsers();
    let mut attempts = Vec::new();
    let mut shell_association_failed = false;
    for step in browser_launch_plan(url, &discovered) {
        match step {
            BrowserLaunchStep::ShellExecute => {
                let ret = shell_execute_open(url);
                if ret > 32 {
                    return Ok(());
                }
                shell_association_failed = true;
                attempts.push(format!("ShellExecuteW={ret}"));
            }
            BrowserLaunchStep::Explorer => match spawn_hidden("explorer.exe", &[url]) {
                // After ShellExecute already reported a broken https association,
                // explorer.exe forwards through that same association and exits.
                // A live child is not proof the page opened, so keep walking.
                // Without that failure, a still-running explorer is the opener.
                Ok(mut child) if shell_association_failed => match child.try_wait() {
                    Ok(Some(status)) if !status.success() => {
                        attempts.push(format!("explorer={status}"));
                    }
                    Ok(Some(_)) => attempts.push("explorer=exited-without-open".into()),
                    Ok(None) => {
                        let _ = child.kill();
                        attempts.push("explorer=spawned-shell-not-browser".into());
                    }
                    Err(e) => {
                        attempts.push(format!("explorer={}", redact_attempt_detail(&e.to_string())))
                    }
                },
                Ok(_) => return Ok(()),
                Err(e) => attempts.push(format!("explorer={}", redact_attempt_detail(&e.to_string()))),
            },
            BrowserLaunchStep::DirectBrowser { label, exe } => {
                match spawn_hidden(&exe, &[url]) {
                    Ok(_) => return Ok(()),
                    Err(e) => attempts.push(format!(
                        "{label}={}",
                        redact_attempt_detail(&e.to_string())
                    )),
                }
            }
            BrowserLaunchStep::PowerShell => {
                let ps_cmd = powershell_start_process_command(url);
                match spawn_hidden(
                    "powershell.exe",
                    &[
                        "-NoProfile",
                        "-NonInteractive",
                        "-WindowStyle",
                        "Hidden",
                        "-Command",
                        &ps_cmd,
                    ],
                ) {
                    Ok(child) => {
                        let mut child = child;
                        match child.wait() {
                            // Once ShellExecute already reported a broken https
                            // association, Start-Process uses that same
                            // association and exit 0 only means the shell
                            // returned. Do not treat it as an opened page.
                            Ok(status) if status.success() && shell_association_failed => {
                                attempts.push("PowerShell=exit-0-association-unverified".into());
                            }
                            Ok(status) if status.success() => return Ok(()),
                            Ok(status) => attempts.push(format!(
                                "PowerShell={}",
                                redact_attempt_detail(&status.to_string())
                            )),
                            Err(e) => attempts.push(format!(
                                "PowerShell={}",
                                redact_attempt_detail(&e.to_string())
                            )),
                        }
                    }
                    Err(e) => attempts.push(format!(
                        "PowerShell={}",
                        redact_attempt_detail(&e.to_string())
                    )),
                }
            }
        }
    }
    Err(browser_open_failure(url, &attempts))
}

pub fn open_external_url(url: &str) -> Result<(), String> {
    validate_external_http_url(url)?;
    #[cfg(target_os = "windows")]
    {
        open_external_url_windows(url)
    }
    #[cfg(not(target_os = "windows"))]
    {
        #[cfg(target_os = "macos")]
        let status = std::process::Command::new("open").arg(url).status();
        #[cfg(not(target_os = "macos"))]
        let status = std::process::Command::new("xdg-open").arg(url).status();

        match status {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(browser_open_failure(
                url,
                &[format!("退出码: {}", redact_attempt_detail(&s.to_string()))],
            )),
            Err(e) => Err(browser_open_failure(
                url,
                &[format!("拉起失败: {}", redact_attempt_detail(&e.to_string()))],
            )),
        }
    }
}

/// Append the exact URL the user can paste, without putting secrets into the
/// human-readable prefix. Callers that already include the marker are unchanged.
pub fn attach_manual_login_url(error: &str, url: &str) -> String {
    if error.contains(OPEN_URL_MANUAL_MARKER) {
        return error.to_string();
    }
    format!("{error} {OPEN_URL_MANUAL_MARKER}{url}")
}

pub fn manual_url_from_open_error(error: &str) -> Option<&str> {
    error
        .split_once(OPEN_URL_MANUAL_MARKER)
        .map(|(_, url)| url.trim())
        .filter(|url| !url.is_empty())
}

pub fn build_oauth_authorize_url(
    base_url: &str,
    redirect_uri: &str,
    oauth_state: &str,
    code_challenge: &str,
    device_name: &str,
) -> String {
    build_oauth_authorize_url_with_invite(
        base_url,
        redirect_uri,
        oauth_state,
        code_challenge,
        device_name,
        None,
    )
}

pub fn build_oauth_authorize_url_with_invite(
    base_url: &str,
    redirect_uri: &str,
    oauth_state: &str,
    code_challenge: &str,
    device_name: &str,
    aff_code: Option<&str>,
) -> String {
    let base = base_url.trim_end_matches('/');
    let mut url = format!(
        "{base}/app/authorize?client_id={}&response_type=code&redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256&device_name={}",
        url_encode_component(DESKTOP_OAUTH_CLIENT_ID),
        url_encode_component(redirect_uri),
        url_encode_component(oauth_state),
        url_encode_component(code_challenge),
        url_encode_component(device_name),
    );
    if let Some(code) = aff_code.map(str::trim).filter(|c| !c.is_empty()) {
        url.push_str("&aff=");
        url.push_str(&url_encode_component(code));
    }
    url
}

const OAUTH_CALLBACK_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);
const OAUTH_CALLBACK_MAX_HEADER_BYTES: usize = 16 * 1024;

async fn read_http_request_head(stream: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];
    let read_res = tokio::time::timeout(OAUTH_CALLBACK_HEADER_READ_TIMEOUT, async {
        while buf.len() < OAUTH_CALLBACK_MAX_HEADER_BYTES {
            match stream.read(&mut chunk).await {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                Err(_) => return None,
            }
        }
        Some(())
    })
    .await;

    if read_res.is_err() || buf.is_empty() {
        return None;
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

async fn write_http_close_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: Option<&str>,
    body: &str,
) {
    let resp = match content_type {
        Some(ct) => format!(
            "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
        None => format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    };
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;
    let mut drain = [0u8; 64];
    let _ = tokio::time::timeout(Duration::from_millis(150), stream.read(&mut drain)).await;
}

async fn handle_oauth_callback_connection(
    mut stream: TcpStream,
    expected_state: &str,
    tx: tokio::sync::mpsc::Sender<Result<String, String>>,
) {
    let Some(req) = read_http_request_head(&mut stream).await else {
        return;
    };
    let first_line = req.lines().next().unwrap_or("");
    let path_part = first_line.split_whitespace().nth(1).unwrap_or("");
    if !path_part.starts_with("/tako/callback") {
        write_http_close_response(&mut stream, "404 Not Found", None, "").await;
        return;
    }
    let query = path_part.split_once('?').map(|(_, q)| q).unwrap_or("");
    let params = parse_query_params(query);
    if params.get("state").map(String::as_str) != Some(expected_state) {
        let html = "<!doctype html><html><head><meta charset='utf-8'><link rel='icon' href='data:,'><title>Tako Switch</title></head><body style='font-family:-apple-system,sans-serif;text-align:center;padding:48px'><h3>授权校验失败（state 不匹配）</h3><p>请回到 Tako Switch 重试。</p></body></html>";
        write_http_close_response(
            &mut stream,
            "400 Bad Request",
            Some("text/html; charset=utf-8"),
            html,
        )
        .await;
        let _ = tx
            .send(Err("OAuth 回调 state 校验失败".to_string()))
            .await;
        return;
    }
    if let Some(err) = params.get("error") {
        let html = "<!doctype html><html><head><meta charset='utf-8'><link rel='icon' href='data:,'><title>Tako Switch</title></head><body style='font-family:-apple-system,sans-serif;text-align:center;padding:48px'><h3>授权已取消或失败</h3><p>可以关闭此页面并回到 Tako Switch。</p></body></html>";
        write_http_close_response(
            &mut stream,
            "400 Bad Request",
            Some("text/html; charset=utf-8"),
            html,
        )
        .await;
        let _ = tx.send(Err(format!("浏览器授权返回错误: {err}"))).await;
        return;
    }
    if let Some(code) = params.get("code").filter(|c| !c.trim().is_empty()) {
        let html = "<!doctype html><html><head><meta charset='utf-8'><link rel='icon' href='data:,'><title>Tako 授权成功</title></head><body style='font-family:-apple-system,sans-serif;text-align:center;padding:48px'><h2>Tako 授权成功</h2><p>已同步设备凭据，可以关闭本窗口回到 Tako Switch。</p><script>window.close()</script></body></html>";
        write_http_close_response(
            &mut stream,
            "200 OK",
            Some("text/html; charset=utf-8"),
            html,
        )
        .await;
        let _ = tx.send(Ok(code.clone())).await;
        return;
    }
    let html = "<!doctype html><html><head><meta charset='utf-8'><link rel='icon' href='data:,'><title>Tako Switch</title></head><body style='font-family:-apple-system,sans-serif;text-align:center;padding:48px'><h3>回调缺少授权码</h3><p>请回到 Tako Switch 重新发起登录。</p></body></html>";
    write_http_close_response(
        &mut stream,
        "400 Bad Request",
        Some("text/html; charset=utf-8"),
        html,
    )
    .await;
}

async fn await_oauth_callback(
    listener: TcpListener,
    oauth_state: &str,
    timeout: Duration,
    manual_url: Option<&str>,
) -> Result<String, String> {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<String, String>>(4);
    let expected_state = oauth_state.to_string();
    let accept_task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let tx_conn = tx.clone();
            let expected = expected_state.clone();
            tokio::spawn(async move {
                handle_oauth_callback_connection(stream, &expected, tx_conn).await;
            });
        }
    });

    let wait_res = tokio::time::timeout(timeout, rx.recv()).await;
    accept_task.abort();

    match wait_res {
        Ok(Some(outcome)) => outcome,
        Ok(None) => Err("本地 OAuth 回调监听意外中断，请重试".to_string()),
        Err(_) => {
            let message = "等待浏览器授权超时（180s）。未能自动唤起浏览器，请复制链接后手动粘贴到 Chrome/Edge 打开完成登录，或改用手动粘贴 API Key".to_string();
            match manual_url {
                Some(url) => Err(attach_manual_login_url(&message, url)),
                None => Err(message),
            }
        }
    }
}

pub struct OAuthLoginStart {
    pub result: Result<AccountStatus, String>,
    /// Present only when the browser could not be opened. The loopback listener
    /// is still running; awaiting it exchanges the code from a pasted URL.
    pub manual_completion: Option<tokio::task::JoinHandle<Result<AccountStatus, String>>>,
}

pub async fn start_oauth_login(paths: &AppPaths) -> Result<AccountStatus, String> {
    let started = start_oauth_login_with_fallback(paths).await?;
    if let Some(manual) = started.manual_completion {
        // The command already returned the copyable URL. Completing in the
        // background lets a pasted link finish this same login attempt.
        tokio::spawn(async move {
            let _ = manual.await;
        });
    }
    started.result
}

pub async fn start_oauth_login_with_fallback(
    paths: &AppPaths,
) -> Result<OAuthLoginStart, String> {
    let state_cfg = read_switch_state(paths);
    let base_url = state_cfg.normalized_base_url();

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("绑定本地 OAuth 回调端口失败: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("读取本地监听端口失败: {e}"))?
        .port();

    let redirect_uri = format!("http://127.0.0.1:{port}/tako/callback");
    let oauth_state = generate_random_url_safe(24);
    let code_verifier = generate_random_url_safe(48);
    let code_challenge = pkce_s256_challenge(&code_verifier);
    let device_name = crate::config::build_desktop_device_name(paths);

    let install_aff = match read_install_invite_code(paths) {
        Some(code) => Some(code),
        None => {
            let hint = detect_invite_hint_for_paths(paths, true).await;
            if hint.matched && hint.auto_apply && !hint.code.is_empty() {
                Some(hint.code)
            } else {
                None
            }
        }
    };
    let auth_url = build_oauth_authorize_url_with_invite(
        &base_url,
        &redirect_uri,
        &oauth_state,
        &code_challenge,
        &device_name,
        install_aff.as_deref(),
    );

    let callback = tokio::spawn({
        let expected = oauth_state.clone();
        let manual_url = auth_url.clone();
        async move {
            await_oauth_callback(
                listener,
                &expected,
                Duration::from_secs(180),
                Some(&manual_url),
            )
            .await
        }
    });

    if let Err(err) = open_external_url(&auth_url) {
        let paths = paths.clone();
        let base_url = base_url.clone();
        let code_verifier = code_verifier.clone();
        let redirect_uri = redirect_uri.clone();
        let manual_completion = tokio::spawn(async move {
            let code = callback
                .await
                .map_err(|e| format!("本地 OAuth 回调任务失败: {e}"))??;
            exchange_desktop_token(&paths, &base_url, &code, &code_verifier, &redirect_uri).await?;
            Ok(fetch_account_status(&paths).await)
        });
        return Ok(OAuthLoginStart {
            result: Err(attach_manual_login_url(&err, &auth_url)),
            manual_completion: Some(manual_completion),
        });
    }

    let code = callback
        .await
        .map_err(|e| format!("本地 OAuth 回调任务失败: {e}"))??;

    exchange_desktop_token(paths, &base_url, &code, &code_verifier, &redirect_uri).await?;
    Ok(OAuthLoginStart {
        result: Ok(fetch_account_status(paths).await),
        manual_completion: None,
    })
}

pub async fn exchange_desktop_token(
    paths: &AppPaths,
    base_url: &str,
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
) -> Result<(), String> {
    let state = read_switch_state(paths);
    let url = format!("{base_url}/api/desktop/token");
    let token_body = serde_json::json!({
        "grant_type": "authorization_code",
        "code": code,
        "code_verifier": code_verifier,
        "redirect_uri": redirect_uri,
        "client_id": DESKTOP_OAUTH_CLIENT_ID
    });
    let resp = crate::network::execute_with_auto_fallback(
        paths,
        base_url,
        state.proxy_mode,
        |route| {
            let url = url.clone();
            let token_body = token_body.clone();
            async move {
                let c = build_http_client(route.bypass_system_proxy())
                    .unwrap_or_else(|_| Client::new());
                c.post(&url).json(&token_body).send().await
            }
        },
    )
    .await
    .map_err(|e| format!("兑换设备凭据请求失败: {e}"))?;
    let client = build_http_client_for_state(paths, &state).await?;

    let status = resp.status();
    let payload: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析凭据响应失败: {e}"))?;

    if !status.is_success() || payload.get("success").and_then(|v| v.as_bool()) != Some(true) {
        let msg = payload
            .get("message")
            .or_else(|| payload.get("error"))
            .and_then(|v| v.as_str())
            .unwrap_or("兑换失败");
        return Err(format!("OAuth 兑换凭据失败 ({status}): {msg}"));
    }

    let key = payload
        .pointer("/data/key")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "响应缺少 data.key".to_string())?;
    let mut api_id = json_value_to_id_string(payload.pointer("/data/user/id"));
    if api_id.is_none() {
        api_id = get_key_id_with_fallback(paths, base_url, state.proxy_mode, key)
            .await
            .ok();
    }
    if api_id.is_none() {
        api_id = get_key_id(&client, base_url, key).await.ok();
    }
    save_switch_auth(paths, Some(key), api_id.as_deref(), Some("oauth"))
}

const DESKTOP_REGISTER_REDIRECT_URI: &str = "takoswitch://v1/import";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterRequirements {
    pub register_enabled: bool,
    pub password_register_enabled: bool,
    pub email_verification: bool,
    pub turnstile_check: bool,
    pub turnstile_site_key: String,
}

pub async fn fetch_register_requirements(paths: &AppPaths) -> Result<RegisterRequirements, String> {
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    let url = format!("{base_url}/api/status");
    let resp = crate::network::execute_with_auto_fallback(
        paths,
        &base_url,
        state.proxy_mode,
        |route| {
            let url = url.clone();
            async move {
                let client = build_http_client(route.bypass_system_proxy())
                    .unwrap_or_else(|_| Client::new());
                client.get(&url).send().await
            }
        },
    )
    .await
    .map_err(|e| format!("读取注册配置失败: {e}"))?;
    let payload: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析注册配置失败: {e}"))?;
    let data = payload.get("data");
    let flag = |key: &str| {
        data.and_then(|d| d.get(key))
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    };
    let turnstile_site_key = data
        .and_then(|d| d.get("turnstile_site_key"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    Ok(RegisterRequirements {
        register_enabled: flag("register_enabled"),
        password_register_enabled: flag("password_register_enabled"),
        email_verification: flag("email_verification"),
        turnstile_check: flag("turnstile_check") && !turnstile_site_key.is_empty(),
        turnstile_site_key,
    })
}

pub async fn send_register_verification_code(
    paths: &AppPaths,
    email: &str,
    turnstile_token: Option<&str>,
) -> Result<(), String> {
    let state = read_switch_state(paths);
    let client = build_http_client_for_state(paths, &state).await?;
    let mut query_params = vec![("email", email)];
    let clean_turnstile = turnstile_token.map(str::trim).filter(|t| !t.is_empty());
    if let Some(tok) = clean_turnstile {
        query_params.push(("turnstile", tok));
    }
    let mut req = client
        .get(format!(
            "{}/api/desktop/verification",
            state.normalized_base_url()
        ))
        .query(&query_params);
    if let Some(tok) = clean_turnstile {
        req = req.header("X-Turnstile-Token", tok);
    }
    let payload: serde_json::Value = req
        .send()
        .await
        .map_err(|e| format!("发送验证码请求失败: {e}"))?
        .json()
        .await
        .map_err(|e| format!("解析验证码响应失败: {e}"))?;
    if payload.get("success").and_then(|v| v.as_bool()) != Some(true) {
        return Err(response_message(&payload, "发送验证码失败"));
    }
    Ok(())
}

/// Recovers the invite code from the file name of the installer this app was
/// installed from. Invite download links serve the Windows installer as
/// `Tako-Switch_<version>_windows-x64-setup_<invite code>.exe`.
pub fn read_install_invite_code(paths: &AppPaths) -> Option<String> {
    let raw = std::fs::read_to_string(paths.install_invite_path()).ok()?;
    let file_name = raw.trim().rsplit(['\\', '/']).next()?;
    let stem = file_name
        .strip_suffix(".exe")
        .or_else(|| file_name.strip_suffix(".EXE"))?;
    // Release builds name the installer `..._windows-x64-setup_<code>.exe`
    // (hyphen before `setup`); accept the all-underscore variant too in case a
    // mirror or manual rename normalizes separators.
    let code = stem
        .rsplit_once("-setup_")
        .or_else(|| stem.rsplit_once("_setup_"))?
        .1;
    // Browsers append " (n)" when the same download is saved more than once.
    let code = code.split_whitespace().next()?;
    let valid_chars = code
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if code.is_empty() || code.len() > 32 || !valid_chars {
        return None;
    }
    Some(code.to_string())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InviteHint {
    pub matched: bool,
    pub code: String,
    pub source: String,
    pub auto_apply: bool,
    pub trial_usd: String,
    pub command_token: String,
}

fn is_valid_invite_code_token(token: &str) -> bool {
    if token.len() < 2 || token.len() > 32 {
        return false;
    }
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn looks_like_secret_or_reserved_token(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "http" | "https" | "localhost" | "true" | "false" | "null" | "none" | "tako"
    ) {
        return true;
    }
    for prefix in [
        "sk-",
        "pk-",
        "rk-",
        "ak-",
        "tk-",
        "eyj",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "github_pat_",
        "glpat-",
        "xoxb-",
        "xoxp-",
    ] {
        if lower.starts_with(prefix) {
            return true;
        }
    }
    false
}

fn clean_zero_width_head(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|c| !matches!(*c, '\u{200b}'..='\u{200d}' | '\u{feff}' | '\u{2060}'))
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}

fn take_leading_code_token(s: &str) -> Option<String> {
    let trimmed = s
        .trim_start()
        .trim_start_matches(['【', '[', '"', '\'', '`']);
    let code: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if is_valid_invite_code_token(&code) && !looks_like_secret_or_reserved_token(&code) {
        Some(code)
    } else {
        None
    }
}

/// Extracts an invite candidate from clipboard text strictly locally without
/// ever uploading raw clipboard text. Returns `(query_candidate, extracted_code, is_explicit)`.
pub fn extract_clipboard_invite_candidate(raw: &str) -> Option<(String, String, bool)> {
    let cleaned = clean_zero_width_head(raw, 512);
    if cleaned.is_empty() {
        return None;
    }

    let lower = cleaned.to_lowercase();
    for marker in [
        "【tako口令:",
        "【tako口令：",
        "[tako口令:",
        "[tako口令：",
        "$tako:",
        "#tako:",
        "tako口令:",
        "tako口令：",
        "专属口令:",
        "专属口令：",
        "口令:",
        "口令：",
        "邀请码:",
        "邀请码：",
        "推荐码:",
        "推荐码：",
        "invite code:",
    ] {
        if let Some(idx) = lower.find(marker) {
            let after = &cleaned[idx + marker.len()..];
            if let Some(code) = take_leading_code_token(after) {
                return Some((format!("【Tako口令:{code}】"), code, true));
            }
        }
    }

    // URL forms: `/i/<CODE>` or `?aff=<CODE>` / `&aff=<CODE>`
    for key in ["?aff=", "&aff=", "#aff="] {
        if let Some(idx) = lower.find(key) {
            let after = &cleaned[idx + key.len()..];
            if let Some(code) = take_leading_code_token(after) {
                return Some((format!("https://tako.shiroha.tech/i/{code}"), code, true));
            }
        }
    }
    if let Some(idx) = lower.find("/i/") {
        let before_ok = idx == 0
            || cleaned[..idx].ends_with(|c: char| {
                c.is_ascii_alphanumeric() || matches!(c, ':' | '/' | '.' | '-' | ' ' | '\n' | '\t')
            });
        if before_ok {
            let after = &cleaned[idx + 3..];
            if let Some(code) = take_leading_code_token(after) {
                return Some((format!("https://tako.shiroha.tech/i/{code}"), code, true));
            }
        }
    }

    // Standalone short code copied from comments (e.g. `TAKO88`), excluding
    // pure digits (email OTPs like `654321`) and API-key prefixes (`sk-...`).
    if !cleaned.chars().any(char::is_whitespace)
        && cleaned.len() >= 3
        && cleaned.len() <= 24
        && is_valid_invite_code_token(&cleaned)
        && !cleaned.chars().all(|c| c.is_ascii_digit())
        && !looks_like_secret_or_reserved_token(&cleaned)
    {
        return Some((cleaned.clone(), cleaned, false));
    }

    None
}

pub fn extract_referral_code_from_text(raw: &str) -> Option<String> {
    extract_clipboard_invite_candidate(raw).map(|(_, code, _)| code)
}

#[cfg(target_os = "macos")]
pub fn read_system_clipboard_text_head() -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let mut child = Command::new("/usr/bin/pbpaste")
        .env("LC_CTYPE", "UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut buf = [0u8; 1024];
    let mut total = 0usize;
    if let Some(mut stdout) = child.stdout.take() {
        while total < buf.len() {
            match stdout.read(&mut buf[total..]) {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(_) => break,
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    if total == 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&buf[..total]).into_owned())
}

#[cfg(target_os = "windows")]
pub fn read_system_clipboard_text_head() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};

    const CF_UNICODETEXT_FMT: u32 = 13;
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        struct ClipboardGuard;
        impl Drop for ClipboardGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = CloseClipboard();
                }
            }
        }
        let _guard = ClipboardGuard;
        let handle = GetClipboardData(CF_UNICODETEXT_FMT);
        if handle.is_null() {
            return None;
        }
        let ptr = GlobalLock(handle) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let mut units = Vec::with_capacity(256);
        for i in 0..512usize {
            let ch = *ptr.add(i);
            if ch == 0 {
                break;
            }
            units.push(ch);
        }
        let _ = GlobalUnlock(handle);
        if units.is_empty() {
            return None;
        }
        Some(String::from_utf16_lossy(&units))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn read_system_clipboard_text_head() -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    for (bin, args) in [
        ("wl-paste", &["-n"][..]),
        ("xclip", &["-selection", "clipboard", "-o"][..]),
    ] {
        let Ok(mut child) = Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let mut buf = [0u8; 1024];
        let mut total = 0usize;
        if let Some(mut stdout) = child.stdout.take() {
            while total < buf.len() {
                match stdout.read(&mut buf[total..]) {
                    Ok(0) => break,
                    Ok(n) => total += n,
                    Err(_) => break,
                }
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        if total > 0 {
            return Some(String::from_utf8_lossy(&buf[..total]).into_owned());
        }
    }
    None
}

pub fn read_clipboard_invite_code_local() -> Option<String> {
    read_system_clipboard_text_head().and_then(|raw| extract_referral_code_from_text(&raw))
}

pub async fn detect_invite_hint_with_clipboard_text(
    paths: &AppPaths,
    clipboard_text: Option<&str>,
) -> InviteHint {
    if let Some(install_code) = read_install_invite_code(paths) {
        return InviteHint {
            matched: true,
            code: install_code.clone(),
            source: "installer".to_string(),
            auto_apply: true,
            trial_usd: "5".to_string(),
            command_token: format!("【Tako口令:{install_code}】"),
        };
    }

    let parsed_clip = clipboard_text.and_then(extract_clipboard_invite_candidate);
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();

    if !(paths.is_test && !base_url.contains("127.0.0.1") && !base_url.contains("localhost")) {
        if let Ok(client) = build_http_client_for_state(paths, &state).await {
            let mut params: Vec<(&str, String)> = vec![("os", std::env::consts::OS.to_string())];
            if let Some((ref query_cand, _, _)) = parsed_clip {
                params.push(("candidate", query_cand.clone()));
            }
            if let Ok(resp) = client
                .get(format!("{base_url}/api/desktop/invite-hint"))
                .query(&params)
                .timeout(Duration::from_millis(2500))
                .send()
                .await
            {
                if let Ok(payload) = resp.json::<serde_json::Value>().await {
                    if payload.get("success").and_then(|v| v.as_bool()) == Some(true) {
                        if let Some(data) = payload.get("data") {
                            let matched = data
                                .get("matched")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            let code = data
                                .get("code")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            if matched && !code.is_empty() {
                                return InviteHint {
                                    matched: true,
                                    code: code.clone(),
                                    source: data
                                        .get("source")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("server")
                                        .to_string(),
                                    auto_apply: data
                                        .get("auto_apply")
                                        .and_then(|v| v.as_bool())
                                        .unwrap_or(false),
                                    trial_usd: data
                                        .get("trial_usd")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("0")
                                        .to_string(),
                                    command_token: data
                                        .get("command_token")
                                        .and_then(|v| v.as_str())
                                        .filter(|s| !s.is_empty())
                                        .map(ToString::to_string)
                                        .unwrap_or_else(|| format!("【Tako口令:{code}】")),
                                };
                            }
                        }
                    }
                }
            }
        }
    }

    // Offline / pre-upgrade fallback ONLY for explicit unambiguous Tako command tokens or `/i/` URLs.
    if let Some((_, code, true)) = parsed_clip {
        return InviteHint {
            matched: true,
            code: code.clone(),
            source: "clipboard".to_string(),
            auto_apply: true,
            trial_usd: "5".to_string(),
            command_token: format!("【Tako口令:{code}】"),
        };
    }

    InviteHint::default()
}

pub async fn detect_invite_hint_for_paths(paths: &AppPaths, inspect_clipboard: bool) -> InviteHint {
    let clip = if inspect_clipboard {
        read_system_clipboard_text_head()
    } else {
        None
    };
    detect_invite_hint_with_clipboard_text(paths, clip.as_deref()).await
}

pub async fn register_account(
    paths: &AppPaths,
    username: Option<&str>,
    password: &str,
    email: Option<&str>,
    verification_code: Option<&str>,
    aff_code: Option<&str>,
    turnstile_token: Option<&str>,
) -> Result<AccountStatus, String> {
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    let client = build_http_client_for_state(paths, &state).await?;
    let code_verifier = generate_random_url_safe(48);
    let code_challenge = pkce_s256_challenge(&code_verifier);
    let device_name = crate::config::build_desktop_device_name(paths);
    let clean_turnstile = turnstile_token.map(str::trim).filter(|t| !t.is_empty());

    let mut req = client.post(format!("{base_url}/api/desktop/register"));
    if let Some(tok) = clean_turnstile {
        req = req
            .query(&[("turnstile", tok)])
            .header("X-Turnstile-Token", tok);
    }
    let mut body = serde_json::json!({
        "password": password,
        "email": email.unwrap_or_default(),
        "verification_code": verification_code.unwrap_or_default(),
        "aff_code": aff_code.unwrap_or_default(),
        "turnstile": clean_turnstile.unwrap_or_default(),
        "client_id": DESKTOP_OAUTH_CLIENT_ID,
        "redirect_uri": DESKTOP_REGISTER_REDIRECT_URI,
        "code_challenge": code_challenge,
        "code_challenge_method": "S256",
        "device_name": device_name,
    });
    if let Some(name) = username.map(str::trim).filter(|s| !s.is_empty()) {
        body["username"] = serde_json::Value::String(name.to_string());
    }
    let payload: serde_json::Value = req
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("注册请求失败: {e}"))?
        .json()
        .await
        .map_err(|e| format!("解析注册响应失败: {e}"))?;

    if payload.get("success").and_then(|v| v.as_bool()) != Some(true) {
        return Err(response_message(&payload, "注册失败"));
    }
    let redirect_to = payload
        .pointer("/data/redirect_to")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "注册响应缺少授权码".to_string())?;
    let query = redirect_to.split_once('?').map(|(_, q)| q).unwrap_or("");
    let code = parse_query_params(query)
        .get("code")
        .cloned()
        .ok_or_else(|| "注册响应缺少授权码".to_string())?;

    exchange_desktop_token(
        paths,
        &base_url,
        &code,
        &code_verifier,
        DESKTOP_REGISTER_REDIRECT_URI,
    )
    .await?;
    Ok(fetch_account_status(paths).await)
}

fn response_message(payload: &serde_json::Value, fallback: &str) -> String {
    payload
        .get("message")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

fn json_value_to_id_string(val: Option<&serde_json::Value>) -> Option<String> {
    let v = val?;
    if let Some(s) = v.as_str() {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Some(n) = v.as_i64() {
        return Some(n.to_string());
    }
    if let Some(n) = v.as_u64() {
        return Some(n.to_string());
    }
    None
}

#[derive(Debug, Default)]
struct ProbedKeyIdentity {
    api_id: Option<String>,
    token_id: Option<String>,
    user_name: Option<String>,
    key_name: Option<String>,
}

async fn verify_and_probe_key(
    client: &Client,
    base_url: &str,
    key: &str,
) -> Result<ProbedKeyIdentity, String> {
    let mut desktop_me_err: Option<String> = None;

    if let Ok(resp) = client
        .get(format!("{base_url}/api/desktop/me"))
        .header("Authorization", format!("Bearer {key}"))
        .send()
        .await
    {
        let status = resp.status();
        if let Ok(val) = resp.json::<serde_json::Value>().await {
            if status.is_success() && val.get("success").and_then(|v| v.as_bool()) == Some(true) {
                let mut identity = ProbedKeyIdentity {
                    api_id: json_value_to_id_string(val.pointer("/data/user/id")),
                    token_id: json_value_to_id_string(val.pointer("/data/token/id")),
                    user_name: val
                        .pointer("/data/user/name")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    key_name: val
                        .pointer("/data/token/name")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                };
                if identity.api_id.is_none() {
                    identity.api_id = get_key_id(client, base_url, key).await.ok();
                }
                return Ok(identity);
            }
            desktop_me_err = val
                .get("message")
                .or_else(|| val.get("error"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
    }

    let verify_resp = client
        .post(format!("{base_url}/apiStats/api/verify-identity"))
        .json(&serde_json::json!({ "apiKey": key }))
        .send()
        .await
        .map_err(|e| format!("校验 Key 网络失败: {e}"))?;

    let body: serde_json::Value = verify_resp
        .json()
        .await
        .map_err(|e| format!("解析校验响应失败: {e}"))?;
    if body.get("success").and_then(|v| v.as_bool()) != Some(true) {
        let msg = body
            .get("error")
            .or_else(|| body.get("message"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or(desktop_me_err)
            .unwrap_or_else(|| "无效的 Tako API Key".to_string());
        return Err(msg);
    }

    let api_id = get_key_id(client, base_url, key).await.ok();
    let user_name = body
        .pointer("/user/name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let key_name = body
        .pointer("/token/name")
        .or_else(|| body.pointer("/key/name"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok(ProbedKeyIdentity {
        api_id,
        token_id: None,
        user_name,
        key_name,
    })
}

pub async fn add_saved_key(
    paths: &AppPaths,
    raw_key: &str,
    alias: Option<&str>,
    activate: bool,
) -> Result<AccountStatus, String> {
    let key = raw_key.trim();
    if key.is_empty() {
        return Err("API Key 不能为空".to_string());
    }
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    let client = build_http_client_for_state(paths, &state).await?;

    let probed = verify_and_probe_key(&client, &base_url, key).await?;
    let had_active = read_main_api_key(paths).is_some();
    let will_activate = activate || !had_active;

    let alias_arg = alias.map(|raw| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    });

    upsert_saved_key(
        paths,
        UpsertSavedKeyInput {
            api_key: key,
            api_id: probed.api_id.as_deref(),
            token_id: probed.token_id.as_deref(),
            user_name: probed.user_name.as_deref(),
            key_name: probed.key_name.as_deref(),
            alias: alias_arg,
            auth_source: Some("manual_key"),
            activate: will_activate,
        },
    )?;

    if will_activate {
        clear_balance_cache(paths);
    }
    Ok(fetch_account_status(paths).await)
}

pub async fn switch_saved_key(paths: &AppPaths, key_id: &str) -> Result<AccountStatus, String> {
    activate_saved_key(paths, key_id)?;
    clear_balance_cache(paths);
    Ok(fetch_account_status(paths).await)
}

pub async fn remove_saved_key(paths: &AppPaths, key_id: &str) -> Result<AccountStatus, String> {
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    let (removed, next_active) = remove_saved_key_entry(paths, key_id)?;
    if removed.auth_source.as_deref() == Some("oauth") {
        if let Ok(client) = build_http_client_for_state(paths, &state).await {
            let _ = client
                .post(format!("{base_url}/api/desktop/revoke"))
                .header("Authorization", format!("Bearer {}", removed.api_key))
                .send()
                .await;
        }
    }
    if next_active.is_some() || read_main_api_key(paths).is_none() {
        clear_balance_cache(paths);
    }
    crate::growth::prune_orphan_cache_buckets(paths);
    crate::agy_proxy::prune_orphan_catalog_cache_buckets(paths, &[removed.api_key.as_str()]).await;
    Ok(fetch_account_status(paths).await)
}

pub async fn rename_saved_key_alias(
    paths: &AppPaths,
    key_id: &str,
    alias: Option<&str>,
) -> Result<AccountStatus, String> {
    update_saved_key_alias(paths, key_id, alias)?;
    let cached = read_balance_cache(paths).map(|c| c.status);
    let updated = build_local_account_status(paths, cached);
    if updated.logged_in && updated.error.is_none() {
        write_balance_cache(paths, &updated);
    }
    Ok(updated)
}

pub async fn login_with_key(paths: &AppPaths, raw_key: &str) -> Result<AccountStatus, String> {
    add_saved_key(paths, raw_key, None, true).await
}

pub async fn logout(paths: &AppPaths) -> Result<AccountStatus, String> {
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    let auth = read_switch_auth(paths);
    let logged_out_key = auth
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if auth.auth_source.as_deref() == Some("oauth") {
        if let Some(key) = logged_out_key.as_deref() {
            if let Ok(client) = build_http_client_for_state(paths, &state).await {
                let _ = client
                    .post(format!("{base_url}/api/desktop/revoke"))
                    .header("Authorization", format!("Bearer {key}"))
                    .send()
                    .await;
            }
        }
    }
    deactivate_current_auth(paths, true)?;
    clear_balance_cache(paths);
    crate::growth::prune_orphan_cache_buckets(paths);
    let evict_keys: Vec<&str> = logged_out_key.as_deref().into_iter().collect();
    crate::agy_proxy::prune_orphan_catalog_cache_buckets(paths, &evict_keys).await;
    Ok(fetch_account_status(paths).await)
}

async fn get_key_id(client: &Client, base_url: &str, key: &str) -> Result<String, String> {
    let resp = client
        .post(format!("{base_url}/apiStats/api/get-key-id"))
        .json(&serde_json::json!({ "apiKey": key }))
        .send()
        .await
        .map_err(|e| format!("get-key-id 请求失败: {e}"))?;
    let val: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析 get-key-id 失败: {e}"))?;
    json_value_to_id_string(val.pointer("/data/id")).ok_or_else(|| "未能解析 apiId".to_string())
}

async fn get_key_id_with_fallback(
    paths: &AppPaths,
    base_url: &str,
    proxy_mode: crate::config::ProxyMode,
    key: &str,
) -> Result<String, String> {
    let url = format!("{base_url}/apiStats/api/get-key-id");
    let body = serde_json::json!({ "apiKey": key });
    let resp = crate::network::execute_with_auto_fallback(paths, base_url, proxy_mode, |route| {
        let url = url.clone();
        let body = body.clone();
        async move {
            let c = build_http_client(route.bypass_system_proxy())
                .unwrap_or_else(|_| Client::new());
            c.post(&url).json(&body).send().await
        }
    })
    .await
    .map_err(|e| format!("get-key-id 请求失败: {e}"))?;
    let val: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析 get-key-id 失败: {e}"))?;
    json_value_to_id_string(val.pointer("/data/id")).ok_or_else(|| "未能解析 apiId".to_string())
}

pub async fn fetch_account_status(paths: &AppPaths) -> AccountStatus {
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    let Some(key) = read_main_api_key(paths) else {
        return AccountStatus {
            logged_in: false,
            base_url,
            masked_key: None,
            user_name: None,
            key_name: None,
            active_key_id: None,
            active_key_alias: None,
            display_label: None,
            saved_keys: list_saved_key_summaries(paths),
            plan_name: None,
            wallet_remain: None,
            wallet_used: None,
            wallet_remain_usd: None,
            wallet_used_usd: None,
            quota: None,
            growth_supported: false,
            account_mode: None,
            usage_scope: None,
            referral_enabled: true,
            token_quota: None,
            error: None,
        };
    };

    let active_entry = read_active_saved_key(paths);
    let active_key_id = active_entry.as_ref().map(|e| e.id.clone());
    let active_key_alias = active_entry.as_ref().and_then(|e| e.alias.clone());
    let masked_str = mask_api_key(&key);
    let masked = Some(masked_str.clone());
    let Ok(client) = build_http_client_for_state(paths, &state).await else {
        let user_name = active_entry.as_ref().and_then(|e| e.user_name.clone());
        let key_name = active_entry.as_ref().and_then(|e| e.key_name.clone());
        let display_label = Some(format_key_display_label(
            user_name.as_deref(),
            key_name.as_deref(),
            &masked_str,
        ));
        return AccountStatus {
            logged_in: true,
            base_url,
            masked_key: masked,
            user_name,
            key_name,
            active_key_id,
            active_key_alias,
            display_label,
            saved_keys: list_saved_key_summaries(paths),
            plan_name: None,
            wallet_remain: None,
            wallet_used: None,
            wallet_remain_usd: None,
            wallet_used_usd: None,
            quota: None,
            growth_supported: false,
            account_mode: None,
            usage_scope: None,
            referral_enabled: true,
            token_quota: None,
            error: Some("无法初始化 HTTP 客户端".to_string()),
        };
    };

    let mut api_id = read_main_api_id(paths);
    let mut token_id = active_entry.as_ref().and_then(|e| e.token_id.clone());
    let auth_source = read_switch_auth(paths).auth_source;
    let mut user_name = active_entry.as_ref().and_then(|e| e.user_name.clone());
    let mut key_name = active_entry.as_ref().and_then(|e| e.key_name.clone());
    let mut plan_name = None;
    let mut wallet_remain = None;
    let mut wallet_used = None;
    let mut growth_supported = false;
    let mut account_mode: Option<String> = None;
    let mut usage_scope: Option<String> = None;
    let mut referral_enabled = true;
    let mut token_quota: Option<TokenQuotaInfo> = None;
    let mut err_msg = None;

    let me_url = format!("{base_url}/api/desktop/me");
    let auth_header = format!("Bearer {key}");
    match crate::network::execute_with_auto_fallback(
        paths,
        &base_url,
        state.proxy_mode,
        |route| {
            let me_url = me_url.clone();
            let auth_header = auth_header.clone();
            async move {
                let c = build_http_client(route.bypass_system_proxy())
                    .unwrap_or_else(|_| Client::new());
                c.get(&me_url)
                    .header("Authorization", auth_header)
                    .send()
                    .await
            }
        },
    )
    .await
    {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(val) = resp.json::<serde_json::Value>().await {
                if val.get("success").and_then(|v| v.as_bool()) == Some(true) {
                    if let Some(u) = val
                        .pointer("/data/user/name")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        user_name = Some(u.to_string());
                    }
                    if let Some(kn) = val
                        .pointer("/data/token/name")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        key_name = Some(kn.to_string());
                    }
                    if let Some(tid) = json_value_to_id_string(val.pointer("/data/token/id")) {
                        token_id = Some(tid);
                    }
                    if let Some(cat_etag) = val
                        .pointer("/data/catalog_etag")
                        .or_else(|| val.get("catalog_etag"))
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        if read_switch_state(paths).normalized_base_url() == base_url
                            && read_main_api_key(paths).as_deref() == Some(key.as_str())
                        {
                            let paths_clone = paths.clone();
                            let base_clone = base_url.clone();
                            let key_clone = key.clone();
                            let etag_clone = cat_etag.to_string();
                            tokio::spawn(async move {
                                crate::agy_proxy::notify_heartbeat_catalog_etag(
                                    &paths_clone,
                                    &base_clone,
                                    &key_clone,
                                    &etag_clone,
                                )
                                .await;
                            });
                        }
                    }
                    if let Some(manifest_etag) = val
                        .pointer("/data/client_manifest_etag")
                        .or_else(|| val.get("client_manifest_etag"))
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let paths_clone = paths.clone();
                        let etag_clone = manifest_etag.to_string();
                        tokio::spawn(async move {
                            crate::manifest::notify_heartbeat_client_manifest_etag(
                                &paths_clone,
                                &etag_clone,
                            )
                            .await;
                        });
                    }
                    account_mode = val
                        .pointer("/data/account_mode")
                        .or_else(|| val.pointer("/data/features/account_mode"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| s == "personal" || s == "enterprise");
                    usage_scope = val
                        .pointer("/data/usage_scope")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| s == "account" || s == "token");
                    let is_enterprise = account_mode.as_deref() == Some("enterprise");
                    referral_enabled = val
                        .pointer("/data/features/referral_enabled")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(!is_enterprise);
                    if let Some(tok) = val.pointer("/data/token").and_then(|v| v.as_object()) {
                        let unlimited = tok
                            .get("unlimited_quota")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let t_remain_quota = if unlimited {
                            None
                        } else {
                            tok.get("remain_quota").and_then(|v| v.as_i64())
                        };
                        let t_used_quota = tok
                            .get("used_quota")
                            .and_then(|v| v.as_i64())
                            .unwrap_or(0);
                        let t_remain_usd = if unlimited {
                            None
                        } else {
                            tok.get("remain_usd")
                                .and_then(|v| v.as_f64())
                                .or_else(|| t_remain_quota.map(quota_units_to_usd))
                        };
                        let t_used_usd = tok
                            .get("used_usd")
                            .and_then(|v| v.as_f64())
                            .unwrap_or_else(|| quota_units_to_usd(t_used_quota));
                        token_quota = Some(TokenQuotaInfo {
                            id: tok.get("id").and_then(|v| v.as_i64()),
                            name: tok
                                .get("name")
                                .and_then(|v| v.as_str())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string),
                            unlimited_quota: unlimited,
                            remain_quota: t_remain_quota,
                            used_quota: t_used_quota,
                            remain_usd: t_remain_usd,
                            used_usd: t_used_usd,
                            expired_time: tok
                                .get("expired_time")
                                .and_then(|v| v.as_i64())
                                .unwrap_or(0),
                        });
                    }
                    plan_name = if is_enterprise {
                        None
                    } else {
                        val.pointer("/data/plan/name")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    };
                    let token_unlimited = token_quota
                        .as_ref()
                        .map(|t| t.unlimited_quota)
                        .unwrap_or(false);
                    wallet_remain = if is_enterprise && token_unlimited {
                        None
                    } else {
                        val.pointer("/data/quota/remain").and_then(|v| v.as_i64())
                    };
                    wallet_used = val.pointer("/data/quota/used").and_then(|v| v.as_i64());
                    let usage_v = val
                        .pointer("/data/features/usage")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0);
                    let referral_v = val
                        .pointer("/data/features/referral")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0);
                    growth_supported = usage_v >= 1 && (referral_v >= 1 || is_enterprise);
                    if api_id.is_none() {
                        api_id = json_value_to_id_string(val.pointer("/data/user/id"));
                    }
                }
            }
        }
        Ok(resp) => {
            // Standard user cr_ keys created in Web console might not match desktop/me if not device tokens; fallback to verify-identity.
            if let Ok(ver) = client
                .post(format!("{base_url}/apiStats/api/verify-identity"))
                .json(&serde_json::json!({ "apiKey": &key }))
                .send()
                .await
            {
                if let Ok(val) = ver.json::<serde_json::Value>().await {
                    if val.get("success").and_then(|v| v.as_bool()) == Some(true) {
                        if let Some(u) = val
                            .pointer("/user/name")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            user_name = Some(u.to_string());
                        }
                        if let Some(kn) = val
                            .pointer("/token/name")
                            .or_else(|| val.pointer("/key/name"))
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            key_name = Some(kn.to_string());
                        }
                        plan_name = val
                            .pointer("/user/plan/name")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        if api_id.is_none() {
                            api_id = json_value_to_id_string(val.pointer("/user/id"));
                        }
                    } else {
                        err_msg = Some(format!("Key 校验失败 ({})", resp.status()));
                    }
                }
            } else {
                err_msg = Some(format!("拉取用户信息失败 ({})", resp.status()));
            }
        }
        Err(e) => {
            err_msg = Some(format!("连接 Tako 网关超时: {e}"));
        }
    }

    if api_id.is_none() {
        let fetched_id = get_key_id_with_fallback(paths, &base_url, state.proxy_mode, &key)
            .await
            .ok();
        let resolved_id = match fetched_id {
            Some(id) => Some(id),
            None => get_key_id(&client, &base_url, &key).await.ok(),
        };
        if let Some(id) = resolved_id {
            let _ = save_switch_auth(paths, Some(&key), Some(&id), auth_source.as_deref());
            api_id = Some(id);
        }
    }

    let _ = update_saved_key_metadata(
        paths,
        &key,
        api_id.as_deref(),
        token_id.as_deref(),
        user_name.as_deref(),
        key_name.as_deref(),
    );

    let is_enterprise = account_mode.as_deref() == Some("enterprise") || !referral_enabled;
    let mut quota = None;
    if !is_enterprise {
        if let Some(ref uid) = api_id {
            if let Ok(qresp) = client
                .post(format!("{base_url}/apiStats/api/user-quota"))
                .header("Authorization", format!("Bearer {key}"))
                .json(&serde_json::json!({ "apiId": uid, "apiKey": &key }))
                .send()
                .await
            {
                if let Ok(val) = qresp.json::<serde_json::Value>().await {
                    if let Some(plan) = val.get("plan").and_then(|v| v.as_object()) {
                        let usage = val.get("usage");
                        quota = Some(QuotaSummary {
                            window_cost_limit: plan
                                .get("window_cost_limit")
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0),
                            window_used: usage
                                .and_then(|u| u.get("windowCost"))
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0),
                            window_minutes: plan
                                .get("window_minutes")
                                .and_then(|v| v.as_f64())
                                .unwrap_or(300.0),
                            daily_cost_limit: plan
                                .get("daily_cost_limit")
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0),
                            daily_used: usage
                                .and_then(|u| u.get("dailyCost"))
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0),
                            weekly_cost_limit: plan
                                .get("weekly_cost_limit")
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0),
                            weekly_used: usage
                                .and_then(|u| u.get("weeklyCost"))
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0),
                        });
                    }
                }
            }
        }
    }

    let display_label = Some(format_key_display_label(
        user_name.as_deref(),
        key_name.as_deref(),
        &masked_str,
    ));
    let saved_keys = list_saved_key_summaries(paths);

    let status = AccountStatus {
        logged_in: true,
        base_url,
        masked_key: masked,
        user_name,
        key_name,
        active_key_id,
        active_key_alias,
        display_label,
        saved_keys,
        plan_name,
        wallet_remain,
        wallet_used,
        wallet_remain_usd: wallet_remain.map(quota_units_to_usd),
        wallet_used_usd: wallet_used.map(quota_units_to_usd),
        quota,
        growth_supported,
        account_mode,
        usage_scope,
        referral_enabled,
        token_quota,
        error: err_msg,
    };
    if status.logged_in && status.error.is_none() {
        write_balance_cache(paths, &status);
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redact_url_for_log(url: &str) -> String {
        let Some((base, query)) = url.split_once('?') else {
            return url.to_string();
        };
        let keys: Vec<&str> = query
            .split('&')
            .filter_map(|pair| pair.split_once('=').map(|(k, _)| k).or(Some(pair)))
            .filter(|k| !k.is_empty())
            .collect();
        if keys.is_empty() {
            return base.to_string();
        }
        format!("{base}?[redacted:{}]", keys.join(","))
    }

    #[test]
    fn pkce_and_url_encode_work() {
        let challenge = pkce_s256_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(
            url_encode_component("http://127.0.0.1:8080/tako/callback"),
            "http%3A%2F%2F127.0.0.1%3A8080%2Ftako%2Fcallback"
        );
    }

    #[test]
    fn browser_launch_keeps_ampersand_inside_powershell_literal() {
        let url = "https://tako.example/app/authorize?state=abc&redirect=http%3A%2F%2F127.0.0.1%3A9%2Ftako%2Fcallback&code_challenge=xyz";
        let cmd = powershell_start_process_command(url);
        assert!(cmd.starts_with("Start-Process -FilePath '"));
        assert!(cmd.ends_with('\''));
        assert!(cmd.contains("&redirect="));
        assert!(!cmd.contains("''&"));
        assert_eq!(
            powershell_start_process_command("https://tako.example/a?q=o'brien"),
            "Start-Process -FilePath 'https://tako.example/a?q=o''brien'"
        );
    }

    #[test]
    fn browser_launch_plan_falls_through_association_then_direct_exe() {
        let url = "https://tako.example/app/authorize?state=secret&redirect=1";
        let plan = browser_launch_plan(
            url,
            &[
                (
                    "edge".into(),
                    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".into(),
                ),
                (
                    "chrome".into(),
                    r"C:\Program Files\Google\Chrome\Application\chrome.exe".into(),
                ),
            ],
        );
        assert_eq!(
            plan,
            vec![
                BrowserLaunchStep::ShellExecute,
                BrowserLaunchStep::DirectBrowser {
                    label: "edge".into(),
                    exe: r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".into(),
                },
                BrowserLaunchStep::DirectBrowser {
                    label: "chrome".into(),
                    exe: r"C:\Program Files\Google\Chrome\Application\chrome.exe".into(),
                },
                BrowserLaunchStep::Explorer,
                BrowserLaunchStep::PowerShell,
            ]
        );
        let direct_pos = plan
            .iter()
            .position(|step| matches!(step, BrowserLaunchStep::DirectBrowser { .. }))
            .expect("direct browser step");
        let explorer_pos = plan
            .iter()
            .position(|step| matches!(step, BrowserLaunchStep::Explorer))
            .expect("explorer step");
        assert!(
            direct_pos < explorer_pos,
            "a spawnable browser exe must run before explorer.exe, whose spawn cannot prove the page opened"
        );
        let failure = browser_open_failure(
            url,
            &["ShellExecuteW=31".into(), "explorer=os error 2".into()],
        );
        assert!(failure.contains("ShellExecuteW=31"));
        assert!(failure.contains(OPEN_URL_MANUAL_MARKER));
        assert!(failure.ends_with(url));
        let timed_out = attach_manual_login_url(
            "等待浏览器授权超时（180s）。未能自动唤起浏览器，请复制链接后手动粘贴到 Chrome/Edge 打开完成登录",
            url,
        );
        assert!(timed_out.contains("180s"));
        assert_eq!(manual_url_from_open_error(&timed_out), Some(url));
        assert_eq!(
            redact_url_for_log(url),
            "https://tako.example/app/authorize?[redacted:state,redirect]"
        );
        assert!(!redact_url_for_log(url).contains("secret"));
        assert!(validate_external_http_url(url).is_ok());
        assert!(validate_external_http_url(" https://tako.example").is_err());
        assert!(validate_external_http_url("file:///C:/Windows/notepad.exe").is_err());
    }

    #[test]
    fn no_console_window_guard_covers_browser_launch_children() {
        let source = include_str!("auth.rs");
        let spawn_hidden = source
            .split("fn spawn_hidden")
            .nth(1)
            .expect("hidden spawn helper")
            .split("fn registry_app_path")
            .next()
            .unwrap();
        assert!(
            spawn_hidden.contains("crate::win_quiet::quiet(cmd)"),
            "browser launcher children must not flash a console"
        );
        let launch = source
            .split("fn open_external_url_windows")
            .nth(1)
            .expect("windows launcher")
            .split("pub fn open_external_url")
            .next()
            .unwrap();
        let bare_spawn = ["Command", "::", "new"].concat();
        assert!(
            !launch.contains(&bare_spawn),
            "launcher must go through spawn_hidden"
        );
        assert!(
            source.contains("win_quiet::quiet"),
            "browser launcher must use the shared no-console wrapper"
        );
        assert!(BROWSER_APP_PATHS.contains(&"msedge.exe"));
        assert!(BROWSER_APP_PATHS.contains(&"chrome.exe"));
        assert!(BROWSER_APP_PATHS.contains(&"firefox.exe"));
        assert!(BROWSER_APP_PATHS.contains(&"brave.exe"));
    }

    #[test]
    fn manual_login_url_round_trips_without_leaking_into_prefix() {
        let url = "https://tako.example/app/authorize?state=secret&redirect=1";
        let err = attach_manual_login_url("打开浏览器失败（ShellExecuteW=31）", url);
        assert_eq!(manual_url_from_open_error(&err), Some(url));
        assert!(err
            .split(OPEN_URL_MANUAL_MARKER)
            .next()
            .unwrap()
            .contains("ShellExecuteW=31"));
        let already = browser_open_failure(url, &["ShellExecuteW=31".into()]);
        assert_eq!(attach_manual_login_url(&already, url), already);
    }

    #[test]
    fn mask_key_hides_secret_middle() {
        assert_eq!(mask_api_key("cr_1234567890abcdef"), "cr_1234…cdef");
        assert_eq!(mask_api_key("short"), "cr_***");
    }

    #[test]
    fn converts_quota_units_and_formats_status_line() {
        assert!((quota_units_to_usd(500_000) - 1.0).abs() < f64::EPSILON);
        assert_eq!(format_usd(12.345), "$12.35");

        let balance_only = AccountStatus {
            logged_in: true,
            base_url: "https://tako.shiroha.tech".to_string(),
            masked_key: Some("cr_abcd…efgh".to_string()),
            user_name: Some("Shiroha".to_string()),
            key_name: Some("主力密钥".to_string()),
            active_key_id: Some("k1".to_string()),
            active_key_alias: None,
            display_label: Some("Shiroha - 主力密钥".to_string()),
            saved_keys: Vec::new(),
            plan_name: None,
            wallet_remain: Some(6_250_000),
            wallet_used: Some(1_000_000),
            wallet_remain_usd: Some(12.5),
            wallet_used_usd: Some(2.0),
            quota: None,
            growth_supported: false,
            account_mode: None,
            usage_scope: None,
            referral_enabled: true,
            token_quota: None,
            error: None,
        };
        assert_eq!(
            format_status_line_text(&balance_only, Some(0.32)),
            "Tako · 余额 $12.50 · 本次 $0.32"
        );

        let enterprise_capped = AccountStatus {
            plan_name: None,
            wallet_remain: Some(5_000_000),
            wallet_used: Some(1_250_000),
            wallet_remain_usd: Some(10.0),
            wallet_used_usd: Some(2.5),
            quota: None,
            account_mode: Some("enterprise".to_string()),
            usage_scope: Some("token".to_string()),
            referral_enabled: false,
            token_quota: Some(TokenQuotaInfo {
                id: Some(7),
                name: Some("员工A".to_string()),
                unlimited_quota: false,
                remain_quota: Some(5_000_000),
                used_quota: 1_250_000,
                remain_usd: Some(10.0),
                used_usd: 2.5,
                expired_time: 0,
            }),
            ..balance_only.clone()
        };
        assert_eq!(
            format_status_line_text(&enterprise_capped, Some(0.32)),
            "Tako 企业 · 额度余 $10.00 · 本次 $0.32"
        );

        let enterprise_unlimited = AccountStatus {
            wallet_remain: None,
            wallet_remain_usd: None,
            token_quota: Some(TokenQuotaInfo {
                id: Some(8),
                name: Some("无限额密钥".to_string()),
                unlimited_quota: true,
                remain_quota: None,
                used_quota: 1_250_000,
                remain_usd: None,
                used_usd: 2.5,
                expired_time: 0,
            }),
            ..enterprise_capped
        };
        assert_eq!(
            format_status_line_text(&enterprise_unlimited, None),
            "Tako 企业 · 无限额 · 已用 $2.50"
        );

        let with_plan = AccountStatus {
            plan_name: Some("Pro x4".to_string()),
            quota: Some(QuotaSummary {
                window_cost_limit: 10.0,
                window_used: 2.0,
                window_minutes: 300.0,
                daily_cost_limit: 0.0,
                daily_used: 0.0,
                weekly_cost_limit: 50.0,
                weekly_used: 25.0,
            }),
            ..balance_only
        };
        assert_eq!(
            format_status_line_text(&with_plan, None),
            "Pro x4 · 余额 $12.50 · 5h 20% / 7d 50%"
        );
    }

    #[test]
    fn oauth_authorize_url_uses_takoswitch_client_id_and_device_name() {
        assert_eq!(DESKTOP_OAUTH_CLIENT_ID, "takoswitch");
        let url = build_oauth_authorize_url(
            "https://tako.shiroha.tech/",
            "http://127.0.0.1:43210/tako/callback",
            "state-xyz",
            "challenge-abc",
            "MacBook-Pro-a1b2c3d4",
        );
        assert!(url.starts_with("https://tako.shiroha.tech/app/authorize?"));
        assert!(url.contains("client_id=takoswitch"));
        assert!(!url.contains("tako-connect"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("code_challenge=challenge-abc"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("state=state-xyz"));
        assert!(url.contains("device_name=MacBook-Pro-a1b2c3d4"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A43210%2Ftako%2Fcallback"));
    }

    #[tokio::test]
    async fn exchange_desktop_token_sends_takoswitch_client_id_and_logout_keeps_device_id() {
        use tempfile::TempDir;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let mut token_body_seen = String::new();
            for _ in 0..3 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let resp_body = if req.starts_with("POST /api/desktop/token ") {
                    token_body_seen = req.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                    r#"{"success":true,"data":{"key":"cr_oauth_device_key"}}"#
                } else if req.starts_with("POST /apiStats/api/get-key-id ") {
                    r#"{"success":true,"data":{"id":"key_99"}}"#
                } else if req.starts_with("POST /api/desktop/revoke ") {
                    r#"{"success":true}"#
                } else {
                    r#"{"success":false}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            token_body_seen
        });

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let device_id = crate::config::read_or_create_device_id(&paths);
        let mut st = read_switch_state(&paths);
        st.base_url = format!("http://{addr}");
        crate::config::save_switch_state(&paths, &st).unwrap();

        exchange_desktop_token(
            &paths,
            &format!("http://{addr}"),
            "auth_code_1",
            "verifier_1",
            "http://127.0.0.1:9999/tako/callback",
        )
        .await
        .unwrap();

        assert_eq!(read_main_api_key(&paths).as_deref(), Some("cr_oauth_device_key"));
        assert_eq!(read_main_api_id(&paths).as_deref(), Some("key_99"));
        assert_eq!(read_switch_auth(&paths).auth_source.as_deref(), Some("oauth"));

        let status_after_logout = logout(&paths).await.unwrap();
        assert!(!status_after_logout.logged_in);
        assert!(paths.device_id_path().exists());
        assert_eq!(crate::config::read_or_create_device_id(&paths), device_id);

        let token_body = server.await.unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&token_body).unwrap();
        assert_eq!(parsed["client_id"], "takoswitch");
        assert_eq!(parsed["grant_type"], "authorization_code");
        assert_eq!(parsed["code"], "auth_code_1");
        assert_eq!(parsed["code_verifier"], "verifier_1");
        assert_eq!(
            parsed["redirect_uri"],
            "http://127.0.0.1:9999/tako/callback"
        );
    }

    #[test]
    fn format_key_display_label_combines_account_and_key_name() {
        assert_eq!(
            format_key_display_label(Some("Alice"), Some("主力密钥"), "sk-1234…abcd"),
            "Alice - 主力密钥"
        );
        assert_eq!(
            format_key_display_label(Some("Alice"), None, "sk-1234…abcd"),
            "Alice - sk-1234…abcd"
        );
        assert_eq!(
            format_key_display_label(None, Some("备用 Key"), "sk-1234…abcd"),
            "备用 Key"
        );
        assert_eq!(
            format_key_display_label(None, None, "sk-1234…abcd"),
            "sk-1234…abcd"
        );
    }

    #[tokio::test]
    async fn multi_key_same_account_add_switch_rename_logout_and_remove() {
        use tempfile::TempDir;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 8192];
                    let Ok(n) = sock.read(&mut buf).await else {
                        return;
                    };
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let resp_body = if req.starts_with("GET /api/desktop/me ") {
                        if req.contains("Bearer sk-primary-key-11112222") {
                            r#"{"success":true,"data":{"user":{"id":"42","name":"Alice"},"token":{"id":101,"name":"主力密钥"},"plan":{"name":"Pro"},"quota":{"remain":50000000,"used":10000000}}}"#
                        } else if req.contains("Bearer sk-backup-key-33334444") {
                            r#"{"success":true,"data":{"user":{"id":"42","name":"Alice"},"token":{"id":102,"name":"备用密钥"},"plan":{"name":""},"quota":{"remain":5000000,"used":500000}}}"#
                        } else {
                            r#"{"success":false,"message":"invalid token"}"#
                        }
                    } else if req.starts_with("POST /apiStats/api/verify-identity ") {
                        r#"{"success":false,"error":"invalid key"}"#
                    } else if req.starts_with("POST /apiStats/api/user-quota ") {
                        r#"{"success":true}"#
                    } else {
                        r#"{"success":false}"#
                    };
                    let status_line = if resp_body.contains("\"success\":true") {
                        "HTTP/1.1 200 OK"
                    } else {
                        "HTTP/1.1 401 Unauthorized"
                    };
                    let resp = format!(
                        "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut st = read_switch_state(&paths);
        st.base_url = format!("http://{addr}");
        crate::config::save_switch_state(&paths, &st).unwrap();

        // 1. Add first key (same account "Alice", key "主力密钥")
        let s1 = add_saved_key(&paths, "sk-primary-key-11112222", Some("主力"), true)
            .await
            .unwrap();
        assert!(s1.logged_in);
        assert_eq!(s1.user_name.as_deref(), Some("Alice"));
        assert_eq!(s1.key_name.as_deref(), Some("主力密钥"));
        assert_eq!(s1.display_label.as_deref(), Some("Alice - 主力密钥"));
        assert_eq!(s1.active_key_alias.as_deref(), Some("主力"));
        assert_eq!(s1.saved_keys.len(), 1);
        let id1 = s1.active_key_id.clone().unwrap();

        // 2. Add second key belonging to the SAME account ("Alice", key "备用密钥") without activating yet
        let s2 = add_saved_key(&paths, "sk-backup-key-33334444", Some("备用"), false)
            .await
            .unwrap();
        assert_eq!(s2.active_key_id.as_deref(), Some(id1.as_str()));
        assert_eq!(s2.saved_keys.len(), 2);
        let id2 = s2
            .saved_keys
            .iter()
            .find(|k| k.id != id1)
            .unwrap()
            .id
            .clone();
        assert_eq!(
            s2.saved_keys.iter().find(|k| k.id == id2).unwrap().display_label,
            "Alice - 备用密钥"
        );

        // 3. Switch to key 2 -> active key, balance & display label switch cleanly
        let s3 = switch_saved_key(&paths, &id2).await.unwrap();
        assert_eq!(read_main_api_key(&paths).as_deref(), Some("sk-backup-key-33334444"));
        assert_eq!(s3.display_label.as_deref(), Some("Alice - 备用密钥"));
        assert_eq!(s3.wallet_remain_usd, Some(10.0));
        assert_eq!(s3.active_key_alias.as_deref(), Some("备用"));

        // 4. Rename alias
        let s4 = rename_saved_key_alias(&paths, &id2, Some("测试备用"))
            .await
            .unwrap();
        assert_eq!(s4.active_key_alias.as_deref(), Some("测试备用"));

        // 5. Logout keeps manual keys in saved_keys so user can switch back with one click
        let s5 = logout(&paths).await.unwrap();
        assert!(!s5.logged_in);
        assert_eq!(s5.saved_keys.len(), 2);
        assert!(s5.saved_keys.iter().all(|k| !k.active));

        // 6. Re-activate key 1, then remove active key 1 -> auto-activates remaining key 2
        let s6 = switch_saved_key(&paths, &id1).await.unwrap();
        assert_eq!(s6.display_label.as_deref(), Some("Alice - 主力密钥"));
        assert_eq!(s6.wallet_remain_usd, Some(100.0));

        let s7 = remove_saved_key(&paths, &id1).await.unwrap();
        assert!(s7.logged_in);
        assert_eq!(s7.saved_keys.len(), 1);
        assert_eq!(s7.active_key_id.as_deref(), Some(id2.as_str()));
        assert_eq!(read_main_api_key(&paths).as_deref(), Some("sk-backup-key-33334444"));

        // 7. Invalid key rejected without mutating saved list
        let err = add_saved_key(&paths, "sk-bad-key-99999999", None, true)
            .await
            .unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(list_saved_key_summaries(&paths).len(), 1);

        server.abort();
    }

    #[tokio::test]
    async fn oauth_callback_handles_idle_preconnect_favicon_and_split_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let callback_task = tokio::spawn(async move {
            await_oauth_callback(listener, "state_xyz", Duration::from_secs(5), None).await
        });

        // 1. Open an idle speculative preconnect socket (like Chrome/Edge) that sends nothing
        let _idle_preconnect = TcpStream::connect(addr).await.unwrap();

        // 2. Send a /favicon.ico request -> should receive 404 without interrupting wait
        let mut fav = TcpStream::connect(addr).await.unwrap();
        fav.write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .unwrap();
        let mut fav_resp = String::new();
        fav.read_to_string(&mut fav_resp).await.unwrap();
        assert!(fav_resp.starts_with("HTTP/1.1 404 Not Found"));

        // 3. Send real callback split across multiple TCP writes -> must return 200 OK cleanly
        let mut cb = TcpStream::connect(addr).await.unwrap();
        cb.write_all(b"GET /tako/callback?code=code_987&state=state_xyz HTTP/1.1\r\n")
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        cb.write_all(b"Host: 127.0.0.1\r\nUser-Agent: TestBrowser\r\n\r\n")
            .await
            .unwrap();
        let mut cb_resp = String::new();
        cb.read_to_string(&mut cb_resp).await.unwrap();
        assert!(cb_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(cb_resp.contains("Tako 授权成功"));
        assert!(cb_resp.contains("Connection: close"));

        let code = callback_task.await.unwrap().unwrap();
        assert_eq!(code, "code_987");
    }

    #[test]
    fn read_install_invite_code_parses_release_file_names() {
        use tempfile::TempDir;

        fn write_invite_file(content: &str) -> (TempDir, AppPaths) {
            let tmp = TempDir::new().unwrap();
            let paths = AppPaths::for_test(tmp.path());
            std::fs::create_dir_all(paths.switch_dir()).unwrap();
            std::fs::write(paths.install_invite_path(), content).unwrap();
            (tmp, paths)
        }

        // Documented release artifact name: hyphen before `setup`.
        let (_t, paths) = write_invite_file(
            r"C:\Users\alice\Downloads\Tako-Switch_2.4.7_windows-x64-setup_ABC123.exe",
        );
        assert_eq!(read_install_invite_code(&paths).as_deref(), Some("ABC123"));

        // Forward-slash path variant.
        let (_t, paths) = write_invite_file(
            "/Users/alice/Downloads/Tako-Switch_2.4.7_windows-x64-setup_ABC123.exe",
        );
        assert_eq!(read_install_invite_code(&paths).as_deref(), Some("ABC123"));

        // All-underscore variant keeps working for renamed copies.
        let (_t, paths) =
            write_invite_file(r"C:\dl\Tako-Switch_2.4.7_windows_x64_setup_ABC123.exe");
        assert_eq!(read_install_invite_code(&paths).as_deref(), Some("ABC123"));

        // Browser duplicate suffix " (n)" is stripped.
        let (_t, paths) =
            write_invite_file(r"C:\dl\Tako-Switch_2.4.7_windows-x64-setup_ABC123 (1).exe");
        assert_eq!(read_install_invite_code(&paths).as_deref(), Some("ABC123"));

        // Custom short invite codes with '-' and '_' are preserved.
        let (_t, paths) =
            write_invite_file(r"C:\dl\Tako-Switch_2.4.15_windows-x64-setup_KOL-88.exe");
        assert_eq!(read_install_invite_code(&paths).as_deref(), Some("KOL-88"));
        let (_t, paths) =
            write_invite_file(r"C:\dl\Tako-Switch_2.4.15_windows-x64-setup_TAKO_VIP.exe");
        assert_eq!(read_install_invite_code(&paths).as_deref(), Some("TAKO_VIP"));

        // OAuth authorize URL appends install invite code as `&aff=` when present.
        let auth_with_aff = build_oauth_authorize_url_with_invite(
            "https://tako.shiroha.tech/",
            "http://127.0.0.1:43210/tako/callback",
            "state-xyz",
            "challenge-abc",
            "Win11-PC",
            Some("KOL-88"),
        );
        assert!(auth_with_aff.contains("&aff=KOL-88"));

        // Official installer without invite code yields nothing.
        let (_t, paths) = write_invite_file(r"C:\dl\Tako-Switch_2.4.7_windows-x64-setup.exe");
        assert_eq!(read_install_invite_code(&paths), None);

        // Non-whitelist characters and oversized codes are rejected.
        let (_t, paths) =
            write_invite_file(r"C:\dl\Tako-Switch_2.4.7_windows-x64-setup_ABC%2E123.exe");
        assert_eq!(read_install_invite_code(&paths), None);
        let long = format!(
            r"C:\dl\Tako-Switch_2.4.7_windows-x64-setup_{}.exe",
            "A".repeat(33)
        );
        let (_t, paths) = write_invite_file(&long);
        assert_eq!(read_install_invite_code(&paths), None);

        // Missing file yields nothing.
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        assert_eq!(read_install_invite_code(&paths), None);
    }

    #[tokio::test]
    async fn fetch_account_status_enterprise_capped_and_unlimited_modes() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tempfile::TempDir;

        let quota_hits = Arc::new(AtomicUsize::new(0));
        let quota_hits_srv = Arc::clone(&quota_hits);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let quota_hits = Arc::clone(&quota_hits_srv);
                tokio::spawn(async move {
                    let mut buf = [0u8; 8192];
                    let Ok(n) = sock.read(&mut buf).await else {
                        return;
                    };
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let resp_body = if req.starts_with("GET /api/desktop/me ") {
                        if req.contains("Bearer cr_ent_capped_11112222") {
                            r#"{"success":true,"data":{"account_mode":"enterprise","usage_scope":"token","user":{"id":"88","name":"AcmeCorp"},"plan":{"name":""},"token":{"id":501,"name":"员工A","unlimited_quota":false,"remain_quota":5000000,"used_quota":1250000,"remain_usd":10.0,"used_usd":2.5,"expired_time":1893427200},"quota":{"remain":5000000,"used":1250000},"features":{"usage":1,"referral":1,"referral_enabled":false,"account_mode":"enterprise"}}}"#
                        } else if req.contains("Bearer cr_ent_unlimited_33334444") {
                            r#"{"success":true,"data":{"account_mode":"enterprise","usage_scope":"token","user":{"id":"88","name":"AcmeCorp"},"plan":{"name":""},"token":{"id":502,"name":"无限研发","unlimited_quota":true,"remain_quota":0,"used_quota":2500000,"remain_usd":0,"used_usd":5.0,"expired_time":0},"quota":{"remain":null,"used":2500000},"features":{"usage":1,"referral":1,"referral_enabled":false,"account_mode":"enterprise"}}}"#
                        } else {
                            r#"{"success":false}"#
                        }
                    } else if req.starts_with("POST /apiStats/api/user-quota ") {
                        quota_hits.fetch_add(1, Ordering::SeqCst);
                        r#"{"success":true,"plan":{"window_cost_limit":10.0}}"#
                    } else {
                        r#"{"success":false}"#
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut st = read_switch_state(&paths);
        st.base_url = format!("http://{addr}");
        crate::config::save_switch_state(&paths, &st).unwrap();

        // 1. Enterprise capped key
        save_switch_auth(
            &paths,
            Some("cr_ent_capped_11112222"),
            Some("88"),
            Some("manual"),
        )
        .unwrap();
        let capped = fetch_account_status(&paths).await;
        assert!(capped.logged_in);
        assert!(capped.is_enterprise_mode());
        assert!(!capped.is_token_unlimited());
        assert!(!capped.referral_enabled);
        assert!(capped.growth_supported);
        assert_eq!(capped.account_mode.as_deref(), Some("enterprise"));
        assert_eq!(capped.usage_scope.as_deref(), Some("token"));
        assert_eq!(capped.plan_name, None);
        assert!(capped.quota.is_none());
        assert_eq!(capped.wallet_remain_usd, Some(10.0));
        assert_eq!(capped.wallet_used_usd, Some(2.5));
        assert_eq!(
            capped.token_quota.as_ref().map(|t| t.expired_time),
            Some(1893427200)
        );
        assert_eq!(
            quota_hits.load(Ordering::SeqCst),
            0,
            "enterprise mode must skip /apiStats/api/user-quota"
        );

        // 2. Enterprise unlimited key
        save_switch_auth(
            &paths,
            Some("cr_ent_unlimited_33334444"),
            Some("88"),
            Some("manual"),
        )
        .unwrap();
        let unlimited = fetch_account_status(&paths).await;
        assert!(unlimited.logged_in);
        assert!(unlimited.is_enterprise_mode());
        assert!(unlimited.is_token_unlimited());
        assert_eq!(unlimited.wallet_remain, None);
        assert_eq!(unlimited.wallet_remain_usd, None);
        assert_eq!(unlimited.wallet_used_usd, Some(5.0));

        // Local cache rebuild preserves enterprise unlimited cleanly
        let local = build_local_account_status(&paths, Some(unlimited.clone()));
        assert!(local.is_enterprise_mode());
        assert!(local.is_token_unlimited());
        assert_eq!(local.wallet_remain_usd, None);
        assert_eq!(local.wallet_used_usd, Some(5.0));

        server.abort();
    }

    #[tokio::test]
    async fn logout_and_remove_saved_key_prune_catalog_buckets() {
        use tempfile::TempDir;

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let base_url = "http://127.0.0.1:9";
        let mut st = read_switch_state(&paths);
        st.base_url = base_url.to_string();
        crate::config::save_switch_state(&paths, &st).unwrap();

        let key_a = "cr_prune_key_a_1111";
        let key_b = "cr_prune_key_b_2222";
        let tag_a = crate::config::catalog_credential_tag(key_a);
        let tag_b = crate::config::catalog_credential_tag(key_b);

        save_switch_auth(&paths, Some(key_a), Some("101"), Some("manual_key")).unwrap();
        save_switch_auth(&paths, Some(key_b), Some("102"), Some("manual_key")).unwrap();

        crate::config::write_persisted_catalog_bucket(
            &paths,
            base_url,
            "anon",
            Some("e-anon".into()),
            serde_json::json!({"models": [{"id": "anon-m"}]}),
        )
        .unwrap();
        crate::config::write_persisted_catalog_bucket(
            &paths,
            base_url,
            &tag_a,
            Some("e-a".into()),
            serde_json::json!({"models": [{"id": "a-m"}]}),
        )
        .unwrap();
        crate::config::write_persisted_catalog_bucket(
            &paths,
            base_url,
            &tag_b,
            Some("e-b".into()),
            serde_json::json!({"models": [{"id": "b-m"}]}),
        )
        .unwrap();

        // Logout active key_b evicts key_b's bucket while preserving anon and saved key_a.
        let after_logout = logout(&paths).await.unwrap();
        assert!(!after_logout.logged_in);
        assert!(crate::config::read_persisted_catalog_bucket(&paths, base_url, &tag_b).is_none());
        assert!(crate::config::read_persisted_catalog_bucket(&paths, base_url, &tag_a).is_some());
        assert!(crate::config::read_persisted_catalog_bucket(&paths, base_url, "anon").is_some());

        // Removing saved key_a evicts key_a's bucket while preserving anon.
        let id_a = crate::config::key_profile_id(key_a);
        let _ = remove_saved_key(&paths, &id_a).await.unwrap();
        assert!(crate::config::read_persisted_catalog_bucket(&paths, base_url, &tag_a).is_none());
        assert!(crate::config::read_persisted_catalog_bucket(&paths, base_url, "anon").is_some());
    }

    #[test]
    fn extract_clipboard_invite_candidate_parses_command_tokens_and_rejects_secrets() {
        // Explicit command tokens & copywriting
        assert_eq!(
            extract_clipboard_invite_candidate("【Tako口令:TAKO88】"),
            Some((
                "【Tako口令:TAKO88】".to_string(),
                "TAKO88".to_string(),
                true
            ))
        );
        assert_eq!(
            extract_clipboard_invite_candidate(
                "送你 $5 免费额度！复制口令打开客户端自动领取：【Tako口令：KOL-VIP_01】 下载：https://tako.shiroha.tech/i/KOL-VIP_01"
            ),
            Some((
                "【Tako口令:KOL-VIP_01】".to_string(),
                "KOL-VIP_01".to_string(),
                true
            ))
        );
        assert_eq!(
            extract_clipboard_invite_candidate("点这个短链 https://tako.shiroha.tech/i/SHORT_99 下载"),
            Some((
                "https://tako.shiroha.tech/i/SHORT_99".to_string(),
                "SHORT_99".to_string(),
                true
            ))
        );
        // Standalone bare code requires server verification (`is_explicit = false`)
        assert_eq!(
            extract_clipboard_invite_candidate("  TAKO88  "),
            Some(("TAKO88".to_string(), "TAKO88".to_string(), false))
        );

        // Must never mistake 6-digit email OTPs, API keys, JWTs, or random sentences
        assert_eq!(extract_clipboard_invite_candidate("654321"), None);
        assert_eq!(extract_clipboard_invite_candidate("sk-proj-AbCdEf123456"), None);
        assert_eq!(extract_clipboard_invite_candidate("gho_AbCdEf1234567890"), None);
        assert_eq!(extract_clipboard_invite_candidate("eyJhbGciOiJIUzI1NiJ9"), None);
        assert_eq!(
            extract_clipboard_invite_candidate("git commit -m 'fix bug'"),
            None
        );
    }

    #[tokio::test]
    async fn exchange_desktop_token_persists_numeric_get_key_id_and_user_id() {
        use tempfile::TempDir;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let resp_body = if req.starts_with("POST /api/desktop/token ") {
                    r#"{"success":true,"data":{"key":"cr_numeric_id_key"}}"#
                } else if req.starts_with("POST /apiStats/api/get-key-id ") {
                    r#"{"success":true,"data":{"id":9001}}"#
                } else {
                    r#"{"success":false}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut st = read_switch_state(&paths);
        st.base_url = format!("http://{addr}");
        crate::config::save_switch_state(&paths, &st).unwrap();

        exchange_desktop_token(
            &paths,
            &format!("http://{addr}"),
            "code_num",
            "verifier_num",
            "http://127.0.0.1:9999/tako/callback",
        )
        .await
        .unwrap();

        assert_eq!(read_main_api_id(&paths).as_deref(), Some("9001"));
    }
}
