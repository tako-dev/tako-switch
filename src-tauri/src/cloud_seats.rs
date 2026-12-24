use crate::cli_tools::{
    detect_tako_cli_engine, find_tako_cli_binary, launch_custom_command_in_terminal_for_paths,
    sync_tako_cli_auth_for_paths,
};
use crate::config::{apply_proxy_policy, read_main_api_key, read_switch_state, AppPaths};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::process::Stdio;
use std::time::Duration;

pub const DEFAULT_SEAT_GATEWAY_URL: &str = "https://seat.shiroha.tech";
pub const TAKO_SEATS_WEB_URL: &str = "https://tako.shiroha.tech/seats";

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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSeatsSnapshot {
    pub allowed: bool,
    pub gateway_url: String,
    pub seats_web_url: String,
    pub tako_cli_installed: bool,
    pub tako_cli_version: Option<String>,
    pub user: Option<CloudSeatUser>,
    pub active_leases: Vec<CloudSeatLease>,
    pub vehicles: Vec<CloudSeatVehicle>,
    pub active_subscriptions: Vec<CloudSeatSubscription>,
}

impl CloudSeatsSnapshot {
    pub fn denied(gateway_url: &str, tako_cli_installed: bool, tako_cli_version: Option<String>) -> Self {
        Self {
            allowed: false,
            gateway_url: gateway_url.to_string(),
            seats_web_url: TAKO_SEATS_WEB_URL.to_string(),
            tako_cli_installed,
            tako_cli_version,
            user: None,
            active_leases: Vec::new(),
            vehicles: Vec::new(),
            active_subscriptions: Vec::new(),
        }
    }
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
    let Some(api_key) = read_main_api_key(paths) else {
        return CloudSeatsSnapshot::denied(&gateway_url, cli_info.installed, cli_info.version);
    };
    if paths.is_test && gateway_override.is_none() {
        return CloudSeatsSnapshot::denied(&gateway_url, cli_info.installed, cli_info.version);
    }

    let Ok(access_client) = build_seat_http_client(paths, Duration::from_secs(5)) else {
        return CloudSeatsSnapshot::denied(&gateway_url, cli_info.installed, cli_info.version);
    };
    if !check_access_remote(&access_client, &gateway_url, &api_key).await {
        return CloudSeatsSnapshot::denied(&gateway_url, cli_info.installed, cli_info.version);
    }

    let Ok(hall_client) = build_seat_http_client(paths, Duration::from_secs(12)) else {
        return CloudSeatsSnapshot {
            allowed: true,
            ..CloudSeatsSnapshot::denied(&gateway_url, cli_info.installed, cli_info.version)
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

    if let Some(hall) = hall_val {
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
        if let Some(arr) = hall
            .get("telemetry")
            .and_then(|t| t.get("active_subscriptions"))
            .and_then(Value::as_array)
        {
            active_subscriptions = arr.iter().filter_map(parse_subscription).collect();
        }
    }

    CloudSeatsSnapshot {
        allowed: true,
        gateway_url,
        seats_web_url: TAKO_SEATS_WEB_URL.to_string(),
        tako_cli_installed: cli_info.installed,
        tako_cli_version: cli_info.version,
        user,
        active_leases,
        vehicles,
        active_subscriptions,
    }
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
        return Err("云端坐席当前仅对白名单用户开放".to_string());
    }

    let tako_bin = find_tako_cli_binary(paths).ok_or_else(|| {
        "尚未检测到 Tako CLI，请先在首页「终端 CLI」中一键安装或更新 Tako CLI".to_string()
    })?;
    let clean_account = sanitize_account_code(account_code);
    let normalized = target.trim().to_ascii_lowercase();

    match normalized.as_str() {
        "hub" | "desktop" => {
            let mut cmd = crate::win_quiet::quiet(std::process::Command::new(&tako_bin));
            cmd.args(["agy", "seat", "start", "hub", "--restore-on-exit"]);
            if let Some(code) = clean_account.as_deref() {
                cmd.args(["--account", code]);
            }
            if gateway_url != DEFAULT_SEAT_GATEWAY_URL {
                cmd.args(["--gateway", &gateway_url]);
            }
            cmd.env("TAKO_SEAT_API_KEY", &api_key)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            cmd.spawn()
                .map_err(|e| format!("启动云端坐席桌面版失败: {e}"))?;
            Ok(match clean_account {
                Some(code) => format!("正在以云端坐席模式启动 Antigravity 桌面版（指定车舱 {code}）"),
                None => "正在以云端坐席模式启动 Antigravity 桌面版（自动优选高额度车舱）".to_string(),
            })
        }
        "cli" | "tui" => {
            // Ensure Tako CLI auth is synced before opening interactive terminal (never leak API key into shell history).
            let _ = sync_tako_cli_auth_for_paths(paths);
            let shell_cmd = if normalized == "tui" {
                "tako agy seat".to_string()
            } else if let Some(code) = clean_account.as_deref() {
                format!("tako agy seat start cli --account {code} --restore-on-exit")
            } else {
                "tako agy seat start cli --restore-on-exit".to_string()
            };
            launch_custom_command_in_terminal_for_paths(paths, &shell_cmd, None)?;
            Ok(if normalized == "tui" {
                "已在终端打开云端坐席交互式 TUI（tako agy seat）".to_string()
            } else {
                "已在终端启动 Antigravity 云端坐席 CLI".to_string()
            })
        }
        _ => Err(format!("不支持的云端坐席启动目标: {target}")),
    }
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
        return Err("云端坐席当前仅对白名单用户开放".to_string());
    }

    let tako_bin = find_tako_cli_binary(paths).ok_or_else(|| {
        "尚未检测到 Tako CLI，请先在首页「终端 CLI」中一键安装或更新 Tako CLI".to_string()
    })?;
    let clean_account = sanitize_account_code(account_code);
    let act = action.trim().to_ascii_lowercase();

    let run_cli = |args: Vec<String>| -> Result<Value, String> {
        let mut cmd = crate::win_quiet::quiet(std::process::Command::new(&tako_bin));
        cmd.args(&args)
            .env("TAKO_SEAT_API_KEY", &api_key)
            .stdin(Stdio::null());
        let output = cmd
            .output()
            .map_err(|e| format!("执行 Tako CLI 坐席指令失败: {e}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let parsed = serde_json::from_str::<Value>(&stdout).ok();
        if !output.status.success() {
            let msg = parsed
                .as_ref()
                .and_then(|v| v.get("error").and_then(Value::as_str))
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or(if !stderr.is_empty() { Some(stderr) } else { None })
                .unwrap_or_else(|| "云端坐席指令执行失败".to_string());
            return Err(msg);
        }
        Ok(parsed.unwrap_or(Value::Null))
    };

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
            let out = run_cli(args)?;
            let code = out
                .get("account_code")
                .and_then(Value::as_str)
                .unwrap_or("最优车舱");
            let switched = out
                .get("switched")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if switched {
                Ok(format!("已零重启热切换至 {code}"))
            } else {
                Ok(format!("当前已在最优高额度车舱 {code}"))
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
            let _ = run_cli(rel_args)?;
            let _ = run_cli(vec![
                "agy".to_string(),
                "seat".to_string(),
                "restore-personal".to_string(),
                "--json".to_string(),
            ]);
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
            for _ in 0..4 {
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
}
