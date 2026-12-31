use crate::cli_tools::{
    detect_tako_cli_engine, find_tako_cli_binary, launch_custom_command_in_terminal_for_paths,
    sync_tako_cli_auth_for_paths,
};
use crate::config::{
    apply_proxy_policy, read_main_api_key, read_switch_state, write_atomic, AppPaths,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

pub const DEFAULT_SEAT_GATEWAY_URL: &str = "https://seat.shiroha.tech";
pub const TAKO_SEATS_WEB_URL: &str = "https://tako.shiroha.tech/seats";
pub const SEAT_ACCESS_DENIED_MSG: &str =
    "当前账号暂未获得云端坐席访问权限，请确认账号状态正常";

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSeatUser {
    pub user_id: i64,
    pub username: String,
    #[serde(default)]
    pub group: String,
    pub remain_cny: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSeatLease {
    pub id: i64,
    pub provider: String,
    pub account_code: String,
    pub slot_no: i64,
    pub auto_switch: bool,
    pub client_kind: String,
    pub status: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSeatSlot {
    pub slot_no: i64,
    pub occupied: bool,
    pub reserved: bool,
    pub is_mine: bool,
    #[serde(default)]
    pub member_badge: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSeatVehicle {
    pub account_code: String,
    pub provider: String,
    pub tier: String,
    pub tier_label: String,
    pub status: String,
    pub visibility: String,
    pub is_exclusive_locked: bool,
    pub is_pinned_by_me: bool,
    pub is_current_lease: bool,
    pub total_units: i64,
    pub sold_units: i64,
    pub available_units: i64,
    pub min_purchase_units: i64,
    pub unit_seat_price_cny: f64,
    pub package_price_cny: f64,
    pub max_carpoolers: i64,
    pub active_carpoolers: i64,
    pub my_purchased_units: i64,
    pub max_devices: i64,
    pub quota_known: bool,
    pub window_5h_pct: f64,
    #[serde(default)]
    pub window_5h_reset_at: String,
    pub window_7d_pct: f64,
    #[serde(default)]
    pub window_7d_reset_at: String,
    #[serde(default)]
    pub claude_5h_pct: Option<f64>,
    #[serde(default)]
    pub claude_7d_pct: Option<f64>,
    #[serde(default)]
    pub my_share_pct: Option<f64>,
    #[serde(default)]
    pub my_usable_5h_pct: Option<f64>,
    #[serde(default)]
    pub my_usable_7d_pct: Option<f64>,
    pub slots: Vec<CloudSeatSlot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSeatSubscription {
    pub id: i64,
    pub order_no: String,
    pub provider: String,
    pub plan_code: String,
    pub seats_purchased: i64,
    pub pro_units_equiv: f64,
    #[serde(default)]
    pub pinned_account_code: String,
    pub exclusive_lock: bool,
    pub price_cny: f64,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudSeatPoolSummary {
    #[serde(default)]
    pub unit_price_cny: f64,
    #[serde(default)]
    pub min_purchase_seats: i64,
    #[serde(default)]
    pub seat_step: i64,
    #[serde(default)]
    pub seats_per_account: i64,
    #[serde(default)]
    pub purchasable: bool,
    #[serde(default)]
    pub max_purchasable_seats: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudSeatAssignedAccount {
    #[serde(default)]
    pub index: i64,
    #[serde(default)]
    pub account_tag: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub tier_label: String,
    #[serde(default)]
    pub assigned_seats: i64,
    #[serde(default)]
    pub total_seats: i64,
    #[serde(default)]
    pub reserved_pct: f64,
    #[serde(default)]
    pub exclusive: bool,
    #[serde(default)]
    pub in_use: bool,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub quota_known: bool,
    #[serde(default)]
    pub my_usable_5h_pct: f64,
    #[serde(default)]
    pub my_usable_7d_pct: f64,
    #[serde(default)]
    pub gemini_usable_5h_pct: f64,
    #[serde(default)]
    pub gemini_usable_7d_pct: f64,
    #[serde(default)]
    pub claude_usable_5h_pct: Option<f64>,
    #[serde(default)]
    pub claude_usable_7d_pct: Option<f64>,
    #[serde(default)]
    pub window_5h_reset_at: String,
    #[serde(default)]
    pub window_7d_reset_at: String,
    #[serde(default)]
    pub claude_5h_reset_at: String,
    #[serde(default)]
    pub claude_7d_reset_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudSeatCombinedQuota {
    #[serde(default)]
    pub account_count: i64,
    #[serde(default)]
    pub quota_known: bool,
    #[serde(default)]
    pub my_usable_5h_pct: f64,
    #[serde(default)]
    pub my_usable_7d_pct: f64,
    #[serde(default)]
    pub gemini_usable_5h_pct: f64,
    #[serde(default)]
    pub gemini_usable_7d_pct: f64,
    #[serde(default)]
    pub claude_usable_5h_pct: Option<f64>,
    #[serde(default)]
    pub claude_usable_7d_pct: Option<f64>,
    #[serde(default)]
    pub next_5h_reset_at: String,
    #[serde(default)]
    pub next_7d_reset_at: String,
    #[serde(default)]
    pub claude_5h_reset_at: String,
    #[serde(default)]
    pub claude_7d_reset_at: String,
    #[serde(default)]
    pub active_seats: i64,
    #[serde(default)]
    pub total_assigned_seats: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudSeatBoundDevice {
    #[serde(default)]
    pub device_tag: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub device_os: String,
    #[serde(default)]
    pub device_os_version: String,
    #[serde(default)]
    pub client_kinds: Vec<String>,
    #[serde(default)]
    pub first_seen_at: String,
    #[serde(default)]
    pub last_active_at: String,
    #[serde(default)]
    pub locked_until: String,
    #[serde(default)]
    pub is_online: bool,
    #[serde(default)]
    pub locked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudSeatMySummary {
    #[serde(default)]
    pub total_seats: i64,
    #[serde(default)]
    pub equivalent_pro_count: i64,
    #[serde(default)]
    pub monthly_devices_used: i64,
    #[serde(default)]
    pub monthly_devices_limit: i64,
    #[serde(default)]
    pub active_devices_used: i64,
    #[serde(default)]
    pub active_devices_limit: i64,
    #[serde(default)]
    pub unbinds_remaining: i64,
    #[serde(default)]
    pub device_cycle_unlock_at: String,
    #[serde(default)]
    pub usable_5h_pct: f64,
    #[serde(default)]
    pub usable_7d_pct: f64,
    #[serde(default)]
    pub has_active_lease: bool,
    #[serde(default)]
    pub auto_switch_enabled: bool,
    #[serde(default)]
    pub cycle_expires_at: String,
    #[serde(default)]
    pub cycle_days_left: i64,
    #[serde(default)]
    pub cycle_used_cny: f64,
    #[serde(default)]
    pub combined_quota: Option<CloudSeatCombinedQuota>,
    #[serde(default)]
    pub assigned_accounts: Vec<CloudSeatAssignedAccount>,
    #[serde(default)]
    pub bound_devices: Vec<CloudSeatBoundDevice>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudSeatUsageTelemetry {
    #[serde(default)]
    pub cycle_cost_cny: f64,
    #[serde(default)]
    pub window_5h_cny: f64,
    #[serde(default)]
    pub today_cost_cny: f64,
    #[serde(default)]
    pub last_7d_cost_cny: f64,
    #[serde(default)]
    pub today_requests: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSeatsSnapshot {
    pub allowed: bool,
    pub gateway_url: String,
    pub seats_web_url: String,
    pub tako_cli_installed: bool,
    pub tako_cli_version: Option<String>,
    #[serde(default = "default_true")]
    pub seat_runtime_ready: bool,
    pub user: Option<CloudSeatUser>,
    #[serde(default)]
    pub active_leases: Vec<CloudSeatLease>,
    #[serde(default)]
    pub vehicles: Vec<CloudSeatVehicle>,
    #[serde(default)]
    pub active_subscriptions: Vec<CloudSeatSubscription>,
    #[serde(default)]
    pub pool_summary: Option<CloudSeatPoolSummary>,
    #[serde(default)]
    pub my_summary: Option<CloudSeatMySummary>,
    #[serde(default)]
    pub usage_telemetry: Option<CloudSeatUsageTelemetry>,
}

impl CloudSeatsSnapshot {
    pub fn denied(gateway_url: &str, tako_cli_installed: bool, tako_cli_version: Option<String>) -> Self {
        Self {
            allowed: false,
            gateway_url: gateway_url.to_string(),
            seats_web_url: TAKO_SEATS_WEB_URL.to_string(),
            tako_cli_installed,
            tako_cli_version,
            seat_runtime_ready: true,
            user: None,
            active_leases: Vec::new(),
            vehicles: Vec::new(),
            active_subscriptions: Vec::new(),
            pool_summary: None,
            my_summary: None,
            usage_telemetry: None,
        }
    }
}

fn strip_bonjour_collision_suffix(s: &str) -> &str {
    if let Some((prefix, tail)) = s.rsplit_once('-') {
        if !prefix.is_empty()
            && (1..=3).contains(&tail.len())
            && tail.bytes().all(|b| b.is_ascii_digit())
        {
            return prefix;
        }
    }
    s
}

pub fn normalize_hardware_host(host: &str) -> String {
    let h = host.trim().to_ascii_lowercase();
    let without_local = h.strip_suffix(".local").unwrap_or(&h);
    strip_bonjour_collision_suffix(without_local).to_string()
}

fn normalize_hardware_arch(arch: &str) -> String {
    match arch.trim().to_ascii_lowercase().as_str() {
        "x64" | "x86_64" | "amd64" => "amd64".to_string(),
        "aarch64" | "arm64" => "arm64".to_string(),
        other => other.to_string(),
    }
}

/// Canonical cross-client hardware fingerprint ("hw-<32hex>") identical to tako-agy (Go)
/// and tako-dev/cli (TypeScript) so CLI / Tako Switch / multi-window on one machine share 1 bound device.
pub fn format_canonical_hardware_id(
    os_name: &str,
    raw_hardware_uuid: &str,
    host: &str,
    arch: &str,
) -> String {
    let norm_os = match os_name.trim().to_ascii_lowercase().as_str() {
        "win32" | "windows" => "windows".to_string(),
        other => other.to_string(),
    };
    let raw_hw = raw_hardware_uuid.trim().to_ascii_lowercase();
    let input = if !raw_hw.is_empty() {
        format!("tako-hw-v1|{norm_os}|{raw_hw}")
    } else {
        format!(
            "tako-hw-v1|{norm_os}|fallback|{}|{}",
            normalize_hardware_host(host),
            normalize_hardware_arch(arch)
        )
    };
    let digest = Sha256::digest(input.as_bytes());
    format!("hw-{}", hex::encode(&digest[..16]))
}

pub fn hardware_id_cache_path(paths: &AppPaths) -> PathBuf {
    paths.tako_dir.join("agy-seat").join("hardware-id.json")
}

fn is_valid_canonical_hw_id(s: &str) -> bool {
    let Some(hex_part) = s.strip_prefix("hw-") else {
        return false;
    };
    hex_part.len() == 32 && hex_part.bytes().all(|b| b.is_ascii_hexdigit())
}

fn canonical_os_label() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "windows",
        other => other,
    }
}

fn probe_system_hostname(paths: &AppPaths) -> String {
    if let Ok(h) = std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME")) {
        let t = h.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if !paths.is_test {
        #[cfg(target_os = "macos")]
        {
            if let Ok(out) = crate::win_quiet::quiet(std::process::Command::new("/usr/sbin/scutil"))
                .args(["--get", "LocalHostName"])
                .output()
            {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if !s.is_empty() {
                        return s;
                    }
                }
            }
        }
        if let Ok(out) = crate::win_quiet::quiet(std::process::Command::new("hostname")).output() {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return s;
                }
            }
        }
    }
    "tako-host".to_string()
}

fn probe_system_hardware_uuid() -> String {
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = crate::win_quiet::quiet(std::process::Command::new("/usr/sbin/ioreg"))
            .args(["-rd1", "-c", "IOPlatformExpertDevice"])
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if line.contains("IOPlatformUUID") {
                    if let Some(val) = line.split('"').nth(3) {
                        let trimmed = val.trim();
                        if !trimmed.is_empty() {
                            return trimmed.to_string();
                        }
                    }
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        for p in ["/etc/machine-id", "/var/lib/dbus/machine-id"] {
            if let Ok(raw) = fs::read_to_string(p) {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
        use winreg::RegKey;
        if let Ok(key) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(
            "SOFTWARE\\Microsoft\\Cryptography",
            KEY_READ | KEY_WOW64_64KEY,
        ) {
            if let Ok(guid) = key.get_value::<String, _>("MachineGuid") {
                let trimmed = guid.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
    }
    String::new()
}

fn detect_system_hostname_and_uuid(paths: &AppPaths) -> (String, String) {
    let host = probe_system_hostname(paths);
    if paths.is_test {
        return (host, String::new());
    }
    let mut uuid = probe_system_hardware_uuid();
    if uuid.is_empty() {
        std::thread::sleep(Duration::from_millis(50));
        uuid = probe_system_hardware_uuid();
    }
    (host, uuid)
}

fn now_utc_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

/// Reads or atomically persists `~/.tako/agy-seat/hardware-id.json` (`0600` on Unix)
/// so Rust (`tako-switch`) and TypeScript (`tako-cli v0.3.105+`) share 100% identical `hw-<32hex>`.
pub fn resolve_or_persist_hardware_id_with(
    paths: &AppPaths,
    os_name: &str,
    raw_uuid: &str,
    host: &str,
    arch: &str,
) -> Result<String, String> {
    let cache_path = hardware_id_cache_path(paths);
    let norm_os = match os_name.trim().to_ascii_lowercase().as_str() {
        "win32" | "windows" => "windows".to_string(),
        "macos" => "darwin".to_string(),
        other => other.to_string(),
    };

    let mut effective_uuid = raw_uuid.trim().to_string();
    let mut cached_match: Option<(String, String)> = None;
    if let Ok(raw_json) = fs::read_to_string(&cache_path) {
        if let Ok(val) = serde_json::from_str::<Value>(&raw_json) {
            let ver_ok = val.get("version").and_then(Value::as_i64) == Some(1);
            let plat_ok = val.get("platform").and_then(Value::as_str) == Some(norm_os.as_str());
            if ver_ok && plat_ok {
                let cached_uuid = val
                    .get("raw_uuid")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let cached_hw = val
                    .get("device_hardware_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| is_valid_canonical_hw_id(s))
                    .map(str::to_string);
                if let (Some(u), Some(h)) = (cached_uuid.as_ref(), cached_hw.as_ref()) {
                    cached_match = Some((u.clone(), h.clone()));
                }
                if effective_uuid.is_empty() {
                    if let Some(u) = cached_uuid {
                        effective_uuid = u;
                    }
                }
                if effective_uuid.is_empty() {
                    for key in ["hardware_id", "device_hardware_id"] {
                        if let Some(hw) = val.get(key).and_then(Value::as_str).map(str::trim) {
                            if is_valid_canonical_hw_id(hw) {
                                return Ok(hw.to_string());
                            }
                        }
                    }
                }
            }
        }
    }

    let hw_id = format_canonical_hardware_id(&norm_os, &effective_uuid, host, arch);
    if effective_uuid.is_empty() {
        return Ok(hw_id);
    }
    if let Some((ref c_uuid, ref c_hw)) = cached_match {
        if c_uuid == &effective_uuid && c_hw == &hw_id {
            return Ok(hw_id);
        }
    }
    let payload = json!({
        "version": 1,
        "hardware_id": hw_id,
        "device_hardware_id": hw_id,
        "platform": norm_os,
        "raw_uuid": effective_uuid,
        "updated_at": now_utc_rfc3339(),
    });
    let serialized = format!(
        "{}\n",
        serde_json::to_string_pretty(&payload)
            .map_err(|e| format!("序列化 hardware-id.json 失败: {e}"))?
    );
    write_atomic(&cache_path, serialized.as_bytes(), true)?;
    Ok(hw_id)
}

pub fn resolve_or_persist_hardware_id(paths: &AppPaths) -> Result<String, String> {
    let (host, raw_uuid) = detect_system_hostname_and_uuid(paths);
    resolve_or_persist_hardware_id_with(
        paths,
        canonical_os_label(),
        &raw_uuid,
        &host,
        std::env::consts::ARCH,
    )
}

fn resolve_gateway_url(override_url: Option<&str>) -> String {
    if let Some(raw) = override_url {
        let trimmed = raw.trim().trim_end_matches('/');
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Ok(env_url) = std::env::var("TAKO_SEAT_GATEWAY_URL") {
        let trimmed = env_url.trim().trim_end_matches('/');
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    DEFAULT_SEAT_GATEWAY_URL.to_string()
}

fn build_seat_http_client(paths: &AppPaths, timeout: Duration) -> Result<reqwest::Client, String> {
    let builder = reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none());
    let state = read_switch_state(paths);
    let builder = apply_proxy_policy(builder, state.bypass_system_proxy);
    builder
        .build()
        .map_err(|e| format!("初始化云端坐席网络客户端失败: {e}"))
}

async fn check_access_remote(
    client: &reqwest::Client,
    gateway_url: &str,
    api_key: &str,
) -> bool {
    let url = format!("{gateway_url}/api/v1/carpool/access");
    let resp = match client
        .get(&url)
        .bearer_auth(api_key)
        .header("Accept", "application/json")
        .send()
        .await
    {
        Ok(r) => r,
        Err(_) => return false,
    };
    if !resp.status().is_success() {
        return false;
    }
    let body: Value = match resp.json().await {
        Ok(v) => v,
        Err(_) => return false,
    };
    body.get("ok").and_then(Value::as_bool).unwrap_or(false)
        && body.get("allowed").and_then(Value::as_bool).unwrap_or(false)
}

fn parse_vehicle(v: &Value) -> Option<CloudSeatVehicle> {
    let account_code = v.get("account_code")?.as_str()?.trim().to_string();
    if account_code.is_empty() {
        return None;
    }
    let pro_units = v.get("pro_units").and_then(Value::as_i64).unwrap_or(1).max(1);
    let total_units = v
        .get("total_units")
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)
        .unwrap_or(pro_units);
    let sold_units = v.get("sold_units").and_then(Value::as_i64).unwrap_or(0).max(0);
    let available_units = v
        .get("available_units")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| (total_units - sold_units).max(0))
        .max(0);
    let max_seats = v.get("max_seats").and_then(Value::as_i64).unwrap_or(3).max(1);
    let max_carpoolers = v
        .get("max_carpoolers")
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)
        .unwrap_or(max_seats);
    let active_seats = v.get("active_seats").and_then(Value::as_i64).unwrap_or(0).max(0);
    let reserved_seats = v.get("reserved_seats").and_then(Value::as_i64).unwrap_or(0).max(0);
    let active_carpoolers = v
        .get("active_carpoolers")
        .and_then(Value::as_i64)
        .unwrap_or(active_seats + reserved_seats)
        .max(0);
    let min_purchase_units = v
        .get("min_purchase_units")
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)
        .unwrap_or(if total_units >= 20 { 5 } else { 1 });

    let slots = v
        .get("slots")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    Some(CloudSeatSlot {
                        slot_no: s.get("slot_no")?.as_i64()?,
                        occupied: s.get("occupied").and_then(Value::as_bool).unwrap_or(false),
                        reserved: s.get("reserved").and_then(Value::as_bool).unwrap_or(false),
                        is_mine: s.get("is_mine").and_then(Value::as_bool).unwrap_or(false),
                        member_badge: s
                            .get("member_badge")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    Some(CloudSeatVehicle {
        account_code,
        provider: v
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("gemini")
            .to_string(),
        tier: v
            .get("tier")
            .and_then(Value::as_str)
            .unwrap_or("ultra_20")
            .to_string(),
        tier_label: v
            .get("tier_label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        status: v
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("active")
            .to_string(),
        visibility: v
            .get("visibility")
            .and_then(Value::as_str)
            .unwrap_or("public")
            .to_string(),
        is_exclusive_locked: v
            .get("is_exclusive_locked")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        is_pinned_by_me: v
            .get("is_pinned_by_me")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        is_current_lease: v
            .get("is_current_lease")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        total_units,
        sold_units,
        available_units,
        min_purchase_units,
        unit_seat_price_cny: v
            .get("unit_seat_price_cny")
            .and_then(Value::as_f64)
            .filter(|&p| p > 0.0)
            .unwrap_or(75.0),
        package_price_cny: v
            .get("package_price_cny")
            .and_then(Value::as_f64)
            .unwrap_or((total_units as f64) * 75.0),
        max_carpoolers,
        active_carpoolers,
        my_purchased_units: v
            .get("my_purchased_units")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0),
        max_devices: v
            .get("max_devices")
            .and_then(Value::as_i64)
            .filter(|&d| d > 0)
            .unwrap_or(8),
        quota_known: v
            .get("quota_known")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        window_5h_pct: v
            .get("window_5h_pct")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        window_5h_reset_at: v
            .get("window_5h_reset_at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        window_7d_pct: v
            .get("window_7d_pct")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        window_7d_reset_at: v
            .get("window_7d_reset_at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        claude_5h_pct: v
            .get("claude_5h_pct")
            .and_then(Value::as_f64)
            .filter(|&x| x >= 0.0),
        claude_7d_pct: v
            .get("claude_7d_pct")
            .and_then(Value::as_f64)
            .filter(|&x| x >= 0.0),
        my_share_pct: v.get("my_share_pct").and_then(Value::as_f64),
        my_usable_5h_pct: v.get("my_usable_5h_pct").and_then(Value::as_f64),
        my_usable_7d_pct: v.get("my_usable_7d_pct").and_then(Value::as_f64),
        slots,
    })
}

fn parse_lease(v: &Value) -> Option<CloudSeatLease> {
    Some(CloudSeatLease {
        id: v.get("id")?.as_i64()?,
        provider: v
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("gemini")
            .to_string(),
        account_code: v
            .get("account_code")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        slot_no: v.get("slot_no").and_then(Value::as_i64).unwrap_or(1),
        auto_switch: v
            .get("auto_switch")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        client_kind: v
            .get("client_kind")
            .and_then(Value::as_str)
            .unwrap_or("agy-cli")
            .to_string(),
        status: v
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("active")
            .to_string(),
        expires_at: v
            .get("expires_at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

fn parse_subscription(v: &Value) -> Option<CloudSeatSubscription> {
    Some(CloudSeatSubscription {
        id: v.get("id")?.as_i64()?,
        order_no: v
            .get("order_no")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        provider: v
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("gemini")
            .to_string(),
        plan_code: v
            .get("plan_code")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        seats_purchased: v
            .get("seats_purchased")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        pro_units_equiv: v
            .get("pro_units_equiv")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        pinned_account_code: v
            .get("pinned_account_code")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        exclusive_lock: v
            .get("exclusive_lock")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        price_cny: v.get("price_cny").and_then(Value::as_f64).unwrap_or(0.0),
        expires_at: v
            .get("expires_at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

/// Strictly fail-closed snapshot loader: non-whitelisted or unauthenticated users
/// always receive `allowed: false` with empty seat collections.
pub async fn get_cloud_seats_snapshot_for_paths(
    paths: &AppPaths,
    gateway_override: Option<&str>,
) -> CloudSeatsSnapshot {
    let gateway_url = resolve_gateway_url(gateway_override);
    let cli_info = detect_tako_cli_engine(paths);
    let seat_runtime_ready = crate::module_host::is_seat_runtime_ready(paths);
    let make_denied = || CloudSeatsSnapshot {
        seat_runtime_ready,
        ..CloudSeatsSnapshot::denied(&gateway_url, cli_info.installed, cli_info.version.clone())
    };
    let Some(api_key) = read_main_api_key(paths) else {
        return make_denied();
    };
    if paths.is_test && gateway_override.is_none() {
        return make_denied();
    }

    let Ok(access_client) = build_seat_http_client(paths, Duration::from_secs(5)) else {
        return make_denied();
    };
    if !check_access_remote(&access_client, &gateway_url, &api_key).await {
        return make_denied();
    }

    let Ok(hall_client) = build_seat_http_client(paths, Duration::from_secs(12)) else {
        return CloudSeatsSnapshot {
            allowed: true,
            ..make_denied()
        };
    };

    let hall_url = format!("{gateway_url}/api/v1/carpool/hall");
    let hall_val: Option<Value> = match hall_client
        .get(&hall_url)
        .bearer_auth(&api_key)
        .header("Accept", "application/json")
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => resp.json::<Value>().await.ok(),
        _ => None,
    };

    let mut user = None;
    let mut active_leases = Vec::new();
    let mut vehicles = Vec::new();
    let mut active_subscriptions = Vec::new();
    let mut pool_summary = None;
    let mut my_summary = None;
    let mut usage_telemetry = None;

    if let Some(hall) = hall_val {
        if let Some(ps) = hall.get("pool_summary") {
            pool_summary = parse_pool_summary(ps);
        }
        if let Some(u) = hall.get("user") {
            if let Some(uid) = u.get("user_id").and_then(Value::as_i64) {
                user = Some(CloudSeatUser {
                    user_id: uid,
                    username: u
                        .get("username")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    group: u
                        .get("group")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    remain_cny: u.get("remain_cny").and_then(Value::as_f64).unwrap_or(0.0),
                });
            }
        }
        if let Some(arr) = hall.get("active_leases").and_then(Value::as_array) {
            active_leases = arr.iter().filter_map(parse_lease).collect();
        }
        if let Some(arr) = hall.get("vehicles").and_then(Value::as_array) {
            vehicles = arr.iter().filter_map(parse_vehicle).collect();
        }
        if let Some(tel) = hall.get("telemetry") {
            let subs_arr = tel
                .get("active_subscriptions")
                .and_then(Value::as_array)
                .or_else(|| tel.get("subscriptions").and_then(Value::as_array));
            if let Some(arr) = subs_arr {
                active_subscriptions = arr.iter().filter_map(parse_subscription).collect();
            }
            let cycle_cost = tel
                .get("cycle")
                .and_then(|c| c.get("cost_cny"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let today_cost = tel
                .get("today")
                .and_then(|c| c.get("cost_cny"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let today_reqs = tel
                .get("today")
                .and_then(|c| c.get("requests"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let last_7d_cost = tel
                .get("last_7d")
                .and_then(|c| c.get("cost_cny"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let w5h_cost = tel
                .get("window_5h_cny")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            usage_telemetry = Some(CloudSeatUsageTelemetry {
                cycle_cost_cny: cycle_cost,
                window_5h_cny: w5h_cost,
                today_cost_cny: today_cost,
                last_7d_cost_cny: last_7d_cost,
                today_requests: today_reqs,
            });
        }
        if let Some(ms) = hall.get("my_summary") {
            my_summary = parse_my_summary(ms);
        }
    }

    CloudSeatsSnapshot {
        allowed: true,
        gateway_url,
        seats_web_url: TAKO_SEATS_WEB_URL.to_string(),
        tako_cli_installed: cli_info.installed,
        tako_cli_version: cli_info.version,
        seat_runtime_ready,
        user,
        active_leases,
        vehicles,
        active_subscriptions,
        pool_summary,
        my_summary,
        usage_telemetry,
    }
}

fn parse_pool_summary(v: &Value) -> Option<CloudSeatPoolSummary> {
    let obj = v.as_object()?;
    let target = if obj.contains_key("unit_price_cny")
        || obj.contains_key("seats_per_account")
        || obj.contains_key("purchasable")
    {
        v
    } else {
        obj.get("gemini").or_else(|| obj.values().next())?
    };
    if !target.is_object() {
        return None;
    }
    Some(CloudSeatPoolSummary {
        unit_price_cny: target
            .get("unit_price_cny")
            .and_then(Value::as_f64)
            .filter(|&p| p > 0.0)
            .unwrap_or(75.0),
        min_purchase_seats: target
            .get("min_purchase_seats")
            .and_then(Value::as_i64)
            .filter(|&n| n > 0)
            .unwrap_or(1),
        seat_step: target
            .get("seat_step")
            .and_then(Value::as_i64)
            .filter(|&n| n > 0)
            .unwrap_or(1),
        seats_per_account: target
            .get("seats_per_account")
            .and_then(Value::as_i64)
            .filter(|&n| n > 0)
            .unwrap_or(20),
        purchasable: target
            .get("purchasable")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        max_purchasable_seats: target
            .get("max_purchasable_seats")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0),
    })
}

fn parse_my_summary(v: &Value) -> Option<CloudSeatMySummary> {
    if !v.is_object() {
        return None;
    }
    let summary_total_seats = v.get("total_seats").and_then(Value::as_i64).unwrap_or(0);
    let combined_quota = v.get("combined_quota").and_then(|c| {
        if !c.is_object() {
            return None;
        }
        let my_5h = c.get("my_usable_5h_pct").and_then(Value::as_f64).unwrap_or(-1.0);
        let my_7d = c.get("my_usable_7d_pct").and_then(Value::as_f64).unwrap_or(-1.0);
        Some(CloudSeatCombinedQuota {
            account_count: c.get("account_count").and_then(Value::as_i64).unwrap_or(0),
            quota_known: c.get("quota_known").and_then(Value::as_bool).unwrap_or(false),
            my_usable_5h_pct: my_5h,
            my_usable_7d_pct: my_7d,
            gemini_usable_5h_pct: c
                .get("gemini_usable_5h_pct")
                .and_then(Value::as_f64)
                .unwrap_or(my_5h),
            gemini_usable_7d_pct: c
                .get("gemini_usable_7d_pct")
                .and_then(Value::as_f64)
                .unwrap_or(my_7d),
            claude_usable_5h_pct: c
                .get("claude_usable_5h_pct")
                .or_else(|| c.get("claude_5h_pct"))
                .and_then(Value::as_f64)
                .filter(|&x| x >= 0.0),
            claude_usable_7d_pct: c
                .get("claude_usable_7d_pct")
                .or_else(|| c.get("claude_7d_pct"))
                .and_then(Value::as_f64)
                .filter(|&x| x >= 0.0),
            next_5h_reset_at: c
                .get("next_5h_reset_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            next_7d_reset_at: c
                .get("next_7d_reset_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            claude_5h_reset_at: c
                .get("claude_5h_reset_at")
                .or_else(|| c.get("next_claude_5h_reset_at"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            claude_7d_reset_at: c
                .get("claude_7d_reset_at")
                .or_else(|| c.get("next_claude_7d_reset_at"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            active_seats: c.get("active_seats").and_then(Value::as_i64).unwrap_or(0),
            total_assigned_seats: c
                .get("total_assigned_seats")
                .and_then(Value::as_i64)
                .unwrap_or(summary_total_seats),
        })
    });
    let assigned_accounts = v
        .get("assigned_accounts")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    if !a.is_object() {
                        return None;
                    }
                    let my_5h = a.get("my_usable_5h_pct").and_then(Value::as_f64).unwrap_or(-1.0);
                    let my_7d = a.get("my_usable_7d_pct").and_then(Value::as_f64).unwrap_or(-1.0);
                    Some(CloudSeatAssignedAccount {
                        index: a.get("index").and_then(Value::as_i64).unwrap_or(0),
                        account_tag: a.get("account_tag").and_then(Value::as_str).unwrap_or("").to_string(),
                        provider: a.get("provider").and_then(Value::as_str).unwrap_or("gemini").to_string(),
                        tier_label: a.get("tier_label").and_then(Value::as_str).unwrap_or("").to_string(),
                        assigned_seats: a.get("assigned_seats").and_then(Value::as_i64).unwrap_or(0),
                        total_seats: a.get("total_seats").and_then(Value::as_i64).unwrap_or(20),
                        reserved_pct: a.get("reserved_pct").and_then(Value::as_f64).unwrap_or(0.0),
                        exclusive: a.get("exclusive").and_then(Value::as_bool).unwrap_or(false),
                        in_use: a
                            .get("in_use")
                            .or_else(|| a.get("is_current_lease"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        status: a.get("status").and_then(Value::as_str).unwrap_or("active").to_string(),
                        quota_known: a.get("quota_known").and_then(Value::as_bool).unwrap_or(false),
                        my_usable_5h_pct: my_5h,
                        my_usable_7d_pct: my_7d,
                        gemini_usable_5h_pct: a
                            .get("gemini_usable_5h_pct")
                            .and_then(Value::as_f64)
                            .unwrap_or(my_5h),
                        gemini_usable_7d_pct: a
                            .get("gemini_usable_7d_pct")
                            .and_then(Value::as_f64)
                            .unwrap_or(my_7d),
                        claude_usable_5h_pct: a
                            .get("claude_usable_5h_pct")
                            .or_else(|| a.get("claude_5h_pct"))
                            .and_then(Value::as_f64)
                            .filter(|&x| x >= 0.0),
                        claude_usable_7d_pct: a
                            .get("claude_usable_7d_pct")
                            .or_else(|| a.get("claude_7d_pct"))
                            .and_then(Value::as_f64)
                            .filter(|&x| x >= 0.0),
                        window_5h_reset_at: a.get("window_5h_reset_at").and_then(Value::as_str).unwrap_or("").to_string(),
                        window_7d_reset_at: a.get("window_7d_reset_at").and_then(Value::as_str).unwrap_or("").to_string(),
                        claude_5h_reset_at: a.get("claude_5h_reset_at").and_then(Value::as_str).unwrap_or("").to_string(),
                        claude_7d_reset_at: a.get("claude_7d_reset_at").and_then(Value::as_str).unwrap_or("").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let bound_devices = v
        .get("bound_devices")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|d| {
                    if !d.is_object() {
                        return None;
                    }
                    let client_kinds = d
                        .get("client_kinds")
                        .and_then(Value::as_array)
                        .map(|ks| {
                            ks.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    Some(CloudSeatBoundDevice {
                        device_tag: d.get("device_tag").and_then(Value::as_str).unwrap_or("").to_string(),
                        device_name: d.get("device_name").and_then(Value::as_str).unwrap_or("").to_string(),
                        device_os: d.get("device_os").and_then(Value::as_str).unwrap_or("").to_string(),
                        device_os_version: d.get("device_os_version").and_then(Value::as_str).unwrap_or("").to_string(),
                        client_kinds,
                        first_seen_at: d.get("first_seen_at").and_then(Value::as_str).unwrap_or("").to_string(),
                        last_active_at: d.get("last_active_at").and_then(Value::as_str).unwrap_or("").to_string(),
                        locked_until: d.get("locked_until").and_then(Value::as_str).unwrap_or("").to_string(),
                        is_online: d.get("is_online").and_then(Value::as_bool).unwrap_or(false),
                        locked: d.get("locked").and_then(Value::as_bool).unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    Some(CloudSeatMySummary {
        total_seats: v.get("total_seats").and_then(Value::as_i64).unwrap_or(0),
        equivalent_pro_count: v.get("equivalent_pro_count").and_then(Value::as_i64).unwrap_or(0),
        monthly_devices_used: v.get("monthly_devices_used").and_then(Value::as_i64).unwrap_or(0),
        monthly_devices_limit: v.get("monthly_devices_limit").and_then(Value::as_i64).unwrap_or(3),
        active_devices_used: v.get("active_devices_used").and_then(Value::as_i64).unwrap_or(0),
        active_devices_limit: v.get("active_devices_limit").and_then(Value::as_i64).unwrap_or(2),
        unbinds_remaining: v.get("unbinds_remaining").and_then(Value::as_i64).unwrap_or(0),
        device_cycle_unlock_at: v.get("device_cycle_unlock_at").and_then(Value::as_str).unwrap_or("").to_string(),
        usable_5h_pct: v.get("usable_5h_pct").and_then(Value::as_f64).unwrap_or(-1.0),
        usable_7d_pct: v.get("usable_7d_pct").and_then(Value::as_f64).unwrap_or(-1.0),
        has_active_lease: v.get("has_active_lease").and_then(Value::as_bool).unwrap_or(false),
        auto_switch_enabled: v.get("auto_switch_enabled").and_then(Value::as_bool).unwrap_or(true),
        cycle_expires_at: v.get("cycle_expires_at").and_then(Value::as_str).unwrap_or("").to_string(),
        cycle_days_left: v.get("cycle_days_left").and_then(Value::as_i64).unwrap_or(0),
        cycle_used_cny: v.get("cycle_used_cny").and_then(Value::as_f64).unwrap_or(0.0),
        combined_quota,
        assigned_accounts,
        bound_devices,
    })
}

fn sanitize_account_code(raw: Option<String>) -> Option<String> {
    let trimmed = raw?.trim().to_string();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return None;
    }
    if trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        Some(trimmed)
    } else {
        None
    }
}

fn quote_posix_arg(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn quote_powershell_arg(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn build_cloud_seat_cli_shell_command(
    program: &std::path::Path,
    prefix_args: &[String],
    account_code: Option<&str>,
    gateway_url: &str,
    windows_ps: bool,
) -> String {
    let mut tokens: Vec<String> = Vec::new();
    tokens.push(program.to_string_lossy().to_string());
    if prefix_args.is_empty() {
        tokens.extend(["agy".into(), "seat".into()]);
    } else {
        tokens.extend(prefix_args.iter().cloned());
    }
    tokens.extend(["start".into(), "cli".into(), "--restore-on-exit".into()]);
    if let Some(code) = account_code {
        tokens.push("--account".into());
        tokens.push(code.to_string());
    }
    if gateway_url != DEFAULT_SEAT_GATEWAY_URL {
        tokens.push("--gateway".into());
        tokens.push(gateway_url.to_string());
    }
    if windows_ps {
        let quoted: Vec<String> = tokens.iter().map(|t| quote_powershell_arg(t)).collect();
        format!("& {}", quoted.join(" "))
    } else {
        tokens
            .iter()
            .map(|t| quote_posix_arg(t))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

pub async fn launch_cloud_seat_session_for_paths(
    paths: &AppPaths,
    target: String,
    account_code: Option<String>,
    gateway_override: Option<&str>,
) -> Result<String, String> {
    let gateway_url = resolve_gateway_url(gateway_override);
    let api_key = read_main_api_key(paths).ok_or_else(|| "请先登录 Tako 账号".to_string())?;
    let client = build_seat_http_client(paths, Duration::from_secs(5))?;
    if !check_access_remote(&client, &gateway_url, &api_key).await {
        return Err(SEAT_ACCESS_DENIED_MSG.to_string());
    }

    let _ = resolve_or_persist_hardware_id(paths);
    let clean_account = sanitize_account_code(account_code);
    let normalized = target.trim().to_ascii_lowercase();

    match normalized.as_str() {
        "ide" | "hub" | "desktop" => {
            let seat_client = match normalized.as_str() {
                "hub" => "hub",
                _ => "ide",
            };
            let (program, prefix_args) =
                crate::module_host::resolve_cloud_seat_runner(paths).await?;
            let mut args = vec![
                "agy".to_string(),
                "seat".to_string(),
                "start".to_string(),
                seat_client.to_string(),
                "--restore-on-exit".to_string(),
                "--detach-desktop".to_string(),
                "--json".to_string(),
            ];
            if let Some(code) = clean_account.as_deref() {
                args.push("--account".to_string());
                args.push(code.to_string());
            }
            if gateway_url != DEFAULT_SEAT_GATEWAY_URL {
                args.push("--gateway".to_string());
                args.push(gateway_url);
            }
            let out =
                exec_cloud_seat_runner_json(paths, &program, &prefix_args, args, &api_key).await?;
            let flavor = out.get("flavor").and_then(Value::as_str);
            let app_label = if flavor == Some("antigravity-ide")
                || (flavor.is_none() && seat_client == "ide")
            {
                "Antigravity IDE"
            } else {
                "Antigravity 桌面版"
            };
            let node_label = out
                .get("account_code")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(mask_seat_node_label)
                .or_else(|| clean_account.as_deref().map(mask_seat_node_label));
            Ok(match node_label {
                Some(tag) => format!("已以云端坐席模式启动 {app_label}（节点 {tag}）"),
                None => format!("已以云端坐席模式启动 {app_label}（自动优选高额度节点）"),
            })
        }
        "cli" => {
            let (program, prefix_args) =
                crate::module_host::resolve_cloud_seat_runner(paths).await?;
            // Ensure Tako CLI auth is synced before opening interactive terminal (never leak API key into shell history).
            let _ = sync_tako_cli_auth_for_paths(paths);
            let shell_cmd = build_cloud_seat_cli_shell_command(
                &program,
                &prefix_args,
                clean_account.as_deref(),
                &gateway_url,
                cfg!(windows),
            );
            launch_custom_command_in_terminal_for_paths(paths, &shell_cmd, None)?;
            Ok("已在终端启动 Antigravity 云端坐席 CLI".to_string())
        }
        "tui" => {
            if find_tako_cli_binary(paths).is_none() {
                crate::module_host::ensure_tako_cli_on_demand(paths).await?;
            }
            let _ = sync_tako_cli_auth_for_paths(paths);
            launch_custom_command_in_terminal_for_paths(paths, "tako agy seat", None)?;
            Ok("已在终端打开云端坐席交互式 TUI（tako agy seat）".to_string())
        }
        _ => Err(format!("不支持的云端坐席启动目标: {target}")),
    }
}

fn mask_seat_node_label(code: &str) -> String {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return "最优云端节点".to_string();
    }
    if trimmed.contains("••") {
        return trimmed.to_string();
    }
    let hex = crate::module_host::sha256_hex(trimmed.as_bytes());
    format!("U20-••{}", &hex[..4].to_ascii_uppercase())
}

fn strip_ansi_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    while let Some(ch) = chars.next() {
                        if ('@'..='~').contains(&ch) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(ch) = chars.next() {
                        if ch == '\x07' {
                            break;
                        }
                        if ch == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn clean_seat_error_text(raw: &str) -> String {
    let stripped = strip_ansi_codes(raw);
    let trimmed = stripped.trim();
    trimmed
        .strip_prefix('✗')
        .or_else(|| trimmed.strip_prefix('✖'))
        .map(str::trim)
        .unwrap_or(trimmed)
        .to_string()
}

fn parse_seat_runner_json(raw: &str) -> Option<Value> {
    let cleaned = strip_ansi_codes(raw);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return Some(val);
    }
    for line in trimmed.lines().rev() {
        let line = line.trim();
        if line.starts_with('{') && line.ends_with('}') {
            if let Ok(val) = serde_json::from_str::<Value>(line) {
                return Some(val);
            }
        }
    }
    None
}

fn extract_json_error_message(val: &Value) -> Option<String> {
    val.get("error")
        .and_then(Value::as_str)
        .or_else(|| val.get("message").and_then(Value::as_str))
        .map(clean_seat_error_text)
        .filter(|s| !s.is_empty())
}

async fn exec_cloud_seat_runner_json(
    paths: &AppPaths,
    program: &std::path::Path,
    prefix_args: &[String],
    args: Vec<String>,
    api_key: &str,
) -> Result<Value, String> {
    let mut std_cmd = crate::win_quiet::quiet(std::process::Command::new(program));
    std_cmd
        .args(prefix_args)
        .args(&args)
        .env("TAKO_SEAT_API_KEY", api_key)
        .env("TAKO_HOME", &paths.tako_dir)
        .env("TAKO_NO_PAUSE_ON_ERROR", "1")
        .stdin(Stdio::null());
    if paths.is_test {
        std_cmd.env("HOME", &paths.home);
    }
    let mut cmd = tokio::process::Command::from(std_cmd);
    cmd.kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(25), cmd.output())
        .await
        .map_err(|_| "执行云端坐席运行时指令超时（25s）".to_string())?
        .map_err(|e| format!("执行云端坐席运行时指令失败: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let parsed_stdout = parse_seat_runner_json(&stdout);
    let parsed_stderr = parse_seat_runner_json(&stderr);
    if !output.status.success() {
        let msg = parsed_stdout
            .as_ref()
            .and_then(extract_json_error_message)
            .or_else(|| parsed_stderr.as_ref().and_then(extract_json_error_message))
            .or_else(|| {
                let cleaned = clean_seat_error_text(&stderr);
                if cleaned.is_empty() {
                    None
                } else {
                    Some(cleaned)
                }
            })
            .or_else(|| {
                let cleaned = clean_seat_error_text(&stdout);
                if cleaned.is_empty() {
                    None
                } else {
                    Some(cleaned)
                }
            })
            .unwrap_or_else(|| "云端坐席指令执行失败".to_string());
        return Err(msg);
    }
    Ok(parsed_stdout.unwrap_or(Value::Null))
}

pub async fn run_cloud_seat_action_for_paths(
    paths: &AppPaths,
    action: String,
    account_code: Option<String>,
    gateway_override: Option<&str>,
) -> Result<String, String> {
    let gateway_url = resolve_gateway_url(gateway_override);
    let api_key = read_main_api_key(paths).ok_or_else(|| "请先登录 Tako 账号".to_string())?;
    let client = build_seat_http_client(paths, Duration::from_secs(5))?;
    if !check_access_remote(&client, &gateway_url, &api_key).await {
        return Err(SEAT_ACCESS_DENIED_MSG.to_string());
    }

    let _ = resolve_or_persist_hardware_id(paths);
    let (program, prefix_args) = crate::module_host::resolve_cloud_seat_runner(paths).await?;
    let clean_account = sanitize_account_code(account_code);
    let act = action.trim().to_ascii_lowercase();

    match act.as_str() {
        "switch" => {
            let target = clean_account.unwrap_or_else(|| "auto".to_string());
            let mut args = vec![
                "agy".to_string(),
                "seat".to_string(),
                "switch".to_string(),
                target,
                "--json".to_string(),
            ];
            if gateway_url != DEFAULT_SEAT_GATEWAY_URL {
                args.push("--gateway".to_string());
                args.push(gateway_url);
            }
            let out =
                exec_cloud_seat_runner_json(paths, &program, &prefix_args, args, &api_key).await?;
            let node_label = out
                .get("account_tag")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .or_else(|| {
                    out.get("account_code")
                        .and_then(Value::as_str)
                        .map(mask_seat_node_label)
                })
                .unwrap_or_else(|| "最优云端节点".to_string());
            let switched = out
                .get("switched")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if switched {
                Ok(format!("已零重启热切换至 {node_label}"))
            } else {
                Ok(format!("当前已在最优高额度节点 {node_label}"))
            }
        }
        "release" => {
            let mut rel_args = vec![
                "agy".to_string(),
                "seat".to_string(),
                "release".to_string(),
                "--json".to_string(),
            ];
            if gateway_url != DEFAULT_SEAT_GATEWAY_URL {
                rel_args.push("--gateway".to_string());
                rel_args.push(gateway_url);
            }
            let _ =
                exec_cloud_seat_runner_json(paths, &program, &prefix_args, rel_args, &api_key)
                    .await?;
            let _ = exec_cloud_seat_runner_json(
                paths,
                &program,
                &prefix_args,
                vec![
                    "agy".to_string(),
                    "seat".to_string(),
                    "restore-personal".to_string(),
                    "--json".to_string(),
                ],
                &api_key,
            )
            .await;
            Ok("已归还云端坐席并无损还原个人登录态".to_string())
        }
        _ => Err(format!("不支持的云端坐席操作: {action}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::save_switch_auth;
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_seat_gateway(allowed: bool) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            for _ in 0..16 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let (status, body) = if first_line.contains("/api/v1/carpool/access") {
                    if allowed {
                        ("200 OK", r#"{"ok":true,"allowed":true,"user_id":7}"#)
                    } else {
                        ("200 OK", r#"{"ok":true,"allowed":false}"#)
                    }
                } else if first_line.contains("/api/v1/carpool/hall") {
                    (
                        "200 OK",
                        r#"{"authenticated":true,"user":{"user_id":7,"username":"admin@shiroha.tech","group":"内测白名单","remain_cny":820.5},"active_leases":[{"id":29,"provider":"gemini","account_code":"ultra-own-s2","slot_no":3,"auto_switch":true,"client_kind":"agy-cli","status":"active","expires_at":"2026-12-24T15:00:00Z"}],"vehicles":[{"account_code":"ultra-own-s2","provider":"gemini","tier":"ultra_20","tier_label":"Gemini Ultra 20 (20 席)","pro_units":20,"total_units":20,"sold_units":10,"available_units":10,"min_purchase_units":5,"unit_seat_price_cny":75,"package_price_cny":1500,"max_seats":3,"max_carpoolers":3,"active_carpoolers":2,"max_devices":8,"status":"active","visibility":"public","is_exclusive_locked":false,"is_pinned_by_me":true,"is_current_lease":true,"quota_known":true,"window_5h_pct":94.0,"window_7d_pct":86.5,"my_share_pct":25.0,"my_usable_5h_pct":23.5,"my_usable_7d_pct":21.6,"slots":[{"slot_no":1,"occupied":true,"reserved":true,"is_mine":true,"member_badge":"我的席位"}]}],"telemetry":{"active_subscriptions":[]}}"#,
                    )
                } else {
                    ("404 Not Found", r#"{"error":"not found"}"#)
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        (format!("http://127.0.0.1:{}", addr.port()), handle)
    }

    #[tokio::test]
    async fn snapshot_returns_denied_when_logged_out() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let snap = get_cloud_seats_snapshot_for_paths(&paths, None).await;
        assert!(!snap.allowed);
        assert!(snap.vehicles.is_empty());
        assert!(snap.user.is_none());
    }

    #[tokio::test]
    async fn snapshot_enforces_whitelist_strictly() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("sk-test-key"), None, Some("manual")).unwrap();

        let (denied_url, h1) = spawn_mock_seat_gateway(false).await;
        let denied = get_cloud_seats_snapshot_for_paths(&paths, Some(&denied_url)).await;
        assert!(!denied.allowed);
        assert!(denied.vehicles.is_empty());
        assert!(denied.active_leases.is_empty());
        assert!(denied.user.is_none());
        h1.abort();

        let (ok_url, h2) = spawn_mock_seat_gateway(true).await;
        let ok = get_cloud_seats_snapshot_for_paths(&paths, Some(&ok_url)).await;
        assert!(ok.allowed);
        assert_eq!(ok.user.as_ref().unwrap().user_id, 7);
        assert_eq!(ok.active_leases.len(), 1);
        assert_eq!(ok.vehicles.len(), 1);
        assert_eq!(ok.vehicles[0].total_units, 20);
        assert_eq!(ok.vehicles[0].max_devices, 8);
        assert_eq!(ok.vehicles[0].unit_seat_price_cny, 75.0);
        h2.abort();
    }

    #[test]
    fn canonical_hardware_id_matches_go_and_ts_vector() {
        assert_eq!(
            format_canonical_hardware_id("darwin", "AABBCCDD-1122-3344-5566-77889900AABB", "MacA", "arm64"),
            "hw-c296ccaaa8cea6ef0ec2e4511d0e0eb7"
        );
        assert_eq!(
            format_canonical_hardware_id("darwin", "", "MacA.local", "x64"),
            "hw-363ae8cd3478e2b7b4cca5e642b31345"
        );
        assert_eq!(
            format_canonical_hardware_id("darwin", "", "maca", "x86_64"),
            format_canonical_hardware_id("darwin", "", "MacA.local", "amd64")
        );
        assert_eq!(
            format_canonical_hardware_id("win32", "11111111-2222-3333-4444-555555555555", "PC", "x64"),
            format_canonical_hardware_id("windows", "11111111-2222-3333-4444-555555555555", "PC", "amd64")
        );
    }

    #[test]
    fn parse_my_summary_extracts_v3_accounts_devices_and_cycle_cny() {
        let raw: Value = serde_json::from_str(r#"{
            "total_seats": 4,
            "equivalent_pro_count": 4,
            "monthly_devices_used": 2,
            "monthly_devices_limit": 3,
            "cycle_days_left": 30,
            "cycle_used_cny": 18.6,
            "combined_quota": {
                "account_count": 1,
                "quota_known": true,
                "my_usable_5h_pct": 100.0,
                "my_usable_7d_pct": 94.0
            },
            "assigned_accounts": [{
                "index": 1,
                "account_tag": "U20-••A91C",
                "assigned_seats": 4,
                "total_seats": 20,
                "reserved_pct": 20.0,
                "exclusive": false,
                "status": "active",
                "quota_known": true,
                "my_usable_5h_pct": 100.0,
                "my_usable_7d_pct": 94.0
            }],
            "bound_devices": [{
                "device_tag": "DEV-••3A9F",
                "device_name": "MacBook-Pro",
                "device_os": "darwin",
                "client_kinds": ["agy-cli", "tako-switch"],
                "is_online": true,
                "locked": true
            }]
        }"#).unwrap();
        let ms = parse_my_summary(&raw).unwrap();
        assert_eq!(ms.total_seats, 4);
        assert_eq!(ms.monthly_devices_used, 2);
        assert_eq!(ms.monthly_devices_limit, 3);
        assert!((ms.cycle_used_cny - 18.6).abs() < 0.001);
        assert_eq!(ms.assigned_accounts.len(), 1);
        assert_eq!(ms.assigned_accounts[0].account_tag, "U20-••A91C");
        assert_eq!(ms.bound_devices.len(), 1);
        assert_eq!(ms.bound_devices[0].device_name, "MacBook-Pro");
        assert_eq!(ms.bound_devices[0].client_kinds.len(), 2);
        // Gemini usable pct falls back to my_usable_* when gemini_usable_* is omitted
        let cq = ms.combined_quota.as_ref().unwrap();
        assert!((cq.gemini_usable_5h_pct - 100.0).abs() < 0.001);
        assert!((cq.gemini_usable_7d_pct - 94.0).abs() < 0.001);
        assert_eq!(cq.total_assigned_seats, 4);
        assert!((ms.assigned_accounts[0].gemini_usable_5h_pct - 100.0).abs() < 0.001);
        assert!((ms.assigned_accounts[0].gemini_usable_7d_pct - 94.0).abs() < 0.001);
    }

    #[test]
    fn normalize_hardware_host_strips_bonjour_suffix_and_shares_hardware_id_json() {
        assert_eq!(
            normalize_hardware_host("wangshiandeMacBook-Pro-2.local"),
            "wangshiandemacbook-pro"
        );
        assert_eq!(
            normalize_hardware_host("wangshiandeMacBook-Pro-15"),
            "wangshiandemacbook-pro"
        );
        assert_eq!(normalize_hardware_host("macbook-pro-2.local"), "macbook-pro");
        assert_eq!(normalize_hardware_host("workstation-2026"), "workstation-2026");

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let hw1 = resolve_or_persist_hardware_id_with(
            &paths,
            "darwin",
            "AABBCCDD-1122-3344-5566-77889900AABB",
            "MacBook-Pro-2.local",
            "arm64",
        )
        .unwrap();
        assert_eq!(hw1, "hw-c296ccaaa8cea6ef0ec2e4511d0e0eb7");
        let cache_file = hardware_id_cache_path(&paths);
        assert!(cache_file.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&cache_file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let persisted: Value = serde_json::from_str(&fs::read_to_string(&cache_file).unwrap()).unwrap();
        assert_eq!(persisted["version"], 1);
        assert_eq!(persisted["hardware_id"], hw1);
        assert_eq!(persisted["device_hardware_id"], hw1);

        // Even if transient OS UUID probe returns "", persisted hardware-id.json prevents drift!
        let hw2 = resolve_or_persist_hardware_id_with(&paths, "darwin", "", "MacBook-Pro-9.local", "arm64")
            .unwrap();
        assert_eq!(hw2, hw1);
    }

    #[test]
    fn dual_track_pool_summary_and_v24x_snapshot_json_roundtrip_compat() {
        let ps_raw: Value = serde_json::from_str(
            r#"{"gemini":{"unit_price_cny":75.0,"min_purchase_seats":2,"seat_step":2,"seats_per_account":20,"purchasable":true,"max_purchasable_seats":40}}"#,
        )
        .unwrap();
        let ps = parse_pool_summary(&ps_raw).unwrap();
        assert!((ps.unit_price_cny - 75.0).abs() < 0.001);
        assert_eq!(ps.min_purchase_seats, 2);
        assert_eq!(ps.seat_step, 2);
        assert_eq!(ps.seats_per_account, 20);
        assert!(ps.purchasable);
        assert_eq!(ps.max_purchasable_seats, 40);

        let dual_ms: Value = serde_json::from_str(
            r#"{
                "total_seats": 6,
                "combined_quota": {
                    "account_count": 2,
                    "quota_known": true,
                    "my_usable_5h_pct": 88.0,
                    "my_usable_7d_pct": 76.0,
                    "gemini_usable_5h_pct": 92.5,
                    "gemini_usable_7d_pct": 84.0,
                    "claude_usable_5h_pct": 70.0,
                    "claude_usable_7d_pct": 61.5,
                    "claude_5h_reset_at": "2026-12-30T16:00:00Z",
                    "claude_7d_reset_at": "2027-01-05T00:00:00Z",
                    "active_seats": 2,
                    "total_assigned_seats": 6
                },
                "assigned_accounts": [{
                    "index": 1,
                    "account_tag": "U20-••B12F",
                    "in_use": true,
                    "my_usable_5h_pct": 88.0,
                    "my_usable_7d_pct": 76.0,
                    "gemini_usable_5h_pct": 92.5,
                    "gemini_usable_7d_pct": 84.0,
                    "claude_usable_5h_pct": 70.0,
                    "claude_usable_7d_pct": 61.5,
                    "claude_5h_reset_at": "2026-12-30T16:00:00Z",
                    "claude_7d_reset_at": "2027-01-05T00:00:00Z"
                }]
            }"#,
        )
        .unwrap();
        let ms = parse_my_summary(&dual_ms).unwrap();
        let cq = ms.combined_quota.unwrap();
        assert!((cq.gemini_usable_5h_pct - 92.5).abs() < 0.001);
        assert_eq!(cq.claude_usable_5h_pct, Some(70.0));
        assert_eq!(cq.active_seats, 2);
        assert_eq!(cq.total_assigned_seats, 6);
        assert!(ms.assigned_accounts[0].in_use);
        assert_eq!(ms.assigned_accounts[0].claude_usable_7d_pct, Some(61.5));

        // Legacy v2.4.x CloudSeatsSnapshot JSON (missing seatRuntimeReady & poolSummary) deserializes cleanly.
        let legacy_v24 = r#"{
            "allowed": true,
            "gatewayUrl": "https://seat.shiroha.tech",
            "seatsWebUrl": "https://tako.shiroha.tech/seats",
            "takoCliInstalled": false,
            "takoCliVersion": null,
            "user": null,
            "activeLeases": [],
            "vehicles": [],
            "activeSubscriptions": []
        }"#;
        let snap: CloudSeatsSnapshot = serde_json::from_str(legacy_v24).unwrap();
        assert!(snap.seat_runtime_ready);
        assert!(snap.pool_summary.is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cloud_seat_actions_work_via_standalone_mjs_without_tako_cli_and_enforce_access_msg() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("sk-test-key"), None, Some("manual")).unwrap();

        // Denied gateway returns updated non-whitelist phrasing.
        let (denied_url, h_denied) = spawn_mock_seat_gateway(false).await;
        let err = run_cloud_seat_action_for_paths(&paths, "switch".into(), None, Some(&denied_url))
            .await
            .unwrap_err();
        assert_eq!(err, SEAT_ACCESS_DENIED_MSG);
        h_denied.abort();

        // Allowed gateway + standalone agy-seat-runtime.mjs + fake JS runtime (ZERO tako-cli installed!).
        assert!(find_tako_cli_binary(&paths).is_none());
        let fake_js = paths.tako_dir.join("bin").join("bun");
        fs::create_dir_all(fake_js.parent().unwrap()).unwrap();
        fs::write(
            &fake_js,
            "#!/bin/sh\necho '{\"ok\":true,\"switched\":true,\"account_code\":\"ultra-own-s2\"}'\n",
        )
        .unwrap();
        fs::set_permissions(&fake_js, fs::Permissions::from_mode(0o755)).unwrap();

        let mjs_bytes = b"// standalone agy-seat-runtime.mjs\n";
        let mjs_path = crate::module_host::module_versions_dir(&paths, "cloud-seats")
            .join("1.0.0")
            .join("agy-seat-runtime.mjs");
        write_atomic(&mjs_path, mjs_bytes, false).unwrap();
        crate::module_host::activate_module_version(
            &paths,
            "cloud-seats",
            "1.0.0",
            &crate::module_host::sha256_hex(mjs_bytes),
        )
        .unwrap();

        let (ok_url, h_ok) = spawn_mock_seat_gateway(true).await;
        let sw_msg = run_cloud_seat_action_for_paths(&paths, "switch".into(), None, Some(&ok_url))
            .await
            .unwrap();
        assert!(!sw_msg.contains("ultra-own-s2") && sw_msg.contains("U20-••"));
        let rel_msg =
            run_cloud_seat_action_for_paths(&paths, "release".into(), None, Some(&ok_url))
                .await
                .unwrap();
        assert!(rel_msg.contains("已归还云端坐席"));

        // "cli" launch also works with standalone agy-seat-runtime.mjs + pure Node/JS runtime (no tako-cli!).
        let cli_msg = launch_cloud_seat_session_for_paths(
            &paths,
            "cli".into(),
            Some("ultra-own-s2".into()),
            Some(&ok_url),
        )
        .await
        .unwrap();
        assert!(cli_msg.contains("云端坐席 CLI"));
        h_ok.abort();
    }

    #[test]
    fn hardware_id_cache_skips_empty_uuid_and_validates_platform_and_cli_shell_quoting() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let cache_file = hardware_id_cache_path(&paths);

        // Empty UUID MUST NOT persist a fallback-only hardware-id.json!
        let fb = resolve_or_persist_hardware_id_with(&paths, "darwin", "", "MacBook", "arm64").unwrap();
        assert!(fb.starts_with("hw-"));
        assert!(!cache_file.exists(), "empty UUID must not persist hardware-id.json");

        // Mismatched platform cache is ignored.
        let foreign = json!({
            "version": 1,
            "platform": "windows",
            "raw_uuid": "11111111-2222-3333-4444-555555555555",
            "hardware_id": "hw-00000000000000000000000000000000",
            "device_hardware_id": "hw-00000000000000000000000000000000"
        });
        write_atomic(&cache_file, foreign.to_string().as_bytes(), true).unwrap();
        let darwin_fb =
            resolve_or_persist_hardware_id_with(&paths, "darwin", "", "MacBook", "arm64").unwrap();
        assert_eq!(darwin_fb, fb);

        // Valid UUID persists updated_at and skips redundant rewrite on identical call.
        let hw = resolve_or_persist_hardware_id_with(
            &paths,
            "darwin",
            "AABBCCDD-1122-3344-5566-77889900AABB",
            "MacBook",
            "arm64",
        )
        .unwrap();
        let first_raw = fs::read_to_string(&cache_file).unwrap();
        let parsed: Value = serde_json::from_str(&first_raw).unwrap();
        assert!(parsed.get("updated_at").and_then(Value::as_str).is_some_and(|s| s.ends_with('Z')));
        let hw_again = resolve_or_persist_hardware_id_with(
            &paths,
            "darwin",
            "AABBCCDD-1122-3344-5566-77889900AABB",
            "MacBook",
            "arm64",
        )
        .unwrap();
        assert_eq!(hw_again, hw);
        assert_eq!(fs::read_to_string(&cache_file).unwrap(), first_raw);

        // Shell quoting for pure-Node CLI seat runner (Unix & Windows PowerShell).
        let unix_cmd = build_cloud_seat_cli_shell_command(
            std::path::Path::new("/Users/John Doe/bin/node"),
            &["/Users/John Doe/it's/agy-seat-runtime.mjs".into()],
            Some("ultra-own-s2"),
            "https://custom.seat.test",
            false,
        );
        assert!(unix_cmd.starts_with("'/Users/John Doe/bin/node' '/Users/John Doe/it'\\''s/agy-seat-runtime.mjs' 'start' 'cli' '--restore-on-exit' '--account' 'ultra-own-s2' '--gateway' 'https://custom.seat.test'"));

        let win_cmd = build_cloud_seat_cli_shell_command(
            std::path::Path::new(r"C:\Program Files (x86)\Node\node.exe"),
            &[r"C:\Users\O'Brian\.tako\agy-seat-runtime.mjs".into()],
            Some("ultra-own-s2"),
            DEFAULT_SEAT_GATEWAY_URL,
            true,
        );
        assert_eq!(
            win_cmd,
            "& 'C:\\Program Files (x86)\\Node\\node.exe' 'C:\\Users\\O''Brian\\.tako\\agy-seat-runtime.mjs' 'start' 'cli' '--restore-on-exit' '--account' 'ultra-own-s2'"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn desktop_launch_supports_ide_and_hub_with_detach_json_and_surfaces_errors() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("sk-test-key"), None, Some("manual")).unwrap();

        let mode_file = tmp.path().join("runner-mode.txt");
        let log_file = tmp.path().join("runner-log.txt");
        let fake_js = paths.tako_dir.join("bin").join("bun");
        fs::create_dir_all(fake_js.parent().unwrap()).unwrap();
        let script = format!(
            r#"#!/bin/sh
printf 'ENV=%s\nARGS=%s\n' "$TAKO_NO_PAUSE_ON_ERROR" "$*" > "{log}"
MODE=$(cat "{mode}")
case "$MODE" in
  ide)
    echo '{{"ok":true,"flavor":"antigravity-ide","account_code":"ultra-own-s2"}}'
    exit 0
    ;;
  hub)
    echo '{{"ok":true,"flavor":"antigravity-hub","account_code":"ultra-own-s2"}}'
    exit 0
    ;;
  desktop-auto)
    echo '{{"ok":true,"flavor":"antigravity-ide"}}'
    exit 0
    ;;
  err-stdout-json)
    echo '{{"ok":false,"error":"当前账号已在另一终端占用活跃坐席（SEAT_IN_USE）"}}'
    exit 1
    ;;
  err-stderr-json)
    printf '\033[31m{{"ok":false,"error":"✗ 设备数量已达本月上限（MONTHLY_DEVICE_LIMIT_REACHED）"}}\033[0m\n' >&2
    exit 1
    ;;
  err-stderr-plain)
    printf '\033[31m✗ 未检测到本地 Antigravity IDE 安装路径\033[0m\n' >&2
    exit 1
    ;;
esac
exit 1
"#,
            log = log_file.display(),
            mode = mode_file.display()
        );
        fs::write(&fake_js, script).unwrap();
        fs::set_permissions(&fake_js, fs::Permissions::from_mode(0o755)).unwrap();

        let mjs_bytes = b"// standalone agy-seat-runtime.mjs for launch tests\n";
        let mjs_path = crate::module_host::module_versions_dir(&paths, "cloud-seats")
            .join("1.0.1")
            .join("agy-seat-runtime.mjs");
        write_atomic(&mjs_path, mjs_bytes, false).unwrap();
        crate::module_host::activate_module_version(
            &paths,
            "cloud-seats",
            "1.0.1",
            &crate::module_host::sha256_hex(mjs_bytes),
        )
        .unwrap();

        let (ok_url, h_ok) = spawn_mock_seat_gateway(true).await;

        // 1. "ide" passes agy seat start ide --restore-on-exit --detach-desktop --json with TAKO_NO_PAUSE_ON_ERROR=1
        fs::write(&mode_file, "ide").unwrap();
        let ide_msg = launch_cloud_seat_session_for_paths(&paths, "ide".into(), None, Some(&ok_url))
            .await
            .unwrap();
        assert!(
            ide_msg.starts_with("已以云端坐席模式启动 Antigravity IDE（节点 U20-••"),
            "unexpected ide_msg: {ide_msg}"
        );
        assert!(!ide_msg.contains("ultra-own-s2"));
        let ide_log = fs::read_to_string(&log_file).unwrap();
        assert!(ide_log.contains("ENV=1\n"), "TAKO_NO_PAUSE_ON_ERROR=1 missing: {ide_log}");
        assert!(
            ide_log.contains("agy seat start ide --restore-on-exit --detach-desktop --json"),
            "ide launch args mismatch: {ide_log}"
        );
        assert!(ide_log.contains(&format!("--gateway {ok_url}")));

        // 2. "hub" passes agy seat start hub --restore-on-exit --detach-desktop --json
        fs::write(&mode_file, "hub").unwrap();
        let hub_msg = launch_cloud_seat_session_for_paths(&paths, "hub".into(), None, Some(&ok_url))
            .await
            .unwrap();
        assert!(
            hub_msg.starts_with("已以云端坐席模式启动 Antigravity 桌面版（节点 U20-••"),
            "unexpected hub_msg: {hub_msg}"
        );
        let hub_log = fs::read_to_string(&log_file).unwrap();
        assert!(hub_log.contains("ENV=1\n"));
        assert!(
            hub_log.contains("agy seat start hub --restore-on-exit --detach-desktop --json"),
            "hub launch args mismatch: {hub_log}"
        );

        // 3. "desktop" alias maps to "ide" and falls back to auto node phrasing when account_code omitted
        fs::write(&mode_file, "desktop-auto").unwrap();
        let desktop_msg =
            launch_cloud_seat_session_for_paths(&paths, "desktop".into(), None, Some(&ok_url))
                .await
                .unwrap();
        assert_eq!(
            desktop_msg,
            "已以云端坐席模式启动 Antigravity IDE（自动优选高额度节点）"
        );
        let desktop_log = fs::read_to_string(&log_file).unwrap();
        assert!(
            desktop_log.contains("agy seat start ide --restore-on-exit --detach-desktop --json"),
            "desktop alias args mismatch: {desktop_log}"
        );

        // 4. Startup failure with JSON error on stdout surfaces exact error instead of swallowing it
        fs::write(&mode_file, "err-stdout-json").unwrap();
        let err_stdout =
            launch_cloud_seat_session_for_paths(&paths, "ide".into(), None, Some(&ok_url))
                .await
                .unwrap_err();
        assert_eq!(err_stdout, "当前账号已在另一终端占用活跃坐席（SEAT_IN_USE）");

        // 5. Startup failure with ANSI-wrapped JSON error on stderr strips ANSI and leading "✗ "
        fs::write(&mode_file, "err-stderr-json").unwrap();
        let err_stderr_json =
            launch_cloud_seat_session_for_paths(&paths, "hub".into(), None, Some(&ok_url))
                .await
                .unwrap_err();
        assert_eq!(
            err_stderr_json,
            "设备数量已达本月上限（MONTHLY_DEVICE_LIMIT_REACHED）"
        );

        // 6. Plain ANSI stderr error strips escape codes and leading "✗ "
        fs::write(&mode_file, "err-stderr-plain").unwrap();
        let err_stderr_plain =
            launch_cloud_seat_session_for_paths(&paths, "ide".into(), None, Some(&ok_url))
                .await
                .unwrap_err();
        assert_eq!(err_stderr_plain, "未检测到本地 Antigravity IDE 安装路径");

        h_ok.abort();
    }
}
