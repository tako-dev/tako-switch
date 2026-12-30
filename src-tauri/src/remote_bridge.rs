use crate::config::{
    read_switch_auth, read_switch_state, save_switch_auth, save_switch_state, write_atomic,
    AppPaths,
};
use crate::local_sync::{
    load_sync_index, start_debounced_watcher, sync_directories_once, SyncOutcome,
    DEFAULT_SYNC_SOURCE_ID,
};
use crate::session_mesh::{resolve_tako_cli_invocation, resolve_tako_home};
use crate::worktree_approval::{
    approve_and_apply, cleanup_orphan_task_worktrees, inspect_worktree_changes, reject_and_cleanup,
    ApprovalPayload, InspectionResult, PendingApprovalMap, WorktreeTarget, APPROVAL_TIMEOUT_SECS,
};
use futures_util::{SinkExt, StreamExt};
use notify::RecommendedWatcher;
use rand::Rng;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;
use tokio::process::Command as TokioCommand;
use tokio::sync::{mpsc, watch, Mutex, Semaphore};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use uuid::Uuid;

pub const DEFAULT_REMOTE_TIMEOUT_MS: u64 = 300_000;
pub const MESH_LIST_TIMEOUT: Duration = Duration::from_secs(10);
pub const MESH_READ_TIMEOUT: Duration = Duration::from_secs(10);
pub const MESH_INTERACT_TIMEOUT: Duration = Duration::from_secs(13);
pub const MESH_TASK_TIMEOUT: Duration = Duration::from_secs(310);
pub const DEFAULT_MESH_READ_LIMIT: usize = 30;
pub const MAX_MESH_READ_LIMIT: usize = 100;
pub const MAX_INTERACT_SESSION_ID_CHARS: usize = 256;
pub const MAX_INTERACT_ID_CHARS: usize = 128;
pub const MAX_INTERACT_MESSAGE_CHARS: usize = 2000;
pub const MAX_INTERACT_ANSWERS_BYTES: usize = 16 * 1024;
pub const MAX_LAUNCH_MODEL_CHARS: usize = 128;
pub const MAX_TASK_ID_CHARS: usize = 128;
pub const DEFAULT_WORKSPACE_DIR_NAME: &str = "TakoWorkspace";
pub const FS_LIST_TIMEOUT: Duration = Duration::from_secs(5);
pub const FS_MKDIR_TIMEOUT: Duration = Duration::from_secs(5);
pub const FS_CLEAN_DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
pub const FS_LIST_MAX_ENTRIES: usize = 200;
pub const FS_LIST_MAX_SCAN_ITEMS: usize = 10_000;
pub const FS_MAX_PATH_CHARS: usize = 1024;
pub const FS_MKDIR_MAX_NAME_CHARS: usize = 80;
pub const FS_WORKSPACE_STATS_MAX_ITEMS: usize = 5_000;
pub const FS_WORKSPACE_STATS_MAX_DEPTH: usize = 8;
pub const MAX_CONCURRENT_RPC: usize = 4;
pub const RPC_RESPONSE_SEND_TIMEOUT: Duration = Duration::from_secs(2);
pub const WS_PING_INTERVAL: Duration = Duration::from_secs(25);
pub const WS_PONG_TIMEOUT: Duration = Duration::from_secs(60);
pub const ROLLOVER_CLOSE_CODE: u16 = 1001;
pub const ROLLOVER_CLOSE_REASON: &str = "server_rollover";
pub const REVOKED_CLOSE_CODE: u16 = 1008;
pub const APPROVAL_POLL_INTERVAL: Duration = Duration::from_secs(5);
pub const APPROVAL_POLL_SLOW_INTERVAL: Duration = Duration::from_secs(30);
pub const APPROVAL_POLL_MAX_SECS: u64 = 10 * 60;
pub const APPROVAL_LONG_POLL_WAIT_SECS: u64 = 25;
pub const APPROVAL_LONG_POLL_CLIENT_TIMEOUT: Duration = Duration::from_secs(35);
pub const APPROVAL_LONG_POLL_FAST_GAP: Duration = Duration::from_millis(300);
pub const APPROVAL_LONG_POLL_SLOW_GAP: Duration = Duration::from_secs(15);
pub const APPROVAL_LONG_POLL_MIN_HOLD: Duration = Duration::from_secs(2);
pub const PERIODIC_SYNC_INTERVAL: Duration = Duration::from_secs(10 * 60);
pub const OUTBOUND_RETRY_MAX_WAIT: Duration = Duration::from_secs(5);
pub const OUTBOUND_RETRY_INTERVAL: Duration = Duration::from_millis(250);
pub const REMOTE_HUB_ACCESS_TIMEOUT: Duration = Duration::from_secs(6);
pub const REMOTE_HUB_ACCESS_CACHE_TTL: Duration = Duration::from_secs(5 * 60);

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceBinding {
    /// 每个 key_id 独立 UUID v4，避免切号后被 W3 判定 device_owned_by_another_user。
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub device_secret: String,
    #[serde(default)]
    pub ws_url: String,
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceConfigFile {
    /// 兜底旧版本字段（仅用于未登录时展示与旧文件迁移）。
    pub device_id: String,
    #[serde(default)]
    pub bindings: BTreeMap<String, DeviceBinding>,
    #[serde(default)]
    pub remote_enabled: bool,
    #[serde(default = "default_true")]
    pub require_confirm: bool,
    #[serde(default)]
    pub sync_dirs: Vec<String>,
    #[serde(default = "default_true")]
    pub keep_awake: bool,
    #[serde(default)]
    pub remote_control_enabled: bool,
    #[serde(default = "default_true")]
    pub remote_control_require_confirm: bool,
    #[serde(default)]
    pub remote_pin_key_hex: String,
}

impl DeviceConfigFile {
    pub fn new_default() -> Self {
        Self {
            device_id: Uuid::new_v4().to_string(),
            bindings: BTreeMap::new(),
            remote_enabled: false,
            require_confirm: true,
            sync_dirs: Vec::new(),
            keep_awake: true,
            remote_control_enabled: false,
            remote_control_require_confirm: true,
            remote_pin_key_hex: String::new(),
        }
    }

    pub fn binding_for_key(&self, key_id: &str) -> Option<&DeviceBinding> {
        self.bindings.get(key_id)
    }

    /// 确保给定 `key_id` 拥有独立且稳定的 UUID v4 `device_id`（返回是否为新分配）。
    pub fn ensure_device_id_for_key(&mut self, key_id: &str) -> (String, bool) {
        if let Some(binding) = self.bindings.get_mut(key_id) {
            if Uuid::parse_str(binding.device_id.trim()).is_ok() {
                return (binding.device_id.clone(), false);
            }
            let new_id = Uuid::new_v4().to_string();
            binding.device_id = new_id.clone();
            return (new_id, true);
        }
        let new_id = Uuid::new_v4().to_string();
        self.bindings.insert(
            key_id.to_string(),
            DeviceBinding {
                device_id: new_id.clone(),
                device_secret: String::new(),
                ws_url: String::new(),
                status: "unbound".to_string(),
            },
        );
        (new_id, true)
    }

    pub fn set_binding(&mut self, key_id: &str, mut binding: DeviceBinding) {
        if binding.device_id.trim().is_empty() {
            binding.device_id = self
                .bindings
                .get(key_id)
                .map(|b| b.device_id.clone())
                .filter(|id| Uuid::parse_str(id.trim()).is_ok())
                .unwrap_or_else(|| Uuid::new_v4().to_string());
        }
        self.bindings.insert(key_id.to_string(), binding);
    }

    pub fn mark_revoked(&mut self, key_id: &str) {
        let (dev_id, _) = self.ensure_device_id_for_key(key_id);
        self.remote_enabled = false;
        self.bindings.insert(
            key_id.to_string(),
            DeviceBinding {
                device_id: dev_id,
                device_secret: String::new(),
                ws_url: String::new(),
                status: "revoked".to_string(),
            },
        );
    }

    /// 吊销后用户显式重新开启开关时，轮换全新 UUID v4 `device_id` 并重置为 `unbound`，
    /// 避免 W3 永久拒绝已 `revoked` 的旧 `device_id`。
    pub fn rotate_if_revoked(&mut self, key_id: &str) -> Option<String> {
        let is_revoked = self
            .bindings
            .get(key_id)
            .is_some_and(|b| b.status == "revoked");
        if !is_revoked {
            return None;
        }
        let new_id = Uuid::new_v4().to_string();
        self.bindings.insert(
            key_id.to_string(),
            DeviceBinding {
                device_id: new_id.clone(),
                device_secret: String::new(),
                ws_url: String::new(),
                status: "unbound".to_string(),
            },
        );
        Some(new_id)
    }

    pub fn clear_binding(&mut self, key_id: &str) {
        self.bindings.remove(key_id);
    }
}

#[derive(Debug, Clone)]
pub enum BindOutcome {
    Active(DeviceBinding),
    PendingApproval(String),
    Revoked(String),
    EnterpriseNotSupported(String),
    GrayNotAllowed(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteTaskItem {
    pub id: String,
    pub device_id: String,
    pub origin: String,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_client: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub instruction: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_payload: Option<ApprovalPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_summary: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
struct ActiveTaskEntry {
    conn_id: u64,
    info: RemoteTaskItem,
    work_name: String,
    worktree: Option<WorktreeTarget>,
}

struct RemoteRuntimeState {
    conn_id: u64,
    online: bool,
    syncing: bool,
    last_seen_at: Option<i64>,
    last_sync_at: Option<i64>,
    binding_status: Option<String>,
    last_error: Option<String>,
    active_key_id: Option<String>,
    active_device_id: Option<String>,
    recent_cwds: Vec<String>,
    active_tasks: HashMap<String, ActiveTaskEntry>,
    task_pgids: Arc<std::sync::Mutex<HashMap<String, u32>>>,
    rpc_pgids: Arc<std::sync::Mutex<HashMap<String, u32>>>,
    rpc_semaphore: Arc<Semaphore>,
    /// `(in_flight, pending)` 原子状态对，仅做纳秒级同步切换，绝不跨 `.await` 持锁。
    heartbeat_refresh_state: Arc<std::sync::Mutex<(bool, bool)>>,
    pending_approvals: PendingApprovalMap,
    outbound_tx: Option<mpsc::Sender<Message>>,
    stop_tx: Option<watch::Sender<bool>>,
    approval_poll_id: u64,
    approval_poll_stop_tx: Option<watch::Sender<bool>>,
    watcher: Option<RecommendedWatcher>,
    watcher_stop_tx: Option<watch::Sender<bool>>,
    watched_dirs: Vec<String>,
    watched_key_id: Option<String>,
    periodic_sync_stop_tx: Option<watch::Sender<bool>>,
}

impl Default for RemoteRuntimeState {
    fn default() -> Self {
        Self {
            conn_id: 0,
            online: false,
            syncing: false,
            last_seen_at: None,
            last_sync_at: None,
            binding_status: None,
            last_error: None,
            active_key_id: None,
            active_device_id: None,
            recent_cwds: Vec::new(),
            active_tasks: HashMap::new(),
            task_pgids: Arc::new(std::sync::Mutex::new(HashMap::new())),
            rpc_pgids: Arc::new(std::sync::Mutex::new(HashMap::new())),
            rpc_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_RPC)),
            heartbeat_refresh_state: Arc::new(std::sync::Mutex::new((false, false))),
            pending_approvals: PendingApprovalMap::new(),
            outbound_tx: None,
            stop_tx: None,
            approval_poll_id: 0,
            approval_poll_stop_tx: None,
            watcher: None,
            watcher_stop_tx: None,
            watched_dirs: Vec::new(),
            watched_key_id: None,
            periodic_sync_stop_tx: None,
        }
    }
}

impl RemoteRuntimeState {
    /// 同步在持锁期间注册新一代审批长轮询器：递增 `approval_poll_id`、
    /// 替换 `approval_poll_stop_tx` 并向旧 sender 发 `true`，消除并发启动竞态窗口。
    fn register_approval_poller(&mut self) -> (u64, u64, watch::Receiver<bool>) {
        self.approval_poll_id = self.approval_poll_id.wrapping_add(1);
        let poll_id = self.approval_poll_id;
        let (poll_stop_tx, poll_stop_rx) = watch::channel(false);
        if let Some(old) = self.approval_poll_stop_tx.replace(poll_stop_tx) {
            let _ = old.send(true);
        }
        (self.conn_id, poll_id, poll_stop_rx)
    }

    fn is_current_approval_poller(&self, conn_id: u64, poll_id: u64) -> bool {
        self.conn_id == conn_id && self.approval_poll_id == poll_id
    }

    fn clear_approval_poller_if_current(&mut self, conn_id: u64, poll_id: u64) -> bool {
        if self.is_current_approval_poller(conn_id, poll_id) {
            self.approval_poll_stop_tx = None;
            true
        } else {
            false
        }
    }
}

static RUNTIME_STATE: OnceLock<Arc<Mutex<RemoteRuntimeState>>> = OnceLock::new();

fn runtime_state() -> Arc<Mutex<RemoteRuntimeState>> {
    RUNTIME_STATE
        .get_or_init(|| Arc::new(Mutex::new(RemoteRuntimeState::default())))
        .clone()
}

#[derive(Debug, Clone)]
struct HubAccessCacheEntry {
    allowed: bool,
    checked_at: std::time::Instant,
}

#[derive(Default)]
struct HubAccessCache {
    epoch: u64,
    entries: HashMap<(String, String), HubAccessCacheEntry>,
}

static HUB_ACCESS_CACHE: OnceLock<std::sync::Mutex<HubAccessCache>> = OnceLock::new();

fn hub_access_cache() -> &'static std::sync::Mutex<HubAccessCache> {
    HUB_ACCESS_CACHE.get_or_init(|| std::sync::Mutex::new(HubAccessCache::default()))
}

fn normalize_hub_cache_key(base_url: &str, key_id: &str) -> (String, String) {
    (
        base_url.trim().trim_end_matches('/').to_string(),
        key_id.trim().to_string(),
    )
}

/// 立即清空 `(base_url, key_id)` 维度的远程协同白名单内存缓存并推进世代号，
/// 防止切号、登出或显式刷新前的在途旧请求回写过期结果。
pub fn clear_remote_hub_access_cache() {
    if let Ok(mut cache) = hub_access_cache().lock() {
        cache.epoch = cache.epoch.wrapping_add(1);
        cache.entries.clear();
    }
}

fn get_cached_remote_hub_access(base_url: &str, key_id: &str) -> Option<bool> {
    let key = normalize_hub_cache_key(base_url, key_id);
    let cache = hub_access_cache().lock().ok()?;
    let entry = cache.entries.get(&key)?;
    if entry.checked_at.elapsed() < REMOTE_HUB_ACCESS_CACHE_TTL {
        Some(entry.allowed)
    } else {
        None
    }
}

fn set_cached_remote_hub_access(base_url: &str, key_id: &str, allowed: bool) {
    let key = normalize_hub_cache_key(base_url, key_id);
    if key.0.is_empty() || key.1.is_empty() {
        return;
    }
    if let Ok(mut cache) = hub_access_cache().lock() {
        cache.epoch = cache.epoch.wrapping_add(1);
        cache.entries.insert(
            key,
            HubAccessCacheEntry {
                allowed,
                checked_at: std::time::Instant::now(),
            },
        );
    }
}

fn mark_key_hub_access_denied(key_id: &str, derived_hub_url: Option<&str>) {
    let trimmed_key = key_id.trim();
    if trimmed_key.is_empty() {
        return;
    }
    if let Ok(mut cache) = hub_access_cache().lock() {
        cache.epoch = cache.epoch.wrapping_add(1);
        let now = std::time::Instant::now();
        for ((_, existing_key), entry) in cache.entries.iter_mut() {
            if existing_key == trimmed_key {
                entry.allowed = false;
                entry.checked_at = now;
            }
        }
        if let Some(url) = derived_hub_url
            .map(|u| u.trim().trim_end_matches('/'))
            .filter(|u| !u.is_empty())
        {
            cache.entries.insert(
                (url.to_string(), trimmed_key.to_string()),
                HubAccessCacheEntry {
                    allowed: false,
                    checked_at: now,
                },
            );
        }
    }
}

fn begin_remote_hub_access_probe(
    base_url: &str,
    key_id: &str,
    force_refresh: bool,
) -> (Option<bool>, u64) {
    let key = normalize_hub_cache_key(base_url, key_id);
    let Ok(mut cache) = hub_access_cache().lock() else {
        return (None, 0);
    };
    if force_refresh {
        cache.epoch = cache.epoch.wrapping_add(1);
        return (None, cache.epoch);
    }
    if let Some(entry) = cache.entries.get(&key) {
        if entry.checked_at.elapsed() < REMOTE_HUB_ACCESS_CACHE_TTL {
            return (Some(entry.allowed), cache.epoch);
        }
    }
    (None, cache.epoch)
}

fn store_remote_hub_access_if_epoch(base_url: &str, key_id: &str, allowed: bool, start_epoch: u64) {
    let key = normalize_hub_cache_key(base_url, key_id);
    if key.0.is_empty() || key.1.is_empty() {
        return;
    }
    if let Ok(mut cache) = hub_access_cache().lock() {
        if cache.epoch == start_epoch {
            cache.entries.insert(
                key,
                HubAccessCacheEntry {
                    allowed,
                    checked_at: std::time::Instant::now(),
                },
            );
        }
    }
}

fn is_local_mock_hub_url(base_url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(base_url.trim()) else {
        return false;
    };
    matches!(parsed.scheme(), "http" | "https")
        && parsed.host_str().is_some_and(|h| {
            h.eq_ignore_ascii_case("127.0.0.1")
                || h.eq_ignore_ascii_case("localhost")
                || h == "::1"
                || h == "[::1]"
        })
}

fn should_block_network_in_test(paths: &AppPaths, hub_url: &str) -> bool {
    paths.is_test && !is_local_mock_hub_url(hub_url)
}

async fn build_remote_http_client_for_paths(
    paths: &AppPaths,
    timeout: Duration,
    hub_url: &str,
) -> Result<Client, String> {
    install_rustls_provider();
    let builder = Client::builder()
        .timeout(timeout)
        .user_agent(format!("TakoSwitch/{}", env!("CARGO_PKG_VERSION")));
    if paths.is_test && is_local_mock_hub_url(hub_url) {
        return crate::config::apply_proxy_policy(builder, true)
            .build()
            .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"));
    }
    crate::network::build_http_client_for_paths(paths, builder, hub_url).await
}

/// 只读白名单探测：`GET {base_url}/api/desktop/access`。
/// 严格 fail-closed：仅当 HTTP 2xx 且 JSON 中 `allowed == true`（且 `ok`/`success` 非 `false`）时返回 `true`，
/// 其余任何情况（无 Key、超时、网络异常、401/403/404/5xx、非布尔或 `allowed != true`）一律返回 `false`。
pub async fn check_remote_hub_access(client: &Client, base_url: &str, api_key: &str) -> bool {
    let trimmed_base = base_url.trim().trim_end_matches('/');
    let trimmed_key = api_key.trim();
    if trimmed_base.is_empty() || trimmed_key.is_empty() {
        return false;
    }

    let endpoint = format!("{trimmed_base}/api/desktop/access");
    let resp = match client
        .get(&endpoint)
        .bearer_auth(trimmed_key)
        .header(reqwest::header::ACCEPT, "application/json")
        .timeout(REMOTE_HUB_ACCESS_TIMEOUT)
        .send()
        .await
    {
        Ok(r) => r,
        Err(_) => return false,
    };

    if !resp.status().is_success() {
        return false;
    }

    let Ok(payload) = resp.json::<Value>().await else {
        return false;
    };

    if payload.get("ok").and_then(|v| v.as_bool()) == Some(false)
        || payload.get("success").and_then(|v| v.as_bool()) == Some(false)
    {
        return false;
    }

    payload
        .get("allowed")
        .or_else(|| payload.get("data").and_then(|d| d.get("allowed")))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

async fn resolve_remote_hub_access(
    paths: &AppPaths,
    hub_url: &str,
    api_key: &str,
    key_id: &str,
    force_refresh: bool,
) -> bool {
    let trimmed_key = api_key.trim();
    let trimmed_key_id = key_id.trim();
    if trimmed_key.is_empty() || trimmed_key_id.is_empty() || hub_url.trim().is_empty() {
        return false;
    }
    if should_block_network_in_test(paths, hub_url) {
        return false;
    }

    let (cached, start_epoch) =
        begin_remote_hub_access_probe(hub_url, trimmed_key_id, force_refresh);
    if let Some(allowed) = cached {
        return allowed;
    }

    let Ok(client) =
        build_remote_http_client_for_paths(paths, REMOTE_HUB_ACCESS_TIMEOUT, hub_url).await
    else {
        return false;
    };
    let allowed = check_remote_hub_access(&client, hub_url, trimmed_key).await;
    store_remote_hub_access_if_epoch(hub_url, trimmed_key_id, allowed, start_epoch);
    allowed
}

fn hub_url_from_ws_url(ws_url: &str) -> Option<String> {
    const DEVICE_WS_PATH_SUFFIX: &str = "/api/desktop/device/ws";
    let mut parsed = reqwest::Url::parse(ws_url.trim()).ok()?;
    let target_scheme = match parsed.scheme() {
        "wss" => "https",
        "ws" => "http",
        _ => return None,
    };
    parsed.set_scheme(target_scheme).ok()?;
    let prefix = parsed
        .path()
        .trim_end_matches('/')
        .strip_suffix(DEVICE_WS_PATH_SUFFIX)?
        .to_string();
    parsed.set_path(if prefix.is_empty() { "/" } else { &prefix });
    parsed.set_query(None);
    parsed.set_fragment(None);
    Some(parsed.as_str().trim_end_matches('/').to_string())
}

pub fn install_rustls_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

pub fn device_config_path(paths: &AppPaths) -> PathBuf {
    paths.switch_dir().join("device.json")
}

/// 按 `key_id` 隔离本地同步索引文件，防止切号漏同步或误删另一账号云端记忆。
pub fn sync_index_path(paths: &AppPaths, key_id: &str) -> PathBuf {
    let safe_key: String = key_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect();
    let suffix = if safe_key.is_empty() {
        "default"
    } else {
        safe_key.as_str()
    };
    paths
        .switch_dir()
        .join(format!("local-sync-index-{suffix}.json"))
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn unix_now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

fn current_device_name() -> String {
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("scutil")
            .args(["--get", "ComputerName"])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return s.chars().take(64).collect();
                }
            }
        }
    }
    if let Ok(out) = crate::win_quiet::quiet(std::process::Command::new("hostname")).output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return s.chars().take(64).collect();
            }
        }
    }
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Tako Switch Desktop".to_string())
        .chars()
        .take(64)
        .collect()
}

pub fn normalize_client_id(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "antigravity" => "agy".to_string(),
        "claude-code" | "claude_code" => "claude".to_string(),
        "cursor" => "cursor".to_string(),
        "vscode" | "vs-code" | "vs_code" | "copilot" | "github-copilot" | "github_copilot" => {
            "vscode".to_string()
        }
        "cline" => "cline".to_string(),
        "roo" | "roo-code" | "roo_code" | "roocode" => "roo".to_string(),
        "windsurf" | "codeium" => "windsurf".to_string(),
        "kiro" | "kiro-cli" | "kiro_cli" => "kiro".to_string(),
        "trae" | "traex" | "trae-cn" | "trae_cn" => "traex".to_string(),
        _ => lower,
    }
}

fn non_empty_trimmed_str(val: Option<&Value>) -> Option<&str> {
    val.and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn truncate_trimmed_str(val: Option<&Value>, max_chars: usize) -> Option<String> {
    non_empty_trimmed_str(val).map(|s| truncate_chars(s, max_chars))
}

fn redact_and_truncate_trimmed_str(val: Option<&Value>, max_chars: usize) -> Option<String> {
    non_empty_trimmed_str(val).map(|s| {
        let redacted = redact_uplink_secrets(s);
        truncate_chars(&redacted, max_chars)
    })
}

const REDACTED_MARKER: &str = "[REDACTED]";

fn is_ascii_ident_boundary_prev(input: &str, byte_idx: usize) -> bool {
    if byte_idx == 0 {
        return true;
    }
    match input[..byte_idx].chars().next_back() {
        Some(c) => !(c.is_ascii_alphanumeric() || c == '_' || c == '-'),
        None => true,
    }
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn is_bearer_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+' | b'/' | b'=' | b'~')
}

fn is_sensitive_kv_key(key_lower: &str) -> bool {
    const SUFFIXES: &[&str] = &[
        "api_key",
        "apikey",
        "api-key",
        "secret",
        "secret_key",
        "secret-key",
        "device_secret",
        "pin_key",
        "pin_key_hex",
        "remote_pin_key_hex",
        "pin_proof",
        "hmac",
        "token",
        "password",
        "passwd",
        "access_key",
        "access-key",
        "accesskey",
        "csrf_token",
        "csrf-token",
    ];
    SUFFIXES.iter().any(|suf| {
        if key_lower == *suf {
            return true;
        }
        if let Some(prefix) = key_lower.strip_suffix(suf) {
            matches!(prefix.as_bytes().last(), Some(b'_') | Some(b'-'))
        } else {
            false
        }
    })
}

fn is_sensitive_cli_flag(flag_lower: &str) -> bool {
    matches!(
        flag_lower,
        "token"
            | "auth-token"
            | "access-token"
            | "csrf-token"
            | "password"
            | "passwd"
            | "api-key"
            | "apikey"
            | "secret"
            | "client-secret"
            | "access-key"
    )
}

fn should_skip_redacting_kv_value(val: &str, quoted: bool) -> bool {
    let trimmed = val.trim();
    if trimmed.is_empty() || trimmed == REDACTED_MARKER {
        return true;
    }
    if matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "true" | "false" | "null" | "none" | "undefined"
    ) {
        return true;
    }
    if !quoted && trimmed.len() < 3 {
        return true;
    }
    // 绝不误伤本地路径
    if trimmed.starts_with("/Users/")
        || trimmed.starts_with("/home/")
        || trimmed.starts_with("/tmp/")
        || trimmed.starts_with("/var/")
        || trimmed.starts_with("/etc/")
        || trimmed.starts_with("./")
        || trimmed.starts_with("../")
        || trimmed.starts_with("~/")
    {
        return true;
    }
    false
}

fn redact_pem_private_keys(input: &str) -> String {
    const BEGIN_PREFIX: &str = "-----BEGIN ";
    const PRIVATE_KEY_TAIL: &str = "PRIVATE KEY-----";
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = input[pos..].find(BEGIN_PREFIX) {
        let start = pos + rel;
        let after_begin = start + BEGIN_PREFIX.len();
        let search_limit = input.len().min(after_begin + 64);
        let mut limit = search_limit;
        while limit > after_begin && !input.is_char_boundary(limit) {
            limit -= 1;
        }
        let header_slice = &input[after_begin..limit];
        if let Some(tail_rel) = header_slice.find(PRIVATE_KEY_TAIL) {
            let label = &header_slice[..tail_rel];
            if label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b' ' || b == b'-')
            {
                let body_start = after_begin + tail_rel + PRIVATE_KEY_TAIL.len();
                out.push_str(&input[pos..start]);
                out.push_str(REDACTED_MARKER);
                if let Some(end_rel) = input[body_start..].find("-----END ") {
                    let end_marker_start = body_start + end_rel;
                    if let Some(end_tail_rel) =
                        input[end_marker_start..].find(PRIVATE_KEY_TAIL)
                    {
                        pos = end_marker_start + end_tail_rel + PRIVATE_KEY_TAIL.len();
                        continue;
                    }
                }
                pos = input.len();
                break;
            }
        }
        out.push_str(&input[pos..after_begin]);
        pos = after_begin;
    }
    out.push_str(&input[pos..]);
    out
}

fn redact_url_userinfo(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = input[pos..].find("://") {
        let sep = pos + rel;
        let has_scheme = input[pos..sep]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        let auth_start = sep + 3;
        if !has_scheme || auth_start >= input.len() {
            out.push_str(&input[pos..auth_start]);
            pos = auth_start;
            continue;
        }
        let mut auth_end = input.len();
        for (off, ch) in input[auth_start..].char_indices() {
            if ch.is_whitespace()
                || matches!(ch, '/' | '?' | '#' | '"' | '\'' | '>' | ')' | ']' | ',')
            {
                auth_end = auth_start + off;
                break;
            }
        }
        let authority = &input[auth_start..auth_end];
        if let Some(at_rel) = authority.rfind('@') {
            let userinfo = &authority[..at_rel];
            if let Some(colon_rel) = userinfo.find(':') {
                if colon_rel > 0
                    && colon_rel + 1 < userinfo.len()
                    && userinfo != REDACTED_MARKER
                {
                    out.push_str(&input[pos..auth_start]);
                    out.push_str(REDACTED_MARKER);
                    out.push_str(&authority[at_rel..]);
                    pos = auth_end;
                    continue;
                }
            }
        }
        out.push_str(&input[pos..auth_start]);
        pos = auth_start;
    }
    out.push_str(&input[pos..]);
    out
}

fn ascii_starts_with_ignore_case(s: &str, pat: &str) -> bool {
    s.len() >= pat.len()
        && s.is_char_boundary(pat.len())
        && s[..pat.len()].eq_ignore_ascii_case(pat)
}

fn redact_auth_headers_and_bearer(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut pos = 0usize;

    while pos < input.len() {
        let rest = &input[pos..];

        // 1. Authorization: ...
        if ascii_starts_with_ignore_case(rest, "authorization")
            && is_ascii_ident_boundary_prev(input, pos)
        {
            let mut cur = pos + "authorization".len();
            if cur < bytes.len() && matches!(bytes[cur], b'"' | b'\'') {
                cur += 1;
            }
            while cur < bytes.len() && matches!(bytes[cur], b' ' | b'\t') {
                cur += 1;
            }
            if cur < bytes.len() && bytes[cur] == b':' {
                cur += 1;
                while cur < bytes.len() && matches!(bytes[cur], b' ' | b'\t') {
                    cur += 1;
                }
                let quote = if cur < bytes.len() && matches!(bytes[cur], b'"' | b'\'') {
                    let q = bytes[cur];
                    cur += 1;
                    Some(q)
                } else {
                    None
                };
                // 若带方案名（Bearer / Basic / Token / Digest），保留方案名
                let after_prefix = &input[cur..];
                for scheme in ["bearer", "basic", "token", "digest"] {
                    if ascii_starts_with_ignore_case(after_prefix, scheme) {
                        let next = cur + scheme.len();
                        if next < bytes.len() && matches!(bytes[next], b' ' | b'\t') {
                            cur = next;
                            while cur < bytes.len() && matches!(bytes[cur], b' ' | b'\t') {
                                cur += 1;
                            }
                            break;
                        }
                    }
                }
                let val_start = cur;
                let mut val_end = val_start;
                if let Some(q) = quote {
                    for (off, ch) in input[val_start..].char_indices() {
                        if ch as u32 == q as u32 || ch == '\n' || ch == '\r' {
                            val_end = val_start + off;
                            break;
                        }
                        val_end = val_start + off + ch.len_utf8();
                    }
                } else {
                    for (off, ch) in input[val_start..].char_indices() {
                        if ch.is_whitespace()
                            || matches!(ch, '"' | '\'' | ',' | ';' | '}' | ']' | ')')
                        {
                            val_end = val_start + off;
                            break;
                        }
                        val_end = val_start + off + ch.len_utf8();
                    }
                }
                let val = &input[val_start..val_end];
                if !val.trim().is_empty() {
                    out.push_str(&input[pos..val_start]);
                    out.push_str(REDACTED_MARKER);
                    pos = val_end;
                    continue;
                }
            }
        }

        // 2. Bearer <token>
        if ascii_starts_with_ignore_case(rest, "bearer")
            && is_ascii_ident_boundary_prev(input, pos)
        {
            let mut cur = pos + "bearer".len();
            if cur < bytes.len() && matches!(bytes[cur], b' ' | b'\t') {
                while cur < bytes.len() && matches!(bytes[cur], b' ' | b'\t') {
                    cur += 1;
                }
                let tok_start = cur;
                while cur < bytes.len() && is_bearer_token_char(bytes[cur]) {
                    cur += 1;
                }
                let tok = &input[tok_start..cur];
                if tok.len() >= 8 && tok != REDACTED_MARKER {
                    out.push_str(&input[pos..tok_start]);
                    out.push_str(REDACTED_MARKER);
                    pos = cur;
                    continue;
                }
            }
        }

        let ch = rest.chars().next().unwrap();
        out.push(ch);
        pos += ch.len_utf8();
    }
    out
}

fn scan_value_span(input: &str, val_start: usize, quote: Option<u8>) -> usize {
    let mut val_end = val_start;
    if let Some(q) = quote {
        for (off, ch) in input[val_start..].char_indices() {
            if ch as u32 == q as u32 || ch == '\n' || ch == '\r' {
                return val_start + off;
            }
            val_end = val_start + off + ch.len_utf8();
        }
    } else {
        for (off, ch) in input[val_start..].char_indices() {
            if ch.is_whitespace()
                || matches!(ch, '"' | '\'' | ',' | ';' | '&' | '|' | '}' | ']' | ')')
            {
                return val_start + off;
            }
            val_end = val_start + off + ch.len_utf8();
        }
    }
    val_end
}

fn redact_cli_flags_and_kv_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut pos = 0usize;

    while pos < input.len() {
        let rest = &input[pos..];

        // 1. CLI 参数：--token / --password / --api-key 等
        if rest.starts_with("--")
            && (pos == 0
                || input[..pos]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '(' | '[' | ',')))
        {
            let name_start = pos + 2;
            let mut name_end = name_start;
            while name_end < bytes.len()
                && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'-')
            {
                name_end += 1;
            }
            let flag_lower = input[name_start..name_end].to_ascii_lowercase();
            if is_sensitive_cli_flag(&flag_lower) && name_end < bytes.len() {
                let mut cur = name_end;
                let has_sep = if bytes[cur] == b'=' {
                    cur += 1;
                    true
                } else if matches!(bytes[cur], b' ' | b'\t') {
                    while cur < bytes.len() && matches!(bytes[cur], b' ' | b'\t') {
                        cur += 1;
                    }
                    true
                } else {
                    false
                };
                if has_sep && cur < bytes.len() {
                    let quote = if matches!(bytes[cur], b'"' | b'\'') {
                        let q = bytes[cur];
                        cur += 1;
                        Some(q)
                    } else {
                        None
                    };
                    let val_start = cur;
                    let val_end = scan_value_span(input, val_start, quote);
                    let val = &input[val_start..val_end];
                    let is_next_flag = quote.is_none() && val.starts_with('-');
                    if !is_next_flag && !should_skip_redacting_kv_value(val, quote.is_some()) {
                        out.push_str(&input[pos..val_start]);
                        out.push_str(REDACTED_MARKER);
                        pos = val_end;
                        continue;
                    }
                }
            }
        }

        // 2. 键值型凭据：API_KEY=... / "password": "..." / CSRF_TOKEN=...
        if bytes[pos].is_ascii_alphabetic() && is_ascii_ident_boundary_prev(input, pos) {
            let mut key_end = pos;
            while key_end < bytes.len() && is_token_char(bytes[key_end]) {
                key_end += 1;
            }
            let key_lower = input[pos..key_end].to_ascii_lowercase();
            if is_sensitive_kv_key(&key_lower) {
                let mut cur = key_end;
                if cur < bytes.len() && matches!(bytes[cur], b'"' | b'\'') {
                    cur += 1;
                }
                while cur < bytes.len() && matches!(bytes[cur], b' ' | b'\t') {
                    cur += 1;
                }
                if cur < bytes.len() && matches!(bytes[cur], b'=' | b':') {
                    cur += 1;
                    while cur < bytes.len() && matches!(bytes[cur], b' ' | b'\t') {
                        cur += 1;
                    }
                    let quote = if cur < bytes.len() && matches!(bytes[cur], b'"' | b'\'') {
                        let q = bytes[cur];
                        cur += 1;
                        Some(q)
                    } else {
                        None
                    };
                    let val_start = cur;
                    let val_end = scan_value_span(input, val_start, quote);
                    let val = &input[val_start..val_end];
                    if !should_skip_redacting_kv_value(val, quote.is_some()) {
                        out.push_str(&input[pos..val_start]);
                        out.push_str(REDACTED_MARKER);
                        pos = val_end;
                        continue;
                    }
                }
            }
            out.push_str(&input[pos..key_end]);
            pos = key_end;
            continue;
        }

        let ch = rest.chars().next().unwrap();
        out.push(ch);
        pos += ch.len_utf8();
    }
    out
}

fn match_known_secret_span(input: &str, pos: usize) -> Option<usize> {
    if !is_ascii_ident_boundary_prev(input, pos) {
        return None;
    }
    let rest = &input[pos..];
    let bytes = rest.as_bytes();

    // JWT: eyJ... . eyJ... . sig
    if rest.starts_with("eyJ") {
        let mut end = 0usize;
        while end < bytes.len() && (is_token_char(bytes[end]) || bytes[end] == b'.') {
            end += 1;
        }
        let cand = &rest[..end];
        let mut parts = cand.split('.');
        if let (Some(p1), Some(p2), Some(p3), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        {
            if p1.starts_with("eyJ")
                && p2.starts_with("eyJ")
                && p1.len() >= 6
                && p2.len() >= 6
                && p3.len() >= 6
            {
                return Some(pos + end);
            }
        }
    }

    const PREFIX_RULES: &[(&str, usize)] = &[
        ("sk-ant-", 10),
        ("sk-proj-", 10),
        ("github_pat_", 16),
        ("ghp_", 16),
        ("gho_", 16),
        ("ghu_", 16),
        ("ghs_", 16),
        ("ghr_", 16),
        ("AIza", 20),
        ("sk-", 12),
    ];

    for (prefix, min_tail) in PREFIX_RULES {
        if rest.starts_with(prefix) {
            let mut end = prefix.len();
            while end < bytes.len() && is_token_char(bytes[end]) {
                end += 1;
            }
            if end >= prefix.len() + min_tail {
                return Some(pos + end);
            }
        }
    }

    // AWS Access Key ID: AKIA + 16 uppercase alphanumeric
    if rest.starts_with("AKIA") {
        let mut end = 4usize;
        while end < bytes.len()
            && (bytes[end].is_ascii_uppercase() || bytes[end].is_ascii_digit())
        {
            end += 1;
        }
        if end == 20 && (end == bytes.len() || !is_token_char(bytes[end])) {
            return Some(pos + end);
        }
    }

    None
}

fn redact_known_token_prefixes_and_jwt(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while pos < input.len() {
        if let Some(end) = match_known_secret_span(input, pos) {
            out.push_str(REDACTED_MARKER);
            pos = end;
            continue;
        }
        let ch = input[pos..].chars().next().unwrap();
        out.push(ch);
        pos += ch.len_utf8();
    }
    out
}

/// 纯 Rust、UTF-8 安全的上行自由文本凭据脱敏函数：
/// 仅替换明文密钥/凭据为 `[REDACTED]`，完整保留本地文件路径（如 `/Users/...`）及非敏感内容。
pub fn redact_uplink_secrets(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    let s1 = redact_pem_private_keys(input);
    let s2 = redact_url_userinfo(&s1);
    let s3 = redact_auth_headers_and_bearer(&s2);
    let s4 = redact_cli_flags_and_kv_secrets(&s3);
    redact_known_token_prefixes_and_jwt(&s4)
}

fn parse_ts_millis(raw: Option<&Value>) -> i64 {
    let parsed = match raw {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    };
    if parsed <= 0 {
        0
    } else if parsed < 1_000_000_000_000 {
        parsed.saturating_mul(1000)
    } else {
        parsed
    }
}

fn parse_non_neg_u64(raw: Option<&Value>) -> Option<u64> {
    match raw {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_i64().filter(|&v| v >= 0).map(|v| v as u64))
            .or_else(|| n.as_f64().filter(|v| v.is_finite() && *v >= 0.0).map(|v| v as u64)),
        Some(Value::String(s)) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn normalize_pending_interaction_questions(raw: Option<&Value>) -> Option<Vec<Value>> {
    let arr = raw?.as_array()?;
    let mut out = Vec::new();
    for item in arr.iter().take(16) {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(question) = redact_and_truncate_trimmed_str(obj.get("question"), 400) else {
            continue;
        };
        let mut options = Vec::new();
        if let Some(raw_opts) = obj.get("options").and_then(|v| v.as_array()) {
            for opt in raw_opts.iter().take(32) {
                if let Some(s) = redact_and_truncate_trimmed_str(Some(opt), 200) {
                    options.push(Value::String(s));
                } else if let Some(opt_obj) = opt.as_object() {
                    let label = opt_obj
                        .get("label")
                        .or_else(|| opt_obj.get("text"))
                        .and_then(|v| redact_and_truncate_trimmed_str(Some(v), 200));
                    if let Some(s) = label {
                        options.push(Value::String(s));
                    }
                }
            }
        }
        let multi_select = obj
            .get("multi_select")
            .or_else(|| obj.get("multiSelect"))
            .or_else(|| obj.get("is_multi_select"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        out.push(json!({
            "question": question,
            "options": options,
            "multi_select": multi_select,
        }));
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn normalize_pending_interaction(raw: Option<&Value>) -> Option<Value> {
    let obj = raw?.as_object()?;
    let id = truncate_trimmed_str(obj.get("id"), 128);
    let kind = truncate_trimmed_str(obj.get("kind"), 64);
    let tool_name = truncate_trimmed_str(
        obj.get("tool_name").or_else(|| obj.get("toolName")),
        128,
    );
    let summary = redact_and_truncate_trimmed_str(obj.get("summary"), 400);
    let command = redact_and_truncate_trimmed_str(obj.get("command"), 600);
    // 保留正常本地文件路径，不误伤 file_path
    let file_path = truncate_trimmed_str(
        obj.get("file_path").or_else(|| obj.get("filePath")),
        400,
    );
    let diff_preview = redact_and_truncate_trimmed_str(
        obj.get("diff_preview").or_else(|| obj.get("diffPreview")),
        2000,
    );
    let questions = normalize_pending_interaction_questions(obj.get("questions"));

    if id.is_none()
        && tool_name.is_none()
        && summary.is_none()
        && command.is_none()
        && file_path.is_none()
        && questions.is_none()
    {
        return None;
    }

    let can_respond_remotely = obj
        .get("can_respond_remotely")
        .or_else(|| obj.get("canRespondRemotely"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let created_at = parse_ts_millis(obj.get("created_at").or_else(|| obj.get("createdAt")));

    let mut out = serde_json::Map::new();
    if let Some(v) = id {
        out.insert("id".to_string(), Value::String(v));
    }
    if let Some(v) = kind {
        out.insert("kind".to_string(), Value::String(v));
    }
    if let Some(v) = tool_name {
        out.insert("tool_name".to_string(), Value::String(v));
    }
    if let Some(v) = summary {
        out.insert("summary".to_string(), Value::String(v));
    }
    if let Some(v) = command {
        out.insert("command".to_string(), Value::String(v));
    }
    if let Some(v) = file_path {
        out.insert("file_path".to_string(), Value::String(v));
    }
    if let Some(v) = diff_preview {
        out.insert("diff_preview".to_string(), Value::String(v));
    }
    if let Some(qs) = questions {
        out.insert("questions".to_string(), Value::Array(qs));
    }
    out.insert(
        "can_respond_remotely".to_string(),
        Value::Bool(can_respond_remotely),
    );
    out.insert("created_at".to_string(), json!(created_at));
    Some(Value::Object(out))
}

fn normalize_last_turn_summary(raw: Option<&Value>) -> Option<Value> {
    let obj = raw?.as_object()?;
    let completed_at = parse_ts_millis(
        obj.get("completed_at")
            .or_else(|| obj.get("completedAt")),
    );
    let duration_ms = parse_non_neg_u64(
        obj.get("duration_ms")
            .or_else(|| obj.get("durationMs")),
    );
    let tool_count = parse_non_neg_u64(
        obj.get("tool_count")
            .or_else(|| obj.get("toolCount")),
    )
    .unwrap_or(0);
    let stop_reason = truncate_trimmed_str(
        obj.get("stop_reason")
            .or_else(|| obj.get("stopReason")),
        64,
    );
    let model = truncate_trimmed_str(obj.get("model"), 120);

    if completed_at == 0 && duration_ms.is_none() && tool_count == 0 && stop_reason.is_none() && model.is_none() {
        return None;
    }

    let mut out = serde_json::Map::new();
    out.insert("completed_at".to_string(), json!(completed_at));
    if let Some(d) = duration_ms {
        out.insert("duration_ms".to_string(), json!(d));
    }
    out.insert("tool_count".to_string(), json!(tool_count));
    out.insert(
        "stop_reason".to_string(),
        Value::String(stop_reason.unwrap_or_else(|| "completed".to_string())),
    );
    if let Some(m) = model {
        out.insert("model".to_string(), Value::String(m));
    }
    Some(Value::Object(out))
}

fn normalize_tool_permission_decision(raw: Option<&Value>) -> Option<Value> {
    let obj = raw?.as_object()?;
    let decision = truncate_trimmed_str(obj.get("decision"), 64)?;
    let source = truncate_trimmed_str(obj.get("source"), 120);
    let reason_type = truncate_trimmed_str(
        obj.get("reason_type").or_else(|| obj.get("reasonType")),
        120,
    );
    let mut out = serde_json::Map::new();
    out.insert("decision".to_string(), Value::String(decision));
    if let Some(s) = source {
        out.insert("source".to_string(), Value::String(s));
    }
    if let Some(r) = reason_type {
        out.insert("reason_type".to_string(), Value::String(r));
    }
    Some(Value::Object(out))
}

fn normalize_tool_step(raw: Option<&Value>) -> Option<Value> {
    let obj = raw?.as_object()?;
    let tool_name = truncate_trimmed_str(
        obj.get("tool_name").or_else(|| obj.get("toolName")),
        128,
    );
    let summary = redact_and_truncate_trimmed_str(obj.get("summary"), 240);
    if tool_name.is_none() && summary.is_none() {
        return None;
    }
    let call_id = truncate_trimmed_str(obj.get("call_id").or_else(|| obj.get("callId")), 128);
    let args_preview = redact_and_truncate_trimmed_str(
        obj.get("args_preview").or_else(|| obj.get("argsPreview")),
        400,
    );
    let status = match non_empty_trimmed_str(obj.get("status")).unwrap_or("done") {
        "running" => "running",
        "waiting_approval" => "waiting_approval",
        "error" => "error",
        _ => "done",
    };
    let exit_code = obj
        .get("exit_code")
        .or_else(|| obj.get("exitCode"))
        .and_then(|v| v.as_i64());
    let duration_ms = parse_non_neg_u64(
        obj.get("duration_ms").or_else(|| obj.get("durationMs")),
    );
    let output_preview = redact_and_truncate_trimmed_str(
        obj.get("output_preview")
            .or_else(|| obj.get("outputPreview")),
        800,
    );
    let permission_decision = normalize_tool_permission_decision(
        obj.get("permission_decision")
            .or_else(|| obj.get("permissionDecision")),
    );

    let mut out = serde_json::Map::new();
    out.insert(
        "tool_name".to_string(),
        Value::String(tool_name.unwrap_or_else(|| "tool".to_string())),
    );
    if let Some(cid) = call_id {
        out.insert("call_id".to_string(), Value::String(cid));
    }
    out.insert(
        "summary".to_string(),
        Value::String(summary.unwrap_or_default()),
    );
    if let Some(ap) = args_preview {
        out.insert("args_preview".to_string(), Value::String(ap));
    }
    out.insert("status".to_string(), Value::String(status.to_string()));
    if let Some(ec) = exit_code {
        out.insert("exit_code".to_string(), json!(ec));
    }
    if let Some(dm) = duration_ms {
        out.insert("duration_ms".to_string(), json!(dm));
    }
    if let Some(op) = output_preview {
        out.insert("output_preview".to_string(), Value::String(op));
    }
    if let Some(pd) = permission_decision {
        out.insert("permission_decision".to_string(), pd);
    }
    Some(Value::Object(out))
}

/// 将 `tako mesh list --json` 的 camelCase 会话列表规范化为 Tako Hub / Switch 协议要求的 snake_case（兼容 4 态与 v2 运行时遥测）。
pub fn normalize_mesh_sessions(raw: &Value) -> Vec<Value> {
    let items = if let Some(arr) = raw.as_array() {
        arr
    } else if let Some(arr) = raw.get("sessions").and_then(|v| v.as_array()) {
        arr
    } else {
        return Vec::new();
    };

    items
        .iter()
        .filter_map(|item| {
            let session_id = item
                .get("session_id")
                .or_else(|| item.get("sessionId"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())?;
            let client_raw = item
                .get("client")
                .or_else(|| item.get("source"))
                .and_then(|v| v.as_str())
                .unwrap_or("agy");
            let client = normalize_client_id(client_raw);
            let status = item
                .get("status")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .map(|s| match s {
                    "running" | "waiting_approval" | "idle_online" | "offline_resumable" => s,
                    _ => "offline_resumable",
                })
                .unwrap_or("offline_resumable");
            let title = item
                .get("title")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    item.get("preview")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .map(redact_uplink_secrets)
                .unwrap_or_else(|| session_id.to_string());
            let cwd = non_empty_trimmed_str(item.get("cwd"));

            let mut obj = serde_json::Map::new();
            obj.insert("session_id".to_string(), Value::String(session_id.to_string()));
            obj.insert("client".to_string(), Value::String(client));
            obj.insert("status".to_string(), Value::String(status.to_string()));
            obj.insert("title".to_string(), Value::String(title));
            if let Some(c) = cwd {
                obj.insert("cwd".to_string(), Value::String(c.to_string()));
            }
            if let Some(preview) = redact_and_truncate_trimmed_str(item.get("preview"), 240) {
                obj.insert("preview".to_string(), Value::String(preview));
            }
            if let Some(model) = truncate_trimmed_str(item.get("model"), 120) {
                obj.insert("model".to_string(), Value::String(model));
            }
            let updated_at = parse_ts_millis(
                item.get("updated_at")
                    .or_else(|| item.get("updatedAt")),
            );
            if updated_at > 0 {
                obj.insert("updated_at".to_string(), json!(updated_at));
            }
            if let Some(branch) = truncate_trimmed_str(
                item.get("git_branch").or_else(|| item.get("gitBranch")),
                120,
            ) {
                obj.insert("git_branch".to_string(), Value::String(branch));
            }
            if let Some(activity) = redact_and_truncate_trimmed_str(
                item.get("current_activity")
                    .or_else(|| item.get("currentActivity")),
                200,
            ) {
                obj.insert("current_activity".to_string(), Value::String(activity));
            }
            if let Some(pending) = normalize_pending_interaction(
                item.get("pending_interaction")
                    .or_else(|| item.get("pendingInteraction")),
            ) {
                obj.insert("pending_interaction".to_string(), pending);
            }
            if let Some(summary) = normalize_last_turn_summary(
                item.get("last_turn_summary")
                    .or_else(|| item.get("lastTurnSummary")),
            ) {
                obj.insert("last_turn_summary".to_string(), summary);
            }
            Some(Value::Object(obj))
        })
        .collect()
}

fn normalize_turn_role(raw: Option<&str>) -> String {
    let lower = raw.unwrap_or("").trim().to_ascii_lowercase();
    match lower.as_str() {
        "user" | "human" => "user".to_string(),
        "" | "assistant" | "model" | "ai" => "assistant".to_string(),
        other => other.to_string(),
    }
}

fn extract_turn_text(item: &Value) -> String {
    if let Some(s) = item.get("text").and_then(|v| v.as_str()) {
        return s.to_string();
    }
    if let Some(content) = item.get("content") {
        if let Some(s) = content.as_str() {
            return s.to_string();
        }
        if let Some(arr) = content.as_array() {
            let joined = arr
                .iter()
                .filter_map(|part| {
                    part.as_str()
                        .or_else(|| part.get("text").and_then(|v| v.as_str()))
                })
                .collect::<Vec<_>>()
                .join("\n");
            if !joined.is_empty() {
                return joined;
            }
        }
    }
    String::new()
}

fn extract_turn_ts(item: &Value) -> i64 {
    parse_ts_millis(
        item.get("ts")
            .or_else(|| item.get("timestamp"))
            .or_else(|| item.get("created_at"))
            .or_else(|| item.get("createdAt")),
    )
}

/// 将 `tako mesh read --json` 的真实输出规范化为 Tako Hub 同步 RPC 契约结构（含 v2 工具步骤与实时态透传）：
/// `{"session_id": "...", "turns": [{"turn": 0, "role": "...", "text": "...", "code": "", "ts": 0, "tool"?: {...}}], "next_turn": 2, "status": "...", ...}`
pub fn normalize_mesh_read_result(
    raw: &Value,
    fallback_session_id: &str,
    since_turn: u64,
    limit: usize,
) -> Value {
    let effective_limit = if limit == 0 {
        DEFAULT_MESH_READ_LIMIT
    } else {
        limit.min(MAX_MESH_READ_LIMIT)
    };
    let session_id = raw
        .get("session_id")
        .or_else(|| raw.get("sessionId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_session_id);

    let raw_turns = raw
        .get("turns")
        .or_else(|| raw.get("messages"))
        .and_then(|v| v.as_array());

    let mut turns: Vec<Value> = Vec::new();
    let mut last_turn: Option<u64> = None;
    let mut truncated = false;

    if let Some(arr) = raw_turns {
        let mut valid_count: usize = 0;
        for item in arr {
            if !item.is_object() {
                continue;
            }
            if valid_count >= effective_limit {
                truncated = true;
                break;
            }
            let turn_num = item
                .get("turn")
                .or_else(|| item.get("ordinal"))
                .or_else(|| item.get("index"))
                .and_then(|v| v.as_u64())
                .unwrap_or_else(|| {
                    last_turn
                        .map(|prev| prev.saturating_add(1))
                        .unwrap_or_else(|| since_turn.saturating_add(valid_count as u64))
                });
            let role = normalize_turn_role(item.get("role").and_then(|v| v.as_str()));
            let text = redact_uplink_secrets(&extract_turn_text(item));
            let code = redact_uplink_secrets(
                item.get("code")
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
            );
            let ts = extract_turn_ts(item);

            let mut turn_obj = serde_json::Map::new();
            turn_obj.insert("turn".to_string(), json!(turn_num));
            turn_obj.insert("role".to_string(), Value::String(role));
            turn_obj.insert("text".to_string(), Value::String(text));
            turn_obj.insert("code".to_string(), Value::String(code));
            turn_obj.insert("ts".to_string(), json!(ts));
            if let Some(tool) = normalize_tool_step(item.get("tool")) {
                turn_obj.insert("tool".to_string(), tool);
            }
            turns.push(Value::Object(turn_obj));
            last_turn = Some(turn_num);
            valid_count += 1;
        }
    }

    let cursor_reset = raw
        .get("cursor_reset")
        .or_else(|| raw.get("cursorReset"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let has_more = truncated
        || raw
            .get("has_more")
            .or_else(|| raw.get("hasMore"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
    let has_older = raw
        .get("has_older")
        .or_else(|| raw.get("hasOlder"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let computed_next_turn = if truncated {
        last_turn.map(|t| t.saturating_add(1)).unwrap_or(since_turn)
    } else {
        raw.get("next_turn")
            .or_else(|| raw.get("nextTurn"))
            .and_then(|v| v.as_u64())
            .unwrap_or_else(|| last_turn.map(|t| t.saturating_add(1)).unwrap_or(since_turn))
    };
    let next_turn = if cursor_reset {
        computed_next_turn
    } else {
        computed_next_turn.max(since_turn)
    };

    let status = raw
        .get("status")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");

    let mut out = serde_json::Map::new();
    out.insert("session_id".to_string(), Value::String(session_id.to_string()));
    out.insert("turns".to_string(), Value::Array(turns));
    out.insert("next_turn".to_string(), json!(next_turn));
    if has_more {
        out.insert("has_more".to_string(), Value::Bool(true));
    }
    if has_older {
        out.insert("has_older".to_string(), Value::Bool(true));
    }
    if cursor_reset {
        out.insert("cursor_reset".to_string(), Value::Bool(true));
    }
    out.insert("status".to_string(), Value::String(status.to_string()));
    if let Some(branch) = truncate_trimmed_str(
        raw.get("git_branch").or_else(|| raw.get("gitBranch")),
        120,
    ) {
        out.insert("git_branch".to_string(), Value::String(branch));
    }
    if let Some(activity) = redact_and_truncate_trimmed_str(
        raw.get("current_activity")
            .or_else(|| raw.get("currentActivity")),
        200,
    ) {
        out.insert("current_activity".to_string(), Value::String(activity));
    }
    if let Some(pending) = normalize_pending_interaction(
        raw.get("pending_interaction")
            .or_else(|| raw.get("pendingInteraction")),
    ) {
        out.insert("pending_interaction".to_string(), pending);
    }
    if let Some(summary) = normalize_last_turn_summary(
        raw.get("last_turn_summary")
            .or_else(|| raw.get("lastTurnSummary")),
    ) {
        out.insert("last_turn_summary".to_string(), summary);
    }
    Value::Object(out)
}

/// 规范化 `tako mesh interact --stdin-json --json` 输出为统一 snake_case 响应结构。
pub fn normalize_mesh_interact_result(
    raw: &Value,
    fallback_session_id: &str,
    fallback_action: &str,
    fallback_interaction_id: Option<&str>,
) -> Value {
    let ok = raw
        .get("ok")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| non_empty_trimmed_str(raw.get("error")).is_none());
    let session_id = non_empty_trimmed_str(
        raw.get("session_id").or_else(|| raw.get("sessionId")),
    )
    .unwrap_or(fallback_session_id);
    let interaction_id = non_empty_trimmed_str(
        raw.get("interaction_id")
            .or_else(|| raw.get("interactionId")),
    )
    .or(fallback_interaction_id)
    .unwrap_or("");
    let action = non_empty_trimmed_str(raw.get("action")).unwrap_or(fallback_action);
    let driver = non_empty_trimmed_str(raw.get("driver")).unwrap_or("");
    let resolved = raw.get("resolved").and_then(|v| v.as_bool()).unwrap_or(false);
    let reply_text = raw
        .get("reply_text")
        .or_else(|| raw.get("replyText"))
        .and_then(|v| v.as_str())
        .map(|s| truncate_chars(&redact_uplink_secrets(s), 2000))
        .unwrap_or_default();
    let queued = raw.get("queued").and_then(|v| v.as_bool()).unwrap_or(false);
    let error = raw
        .get("error")
        .and_then(|v| v.as_str())
        .map(|s| truncate_chars(&redact_uplink_secrets(s.trim()), 1000))
        .unwrap_or_default();

    json!({
        "ok": ok,
        "session_id": session_id,
        "interaction_id": interaction_id,
        "action": action,
        "driver": driver,
        "resolved": resolved,
        "reply_text": reply_text,
        "queued": queued,
        "error": error,
    })
}

pub fn load_or_init_device_config(path: &Path) -> DeviceConfigFile {
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(mut parsed) = serde_json::from_str::<DeviceConfigFile>(&raw) {
            if parsed.device_id.trim().is_empty() {
                parsed.device_id = Uuid::new_v4().to_string();
            }
            return parsed;
        }
    }
    let cfg = DeviceConfigFile::new_default();
    let _ = save_device_config(path, &cfg);
    cfg
}

pub fn save_device_config(path: &Path, cfg: &DeviceConfigFile) -> Result<(), String> {
    let serialized =
        serde_json::to_vec_pretty(cfg).map_err(|e| format!("序列化 device.json 失败: {e}"))?;
    write_atomic(path, &serialized, true)
}

/// 校验缓存的 `ws_url` 与目标 `base_url`（`normalized_remote_hub_url()`）是否同源且路径前缀匹配：
/// 要求 scheme 安全匹配（`wss`<->`https` 或 `ws`<->`http`）、`(host, port)` 归一化默认端口 `80`/`443` 一致，
/// 且 `ws.path()` 精确匹配 `{base_prefix}/api/desktop/device/ws`（防止同域旧单体 `/api/...` 或不同前缀脑裂）。
pub fn is_same_hub_origin(ws_url: &str, base_url: &str) -> bool {
    const DEVICE_WS_PATH_SUFFIX: &str = "/api/desktop/device/ws";

    let Ok(ws) = reqwest::Url::parse(ws_url.trim()) else {
        return false;
    };
    let Ok(base) = reqwest::Url::parse(base_url.trim()) else {
        return false;
    };
    if !ws.username().is_empty()
        || ws.password().is_some()
        || !base.username().is_empty()
        || base.password().is_some()
    {
        return false;
    }
    let ws_tls = match ws.scheme() {
        "wss" => true,
        "ws" => false,
        _ => return false,
    };
    let base_tls = match base.scheme() {
        "https" => true,
        "http" => false,
        _ => return false,
    };
    if ws_tls != base_tls {
        return false;
    }
    let (Some(ws_host), Some(base_host)) = (ws.host_str(), base.host_str()) else {
        return false;
    };
    let (Some(ws_port), Some(base_port)) =
        (ws.port_or_known_default(), base.port_or_known_default())
    else {
        return false;
    };
    if !ws_host.eq_ignore_ascii_case(base_host) || ws_port != base_port {
        return false;
    }

    let base_prefix = base.path().trim_end_matches('/');
    let ws_path = ws.path().trim_end_matches('/');
    let expected_ws_path = format!("{base_prefix}{DEVICE_WS_PATH_SUFFIX}");
    ws_path == expected_ws_path
}

fn is_active_binding_for_hub(binding: &DeviceBinding, hub_url: &str) -> bool {
    binding.status == "active"
        && !binding.device_secret.is_empty()
        && is_same_hub_origin(&binding.ws_url, hub_url)
}

/// 根据 `key_id` 隔离绑定设备；每个账号拥有独立 UUID v4 `device_id`，绝不跨账号复用。
/// 当 `wait_secs > 0` 时附加 `?wait=<secs>`（上限 25 秒），支持服务端长轮询秒级认领网页授权。
pub async fn bind_if_needed_with_wait(
    client: &Client,
    base_url: &str,
    bearer_key: &str,
    key_id: &str,
    device_cfg_path: &Path,
    wait_secs: u64,
) -> Result<BindOutcome, String> {
    let mut cfg = load_or_init_device_config(device_cfg_path);
    let (device_id, assigned_new) = cfg.ensure_device_id_for_key(key_id);
    if assigned_new {
        let _ = save_device_config(device_cfg_path, &cfg);
    }

    if let Some(existing) = cfg.binding_for_key(key_id) {
        if is_active_binding_for_hub(existing, base_url) {
            return Ok(BindOutcome::Active(existing.clone()));
        }
    }

    let endpoint = if wait_secs > 0 {
        format!(
            "{}/api/desktop/devices/bind?wait={}",
            base_url.trim_end_matches('/'),
            wait_secs.min(APPROVAL_LONG_POLL_WAIT_SECS)
        )
    } else {
        format!(
            "{}/api/desktop/devices/bind",
            base_url.trim_end_matches('/')
        )
    };
    let body = json!({
        "device_id": device_id,
        "name": current_device_name(),
        "platform": current_platform(),
        "switch_version": env!("CARGO_PKG_VERSION"),
    });

    let resp = client
        .post(&endpoint)
        .bearer_auth(bearer_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("设备绑定请求失败（请检查直连网络或代理配置）: {e}"))?;

    let status = resp.status();
    let payload: Value = resp.json().await.unwrap_or_else(|_| json!({}));
    let biz_ok = payload.get("success").and_then(|v| v.as_bool()) != Some(false);

    if status.is_success() && biz_ok {
        let data = payload.get("data").unwrap_or(&payload);
        let secret = data
            .get("device_secret")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "服务端未返回有效的 device_secret".to_string())?
            .to_string();
        let ws_url = data
            .get("ws_url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "服务端未返回有效的 ws_url".to_string())?
            .to_string();
        if !is_same_hub_origin(&ws_url, base_url) {
            return Err(
                "服务端返回的 ws_url 与当前 Hub 不同源或协议降级，已拒绝保存设备凭据"
                    .to_string(),
            );
        }
        let returned_id = data
            .get("device_id")
            .and_then(|v| v.as_str())
            .filter(|s| Uuid::parse_str(s.trim()).is_ok())
            .unwrap_or(&device_id)
            .to_string();

        let binding = DeviceBinding {
            device_id: returned_id,
            device_secret: secret,
            ws_url,
            status: "active".to_string(),
        };
        cfg.set_binding(key_id, binding.clone());
        save_device_config(device_cfg_path, &cfg)?;
        return Ok(BindOutcome::Active(binding));
    }

    let code = payload.get("code").and_then(|v| v.as_str()).unwrap_or("");
    let message = payload
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("设备绑定未通过");

    if status.as_u16() == 403 && is_gray_required_payload(&payload) {
        set_cached_remote_hub_access(base_url, key_id, false);
        let gray_msg = payload
            .get("message")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("当前账号暂未开通手机远程协同访问权限");
        return Ok(BindOutcome::GrayNotAllowed(gray_msg.to_string()));
    }

    if status.as_u16() == 403 && code == "require_web_confirm" {
        cfg.set_binding(
            key_id,
            DeviceBinding {
                device_id,
                device_secret: String::new(),
                ws_url: String::new(),
                status: "pending_approval".to_string(),
            },
        );
        save_device_config(device_cfg_path, &cfg)?;
        return Ok(BindOutcome::PendingApproval(
            "请在网页工作台或手机端『已登录设备』点击一次「授权此电脑」".to_string(),
        ));
    }

    if status.as_u16() == 403 && code == "device_revoked" {
        cfg.mark_revoked(key_id);
        let _ = save_device_config(device_cfg_path, &cfg);
        return Ok(BindOutcome::Revoked(
            "该电脑已被手机端吊销，请重新开启协同或换用新密钥".to_string(),
        ));
    }

    if status.as_u16() == 403 && code == "enterprise_not_supported" {
        cfg.set_binding(
            key_id,
            DeviceBinding {
                device_id,
                device_secret: String::new(),
                ws_url: String::new(),
                status: "enterprise_not_supported".to_string(),
            },
        );
        let _ = save_device_config(device_cfg_path, &cfg);
        return Ok(BindOutcome::EnterpriseNotSupported(
            "企业模式账号暂不支持手机远程协同".to_string(),
        ));
    }

    Err(format!("设备绑定失败 (HTTP {status}): {message}"))
}

/// 零等待绑定入口（首次绑定/外部调用立即返回，不阻塞弹出网页授权）。
pub async fn bind_if_needed(
    client: &Client,
    base_url: &str,
    bearer_key: &str,
    key_id: &str,
    device_cfg_path: &Path,
) -> Result<BindOutcome, String> {
    bind_if_needed_with_wait(client, base_url, bearer_key, key_id, device_cfg_path, 0).await
}

/// 生成重连延迟：收到 Close `1001 "server_rollover"` 时跳过退避，抖动 300–1200ms 立即重连。
pub fn compute_reconnect_delay(is_rollover: bool, attempt: u32) -> Duration {
    let mut rng = rand::thread_rng();
    if is_rollover {
        let jitter_ms = rng.gen_range(300..=1200);
        return Duration::from_millis(jitter_ms);
    }
    let exp = attempt.min(5);
    let base_ms = 1_000u64.saturating_mul(1u64 << exp).min(30_000);
    let jitter_ms = rng.gen_range(0..=500);
    Duration::from_millis(base_ms + jitter_ms)
}

pub fn is_rollover_close_frame(
    frame: Option<&tokio_tungstenite::tungstenite::protocol::CloseFrame<'_>>,
) -> bool {
    let Some(f) = frame else {
        return false;
    };
    let code_u16: u16 = match f.code {
        CloseCode::Away => ROLLOVER_CLOSE_CODE,
        other => other.into(),
    };
    code_u16 == ROLLOVER_CLOSE_CODE && f.reason.as_ref() == ROLLOVER_CLOSE_REASON
}

pub fn is_revoked_close_frame(
    frame: Option<&tokio_tungstenite::tungstenite::protocol::CloseFrame<'_>>,
) -> bool {
    let Some(f) = frame else {
        return false;
    };
    let code_u16: u16 = match f.code {
        CloseCode::Policy => REVOKED_CLOSE_CODE,
        other => other.into(),
    };
    code_u16 == REVOKED_CLOSE_CODE && f.reason.as_ref().eq_ignore_ascii_case("revoked")
}

pub fn is_remote_disconnect_close_frame(
    frame: Option<&tokio_tungstenite::tungstenite::protocol::CloseFrame<'_>>,
) -> bool {
    let Some(f) = frame else {
        return false;
    };
    let reason = f.reason.as_ref().trim();
    reason.eq_ignore_ascii_case("remote_disconnect")
        || reason.eq_ignore_ascii_case("remote_disconnected")
}

pub fn is_gray_not_allowed_close_frame(
    frame: Option<&tokio_tungstenite::tungstenite::protocol::CloseFrame<'_>>,
) -> bool {
    let Some(f) = frame else {
        return false;
    };
    let code_u16: u16 = match f.code {
        CloseCode::Policy => REVOKED_CLOSE_CODE,
        other => other.into(),
    };
    code_u16 == REVOKED_CLOSE_CODE && f.reason.as_ref().eq_ignore_ascii_case("gray_required")
}

fn json_field_matches_ci(obj: &Value, key: &str, expected: &str) -> bool {
    obj.get(key)
        .and_then(|v| v.as_str())
        .is_some_and(|s| s.trim().eq_ignore_ascii_case(expected))
}

/// 统一识别服务端返回的 `gray_required` 业务体（兼容顶层及 `data`/`error` 下的 `code` 或 `reason`，忽略大小写）。
pub fn is_gray_required_payload(v: &Value) -> bool {
    let check = |obj: &Value| {
        json_field_matches_ci(obj, "code", "gray_required")
            || json_field_matches_ci(obj, "reason", "gray_required")
    };
    check(v)
        || v.get("data").is_some_and(check)
        || v.get("error").is_some_and(check)
}

fn is_explicit_revoked_payload(v: &Value) -> bool {
    let check = |obj: &Value| {
        json_field_matches_ci(obj, "code", "device_revoked")
            || json_field_matches_ci(obj, "code", "revoked")
            || json_field_matches_ci(obj, "reason", "device_revoked")
            || json_field_matches_ci(obj, "reason", "revoked")
    };
    check(v)
        || v.get("data").is_some_and(check)
        || v.get("error").is_some_and(check)
}

fn decode_http_chunked_body(raw: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 0usize;
    let mut out = Vec::new();
    while pos < raw.len() {
        let rest = &raw[pos..];
        let crlf_rel = rest.windows(2).position(|w| w == b"\r\n")?;
        let size_line = std::str::from_utf8(&rest[..crlf_rel]).ok()?;
        let hex_part = size_line.split(';').next()?.trim();
        if hex_part.is_empty() {
            return None;
        }
        let chunk_size = usize::from_str_radix(hex_part, 16).ok()?;
        pos += crlf_rel + 2;
        if chunk_size == 0 {
            return Some(out);
        }
        if pos >= raw.len() {
            break;
        }
        let available = raw.len() - pos;
        let take = chunk_size.min(available);
        out.extend_from_slice(&raw[pos..pos + take]);
        pos += take;
        if available < chunk_size {
            break;
        }
        if raw.get(pos..pos + 2) == Some(b"\r\n") {
            pos += 2;
        } else if pos < raw.len() {
            return None;
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn parse_ws_http_error_json(
    resp: &tokio_tungstenite::tungstenite::http::Response<Option<Vec<u8>>>,
) -> Option<Value> {
    let raw = resp.body().as_deref()?;
    let trimmed_start = raw
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(raw.len());
    let slice = &raw[trimmed_start..];
    if slice.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_slice::<Value>(slice) {
        return Some(val);
    }
    let decoded = decode_http_chunked_body(slice)?;
    serde_json::from_slice::<Value>(&decoded).ok()
}

fn ws_http_header_matches_ci(
    resp: &tokio_tungstenite::tungstenite::http::Response<Option<Vec<u8>>>,
    header_names: &[&str],
    expected: &str,
) -> bool {
    header_names.iter().any(|name| {
        resp.headers()
            .get(*name)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.trim().eq_ignore_ascii_case(expected))
    })
}

pub fn is_gray_not_allowed_ws_error(err: &WsError) -> bool {
    match err {
        WsError::Http(resp) if resp.status().as_u16() == 403 => {
            if ws_http_header_matches_ci(
                resp,
                &[
                    "x-tako-error-code",
                    "x-tako-reason",
                    "x-error-code",
                    "x-gray-reason",
                ],
                "gray_required",
            ) {
                return true;
            }
            parse_ws_http_error_json(resp).is_some_and(|v| is_gray_required_payload(&v))
        }
        _ => false,
    }
}

pub fn is_explicit_device_revoked_ws_error(err: &WsError) -> bool {
    match err {
        WsError::Http(resp) => match resp.status().as_u16() {
            401 => true,
            403 => {
                if ws_http_header_matches_ci(
                    resp,
                    &["x-tako-error-code", "x-tako-reason", "x-error-code"],
                    "device_revoked",
                ) || ws_http_header_matches_ci(
                    resp,
                    &["x-tako-error-code", "x-tako-reason", "x-error-code"],
                    "revoked",
                ) {
                    return true;
                }
                parse_ws_http_error_json(resp).is_some_and(|v| is_explicit_revoked_payload(&v))
            }
            _ => false,
        },
        _ => false,
    }
}

pub fn is_auth_rejected_ws_error(err: &WsError) -> bool {
    match err {
        WsError::Http(resp) => matches!(resp.status().as_u16(), 401 | 403),
        _ => false,
    }
}

/// 当 WS 握手返回 HTTP 403 但未包含明确 `device_revoked` 业务码（例如 chunked/TCP 分包导致空 body）时，
/// 用本地当前密钥只读复查一次 `GET /api/desktop/access`，防止把灰度未命中误标成 `revoked`。
async fn recheck_hub_access_after_ambiguous_ws_403(
    paths: &AppPaths,
    key_id: &str,
    ws_url: &str,
) -> Option<bool> {
    let hub_url = hub_url_from_ws_url(ws_url)?;
    if should_block_network_in_test(paths, &hub_url) {
        return None;
    }
    let auth = read_switch_auth(paths);
    let api_key = if auth.active_key_id.as_deref().map(str::trim) == Some(key_id) {
        auth.api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    } else {
        None
    }
    .or_else(|| {
        auth.saved_keys
            .iter()
            .find(|item| {
                item.id.trim() == key_id
                    || crate::config::key_profile_id(&item.api_key) == key_id
            })
            .map(|item| item.api_key.trim().to_string())
            .filter(|s| !s.is_empty())
    })
    .or_else(|| {
        auth.api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && crate::config::key_profile_id(s) == key_id)
            .map(str::to_string)
    })?;

    let client =
        build_remote_http_client_for_paths(paths, REMOTE_HUB_ACCESS_TIMEOUT, &hub_url)
            .await
            .ok()?;
    Some(check_remote_hub_access(&client, &hub_url, &api_key).await)
}

/// 强制终止子进程及其整棵进程树。
/// 入口强制拦截 `pid <= 1` 或超出 `i32::MAX` 的非法 PID，防止 Unix `kill(-(pid as i32), SIGKILL)`
/// 误杀当前进程组（`pid == 0`）或当前用户全部进程（`pid == 1`）。
pub fn kill_process_tree(pid: u32) {
    if pid <= 1 || pid > i32::MAX as u32 {
        return;
    }
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        const SIGKILL: i32 = 9;
        unsafe {
            let _ = kill(-(pid as i32), SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        let _ = crate::win_quiet::quiet(std::process::Command::new("taskkill"))
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();
    }
}

/// 构造 GUI App 安全 PATH（与 `cli_tools.rs` 约定一致）。
pub fn build_gui_safe_path(tako_home: &Path) -> String {
    let home = tako_home
        .parent()
        .map(Path::to_path_buf)
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));

    let mut dirs: Vec<PathBuf> = vec![
        tako_home.join("bin"),
        home.join(".local").join("bin"),
        home.join(".gemini").join("bin"),
        home.join(".npm-global").join("bin"),
        home.join(".volta").join("bin"),
        home.join(".bun").join("bin"),
        home.join("bin"),
    ];
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/usr/bin"));
        dirs.push(PathBuf::from("/bin"));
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
    if let Some(existing) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&existing) {
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }
    std::env::join_paths(dirs)
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|_| std::env::var("PATH").unwrap_or_default())
}

fn resolve_tako_cli_or_path(tako_home: &Path, safe_path: &str) -> Option<(PathBuf, Vec<String>)> {
    if let Some(inv) = resolve_tako_cli_invocation(tako_home) {
        return Some(inv);
    }
    for dir in std::env::split_paths(safe_path) {
        let names: &[&str] = if cfg!(windows) {
            &["tako.cmd", "tako.exe", "tako.bat", "tako"]
        } else {
            &["tako"]
        };
        for name in names {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some((cand, Vec::new()));
            }
        }
    }
    None
}

/// 异步调用 `tako mesh <subcmd> --stdin-json --json`（支持超时整树强杀与 GUI 安全 PATH）。
pub async fn run_tako_mesh_async(
    tako_home: &Path,
    subcmd: &str,
    stdin_payload: Option<&Value>,
    timeout: Duration,
    on_spawn: Option<impl FnOnce(u32) + Send>,
) -> Result<Value, String> {
    let safe_path = build_gui_safe_path(tako_home);
    let (program, mut args) = resolve_tako_cli_or_path(tako_home, &safe_path)
        .ok_or_else(|| "本机尚未安装 Tako CLI（~/.tako 或 PATH）".to_string())?;
    args.push("mesh".to_string());
    args.push(subcmd.to_string());
    if stdin_payload.is_some() {
        args.push("--stdin-json".to_string());
    }
    args.push("--json".to_string());

    let mut cmd = crate::win_quiet::quiet_tokio(TokioCommand::new(program));
    cmd.args(&args)
        .env("TAKO_HOME", tako_home)
        .env("PATH", &safe_path)
        .stdin(if stdin_payload.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(unix)]
    {
        cmd.process_group(0);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 tako mesh {subcmd} 失败: {e}"))?;

    let pid_opt = child.id();
    if let (Some(cb), Some(pid)) = (on_spawn, pid_opt) {
        cb(pid);
    }

    if let Some(payload) = stdin_payload {
        if let Some(mut stdin) = child.stdin.take() {
            let bytes = serde_json::to_vec(payload)
                .map_err(|e| format!("序列化 tako mesh 参数失败: {e}"))?;
            let _ = stdin.write_all(&bytes).await;
            let _ = stdin.shutdown().await;
        }
    }

    let output = match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(res) => res.map_err(|e| format!("等待 tako mesh {subcmd} 失败: {e}"))?,
        Err(_) => {
            if let Some(pid) = pid_opt {
                kill_process_tree(pid);
            }
            return Err(format!(
                "执行 tako mesh {subcmd} 超时（{} 秒），已强制终止子进程树",
                timeout.as_secs()
            ));
        }
    };

    let stdout_text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if let Some(last_line) = stdout_text.lines().last() {
        if let Ok(parsed) = serde_json::from_str::<Value>(last_line) {
            return Ok(parsed);
        }
    }

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("tako mesh {subcmd} 退出码 {}", output.status)
        } else {
            stderr
        });
    }
    serde_json::from_str(&stdout_text)
        .map_err(|e| format!("解析 tako mesh {subcmd} JSON 输出失败: {e}"))
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn is_async_launch_result(action: &str, val: &Value) -> bool {
    action == "launch"
        && val.get("ok").and_then(|v| v.as_bool()).unwrap_or(false)
        && (val.get("async").and_then(|v| v.as_bool()) == Some(true)
            || val.get("running").and_then(|v| v.as_bool()) == Some(true))
}

/// 按 `action` 格式化 `tako mesh` JSON 输出供手机端展示。
pub fn format_mesh_task_summary(action: &str, val: &Value) -> String {
    let ok = val.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    if !ok {
        let err = val
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("执行失败");
        return truncate_chars(err, 4000);
    }

    let raw = match action {
        "launch" => {
            let reply = val
                .get("replyText")
                .or_else(|| val.get("reply_text"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            if is_async_launch_result("launch", val) {
                reply
                    .unwrap_or("已在后台秒速启动，正切入实时会话流")
                    .to_string()
            } else {
                reply.unwrap_or("执行完成").to_string()
            }
        }
        "read" => {
            if let Some(turns) = val.get("turns").and_then(|v| v.as_array()) {
                if turns.is_empty() {
                    "该会话暂无新消息".to_string()
                } else {
                    turns
                        .iter()
                        .map(|t| {
                            let role = t.get("role").and_then(|v| v.as_str()).unwrap_or("assistant");
                            let text = t.get("text").and_then(|v| v.as_str()).unwrap_or("");
                            format!("[{role}] {text}")
                        })
                        .collect::<Vec<_>>()
                        .join("\n\n")
                }
            } else {
                "已读取会话".to_string()
            }
        }
        "list" => {
            let sessions = normalize_mesh_sessions(val);
            if sessions.is_empty() {
                "当前本机无活跃会话".to_string()
            } else {
                let lines = sessions
                    .iter()
                    .take(20)
                    .map(|s| {
                        let id = s.get("session_id").and_then(|v| v.as_str()).unwrap_or("");
                        let client = s.get("client").and_then(|v| v.as_str()).unwrap_or("");
                        let status = s.get("status").and_then(|v| v.as_str()).unwrap_or("");
                        let title = s.get("title").and_then(|v| v.as_str()).unwrap_or("");
                        format!("• [{client} · {status}] {title} ({id})")
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                format!("共 {} 个会话：\n{lines}", sessions.len())
            }
        }
        "chat" => {
            if val.get("queued").and_then(|v| v.as_bool()).unwrap_or(false) {
                let extra = val
                    .get("replyText")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty());
                match extra {
                    Some(msg) => format!("消息已投递到目标会话邮箱，等待对方空闲处理：{msg}"),
                    None => "消息已投递到目标会话邮箱，等待对方空闲处理".to_string(),
                }
            } else {
                val.get("replyText")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("已发送消息")
                    .to_string()
            }
        }
        _ => val
            .get("replyText")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("执行完成")
            .to_string(),
    };
    truncate_chars(&raw, 4000)
}

fn build_sync_sources_json(cfg: &DeviceConfigFile, idx_path: &Path) -> Value {
    if cfg.sync_dirs.is_empty() {
        return json!([]);
    }
    let idx = load_sync_index(idx_path);
    json!([{
        "id": DEFAULT_SYNC_SOURCE_ID,
        "name": "本机文档",
        "last_sync_at": idx.last_sync_at,
        "count_text": format!("{} 篇笔记", idx.item_count),
        "local_info": "仅留本机目录",
        "item_count": idx.item_count,
    }])
}

fn build_hello_frame(
    cfg: &DeviceConfigFile,
    device_id: &str,
    idx_path: &Path,
    mesh_sessions: Vec<Value>,
    default_workspace: Option<&str>,
) -> Value {
    let mut frame = json!({
        "type": "device.hello",
        "ts": unix_now_millis(),
        "device_id": device_id,
        "name": current_device_name(),
        "platform": current_platform(),
        "switch_version": env!("CARGO_PKG_VERSION"),
        "remote_enabled": cfg.remote_enabled,
        "require_confirm": cfg.require_confirm,
        "sync_sources": build_sync_sources_json(cfg, idx_path),
        "mesh_sessions": mesh_sessions,
    });
    if let Some(ws) = default_workspace.map(str::trim).filter(|s| !s.is_empty()) {
        frame["default_workspace"] = Value::String(ws.to_string());
    }
    crate::remote_control::attach_capability_fields(&mut frame, Some(cfg));
    frame
}

fn build_heartbeat_frame(
    device_id: &str,
    mesh_sessions: Vec<Value>,
    default_workspace: Option<&str>,
) -> Value {
    let mut frame = json!({
        "type": "device.heartbeat",
        "ts": unix_now_millis(),
        "device_id": device_id,
        "mesh_sessions": mesh_sessions,
    });
    if let Some(ws) = default_workspace.map(str::trim).filter(|s| !s.is_empty()) {
        frame["default_workspace"] = Value::String(ws.to_string());
    }
    crate::remote_control::attach_capability_fields(&mut frame, None);
    frame
}

/// 解析当前用户主目录（优先环境变量 `HOME`，兜底 `dirs::home_dir()`）。
pub fn resolve_home_dir() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .ok_or_else(|| "无法解析用户主目录".to_string())
}

/// 返回专属默认工作区路径 `$HOME/TakoWorkspace`。
pub fn resolve_default_workspace_dir() -> Result<PathBuf, String> {
    Ok(resolve_home_dir()?.join(DEFAULT_WORKSPACE_DIR_NAME))
}

/// 确保 `$HOME/TakoWorkspace` 存在（若不存在则自动创建，拒绝软链接），返回规范化绝对路径。
pub fn ensure_default_workspace_dir(home: &Path) -> Result<PathBuf, String> {
    let home_canonical = fs::canonicalize(home).map_err(|e| format!("无法解析主目录: {e}"))?;
    if !home_canonical.is_dir() {
        return Err("主目录无效".to_string());
    }
    let target = home_canonical.join(DEFAULT_WORKSPACE_DIR_NAME);
    match fs::symlink_metadata(&target) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err("默认工作区路径不能是软链接".to_string());
            }
            if !meta.is_dir() {
                return Err("默认工作区路径已存在且不是目录".to_string());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(&target)
                .map_err(|err| format!("创建默认工作区目录失败: {err}"))?;
        }
        Err(e) => {
            return Err(format!("读取默认工作区元数据失败: {e}"));
        }
    }
    let canonical =
        fs::canonicalize(&target).map_err(|e| format!("无法规范化默认工作区路径: {e}"))?;
    if !canonical.starts_with(&home_canonical)
        || canonical == home_canonical
        || canonical.file_name() != Some(OsStr::new(DEFAULT_WORKSPACE_DIR_NAME))
    {
        return Err("默认工作区路径校验失败".to_string());
    }
    Ok(canonical)
}

async fn ensure_current_default_workspace_string() -> Option<String> {
    tokio::task::spawn_blocking(|| {
        let home = resolve_home_dir()?;
        ensure_default_workspace_dir(&home).map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .ok()
    .and_then(Result::ok)
}

fn resolve_launch_cwd_with_default(
    home: &Path,
    raw_cwd: Option<String>,
    fallback_cli_cwd: Option<String>,
) -> Result<String, String> {
    let chosen = raw_cwd
        .or(fallback_cli_cwd)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let Some(raw) = chosen else {
        return ensure_default_workspace_dir(home).map(|p| p.to_string_lossy().into_owned());
    };

    if raw.contains('\0') || raw.chars().any(|c| c.is_control()) {
        return Err("工作目录包含非法控制字符".to_string());
    }
    if raw.chars().count() > FS_MAX_PATH_CHARS {
        return Err(format!("工作目录路径超过最大长度（{FS_MAX_PATH_CHARS}）"));
    }

    let home_canonical = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let default_ws_raw = home.join(DEFAULT_WORKSPACE_DIR_NAME);
    let default_ws_canon = home_canonical.join(DEFAULT_WORKSPACE_DIR_NAME);

    if raw == "~" {
        return Ok(home_canonical.to_string_lossy().into_owned());
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        let rest_trimmed = rest.trim_end_matches(['/', '\\']);
        if rest_trimmed.is_empty() {
            return Ok(home_canonical.to_string_lossy().into_owned());
        }
        if rest_trimmed == DEFAULT_WORKSPACE_DIR_NAME {
            return ensure_default_workspace_dir(home).map(|p| p.to_string_lossy().into_owned());
        }
        let expanded = home_canonical.join(rest_trimmed);
        if expanded == default_ws_canon || expanded == default_ws_raw {
            return ensure_default_workspace_dir(home).map(|p| p.to_string_lossy().into_owned());
        }
        return Ok(expanded.to_string_lossy().into_owned());
    }
    if raw.starts_with('~') {
        return Err("不允许使用其他用户主目录路径".to_string());
    }

    let trimmed_no_slash = raw.trim_end_matches(['/', '\\']);
    let path_check = PathBuf::from(trimmed_no_slash);
    if path_check == default_ws_raw || path_check == default_ws_canon {
        return ensure_default_workspace_dir(home).map(|p| p.to_string_lossy().into_owned());
    }
    Ok(raw)
}

/// 将请求路径规范化并严格校验其必须位于 `home` 沙箱目录之内：
/// - 支持空/省略/`"~"` 解析为 `home`，`"~/..."` 展开为 `home/...`；
/// - 拒绝超长（`> 1024` chars）、包含 `\0` 或控制字符，拒绝 `~otheruser`；
/// - `canonicalize` 后严格校验 `starts_with(&home_canonical)` 且 `is_dir()`，拦截任何 `..` 或 symlink 逃逸。
pub fn canonicalize_within_home(
    home: &Path,
    requested: Option<&str>,
) -> Result<PathBuf, String> {
    let home_canonical = fs::canonicalize(home).map_err(|e| format!("无法解析主目录: {e}"))?;
    if !home_canonical.is_dir() {
        return Err("主目录无效".to_string());
    }

    let candidate = match requested {
        None => home_canonical.clone(),
        Some(raw) => {
            if raw.chars().count() > FS_MAX_PATH_CHARS {
                return Err(format!("路径长度超过上限（最多 {FS_MAX_PATH_CHARS} 个字符）"));
            }
            if raw.contains('\0') || raw.chars().any(|c| c.is_control()) {
                return Err("路径包含非法控制字符".to_string());
            }
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed == "~" {
                home_canonical.clone()
            } else if let Some(rest) = trimmed
                .strip_prefix("~/")
                .or_else(|| trimmed.strip_prefix("~\\"))
            {
                home_canonical.join(rest)
            } else if trimmed.starts_with('~') {
                return Err("不允许访问其他用户主目录".to_string());
            } else {
                let p = PathBuf::from(trimmed);
                if p.is_absolute() {
                    p
                } else {
                    home_canonical.join(p)
                }
            }
        }
    };

    let canonical = fs::canonicalize(&candidate)
        .map_err(|_| "目标目录不存在或无法访问".to_string())?;
    if !canonical.starts_with(&home_canonical) {
        return Err("拒绝访问主目录以外的路径".to_string());
    }
    if !canonical.is_dir() {
        return Err("目标路径不是目录".to_string());
    }
    Ok(canonical)
}

fn is_git_repo_dir(dir: &Path) -> bool {
    fs::symlink_metadata(dir.join(".git")).is_ok()
}

fn metadata_modified_millis(meta: Option<&fs::Metadata>) -> i64 {
    meta.and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn measure_tree_no_follow(root: &Path, max_items: usize, max_depth: usize) -> (u64, u64) {
    let mut item_count: u64 = 0;
    let mut total_bytes: u64 = 0;
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];

    while let Some((dir, depth)) = stack.pop() {
        if item_count >= max_items as u64 {
            break;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry_res in rd {
            if item_count >= max_items as u64 {
                break;
            }
            let Ok(entry) = entry_res else {
                continue;
            };
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            item_count = item_count.saturating_add(1);
            if ft.is_symlink() {
                // 绝不跟随软链统计外部目录或文件
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                if depth + 1 < max_depth {
                    stack.push((path, depth + 1));
                }
            } else if let Ok(meta) = fs::symlink_metadata(&path) {
                total_bytes = total_bytes.saturating_add(meta.len());
            }
        }
    }

    (item_count, total_bytes)
}

fn compute_default_workspace_stats(default_dir: &Path) -> Value {
    let Ok(meta) = fs::symlink_metadata(default_dir) else {
        return json!({
            "exists": false,
            "item_count": 0,
            "total_bytes": 0,
        });
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return json!({
            "exists": false,
            "item_count": 0,
            "total_bytes": 0,
        });
    }
    let (item_count, total_bytes) = measure_tree_no_follow(
        default_dir,
        FS_WORKSPACE_STATS_MAX_ITEMS,
        FS_WORKSPACE_STATS_MAX_DEPTH,
    );
    json!({
        "exists": true,
        "item_count": item_count,
        "total_bytes": total_bytes,
    })
}

/// 校验 `fs.mkdir` 子目录名（禁止控制字符、路径分隔符、`.`/`..` 及超长名称）。
pub fn validate_mkdir_name(raw: &str) -> Result<String, String> {
    if raw.contains('\0') || raw.chars().any(|c| c.is_control()) {
        return Err("目录名包含非法控制字符".to_string());
    }
    let trimmed = raw.trim();
    let char_len = trimmed.chars().count();
    if char_len == 0 || char_len > FS_MKDIR_MAX_NAME_CHARS {
        return Err(format!(
            "目录名长度需在 1..={FS_MKDIR_MAX_NAME_CHARS} 个字符之间"
        ));
    }
    if trimmed == "." || trimmed == ".." {
        return Err("目录名不能为 '.' 或 '..'".to_string());
    }
    if trimmed.chars().any(|c| matches!(c, '/' | '\\')) {
        return Err("目录名不能包含路径分隔符".to_string());
    }
    let mut comps = Path::new(trimmed).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => Ok(trimmed.to_string()),
        _ => Err("目录名必须为合法单层目录名".to_string()),
    }
}

/// 只读浏览 `$HOME` 沙箱内的子目录列表，附带快捷入口与默认工作区用量统计。
pub fn fs_list_within_home(
    home: &Path,
    requested_path: Option<&str>,
    show_hidden: bool,
    recent_cwds: &[String],
) -> Result<Value, String> {
    let home_canonical = fs::canonicalize(home).map_err(|e| format!("无法解析主目录: {e}"))?;
    if !home_canonical.is_dir() {
        return Err("主目录无效".to_string());
    }
    let target_dir = canonicalize_within_home(&home_canonical, requested_path)?;

    let parent_path = if target_dir != home_canonical {
        target_dir
            .parent()
            .filter(|p| p.starts_with(&home_canonical))
            .map(|p| Value::String(p.to_string_lossy().into_owned()))
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };

    let default_ws_path = home_canonical.join(DEFAULT_WORKSPACE_DIR_NAME);
    let default_workspace_stats = compute_default_workspace_stats(&default_ws_path);
    let default_ws_exists = default_workspace_stats
        .get("exists")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let default_ws_canonical = if default_ws_exists {
        fs::canonicalize(&default_ws_path).unwrap_or_else(|_| default_ws_path.clone())
    } else {
        default_ws_path.clone()
    };

    let mut shortcuts: Vec<Value> = Vec::new();
    let mut seen_shortcuts: HashSet<PathBuf> = HashSet::new();

    let mut push_shortcut = |label: String, path: PathBuf, kind: &str| -> bool {
        if seen_shortcuts.insert(path.clone()) {
            shortcuts.push(json!({
                "label": label,
                "path": path.to_string_lossy(),
                "kind": kind,
            }));
            true
        } else {
            false
        }
    };

    if default_ws_exists && default_ws_canonical.starts_with(&home_canonical) {
        push_shortcut("默认工作区".to_string(), default_ws_canonical.clone(), "default");
    }
    push_shortcut("主目录".to_string(), home_canonical.clone(), "home");

    for (label, rel_dir, kind) in [
        ("桌面", "Desktop", "desktop"),
        ("文稿", "Documents", "documents"),
        ("下载", "Downloads", "downloads"),
    ] {
        let cand = home_canonical.join(rel_dir);
        if let Ok(canon) = canonicalize_within_home(&home_canonical, cand.to_str()) {
            push_shortcut(label.to_string(), canon, kind);
        }
    }

    let mut recent_added = 0usize;
    for cwd in recent_cwds {
        if recent_added >= 6 {
            break;
        }
        let Ok(canon) = canonicalize_within_home(&home_canonical, Some(cwd)) else {
            continue;
        };
        let label = canon
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| canon.to_string_lossy().into_owned());
        if push_shortcut(label, canon, "recent") {
            recent_added += 1;
        }
    }

    struct DirEntryRow {
        name: String,
        name_lower: String,
        path: String,
        is_git_repo: bool,
        modified_at: i64,
    }

    let rd = fs::read_dir(&target_dir).map_err(|e| format!("无法读取目录: {e}"))?;
    let mut rows: Vec<DirEntryRow> = Vec::new();

    for entry_res in rd.take(FS_LIST_MAX_SCAN_ITEMS) {
        let Ok(entry) = entry_res else {
            continue;
        };
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.is_empty() || (!show_hidden && name.starts_with('.')) {
            continue;
        }

        let (resolved_path, meta_opt) = if ft.is_dir() {
            (entry.path(), entry.metadata().ok())
        } else if ft.is_symlink() {
            let Ok(canon) = fs::canonicalize(entry.path()) else {
                continue;
            };
            if !canon.is_dir() || !canon.starts_with(&home_canonical) {
                continue;
            }
            let m = fs::metadata(&canon).ok();
            (canon, m)
        } else {
            continue;
        };

        let is_git_repo = is_git_repo_dir(&resolved_path);
        let modified_at = metadata_modified_millis(meta_opt.as_ref());
        rows.push(DirEntryRow {
            name_lower: name.to_ascii_lowercase(),
            name,
            path: resolved_path.to_string_lossy().into_owned(),
            is_git_repo,
            modified_at,
        });
    }

    rows.sort_by(|a, b| {
        b.is_git_repo
            .cmp(&a.is_git_repo)
            .then_with(|| b.modified_at.cmp(&a.modified_at))
            .then_with(|| a.name_lower.cmp(&b.name_lower))
            .then_with(|| a.name.cmp(&b.name))
    });
    rows.truncate(FS_LIST_MAX_ENTRIES);

    let entries: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            json!({
                "name": r.name,
                "path": r.path,
                "is_git_repo": r.is_git_repo,
                "modified_at": r.modified_at,
            })
        })
        .collect();

    Ok(json!({
        "ok": true,
        "path": target_dir.to_string_lossy(),
        "parent_path": parent_path,
        "home_path": home_canonical.to_string_lossy(),
        "default_workspace": default_ws_canonical.to_string_lossy(),
        "default_workspace_stats": default_workspace_stats,
        "is_git_repo": is_git_repo_dir(&target_dir),
        "shortcuts": shortcuts,
        "entries": entries,
    }))
}

/// 在 `$HOME` 沙箱内的 `parent_path` 下新建单层子目录。
pub fn fs_mkdir_within_home(
    home: &Path,
    parent_path: &str,
    name: &str,
) -> Result<Value, String> {
    let home_canonical = fs::canonicalize(home).map_err(|e| format!("无法解析主目录: {e}"))?;
    let parent_canonical = canonicalize_within_home(&home_canonical, Some(parent_path))?;
    let valid_name = validate_mkdir_name(name)?;
    let target = parent_canonical.join(&valid_name);

    match fs::symlink_metadata(&target) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err("目标路径已存在且为软链接".to_string());
            }
            if !meta.is_dir() {
                return Err("目标路径已存在同名文件".to_string());
            }
            let canon =
                fs::canonicalize(&target).map_err(|e| format!("无法规范化目录路径: {e}"))?;
            if !canon.starts_with(&home_canonical) {
                return Err("拒绝访问主目录以外的路径".to_string());
            }
            Ok(json!({
                "ok": true,
                "path": canon.to_string_lossy(),
                "parent_path": parent_canonical.to_string_lossy(),
                "name": valid_name,
                "created": false,
                "already_exists": true,
            }))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut created = true;
            if let Err(create_err) = fs::create_dir(&target) {
                if create_err.kind() == std::io::ErrorKind::AlreadyExists {
                    let meta = fs::symlink_metadata(&target)
                        .map_err(|err| format!("读取已存在路径失败: {err}"))?;
                    if meta.file_type().is_symlink() || !meta.is_dir() {
                        return Err("目标路径已存在且不是目录".to_string());
                    }
                    created = false;
                } else {
                    return Err(format!("创建目录失败: {create_err}"));
                }
            }
            let canon =
                fs::canonicalize(&target).map_err(|e| format!("无法规范化新建目录路径: {e}"))?;
            if !canon.starts_with(&home_canonical) {
                if created {
                    let _ = fs::remove_dir(&target);
                }
                return Err("新建目录超出主目录安全边界".to_string());
            }
            Ok(json!({
                "ok": true,
                "path": canon.to_string_lossy(),
                "parent_path": parent_canonical.to_string_lossy(),
                "name": valid_name,
                "created": created,
                "already_exists": !created,
            }))
        }
        Err(e) => Err(format!("检查目标路径失败: {e}")),
    }
}

fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        meta.file_type().is_symlink()
            || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn unlink_symlink_only(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        fs::remove_file(path).or_else(|_| fs::remove_dir(path))
    }
    #[cfg(not(windows))]
    {
        fs::remove_file(path)
    }
}

/// 仅对已确认非软链且位于 `workspace_root` 内的真实文件/目录恢复写权限；
/// 遇到 symlink / reparse point 时立即返回，绝不通过软链修改外部文件权限！
fn make_writable_if_in_workspace(path: &Path, workspace_root: &Path, expect_dir: bool) {
    if !path.starts_with(workspace_root) {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if is_symlink_or_reparse(&meta) || meta.is_dir() != expect_dir {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let cur_mode = meta.permissions().mode();
        let needed_bits = if expect_dir { 0o700 } else { 0o600 };
        if cur_mode & needed_bits != needed_bits {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(cur_mode | needed_bits));
        }
    }
    #[cfg(windows)]
    {
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

#[derive(Default)]
struct CleanTreeStats {
    removed_items: u64,
    freed_bytes: u64,
    first_error: Option<String>,
    cancelled: bool,
}

/// 单遍后序非跟随递归清理 `root`（必须严格位于 `workspace_root` 内且 `root != workspace_root`）：
/// - 遇软链 / Windows reparse point 仅解绑链接自身，绝不递归、绝不对其调用 `set_permissions`；
/// - 真实只读目录/文件自动恢复写权限后重试删除；
/// - 单项失败记录错误并跳过继续清理其余项，仅累加实际成功删除的项数与字节数；
/// - 响应 `cancel` 原子标志，超时后及时停止。
fn remove_tree_no_follow(
    root: &Path,
    workspace_root: &Path,
    cancel: &AtomicBool,
    stats: &mut CleanTreeStats,
) {
    if !root.starts_with(workspace_root) || root == workspace_root {
        return;
    }
    if cancel.load(Ordering::Acquire) {
        stats.cancelled = true;
        return;
    }

    let mut stack: Vec<(PathBuf, bool)> = vec![(root.to_path_buf(), false)];

    while let Some((cur, expanded)) = stack.pop() {
        if cancel.load(Ordering::Acquire) {
            stats.cancelled = true;
            break;
        }
        if !cur.starts_with(workspace_root) || cur == workspace_root {
            continue;
        }

        if expanded {
            let Ok(meta) = fs::symlink_metadata(&cur) else {
                continue;
            };
            if is_symlink_or_reparse(&meta) || !meta.is_dir() {
                continue;
            }
            match fs::remove_dir(&cur) {
                Ok(()) => {
                    stats.removed_items = stats.removed_items.saturating_add(1);
                }
                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                    make_writable_if_in_workspace(&cur, workspace_root, true);
                    if let Some(parent) = cur.parent() {
                        make_writable_if_in_workspace(parent, workspace_root, true);
                    }
                    match fs::remove_dir(&cur) {
                        Ok(()) => {
                            stats.removed_items = stats.removed_items.saturating_add(1);
                        }
                        Err(retry_err) => {
                            if stats.first_error.is_none() {
                                stats.first_error = Some(format!("删除目录失败: {retry_err}"));
                            }
                        }
                    }
                }
                Err(err) => {
                    if stats.first_error.is_none() {
                        stats.first_error = Some(format!("删除目录失败: {err}"));
                    }
                }
            }
            continue;
        }

        let meta = match fs::symlink_metadata(&cur) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                if stats.first_error.is_none() {
                    stats.first_error = Some(format!("读取元数据失败: {e}"));
                }
                continue;
            }
        };

        if is_symlink_or_reparse(&meta) {
            // 仅解绑软链自身，绝不跟随、绝不对其调用 set_permissions
            match unlink_symlink_only(&cur) {
                Ok(()) => {
                    stats.removed_items = stats.removed_items.saturating_add(1);
                }
                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                    if let Some(parent) = cur.parent() {
                        make_writable_if_in_workspace(parent, workspace_root, true);
                    }
                    match unlink_symlink_only(&cur) {
                        Ok(()) => {
                            stats.removed_items = stats.removed_items.saturating_add(1);
                        }
                        Err(retry_err) => {
                            if stats.first_error.is_none() {
                                stats.first_error = Some(format!("移除软链接失败: {retry_err}"));
                            }
                        }
                    }
                }
                Err(err) => {
                    if stats.first_error.is_none() {
                        stats.first_error = Some(format!("移除软链接失败: {err}"));
                    }
                }
            }
            continue;
        }

        if meta.is_dir() {
            // 先确保真实子目录可读可写（防 chmod 0555/0000 阻塞 read_dir 或删子项）
            make_writable_if_in_workspace(&cur, workspace_root, true);
            let rd = match fs::read_dir(&cur) {
                Ok(rd) => rd,
                Err(err) => {
                    if stats.first_error.is_none() {
                        stats.first_error = Some(format!("读取子目录失败: {err}"));
                    }
                    continue;
                }
            };
            stack.push((cur.clone(), true));
            for entry_res in rd {
                if cancel.load(Ordering::Acquire) {
                    stats.cancelled = true;
                    break;
                }
                match entry_res {
                    Ok(entry) => {
                        let child_path = entry.path();
                        if child_path.starts_with(workspace_root) {
                            stack.push((child_path, false));
                        }
                    }
                    Err(err) => {
                        if stats.first_error.is_none() {
                            stats.first_error = Some(format!("遍历子目录项失败: {err}"));
                        }
                    }
                }
            }
        } else {
            let file_bytes = meta.len();
            match fs::remove_file(&cur) {
                Ok(()) => {
                    stats.removed_items = stats.removed_items.saturating_add(1);
                    stats.freed_bytes = stats.freed_bytes.saturating_add(file_bytes);
                }
                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                    make_writable_if_in_workspace(&cur, workspace_root, false);
                    if let Some(parent) = cur.parent() {
                        make_writable_if_in_workspace(parent, workspace_root, true);
                    }
                    match fs::remove_file(&cur) {
                        Ok(()) => {
                            stats.removed_items = stats.removed_items.saturating_add(1);
                            stats.freed_bytes = stats.freed_bytes.saturating_add(file_bytes);
                        }
                        Err(retry_err) => {
                            if stats.first_error.is_none() {
                                stats.first_error = Some(format!("删除文件失败: {retry_err}"));
                            }
                        }
                    }
                }
                Err(err) => {
                    if stats.first_error.is_none() {
                        stats.first_error = Some(format!("删除文件失败: {err}"));
                    }
                }
            }
        }
    }
}

/// 安全一键清空 `$HOME/TakoWorkspace`（硬锁死目标目录，不接受任何外部路径参数，
/// 五重安全断言通过后单遍后序非跟随清理内部子项并保留空目录，支持超时取消标志）。
pub fn fs_clean_default_within_home_with_cancel(
    home: &Path,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    let home_canonical = fs::canonicalize(home).map_err(|e| format!("无法解析主目录: {e}"))?;
    if !home_canonical.is_dir() {
        return Err("主目录无效".to_string());
    }
    let default_dir = home_canonical.join(DEFAULT_WORKSPACE_DIR_NAME);

    // 若默认工作区尚未创建，自动创建空目录后继续走全套五重断言并返回 0 项清理结果
    let meta = match fs::symlink_metadata(&default_dir) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&default_dir)
                .map_err(|err| format!("创建默认工作区失败: {err}"))?;
            fs::symlink_metadata(&default_dir)
                .map_err(|err| format!("读取默认工作区元数据失败: {err}"))?
        }
        Err(e) => return Err(format!("读取默认工作区元数据失败: {e}")),
    };

    // 五重安全断言
    // 1. default_dir 存在且本身不是 symlink / reparse point，且为目录
    if is_symlink_or_reparse(&meta) {
        return Err("安全拦截：默认工作区为软链接，拒绝执行清理".to_string());
    }
    if !meta.is_dir() {
        return Err("安全拦截：默认工作区不是目录，拒绝执行清理".to_string());
    }
    let canonical_target = fs::canonicalize(&default_dir)
        .map_err(|e| format!("无法规范化默认工作区路径: {e}"))?;
    let canonical_default = home_canonical.join(DEFAULT_WORKSPACE_DIR_NAME);
    // 2. canonical_target == canonical_default
    if canonical_target != canonical_default {
        return Err("安全拦截：默认工作区路径与预期不一致，拒绝执行清理".to_string());
    }
    // 3. canonical_target != home_canonical
    if canonical_target == home_canonical {
        return Err("安全拦截：禁止清理主目录".to_string());
    }
    // 4. canonical_target.starts_with(&home_canonical)
    if !canonical_target.starts_with(&home_canonical) {
        return Err("安全拦截：默认工作区不在主目录安全边界内，拒绝执行清理".to_string());
    }
    // 5. file_name == "TakoWorkspace"
    if canonical_target.file_name() != Some(OsStr::new(DEFAULT_WORKSPACE_DIR_NAME)) {
        return Err("安全拦截：目标目录名称校验失败，拒绝执行清理".to_string());
    }

    // 确保 TakoWorkspace 根目录自身可读写（已通过全部五重非软链断言）
    make_writable_if_in_workspace(&canonical_target, &canonical_target, true);

    let mut stats = CleanTreeStats::default();
    let rd = fs::read_dir(&canonical_target)
        .map_err(|e| format!("读取默认工作区目录失败: {e}"))?;
    for entry_res in rd {
        if cancel.load(Ordering::Acquire) {
            stats.cancelled = true;
            break;
        }
        match entry_res {
            Ok(entry) => {
                remove_tree_no_follow(&entry.path(), &canonical_target, cancel, &mut stats);
            }
            Err(err) => {
                if stats.first_error.is_none() {
                    stats.first_error = Some(format!("遍历默认工作区失败: {err}"));
                }
            }
        }
    }

    let (remaining_items, _) = measure_tree_no_follow(
        &canonical_target,
        FS_WORKSPACE_STATS_MAX_ITEMS,
        FS_WORKSPACE_STATS_MAX_DEPTH,
    );

    if stats.removed_items == 0 && remaining_items > 0 {
        if let Some(err) = stats.first_error {
            return Err(err);
        }
    }

    Ok(json!({
        "ok": true,
        "path": canonical_target.to_string_lossy(),
        "removed_items": stats.removed_items,
        "freed_bytes": stats.freed_bytes,
        "remaining_items": remaining_items,
    }))
}

pub fn fs_clean_default_within_home(home: &Path) -> Result<Value, String> {
    let cancel = AtomicBool::new(false);
    fs_clean_default_within_home_with_cancel(home, &cancel)
}

async fn update_recent_cwds_from_sessions(
    runtime: &Arc<Mutex<RemoteRuntimeState>>,
    sessions: &[Value],
) {
    let mut fresh: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for s in sessions {
        if let Some(cwd) = s
            .get("cwd")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            if seen.insert(cwd.to_string()) {
                fresh.push(cwd.to_string());
            }
        }
    }
    if fresh.is_empty() {
        return;
    }
    let mut st = runtime.lock().await;
    for old in &st.recent_cwds {
        if fresh.len() >= 20 {
            break;
        }
        if seen.insert(old.clone()) {
            fresh.push(old.clone());
        }
    }
    fresh.truncate(20);
    st.recent_cwds = fresh;
}

fn try_begin_heartbeat_refresh(
    state: &std::sync::Mutex<(bool, bool)>,
    coalesce_if_busy: bool,
) -> bool {
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    if guard.0 {
        if coalesce_if_busy {
            guard.1 = true;
        }
        return false;
    }
    guard.0 = true;
    guard.1 = false;
    true
}

fn finish_or_continue_heartbeat_refresh(state: &std::sync::Mutex<(bool, bool)>) -> bool {
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    if guard.1 {
        guard.1 = false;
        true
    } else {
        guard.0 = false;
        false
    }
}

struct HeartbeatRefreshGuard {
    state: Arc<std::sync::Mutex<(bool, bool)>>,
    completed: bool,
}

impl Drop for HeartbeatRefreshGuard {
    fn drop(&mut self) {
        if !self.completed {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.0 = false;
            guard.1 = false;
        }
    }
}

/// 可测试的心跳刷新核心：使用单把 `Mutex<(bool, bool)>` 原子协调 `(in_flight, pending)`，
/// 锁内仅纳秒级状态切换（绝不跨 `.await` 持锁），彻底消除双 `AtomicBool` 丢唤醒竞态。
fn spawn_mesh_heartbeat_refresh_with_runner<F, Fut>(
    runtime: Arc<Mutex<RemoteRuntimeState>>,
    conn_id: u64,
    device_id: String,
    tx: mpsc::Sender<Message>,
    coalesce_if_busy: bool,
    default_workspace: Option<String>,
    run_list: F,
) where
    F: Fn() -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<Value, String>> + Send,
{
    tokio::spawn(async move {
        let hb_state = {
            let st = runtime.lock().await;
            if st.conn_id != conn_id {
                return;
            }
            st.heartbeat_refresh_state.clone()
        };

        if !try_begin_heartbeat_refresh(&hb_state, coalesce_if_busy) {
            return;
        }

        let mut hb_guard = HeartbeatRefreshGuard {
            state: hb_state.clone(),
            completed: false,
        };

        loop {
            if runtime.lock().await.conn_id != conn_id || tx.is_closed() {
                let mut guard = hb_state.lock().unwrap_or_else(|e| e.into_inner());
                guard.0 = false;
                guard.1 = false;
                hb_guard.completed = true;
                break;
            }

            if let Ok(val) = run_list().await {
                if val.get("ok").and_then(|v| v.as_bool()) != Some(false) {
                    let sessions = normalize_mesh_sessions(&val);
                    update_recent_cwds_from_sessions(&runtime, &sessions).await;
                    let resolved_ws = match default_workspace.as_deref() {
                        Some(ws) => Some(ws.to_string()),
                        None => ensure_current_default_workspace_string().await,
                    };
                    let frame =
                        build_heartbeat_frame(&device_id, sessions, resolved_ws.as_deref());
                    let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, frame).await;
                }
            }

            if !finish_or_continue_heartbeat_refresh(&hb_state) {
                hb_guard.completed = true;
                break;
            }
        }
    });
}

/// 异步探测最新 `mesh_sessions` 并仅向当前 `conn_id` 对应的 `tx` 上报 `device.heartbeat`；
/// 使用单个 `Mutex<(in_flight, pending)>` 原子合并并发触发，既不阻塞 WSS 主循环、不堆叠子进程，
/// 又不漏掉 `mesh.interact` / `task.finished` 后的实时状态变化。
fn spawn_mesh_heartbeat_refresh(
    runtime: Arc<Mutex<RemoteRuntimeState>>,
    conn_id: u64,
    device_id: String,
    tx: mpsc::Sender<Message>,
    coalesce_if_busy: bool,
) {
    let rt_for_pgids = runtime.clone();
    spawn_mesh_heartbeat_refresh_with_runner(
        runtime,
        conn_id,
        device_id,
        tx,
        coalesce_if_busy,
        None,
        move || {
            let rt_c = rt_for_pgids.clone();
            async move {
                let rpc_pgids = rt_c.lock().await.rpc_pgids.clone();
                let tako_home = resolve_tako_home();
                let pgid_key = format!("hb:{conn_id}:{}", Uuid::new_v4());
                let _guard = RpcPgidGuard {
                    pgids: rpc_pgids.clone(),
                    key: pgid_key.clone(),
                };
                let pgids_spawn = rpc_pgids.clone();
                let key_spawn = pgid_key.clone();
                run_tako_mesh_async(
                    &tako_home,
                    "list",
                    None,
                    MESH_LIST_TIMEOUT,
                    Some(move |pid: u32| {
                        if let Ok(mut map) = pgids_spawn.lock() {
                            map.insert(key_spawn, pid);
                        }
                    }),
                )
                .await
            }
        },
    );
}

async fn trigger_heartbeat_refresh_if_online(
    runtime: &Arc<Mutex<RemoteRuntimeState>>,
    expected_conn_id: u64,
) {
    let maybe_ctx = {
        let st = runtime.lock().await;
        if !st.online || st.conn_id != expected_conn_id {
            None
        } else {
            match (st.active_device_id.clone(), st.outbound_tx.clone()) {
                (Some(dev_id), Some(tx)) => Some((st.conn_id, dev_id, tx)),
                _ => None,
            }
        }
    };
    if let Some((conn_id, dev_id, tx)) = maybe_ctx {
        spawn_mesh_heartbeat_refresh(runtime.clone(), conn_id, dev_id, tx, true);
    }
}

async fn send_task_finished_and_refresh(
    runtime: &Arc<Mutex<RemoteRuntimeState>>,
    expected_conn_id: u64,
    task_id: &str,
    status: &str,
    result_summary: impl Into<String>,
    session_id: Option<&str>,
) {
    let mut payload = json!({
        "type": "task.finished",
        "ts": unix_now_millis(),
        "task_id": task_id,
        "status": status,
        "result_summary": result_summary.into(),
    });
    if let Some(sid) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
        payload["session_id"] = Value::String(sid.to_string());
    }
    if send_json_via_runtime(runtime, expected_conn_id, payload).await {
        trigger_heartbeat_refresh_if_online(runtime, expected_conn_id).await;
    }
}

async fn send_json_frame(tx: &mpsc::Sender<Message>, frame: Value) {
    let _ = tx.send(Message::Text(frame.to_string())).await;
}

/// 动态从 runtime 取最新 `outbound_tx` 发送帧；每次取通道与重发前严格校验 `conn_id == expected_conn_id`，
/// 保证同一账号 `1001 server_rollover` 重连（`conn_id` 不变）平滑续发，而切号/登出（`conn_id` 递增）立即中止防跨账号泄漏。
async fn send_json_via_runtime(
    runtime: &Arc<Mutex<RemoteRuntimeState>>,
    expected_conn_id: u64,
    frame: Value,
) -> bool {
    let text = frame.to_string();
    let deadline = tokio::time::Instant::now() + OUTBOUND_RETRY_MAX_WAIT;
    loop {
        let tx_opt = {
            let st = runtime.lock().await;
            if st.conn_id != expected_conn_id {
                return false;
            }
            st.outbound_tx.clone()
        };
        if let Some(tx) = tx_opt {
            if tx.send(Message::Text(text.clone())).await.is_ok() {
                return true;
            }
            if runtime.lock().await.conn_id != expected_conn_id {
                return false;
            }
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return false;
        }
        let remain = deadline.saturating_duration_since(now);
        tokio::time::sleep(OUTBOUND_RETRY_INTERVAL.min(remain)).await;
    }
}

/// 校验任务帧传入的 `task_id`（非空、`<= 128` 字符、不以 `'-'` 开头、至少含 1 个字母或数字，
/// 且仅允许 ASCII 字母/数字与 `-` `_`，阻断通配符 `*`/`?`/`[`、路径分隔符与控制字符）。
pub fn validate_task_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("任务标识不能为空".to_string());
    }
    if trimmed.chars().count() > MAX_TASK_ID_CHARS {
        return Err(format!("任务标识长度不能超过 {MAX_TASK_ID_CHARS} 个字符"));
    }
    if trimmed.starts_with('-') {
        return Err("任务标识不能以 '-' 开头".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err("任务标识包含非法字符".to_string());
    }
    if !trimmed.chars().any(|c| c.is_ascii_alphanumeric()) {
        return Err("任务标识必须包含字母或数字".to_string());
    }
    Ok(trimmed.to_string())
}

/// 清洗 `task_id` 提取安全的 `short_id`（仅保留 ASCII 字母/数字与内部 `-`/`_`，剥离首尾连接符，
/// 截断至最多 16 个字符并确保至少包含 1 个字母或数字，避免空串或通配符进入分支前缀）。
pub fn sanitize_task_short_id(raw: &str) -> Option<String> {
    let filtered: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    let trimmed = filtered.trim_matches(['-', '_']);
    if trimmed.is_empty() || !trimmed.chars().any(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let short: String = trimmed
        .chars()
        .take(16)
        .collect::<String>()
        .trim_end_matches(['-', '_'])
        .to_string();
    if short.is_empty() || !short.chars().any(|c| c.is_ascii_alphanumeric()) {
        None
    } else {
        Some(short)
    }
}

/// 校验 `task.dispatch` 传入的 `model` 参数（本机最后一道防线，防 CLI flag / 路径穿越 / 参数注入）：
/// - trim 后非空且 `<= 128` 字符
/// - 绝不以 `-` 开头，且首字符必须为 ASCII 字母或数字（拦前导 `/`、`.`）
/// - 禁止 `..` 与 `//`
/// - 仅允许 ASCII 字母/数字及 `.` `_` `-` `:` `/` `@`
pub fn validate_launch_model(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("模型标识不能为空".to_string());
    }
    if trimmed.chars().count() > MAX_LAUNCH_MODEL_CHARS {
        return Err(format!(
            "模型标识长度不能超过 {MAX_LAUNCH_MODEL_CHARS} 个字符"
        ));
    }
    if trimmed.starts_with('-') {
        return Err("模型标识不能以 '-' 开头".to_string());
    }
    if trimmed.starts_with('/')
        || trimmed.starts_with('.')
        || trimmed.contains("..")
        || trimmed.contains("//")
    {
        return Err("模型标识包含非法路径片段".to_string());
    }
    if !trimmed
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        return Err("模型标识必须以字母或数字开头".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/' | '@'))
    {
        return Err("模型标识包含非法字符".to_string());
    }
    Ok(trimmed.to_string())
}

fn parse_dispatch_model(frame: &Value) -> Result<Option<String>, String> {
    match frame.get("model") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            if s.trim().is_empty() {
                Ok(None)
            } else {
                validate_launch_model(s).map(Some)
            }
        }
        Some(_) => Err("模型标识必须为字符串".to_string()),
    }
}

fn is_inside_git_repo(dir: &Path) -> bool {
    if dir.as_os_str().is_empty() {
        return false;
    }
    let mut cur = Some(dir);
    while let Some(p) = cur {
        if fs::symlink_metadata(p.join(".git")).is_ok() {
            return true;
        }
        cur = p.parent();
    }
    false
}

/// 仅当不会破坏「Git worktree 隔离 + 写前人工审批」闭环时启用异步秒开：
/// 非 Git 目录（如 `~/TakoWorkspace`）、关闭隔离分支、或关闭写前人工确认均可安全秒开；
/// Git 仓库内同时开启 `isolate_worktree` 与 `require_confirm` 时保持同步以严格走首轮 Diff 审批与回收闭环。
fn should_use_async_launch(cwd: &str, isolate_worktree: bool, require_confirm: bool) -> bool {
    if !(isolate_worktree && require_confirm) {
        return true;
    }
    !is_inside_git_repo(Path::new(cwd))
}

fn build_launch_mesh_payload(
    client: &str,
    cwd: &str,
    prompt: &str,
    isolate_worktree: bool,
    async_mode: bool,
    work_name: &str,
    model: Option<&str>,
) -> Value {
    let mut obj = json!({
        "client": client,
        "cwd": cwd,
        "prompt": prompt,
        "mode": "headless",
        "async": async_mode,
        "isolate_worktree": isolate_worktree,
        "name": work_name,
        "timeout_ms": DEFAULT_REMOTE_TIMEOUT_MS,
    });
    if let Some(m) = model {
        obj["model"] = Value::String(m.to_string());
    }
    obj
}

fn build_chat_mesh_payload(session_id: &str, message: &str, model: Option<&str>) -> Value {
    let mut obj = json!({
        "session_id": session_id,
        "message": message,
        "wait": true,
        "no_envelope": true,
        "timeout_ms": DEFAULT_REMOTE_TIMEOUT_MS,
    });
    if let Some(m) = model {
        obj["model"] = Value::String(m.to_string());
    }
    obj
}

fn extract_worktree_target(val: &Value) -> Option<WorktreeTarget> {
    if !val
        .get("worktreeCreated")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return None;
    }
    match (
        val.get("repoRoot").and_then(|v| v.as_str()),
        val.get("cwd").and_then(|v| v.as_str()),
        val.get("branchName").and_then(|v| v.as_str()),
        val.get("baseCommit").and_then(|v| v.as_str()),
    ) {
        (Some(repo_root), Some(wt_path), Some(branch), Some(base)) => Some(WorktreeTarget {
            repo_root: PathBuf::from(repo_root),
            worktree_path: PathBuf::from(wt_path),
            branch_name: branch.to_string(),
            base_commit: base.to_string(),
        }),
        _ => None,
    }
}

async fn try_complete_async_launch(
    action: &str,
    val: &Value,
    task_id: &str,
    reply_summary: &str,
    resolved_session_id: Option<&str>,
    conn_id: u64,
    runtime: &Arc<Mutex<RemoteRuntimeState>>,
) -> bool {
    if !is_async_launch_result(action, val) {
        return false;
    }
    // 异步秒开托管：后台 Agent 正在 worktree 中执行，绝不能提前 inspect 或 cleanup worktree；
    // 若期间已切号（conn_id 改变），仅丢弃回报，不向新账号发送旧任务帧。
    let should_send = {
        let mut st = runtime.lock().await;
        if st.conn_id != conn_id {
            false
        } else {
            st.active_tasks.remove(task_id);
            true
        }
    };
    if should_send {
        send_task_finished_and_refresh(
            runtime,
            conn_id,
            task_id,
            "done",
            reply_summary.to_string(),
            resolved_session_id,
        )
        .await;
    }
    true
}

async fn handle_task_dispatch(
    frame: Value,
    conn_id: u64,
    device_id: String,
    runtime: Arc<Mutex<RemoteRuntimeState>>,
) {
    let Some(task_id) = frame
        .get("task_id")
        .and_then(|v| v.as_str())
        .and_then(|s| validate_task_id(s).ok())
    else {
        return;
    };
    let Some(short_id) = sanitize_task_short_id(&task_id) else {
        return;
    };
    if runtime.lock().await.conn_id != conn_id {
        return;
    }
    let origin = frame
        .get("origin")
        .and_then(|v| v.as_str())
        .unwrap_or("mobile_text")
        .to_string();
    let action = frame
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("launch")
        .to_string();
    let instruction = frame
        .get("instruction")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let target_client = frame
        .get("target_client")
        .and_then(|v| v.as_str())
        .map(normalize_client_id)
        .filter(|s| !s.is_empty());
    let session_id = frame
        .get("session_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let raw_cwd = frame
        .get("cwd")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let isolate_worktree = frame
        .get("isolate_worktree")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let frame_require_confirm = frame
        .get("require_confirm")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    let model = match parse_dispatch_model(&frame) {
        Ok(m) => m,
        Err(_) => {
            let _ = send_json_via_runtime(
                &runtime,
                conn_id,
                json!({
                    "type": "task.finished",
                    "ts": unix_now_millis(),
                    "task_id": task_id,
                    "status": "failed",
                    "result_summary": "非法的模型标识，已拒绝拉起",
                }),
            )
            .await;
            return;
        }
    };

    // 本机 require_confirm 硬门禁：取 local_require_confirm || frame_require_confirm
    let (local_require_confirm, fallback_cli_cwd, detected_home) = match AppPaths::detect() {
        Ok(paths) => {
            let dev_cfg = load_or_init_device_config(&device_config_path(&paths));
            let state = read_switch_state(&paths);
            let cli_cwd = state
                .cli_work_dir
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            (dev_cfg.require_confirm, cli_cwd, Some(paths.home))
        }
        Err(_) => (true, None, None),
    };
    let require_confirm = local_require_confirm || frame_require_confirm;

    let effective_cwd = if action == "launch" {
        let home_opt = detected_home.or_else(|| resolve_home_dir().ok());
        match home_opt {
            Some(home_dir) => {
                let raw_c = raw_cwd.clone();
                let cli_c = fallback_cli_cwd.clone();
                match tokio::task::spawn_blocking(move || {
                    resolve_launch_cwd_with_default(&home_dir, raw_c, cli_c)
                })
                .await
                {
                    Ok(Ok(resolved)) => Some(resolved),
                    Ok(Err(err)) => {
                        let _ = send_json_via_runtime(
                            &runtime,
                            conn_id,
                            json!({
                                "type": "task.finished",
                                "ts": unix_now_millis(),
                                "task_id": task_id,
                                "status": "failed",
                                "result_summary": format!("工作目录无效：{err}"),
                            }),
                        )
                        .await;
                        return;
                    }
                    Err(_) => None,
                }
            }
            None => None,
        }
    } else {
        raw_cwd.or(fallback_cli_cwd)
    };
    if action == "launch" && effective_cwd.is_none() {
        let _ = send_json_via_runtime(
            &runtime,
            conn_id,
            json!({
                "type": "task.finished",
                "ts": unix_now_millis(),
                "task_id": task_id,
                "status": "failed",
                "result_summary": "无法创建或解析默认工作区目录（~/TakoWorkspace），请先在 Tako Switch 选择有效项目目录（绝不回退到根目录 /）",
            }),
        )
        .await;
        return;
    }

    let work_name = format!("task-{short_id}");
    let now = unix_now_secs();

    let Some(task_pgids) = ({
        let mut st = runtime.lock().await;
        if st.conn_id != conn_id {
            None
        } else {
            st.active_tasks.insert(
                task_id.clone(),
                ActiveTaskEntry {
                    conn_id,
                    info: RemoteTaskItem {
                        id: task_id.clone(),
                        device_id,
                        origin,
                        action: action.clone(),
                        target_client: target_client.clone(),
                        model: model.clone(),
                        session_id: session_id.clone(),
                        cwd: effective_cwd.clone(),
                        instruction: instruction.clone(),
                        status: "running".to_string(),
                        approval_payload: None,
                        result_summary: Some("正在本机启动任务…".to_string()),
                        created_at: now,
                        updated_at: now,
                    },
                    work_name: work_name.clone(),
                    worktree: None,
                },
            );
            Some(st.task_pgids.clone())
        }
    }) else {
        return;
    };

    let _ = send_json_via_runtime(
        &runtime,
        conn_id,
        json!({
            "type": "task.progress",
            "ts": unix_now_millis(),
            "task_id": task_id,
            "status": "running",
            "summary": "正在本机启动任务…",
        }),
    )
    .await;

    let launch_async_mode = if action == "launch" {
        if !(isolate_worktree && require_confirm) {
            true
        } else {
            let cwd_for_check = effective_cwd.clone().unwrap_or_default();
            tokio::task::spawn_blocking(move || {
                should_use_async_launch(&cwd_for_check, isolate_worktree, require_confirm)
            })
            .await
            .unwrap_or(false)
        }
    } else {
        false
    };

    {
        let st = runtime.lock().await;
        if st.conn_id != conn_id
            || st
                .active_tasks
                .get(&task_id)
                .is_none_or(|e| e.conn_id != conn_id)
        {
            return;
        }
    }

    let tako_home = resolve_tako_home();
    let payload = match action.as_str() {
        "launch" => build_launch_mesh_payload(
            target_client.as_deref().unwrap_or(""),
            effective_cwd.as_deref().unwrap_or(""),
            &instruction,
            isolate_worktree,
            launch_async_mode,
            &work_name,
            model.as_deref(),
        ),
        "chat" => build_chat_mesh_payload(
            session_id.as_deref().unwrap_or(""),
            &instruction,
            model.as_deref(),
        ),
        "read" => json!({
            "session_id": session_id.as_deref().unwrap_or(""),
            "since_turn": 0,
        }),
        _ => json!({}),
    };

    let timeout = if action == "list" {
        MESH_LIST_TIMEOUT
    } else {
        MESH_TASK_TIMEOUT
    };
    let tid_spawn = task_id.clone();
    let res = run_tako_mesh_async(
        &tako_home,
        &action,
        if action == "list" {
            None
        } else {
            Some(&payload)
        },
        timeout,
        Some(move |pid: u32| {
            if let Ok(mut pgids) = task_pgids.lock() {
                pgids.insert(tid_spawn, pid);
            };
        }),
    )
    .await;

    {
        let pgids = runtime.lock().await.task_pgids.clone();
        if let Ok(mut map) = pgids.lock() {
            map.remove(&task_id);
        };
    }

    let still_active = {
        let st = runtime.lock().await;
        st.conn_id == conn_id
            && st
                .active_tasks
                .get(&task_id)
                .is_some_and(|e| e.conn_id == conn_id)
    };
    if !still_active {
        // 运行中被取消或已切号：立即清理可能已经创建出来的残留 worktree / 分支，且绝不向新连接发帧
        if let Ok(ref val) = res {
            if let Some(target) = extract_worktree_target(val) {
                let _ = tokio::task::spawn_blocking(move || reject_and_cleanup(&target)).await;
                return;
            }
        }
        if let Some(ref cwd_str) = effective_cwd {
            let cwd_path = PathBuf::from(cwd_str);
            let wn = work_name.clone();
            let _ =
                tokio::task::spawn_blocking(move || cleanup_orphan_task_worktrees(&cwd_path, &wn))
                    .await;
        }
        return;
    }

    let val = match res {
        Ok(v) => v,
        Err(err) => {
            if let Some(ref cwd_str) = effective_cwd {
                let cwd_path = PathBuf::from(cwd_str);
                let wn = work_name.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    cleanup_orphan_task_worktrees(&cwd_path, &wn)
                })
                .await;
            }
            let should_send = {
                let mut st = runtime.lock().await;
                if st.conn_id != conn_id {
                    false
                } else {
                    st.active_tasks.remove(&task_id).is_some()
                }
            };
            if should_send {
                send_task_finished_and_refresh(
                    &runtime,
                    conn_id,
                    &task_id,
                    "failed",
                    err,
                    session_id.as_deref(),
                )
                .await;
            }
            return;
        }
    };

    finalize_task_dispatch_result(
        &action,
        &val,
        &task_id,
        session_id.as_deref(),
        require_confirm,
        conn_id,
        &runtime,
    )
    .await;
}

async fn finalize_task_dispatch_result(
    action: &str,
    val: &Value,
    task_id: &str,
    fallback_session_id: Option<&str>,
    require_confirm: bool,
    conn_id: u64,
    runtime: &Arc<Mutex<RemoteRuntimeState>>,
) {
    let ok = val.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    let reply_summary = format_mesh_task_summary(action, val);
    let resolved_session_id = val
        .get("sessionId")
        .or_else(|| val.get("session_id"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| fallback_session_id.map(ToString::to_string));

    if try_complete_async_launch(
        action,
        val,
        task_id,
        &reply_summary,
        resolved_session_id.as_deref(),
        conn_id,
        runtime,
    )
    .await
    {
        return;
    }

    let wt_target = extract_worktree_target(val);

    let still_valid_entry = {
        let st = runtime.lock().await;
        st.conn_id == conn_id
            && st
                .active_tasks
                .get(task_id)
                .is_some_and(|e| e.conn_id == conn_id)
    };
    if !still_valid_entry {
        if let Some(target) = wt_target {
            let _ = tokio::task::spawn_blocking(move || reject_and_cleanup(&target)).await;
        }
        return;
    }

    if let Some(target) = wt_target {
        if !ok {
            let _ = tokio::task::spawn_blocking(move || reject_and_cleanup(&target)).await;
            let should_send = {
                let mut st = runtime.lock().await;
                if st.conn_id != conn_id {
                    false
                } else {
                    st.active_tasks.remove(task_id).is_some()
                }
            };
            if should_send {
                send_task_finished_and_refresh(
                    runtime,
                    conn_id,
                    task_id,
                    "failed",
                    reply_summary,
                    resolved_session_id.as_deref(),
                )
                .await;
            }
            return;
        }

        let target_clone = target.clone();
        let inspected =
            tokio::task::spawn_blocking(move || inspect_worktree_changes(&target_clone)).await;

        // inspect_worktree_changes 阻塞采样期间若发生切号/断连或任务被取消，立即丢弃并清理 worktree，
        // 绝不写入 pending_approvals、绝不自动合入主仓、绝不向新账号连接发送 diff_preview 或摘要。
        let still_valid_after_inspect = {
            let st = runtime.lock().await;
            st.conn_id == conn_id
                && st
                    .active_tasks
                    .get(task_id)
                    .is_some_and(|e| e.conn_id == conn_id)
        };
        if !still_valid_after_inspect {
            let _ = tokio::task::spawn_blocking(move || reject_and_cleanup(&target)).await;
            return;
        }

        match inspected {
            Ok(Ok(InspectionResult::NoChanges)) => {
                let should_send = {
                    let mut st = runtime.lock().await;
                    if st.conn_id != conn_id {
                        false
                    } else {
                        st.active_tasks.remove(task_id).is_some()
                    }
                };
                if should_send {
                    send_task_finished_and_refresh(
                        runtime,
                        conn_id,
                        task_id,
                        "done",
                        reply_summary,
                        resolved_session_id.as_deref(),
                    )
                    .await;
                }
            }
            Ok(Ok(InspectionResult::HasChanges(approval_payload))) => {
                if require_confirm {
                    let Some(pending_map) = ({
                        let mut st = runtime.lock().await;
                        if st.conn_id != conn_id {
                            None
                        } else if let Some(entry) =
                            st.active_tasks.get_mut(task_id).filter(|e| e.conn_id == conn_id)
                        {
                            entry.info.status = "awaiting_approval".to_string();
                            entry.info.approval_payload = Some(approval_payload.clone());
                            entry.info.result_summary = Some(reply_summary.clone());
                            if let Some(ref sid) = resolved_session_id {
                                entry.info.session_id = Some(sid.clone());
                            }
                            entry.info.updated_at = unix_now_secs();
                            entry.worktree = Some(target.clone());
                            Some(st.pending_approvals.clone())
                        } else {
                            None
                        }
                    }) else {
                        let _ =
                            tokio::task::spawn_blocking(move || reject_and_cleanup(&target)).await;
                        return;
                    };

                    pending_map.insert(task_id.to_string(), target.clone()).await;
                    if runtime.lock().await.conn_id != conn_id {
                        let cleanup_target = pending_map.take(task_id).await.unwrap_or(target);
                        let _ = tokio::task::spawn_blocking(move || {
                            reject_and_cleanup(&cleanup_target)
                        })
                        .await;
                        return;
                    }

                    if !send_approval_required(
                        runtime,
                        conn_id,
                        task_id,
                        &approval_payload,
                        resolved_session_id.as_deref(),
                    )
                    .await
                        && runtime.lock().await.conn_id != conn_id
                    {
                        if let Some(stale) = pending_map.take(task_id).await {
                            let _ =
                                tokio::task::spawn_blocking(move || reject_and_cleanup(&stale))
                                    .await;
                        }
                        return;
                    }

                    let rt_timeout = runtime.clone();
                    let tid_timeout = task_id.to_string();
                    let sid_timeout = resolved_session_id.clone();
                    let timeout_conn_id = conn_id;
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(APPROVAL_TIMEOUT_SECS)).await;
                        let pending = {
                            let st = rt_timeout.lock().await;
                            if st.conn_id != timeout_conn_id {
                                return;
                            }
                            st.pending_approvals.clone()
                        };
                        if let Some(expired_target) = pending.take(&tid_timeout).await {
                            let _ = tokio::task::spawn_blocking(move || {
                                reject_and_cleanup(&expired_target)
                            })
                            .await;
                            let should_send = {
                                let mut st = rt_timeout.lock().await;
                                if st.conn_id != timeout_conn_id {
                                    false
                                } else {
                                    st.active_tasks.remove(&tid_timeout);
                                    true
                                }
                            };
                            if should_send {
                                send_task_finished_and_refresh(
                                    &rt_timeout,
                                    timeout_conn_id,
                                    &tid_timeout,
                                    "rejected",
                                    "审批超时（10 分钟），已自动丢弃临时修改",
                                    sid_timeout.as_deref(),
                                )
                                .await;
                            }
                        }
                    });
                } else {
                    let can_apply = {
                        let st = runtime.lock().await;
                        st.conn_id == conn_id
                            && st
                                .active_tasks
                                .get(task_id)
                                .is_some_and(|e| e.conn_id == conn_id)
                    };
                    if !can_apply {
                        let _ =
                            tokio::task::spawn_blocking(move || reject_and_cleanup(&target)).await;
                        return;
                    }
                    let apply_res =
                        tokio::task::spawn_blocking(move || approve_and_apply(&target)).await;
                    let should_send = {
                        let mut st = runtime.lock().await;
                        if st.conn_id != conn_id {
                            false
                        } else {
                            st.active_tasks.remove(task_id).is_some()
                        }
                    };
                    if should_send {
                        let (status, summary) = match apply_res {
                            Ok(Ok(files)) => (
                                "done",
                                format!("{}（已自动合入 {} 个文件）", reply_summary, files.len()),
                            ),
                            Ok(Err(e)) => ("failed", e),
                            Err(e) => ("failed", format!("合入线程异常: {e}")),
                        };
                        send_task_finished_and_refresh(
                            runtime,
                            conn_id,
                            task_id,
                            status,
                            summary,
                            resolved_session_id.as_deref(),
                        )
                        .await;
                    }
                }
            }
            Ok(Err(e)) => {
                let _ = tokio::task::spawn_blocking(move || reject_and_cleanup(&target)).await;
                let should_send = {
                    let mut st = runtime.lock().await;
                    if st.conn_id != conn_id {
                        false
                    } else {
                        st.active_tasks.remove(task_id).is_some()
                    }
                };
                if should_send {
                    send_task_finished_and_refresh(
                        runtime,
                        conn_id,
                        task_id,
                        "failed",
                        format!("检测改动失败: {e}"),
                        resolved_session_id.as_deref(),
                    )
                    .await;
                }
            }
            Err(e) => {
                let _ = tokio::task::spawn_blocking(move || reject_and_cleanup(&target)).await;
                let should_send = {
                    let mut st = runtime.lock().await;
                    if st.conn_id != conn_id {
                        false
                    } else {
                        st.active_tasks.remove(task_id).is_some()
                    }
                };
                if should_send {
                    send_task_finished_and_refresh(
                        runtime,
                        conn_id,
                        task_id,
                        "failed",
                        format!("检测线程异常: {e}"),
                        resolved_session_id.as_deref(),
                    )
                    .await;
                }
            }
        }
        return;
    }

    let should_send = {
        let mut st = runtime.lock().await;
        if st.conn_id != conn_id {
            false
        } else {
            st.active_tasks.remove(task_id).is_some()
        }
    };
    if should_send {
        send_task_finished_and_refresh(
            runtime,
            conn_id,
            task_id,
            if ok { "done" } else { "failed" },
            reply_summary,
            resolved_session_id.as_deref(),
        )
        .await;
    }
}

async fn send_approval_required(
    runtime: &Arc<Mutex<RemoteRuntimeState>>,
    expected_conn_id: u64,
    task_id: &str,
    payload: &ApprovalPayload,
    session_id: Option<&str>,
) -> bool {
    let mut frame = json!({
        "type": "task.approval_required",
        "ts": unix_now_millis(),
        "task_id": task_id,
        "approval_payload": payload,
    });
    if let Some(sid) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
        frame["session_id"] = Value::String(sid.to_string());
    }
    send_json_via_runtime(runtime, expected_conn_id, frame).await
}

async fn handle_task_decision(
    frame: Value,
    conn_id: u64,
    runtime: Arc<Mutex<RemoteRuntimeState>>,
) {
    let Some(task_id) = frame
        .get("task_id")
        .and_then(|v| v.as_str())
        .and_then(|s| validate_task_id(s).ok())
    else {
        return;
    };
    let decision = frame
        .get("decision")
        .and_then(|v| v.as_str())
        .unwrap_or("reject");
    let pending = {
        let st = runtime.lock().await;
        if st.conn_id != conn_id
            || st
                .active_tasks
                .get(&task_id)
                .is_none_or(|e| e.conn_id != conn_id)
        {
            return;
        }
        st.pending_approvals.clone()
    };
    let Some(target) = pending.take(&task_id).await else {
        return;
    };
    if runtime.lock().await.conn_id != conn_id {
        let _ = tokio::task::spawn_blocking(move || reject_and_cleanup(&target)).await;
        return;
    }

    let (status, summary) = if decision == "approve" {
        match tokio::task::spawn_blocking(move || approve_and_apply(&target)).await {
            Ok(Ok(files)) => ("done", format!("已合入 {} 个文件到主工作区", files.len())),
            Ok(Err(e)) => ("failed", e),
            Err(e) => ("failed", format!("合入异常: {e}")),
        }
    } else {
        match tokio::task::spawn_blocking(move || reject_and_cleanup(&target)).await {
            Ok(Ok(())) => ("rejected", "已拒绝并清理临时 worktree".to_string()),
            Ok(Err(e)) => ("rejected", format!("已拒绝，但清理提示: {e}")),
            Err(e) => ("rejected", format!("已拒绝，清理线程异常: {e}")),
        }
    };

    let (should_send, removed_sid) = {
        let mut st = runtime.lock().await;
        if st.conn_id != conn_id {
            (false, None)
        } else {
            let sid = st
                .active_tasks
                .remove(&task_id)
                .and_then(|e| e.info.session_id);
            (true, sid)
        }
    };
    if should_send {
        send_task_finished_and_refresh(
            &runtime,
            conn_id,
            &task_id,
            status,
            summary,
            removed_sid.as_deref(),
        )
        .await;
    }
}

fn build_rpc_ok_response(req_id: &str, data: Value) -> Value {
    json!({
        "type": "rpc.response",
        "req_id": req_id,
        "ok": true,
        "data": data,
        "error": "",
    })
}

fn build_rpc_err_response(req_id: &str, error: impl Into<String>) -> Value {
    let safe_err = redact_uplink_secrets(&error.into());
    json!({
        "type": "rpc.response",
        "req_id": req_id,
        "ok": false,
        "error": safe_err,
    })
}

fn extract_mesh_cli_error(val: &Value, fallback: &str) -> String {
    let raw = val
        .get("error")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback);
    truncate_chars(&redact_uplink_secrets(raw), 1000)
}

struct RpcPgidGuard {
    pgids: Arc<std::sync::Mutex<HashMap<String, u32>>>,
    key: String,
}

impl Drop for RpcPgidGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.pgids.lock() {
            map.remove(&self.key);
        }
    }
}

/// 仅向发起本次 `rpc.request` 的那一条 WSS 连接发送 `rpc.response`：
/// 发送前校验 `conn_id` 世代号一致，且只往当前连接的 `tx` 做一次短超时发送，
/// 彻底杜绝切号跨账号泄漏与断连后 5s 重试造成的僵尸响应。
async fn send_rpc_response_on_conn(
    runtime: &Arc<Mutex<RemoteRuntimeState>>,
    conn_id: u64,
    tx: &mpsc::Sender<Message>,
    frame: Value,
) -> bool {
    if runtime.lock().await.conn_id != conn_id {
        return false;
    }
    matches!(
        tokio::time::timeout(
            RPC_RESPONSE_SEND_TIMEOUT,
            tx.send(Message::Text(frame.to_string())),
        )
        .await,
        Ok(Ok(()))
    )
}

async fn handle_rpc_request_with_runner<F, Fut>(
    frame: Value,
    conn_id: u64,
    tx: mpsc::Sender<Message>,
    runtime: Arc<Mutex<RemoteRuntimeState>>,
    run_mesh: F,
) -> bool
where
    F: FnOnce(&'static str, Option<Value>, Duration) -> Fut,
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    handle_rpc_request_with_home_and_runner(frame, conn_id, tx, runtime, None, run_mesh).await
}

async fn handle_rpc_request_with_home_and_runner<F, Fut>(
    frame: Value,
    conn_id: u64,
    tx: mpsc::Sender<Message>,
    runtime: Arc<Mutex<RemoteRuntimeState>>,
    fs_home_override: Option<PathBuf>,
    run_mesh: F,
) -> bool
where
    F: FnOnce(&'static str, Option<Value>, Duration) -> Fut,
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    let Some(req_id) = frame
        .get("req_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    else {
        return false;
    };

    let rpc_sem = {
        let st = runtime.lock().await;
        if st.conn_id != conn_id {
            return false;
        }
        st.rpc_semaphore.clone()
    };

    let Ok(_permit) = rpc_sem.try_acquire_owned() else {
        let _ = send_rpc_response_on_conn(
            &runtime,
            conn_id,
            &tx,
            build_rpc_err_response(&req_id, "too many concurrent rpc requests"),
        )
        .await;
        return false;
    };

    let method = frame
        .get("method")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    let params = frame
        .get("params")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));

    let mut should_refresh_heartbeat = false;

    let response = match method {
        "mesh.list" => match run_mesh("list", None, MESH_LIST_TIMEOUT).await {
            Ok(val) => {
                if val.get("ok").and_then(|v| v.as_bool()) == Some(false) {
                    build_rpc_err_response(&req_id, extract_mesh_cli_error(&val, "mesh.list failed"))
                } else {
                    let sessions = normalize_mesh_sessions(&val);
                    update_recent_cwds_from_sessions(&runtime, &sessions).await;
                    build_rpc_ok_response(&req_id, json!({ "sessions": sessions }))
                }
            }
            Err(err) => build_rpc_err_response(&req_id, err),
        },
        "mesh.read" => {
            let session_id = params
                .get("session_id")
                .or_else(|| params.get("sessionId"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let Some(session_id) = session_id else {
                let err_resp = build_rpc_err_response(&req_id, "missing required param: session_id");
                let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                return false;
            };
            let since_turn = params
                .get("since_turn")
                .or_else(|| params.get("sinceTurn"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let limit = params
                .get("limit")
                .and_then(|v| v.as_u64())
                .and_then(|v| usize::try_from(v).ok())
                .filter(|&v| v > 0)
                .unwrap_or(DEFAULT_MESH_READ_LIMIT)
                .min(MAX_MESH_READ_LIMIT);
            let payload = json!({
                "session_id": session_id,
                "since_turn": since_turn,
                "limit": limit,
            });
            match run_mesh("read", Some(payload), MESH_READ_TIMEOUT).await {
                Ok(val) => {
                    if val.get("ok").and_then(|v| v.as_bool()) == Some(false) {
                        build_rpc_err_response(
                            &req_id,
                            extract_mesh_cli_error(&val, "mesh.read failed"),
                        )
                    } else {
                        let normalized =
                            normalize_mesh_read_result(&val, session_id, since_turn, limit);
                        build_rpc_ok_response(&req_id, normalized)
                    }
                }
                Err(err) => build_rpc_err_response(&req_id, err),
            }
        }
        "mesh.interact" => {
            let session_id = params
                .get("session_id")
                .or_else(|| params.get("sessionId"))
                .or_else(|| params.get("session"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let Some(session_id) = session_id else {
                let err_resp = build_rpc_err_response(&req_id, "missing required param: session_id");
                let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                return false;
            };
            if session_id.chars().any(|c| c.is_control()) {
                let err_resp = build_rpc_err_response(
                    &req_id,
                    "invalid session_id: control characters are not allowed",
                );
                let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                return false;
            }
            if session_id.chars().count() > MAX_INTERACT_SESSION_ID_CHARS {
                let err_resp = build_rpc_err_response(
                    &req_id,
                    format!(
                        "invalid session_id: exceeds max length ({MAX_INTERACT_SESSION_ID_CHARS})"
                    ),
                );
                let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                return false;
            }

            let action_raw = params
                .get("action")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let action_lower = action_raw.to_ascii_lowercase();
            let action = match action_lower.as_str() {
                "approve" => "approve",
                "reject" => "reject",
                "answer" => "answer",
                "pause" => "pause",
                "cancel" => "cancel",
                other => {
                    let err_resp = build_rpc_err_response(
                        &req_id,
                        format!("invalid interact action: {other}"),
                    );
                    let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                    return false;
                }
            };

            let raw_interaction_id = params
                .get("interaction_id")
                .or_else(|| params.get("interactionId"))
                .filter(|v| !v.is_null());
            let interaction_id = match raw_interaction_id {
                None => None,
                Some(Value::String(s)) => {
                    let trimmed = s.trim();
                    if trimmed.is_empty() {
                        None
                    } else if trimmed.chars().any(|c| c.is_control()) {
                        let err_resp = build_rpc_err_response(
                            &req_id,
                            "invalid interaction_id: control characters are not allowed",
                        );
                        let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                        return false;
                    } else if trimmed.chars().count() > MAX_INTERACT_ID_CHARS {
                        let err_resp = build_rpc_err_response(
                            &req_id,
                            format!(
                                "invalid interaction_id: exceeds max length ({MAX_INTERACT_ID_CHARS})"
                            ),
                        );
                        let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                        return false;
                    } else {
                        Some(trimmed)
                    }
                }
                Some(_) => {
                    let err_resp =
                        build_rpc_err_response(&req_id, "invalid interaction_id: must be a string");
                    let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                    return false;
                }
            };

            let message = match params.get("message").filter(|v| !v.is_null()) {
                None => None,
                Some(Value::String(s)) => {
                    if s.chars().count() > MAX_INTERACT_MESSAGE_CHARS {
                        let err_resp = build_rpc_err_response(
                            &req_id,
                            format!(
                                "invalid interact message: exceeds max length ({MAX_INTERACT_MESSAGE_CHARS})"
                            ),
                        );
                        let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                        return false;
                    }
                    Some(s.as_str())
                }
                Some(_) => {
                    let err_resp = build_rpc_err_response(
                        &req_id,
                        "invalid interact message: must be a string",
                    );
                    let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                    return false;
                }
            };

            let answers = match params.get("answers").filter(|v| !v.is_null()) {
                None => None,
                Some(v) if v.is_object() || v.is_array() || v.is_string() => {
                    let serialized_len = serde_json::to_vec(v).map(|b| b.len()).unwrap_or(usize::MAX);
                    if serialized_len > MAX_INTERACT_ANSWERS_BYTES {
                        let err_resp = build_rpc_err_response(
                            &req_id,
                            format!(
                                "invalid interact answers: exceeds max size ({MAX_INTERACT_ANSWERS_BYTES} bytes)"
                            ),
                        );
                        let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                        return false;
                    }
                    Some(v)
                }
                Some(_) => {
                    let err_resp = build_rpc_err_response(
                        &req_id,
                        "invalid interact answers: must be object, array, or string",
                    );
                    let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                    return false;
                }
            };

            if action == "answer" {
                let has_message = message.is_some_and(|m| !m.trim().is_empty());
                let has_answers = answers.is_some_and(|a| match a {
                    Value::String(s) => !s.trim().is_empty(),
                    Value::Array(arr) => !arr.is_empty(),
                    Value::Object(map) => !map.is_empty(),
                    _ => false,
                });
                if !has_message && !has_answers {
                    let err_resp = build_rpc_err_response(
                        &req_id,
                        "interact action 'answer' requires non-empty message or answers",
                    );
                    let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                    return false;
                }
            }

            let mut payload = serde_json::Map::new();
            payload.insert("session".to_string(), Value::String(session_id.to_string()));
            payload.insert("action".to_string(), Value::String(action.to_string()));
            if let Some(iid) = interaction_id {
                payload.insert("interaction_id".to_string(), Value::String(iid.to_string()));
            }
            if let Some(msg) = message {
                payload.insert("message".to_string(), Value::String(msg.to_string()));
            }
            if let Some(ans) = answers {
                payload.insert("answers".to_string(), ans.clone());
            }

            match run_mesh("interact", Some(Value::Object(payload)), MESH_INTERACT_TIMEOUT).await {
                Ok(val) => {
                    let normalized =
                        normalize_mesh_interact_result(&val, session_id, action, interaction_id);
                    let ok = normalized
                        .get("ok")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if ok {
                        should_refresh_heartbeat = true;
                        build_rpc_ok_response(&req_id, normalized)
                    } else {
                        let err_msg = extract_mesh_cli_error(&val, "mesh.interact failed");
                        json!({
                            "type": "rpc.response",
                            "req_id": req_id,
                            "ok": false,
                            "data": normalized,
                            "error": err_msg,
                        })
                    }
                }
                Err(err) => build_rpc_err_response(&req_id, err),
            }
        }
        "fs.list" => {
            let requested_path = match params.get("path").filter(|v| !v.is_null()) {
                None => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => {
                    let err_resp = build_rpc_err_response(&req_id, "invalid param 'path': must be a string");
                    let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                    return false;
                }
            };
            let show_hidden = params
                .get("show_hidden")
                .or_else(|| params.get("showHidden"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let is_override = fs_home_override.is_some();
            let home_res = match fs_home_override {
                Some(h) => Ok(h),
                None => resolve_home_dir(),
            };
            match home_res {
                Err(err) => build_rpc_err_response(&req_id, err),
                Ok(home_dir) => {
                    let cached_recent_cwds = {
                        let st = runtime.lock().await;
                        st.recent_cwds.clone()
                    };
                    match tokio::time::timeout(
                        FS_LIST_TIMEOUT,
                        tokio::task::spawn_blocking(move || {
                            let mut recent_cwds = Vec::new();
                            if !is_override {
                                if let Ok(paths) = AppPaths::detect() {
                                    if let Some(cli_cwd) = read_switch_state(&paths)
                                        .cli_work_dir
                                        .map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty())
                                    {
                                        recent_cwds.push(cli_cwd);
                                    }
                                }
                            }
                            recent_cwds.extend(cached_recent_cwds);
                            fs_list_within_home(
                                &home_dir,
                                requested_path.as_deref(),
                                show_hidden,
                                &recent_cwds,
                            )
                        }),
                    )
                    .await
                    {
                        Ok(Ok(Ok(data))) => build_rpc_ok_response(&req_id, data),
                        Ok(Ok(Err(err))) => build_rpc_err_response(&req_id, err),
                        Ok(Err(join_err)) => build_rpc_err_response(
                            &req_id,
                            format!("fs.list worker failed: {join_err}"),
                        ),
                        Err(_) => build_rpc_err_response(&req_id, "fs.list timed out"),
                    }
                }
            }
        }
        "fs.mkdir" => {
            let parent_path = match params
                .get("parent_path")
                .or_else(|| params.get("parentPath"))
                .filter(|v| !v.is_null())
            {
                Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
                Some(Value::String(_)) | None => {
                    let err_resp = build_rpc_err_response(&req_id, "missing required param: parent_path");
                    let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                    return false;
                }
                Some(_) => {
                    let err_resp = build_rpc_err_response(&req_id, "invalid param 'parent_path': must be a string");
                    let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                    return false;
                }
            };
            let name = match params.get("name").filter(|v| !v.is_null()) {
                Some(Value::String(s)) => s.clone(),
                None => {
                    let err_resp = build_rpc_err_response(&req_id, "missing required param: name");
                    let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                    return false;
                }
                Some(_) => {
                    let err_resp = build_rpc_err_response(&req_id, "invalid param 'name': must be a string");
                    let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                    return false;
                }
            };
            if let Err(err) = validate_mkdir_name(&name) {
                let err_resp = build_rpc_err_response(&req_id, err);
                let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, err_resp).await;
                return false;
            }
            let home_res = match fs_home_override {
                Some(h) => Ok(h),
                None => resolve_home_dir(),
            };
            match home_res {
                Err(err) => build_rpc_err_response(&req_id, err),
                Ok(home_dir) => match tokio::time::timeout(
                    FS_MKDIR_TIMEOUT,
                    tokio::task::spawn_blocking(move || {
                        fs_mkdir_within_home(&home_dir, &parent_path, &name)
                    }),
                )
                .await
                {
                    Ok(Ok(Ok(data))) => build_rpc_ok_response(&req_id, data),
                    Ok(Ok(Err(err))) => build_rpc_err_response(&req_id, err),
                    Ok(Err(join_err)) => build_rpc_err_response(
                        &req_id,
                        format!("fs.mkdir worker failed: {join_err}"),
                    ),
                    Err(_) => build_rpc_err_response(&req_id, "fs.mkdir timed out"),
                },
            }
        }
        "fs.clean_default" => {
            // 安全红线：忽略所有入参，永远硬锁死清理 $HOME/TakoWorkspace
            let home_res = match fs_home_override {
                Some(h) => Ok(h),
                None => resolve_home_dir(),
            };
            match home_res {
                Err(err) => build_rpc_err_response(&req_id, err),
                Ok(home_dir) => {
                    let cancel = Arc::new(AtomicBool::new(false));
                    let cancel_worker = cancel.clone();
                    match tokio::time::timeout(
                        FS_CLEAN_DEFAULT_TIMEOUT,
                        tokio::task::spawn_blocking(move || {
                            fs_clean_default_within_home_with_cancel(&home_dir, &cancel_worker)
                        }),
                    )
                    .await
                    {
                        Ok(Ok(Ok(data))) => build_rpc_ok_response(&req_id, data),
                        Ok(Ok(Err(err))) => build_rpc_err_response(&req_id, err),
                        Ok(Err(join_err)) => build_rpc_err_response(
                            &req_id,
                            format!("fs.clean_default worker failed: {join_err}"),
                        ),
                        Err(_) => {
                            cancel.store(true, Ordering::Release);
                            build_rpc_err_response(&req_id, "fs.clean_default timed out")
                        }
                    }
                }
            }
        }
        other => build_rpc_err_response(&req_id, format!("unsupported rpc method: {other}")),
    };

    let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, response).await;
    should_refresh_heartbeat
}

async fn handle_device_rpc_request(
    frame: Value,
    conn_id: u64,
    tx: mpsc::Sender<Message>,
    runtime: Arc<Mutex<RemoteRuntimeState>>,
    device_secret: String,
    paths: AppPaths,
) {
    let rpc_sem = {
        let st = runtime.lock().await;
        if st.conn_id != conn_id {
            return;
        }
        st.rpc_semaphore.clone()
    };
    let req_id = frame.get("req_id").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let Ok(_permit) = rpc_sem.try_acquire_owned() else {
        if !req_id.is_empty() {
            let _ = send_rpc_response_on_conn(
                &runtime,
                conn_id,
                &tx,
                build_rpc_err_response(&req_id, "too many concurrent rpc requests"),
            )
            .await;
        }
        return;
    };
    let resp = crate::remote_control::handle_device_rpc_frame(&frame, &device_secret, &paths).await;
    let _ = send_rpc_response_on_conn(&runtime, conn_id, &tx, resp).await;
}

async fn handle_rpc_request(
    frame: Value,
    conn_id: u64,
    tx: mpsc::Sender<Message>,
    runtime: Arc<Mutex<RemoteRuntimeState>>,
) {
    let tako_home = resolve_tako_home();
    let rpc_pgids = runtime.lock().await.rpc_pgids.clone();
    let pgid_key = format!("rpc:{conn_id}:{}", Uuid::new_v4());
    let should_refresh = handle_rpc_request_with_runner(
        frame,
        conn_id,
        tx.clone(),
        runtime.clone(),
        move |subcmd, payload, timeout| async move {
            let _guard = RpcPgidGuard {
                pgids: rpc_pgids.clone(),
                key: pgid_key.clone(),
            };
            let pgids_spawn = rpc_pgids.clone();
            let key_spawn = pgid_key.clone();
            run_tako_mesh_async(
                &tako_home,
                subcmd,
                payload.as_ref(),
                timeout,
                Some(move |pid: u32| {
                    if let Ok(mut map) = pgids_spawn.lock() {
                        map.insert(key_spawn, pid);
                    }
                }),
            )
            .await
        },
    )
    .await;

    if should_refresh {
        let maybe_dev_id = {
            let st = runtime.lock().await;
            if st.conn_id == conn_id {
                st.active_device_id.clone()
            } else {
                None
            }
        };
        if let Some(dev_id) = maybe_dev_id {
            spawn_mesh_heartbeat_refresh(runtime, conn_id, dev_id, tx, true);
        }
    }
}

async fn cancel_task_internal(
    task_id: &str,
    expected_conn_id: Option<u64>,
    runtime: Arc<Mutex<RemoteRuntimeState>>,
) -> bool {
    let Ok(valid_task_id) = validate_task_id(task_id) else {
        return false;
    };
    let (entry_opt, recorded_pgid, target_conn_id) = {
        let mut st = runtime.lock().await;
        if let Some(cid) = expected_conn_id {
            if st.conn_id != cid {
                return false;
            }
            if st
                .active_tasks
                .get(&valid_task_id)
                .is_some_and(|e| e.conn_id != cid)
            {
                return false;
            }
        }
        let entry = st.active_tasks.remove(&valid_task_id);
        let pgid = st
            .task_pgids
            .lock()
            .ok()
            .and_then(|mut m| m.remove(&valid_task_id));
        let task_cid = entry
            .as_ref()
            .map(|e| e.conn_id)
            .or(expected_conn_id)
            .unwrap_or(st.conn_id);
        (entry, pgid, task_cid)
    };
    let pending = runtime.lock().await.pending_approvals.clone();
    let pending_wt = pending.take(&valid_task_id).await;

    if entry_opt.is_none() && pending_wt.is_none() && recorded_pgid.is_none() {
        return false;
    }

    if let Some(pgid) = recorded_pgid {
        kill_process_tree(pgid);
    }
    let cancelled_sid = entry_opt.as_ref().and_then(|e| e.info.session_id.clone());
    let cwd_hint = entry_opt.as_ref().and_then(|e| e.info.cwd.clone());
    let work_name = entry_opt.as_ref().map(|e| e.work_name.clone());
    if let Some(target) = pending_wt.or_else(|| entry_opt.and_then(|e| e.worktree)) {
        let _ = tokio::task::spawn_blocking(move || reject_and_cleanup(&target)).await;
    } else if let (Some(cwd_str), Some(wn)) = (cwd_hint, work_name) {
        let cwd_path = PathBuf::from(cwd_str);
        let _ = tokio::task::spawn_blocking(move || cleanup_orphan_task_worktrees(&cwd_path, &wn))
            .await;
    }

    send_task_finished_and_refresh(
        &runtime,
        target_conn_id,
        &valid_task_id,
        "cancelled",
        "任务已取消并清理现场",
        cancelled_sid.as_deref(),
    )
    .await;
    true
}

fn stop_watcher_and_timer_locked(st: &mut RemoteRuntimeState) {
    if let Some(tx) = st.watcher_stop_tx.take() {
        let _ = tx.send(true);
    }
    st.watcher = None;
    st.watched_dirs.clear();
    st.watched_key_id = None;
    if let Some(tx) = st.periodic_sync_stop_tx.take() {
        let _ = tx.send(true);
    }
}

fn drain_runtime_tasks_locked(
    st: &mut RemoteRuntimeState,
) -> (Vec<ActiveTaskEntry>, PendingApprovalMap, Vec<u32>) {
    let drained_tasks: Vec<ActiveTaskEntry> = st.active_tasks.drain().map(|(_, v)| v).collect();
    let mut drained_pgids: Vec<u32> = st
        .task_pgids
        .lock()
        .ok()
        .map(|mut m| m.drain().map(|(_, pid)| pid).collect())
        .unwrap_or_default();
    if let Ok(mut rpc_map) = st.rpc_pgids.lock() {
        drained_pgids.extend(rpc_map.drain().map(|(_, pid)| pid));
    }
    (drained_tasks, st.pending_approvals.clone(), drained_pgids)
}

async fn cleanup_drained_runtime_resources(
    tasks: Vec<ActiveTaskEntry>,
    pending_map: PendingApprovalMap,
    pgids: Vec<u32>,
) {
    for pid in pgids {
        kill_process_tree(pid);
    }
    let pending_wts = pending_map.drain_all().await;
    for (_, wt) in pending_wts {
        let _ = tokio::task::spawn_blocking(move || reject_and_cleanup(&wt)).await;
    }
    for task in tasks {
        if let Some(wt) = task.worktree {
            let _ = tokio::task::spawn_blocking(move || reject_and_cleanup(&wt)).await;
        } else if let Some(cwd_str) = task.info.cwd {
            let cwd_path = PathBuf::from(cwd_str);
            let wn = task.work_name;
            let _ =
                tokio::task::spawn_blocking(move || cleanup_orphan_task_worktrees(&cwd_path, &wn))
                    .await;
        }
    }
}

/// 断开旧账号/旧会话的 WSS 长连接、轮询、watcher、并清理所有在途子进程与待审批 worktree。
pub async fn disconnect_active_ws() {
    let (tasks, pending_map, pgids) = {
        let mut st = runtime_state().lock_owned().await;
        st.conn_id = st.conn_id.wrapping_add(1);
        if let Some(stop_tx) = st.stop_tx.take() {
            let _ = stop_tx.send(true);
        }
        if let Some(poll_tx) = st.approval_poll_stop_tx.take() {
            let _ = poll_tx.send(true);
        }
        st.approval_poll_id = st.approval_poll_id.wrapping_add(1);
        stop_watcher_and_timer_locked(&mut st);
        st.outbound_tx = None;
        st.active_device_id = None;
        st.online = false;
        drain_runtime_tasks_locked(&mut st)
    };

    cleanup_drained_runtime_resources(tasks, pending_map, pgids).await;
    crate::keep_awake::release_keep_awake();
}

/// 原子切号竞态守卫断连：仅当磁盘当前账号仍等于 `expected_key_id` 且运行态 `conn_id`/`active_key_id`
/// 未发生变更时，才摘除 WS / 审批轮询 / watcher / 定时同步；避免旧账号慢请求误杀并发切号后的新账号连接。
async fn disconnect_active_ws_if_matches(
    paths: &AppPaths,
    expected_key_id: &str,
    expected_conn_id: u64,
    clear_error: bool,
) -> bool {
    let disk_key = read_switch_auth(paths)
        .active_key_id
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty());
    if disk_key.as_deref() != Some(expected_key_id) {
        return false;
    }

    let (tasks, pending_map, pgids) = {
        let mut st = runtime_state().lock_owned().await;
        if st.conn_id != expected_conn_id {
            return false;
        }
        if let Some(ref cur_key) = st.active_key_id {
            if cur_key != expected_key_id {
                return false;
            }
        }
        st.conn_id = st.conn_id.wrapping_add(1);
        if let Some(stop_tx) = st.stop_tx.take() {
            let _ = stop_tx.send(true);
        }
        if let Some(poll_tx) = st.approval_poll_stop_tx.take() {
            let _ = poll_tx.send(true);
        }
        st.approval_poll_id = st.approval_poll_id.wrapping_add(1);
        stop_watcher_and_timer_locked(&mut st);
        st.outbound_tx = None;
        st.active_device_id = None;
        st.online = false;
        if clear_error {
            st.last_error = None;
        }
        drain_runtime_tasks_locked(&mut st)
    };

    cleanup_drained_runtime_resources(tasks, pending_map, pgids).await;
    true
}

async fn disconnect_active_ws_if_logged_out(paths: &AppPaths, expected_conn_id: u64) -> bool {
    let disk_key = read_switch_auth(paths)
        .active_key_id
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty());
    if disk_key.is_some() {
        return false;
    }
    let (tasks, pending_map, pgids) = {
        let mut st = runtime_state().lock_owned().await;
        if st.conn_id != expected_conn_id || st.active_key_id.is_some() {
            return false;
        }
        st.conn_id = st.conn_id.wrapping_add(1);
        if let Some(stop_tx) = st.stop_tx.take() {
            let _ = stop_tx.send(true);
        }
        if let Some(poll_tx) = st.approval_poll_stop_tx.take() {
            let _ = poll_tx.send(true);
        }
        st.approval_poll_id = st.approval_poll_id.wrapping_add(1);
        stop_watcher_and_timer_locked(&mut st);
        st.outbound_tx = None;
        st.active_device_id = None;
        st.online = false;
        st.last_error = None;
        drain_runtime_tasks_locked(&mut st)
    };
    cleanup_drained_runtime_resources(tasks, pending_map, pgids).await;
    true
}

async fn mark_binding_revoked_and_stop(
    my_conn_id: u64,
    key_id: &str,
    cfg_path: &Path,
    runtime: &Arc<Mutex<RemoteRuntimeState>>,
) {
    let mut cfg = load_or_init_device_config(cfg_path);
    cfg.mark_revoked(key_id);
    let _ = save_device_config(cfg_path, &cfg);
    let mut st = runtime.lock().await;
    if st.conn_id == my_conn_id {
        st.online = false;
        st.outbound_tx = None;
        st.active_device_id = None;
        st.stop_tx = None;
        st.binding_status = Some("revoked".to_string());
        st.last_error = Some("该电脑已被手机端吊销，如需继续协同请重新开启开关".to_string());
    }
    crate::keep_awake::release_keep_awake();
}

async fn mark_binding_gray_not_allowed_and_stop(
    my_conn_id: u64,
    key_id: &str,
    ws_url: &str,
    runtime: &Arc<Mutex<RemoteRuntimeState>>,
) {
    mark_key_hub_access_denied(key_id, hub_url_from_ws_url(ws_url).as_deref());
    let mut st = runtime.lock().await;
    if st.conn_id == my_conn_id {
        st.online = false;
        st.outbound_tx = None;
        st.active_device_id = None;
        st.stop_tx = None;
        st.last_error = None;
        stop_watcher_and_timer_locked(&mut st);
    }
    crate::keep_awake::release_keep_awake();
}

/// 出站 WSS 常连循环：带 `conn_id` 世代校验、25s Ping / 60s Pong 超时、Close `1001 server_rollover` 快速抖动重连、`Close(1008, "revoked")` / `401/403` 停止重连。
#[allow(clippy::too_many_arguments)]
pub async fn run_ws_loop(
    my_conn_id: u64,
    key_id: String,
    ws_url: String,
    device_id: String,
    device_secret: String,
    paths: AppPaths,
    cfg_path: PathBuf,
    idx_path: PathBuf,
    mut stop_rx: watch::Receiver<bool>,
) {
    install_rustls_provider();
    let runtime = runtime_state();
    let mut attempt: u32 = 0;

    loop {
        if *stop_rx.borrow() {
            break;
        }
        {
            let st = runtime.lock().await;
            if st.conn_id != my_conn_id {
                break;
            }
        }

        let mut req = match ws_url.as_str().into_client_request() {
            Ok(r) => r,
            Err(e) => {
                let mut st = runtime.lock().await;
                if st.conn_id == my_conn_id {
                    st.last_error = Some(format!("无效 WSS 地址: {e}"));
                }
                break;
            }
        };
        if let Ok(v) = HeaderValue::from_str(&device_id) {
            req.headers_mut().insert("X-Tako-Device-Id", v);
        }
        if let Ok(v) = HeaderValue::from_str(&device_secret) {
            req.headers_mut().insert("X-Tako-Device-Secret", v);
        }

        let ws_stream = match tokio_tungstenite::connect_async(req).await {
            Ok((stream, _)) => {
                attempt = 0;
                stream
            }
            Err(e) => {
                if is_gray_not_allowed_ws_error(&e) {
                    mark_binding_gray_not_allowed_and_stop(
                        my_conn_id,
                        &key_id,
                        &ws_url,
                        &runtime,
                    )
                    .await;
                    break;
                }
                if is_auth_rejected_ws_error(&e) {
                    if !is_explicit_device_revoked_ws_error(&e)
                        && recheck_hub_access_after_ambiguous_ws_403(&paths, &key_id, &ws_url)
                            .await
                            == Some(false)
                    {
                        mark_binding_gray_not_allowed_and_stop(
                            my_conn_id,
                            &key_id,
                            &ws_url,
                            &runtime,
                        )
                        .await;
                        break;
                    }
                    mark_binding_revoked_and_stop(my_conn_id, &key_id, &cfg_path, &runtime).await;
                    break;
                }
                {
                    let mut st = runtime.lock().await;
                    if st.conn_id == my_conn_id {
                        st.online = false;
                        st.last_error = Some(format!(
                            "连接云端协同通道失败（若在企业强代理网络下请检查直连或放行域名）: {e}"
                        ));
                    }
                }
                let delay = compute_reconnect_delay(false, attempt);
                attempt = attempt.saturating_add(1);
                tokio::select! {
                    _ = tokio::time::sleep(delay) => continue,
                    _ = stop_rx.changed() => break,
                }
            }
        };

        let (mut write, mut read) = ws_stream.split();
        let (tx, mut rx) = mpsc::channel::<Message>(64);

        {
            let mut st = runtime.lock().await;
            if st.conn_id != my_conn_id {
                let _ = tx.send(Message::Close(None)).await;
                break;
            }
            st.online = true;
            st.last_seen_at = Some(unix_now_secs());
            st.last_error = None;
            st.active_device_id = Some(device_id.clone());
            st.outbound_tx = Some(tx.clone());
            st.heartbeat_refresh_state = Arc::new(std::sync::Mutex::new((false, false)));
        }

        let cfg = load_or_init_device_config(&cfg_path);
        let tako_home = resolve_tako_home();
        let mesh_sessions = run_tako_mesh_async(&tako_home, "list", None, MESH_LIST_TIMEOUT, None::<fn(u32)>)
            .await
            .ok()
            .map(|v| normalize_mesh_sessions(&v))
            .unwrap_or_default();
        update_recent_cwds_from_sessions(&runtime, &mesh_sessions).await;
        let default_ws = ensure_current_default_workspace_string().await;
        send_json_frame(
            &tx,
            build_hello_frame(&cfg, &device_id, &idx_path, mesh_sessions, default_ws.as_deref()),
        )
        .await;

        let writer = tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                if write.send(msg).await.is_err() {
                    break;
                }
            }
        });

        let mut ping_interval = tokio::time::interval(WS_PING_INTERVAL);
        ping_interval.tick().await;
        let mut last_pong = tokio::time::Instant::now();
        let mut sleep_detector = crate::keep_awake::SleepWakeDetector::new();
        let mut woke_from_sleep = false;
        let mut rollover = false;
        let mut revoked = false;
        let mut gray_not_allowed = false;
        let mut remote_disconnected = false;

        loop {
            tokio::select! {
                _ = stop_rx.changed() => {
                    let _ = tx.send(Message::Close(None)).await;
                    break;
                }
                _ = ping_interval.tick() => {
                    if sleep_detector.check_and_advance(WS_PING_INTERVAL.as_secs() as i64) {
                        woke_from_sleep = true;
                        break;
                    }
                    if last_pong.elapsed() > WS_PONG_TIMEOUT {
                        break;
                    }
                    if tx.send(Message::Ping(Vec::new())).await.is_err() {
                        break;
                    }
                    spawn_mesh_heartbeat_refresh(
                        runtime.clone(),
                        my_conn_id,
                        device_id.clone(),
                        tx.clone(),
                        false,
                    );
                }
                maybe_msg = read.next() => {
                    match maybe_msg {
                        Some(Ok(Message::Pong(_))) => {
                            last_pong = tokio::time::Instant::now();
                            let mut st = runtime.lock().await;
                            if st.conn_id == my_conn_id {
                                st.last_seen_at = Some(unix_now_secs());
                            }
                        }
                        Some(Ok(Message::Ping(data))) => {
                            last_pong = tokio::time::Instant::now();
                            let _ = tx.send(Message::Pong(data)).await;
                        }
                        Some(Ok(Message::Text(text))) => {
                            last_pong = tokio::time::Instant::now();
                            if let Ok(frame) = serde_json::from_str::<Value>(&text) {
                                let msg_type = frame.get("type").and_then(|v| v.as_str()).unwrap_or("");
                                match msg_type {
                                    "task.dispatch" => {
                                        let rt_c = runtime.clone();
                                        let dev_id_c = device_id.clone();
                                        tokio::spawn(async move {
                                            handle_task_dispatch(frame, my_conn_id, dev_id_c, rt_c).await;
                                        });
                                    }
                                    "task.decision" => {
                                        let rt_c = runtime.clone();
                                        tokio::spawn(async move {
                                            handle_task_decision(frame, my_conn_id, rt_c).await;
                                        });
                                    }
                                    "task.cancel" => {
                                        if let Some(tid) = frame.get("task_id").and_then(|v| v.as_str()) {
                                            let tid = tid.to_string();
                                            let rt_c = runtime.clone();
                                            tokio::spawn(async move {
                                                let _ = cancel_task_internal(&tid, Some(my_conn_id), rt_c).await;
                                            });
                                        }
                                    }
                                    "sync.trigger" => {
                                        tokio::spawn(async move {
                                            if let Ok(paths) = AppPaths::detect() {
                                                let _ = run_local_sync_internal(&paths).await;
                                            }
                                        });
                                    }
                                    "remote.disconnect" => {
                                        let _ = crate::remote_control::remote_emergency_disconnect_for_paths(&paths).await;
                                    }
                                    "rpc.request" => {
                                        let rt_c = runtime.clone();
                                        let tx_c = tx.clone();
                                        let is_device_rpc = frame
                                            .get("method")
                                            .and_then(|v| v.as_str())
                                            .is_some_and(|m| m.starts_with("device."));
                                        if is_device_rpc {
                                            let sec_c = device_secret.clone();
                                            let paths_c = paths.clone();
                                            tokio::spawn(async move {
                                                handle_device_rpc_request(frame, my_conn_id, tx_c, rt_c, sec_c, paths_c).await;
                                            });
                                        } else {
                                            tokio::spawn(async move {
                                                handle_rpc_request(frame, my_conn_id, tx_c, rt_c).await;
                                            });
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Some(Ok(Message::Close(frame))) => {
                            if is_gray_not_allowed_close_frame(frame.as_ref()) {
                                gray_not_allowed = true;
                            } else if is_revoked_close_frame(frame.as_ref()) {
                                revoked = true;
                            } else if is_remote_disconnect_close_frame(frame.as_ref()) {
                                remote_disconnected = true;
                            } else {
                                rollover = is_rollover_close_frame(frame.as_ref());
                            }
                            break;
                        }
                        Some(Err(_)) | None => {
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }

        writer.abort();
        if gray_not_allowed {
            mark_binding_gray_not_allowed_and_stop(my_conn_id, &key_id, &ws_url, &runtime).await;
            break;
        }
        if revoked {
            mark_binding_revoked_and_stop(my_conn_id, &key_id, &cfg_path, &runtime).await;
            break;
        }
        if remote_disconnected {
            let _ = crate::remote_control::remote_emergency_disconnect_for_paths(&paths).await;
        }

        {
            let mut st = runtime.lock().await;
            if st.conn_id == my_conn_id {
                st.online = false;
                st.outbound_tx = None;
                st.active_device_id = None;
            } else {
                break;
            }
        }

        if *stop_rx.borrow() {
            break;
        }

        let delay = if woke_from_sleep {
            attempt = 0;
            Duration::from_millis(250)
        } else {
            let d = compute_reconnect_delay(rollover, attempt);
            if !rollover {
                attempt = attempt.saturating_add(1);
            }
            d
        };
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = stop_rx.changed() => break,
        }
    }
}

/// 内部统一执行一次本机增量同步；成功且 WSS 在线时自动上行 `sync.completed`。
async fn run_local_sync_internal(paths: &AppPaths) -> Result<(), String> {
    let cfg_path = device_config_path(paths);
    let cfg = load_or_init_device_config(&cfg_path);
    let auth = read_switch_auth(paths);
    let state = read_switch_state(paths);
    let hub_url = state.normalized_remote_hub_url();

    let api_key = auth
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "请先登录 Tako 账号后再同步本地目录".to_string())?;
    let key_id = auth
        .active_key_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "请先登录 Tako 账号后再同步本地目录".to_string())?;

    let expected_conn_id = {
        let rt = runtime_state();
        let st = rt.lock().await;
        st.conn_id
    };

    if !resolve_remote_hub_access(paths, &hub_url, api_key, key_id, false)
    .await
    {
        disconnect_active_ws_if_matches(paths, key_id, expected_conn_id, true).await;
        return Ok(());
    }
    let binding = cfg
        .binding_for_key(key_id)
        .filter(|b| is_active_binding_for_hub(b, &hub_url))
        .ok_or_else(|| "当前账号尚未完成当前 Hub 设备绑定，请先开启手机协同并完成授权".to_string())?
        .clone();

    let dirs: Vec<PathBuf> = cfg.sync_dirs.iter().map(PathBuf::from).collect();
    let idx_path = sync_index_path(paths, key_id);

    {
        let mut st = runtime_state().lock_owned().await;
        if st.syncing {
            return Ok(());
        }
        st.syncing = true;
    }

    let client_res =
        build_remote_http_client_for_paths(paths, Duration::from_secs(30), &hub_url).await;
    let sync_res = match client_res {
        Ok(client) => {
            sync_directories_once(
                &client,
                &hub_url,
                &binding.device_id,
                &binding.device_secret,
                DEFAULT_SYNC_SOURCE_ID,
                &dirs,
                &idx_path,
            )
            .await
        }
        Err(e) => Err(e),
    };

    if matches!(sync_res, Ok(SyncOutcome::GrayNotAllowed)) {
        set_cached_remote_hub_access(&hub_url, key_id, false);
        {
            let mut st = runtime_state().lock_owned().await;
            st.syncing = false;
        }
        disconnect_active_ws_if_matches(paths, key_id, expected_conn_id, true).await;
        return Ok(());
    }

    let outbound_tx = {
        let mut st = runtime_state().lock_owned().await;
        st.syncing = false;
        if st.conn_id == expected_conn_id {
            match &sync_res {
                Ok(SyncOutcome::Synced(summary)) => {
                    st.last_sync_at = Some(summary.last_sync_at);
                    st.last_error = None;
                }
                Ok(SyncOutcome::GrayNotAllowed) => {}
                Err(e) => {
                    st.last_error = Some(e.clone());
                }
            }
            st.outbound_tx.clone()
        } else {
            None
        }
    };

    let summary = match sync_res? {
        SyncOutcome::Synced(summary) => summary,
        SyncOutcome::GrayNotAllowed => return Ok(()),
    };
    if let Some(tx) = outbound_tx {
        let sources = build_sync_sources_json(&cfg, &idx_path);
        send_json_frame(
            &tx,
            json!({
                "type": "sync.completed",
                "ts": unix_now_millis(),
                "sources": sources,
                "upserted": summary.upserted,
                "deleted": summary.deleted,
            }),
        )
        .await;
    }
    Ok(())
}

/// 根据当前账号和 `sync_dirs` 按需重建 `RecommendedWatcher`（3s 防抖）与 10 分钟定时同步任务。
async fn rebuild_sync_watcher_and_timer(paths: &AppPaths) {
    let cfg = load_or_init_device_config(&device_config_path(paths));
    let auth = read_switch_auth(paths);
    let hub_url = read_switch_state(paths).normalized_remote_hub_url();
    let key_id_opt = auth.active_key_id;

    let should_watch = cfg.remote_enabled
        && key_id_opt.as_deref().is_some_and(|k| {
            cfg.binding_for_key(k)
                .is_some_and(|b| is_active_binding_for_hub(b, &hub_url))
        })
        && !cfg.sync_dirs.is_empty();

    if !should_watch {
        let mut st = runtime_state().lock_owned().await;
        stop_watcher_and_timer_locked(&mut st);
        return;
    }

    let key_id = key_id_opt.unwrap();
    {
        let rt = runtime_state();
        let st = rt.lock().await;
        if st.watched_key_id.as_deref() == Some(key_id.as_str())
            && st.watched_dirs == cfg.sync_dirs
            && st.watcher.is_some()
            && st.periodic_sync_stop_tx.is_some()
        {
            return;
        }
    }

    let dirs: Vec<PathBuf> = cfg.sync_dirs.iter().map(PathBuf::from).collect();
    let (new_watcher, mut debounced_rx) = match start_debounced_watcher(&dirs) {
        Ok(pair) => pair,
        Err(e) => {
            runtime_state().lock().await.last_error = Some(e);
            return;
        }
    };

    let (watcher_stop_tx, mut watcher_stop_rx) = watch::channel(false);
    let (timer_stop_tx, mut timer_stop_rx) = watch::channel(false);

    {
        let mut st = runtime_state().lock_owned().await;
        stop_watcher_and_timer_locked(&mut st);
        st.watcher = Some(new_watcher);
        st.watcher_stop_tx = Some(watcher_stop_tx);
        st.watched_dirs = cfg.sync_dirs.clone();
        st.watched_key_id = Some(key_id);
        st.periodic_sync_stop_tx = Some(timer_stop_tx);
    }

    let paths_watch = paths.clone();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = watcher_stop_rx.changed() => break,
                maybe_ev = debounced_rx.recv() => {
                    if maybe_ev.is_none() {
                        break;
                    }
                    let _ = run_local_sync_internal(&paths_watch).await;
                }
            }
        }
    });

    let paths_timer = paths.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(PERIODIC_SYNC_INTERVAL);
        interval.tick().await;
        loop {
            tokio::select! {
                _ = timer_stop_rx.changed() => break,
                _ = interval.tick() => {
                    let _ = run_local_sync_internal(&paths_timer).await;
                }
            }
        }
    });
}

/// 计算 `PendingApproval` 响应后的下一轮长轮询等待间隔：
/// - 单次请求耗时 `< 2s`（兼容老版本服务端忽略 `?wait=25` 立即返回 403）→ 前 10 分钟回退 `5s`，超过 10 分钟回退 `30s`，防止紧循环空转；
/// - 单次请求真实挂起（`>= 2s`）→ 前 10 分钟仅等 `300ms` 立刻发起下一轮 25s 长轮询，10 分钟后每 `15s` 保活长轮询。
pub fn compute_approval_pending_delay(
    req_elapsed: Duration,
    total_elapsed: Duration,
) -> Duration {
    if req_elapsed < APPROVAL_LONG_POLL_MIN_HOLD {
        return if total_elapsed < Duration::from_secs(APPROVAL_POLL_MAX_SECS) {
            APPROVAL_POLL_INTERVAL
        } else {
            APPROVAL_POLL_SLOW_INTERVAL
        };
    }
    if total_elapsed < Duration::from_secs(APPROVAL_POLL_MAX_SECS) {
        APPROVAL_LONG_POLL_FAST_GAP
    } else {
        APPROVAL_LONG_POLL_SLOW_GAP
    }
}

/// 审批长轮询网络错误退避：`2s → 5s → 15s`。
pub fn compute_approval_error_backoff(consecutive_errors: u32) -> Duration {
    match consecutive_errors {
        0 | 1 => Duration::from_secs(2),
        2 => Duration::from_secs(5),
        _ => Duration::from_secs(15),
    }
}

fn spawn_approval_poller(
    paths: AppPaths,
    key_id: String,
    my_conn_id: u64,
    my_poll_id: u64,
    mut poll_stop_rx: watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        let start = tokio::time::Instant::now();
        let mut consecutive_errors: u32 = 0;

        loop {
            if *poll_stop_rx.borrow() {
                break;
            }
            {
                let rt = runtime_state();
                let st = rt.lock().await;
                if !st.is_current_approval_poller(my_conn_id, my_poll_id) {
                    break;
                }
            }

            let cfg_path = device_config_path(&paths);
            let cfg = load_or_init_device_config(&cfg_path);
            if !cfg.remote_enabled {
                break;
            }
            let auth = read_switch_auth(&paths);
            let (Some(api_key), Some(cur_key_id)) = (auth.api_key, auth.active_key_id) else {
                break;
            };
            if cur_key_id != key_id {
                break;
            }
            let state = read_switch_state(&paths);
            let hub_url = state.normalized_remote_hub_url();

            if get_cached_remote_hub_access(&hub_url, &key_id) == Some(false) {
                let mut st = runtime_state().lock_owned().await;
                if st.clear_approval_poller_if_current(my_conn_id, my_poll_id) {
                    st.last_error = None;
                }
                return;
            }

            let client = match build_remote_http_client_for_paths(
                &paths,
                APPROVAL_LONG_POLL_CLIENT_TIMEOUT,
                &hub_url,
            )
            .await
            {
                Ok(c) => c,
                Err(_) => {
                    consecutive_errors = consecutive_errors.saturating_add(1);
                    let delay = compute_approval_error_backoff(consecutive_errors);
                    tokio::select! {
                        _ = poll_stop_rx.changed() => break,
                        _ = tokio::time::sleep(delay) => continue,
                    }
                }
            };

            let req_started = tokio::time::Instant::now();
            let bind_res = tokio::select! {
                _ = poll_stop_rx.changed() => break,
                res = bind_if_needed_with_wait(
                    &client,
                    &hub_url,
                    &api_key,
                    &key_id,
                    &cfg_path,
                    APPROVAL_LONG_POLL_WAIT_SECS,
                ) => res,
            };
            let req_elapsed = req_started.elapsed();

            match bind_res {
                Ok(BindOutcome::Active(binding)) => {
                    let cfg_after = load_or_init_device_config(&cfg_path);
                    let auth_after = read_switch_auth(&paths);
                    if !cfg_after.remote_enabled
                        || auth_after.active_key_id.as_deref() != Some(key_id.as_str())
                    {
                        break;
                    }
                    let mut st = runtime_state().lock_owned().await;
                    if !st.is_current_approval_poller(my_conn_id, my_poll_id)
                        || st.active_key_id.as_deref() != Some(key_id.as_str())
                    {
                        return;
                    }
                    st.approval_poll_stop_tx = None;
                    st.binding_status = Some("active".to_string());
                    st.last_error = None;
                    if st.stop_tx.is_none() {
                        let (stop_tx, stop_rx) = watch::channel(false);
                        st.stop_tx = Some(stop_tx);
                        let idx_path = sync_index_path(&paths, &key_id);
                        let key_id_c = key_id.clone();
                        tokio::spawn(run_ws_loop(
                            my_conn_id,
                            key_id_c,
                            binding.ws_url,
                            binding.device_id,
                            binding.device_secret,
                            paths.clone(),
                            cfg_path,
                            idx_path,
                            stop_rx,
                        ));
                    }
                    drop(st);
                    rebuild_sync_watcher_and_timer(&paths).await;
                    return;
                }
                Ok(BindOutcome::PendingApproval(_)) => {
                    consecutive_errors = 0;
                    let delay = compute_approval_pending_delay(req_elapsed, start.elapsed());
                    tokio::select! {
                        _ = poll_stop_rx.changed() => break,
                        _ = tokio::time::sleep(delay) => {}
                    }
                }
                Ok(BindOutcome::Revoked(msg)) => {
                    let mut st = runtime_state().lock_owned().await;
                    if st.clear_approval_poller_if_current(my_conn_id, my_poll_id) {
                        st.binding_status = Some("revoked".to_string());
                        st.last_error = Some(msg);
                    }
                    return;
                }
                Ok(BindOutcome::EnterpriseNotSupported(msg)) => {
                    let mut st = runtime_state().lock_owned().await;
                    if st.clear_approval_poller_if_current(my_conn_id, my_poll_id) {
                        st.binding_status = Some("enterprise_not_supported".to_string());
                        st.last_error = Some(msg);
                    }
                    return;
                }
                Ok(BindOutcome::GrayNotAllowed(_)) => {
                    let mut st = runtime_state().lock_owned().await;
                    if st.clear_approval_poller_if_current(my_conn_id, my_poll_id) {
                        st.last_error = None;
                    }
                    return;
                }
                Err(_) => {
                    consecutive_errors = consecutive_errors.saturating_add(1);
                    let delay = compute_approval_error_backoff(consecutive_errors);
                    tokio::select! {
                        _ = poll_stop_rx.changed() => break,
                        _ = tokio::time::sleep(delay) => {}
                    }
                }
            }
        }
        let mut st = runtime_state().lock_owned().await;
        st.clear_approval_poller_if_current(my_conn_id, my_poll_id);
    });
}

async fn ensure_ws_started_if_enabled(paths: &AppPaths) -> Result<(), String> {
    let auth = read_switch_auth(paths);
    let state = read_switch_state(paths);
    let cfg_path = device_config_path(paths);
    let cfg = load_or_init_device_config(&cfg_path);

    let (Some(api_key), Some(key_id)) = (
        auth.api_key
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty()),
        auth.active_key_id
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty()),
    ) else {
        disconnect_active_ws().await;
        let mut st = runtime_state().lock_owned().await;
        st.active_key_id = None;
        st.binding_status = None;
        st.last_error = None;
        return Ok(());
    };

    // 切号检测：必须立即断开旧账号 WSS、轮询、watcher 并清理旧任务
    let key_changed = {
        let rt = runtime_state();
        let st = rt.lock().await;
        st.active_key_id.as_deref() != Some(key_id.as_str())
    };
    if key_changed {
        disconnect_active_ws().await;
        let mut st = runtime_state().lock_owned().await;
        st.active_key_id = Some(key_id.clone());
        st.binding_status = None;
        st.last_error = None;
    }

    if !cfg.remote_enabled {
        disconnect_active_ws().await;
        return Ok(());
    }

    let hub_url = state.normalized_remote_hub_url();

    // 在任何异步网络请求前采集世代号，防止并发切号后旧请求回调误杀新账号连接。
    let expected_conn_id = {
        let rt = runtime_state();
        let st = rt.lock().await;
        st.conn_id
    };

    // 白名单前置门禁（严格 fail-closed）：未开通内测白名单时立即停连且绝不写入红字错误或刷 403 重试风暴。
    if !resolve_remote_hub_access(paths, &hub_url, &api_key, &key_id, false)
    .await
    {
        disconnect_active_ws_if_matches(paths, &key_id, expected_conn_id, true).await;
        return Ok(());
    }

    // resolve_remote_hub_access().await 返回后先核对磁盘账号与开关状态，防切号/关开关竞态
    let cfg = load_or_init_device_config(&cfg_path);
    if !cfg.remote_enabled
        || read_switch_auth(paths)
            .active_key_id
            .as_deref()
            .map(str::trim)
            != Some(key_id.as_str())
    {
        return Ok(());
    }

    // 静默保护：若该 key_id 已处于 revoked，禁止在启动或切号时自动轮换或重试 /bind，
    // 仅允许用户手动重开 remote_enabled 开关时轮换新 device_id 重新授权。
    if cfg
        .binding_for_key(&key_id)
        .is_some_and(|b| b.status == "revoked")
    {
        let mut st = runtime_state().lock_owned().await;
        if st.conn_id == expected_conn_id && st.active_key_id.as_deref() == Some(key_id.as_str()) {
            st.binding_status = Some("revoked".to_string());
            st.last_error = Some("该电脑已被手机端吊销，如需继续协同请重新开启开关".to_string());
        }
        return Ok(());
    }

    let client = build_remote_http_client_for_paths(paths, Duration::from_secs(15), &hub_url).await?;

    let bind_res = bind_if_needed(&client, &hub_url, &api_key, &key_id, &cfg_path).await;

    // bind_if_needed().await 返回后重新核对磁盘配置与运行态世代号，防切号/关开关竞态
    let cfg_after = load_or_init_device_config(&cfg_path);
    let auth_after = read_switch_auth(paths);
    if !cfg_after.remote_enabled || auth_after.active_key_id.as_deref() != Some(key_id.as_str()) {
        return Ok(());
    }

    match bind_res {
        Ok(BindOutcome::Active(binding)) => {
            let started = {
                let mut st = runtime_state().lock_owned().await;
                if st.conn_id != expected_conn_id
                    || st.active_key_id.as_deref() != Some(key_id.as_str())
                {
                    return Ok(());
                }
                if let Some(poll_tx) = st.approval_poll_stop_tx.take() {
                    let _ = poll_tx.send(true);
                }
                st.approval_poll_id = st.approval_poll_id.wrapping_add(1);
                st.binding_status = Some("active".to_string());
                st.last_error = None;
                if st.stop_tx.is_none() {
                    st.conn_id = st.conn_id.wrapping_add(1);
                    let cid = st.conn_id;
                    let (stop_tx, stop_rx) = watch::channel(false);
                    st.stop_tx = Some(stop_tx);
                    let idx_path = sync_index_path(paths, &key_id);
                    let key_id_c = key_id.clone();
                    tokio::spawn(run_ws_loop(
                        cid,
                        key_id_c,
                        binding.ws_url,
                        binding.device_id,
                        binding.device_secret,
                        paths.clone(),
                        cfg_path,
                        idx_path,
                        stop_rx,
                    ));
                    true
                } else {
                    false
                }
            };
            let _ = started;
            if !paths.is_test {
                let _ = crate::keep_awake::sync_keep_awake(cfg_after.remote_enabled, cfg_after.keep_awake);
            }
            rebuild_sync_watcher_and_timer(paths).await;
        }
        Ok(BindOutcome::PendingApproval(msg)) => {
            let (cid, poll_id, poll_stop_rx) = {
                let mut st = runtime_state().lock_owned().await;
                if st.conn_id != expected_conn_id
                    || st.active_key_id.as_deref() != Some(key_id.as_str())
                {
                    return Ok(());
                }
                st.binding_status = Some("pending_approval".to_string());
                st.last_error = Some(msg);
                st.register_approval_poller()
            };
            spawn_approval_poller(paths.clone(), key_id, cid, poll_id, poll_stop_rx);
        }
        Ok(BindOutcome::Revoked(msg)) => {
            let mut st = runtime_state().lock_owned().await;
            if st.conn_id == expected_conn_id
                && st.active_key_id.as_deref() == Some(key_id.as_str())
            {
                st.binding_status = Some("revoked".to_string());
                st.last_error = Some(msg);
            }
        }
        Ok(BindOutcome::EnterpriseNotSupported(msg)) => {
            let mut st = runtime_state().lock_owned().await;
            if st.conn_id == expected_conn_id
                && st.active_key_id.as_deref() == Some(key_id.as_str())
            {
                st.binding_status = Some("enterprise_not_supported".to_string());
                st.last_error = Some(msg);
            }
        }
        Ok(BindOutcome::GrayNotAllowed(_)) => {
            disconnect_active_ws_if_matches(paths, &key_id, expected_conn_id, true).await;
        }
        Err(e) => {
            let mut st = runtime_state().lock_owned().await;
            if st.conn_id == expected_conn_id
                && st.active_key_id.as_deref() == Some(key_id.as_str())
            {
                st.last_error = Some(e);
            }
        }
    }

    Ok(())
}

/// Phase 2 启动入口：在 Tauri App setup 后调用，自动恢复已开启的手机协同连接与本地监听。
pub async fn init_remote_bridge(paths: AppPaths) {
    install_rustls_provider();
    let _ = ensure_ws_started_if_enabled(&paths).await;
}

pub const DEFAULT_DAEMON_API_KEY_ENV: &str = "TAKO_E2E_API_KEY";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteBridgeDaemonArgs {
    pub hub_url: Option<String>,
    pub api_key_env: String,
    pub require_confirm: Option<bool>,
    pub sync_dirs: Vec<String>,
}

impl Default for RemoteBridgeDaemonArgs {
    fn default() -> Self {
        Self {
            hub_url: None,
            api_key_env: DEFAULT_DAEMON_API_KEY_ENV.to_string(),
            require_confirm: None,
            sync_dirs: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonBootstrapSummary {
    pub hub_url: String,
    pub default_workspace: String,
    pub device_id: String,
    pub require_confirm: bool,
    pub sync_dirs: Vec<String>,
}

fn parse_daemon_bool(raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        other => Err(format!(
            "无效布尔值 '{other}'，期望 true 或 false"
        )),
    }
}

fn normalize_daemon_hub_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|_| "无效的 --hub-url 地址（仅支持 http:// 或 https://）".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("无效的 --hub-url 地址（仅支持不含凭据/查询串的 http:// 或 https:// URL）".to_string());
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

/// 解析 `tako-switch remote-bridge-daemon` 命令行参数（支持 `--flag val` 与 `--flag=val`）。
pub fn parse_remote_bridge_daemon_args(args: &[String]) -> Result<RemoteBridgeDaemonArgs, String> {
    let mut out = RemoteBridgeDaemonArgs::default();
    let mut idx = 0usize;
    while idx < args.len() {
        let cur = args[idx].as_str();
        let (flag, inline_val) = match cur.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (cur, None),
        };
        let take_val = |idx: &mut usize| -> Result<String, String> {
            if let Some(v) = inline_val {
                *idx += 1;
                Ok(v.to_string())
            } else if let Some(next) = args.get(*idx + 1) {
                *idx += 2;
                Ok(next.clone())
            } else {
                Err(format!("参数 {flag} 缺少取值"))
            }
        };

        match flag {
            "--hub-url" => {
                let raw = take_val(&mut idx)?;
                out.hub_url = Some(normalize_daemon_hub_url(&raw)?);
            }
            "--api-key-env" => {
                let raw = take_val(&mut idx)?;
                let trimmed = raw.trim();
                if trimmed.is_empty()
                    || !trimmed
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    return Err("无效的 --api-key-env 环境变量名".to_string());
                }
                out.api_key_env = trimmed.to_string();
            }
            "--require-confirm" => {
                let raw = take_val(&mut idx)?;
                out.require_confirm = Some(parse_daemon_bool(&raw)?);
            }
            "--sync-dir" => {
                let raw = take_val(&mut idx)?;
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err("--sync-dir 不能为空".to_string());
                }
                out.sync_dirs.push(trimmed.to_string());
            }
            other => {
                return Err(format!(
                    "未知参数 '{other}'；支持: --hub-url <url> --api-key-env <ENV> --require-confirm <true|false> --sync-dir <path>"
                ));
            }
        }
    }
    Ok(out)
}

/// 在给定隔离 `paths` 下完成无头守护进程配置引导（纯磁盘操作，不触碰全局环境或 Keychain，不打印密钥）。
pub fn bootstrap_remote_bridge_daemon(
    paths: &AppPaths,
    args: &RemoteBridgeDaemonArgs,
    env_api_key: Option<&str>,
) -> Result<DaemonBootstrapSummary, String> {
    fs::create_dir_all(paths.switch_dir())
        .map_err(|e| format!("创建隔离配置目录失败: {e}"))?;

    if let Some(ref hub_url) = args.hub_url {
        let normalized = normalize_daemon_hub_url(hub_url)?;
        let mut state = read_switch_state(paths);
        state.remote_hub_url = Some(normalized);
        save_switch_state(paths, &state)?;
    }

    let existing_auth = read_switch_auth(paths);
    if let Some(key) = env_api_key.map(str::trim).filter(|s| !s.is_empty()) {
        if existing_auth.api_key.as_deref() != Some(key) || existing_auth.active_key_id.is_none() {
            save_switch_auth(paths, Some(key), None, Some("remote_bridge_daemon"))?;
        }
    }

    let auth = read_switch_auth(paths);
    let key_id = auth
        .active_key_id
        .filter(|_| auth.api_key.as_deref().is_some_and(|k| !k.trim().is_empty()))
        .ok_or_else(|| {
            format!(
                "未在环境变量 {} 或 {} 中找到有效 API Key",
                args.api_key_env,
                paths.auth_path().display()
            )
        })?;

    let cfg_path = device_config_path(paths);
    let mut cfg = load_or_init_device_config(&cfg_path);
    let (device_id, _) = cfg.ensure_device_id_for_key(&key_id);
    cfg.remote_enabled = true;
    if let Some(rc) = args.require_confirm {
        cfg.require_confirm = rc;
    }
    for dir in &args.sync_dirs {
        let p = PathBuf::from(dir);
        let normalized_dir = fs::canonicalize(&p)
            .unwrap_or(p)
            .to_string_lossy()
            .into_owned();
        if !cfg.sync_dirs.contains(&normalized_dir) {
            cfg.sync_dirs.push(normalized_dir);
        }
    }
    save_device_config(&cfg_path, &cfg)?;

    let default_workspace = ensure_default_workspace_dir(&paths.home)?
        .to_string_lossy()
        .into_owned();

    let state = read_switch_state(paths);
    let hub_url = match args.hub_url.as_deref() {
        Some(raw) => normalize_daemon_hub_url(raw)?,
        None => state.normalized_remote_hub_url(),
    };

    Ok(DaemonBootstrapSummary {
        hub_url,
        default_workspace,
        device_id,
        require_confirm: cfg.require_confirm,
        sync_dirs: cfg.sync_dirs,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DaemonStateSnapshot {
    online: bool,
    binding_status: String,
    device_id: String,
    last_error: Option<String>,
}

async fn read_daemon_state_snapshot(
    paths: &AppPaths,
    fallback_device_id: &str,
) -> DaemonStateSnapshot {
    let cfg = load_or_init_device_config(&device_config_path(paths));
    let auth = read_switch_auth(paths);
    let (disk_device_id, disk_status) = match auth.active_key_id.as_deref() {
        Some(kid) => match cfg.binding_for_key(kid) {
            Some(b) => (
                if b.device_id.trim().is_empty() {
                    fallback_device_id.to_string()
                } else {
                    b.device_id.clone()
                },
                Some(b.status.clone()),
            ),
            None => (fallback_device_id.to_string(), None),
        },
        None => (fallback_device_id.to_string(), None),
    };

    let rt = runtime_state();
    let st = rt.lock().await;
    let binding_status = st
        .binding_status
        .clone()
        .or(disk_status)
        .unwrap_or_else(|| "unbound".to_string());
    let device_id = st
        .active_device_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(disk_device_id);
    let last_error = st
        .last_error
        .as_deref()
        .map(redact_uplink_secrets)
        .filter(|s| !s.trim().is_empty());

    DaemonStateSnapshot {
        online: st.online,
        binding_status,
        device_id,
        last_error,
    }
}

fn emit_daemon_json_line(val: &Value) {
    println!("{val}");
    let _ = std::io::Write::flush(&mut std::io::stdout());
}

fn emit_daemon_state_event(snap: &DaemonStateSnapshot) {
    let mut payload = json!({
        "event": "state",
        "online": snap.online,
        "binding_status": snap.binding_status,
        "device_id": snap.device_id,
    });
    if let Some(ref err) = snap.last_error {
        payload["last_error"] = Value::String(err.clone());
    }
    emit_daemon_json_line(&payload);
}

/// 无头远程协同守护进程入口（`tako-switch remote-bridge-daemon`）：
/// 不启动 Tauri GUI，在当前 `$HOME`/`$TAKO_HOME` 下复用生产级 `remote_bridge` 全链路，
/// 输出脱敏 JSON 行事件并在 `SIGINT`/`SIGTERM` 时优雅断开清理。
pub async fn run_remote_bridge_daemon(raw_args: &[String]) -> Result<(), String> {
    let args = parse_remote_bridge_daemon_args(raw_args)?;
    let paths = AppPaths::detect()?;
    let env_api_key = std::env::var(&args.api_key_env).ok();
    let summary = bootstrap_remote_bridge_daemon(&paths, &args, env_api_key.as_deref())?;

    if args.hub_url.is_some() {
        // 显式传入 --hub-url 时优先覆盖环境中的 TAKO_HUB_URL，确保全链路一致指向目标 Hub
        std::env::set_var("TAKO_HUB_URL", &summary.hub_url);
    }

    init_remote_bridge(paths.clone()).await;

    emit_daemon_json_line(&json!({
        "event": "daemon_started",
        "hub_url": summary.hub_url,
        "default_workspace": summary.default_workspace,
        "device_id": summary.device_id,
    }));

    let mut last_snap = Some(read_daemon_state_snapshot(&paths, &summary.device_id).await);
    if let Some(ref snap) = last_snap {
        emit_daemon_state_event(snap);
    }

    let mut tick = tokio::time::interval(Duration::from_secs(2));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    tick.tick().await;

    #[cfg(unix)]
    let mut sigterm =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .map_err(|e| format!("注册 SIGTERM 信号监听失败: {e}"))?;

    loop {
        #[cfg(unix)]
        {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => break,
                _ = sigterm.recv() => break,
                _ = tick.tick() => {
                    let snap = read_daemon_state_snapshot(&paths, &summary.device_id).await;
                    if last_snap.as_ref() != Some(&snap) {
                        emit_daemon_state_event(&snap);
                        last_snap = Some(snap);
                    }
                }
            }
        }
        #[cfg(not(unix))]
        {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => break,
                _ = tick.tick() => {
                    let snap = read_daemon_state_snapshot(&paths, &summary.device_id).await;
                    if last_snap.as_ref() != Some(&snap) {
                        emit_daemon_state_event(&snap);
                        last_snap = Some(snap);
                    }
                }
            }
        }
    }

    disconnect_active_ws().await;
    emit_daemon_json_line(&json!({ "event": "daemon_stopped" }));
    Ok(())
}

/// Phase 2 账号变更入口：在切号、登录或登出后调用，立即清空旧白名单缓存、隔离旧连接/任务并按新账号重建。
pub async fn notify_auth_changed(paths: AppPaths) {
    clear_remote_hub_access_cache();
    let _ = ensure_ws_started_if_enabled(&paths).await;
}

pub(crate) async fn send_hello_if_online(paths: &AppPaths) {
    let tx_opt = runtime_state().lock().await.outbound_tx.clone();
    let Some(tx) = tx_opt else {
        return;
    };
    let cfg = load_or_init_device_config(&device_config_path(paths));
    let auth = read_switch_auth(paths);
    let Some(key_id) = auth.active_key_id else {
        return;
    };
    let device_id = cfg
        .binding_for_key(&key_id)
        .map(|b| b.device_id.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cfg.device_id.clone());
    let idx_path = sync_index_path(paths, &key_id);
    let tako_home = resolve_tako_home();
    let mesh_sessions = run_tako_mesh_async(&tako_home, "list", None, MESH_LIST_TIMEOUT, None::<fn(u32)>)
        .await
        .ok()
        .map(|v| normalize_mesh_sessions(&v))
        .unwrap_or_default();
    let rt = runtime_state();
    update_recent_cwds_from_sessions(&rt, &mesh_sessions).await;
    let default_ws = ensure_current_default_workspace_string().await;
    send_json_frame(
        &tx,
        build_hello_frame(&cfg, &device_id, &idx_path, mesh_sessions, default_ws.as_deref()),
    )
    .await;
}

fn read_existing_device_config_readonly(path: &Path) -> DeviceConfigFile {
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(parsed) = serde_json::from_str::<DeviceConfigFile>(&raw) {
            return parsed;
        }
    }
    DeviceConfigFile {
        device_id: String::new(),
        bindings: BTreeMap::new(),
        remote_enabled: false,
        require_confirm: true,
        sync_dirs: Vec::new(),
        keep_awake: true,
        remote_control_enabled: false,
        remote_control_require_confirm: true,
        remote_pin_key_hex: String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_remote_state_json(
    device_id: &str,
    hub_allowed: bool,
    bind_status: &str,
    online: bool,
    cfg: &DeviceConfigFile,
    syncing: bool,
    last_seen_at: Option<i64>,
    last_sync_at: Option<i64>,
    sync_sources: Value,
    active_tasks: &[RemoteTaskItem],
    mesh_sessions: Vec<Value>,
    last_error: Option<String>,
    remote_hub_url: &str,
    default_ws: Option<String>,
) -> Value {
    json!({
        "deviceId": device_id,
        "deviceName": current_device_name(),
        "platform": current_platform(),
        "switchVersion": env!("CARGO_PKG_VERSION"),
        "hubAllowed": hub_allowed,
        "hub_allowed": hub_allowed,
        "bindStatus": bind_status,
        "status": bind_status,
        "online": online,
        "remoteEnabled": cfg.remote_enabled,
        "requireConfirm": cfg.require_confirm,
        "syncing": syncing,
        "lastSeenAt": last_seen_at,
        "lastSyncAt": last_sync_at,
        "syncDirs": cfg.sync_dirs,
        "syncSources": sync_sources,
        "activeTasks": active_tasks,
        "meshSessions": mesh_sessions,
        "lastError": last_error,
        "baseUrl": remote_hub_url,
        "defaultWorkspace": default_ws,
        "vectorEngineSummary": Value::Null,
    })
}

fn is_hub_access_still_strictly_allowed(
    paths: &AppPaths,
    hub_url: &str,
    expected_key_id: Option<&str>,
) -> bool {
    let Some(expected_kid) = expected_key_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let disk_key = read_switch_auth(paths)
        .active_key_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if disk_key.as_deref() != Some(expected_kid) {
        return false;
    }
    let current_hub_url = read_switch_state(paths).normalized_remote_hub_url();
    if current_hub_url != hub_url.trim().trim_end_matches('/') {
        return false;
    }
    get_cached_remote_hub_access(hub_url, expected_kid) != Some(false)
}

async fn get_remote_state_for_paths(paths: &AppPaths, force_refresh: bool) -> Result<Value, String> {
    let cfg_path = device_config_path(paths);
    let auth = read_switch_auth(paths);
    let state = read_switch_state(paths);
    let remote_hub_url = state.normalized_remote_hub_url();

    let expected_conn_id = {
        let rt = runtime_state();
        let st = rt.lock().await;
        st.conn_id
    };

    let (hub_allowed, active_key_id) = match (
        auth.api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        auth.active_key_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    ) {
        (Some(api_key), Some(key_id)) => {
            let allowed = resolve_remote_hub_access(
                paths,
                &remote_hub_url,
                api_key,
                &key_id,
                force_refresh,
            )
            .await;
            (allowed, Some(key_id))
        }
        _ => (false, None),
    };

    if !hub_allowed {
        // 若此前存在活跃连接或审批轮询，白名单失效/登出时仅在账号与世代号匹配时静默停连且绝不写入红字错误。
        let has_active_bg = {
            let rt = runtime_state();
            let st = rt.lock().await;
            st.online || st.stop_tx.is_some() || st.approval_poll_stop_tx.is_some()
        };
        if has_active_bg {
            if let Some(ref kid) = active_key_id {
                disconnect_active_ws_if_matches(paths, kid, expected_conn_id, true).await;
            } else {
                disconnect_active_ws_if_logged_out(paths, expected_conn_id).await;
            }
        }
        let cfg = read_existing_device_config_readonly(&cfg_path);
        let (device_id, bind_status) = match active_key_id.as_deref() {
            Some(kid) => match cfg.binding_for_key(kid) {
                Some(b) => (b.device_id.clone(), b.status.clone()),
                None => (cfg.device_id.clone(), "unbound".to_string()),
            },
            None => (cfg.device_id.clone(), "unbound".to_string()),
        };
        return Ok(build_remote_state_json(
            &device_id,
            false,
            &bind_status,
            false,
            &cfg,
            false,
            None,
            None,
            json!([]),
            &[],
            Vec::new(),
            None,
            &remote_hub_url,
            None,
        ));
    }

    let mut cfg = load_or_init_device_config(&cfg_path);

    // 若已开启远程协同但既没有活跃 WS 也没有审批轮询（例如曾网络异常或停在 pending_approval），主动重试认领。
    if cfg.remote_enabled && active_key_id.is_some() {
        let should_retry_bind = {
            let rt = runtime_state();
            let st = rt.lock().await;
            let cur_status = st.binding_status.as_deref().or_else(|| {
                active_key_id
                    .as_deref()
                    .and_then(|kid| cfg.binding_for_key(kid))
                    .map(|b| b.status.as_str())
            });
            !st.online
                && st.stop_tx.is_none()
                && st.approval_poll_stop_tx.is_none()
                && !matches!(cur_status, Some("revoked") | Some("enterprise_not_supported"))
        };
        if should_retry_bind {
            let _ = ensure_ws_started_if_enabled(paths).await;
            cfg = load_or_init_device_config(&cfg_path);
        }
    }

    let (device_id, binding_from_disk, idx_path) = if let Some(ref kid) = active_key_id {
        let (did, created) = cfg.ensure_device_id_for_key(kid);
        if created {
            let _ = save_device_config(&cfg_path, &cfg);
        }
        let status = cfg.binding_for_key(kid).map(|b| b.status.clone());
        (did, status, sync_index_path(paths, kid))
    } else {
        (cfg.device_id.clone(), None, sync_index_path(paths, "default"))
    };

    let (online, syncing, last_seen_at, runtime_last_sync_at, runtime_status, last_error, active_tasks) = {
        let rt = runtime_state();
        let st = rt.lock().await;
        (
            st.online,
            st.syncing,
            st.last_seen_at,
            st.last_sync_at,
            st.binding_status.clone(),
            st.last_error.clone(),
            st.active_tasks
                .values()
                .map(|e| e.info.clone())
                .collect::<Vec<_>>(),
        )
    };

    let bind_status = runtime_status
        .or(binding_from_disk)
        .unwrap_or_else(|| "unbound".to_string());
    let disk_sync_at = load_sync_index(&idx_path).last_sync_at;
    let last_sync_at = runtime_last_sync_at.or(if disk_sync_at > 0 {
        Some(disk_sync_at)
    } else {
        None
    });

    // 返回前复核同账号、同 Hub URL 且缓存未被明确否决为 Some(false)；
    // 若发生切号、登出、换 Hub URL 或 403 gray_required 置 false，一律返回 hubAllowed: false；
    // 同账号自然 TTL 过期或并发强刷期间不误踢白名单用户。
    if !is_hub_access_still_strictly_allowed(paths, &remote_hub_url, active_key_id.as_deref()) {
        return Ok(build_remote_state_json(
            &device_id,
            false,
            &bind_status,
            false,
            &cfg,
            false,
            None,
            None,
            json!([]),
            &[],
            Vec::new(),
            None,
            &remote_hub_url,
            None,
        ));
    }

    let (mesh_sessions, default_ws) = if paths.is_test {
        (Vec::new(), None)
    } else {
        let tako_home = resolve_tako_home();
        let sessions =
            run_tako_mesh_async(&tako_home, "list", None, MESH_LIST_TIMEOUT, None::<fn(u32)>)
                .await
                .ok()
                .map(|v| normalize_mesh_sessions(&v))
                .unwrap_or_default();
        let ws = ensure_current_default_workspace_string().await;
        (sessions, ws)
    };

    if !is_hub_access_still_strictly_allowed(paths, &remote_hub_url, active_key_id.as_deref()) {
        return Ok(build_remote_state_json(
            &device_id,
            false,
            &bind_status,
            false,
            &cfg,
            false,
            None,
            None,
            json!([]),
            &[],
            Vec::new(),
            None,
            &remote_hub_url,
            None,
        ));
    }

    Ok(build_remote_state_json(
        &device_id,
        true,
        &bind_status,
        online,
        &cfg,
        syncing,
        last_seen_at,
        last_sync_at,
        build_sync_sources_json(&cfg, &idx_path),
        &active_tasks,
        mesh_sessions,
        last_error,
        &remote_hub_url,
        default_ws,
    ))
}

#[tauri::command]
pub async fn get_remote_state() -> Result<Value, String> {
    let paths = AppPaths::detect()?;
    get_remote_state_for_paths(&paths, false).await
}

#[tauri::command]
pub async fn refresh_remote_access() -> Result<Value, String> {
    let paths = AppPaths::detect()?;
    get_remote_state_for_paths(&paths, true).await
}

async fn require_remote_hub_access_for_paths(paths: &AppPaths) -> Result<(), String> {
    let auth = read_switch_auth(paths);
    let state = read_switch_state(paths);
    let hub_url = state.normalized_remote_hub_url();
    let api_key = auth
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "请先登录 Tako 账号".to_string())?;
    let key_id = auth
        .active_key_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "请先登录 Tako 账号".to_string())?;

    let expected_conn_id = {
        let rt = runtime_state();
        let st = rt.lock().await;
        st.conn_id
    };

    if !resolve_remote_hub_access(paths, &hub_url, api_key, key_id, false).await {
        disconnect_active_ws_if_matches(paths, key_id, expected_conn_id, true).await;
        return Err("手机远程协同当前仅对已授权账号开放".to_string());
    }
    Ok(())
}

async fn set_remote_prefs_for_paths(
    paths: &AppPaths,
    remote_enabled: Option<bool>,
    require_confirm: Option<bool>,
) -> Result<Value, String> {
    require_remote_hub_access_for_paths(paths).await?;
    let cfg_path = device_config_path(paths);
    let mut cfg = load_or_init_device_config(&cfg_path);
    if let Some(en) = remote_enabled {
        cfg.remote_enabled = en;
        // 用户显式重新开启开关时，若当前账号已 revoked 则轮换全新 device_id 以免 W3 永久拒绝
        if en {
            if let Some(key_id) = read_switch_auth(paths).active_key_id {
                if cfg.rotate_if_revoked(&key_id).is_some() {
                    let mut st = runtime_state().lock_owned().await;
                    st.binding_status = None;
                    st.last_error = None;
                }
            }
        }
    }
    if let Some(rc) = require_confirm {
        cfg.require_confirm = rc;
    }
    save_device_config(&cfg_path, &cfg)?;
    let _ = ensure_ws_started_if_enabled(paths).await;
    send_hello_if_online(paths).await;
    get_remote_state_for_paths(paths, false).await
}

#[tauri::command]
pub async fn set_remote_prefs(
    remote_enabled: Option<bool>,
    require_confirm: Option<bool>,
) -> Result<Value, String> {
    let paths = AppPaths::detect()?;
    set_remote_prefs_for_paths(&paths, remote_enabled, require_confirm).await
}

#[tauri::command]
pub async fn cancel_remote_task(task_id: String) -> Result<Value, String> {
    let rt = runtime_state();
    let _ = cancel_task_internal(&task_id, None, rt).await;
    get_remote_state().await
}

async fn add_sync_dir_for_paths(paths: &AppPaths, folder: PathBuf) -> Result<Value, String> {
    require_remote_hub_access_for_paths(paths).await?;
    let canonical = fs::canonicalize(&folder).unwrap_or(folder);
    let dir_str = canonical.to_string_lossy().into_owned();

    let cfg_path = device_config_path(paths);
    let mut cfg = load_or_init_device_config(&cfg_path);
    if !cfg.sync_dirs.contains(&dir_str) {
        cfg.sync_dirs.push(dir_str);
        save_device_config(&cfg_path, &cfg)?;
        rebuild_sync_watcher_and_timer(paths).await;
        let paths_sync = paths.clone();
        tokio::spawn(async move {
            let _ = run_local_sync_internal(&paths_sync).await;
        });
    }
    get_remote_state_for_paths(paths, false).await
}

#[tauri::command]
pub async fn pick_and_add_sync_dir() -> Result<Value, String> {
    let paths = AppPaths::detect()?;
    require_remote_hub_access_for_paths(&paths).await?;
    let picked = tokio::task::spawn_blocking(|| rfd::FileDialog::new().pick_folder())
        .await
        .map_err(|e| format!("打开目录选择框失败: {e}"))?;
    let Some(folder) = picked else {
        return get_remote_state_for_paths(&paths, false).await;
    };
    add_sync_dir_for_paths(&paths, folder).await
}

async fn remove_sync_dir_for_paths(paths: &AppPaths, path: String) -> Result<Value, String> {
    require_remote_hub_access_for_paths(paths).await?;
    let cfg_path = device_config_path(paths);
    let mut cfg = load_or_init_device_config(&cfg_path);
    let target = path.trim();
    let before = cfg.sync_dirs.len();
    cfg.sync_dirs.retain(|d| d != target);
    if cfg.sync_dirs.len() != before {
        save_device_config(&cfg_path, &cfg)?;
        rebuild_sync_watcher_and_timer(paths).await;
        // 立即触发同步以向云端上报被移除目录下的 deleted_local_refs
        let _ = run_local_sync_internal(paths).await;
    }
    get_remote_state_for_paths(paths, false).await
}

#[tauri::command]
pub async fn remove_sync_dir(path: String) -> Result<Value, String> {
    let paths = AppPaths::detect()?;
    remove_sync_dir_for_paths(&paths, path).await
}

#[tauri::command]
pub async fn trigger_local_sync() -> Result<Value, String> {
    let paths = AppPaths::detect()?;
    run_local_sync_internal(&paths).await?;
    get_remote_state().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::tungstenite::http::Response;
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;

    #[test]
    fn device_config_isolates_device_id_and_secret_per_key_id() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("device.json");
        let mut cfg = load_or_init_device_config(&path);
        assert!(Uuid::parse_str(&cfg.device_id).is_ok());

        let (id_a, new_a) = cfg.ensure_device_id_for_key("key-account-a");
        let (id_b, new_b) = cfg.ensure_device_id_for_key("key-account-b");
        assert!(new_a && new_b);
        assert_ne!(id_a, id_b);
        assert!(Uuid::parse_str(&id_a).is_ok());
        assert!(Uuid::parse_str(&id_b).is_ok());

        cfg.set_binding(
            "key-account-a",
            DeviceBinding {
                device_id: id_a.clone(),
                device_secret: "secret-a".to_string(),
                ws_url: "wss://a.example/ws".to_string(),
                status: "active".to_string(),
            },
        );
        cfg.set_binding(
            "key-account-b",
            DeviceBinding {
                device_id: id_b.clone(),
                device_secret: "secret-b".to_string(),
                ws_url: "wss://b.example/ws".to_string(),
                status: "active".to_string(),
            },
        );
        save_device_config(&path, &cfg).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let loaded = load_or_init_device_config(&path);
        assert_eq!(loaded.binding_for_key("key-account-a").unwrap().device_id, id_a);
        assert_eq!(loaded.binding_for_key("key-account-b").unwrap().device_id, id_b);
        assert_eq!(
            loaded.binding_for_key("key-account-a").unwrap().device_secret,
            "secret-a"
        );
        assert_eq!(
            loaded.binding_for_key("key-account-b").unwrap().device_secret,
            "secret-b"
        );
        assert!(loaded.binding_for_key("key-account-c").is_none());

        // 验证同步索引路径按 key_id 隔离
        let app_paths = AppPaths::for_test(tmp.path());
        assert_ne!(
            sync_index_path(&app_paths, "key-account-a"),
            sync_index_path(&app_paths, "key-account-b")
        );
    }

    #[test]
    fn rollover_and_revoked_close_frames_and_auth_http_errors() {
        let rollover_frame = CloseFrame {
            code: CloseCode::Away,
            reason: ROLLOVER_CLOSE_REASON.into(),
        };
        assert!(is_rollover_close_frame(Some(&rollover_frame)));
        assert!(!is_revoked_close_frame(Some(&rollover_frame)));

        let revoked_frame = CloseFrame {
            code: CloseCode::Policy,
            reason: "revoked".into(),
        };
        assert!(is_revoked_close_frame(Some(&revoked_frame)));
        assert!(!is_rollover_close_frame(Some(&revoked_frame)));

        let err_401 = WsError::Http(Response::builder().status(401).body(None).unwrap());
        let err_403 = WsError::Http(Response::builder().status(403).body(None).unwrap());
        let err_502 = WsError::Http(Response::builder().status(502).body(None).unwrap());
        assert!(is_auth_rejected_ws_error(&err_401));
        assert!(is_auth_rejected_ws_error(&err_403));
        assert!(!is_auth_rejected_ws_error(&err_502));

        for _ in 0..20 {
            let d = compute_reconnect_delay(true, 5);
            assert!(d >= Duration::from_millis(300) && d <= Duration::from_millis(1200));
        }

        let normal = compute_reconnect_delay(false, 2);
        assert!(normal >= Duration::from_millis(4000) && normal <= Duration::from_millis(4500));
    }

    #[test]
    fn normalize_mesh_sessions_converts_camel_case_and_aliases() {
        let raw = json!({
            "ok": true,
            "sessions": [
                {
                    "sessionId": "agy:111",
                    "client": "antigravity",
                    "status": "running",
                    "preview": "Fix auth bug",
                    "cwd": "/Users/dev/app"
                },
                {
                    "sessionId": "claude:222",
                    "client": "claude-code",
                    "status": "idle_online",
                    "title": "Refactor UI"
                },
                {
                    "sessionId": "codex:333",
                    "client": "codex",
                    "status": "unknown_state"
                }
            ]
        });

        let norm = normalize_mesh_sessions(&raw);
        assert_eq!(norm.len(), 3);
        assert_eq!(norm[0]["session_id"], "agy:111");
        assert_eq!(norm[0]["client"], "agy");
        assert_eq!(norm[0]["title"], "Fix auth bug");
        assert_eq!(norm[0]["cwd"], "/Users/dev/app");
        assert_eq!(norm[1]["session_id"], "claude:222");
        assert_eq!(norm[1]["client"], "claude");
        assert_eq!(norm[1]["title"], "Refactor UI");
        assert_eq!(norm[2]["session_id"], "codex:333");
        assert_eq!(norm[2]["status"], "offline_resumable");
        assert_eq!(norm[2]["title"], "codex:333");
    }

    #[test]
    fn format_mesh_task_summary_handles_read_list_and_queued_chat() {
        let read_val = json!({
            "ok": true,
            "turns": [
                { "role": "user", "text": "hello" },
                { "role": "assistant", "text": "world" }
            ]
        });
        let read_sum = format_mesh_task_summary("read", &read_val);
        assert!(read_sum.contains("[user] hello"));
        assert!(read_sum.contains("[assistant] world"));

        let list_val = json!({
            "ok": true,
            "sessions": [
                { "sessionId": "claude:1", "client": "claude-code", "status": "idle_online", "title": "Demo" }
            ]
        });
        let list_sum = format_mesh_task_summary("list", &list_val);
        assert!(list_sum.contains("共 1 个会话"));
        assert!(list_sum.contains("claude:1"));

        let queued_val = json!({ "ok": true, "queued": true });
        assert!(format_mesh_task_summary("chat", &queued_val).contains("邮箱"));
    }

    #[tokio::test]
    async fn mark_revoked_clears_secret_and_stops_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("device.json");
        let mut cfg = DeviceConfigFile::new_default();
        cfg.set_binding(
            "k1",
            DeviceBinding {
                device_id: Uuid::new_v4().to_string(),
                device_secret: "super-secret".to_string(),
                ws_url: "wss://example/ws".to_string(),
                status: "active".to_string(),
            },
        );
        save_device_config(&cfg_path, &cfg).unwrap();

        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 7,
            online: true,
            binding_status: Some("active".to_string()),
            ..Default::default()
        }));

        mark_binding_revoked_and_stop(7, "k1", &cfg_path, &rt).await;
        let reloaded = load_or_init_device_config(&cfg_path);
        assert!(!reloaded.remote_enabled);
        let b = reloaded.binding_for_key("k1").unwrap();
        assert_eq!(b.status, "revoked");
        assert!(b.device_secret.is_empty());
        let st = rt.lock().await;
        assert!(!st.online);
        assert_eq!(st.binding_status.as_deref(), Some("revoked"));
    }

    #[test]
    fn rotate_if_revoked_assigns_new_uuid_and_leaves_non_revoked_intact() {
        let mut cfg = DeviceConfigFile::new_default();
        let old_id = Uuid::new_v4().to_string();
        cfg.set_binding(
            "revoked-key",
            DeviceBinding {
                device_id: old_id.clone(),
                device_secret: String::new(),
                ws_url: String::new(),
                status: "revoked".to_string(),
            },
        );
        let active_id = Uuid::new_v4().to_string();
        cfg.set_binding(
            "active-key",
            DeviceBinding {
                device_id: active_id.clone(),
                device_secret: "sec".to_string(),
                ws_url: "wss://example/ws".to_string(),
                status: "active".to_string(),
            },
        );

        assert!(cfg.rotate_if_revoked("active-key").is_none());
        assert_eq!(
            cfg.binding_for_key("active-key").unwrap().device_id,
            active_id
        );

        let rotated = cfg.rotate_if_revoked("revoked-key").unwrap();
        assert_ne!(rotated, old_id);
        assert!(Uuid::parse_str(&rotated).is_ok());
        let b = cfg.binding_for_key("revoked-key").unwrap();
        assert_eq!(b.device_id, rotated);
        assert_eq!(b.status, "unbound");
        assert!(b.device_secret.is_empty());
    }

    #[tokio::test]
    async fn send_json_via_runtime_delivers_after_rollover_channel_swap() {
        let (old_tx, old_rx) = mpsc::channel::<Message>(4);
        drop(old_rx); // 模拟旧 WSS 连接刚因 1001 server_rollover 关闭
        let (new_tx, mut new_rx) = mpsc::channel::<Message>(4);

        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 10,
            outbound_tx: Some(old_tx),
            ..Default::default()
        }));

        let rt_swap = rt.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(320)).await;
            rt_swap.lock().await.outbound_tx = Some(new_tx);
        });

        let delivered = send_json_via_runtime(
            &rt,
            10,
            json!({ "type": "task.finished", "task_id": "t-rollover", "status": "done" }),
        )
        .await;
        assert!(delivered);
        let msg = new_rx.recv().await.expect("expected frame on new channel");
        match msg {
            Message::Text(s) => {
                assert!(s.contains("t-rollover"));
                assert!(s.contains("task.finished"));
            }
            _ => panic!("expected text frame"),
        }
    }

    #[test]
    fn normalize_mesh_read_result_handles_real_cli_camel_case_and_limit() {
        let raw = json!({
            "ok": true,
            "sessionId": "agy:dadbd7bc-9233-44ca-83ec-0753bbc57520",
            "title": "HQ 仓库深度分析与评价",
            "cwd": "/Users/dev/surgeonfish",
            "nextTurn": 4,
            "hasMore": true,
            "turns": [
                {
                    "turn": 0,
                    "role": "user",
                    "text": "分析一下仓库结构",
                    "timestamp": 1797852235000i64
                },
                {
                    "turn": 1,
                    "role": "reasoning",
                    "text": "Exploring workspace layout...",
                    "timestamp": 1797852236000i64
                },
                {
                    "turn": 2,
                    "role": "assistant",
                    "text": "已定位主仓库目录。",
                    "code": "ls -la",
                    "timestamp": 1797852237000i64
                },
                {
                    "turn": 3,
                    "role": "model",
                    "content": [{"type": "text", "text": "补充结论"}],
                    "ts": 1797852238000i64
                }
            ]
        });

        let norm = normalize_mesh_read_result(&raw, "fallback:id", 0, 30);
        assert_eq!(norm["session_id"], "agy:dadbd7bc-9233-44ca-83ec-0753bbc57520");
        assert_eq!(norm["next_turn"], 4);
        assert_eq!(norm["status"], "");
        let turns = norm["turns"].as_array().unwrap();
        assert_eq!(turns.len(), 4);
        assert_eq!(turns[0], json!({"turn": 0, "role": "user", "text": "分析一下仓库结构", "code": "", "ts": 1797852235000i64}));
        assert_eq!(turns[1], json!({"turn": 1, "role": "reasoning", "text": "Exploring workspace layout...", "code": "", "ts": 1797852236000i64}));
        assert_eq!(turns[2], json!({"turn": 2, "role": "assistant", "text": "已定位主仓库目录。", "code": "ls -la", "ts": 1797852237000i64}));
        assert_eq!(turns[3], json!({"turn": 3, "role": "assistant", "text": "补充结论", "code": "", "ts": 1797852238000i64}));

        // 验证 limit 截断时 next_turn 按实际截断后的最后一条 turn + 1 重算
        let limited = normalize_mesh_read_result(&raw, "fallback:id", 0, 2);
        assert_eq!(limited["turns"].as_array().unwrap().len(), 2);
        assert_eq!(limited["next_turn"], 2);

        // 验证缺省字段回退（session_id / status / turn / ts / next_turn）与秒级/负数 ts 归一化 + next_turn >= since_turn
        let minimal = json!({
            "ok": true,
            "status": "idle_online",
            "nextTurn": 2,
            "turns": [
                {"role": "human", "content": "ping", "timestamp": 1700000001i64},
                {"role": "assistant", "content": "pong", "timestamp": -500i64}
            ]
        });
        let norm_min = normalize_mesh_read_result(&minimal, "claude:abc", 5, 10);
        assert_eq!(norm_min["session_id"], "claude:abc");
        assert_eq!(norm_min["status"], "idle_online");
        assert_eq!(norm_min["next_turn"], 5);
        assert_eq!(
            norm_min["turns"][0],
            json!({"turn": 5, "role": "user", "text": "ping", "code": "", "ts": 1700000001000i64})
        );
        assert_eq!(
            norm_min["turns"][1],
            json!({"turn": 6, "role": "assistant", "text": "pong", "code": "", "ts": 0})
        );

        // 验证 has_more / has_older / cursor_reset 透传，且 cursor_reset=true 时允许 next_turn 回落至 < since_turn
        let reset_raw = json!({
            "ok": true,
            "sessionId": "agy:compacted-1",
            "status": "idle_online",
            "hasOlder": true,
            "hasMore": false,
            "cursorReset": true,
            "nextTurn": 12,
            "turns": [
                {"turn": 10, "role": "user", "text": "fresh", "timestamp": 1700000010000i64},
                {"turn": 11, "role": "assistant", "text": "done", "timestamp": 1700000011000i64}
            ]
        });
        let norm_reset = normalize_mesh_read_result(&reset_raw, "agy:compacted-1", 500, 30);
        assert_eq!(norm_reset["has_older"], true);
        assert_eq!(norm_reset["cursor_reset"], true);
        assert!(norm_reset.get("has_more").is_none());
        assert_eq!(norm_reset["next_turn"], 12);
    }

    #[tokio::test]
    async fn handle_rpc_request_rejects_unknown_method_and_missing_session_id() {
        let (tx, mut rx) = mpsc::channel::<Message>(8);
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 11,
            outbound_tx: Some(tx.clone()),
            ..Default::default()
        }));

        // 1. 未知 method
        handle_rpc_request(
            json!({
                "type": "rpc.request",
                "req_id": "rpc_unknown_1",
                "method": "mesh.delete",
                "params": {}
            }),
            11,
            tx.clone(),
            rt.clone(),
        )
        .await;
        let msg1 = rx.recv().await.expect("expected rpc.response for unknown method");
        let parsed1: Value = match msg1 {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            other => panic!("unexpected ws frame: {other:?}"),
        };
        assert_eq!(parsed1["type"], "rpc.response");
        assert_eq!(parsed1["req_id"], "rpc_unknown_1");
        assert_eq!(parsed1["ok"], false);
        assert!(parsed1["error"].as_str().unwrap().contains("unsupported rpc method"));

        // 2. mesh.read 缺失/空白 session_id
        handle_rpc_request(
            json!({
                "type": "rpc.request",
                "req_id": "rpc_missing_sid",
                "method": "mesh.read",
                "params": {"session_id": "   ", "since_turn": 0, "limit": 30}
            }),
            11,
            tx.clone(),
            rt.clone(),
        )
        .await;
        let msg2 = rx.recv().await.expect("expected rpc.response for missing session_id");
        let parsed2: Value = match msg2 {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            other => panic!("unexpected ws frame: {other:?}"),
        };
        assert_eq!(parsed2["type"], "rpc.response");
        assert_eq!(parsed2["req_id"], "rpc_missing_sid");
        assert_eq!(parsed2["ok"], false);
        assert!(parsed2["error"].as_str().unwrap().contains("session_id"));

        // 3. 缺失 req_id 时静默忽略，不发脏帧
        handle_rpc_request(
            json!({
                "type": "rpc.request",
                "method": "mesh.list"
            }),
            11,
            tx,
            rt,
        )
        .await;
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn handle_rpc_request_mesh_list_and_read_success_and_error_paths() {
        let (tx, mut rx) = mpsc::channel::<Message>(8);
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 21,
            outbound_tx: Some(tx.clone()),
            ..Default::default()
        }));

        // 1. mesh.list 正常返回
        handle_rpc_request_with_runner(
            json!({"type": "rpc.request", "req_id": "rpc_list_ok", "method": "mesh.list"}),
            21,
            tx.clone(),
            rt.clone(),
            |subcmd, payload, timeout| async move {
                assert_eq!(subcmd, "list");
                assert!(payload.is_none());
                assert_eq!(timeout, MESH_LIST_TIMEOUT);
                Ok(json!({
                    "ok": true,
                    "sessions": [{
                        "sessionId": "agy:s1",
                        "client": "antigravity",
                        "status": "idle_online",
                        "title": "Test Session",
                        "cwd": "/tmp/demo"
                    }]
                }))
            },
        )
        .await;
        let list_resp: Value = match rx.recv().await.unwrap() {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        assert_eq!(list_resp["type"], "rpc.response");
        assert_eq!(list_resp["req_id"], "rpc_list_ok");
        assert_eq!(list_resp["ok"], true);
        assert_eq!(list_resp["data"]["sessions"][0]["session_id"], "agy:s1");
        assert_eq!(list_resp["data"]["sessions"][0]["client"], "agy");

        // 2. mesh.read 正常返回 + limit 上限 100 clamp + 10s 超时余量
        handle_rpc_request_with_runner(
            json!({
                "type": "rpc.request",
                "req_id": "rpc_read_ok",
                "method": "mesh.read",
                "params": {"session_id": "agy:s1", "since_turn": 2, "limit": 999}
            }),
            21,
            tx.clone(),
            rt.clone(),
            |subcmd, payload, timeout| async move {
                assert_eq!(subcmd, "read");
                assert_eq!(timeout, Duration::from_secs(10));
                assert_eq!(timeout, MESH_READ_TIMEOUT);
                let p = payload.expect("expected stdin payload");
                assert_eq!(p["session_id"], "agy:s1");
                assert_eq!(p["since_turn"], 2);
                assert_eq!(p["limit"], 100);
                Ok(json!({
                    "ok": true,
                    "sessionId": "agy:s1",
                    "nextTurn": 4,
                    "status": "running",
                    "turns": [
                        {"turn": 2, "role": "user", "text": "hello", "timestamp": 1700000001000i64},
                        {"turn": 3, "role": "assistant", "text": "hi", "timestamp": 1700000002000i64}
                    ]
                }))
            },
        )
        .await;
        let read_resp: Value = match rx.recv().await.unwrap() {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        assert_eq!(read_resp["type"], "rpc.response");
        assert_eq!(read_resp["req_id"], "rpc_read_ok");
        assert_eq!(read_resp["ok"], true);
        assert_eq!(read_resp["data"]["session_id"], "agy:s1");
        assert_eq!(read_resp["data"]["next_turn"], 4);
        assert_eq!(read_resp["data"]["status"], "running");
        assert_eq!(read_resp["data"]["turns"][0]["ts"], 1700000001000i64);
        assert_eq!(read_resp["data"]["turns"][0]["code"], "");

        // 3. mesh.read limit=0 时回落默认 30（兼容 Go 零值序列化）
        handle_rpc_request_with_runner(
            json!({
                "type": "rpc.request",
                "req_id": "rpc_read_zero_limit",
                "method": "mesh.read",
                "params": {"session_id": "agy:s1", "since_turn": 0, "limit": 0}
            }),
            21,
            tx.clone(),
            rt.clone(),
            |subcmd, payload, _| async move {
                assert_eq!(subcmd, "read");
                assert_eq!(payload.unwrap()["limit"], DEFAULT_MESH_READ_LIMIT);
                Ok(json!({"ok": true, "sessionId": "agy:s1", "nextTurn": 0, "turns": []}))
            },
        )
        .await;
        let zero_limit_resp: Value = match rx.recv().await.unwrap() {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        assert_eq!(zero_limit_resp["req_id"], "rpc_read_zero_limit");
        assert_eq!(zero_limit_resp["ok"], true);

        // 4. mesh.read CLI 业务错误 (ok: false)
        handle_rpc_request_with_runner(
            json!({
                "type": "rpc.request",
                "req_id": "rpc_read_not_found",
                "method": "mesh.read",
                "params": {"session_id": "agy:missing"}
            }),
            21,
            tx.clone(),
            rt.clone(),
            |_, _, _| async move {
                Ok(json!({
                    "ok": false,
                    "sessionId": "agy:missing",
                    "turns": [],
                    "error": "Session 'agy:missing' not found."
                }))
            },
        )
        .await;
        let not_found_resp: Value = match rx.recv().await.unwrap() {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        assert_eq!(not_found_resp["req_id"], "rpc_read_not_found");
        assert_eq!(not_found_resp["ok"], false);
        assert!(not_found_resp["error"].as_str().unwrap().contains("not found"));

        // 5. mesh.read 超时/执行器失败
        handle_rpc_request_with_runner(
            json!({
                "type": "rpc.request",
                "req_id": "rpc_read_timeout",
                "method": "mesh.read",
                "params": {"session_id": "agy:slow"}
            }),
            21,
            tx,
            rt,
            |_, _, _| async move { Err("执行 tako mesh read 超时（10 秒）".to_string()) },
        )
        .await;
        let timeout_resp: Value = match rx.recv().await.unwrap() {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        assert_eq!(timeout_resp["req_id"], "rpc_read_timeout");
        assert_eq!(timeout_resp["ok"], false);
        assert!(timeout_resp["error"].as_str().unwrap().contains("超时"));
    }

    #[tokio::test]
    async fn handle_rpc_request_enforces_concurrency_limit_and_conn_isolation() {
        let (old_tx, mut old_rx) = mpsc::channel::<Message>(8);
        let (new_tx, mut new_rx) = mpsc::channel::<Message>(8);
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 31,
            outbound_tx: Some(old_tx.clone()),
            ..Default::default()
        }));

        // 1. 占满 MAX_CONCURRENT_RPC (4) 并发槽后，第 5 个请求立即被限流拒绝
        let sem = rt.lock().await.rpc_semaphore.clone();
        let mut held_permits = Vec::new();
        for _ in 0..MAX_CONCURRENT_RPC {
            held_permits.push(sem.clone().try_acquire_owned().unwrap());
        }

        handle_rpc_request_with_runner(
            json!({"type": "rpc.request", "req_id": "rpc_over_limit", "method": "mesh.list"}),
            31,
            old_tx.clone(),
            rt.clone(),
            |_, _, _| async move { panic!("runner must not be called when rate-limited") },
        )
        .await;
        let throttled: Value = match old_rx.recv().await.unwrap() {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        assert_eq!(throttled["type"], "rpc.response");
        assert_eq!(throttled["req_id"], "rpc_over_limit");
        assert_eq!(throttled["ok"], false);
        assert_eq!(throttled["error"], "too many concurrent rpc requests");

        // 释放全部 permits 后恢复可用
        drop(held_permits);

        // 2. 执行期间切号/断连（conn_id 递增且 outbound_tx 切换到 new_tx），旧连接响应必须丢弃，绝不跨连接泄漏
        let rt_for_runner = rt.clone();
        let new_tx_for_runner = new_tx.clone();
        handle_rpc_request_with_runner(
            json!({"type": "rpc.request", "req_id": "rpc_stale_conn", "method": "mesh.list"}),
            31,
            old_tx.clone(),
            rt.clone(),
            move |_, _, _| async move {
                let mut st = rt_for_runner.lock().await;
                st.conn_id = 32;
                st.outbound_tx = Some(new_tx_for_runner);
                Ok(json!({"ok": true, "sessions": []}))
            },
        )
        .await;
        assert!(old_rx.try_recv().is_err(), "stale conn must not receive response");
        assert!(new_rx.try_recv().is_err(), "new conn must never receive previous account's rpc response");

        // 3. 验证 RpcPgidGuard 登记并在 drop 后自动清理
        let rpc_pgids = rt.lock().await.rpc_pgids.clone();
        {
            let _guard = RpcPgidGuard {
                pgids: rpc_pgids.clone(),
                key: "rpc:32:test".to_string(),
            };
            rpc_pgids.lock().unwrap().insert("rpc:32:test".to_string(), 99999);
            assert_eq!(rpc_pgids.lock().unwrap().len(), 1);
        }
        assert!(rpc_pgids.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn bind_if_needed_rebinds_when_cached_ws_url_origin_differs() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // 校验 is_same_hub_origin 同域路径前缀、默认端口 / scheme / 域名防脑裂边界
        assert!(is_same_hub_origin(
            "wss://tako.shiroha.tech/hub/api/desktop/device/ws",
            "https://tako.shiroha.tech/hub"
        ));
        assert!(is_same_hub_origin(
            "wss://TAKO.shiroha.tech:443/hub/api/desktop/device/ws",
            "https://tako.shiroha.tech/hub/"
        ));
        assert!(is_same_hub_origin(
            "ws://127.0.0.1:80/api/desktop/device/ws",
            "http://127.0.0.1"
        ));
        // 同域旧单体缓存必须拒绝，触发自动重绑
        assert!(!is_same_hub_origin(
            "wss://tako.shiroha.tech/api/desktop/device/ws",
            "https://tako.shiroha.tech/hub"
        ));
        // 旧子域缓存必须拒绝，触发自动重绑
        assert!(!is_same_hub_origin(
            "wss://hub.tako.shiroha.tech/api/desktop/device/ws",
            "https://tako.shiroha.tech/hub"
        ));
        // 相似前缀 (/hub2 vs /hub) 与无前缀 vs 有前缀必须拒绝
        assert!(!is_same_hub_origin(
            "wss://tako.shiroha.tech/hub2/api/desktop/device/ws",
            "https://tako.shiroha.tech/hub"
        ));
        assert!(!is_same_hub_origin(
            "ws://127.0.0.1:8788/hub/api/desktop/device/ws",
            "http://127.0.0.1:8788"
        ));
        assert!(!is_same_hub_origin(
            "ws://127.0.0.1:8788/api/desktop/device/ws",
            "http://127.0.0.1:8789"
        ));
        assert!(!is_same_hub_origin(
            "ws://tako.shiroha.tech/hub/api/desktop/device/ws",
            "https://tako.shiroha.tech/hub"
        ));

        // 起本地一次性 mock Hub（带 /hub 前缀），验证旧缓存路径不匹配时自动重绑新 Hub 并覆写 device.json，同源同前缀时命中缓存
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let new_base_url = format!("http://127.0.0.1:{}/hub", addr.port());
        let new_ws_url = format!("ws://127.0.0.1:{}/hub/api/desktop/device/ws", addr.port());
        let hit_count = Arc::new(AtomicUsize::new(0));
        let hit_count_srv = hit_count.clone();
        let ws_url_srv = new_ws_url.clone();

        let server = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                hit_count_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_text = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    req_text.starts_with("POST /hub/api/desktop/devices/bind "),
                    "unexpected bind request line: {req_text}"
                );
                let body = json!({
                    "success": true,
                    "data": {
                        "device_id": "11111111-1111-4111-8111-111111111111",
                        "device_secret": "new-hub-secret",
                        "ws_url": ws_url_srv,
                    }
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("device.json");
        let mut cfg = DeviceConfigFile::new_default();
        // 模拟同域旧单体路径缓存（缺少 /hub 前缀）
        cfg.set_binding(
            "k-migrate",
            DeviceBinding {
                device_id: "11111111-1111-4111-8111-111111111111".to_string(),
                device_secret: "legacy-secret".to_string(),
                ws_url: format!("ws://127.0.0.1:{}/api/desktop/device/ws", addr.port()),
                status: "active".to_string(),
            },
        );
        save_device_config(&cfg_path, &cfg).unwrap();

        let client = Client::builder().no_proxy().build().unwrap();

        // 第 1 次：同域旧单体 ws_url 缺少 /hub 前缀 -> 忽略缓存向 /hub 重绑并覆写 device.json
        let out1 = bind_if_needed(&client, &new_base_url, "sk-test", "k-migrate", &cfg_path)
            .await
            .expect("rebind should succeed");
        match out1 {
            BindOutcome::Active(b) => {
                assert_eq!(b.device_secret, "new-hub-secret");
                assert_eq!(b.ws_url, new_ws_url);
            }
            other => panic!("expected Active binding, got {other:?}"),
        }
        assert_eq!(hit_count.load(Ordering::SeqCst), 1);

        let reloaded = load_or_init_device_config(&cfg_path);
        assert_eq!(
            reloaded.binding_for_key("k-migrate").unwrap().ws_url,
            new_ws_url
        );

        // 第 2 次：缓存 ws_url 已与新 Hub 同源同前缀 -> 直接命中缓存，不再发 HTTP 请求
        let out2 = bind_if_needed(&client, &new_base_url, "sk-test", "k-migrate", &cfg_path)
            .await
            .expect("cached bind should succeed");
        match out2 {
            BindOutcome::Active(b) => {
                assert_eq!(b.device_secret, "new-hub-secret");
                assert_eq!(b.ws_url, new_ws_url);
            }
            other => panic!("expected cached Active binding, got {other:?}"),
        }
        assert_eq!(hit_count.load(Ordering::SeqCst), 1);
        let _ = server.await;

        // 校验本地同步 / watcher 使用的同源绑定判定同样拒绝旧单体与旧子域凭据
        let active_hub_binding = reloaded.binding_for_key("k-migrate").unwrap();
        assert!(is_active_binding_for_hub(active_hub_binding, &new_base_url));
        assert!(!is_active_binding_for_hub(
            active_hub_binding,
            "https://tako.shiroha.tech/hub"
        ));
        let legacy_monolith_binding = DeviceBinding {
            device_id: "11111111-1111-4111-8111-111111111111".to_string(),
            device_secret: "legacy-secret".to_string(),
            ws_url: "wss://tako.shiroha.tech/api/desktop/device/ws".to_string(),
            status: "active".to_string(),
        };
        assert!(!is_active_binding_for_hub(
            &legacy_monolith_binding,
            "https://tako.shiroha.tech/hub"
        ));
    }

    #[test]
    fn normalized_remote_hub_url_respects_env_state_and_default() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut state = crate::config::SwitchState::default_for(&paths);
        state.base_url = "https://tako.shiroha.tech".to_string();

        // 默认指向同域路径前缀 https://tako.shiroha.tech/hub，与 API base_url 解耦
        assert_eq!(
            state.normalized_remote_hub_url_with_env(None),
            crate::config::DEFAULT_TAKO_HUB_URL
        );
        assert_eq!(
            state.normalized_remote_hub_url_with_env(None),
            "https://tako.shiroha.tech/hub"
        );
        assert_eq!(state.normalized_base_url(), "https://tako.shiroha.tech");

        // state.remote_hub_url 优先于默认值，保留路径前缀并去除空白与尾斜杠
        state.remote_hub_url = Some("  https://tako.shiroha.tech/hub-staging/// ".to_string());
        assert_eq!(
            state.normalized_remote_hub_url_with_env(None),
            "https://tako.shiroha.tech/hub-staging"
        );
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("   ")),
            "https://tako.shiroha.tech/hub-staging"
        );

        // TAKO_HUB_URL 环境变量优先级最高，保留子路径前缀
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some(" http://127.0.0.1:8788/hub/// ")),
            "http://127.0.0.1:8788/hub"
        );

        // 非法 scheme、query、fragment、userinfo 或空主机名自动回退（绝不返回非法 URL）
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("ftp://bad.example/hub")),
            "https://tako.shiroha.tech/hub-staging"
        );
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("tako.no-scheme.example/hub")),
            "https://tako.shiroha.tech/hub-staging"
        );
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("https://tako.shiroha.tech/hub?foo=1")),
            "https://tako.shiroha.tech/hub-staging"
        );
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("https://tako.shiroha.tech/hub#top")),
            "https://tako.shiroha.tech/hub-staging"
        );
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("https://user:pass@tako.shiroha.tech/hub")),
            "https://tako.shiroha.tech/hub-staging"
        );
        state.remote_hub_url = Some("ws://invalid-scheme.example/hub".to_string());
        assert_eq!(
            state.normalized_remote_hub_url_with_env(Some("https://")),
            "https://tako.shiroha.tech/hub"
        );

        // JSON 序列化字段名为 remoteHubUrl，None 时省略
        state.remote_hub_url = Some("https://tako.shiroha.tech/hub-staging".to_string());
        let serialized = serde_json::to_value(&state).unwrap();
        assert_eq!(
            serialized["remoteHubUrl"],
            "https://tako.shiroha.tech/hub-staging"
        );
        state.remote_hub_url = None;
        let serialized_none = serde_json::to_value(&state).unwrap();
        assert!(serialized_none.get("remoteHubUrl").is_none());
    }

    #[tokio::test]
    async fn bind_if_needed_with_wait_sends_wait_query_and_claims_long_poll_quickly() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://127.0.0.1:{}/hub", addr.port());
        let ws_url = format!("ws://127.0.0.1:{}/hub/api/desktop/device/ws", addr.port());
        let ws_url_srv = ws_url.clone();

        let server = tokio::spawn(async move {
            // 请求 1：bind_if_needed (wait=0) 不带 ?wait=，立刻返回 403 require_web_confirm
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    req.starts_with("POST /hub/api/desktop/devices/bind HTTP/"),
                    "wait=0 request must omit ?wait=, got: {req}"
                );
                let body = json!({
                    "success": false,
                    "code": "require_web_confirm",
                    "message": "请在网页确认授权"
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }

            // 请求 2：bind_if_needed_with_wait(..., 60) clamp 到 ?wait=25，挂起 120ms 后返回 200 Active
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    req.starts_with("POST /hub/api/desktop/devices/bind?wait=25 HTTP/"),
                    "long-poll request must include ?wait=25, got: {req}"
                );
                tokio::time::sleep(Duration::from_millis(120)).await;
                let body = json!({
                    "success": true,
                    "data": {
                        "device_id": "22222222-2222-4222-8222-222222222222",
                        "device_secret": "long-poll-secret",
                        "ws_url": ws_url_srv,
                    }
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("device.json");
        let client = Client::builder()
            .no_proxy()
            .timeout(APPROVAL_LONG_POLL_CLIENT_TIMEOUT)
            .build()
            .unwrap();

        // 1. 首次绑定零等待立即返回 PendingApproval
        let first = bind_if_needed(&client, &base_url, "sk-lp", "k-lp", &cfg_path)
            .await
            .expect("first bind should return PendingApproval");
        assert!(matches!(first, BindOutcome::PendingApproval(_)));

        // 2. 长轮询（传 60 验证上限 clamp 为 25）在服务端 120ms 放行后立刻认领落盘
        let started = tokio::time::Instant::now();
        let second =
            bind_if_needed_with_wait(&client, &base_url, "sk-lp", "k-lp", &cfg_path, 60)
                .await
                .expect("long-poll bind should succeed");
        let elapsed = started.elapsed();
        assert!(
            elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(2),
            "expected prompt long-poll claim (~120ms), got {elapsed:?}"
        );
        match second {
            BindOutcome::Active(b) => {
                assert_eq!(b.device_id, "22222222-2222-4222-8222-222222222222");
                assert_eq!(b.device_secret, "long-poll-secret");
                assert_eq!(b.ws_url, ws_url);
            }
            other => panic!("expected Active binding, got {other:?}"),
        }

        let persisted = load_or_init_device_config(&cfg_path);
        let stored = persisted.binding_for_key("k-lp").unwrap();
        assert_eq!(stored.status, "active");
        assert_eq!(stored.device_secret, "long-poll-secret");
        assert_eq!(stored.ws_url, ws_url);
        let _ = server.await;
    }

    #[test]
    fn approval_long_poll_backoff_protects_legacy_server_and_network_errors() {
        // 老版本服务端忽略 ?wait=25 立即返回 403 (< 2s)：前 10 分钟回退 5s，超过 10 分钟回落 30s
        assert_eq!(
            compute_approval_pending_delay(Duration::from_millis(35), Duration::from_secs(10)),
            APPROVAL_POLL_INTERVAL
        );
        assert_eq!(
            compute_approval_pending_delay(Duration::from_millis(1999), Duration::from_secs(599)),
            APPROVAL_POLL_INTERVAL
        );
        assert_eq!(
            compute_approval_pending_delay(Duration::from_millis(1999), Duration::from_secs(600)),
            APPROVAL_POLL_SLOW_INTERVAL
        );
        assert_eq!(
            compute_approval_pending_delay(Duration::from_millis(20), Duration::from_secs(900)),
            APPROVAL_POLL_SLOW_INTERVAL
        );

        // 支持长轮询的服务端正常挂起 (>= 2s)：前 10 分钟 300ms 快速续连，超过 10 分钟 15s 保活
        assert_eq!(
            compute_approval_pending_delay(Duration::from_secs(25), Duration::from_secs(30)),
            Duration::from_millis(300)
        );
        assert_eq!(
            compute_approval_pending_delay(Duration::from_secs(2), Duration::from_secs(599)),
            Duration::from_millis(300)
        );
        assert_eq!(
            compute_approval_pending_delay(Duration::from_secs(25), Duration::from_secs(600)),
            Duration::from_secs(15)
        );

        // 网络错误退避：2s -> 5s -> 15s
        assert_eq!(compute_approval_error_backoff(1), Duration::from_secs(2));
        assert_eq!(compute_approval_error_backoff(2), Duration::from_secs(5));
        assert_eq!(compute_approval_error_backoff(3), Duration::from_secs(15));
        assert_eq!(compute_approval_error_backoff(8), Duration::from_secs(15));
    }

    #[tokio::test]
    async fn approval_poller_replacement_same_conn_id_preserves_new_poller_channel() {
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 42,
            active_key_id: Some("k-same".to_string()),
            ..Default::default()
        }));

        // 1. 同步注册旧 poller A (conn_id=42, poll_id=1)
        let (cid_a, poll_id_a, mut rx_a) = rt.lock().await.register_approval_poller();
        assert_eq!(cid_a, 42);
        assert_eq!(poll_id_a, 1);

        let rt_a = rt.clone();
        let old_poller_task = tokio::spawn(async move {
            let _ = rx_a.changed().await;
            let mut st = rt_a.lock().await;
            let cleared = st.clear_approval_poller_if_current(cid_a, poll_id_a);
            assert!(!cleared, "replaced poller A must never clear poller B's sender");
        });

        // 2. 同 conn_id=42 下同步注册新 poller B (poll_id=2)，会向旧 sender 发 true 通知 A 退出
        let (cid_b, poll_id_b, mut rx_b) = rt.lock().await.register_approval_poller();
        assert_eq!(cid_b, 42);
        assert_eq!(poll_id_b, 2);

        // 3. 等待旧 poller A 完成退出清理
        old_poller_task.await.unwrap();

        // 4. 断言新 poller B 的 sender 仍健在，rx_b 未收到取消且未被 drop（杜绝 A/B 双杀）
        {
            let st = rt.lock().await;
            assert!(st.approval_poll_stop_tx.is_some());
            assert!(st.is_current_approval_poller(cid_b, poll_id_b));
            assert!(!st.is_current_approval_poller(cid_a, poll_id_a));
        }
        assert!(!*rx_b.borrow());
        let wait_res = tokio::time::timeout(Duration::from_millis(50), rx_b.changed()).await;
        assert!(
            wait_res.is_err(),
            "new poller B's poll_stop_rx must stay open and idle after old poller A exits"
        );

        // 5. 仅当新 poller B 自身退出时才允许清理 approval_poll_stop_tx
        assert!(rt.lock().await.clear_approval_poller_if_current(cid_b, poll_id_b));
        assert!(rt.lock().await.approval_poll_stop_tx.is_none());
    }

    #[test]
    fn mesh_list_and_hello_preserve_v2_four_states_and_runtime_telemetry() {
        let long_preview = "P".repeat(300);
        let long_activity = "A".repeat(260);
        let raw = json!({
            "ok": true,
            "sessions": [
                {
                    "sessionId": "agy:wait-1",
                    "client": "antigravity",
                    "status": "waiting_approval",
                    "title": "Deploy migration",
                    "cwd": "/Users/dev/tako-hub",
                    "preview": long_preview,
                    "model": "gemini-4-neon-xhigh",
                    "updatedAt": 1798079650352i64,
                    "gitBranch": "feat/live-control",
                    "currentActivity": long_activity,
                    "pendingInteraction": {
                        "id": "int-001",
                        "kind": "ask_question",
                        "toolName": "ask_question",
                        "summary": "Choose deploy target",
                        "command": "kubectl apply -f prod.yaml",
                        "filePath": "deploy/prod.yaml",
                        "diffPreview": "+replicas: 3",
                        "canRespondRemotely": true,
                        "createdAt": 1798079650i64,
                        "questions": [
                            {
                                "question": "Deploy to prod?",
                                "options": [{"label": "Yes"}, "No"],
                                "multiSelect": true
                            }
                        ]
                    },
                    "lastTurnSummary": {
                        "completedAt": 1798079643000i64,
                        "durationMs": 4200,
                        "toolCount": 6,
                        "stopReason": "waiting_approval",
                        "model": "gemini-4-neon-xhigh"
                    }
                }
            ]
        });

        let sessions = normalize_mesh_sessions(&raw);
        assert_eq!(sessions.len(), 1);
        let s = &sessions[0];
        assert_eq!(s["session_id"], "agy:wait-1");
        assert_eq!(s["client"], "agy");
        assert_eq!(s["status"], "waiting_approval");
        assert_eq!(s["title"], "Deploy migration");
        assert_eq!(s["cwd"], "/Users/dev/tako-hub");
        assert_eq!(s["preview"].as_str().unwrap().chars().count(), 240);
        assert_eq!(s["model"], "gemini-4-neon-xhigh");
        assert_eq!(s["updated_at"], 1798079650352i64);
        assert_eq!(s["git_branch"], "feat/live-control");
        assert_eq!(s["current_activity"].as_str().unwrap().chars().count(), 200);

        let pi = &s["pending_interaction"];
        assert_eq!(pi["id"], "int-001");
        assert_eq!(pi["kind"], "ask_question");
        assert_eq!(pi["tool_name"], "ask_question");
        assert_eq!(pi["file_path"], "deploy/prod.yaml");
        assert_eq!(pi["diff_preview"], "+replicas: 3");
        assert_eq!(pi["can_respond_remotely"], true);
        assert_eq!(pi["created_at"], 1798079650000i64);
        assert_eq!(pi["questions"][0]["question"], "Deploy to prod?");
        assert_eq!(pi["questions"][0]["options"], json!(["Yes", "No"]));
        assert_eq!(pi["questions"][0]["multi_select"], true);

        let lts = &s["last_turn_summary"];
        assert_eq!(lts["completed_at"], 1798079643000i64);
        assert_eq!(lts["duration_ms"], 4200);
        assert_eq!(lts["tool_count"], 6);
        assert_eq!(lts["stop_reason"], "waiting_approval");
        assert_eq!(lts["model"], "gemini-4-neon-xhigh");

        let tmp = tempfile::tempdir().unwrap();
        let cfg = DeviceConfigFile::new_default();
        let hello = build_hello_frame(
            &cfg,
            "dev-1",
            &tmp.path().join("idx.json"),
            sessions.clone(),
            Some("/Users/fake/TakoWorkspace"),
        );
        assert_eq!(hello["type"], "device.hello");
        assert_eq!(hello["default_workspace"], "/Users/fake/TakoWorkspace");
        assert_eq!(hello["mesh_sessions"][0]["status"], "waiting_approval");
        assert_eq!(hello["mesh_sessions"][0]["git_branch"], "feat/live-control");

        let hb = build_heartbeat_frame("dev-1", sessions, Some("/Users/fake/TakoWorkspace"));
        assert_eq!(hb["type"], "device.heartbeat");
        assert_eq!(hb["device_id"], "dev-1");
        assert_eq!(hb["default_workspace"], "/Users/fake/TakoWorkspace");
        assert_eq!(hb["mesh_sessions"][0]["pending_interaction"]["tool_name"], "ask_question");
    }

    #[test]
    fn normalize_mesh_read_result_preserves_v2_tool_steps_and_top_level_telemetry() {
        let raw = json!({
            "ok": true,
            "sessionId": "claude:live-9",
            "status": "waiting_approval",
            "gitBranch": "main",
            "currentActivity": "等待确认执行 cargo test",
            "pendingInteraction": {
                "id": "int-perm-9",
                "kind": "run_command",
                "toolName": "Bash",
                "summary": "cargo test",
                "command": "cargo test",
                "canRespondRemotely": true,
                "createdAt": 1798079700000i64
            },
            "lastTurnSummary": {
                "completedAt": 1798079699000i64,
                "durationMs": 1800,
                "toolCount": 2,
                "stopReason": "waiting_approval",
                "model": "claude-opus-5-5"
            },
            "nextTurn": 2,
            "turns": [
                {
                    "turn": 0,
                    "role": "user",
                    "text": "跑一下测试",
                    "timestamp": 1798079690000i64
                },
                {
                    "turn": 1,
                    "role": "tool",
                    "text": "[Bash] cargo test",
                    "timestamp": 1798079695000i64,
                    "tool": {
                        "toolName": "Bash",
                        "callId": "call_01",
                        "summary": "cargo test",
                        "argsPreview": "{\"command\":\"cargo test\"}",
                        "status": "waiting_approval",
                        "exitCode": 0,
                        "durationMs": 950,
                        "outputPreview": "running 16 tests...",
                        "permissionDecision": {
                            "decision": "ask",
                            "source": "hook",
                            "reasonType": "shell_command"
                        }
                    }
                }
            ]
        });

        let norm = normalize_mesh_read_result(&raw, "fallback:id", 0, 30);
        assert_eq!(norm["session_id"], "claude:live-9");
        assert_eq!(norm["status"], "waiting_approval");
        assert_eq!(norm["git_branch"], "main");
        assert_eq!(norm["current_activity"], "等待确认执行 cargo test");
        assert_eq!(norm["pending_interaction"]["tool_name"], "Bash");
        assert_eq!(norm["pending_interaction"]["can_respond_remotely"], true);
        assert_eq!(norm["last_turn_summary"]["tool_count"], 2);
        assert_eq!(norm["last_turn_summary"]["stop_reason"], "waiting_approval");

        let turns = norm["turns"].as_array().unwrap();
        assert_eq!(turns.len(), 2);
        assert!(turns[0].get("tool").is_none());
        let tool = &turns[1]["tool"];
        assert_eq!(tool["tool_name"], "Bash");
        assert_eq!(tool["call_id"], "call_01");
        assert_eq!(tool["summary"], "cargo test");
        assert_eq!(tool["args_preview"], "{\"command\":\"cargo test\"}");
        assert_eq!(tool["status"], "waiting_approval");
        assert_eq!(tool["exit_code"], 0);
        assert_eq!(tool["duration_ms"], 950);
        assert_eq!(tool["output_preview"], "running 16 tests...");
        assert_eq!(tool["permission_decision"]["decision"], "ask");
        assert_eq!(tool["permission_decision"]["source"], "hook");
        assert_eq!(tool["permission_decision"]["reason_type"], "shell_command");
    }

    #[tokio::test]
    async fn handle_rpc_request_mesh_interact_validates_action_and_normalizes_response() {
        let (tx, mut rx) = mpsc::channel::<Message>(16);
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 51,
            outbound_tx: Some(tx.clone()),
            ..Default::default()
        }));

        // 1. 非法 action 必须立即拒绝，不得调用 CLI runner
        let refresh_invalid = handle_rpc_request_with_runner(
            json!({
                "type": "rpc.request",
                "req_id": "rpc_int_bad_action",
                "method": "mesh.interact",
                "params": {"session_id": "agy:s1", "action": "exec"}
            }),
            51,
            tx.clone(),
            rt.clone(),
            |_, _, _| async move { panic!("invalid action must never invoke runner") },
        )
        .await;
        assert!(!refresh_invalid);
        let bad_resp: Value = match rx.recv().await.unwrap() {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        assert_eq!(bad_resp["req_id"], "rpc_int_bad_action");
        assert_eq!(bad_resp["ok"], false);
        assert!(bad_resp["error"].as_str().unwrap().contains("invalid interact action"));

        // 2. 缺失 session_id 必须拒绝
        let refresh_missing = handle_rpc_request_with_runner(
            json!({
                "type": "rpc.request",
                "req_id": "rpc_int_no_sid",
                "method": "mesh.interact",
                "params": {"action": "approve"}
            }),
            51,
            tx.clone(),
            rt.clone(),
            |_, _, _| async move { panic!("missing session_id must never invoke runner") },
        )
        .await;
        assert!(!refresh_missing);
        let no_sid_resp: Value = match rx.recv().await.unwrap() {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        assert_eq!(no_sid_resp["req_id"], "rpc_int_no_sid");
        assert_eq!(no_sid_resp["ok"], false);

        // 3. 合法 approve / reject / answer / pause / cancel 正确转发参数并归一化返回
        for (req_id, action, answers_val) in [
            ("rpc_int_approve", "approve", Value::Null),
            ("rpc_int_reject", "reject", Value::Null),
            ("rpc_int_answer", "answer", json!({"q1": "Yes"})),
            ("rpc_int_pause", "pause", Value::Null),
            ("rpc_int_cancel", "cancel", Value::Null),
        ] {
            let expected_action = action.to_string();
            let expected_answers = answers_val.clone();
            let mut params = json!({
                "session_id": "agy:live-1",
                "action": action,
                "interaction_id": "int-77",
                "message": "ok go ahead",
            });
            if !answers_val.is_null() {
                params["answers"] = answers_val;
            }

            let should_refresh = handle_rpc_request_with_runner(
                json!({
                    "type": "rpc.request",
                    "req_id": req_id,
                    "method": "mesh.interact",
                    "params": params,
                }),
                51,
                tx.clone(),
                rt.clone(),
                move |subcmd, payload, timeout| async move {
                    assert_eq!(subcmd, "interact");
                    assert_eq!(timeout, MESH_INTERACT_TIMEOUT);
                    let p = payload.expect("expected stdin payload");
                    assert_eq!(p["session"], "agy:live-1");
                    assert_eq!(p["action"], expected_action);
                    assert_eq!(p["interaction_id"], "int-77");
                    assert_eq!(p["message"], "ok go ahead");
                    if expected_answers.is_null() {
                        assert!(p.get("answers").is_none());
                    } else {
                        assert_eq!(p["answers"], expected_answers);
                    }
                    Ok(json!({
                        "ok": true,
                        "sessionId": "agy:live-1",
                        "interactionId": "int-77",
                        "action": expected_action,
                        "driver": "interaction_bridge",
                        "resolved": true,
                        "replyText": "已放行",
                        "queued": false
                    }))
                },
            )
            .await;
            assert!(should_refresh);
            let resp: Value = match rx.recv().await.unwrap() {
                Message::Text(s) => serde_json::from_str(&s).unwrap(),
                _ => panic!("expected text frame"),
            };
            assert_eq!(resp["type"], "rpc.response");
            assert_eq!(resp["req_id"], req_id);
            assert_eq!(resp["ok"], true);
            assert_eq!(resp["data"]["ok"], true);
            assert_eq!(resp["data"]["session_id"], "agy:live-1");
            assert_eq!(resp["data"]["interaction_id"], "int-77");
            assert_eq!(resp["data"]["action"], action);
            assert_eq!(resp["data"]["driver"], "interaction_bridge");
            assert_eq!(resp["data"]["resolved"], true);
            assert_eq!(resp["data"]["reply_text"], "已放行");
            assert_eq!(resp["data"]["queued"], false);
            assert_eq!(resp["data"]["error"], "");
        }

        // 4. CLI 业务失败 (ok: false) 不触发心跳刷新并回传 ok: false + error
        let refresh_fail = handle_rpc_request_with_runner(
            json!({
                "type": "rpc.request",
                "req_id": "rpc_int_cli_fail",
                "method": "mesh.interact",
                "params": {"session_id": "agy:live-1", "action": "approve"}
            }),
            51,
            tx,
            rt,
            |_, _, _| async move {
                Ok(json!({
                    "ok": false,
                    "sessionId": "agy:live-1",
                    "action": "approve",
                    "resolved": false,
                    "error": "no pending interaction"
                }))
            },
        )
        .await;
        assert!(!refresh_fail);
        let fail_resp: Value = match rx.recv().await.unwrap() {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        assert_eq!(fail_resp["req_id"], "rpc_int_cli_fail");
        assert_eq!(fail_resp["ok"], false);
        assert_eq!(fail_resp["error"], "no pending interaction");
        assert_eq!(fail_resp["data"]["ok"], false);
        assert_eq!(fail_resp["data"]["resolved"], false);
    }

    #[test]
    fn redact_uplink_secrets_sanitizes_all_channels_without_hurting_paths_or_utf8() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        let pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmU=\n-----END OPENSSH PRIVATE KEY-----";
        let mixed = format!(
            "中文前缀sk-proj-abc1234567890XYZ 与 sk-ant-secret9988776655 以及 sk-plain1234567890ab，\
             ghp_1234567890abcdef1234567890abcdef1234 github_pat_11ABCDEFG_0123456789abcdef AIzaSyD-1234567890abcdefGHIJKLMN \
             Authorization: Bearer {jwt} \
             curl https://alice:superSecret99@api.example.com/v1 --token cli_tok_987654 --password='p@ssword!' --api-key=ak_live_123456 \
             OPENAI_API_KEY=sk-env1234567890abcd CSRF_TOKEN=csrf_secret_8899 ACCESS_KEY=ak_9988776655 \
             保留路径 /Users/bytedance/orca/workspaces/my-documents/surgeonfish/projects/tako-hub/src/auth.rs 与 token_count=12 \n{pem}\n结束"
        );
        let cleaned = redact_uplink_secrets(&mixed);
        for leaked in [
            "sk-proj-abc1234567890XYZ",
            "sk-ant-secret9988776655",
            "sk-plain1234567890ab",
            "ghp_1234567890abcdef1234567890abcdef1234",
            "github_pat_11ABCDEFG_0123456789abcdef",
            "AIzaSyD-1234567890abcdefGHIJKLMN",
            jwt,
            "superSecret99",
            "cli_tok_987654",
            "p@ssword!",
            "ak_live_123456",
            "sk-env1234567890abcd",
            "csrf_secret_8899",
            "ak_9988776655",
            "BEGIN OPENSSH PRIVATE KEY",
            "b3BlbnNzaC1rZXktdjE",
        ] {
            assert!(
                !cleaned.contains(leaked),
                "secret must be redacted: {leaked}\nresult: {cleaned}"
            );
        }
        assert!(cleaned.contains("[REDACTED]"));
        assert!(cleaned.contains("/Users/bytedance/orca/workspaces/my-documents/surgeonfish/projects/tako-hub/src/auth.rs"));
        assert!(cleaned.contains("token_count=12"));
        assert!(cleaned.contains("中文前缀"));
        assert!(cleaned.contains("结束"));

        // 1. mesh.list & device.heartbeat 全链路脱敏 + 保留 cwd 与 file_path
        let list_raw = json!({
            "ok": true,
            "sessions": [{
                "sessionId": "agy:sec-1",
                "client": "agy",
                "status": "waiting_approval",
                "title": "调试 sk-proj-titleSecret123456",
                "cwd": "/Users/dev/project-secret-dir",
                "preview": "中文预览 Bearer tok_preview_1234567890 路径 /Users/dev/app.ts",
                "currentActivity": "运行 curl https://bob:myPass123@db.local/api",
                "pendingInteraction": {
                    "id": "int-sec",
                    "kind": "run_command",
                    "toolName": "Bash",
                    "summary": "执行 PASSWORD=myDbPassword123",
                    "command": "gh auth --token ghp_1234567890abcdef1234567890abcdef1234",
                    "filePath": "/Users/dev/project-secret-dir/.env.example",
                    "diffPreview": "+API_KEY=sk-diffsecret1234567890",
                    "canRespondRemotely": true,
                    "createdAt": 1798079700000i64,
                    "questions": [{
                        "question": "确认使用 AIzaSyD-1234567890abcdefGHIJKLMN 吗？",
                        "options": ["使用 Bearer opt_token_12345678", "取消"],
                        "multiSelect": false
                    }]
                }
            }]
        });
        let sessions = normalize_mesh_sessions(&list_raw);
        let hb = build_heartbeat_frame("dev-sec", sessions.clone(), Some("/Users/dev/TakoWorkspace"));
        let hb_str = hb.to_string();
        for secret in [
            "sk-proj-titleSecret123456",
            "tok_preview_1234567890",
            "myPass123",
            "myDbPassword123",
            "ghp_1234567890abcdef1234567890abcdef1234",
            "sk-diffsecret1234567890",
            "AIzaSyD-1234567890abcdefGHIJKLMN",
            "opt_token_12345678",
        ] {
            assert!(!hb_str.contains(secret), "leaked in heartbeat: {secret}");
        }
        assert_eq!(sessions[0]["cwd"], "/Users/dev/project-secret-dir");
        assert_eq!(
            sessions[0]["pending_interaction"]["file_path"],
            "/Users/dev/project-secret-dir/.env.example"
        );

        // 2. mesh.read 脱敏 turns[].{text, code} 与 turns[].tool.{summary, args_preview, output_preview}
        let read_raw = json!({
            "ok": true,
            "sessionId": "agy:sec-1",
            "status": "running",
            "currentActivity": "读取 Authorization: Bearer tok_act_99887766",
            "turns": [{
                "turn": 0,
                "role": "tool",
                "text": format!("输出 JWT {jwt} 在 /Users/dev/main.rs"),
                "code": "export SECRET=very_secret_value_123",
                "timestamp": 1798079700000i64,
                "tool": {
                    "toolName": "Bash",
                    "summary": "curl --password topSecretValue https://x.test",
                    "argsPreview": "{\"cmd\":\"API_KEY=sk-args1234567890abcd\"}",
                    "outputPreview": pem,
                    "status": "done"
                }
            }]
        });
        let read_norm = normalize_mesh_read_result(&read_raw, "agy:sec-1", 0, 10);
        let read_str = read_norm.to_string();
        for secret in [
            "tok_act_99887766",
            jwt,
            "very_secret_value_123",
            "topSecretValue",
            "sk-args1234567890abcd",
            "b3BlbnNzaC1rZXktdjE",
        ] {
            assert!(!read_str.contains(secret), "leaked in mesh.read: {secret}");
        }
        assert!(read_norm["turns"][0]["text"]
            .as_str()
            .unwrap()
            .contains("/Users/dev/main.rs"));

        // 3. mesh.interact 脱敏 reply_text 与 error
        let int_norm = normalize_mesh_interact_result(
            &json!({
                "ok": false,
                "sessionId": "agy:sec-1",
                "action": "approve",
                "replyText": "响应含 sk-reply1234567890abcd",
                "error": "auth failed: Authorization: Bearer err_secret_token_99"
            }),
            "agy:sec-1",
            "approve",
            None,
        );
        assert!(!int_norm["reply_text"].as_str().unwrap().contains("sk-reply1234567890abcd"));
        assert!(!int_norm["error"].as_str().unwrap().contains("err_secret_token_99"));
    }

    #[tokio::test]
    async fn handle_rpc_request_mesh_interact_enforces_local_bounds_and_answer_payload() {
        let (tx, mut rx) = mpsc::channel::<Message>(32);
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 61,
            outbound_tx: Some(tx.clone()),
            ..Default::default()
        }));

        let bad_cases: Vec<(&str, Value)> = vec![
            (
                "session_id_too_long",
                json!({"session_id": "a".repeat(MAX_INTERACT_SESSION_ID_CHARS + 1), "action": "approve"}),
            ),
            (
                "session_id_control_char",
                json!({"session_id": "agy:abc\ndef", "action": "approve"}),
            ),
            (
                "interaction_id_too_long",
                json!({"session_id": "agy:1", "action": "approve", "interaction_id": "x".repeat(MAX_INTERACT_ID_CHARS + 1)}),
            ),
            (
                "interaction_id_control_char",
                json!({"session_id": "agy:1", "action": "approve", "interaction_id": "id\u{0000}1"}),
            ),
            (
                "interaction_id_non_string",
                json!({"session_id": "agy:1", "action": "approve", "interaction_id": 12345}),
            ),
            (
                "message_non_string",
                json!({"session_id": "agy:1", "action": "approve", "message": {"nested": true}}),
            ),
            (
                "message_too_long",
                json!({"session_id": "agy:1", "action": "approve", "message": "中".repeat(MAX_INTERACT_MESSAGE_CHARS + 1)}),
            ),
            (
                "answers_too_large",
                json!({"session_id": "agy:1", "action": "answer", "answers": {"k": "v".repeat(MAX_INTERACT_ANSWERS_BYTES)}}),
            ),
            (
                "answers_invalid_type",
                json!({"session_id": "agy:1", "action": "answer", "answers": 42}),
            ),
            (
                "answer_missing_payload",
                json!({"session_id": "agy:1", "action": "answer"}),
            ),
            (
                "answer_empty_string_and_empty_array",
                json!({"session_id": "agy:1", "action": "answer", "message": "   ", "answers": []}),
            ),
            (
                "answer_empty_object",
                json!({"session_id": "agy:1", "action": "answer", "answers": {}}),
            ),
            (
                "answer_empty_answers_string",
                json!({"session_id": "agy:1", "action": "answer", "answers": "   "}),
            ),
        ];

        for (case_name, params) in bad_cases {
            let req_id = format!("rpc_bound_{case_name}");
            let refreshed = handle_rpc_request_with_runner(
                json!({
                    "type": "rpc.request",
                    "req_id": req_id,
                    "method": "mesh.interact",
                    "params": params,
                }),
                61,
                tx.clone(),
                rt.clone(),
                move |_, _, _| async move {
                    panic!("invalid interact case '{case_name}' must never invoke CLI runner")
                },
            )
            .await;
            assert!(!refreshed, "case {case_name} must not trigger heartbeat refresh");
            let resp: Value = match rx.recv().await.unwrap() {
                Message::Text(s) => serde_json::from_str(&s).unwrap(),
                _ => panic!("expected text frame"),
            };
            assert_eq!(resp["req_id"], req_id);
            assert_eq!(resp["ok"], false, "case {case_name} must fail validation");
            assert!(
                !resp["error"].as_str().unwrap_or("").is_empty(),
                "case {case_name} must include error reason"
            );
        }

        // 确认 MESH_INTERACT_TIMEOUT 为 13s（给 Hub 15s 留 2s 余量）
        assert_eq!(MESH_INTERACT_TIMEOUT, Duration::from_secs(13));
    }

    #[tokio::test]
    async fn heartbeat_refresh_mutex_coalesces_concurrent_triggers_without_lost_wakeup() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::sync::Notify;

        let (tx, mut rx) = mpsc::channel::<Message>(8);
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 71,
            online: true,
            active_device_id: Some("dev-hb".to_string()),
            outbound_tx: Some(tx.clone()),
            ..Default::default()
        }));

        let run_count = Arc::new(AtomicUsize::new(0));
        let first_entered = Arc::new(Notify::new());
        let allow_first_finish = Arc::new(Notify::new());

        let rc1 = run_count.clone();
        let fe1 = first_entered.clone();
        let af1 = allow_first_finish.clone();
        spawn_mesh_heartbeat_refresh_with_runner(
            rt.clone(),
            71,
            "dev-hb".to_string(),
            tx.clone(),
            true,
            Some("/tmp/fake-home/TakoWorkspace".to_string()),
            move || {
                let rc = rc1.clone();
                let fe = fe1.clone();
                let af = af1.clone();
                async move {
                    let seq = rc.fetch_add(1, Ordering::SeqCst) + 1;
                    if seq == 1 {
                        fe.notify_one();
                        af.notified().await;
                    }
                    Ok(json!({
                        "ok": true,
                        "sessions": [{
                            "sessionId": format!("agy:seq-{seq}"),
                            "client": "agy",
                            "status": if seq == 1 { "waiting_approval" } else { "running" },
                            "title": "hb test"
                        }]
                    }))
                }
            },
        );

        // 等待第 1 轮心跳探测进入执行中
        first_entered.notified().await;

        // 期间连续触发多次：周期 tick (coalesce=false) 不堆叠，interact 触发 (coalesce=true) 标记 pending
        spawn_mesh_heartbeat_refresh_with_runner(
            rt.clone(),
            71,
            "dev-hb".to_string(),
            tx.clone(),
            false,
            Some("/tmp/fake-home/TakoWorkspace".to_string()),
            || async { panic!("non-coalescing trigger must skip while in-flight") },
        );
        spawn_mesh_heartbeat_refresh_with_runner(
            rt.clone(),
            71,
            "dev-hb".to_string(),
            tx.clone(),
            true,
            Some("/tmp/fake-home/TakoWorkspace".to_string()),
            || async { panic!("coalesced trigger must reuse active worker via pending flag") },
        );
        // 稍微让出调度确保上面两个 spawn 的状态切换完成
        tokio::time::sleep(Duration::from_millis(20)).await;

        // 放行第 1 轮完成，worker 必须原子看到 pending=true 并无缝执行第 2 轮，绝不丢唤醒！
        allow_first_finish.notify_one();

        let msg1: Value = match tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("expected first heartbeat")
            .unwrap()
        {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        let msg2: Value = match tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("expected coalesced second heartbeat without lost wakeup")
            .unwrap()
        {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };

        assert_eq!(msg1["type"], "device.heartbeat");
        assert_eq!(msg1["mesh_sessions"][0]["session_id"], "agy:seq-1");
        assert_eq!(msg1["mesh_sessions"][0]["status"], "waiting_approval");
        assert_eq!(msg2["type"], "device.heartbeat");
        assert_eq!(msg2["mesh_sessions"][0]["session_id"], "agy:seq-2");
        assert_eq!(msg2["mesh_sessions"][0]["status"], "running");
        assert_eq!(run_count.load(Ordering::SeqCst), 2);

        // 结束后状态必须回到 (false, false)
        tokio::time::sleep(Duration::from_millis(20)).await;
        let hb_state = rt.lock().await.heartbeat_refresh_state.clone();
        assert_eq!(*hb_state.lock().unwrap(), (false, false));
    }

    #[test]
    fn validate_launch_model_and_launch_payload_passthrough() {
        // 合法模型全部通过并规范化 trim
        for raw in [
            "claude-opus-5-5",
            " gemini-4-neon ",
            "custom-local:gpt-6.3-astra",
            "anthropic/claude-opus-4@20260101",
            &"m".repeat(MAX_LAUNCH_MODEL_CHARS),
        ] {
            let validated = validate_launch_model(raw).expect("valid model should pass");
            assert_eq!(validated, raw.trim());
            let payload = build_launch_mesh_payload(
                "claude",
                "/tmp/repo",
                "fix tests",
                true,
                false,
                "task-1234",
                Some(&validated),
            );
            assert_eq!(payload["model"], validated);
            assert_eq!(payload["client"], "claude");
            assert_eq!(payload["cwd"], "/tmp/repo");
            assert_eq!(payload["async"], false);
        }

        // 未传 model 时 payload 不含 model 键
        let payload_no_model = build_launch_mesh_payload(
            "codex",
            "/tmp/repo",
            "check status",
            true,
            true,
            "task-5678",
            None,
        );
        assert!(payload_no_model.get("model").is_none());
        assert_eq!(payload_no_model["async"], true);

        // 恶意或超长模型全部被拦截
        for bad in [
            "",
            "   ",
            "--dangerously-skip-permissions",
            "-m",
            "claude opus",
            "claude\nopus",
            "claude\r\nopus",
            "claude\u{0000}opus",
            "claude;rm -rf /",
            "claude`whoami`",
            "模型-1",
            "../../etc/passwd",
            "foo/../bar",
            "/etc/passwd",
            "./model",
            "a//b",
            ":leading-colon",
            &"a".repeat(MAX_LAUNCH_MODEL_CHARS + 1),
        ] {
            assert!(
                validate_launch_model(bad).is_err(),
                "malicious/invalid model must be rejected: {bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn handle_task_dispatch_rejects_malicious_or_non_string_model_before_spawn() {
        let (tx, mut rx) = mpsc::channel::<Message>(16);
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 81,
            outbound_tx: Some(tx),
            ..Default::default()
        }));

        let bad_models: Vec<(&str, Value)> = vec![
            ("flag_injection", json!("--dangerously-skip-permissions")),
            ("newline_injection", json!("claude-opus-5-5\n--help")),
            ("space_injection", json!("claude-opus-5-5 --verbose")),
            ("control_char", json!("claude\u{0007}opus")),
            ("too_long", json!("m".repeat(MAX_LAUNCH_MODEL_CHARS + 1))),
            ("non_string_number", json!(12345)),
            ("non_string_object", json!({"id": "claude-opus-5-5"})),
        ];

        for (case_name, bad_model) in bad_models {
            let task_id = format!("task-bad-model-{case_name}");
            handle_task_dispatch(
                json!({
                    "type": "task.dispatch",
                    "task_id": task_id,
                    "origin": "mobile_text",
                    "action": "launch",
                    "target_client": "claude",
                    "cwd": "/tmp/nonexistent-should-never-spawn",
                    "instruction": "hello",
                    "model": bad_model,
                }),
                81,
                "dev-1".to_string(),
                rt.clone(),
            )
            .await;

            let msg = tokio::time::timeout(Duration::from_secs(1), rx.recv())
                .await
                .expect("expected immediate failure frame")
                .expect("channel open");
            let parsed: Value = match msg {
                Message::Text(s) => serde_json::from_str(&s).unwrap(),
                other => panic!("unexpected ws frame: {other:?}"),
            };
            assert_eq!(parsed["type"], "task.finished");
            assert_eq!(parsed["task_id"], task_id);
            assert_eq!(parsed["status"], "failed");
            assert_eq!(parsed["result_summary"], "非法的模型标识，已拒绝拉起");
            assert!(
                rt.lock().await.active_tasks.is_empty(),
                "rejected task must never enter active_tasks ({case_name})"
            );
        }
    }

    #[tokio::test]
    async fn chat_mesh_payload_passes_optional_model_and_dispatch_rejects_invalid_chat_model() {
        let with_model = build_chat_mesh_payload("claude:sess-1", "继续实现", Some("claude-opus-4-6"));
        assert_eq!(with_model["session_id"], "claude:sess-1");
        assert_eq!(with_model["message"], "继续实现");
        assert_eq!(with_model["wait"], true);
        assert_eq!(with_model["no_envelope"], true);
        assert_eq!(with_model["timeout_ms"], DEFAULT_REMOTE_TIMEOUT_MS);
        assert_eq!(with_model["model"], "claude-opus-4-6");

        let without_model = build_chat_mesh_payload("codex:sess-2", "看下日志", None);
        assert_eq!(without_model["session_id"], "codex:sess-2");
        assert_eq!(without_model["message"], "看下日志");
        assert!(without_model.get("model").is_none());

        // action == "chat" 传入恶意模型标识时，必须在 spawn 前拒绝
        let (tx, mut rx) = mpsc::channel::<Message>(8);
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 92,
            outbound_tx: Some(tx),
            ..Default::default()
        }));
        handle_task_dispatch(
            json!({
                "type": "task.dispatch",
                "task_id": "task-chat-bad-model",
                "origin": "mobile_text",
                "action": "chat",
                "session_id": "codex:sess-2",
                "instruction": "hello",
                "model": "--dangerously-bypass-approvals-and-sandbox",
            }),
            92,
            "dev-1".to_string(),
            rt.clone(),
        )
        .await;

        let msg = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("expected immediate failure frame for invalid chat model")
            .expect("channel open");
        let parsed: Value = match msg {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            other => panic!("unexpected ws frame: {other:?}"),
        };
        assert_eq!(parsed["type"], "task.finished");
        assert_eq!(parsed["task_id"], "task-chat-bad-model");
        assert_eq!(parsed["status"], "failed");
        assert_eq!(parsed["result_summary"], "非法的模型标识，已拒绝拉起");
        assert!(rt.lock().await.active_tasks.is_empty());
    }

    #[test]
    fn fs_list_within_home_lists_subdirs_git_repos_shortcuts_and_blocks_escapes() {
        let fake_home_tmp = tempfile::tempdir().unwrap();
        let external_tmp = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(fake_home_tmp.path()).unwrap();
        let external = fs::canonicalize(external_tmp.path()).unwrap();

        // 准备假主目录结构（绝不触碰真实 ~/TakoWorkspace）
        let default_ws = ensure_default_workspace_dir(&home).unwrap();
        assert_eq!(default_ws, home.join(DEFAULT_WORKSPACE_DIR_NAME));
        fs::write(default_ws.join("draft.txt"), b"hello world").unwrap(); // 11 bytes
        fs::create_dir(default_ws.join("sub")).unwrap();
        fs::write(default_ws.join("sub").join("a.bin"), b"12345").unwrap(); // 5 bytes

        let desktop = home.join("Desktop");
        let docs = home.join("Documents");
        let git_repo = home.join("alpha-repo");
        let plain_dir = home.join("beta-folder");
        let hidden_dir = home.join(".secret-dir");
        fs::create_dir(&desktop).unwrap();
        fs::create_dir(&docs).unwrap();
        fs::create_dir(&git_repo).unwrap();
        fs::create_dir(git_repo.join(".git")).unwrap();
        fs::create_dir(&plain_dir).unwrap();
        fs::create_dir(&hidden_dir).unwrap();
        fs::write(home.join("plain-file.txt"), b"ignore me").unwrap();

        let ext_repo = external.join("outside-repo");
        fs::create_dir(&ext_repo).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            // 指向外部的软链目录（列表与直接访问均必须拦截）
            symlink(&ext_repo, home.join("escape-link")).unwrap();
            // 指向 home 内部合法目录的软链（允许列出）
            symlink(&plain_dir, home.join("in-home-link")).unwrap();
            // 损坏软链（应静默跳过）
            symlink(home.join("does-not-exist"), home.join("broken-link")).unwrap();
        }

        // 1. 列出 home（默认隐藏点目录）
        let recent = vec![
            git_repo.to_string_lossy().into_owned(),
            ext_repo.to_string_lossy().into_owned(), // 外部 recent_cwd 必须被过滤
        ];
        let listed = fs_list_within_home(&home, None, false, &recent).unwrap();
        assert_eq!(listed["ok"], true);
        assert_eq!(listed["path"], home.to_string_lossy().as_ref());
        assert!(listed["parent_path"].is_null(), "at $HOME parent_path must be null");
        assert_eq!(listed["home_path"], home.to_string_lossy().as_ref());
        assert_eq!(listed["default_workspace"], default_ws.to_string_lossy().as_ref());
        assert_eq!(listed["is_git_repo"], false);
        assert_eq!(listed["default_workspace_stats"]["exists"], true);
        assert_eq!(listed["default_workspace_stats"]["item_count"], 3);
        assert_eq!(listed["default_workspace_stats"]["total_bytes"], 16);

        let entries = listed["entries"].as_array().unwrap();
        let names: Vec<&str> = entries
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        // Git 仓库排最前，隐藏目录、普通文件、逃逸软链、损坏软链均不出现
        assert_eq!(names[0], "alpha-repo");
        assert_eq!(entries[0]["is_git_repo"], true);
        assert!(names.contains(&"beta-folder"));
        assert!(names.contains(&"TakoWorkspace"));
        assert!(!names.contains(&".secret-dir"));
        assert!(!names.contains(&"plain-file.txt"));
        assert!(!names.contains(&"escape-link"));
        assert!(!names.contains(&"broken-link"));
        #[cfg(unix)]
        assert!(names.contains(&"in-home-link"));

        // 快捷方式包含 默认工作区 / 主目录 / 桌面(desktop) / 文稿(documents) / recent 中的 alpha-repo，不含外部目录
        let shortcuts = listed["shortcuts"].as_array().unwrap();
        assert_eq!(shortcuts[0]["kind"], "default");
        assert_eq!(shortcuts[0]["label"], "默认工作区");
        assert_eq!(shortcuts[1]["kind"], "home");
        assert_eq!(shortcuts[1]["label"], "主目录");
        assert!(shortcuts
            .iter()
            .any(|s| s["kind"] == "desktop" && s["path"] == desktop.to_string_lossy().as_ref()));
        assert!(shortcuts
            .iter()
            .any(|s| s["kind"] == "documents" && s["path"] == docs.to_string_lossy().as_ref()));
        let sc_paths: Vec<&str> = shortcuts
            .iter()
            .map(|s| s["path"].as_str().unwrap())
            .collect();
        assert!(sc_paths.contains(&git_repo.to_string_lossy().as_ref()));
        assert!(!sc_paths.contains(&ext_repo.to_string_lossy().as_ref()));

        // 2. show_hidden = true 时可见隐藏目录，且进入子目录后 parent_path 指向 $HOME
        let listed_hidden = fs_list_within_home(&home, Some("~"), true, &[]).unwrap();
        let hidden_names: Vec<&str> = listed_hidden["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert!(hidden_names.contains(&".secret-dir"));

        let listed_repo = fs_list_within_home(&home, Some("~/alpha-repo"), false, &[]).unwrap();
        assert_eq!(listed_repo["is_git_repo"], true);
        assert_eq!(listed_repo["parent_path"], home.to_string_lossy().as_ref());

        // 3. 路径穿越、超长路径、同级前缀碰撞 (<tmp>/alice vs <tmp>/alice2) 与沙箱逃逸必须全部拦截
        let prefix_root = tempfile::tempdir().unwrap();
        let alice_home = fs::canonicalize(prefix_root.path()).unwrap().join("alice");
        let alice2_sibling = fs::canonicalize(prefix_root.path()).unwrap().join("alice2");
        fs::create_dir(&alice_home).unwrap();
        fs::create_dir(&alice2_sibling).unwrap();
        assert!(
            canonicalize_within_home(&alice_home, Some(&alice2_sibling.to_string_lossy())).is_err(),
            "sibling prefix collision (alice vs alice2) must be rejected"
        );

        let too_long_path = format!("~/{}", "a".repeat(FS_MAX_PATH_CHARS + 1));
        for bad_path in [
            "../../etc",
            "../",
            "/tmp",
            "/etc",
            "~root",
            "~/alpha-repo\u{0000}",
            too_long_path.as_str(),
            &external.to_string_lossy(),
            &ext_repo.to_string_lossy(),
        ] {
            assert!(
                canonicalize_within_home(&home, Some(bad_path)).is_err(),
                "path escape must be rejected: {bad_path}"
            );
        }
        #[cfg(unix)]
        {
            assert!(
                canonicalize_within_home(&home, Some("~/escape-link")).is_err(),
                "symlink escaping $HOME must be rejected"
            );
        }

        // 4. launch 缺省 cwd 与 ~ / ~/TakoWorkspace / ~/sub/dir 展开（且自动创建 TakoWorkspace）
        let fresh_home_tmp = tempfile::tempdir().unwrap();
        let fresh_home = fs::canonicalize(fresh_home_tmp.path()).unwrap();
        assert!(!fresh_home.join(DEFAULT_WORKSPACE_DIR_NAME).exists());
        let resolved_tilde_ws =
            resolve_launch_cwd_with_default(&fresh_home, Some("~/TakoWorkspace".to_string()), None)
                .unwrap();
        assert_eq!(
            resolved_tilde_ws,
            fresh_home.join(DEFAULT_WORKSPACE_DIR_NAME).to_string_lossy().as_ref()
        );
        assert!(fresh_home.join(DEFAULT_WORKSPACE_DIR_NAME).is_dir());

        let resolved_sub =
            resolve_launch_cwd_with_default(&fresh_home, Some("~/sub/dir".to_string()), None)
                .unwrap();
        assert_eq!(
            resolved_sub,
            fresh_home.join("sub").join("dir").to_string_lossy().as_ref()
        );
        let resolved_home =
            resolve_launch_cwd_with_default(&fresh_home, Some("~".to_string()), None).unwrap();
        assert_eq!(resolved_home, fresh_home.to_string_lossy().as_ref());
        assert!(
            resolve_launch_cwd_with_default(&fresh_home, Some("~otheruser/proj".to_string()), None)
                .is_err()
        );

        let fallback_cwd = resolve_launch_cwd_with_default(&home, None, None).unwrap();
        assert_eq!(fallback_cwd, default_ws.to_string_lossy().as_ref());
    }

    #[test]
    fn fs_mkdir_within_home_creates_dir_and_rejects_invalid_names() {
        let fake_home_tmp = tempfile::tempdir().unwrap();
        let external_tmp = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(fake_home_tmp.path()).unwrap();
        let ws = ensure_default_workspace_dir(&home).unwrap();
        fs::write(ws.join("existing-file"), b"data").unwrap();

        // 正常创建 + 幂等复用（含 parent_path 与 already_exists）
        let created = fs_mkdir_within_home(&home, "~/TakoWorkspace", "my-project").unwrap();
        assert_eq!(created["ok"], true);
        assert_eq!(created["name"], "my-project");
        assert_eq!(created["parent_path"], ws.to_string_lossy().as_ref());
        assert_eq!(created["created"], true);
        assert_eq!(created["already_exists"], false);
        assert_eq!(
            created["path"],
            ws.join("my-project").to_string_lossy().as_ref()
        );
        assert!(ws.join("my-project").is_dir());

        let existing = fs_mkdir_within_home(&home, "~/TakoWorkspace", "my-project").unwrap();
        assert_eq!(existing["ok"], true);
        assert_eq!(existing["parent_path"], ws.to_string_lossy().as_ref());
        assert_eq!(existing["created"], false);
        assert_eq!(existing["already_exists"], true);

        // 同名文件不可覆盖
        assert!(fs_mkdir_within_home(&home, "~/TakoWorkspace", "existing-file").is_err());

        // 越界父目录不可创建
        assert!(
            fs_mkdir_within_home(&home, &external_tmp.path().to_string_lossy(), "nope").is_err()
        );

        // 恶意或非法目录名全部拒绝
        let too_long = "d".repeat(FS_MKDIR_MAX_NAME_CHARS + 1);
        for bad_name in [
            "",
            "   ",
            ".",
            "..",
            "../evil",
            "a/b",
            "a\\b",
            "bad\u{0000}name",
            "bad\nname",
            "bad\rname",
            too_long.as_str(),
        ] {
            assert!(
                fs_mkdir_within_home(&home, "~/TakoWorkspace", bad_name).is_err(),
                "invalid mkdir name must be rejected: {bad_name:?}"
            );
        }
    }

    #[test]
    fn fs_clean_default_within_home_cleans_safely_and_protects_symlinks() {
        let fake_home_tmp = tempfile::tempdir().unwrap();
        let external_tmp = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(fake_home_tmp.path()).unwrap();
        let external_repo = fs::canonicalize(external_tmp.path()).unwrap().join("external_repo");
        fs::create_dir(&external_repo).unwrap();
        let precious_file = external_repo.join("precious.rs");
        fs::write(&precious_file, b"important external content").unwrap();

        let ws = ensure_default_workspace_dir(&home).unwrap();
        fs::write(ws.join("top.txt"), b"123456").unwrap(); // 6 bytes
        let nested = ws.join("nested").join("deep");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("inner.log"), b"abcdefghij").unwrap(); // 10 bytes

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            // 直接软链与嵌套子目录内软链均指向外部 external_repo
            symlink(&external_repo, ws.join("ext_link")).unwrap();
            symlink(&external_repo, nested.join("nested_ext_link")).unwrap();
        }

        let res = fs_clean_default_within_home(&home).unwrap();
        assert_eq!(res["ok"], true);
        assert_eq!(res["path"], ws.to_string_lossy().as_ref());
        assert_eq!(res["remaining_items"], 0);
        // top.txt (6) + inner.log (10) = 16 bytes（绝不计入外部软链文件字节）
        assert_eq!(res["freed_bytes"], 16);
        #[cfg(unix)]
        assert_eq!(res["removed_items"], 6); // top.txt + nested + deep + inner.log + nested_ext_link + ext_link
        #[cfg(not(unix))]
        assert_eq!(res["removed_items"], 4);

        // ~/TakoWorkspace 本身保留为空目录
        assert!(ws.is_dir());
        assert_eq!(fs::read_dir(&ws).unwrap().count(), 0);
        // 外部仓库与文件 100% 完好无损！
        assert!(external_repo.is_dir());
        assert_eq!(fs::read(&precious_file).unwrap(), b"important external content");

        // 若 TakoWorkspace 本身被替换为软链接，必须立刻拒绝执行！
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            fs::remove_dir(&ws).unwrap();
            symlink(&external_repo, &ws).unwrap();
            let err = fs_clean_default_within_home(&home)
                .expect_err("cleaning symlinked TakoWorkspace must be rejected");
            assert!(err.contains("软链接"));
            assert!(precious_file.exists());
            assert_eq!(fs::read(&precious_file).unwrap(), b"important external content");
        }
    }

    #[test]
    fn fs_clean_default_recovers_readonly_trees_without_altering_symlink_targets_and_honors_cancel() {
        let fake_home_tmp = tempfile::tempdir().unwrap();
        let external_tmp = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(fake_home_tmp.path()).unwrap();
        let external_repo = fs::canonicalize(external_tmp.path())
            .unwrap()
            .join("external_ro_repo");
        fs::create_dir(&external_repo).unwrap();
        let external_file = external_repo.join("keep.txt");
        fs::write(&external_file, b"untouched external payload").unwrap();

        let ws = ensure_default_workspace_dir(&home).unwrap();
        let ro_parent = ws.join("ro_dir");
        let ro_nested = ro_parent.join("ro_nested");
        fs::create_dir_all(&ro_nested).unwrap();
        let ro_file = ro_nested.join("locked.txt");
        fs::write(&ro_file, b"readonly1234").unwrap(); // 12 bytes

        #[cfg(unix)]
        {
            use std::os::unix::fs::{symlink, PermissionsExt};
            symlink(&external_repo, ws.join("link_to_ext_dir")).unwrap();
            symlink(&external_file, ro_nested.join("link_to_ext_file")).unwrap();

            // 将内部嵌套目录与文件设为只读 (0555 / 0444)，同时将外部目标也设为只读 (0555 / 0444) 验证绝不被改权
            fs::set_permissions(&ro_file, fs::Permissions::from_mode(0o444)).unwrap();
            fs::set_permissions(&ro_nested, fs::Permissions::from_mode(0o555)).unwrap();
            fs::set_permissions(&ro_parent, fs::Permissions::from_mode(0o555)).unwrap();
            fs::set_permissions(&external_file, fs::Permissions::from_mode(0o444)).unwrap();
            fs::set_permissions(&external_repo, fs::Permissions::from_mode(0o555)).unwrap();
        }

        let cleaned = fs_clean_default_within_home(&home).unwrap();
        assert_eq!(cleaned["ok"], true);
        assert_eq!(cleaned["remaining_items"], 0);
        assert_eq!(cleaned["freed_bytes"], 12);
        #[cfg(unix)]
        assert_eq!(cleaned["removed_items"], 5); // ro_dir + ro_nested + locked.txt + link_to_ext_file + link_to_ext_dir
        assert!(ws.is_dir());
        assert_eq!(fs::read_dir(&ws).unwrap().count(), 0);

        // 验证外部仓库与文件内容及权限 100% 未被篡改
        assert!(external_repo.is_dir());
        assert_eq!(fs::read(&external_file).unwrap(), b"untouched external payload");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::symlink_metadata(&external_file).unwrap().permissions().mode() & 0o777,
                0o444,
                "external symlink target file mode must never be modified"
            );
            assert_eq!(
                fs::symlink_metadata(&external_repo).unwrap().permissions().mode() & 0o777,
                0o555,
                "external symlink target dir mode must never be modified"
            );
            // 恢复权限以便 tempdir 析构清理
            let _ = fs::set_permissions(&external_repo, fs::Permissions::from_mode(0o755));
            let _ = fs::set_permissions(&external_file, fs::Permissions::from_mode(0o644));
        }

        // 验证 cancel 标志置位后立即停止清理
        fs::write(ws.join("stay.txt"), b"hello").unwrap();
        let cancel = AtomicBool::new(true);
        let cancelled_res = fs_clean_default_within_home_with_cancel(&home, &cancel).unwrap();
        assert_eq!(cancelled_res["removed_items"], 0);
        assert_eq!(cancelled_res["remaining_items"], 1);
        assert!(ws.join("stay.txt").exists());
    }

    #[tokio::test]
    async fn handle_rpc_request_fs_list_mkdir_clean_default_end_to_end() {
        let fake_home_tmp = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(fake_home_tmp.path()).unwrap();
        let ws = ensure_default_workspace_dir(&home).unwrap();
        fs::write(ws.join("temp.txt"), b"abcd").unwrap();

        let (tx, mut rx) = mpsc::channel::<Message>(16);
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 91,
            outbound_tx: Some(tx.clone()),
            ..Default::default()
        }));

        // 1. fs.mkdir RPC
        handle_rpc_request_with_home_and_runner(
            json!({
                "type": "rpc.request",
                "req_id": "rpc_fs_mkdir",
                "method": "fs.mkdir",
                "params": {"parent_path": "~/TakoWorkspace", "name": "demo-app"}
            }),
            91,
            tx.clone(),
            rt.clone(),
            Some(home.clone()),
            |_, _, _| async { panic!("fs RPC must not call tako mesh CLI") },
        )
        .await;
        let mkdir_resp: Value = match rx.recv().await.unwrap() {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        assert_eq!(mkdir_resp["ok"], true);
        assert_eq!(mkdir_resp["data"]["created"], true);
        assert_eq!(mkdir_resp["data"]["name"], "demo-app");

        // 2. fs.list RPC
        handle_rpc_request_with_home_and_runner(
            json!({
                "type": "rpc.request",
                "req_id": "rpc_fs_list",
                "method": "fs.list",
                "params": {"path": "~/TakoWorkspace", "show_hidden": false}
            }),
            91,
            tx.clone(),
            rt.clone(),
            Some(home.clone()),
            |_, _, _| async { panic!("fs RPC must not call tako mesh CLI") },
        )
        .await;
        let list_resp: Value = match rx.recv().await.unwrap() {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        assert_eq!(list_resp["ok"], true);
        assert_eq!(list_resp["data"]["entries"][0]["name"], "demo-app");
        assert_eq!(list_resp["data"]["default_workspace_stats"]["item_count"], 2);

        // 3. fs.clean_default RPC（即便恶意传入其他 path 参数也完全忽略，只清 TakoWorkspace）
        handle_rpc_request_with_home_and_runner(
            json!({
                "type": "rpc.request",
                "req_id": "rpc_fs_clean",
                "method": "fs.clean_default",
                "params": {"path": "/"}
            }),
            91,
            tx.clone(),
            rt.clone(),
            Some(home.clone()),
            |_, _, _| async { panic!("fs RPC must not call tako mesh CLI") },
        )
        .await;
        let clean_resp: Value = match rx.recv().await.unwrap() {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        assert_eq!(clean_resp["ok"], true);
        assert_eq!(clean_resp["data"]["path"], ws.to_string_lossy().as_ref());
        assert_eq!(clean_resp["data"]["removed_items"], 2);
        assert_eq!(clean_resp["data"]["freed_bytes"], 4);
        assert_eq!(clean_resp["data"]["remaining_items"], 0);

        // 4. fs.list 越界路径返回 rpc.response { ok: false }
        handle_rpc_request_with_home_and_runner(
            json!({
                "type": "rpc.request",
                "req_id": "rpc_fs_escape",
                "method": "fs.list",
                "params": {"path": "../../etc"}
            }),
            91,
            tx,
            rt,
            Some(home),
            |_, _, _| async { panic!("fs RPC must not call tako mesh CLI") },
        )
        .await;
        let escape_resp: Value = match rx.recv().await.unwrap() {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            _ => panic!("expected text frame"),
        };
        assert_eq!(escape_resp["req_id"], "rpc_fs_escape");
        assert_eq!(escape_resp["ok"], false);
        assert!(!escape_resp["error"].as_str().unwrap_or("").is_empty());
    }

    #[test]
    fn remote_bridge_daemon_args_and_isolated_home_bootstrap() {
        // 1. 默认参数
        let defaults = parse_remote_bridge_daemon_args(&[]).unwrap();
        assert_eq!(defaults.hub_url, None);
        assert_eq!(defaults.api_key_env, DEFAULT_DAEMON_API_KEY_ENV);
        assert_eq!(defaults.require_confirm, None);
        assert!(defaults.sync_dirs.is_empty());

        // 2. 全参数解析（含 --flag val 与 --flag=val 及可重复 --sync-dir）
        let fake_home_tmp = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(fake_home_tmp.path()).unwrap();
        let sync_a = home.join("notes-a");
        let sync_b = home.join("notes-b");
        fs::create_dir_all(&sync_a).unwrap();
        fs::create_dir_all(&sync_b).unwrap();

        let argv: Vec<String> = vec![
            "--hub-url".into(),
            "http://127.0.0.1:8788/hub///".into(),
            "--api-key-env=CUSTOM_E2E_KEY".into(),
            "--require-confirm".into(),
            "false".into(),
            "--sync-dir".into(),
            sync_a.to_string_lossy().into_owned(),
            format!("--sync-dir={}", sync_b.to_string_lossy()),
            "--sync-dir".into(),
            sync_a.to_string_lossy().into_owned(), // 重复路径应去重
        ];
        let parsed = parse_remote_bridge_daemon_args(&argv).unwrap();
        assert_eq!(parsed.hub_url.as_deref(), Some("http://127.0.0.1:8788/hub"));
        assert_eq!(parsed.api_key_env, "CUSTOM_E2E_KEY");
        assert_eq!(parsed.require_confirm, Some(false));
        assert_eq!(parsed.sync_dirs.len(), 3);

        // 3. 非法参数拒绝
        assert!(parse_remote_bridge_daemon_args(&["--hub-url".into(), "ftp://bad".into()]).is_err());
        assert!(
            parse_remote_bridge_daemon_args(&["--hub-url".into(), "https://u:p@h.test/hub".into()])
                .is_err()
        );
        assert!(
            parse_remote_bridge_daemon_args(&["--require-confirm".into(), "maybe".into()]).is_err()
        );
        assert!(parse_remote_bridge_daemon_args(&["--unknown-flag".into()]).is_err());
        assert!(parse_remote_bridge_daemon_args(&["--api-key-env".into(), "BAD-NAME!".into()]).is_err());

        // 4. 在完全隔离的假 $HOME 中执行 bootstrap（不触碰真实 $HOME、不依赖 Keychain）
        let paths = AppPaths::for_test(&home);
        let test_secret = "sk-e2e-isolated-test-key-000111222";
        let summary = bootstrap_remote_bridge_daemon(&paths, &parsed, Some(test_secret)).unwrap();
        assert_eq!(summary.hub_url, "http://127.0.0.1:8788/hub");
        assert_eq!(
            summary.default_workspace,
            home.join(DEFAULT_WORKSPACE_DIR_NAME).to_string_lossy().as_ref()
        );
        assert!(home.join(DEFAULT_WORKSPACE_DIR_NAME).is_dir());
        assert!(Uuid::parse_str(&summary.device_id).is_ok());
        assert!(!summary.require_confirm);
        assert_eq!(summary.sync_dirs.len(), 2);
        assert!(summary.sync_dirs.contains(&sync_a.to_string_lossy().into_owned()));
        assert!(summary.sync_dirs.contains(&sync_b.to_string_lossy().into_owned()));

        // 验证状态文件、认证文件与设备配置均落盘在隔离 $HOME/.tako/switch 下
        let state = read_switch_state(&paths);
        assert_eq!(
            state.remote_hub_url.as_deref(),
            Some("http://127.0.0.1:8788/hub")
        );
        let auth = read_switch_auth(&paths);
        assert_eq!(auth.api_key.as_deref(), Some(test_secret));
        let key_id = auth.active_key_id.clone().expect("active_key_id must be set");
        let dev_cfg = load_or_init_device_config(&device_config_path(&paths));
        assert!(dev_cfg.remote_enabled);
        assert!(!dev_cfg.require_confirm);
        assert_eq!(
            dev_cfg.binding_for_key(&key_id).unwrap().device_id,
            summary.device_id
        );

        // 再次以相同隔离目录、无环境变量重入时复用已有 auth.json 且保持稳定 device_id
        let summary2 = bootstrap_remote_bridge_daemon(&paths, &parsed, None).unwrap();
        assert_eq!(summary2.device_id, summary.device_id);

        // 空白沙盒无环境变量时必须报错
        let empty_home = tempfile::tempdir().unwrap();
        let empty_paths = AppPaths::for_test(empty_home.path());
        assert!(bootstrap_remote_bridge_daemon(&empty_paths, &defaults, None).is_err());
    }

    #[test]
    fn normalize_client_id_supports_all_ide_aliases() {
        let cases = [
            ("antigravity", "agy"),
            ("claude-code", "claude"),
            ("claude_code", "claude"),
            ("cursor", "cursor"),
            ("Cursor", "cursor"),
            ("vscode", "vscode"),
            ("vs-code", "vscode"),
            ("vs_code", "vscode"),
            ("copilot", "vscode"),
            ("GitHub-Copilot", "vscode"),
            ("github_copilot", "vscode"),
            ("cline", "cline"),
            ("roo", "roo"),
            ("roo-code", "roo"),
            ("roo_code", "roo"),
            ("RooCode", "roo"),
            ("windsurf", "windsurf"),
            ("codeium", "windsurf"),
            ("kiro", "kiro"),
            ("kiro-cli", "kiro"),
            ("kiro_cli", "kiro"),
            ("trae", "traex"),
            ("traex", "traex"),
            ("trae-cn", "traex"),
            ("trae_cn", "traex"),
            ("  VS-Code  ", "vscode"),
        ];
        for (raw, expected) in cases {
            assert_eq!(
                normalize_client_id(raw),
                expected,
                "unexpected normalization for {raw:?}"
            );
        }
    }

    #[test]
    fn build_launch_mesh_payload_and_async_mode_gate() {
        // 1. async_mode = true / false 透传
        let payload_async = build_launch_mesh_payload(
            "claude",
            "/tmp/workspace",
            "hello world",
            false,
            true,
            "task-abcd1234",
            Some("claude-sonnet-4"),
        );
        assert_eq!(payload_async["async"], true);
        assert_eq!(payload_async["mode"], "headless");
        assert_eq!(payload_async["client"], "claude");
        assert_eq!(payload_async["cwd"], "/tmp/workspace");
        assert_eq!(payload_async["prompt"], "hello world");
        assert_eq!(payload_async["isolate_worktree"], false);
        assert_eq!(payload_async["name"], "task-abcd1234");
        assert_eq!(payload_async["model"], "claude-sonnet-4");

        let payload_sync = build_launch_mesh_payload(
            "claude",
            "/tmp/git-repo",
            "refactor auth",
            true,
            false,
            "task-ef567890",
            None,
        );
        assert_eq!(payload_sync["async"], false);
        assert_eq!(payload_sync["isolate_worktree"], true);
        assert!(payload_sync.get("model").is_none());

        // 2. 安全门禁：非 Git 目录（如 ~/TakoWorkspace）始终可安全异步秒开；
        //    Git 仓库（含其子目录）在 isolate_worktree && require_confirm 同时为真时保持同步审批闭环。
        let non_git = tempfile::tempdir().unwrap();
        let non_git_str = non_git.path().to_string_lossy();
        assert!(should_use_async_launch(&non_git_str, true, true));
        assert!(should_use_async_launch(&non_git_str, false, true));
        assert!(should_use_async_launch(&non_git_str, true, false));

        let git_root = tempfile::tempdir().unwrap();
        fs::create_dir_all(git_root.path().join(".git")).unwrap();
        let git_sub = git_root.path().join("packages/web");
        fs::create_dir_all(&git_sub).unwrap();

        let git_root_str = git_root.path().to_string_lossy();
        let git_sub_str = git_sub.to_string_lossy();
        assert!(!should_use_async_launch(&git_root_str, true, true));
        assert!(!should_use_async_launch(&git_sub_str, true, true));
        assert!(should_use_async_launch(&git_root_str, false, true));
        assert!(should_use_async_launch(&git_root_str, true, false));
        assert!(should_use_async_launch(&git_sub_str, false, false));
    }

    #[test]
    fn format_mesh_task_summary_handles_async_launch_results() {
        let async_val = json!({
            "ok": true,
            "async": true,
            "sessionId": "claude:async-1",
            "worktreeCreated": true
        });
        assert!(is_async_launch_result("launch", &async_val));
        assert!(!is_async_launch_result("chat", &async_val));
        assert_eq!(
            format_mesh_task_summary("launch", &async_val),
            "已在后台秒速启动，正切入实时会话流"
        );

        let running_val = json!({
            "ok": true,
            "running": true,
            "sessionId": "codex:async-2"
        });
        assert!(is_async_launch_result("launch", &running_val));
        assert_eq!(
            format_mesh_task_summary("launch", &running_val),
            "已在后台秒速启动，正切入实时会话流"
        );

        let async_custom_reply_camel = json!({
            "ok": true,
            "async": true,
            "replyText": "后台已接管，实时输出中"
        });
        assert_eq!(
            format_mesh_task_summary("launch", &async_custom_reply_camel),
            "后台已接管，实时输出中"
        );

        let async_custom_reply_snake = json!({
            "ok": true,
            "async": true,
            "reply_text": "蛇形字段也能正常解析"
        });
        assert_eq!(
            format_mesh_task_summary("launch", &async_custom_reply_snake),
            "蛇形字段也能正常解析"
        );

        let sync_launch_snake = json!({
            "ok": true,
            "reply_text": "同步完成结果"
        });
        assert!(!is_async_launch_result("launch", &sync_launch_snake));
        assert_eq!(
            format_mesh_task_summary("launch", &sync_launch_snake),
            "同步完成结果"
        );

        let failed_async = json!({
            "ok": false,
            "async": true,
            "error": "CLI 启动失败"
        });
        assert!(!is_async_launch_result("launch", &failed_async));
        assert_eq!(format_mesh_task_summary("launch", &failed_async), "CLI 启动失败");
    }

    #[tokio::test]
    async fn try_complete_async_launch_finishes_without_touching_worktree_and_refreshes_heartbeat() {
        let wt_tmp = tempfile::tempdir().unwrap();
        let wt_marker = wt_tmp.path().join("in-progress.txt");
        fs::write(&wt_marker, "active agent work").unwrap();

        let (tx, mut rx) = mpsc::channel::<Message>(16);
        // 预置 in_flight=true, pending=false：当 online=true 触发心跳刷新时，
        // spawn_mesh_heartbeat_refresh 会原子地把 pending 置为 true（零外部子进程依赖）。
        let hb_state = Arc::new(std::sync::Mutex::new((true, false)));
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 95,
            online: true,
            active_device_id: Some("dev-1".to_string()),
            outbound_tx: Some(tx),
            heartbeat_refresh_state: hb_state.clone(),
            ..Default::default()
        }));
        rt.lock().await.active_tasks.insert(
            "task-async-wt".to_string(),
            ActiveTaskEntry {
                conn_id: 95,
                info: RemoteTaskItem {
                    id: "task-async-wt".to_string(),
                    device_id: "dev-1".to_string(),
                    origin: "remote_ui".to_string(),
                    action: "launch".to_string(),
                    target_client: Some("claude".to_string()),
                    model: None,
                    session_id: None,
                    cwd: Some(wt_tmp.path().to_string_lossy().into_owned()),
                    instruction: "run tests".to_string(),
                    status: "running".to_string(),
                    approval_payload: None,
                    result_summary: None,
                    created_at: 1,
                    updated_at: 1,
                },
                work_name: "task-async".to_string(),
                worktree: None,
            },
        );

        let val = json!({
            "ok": true,
            "async": true,
            "running": true,
            "sessionId": "claude:live-async-1",
            "worktreeCreated": true,
            "repoRoot": wt_tmp.path().to_string_lossy(),
            "cwd": wt_tmp.path().to_string_lossy(),
            "branchName": "tako/task-async",
            "baseCommit": "HEAD"
        });
        let summary = format_mesh_task_summary("launch", &val);

        let handled = try_complete_async_launch(
            "launch",
            &val,
            "task-async-wt",
            &summary,
            Some("claude:live-async-1"),
            95,
            &rt,
        )
        .await;
        assert!(handled);
        assert!(rt.lock().await.active_tasks.is_empty());
        assert!(
            wt_marker.exists(),
            "async launch must never delete or clean up active worktree"
        );

        let msg = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("expected task.finished frame")
            .expect("channel open");
        let parsed: Value = match msg {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            other => panic!("unexpected ws frame: {other:?}"),
        };
        assert_eq!(parsed["type"], "task.finished");
        assert_eq!(parsed["task_id"], "task-async-wt");
        assert_eq!(parsed["status"], "done");
        assert_eq!(parsed["session_id"], "claude:live-async-1");
        assert_eq!(
            parsed["result_summary"],
            "已在后台秒速启动，正切入实时会话流"
        );

        // 等待 tokio::spawn 的心跳刷新任务将 pending 标记置位
        let mut triggered = false;
        for _ in 0..50 {
            if hb_state.lock().unwrap().1 {
                triggered = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            triggered,
            "online=true async launch completion must trigger heartbeat refresh"
        );
    }

    #[tokio::test]
    async fn finalize_task_dispatch_failed_async_cleans_up_worktree_and_reports_failed() {
        let base_tmp = tempfile::tempdir().unwrap();
        let repo_dir = base_tmp.path().join("repo");
        let wt_dir = repo_dir.join(".mesh-worktrees").join("task-failed-async");
        fs::create_dir_all(&repo_dir).unwrap();

        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo_dir)
                .output()
                .expect("git must be installed");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };

        git(&["init", "-q"]);
        git(&["config", "user.email", "test@tako.local"]);
        git(&["config", "user.name", "Tako Test"]);
        fs::write(repo_dir.join("README.md"), "hello\n").unwrap();
        git(&["add", "README.md"]);
        git(&["commit", "-q", "-m", "init"]);
        let base_commit = git(&["rev-parse", "HEAD"]);
        fs::create_dir_all(repo_dir.join(".mesh-worktrees")).unwrap();
        git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            "mesh/task-failed-async",
            wt_dir.to_str().unwrap(),
            &base_commit,
        ]);
        assert!(wt_dir.exists());

        let (tx, mut rx) = mpsc::channel::<Message>(16);
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 96,
            outbound_tx: Some(tx),
            ..Default::default()
        }));
        rt.lock().await.active_tasks.insert(
            "task-failed-async".to_string(),
            ActiveTaskEntry {
                conn_id: 96,
                info: RemoteTaskItem {
                    id: "task-failed-async".to_string(),
                    device_id: "dev-1".to_string(),
                    origin: "remote_ui".to_string(),
                    action: "launch".to_string(),
                    target_client: Some("claude".to_string()),
                    model: None,
                    session_id: None,
                    cwd: Some(repo_dir.to_string_lossy().into_owned()),
                    instruction: "broken launch".to_string(),
                    status: "running".to_string(),
                    approval_payload: None,
                    result_summary: None,
                    created_at: 1,
                    updated_at: 1,
                },
                work_name: "task-failed-async".to_string(),
                worktree: None,
            },
        );

        let failed_val = json!({
            "ok": false,
            "async": true,
            "error": "headless agent 进程启动失败",
            "worktreeCreated": true,
            "repoRoot": repo_dir.to_string_lossy(),
            "cwd": wt_dir.to_string_lossy(),
            "branchName": "mesh/task-failed-async",
            "baseCommit": base_commit
        });

        finalize_task_dispatch_result(
            "launch",
            &failed_val,
            "task-failed-async",
            None,
            true,
            96,
            &rt,
        )
        .await;

        assert!(rt.lock().await.active_tasks.is_empty());
        assert!(
            !wt_dir.exists(),
            "failed async launch must clean up created worktree"
        );
        let branch_check = std::process::Command::new("git")
            .args(["branch", "--list", "mesh/task-failed-async"])
            .current_dir(&repo_dir)
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&branch_check.stdout).trim().is_empty(),
            "failed async launch must delete temporary branch"
        );

        let msg = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("expected task.finished frame")
            .expect("channel open");
        let parsed: Value = match msg {
            Message::Text(s) => serde_json::from_str(&s).unwrap(),
            other => panic!("unexpected ws frame: {other:?}"),
        };
        assert_eq!(parsed["type"], "task.finished");
        assert_eq!(parsed["task_id"], "task-failed-async");
        assert_eq!(parsed["status"], "failed");
        assert_eq!(parsed["result_summary"], "headless agent 进程启动失败");
    }

    fn global_bridge_test_lock() -> &'static tokio::sync::Mutex<()> {
        static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
    }

    #[tokio::test]
    async fn check_remote_hub_access_parses_allowed_and_fails_closed() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://127.0.0.1:{}/hub", addr.port());

        let responses: Vec<(&'static str, &'static str)> = vec![
            ("200 OK", r#"{"ok":true,"allowed":true}"#),
            (
                "200 OK",
                r#"{"ok":true,"allowed":false,"reason":"gray_required"}"#,
            ),
            ("200 OK", r#"{"ok":false,"allowed":true}"#),
            ("401 Unauthorized", r#"{"ok":false,"error":"unauthorized"}"#),
            ("403 Forbidden", r#"{"ok":false,"code":"gray_required"}"#),
            ("500 Internal Server Error", r#"{"error":"boom"}"#),
        ];
        let served = Arc::new(AtomicUsize::new(0));
        let served_srv = served.clone();

        let server = tokio::spawn(async move {
            for (status_line, body) in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                served_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_text = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    req_text.starts_with("GET /hub/api/desktop/access "),
                    "unexpected request line: {req_text}"
                );
                let req_lower = req_text.to_ascii_lowercase();
                assert!(
                    req_lower.contains("authorization: bearer sk-access-test"),
                    "missing bearer auth header: {req_text}"
                );
                assert!(
                    req_lower.contains("accept: application/json"),
                    "missing Accept json header: {req_text}"
                );
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let client = Client::builder().no_proxy().build().unwrap();

        assert!(check_remote_hub_access(&client, &base_url, "sk-access-test").await);
        assert!(!check_remote_hub_access(&client, &base_url, "sk-access-test").await);
        assert!(!check_remote_hub_access(&client, &base_url, "sk-access-test").await);
        assert!(!check_remote_hub_access(&client, &base_url, "sk-access-test").await);
        assert!(!check_remote_hub_access(&client, &base_url, "sk-access-test").await);
        assert!(!check_remote_hub_access(&client, &base_url, "sk-access-test").await);

        let _ = server.await;
        assert_eq!(served.load(Ordering::SeqCst), 6);

        // 连接失败 / 空 Key / 空 URL 均严格 fail-closed
        let closed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);
        assert!(
            !check_remote_hub_access(
                &client,
                &format!("http://127.0.0.1:{closed_port}/hub"),
                "sk-access-test"
            )
            .await
        );
        assert!(!check_remote_hub_access(&client, &base_url, "").await);
        assert!(!check_remote_hub_access(&client, "", "sk-access-test").await);
    }

    #[tokio::test]
    async fn bind_if_needed_returns_gray_not_allowed_on_403_gray_required() {
        let _guard = global_bridge_test_lock().lock().await;

        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://127.0.0.1:{}/hub", addr.port());

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req_text = String::from_utf8_lossy(&buf[..n]);
            assert!(
                req_text.starts_with("POST /hub/api/desktop/devices/bind "),
                "unexpected bind request: {req_text}"
            );
            let body = json!({
                "success": false,
                "code": "gray_required",
                "message": "gray whitelist required"
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });

        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("device.json");
        let mut cfg = DeviceConfigFile::new_default();
        cfg.remote_enabled = true;
        save_device_config(&cfg_path, &cfg).unwrap();

        set_cached_remote_hub_access(&base_url, "k-gray-bind", true);
        let client = Client::builder().no_proxy().build().unwrap();
        let outcome = bind_if_needed(&client, &base_url, "sk-test", "k-gray-bind", &cfg_path)
            .await
            .expect("403 gray_required must map to Ok(BindOutcome::GrayNotAllowed)");

        match outcome {
            BindOutcome::GrayNotAllowed(msg) => {
                assert!(msg.contains("gray whitelist required"));
            }
            other => panic!("expected BindOutcome::GrayNotAllowed, got {other:?}"),
        }
        let _ = server.await;

        assert_eq!(
            get_cached_remote_hub_access(&base_url, "k-gray-bind"),
            Some(false),
            "403 gray_required must immediately flip hub_allowed cache to false"
        );
        let reloaded = load_or_init_device_config(&cfg_path);
        assert!(
            reloaded.remote_enabled,
            "gray_required must not mutate remote_enabled like revoked does"
        );
        assert_ne!(
            reloaded
                .binding_for_key("k-gray-bind")
                .map(|b| b.status.as_str()),
            Some("revoked"),
            "gray_required must not mark binding as revoked"
        );
    }

    #[tokio::test]
    async fn remote_hub_access_cache_test_isolation_and_get_remote_state() {
        let _guard = global_bridge_test_lock().lock().await;
        clear_remote_hub_access_cache();
        disconnect_active_ws().await;

        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.switch_dir()).unwrap();

        // 1. 未登录时：直接返回 hubAllowed=false，不发网络请求
        let logged_out_state = get_remote_state_for_paths(&paths, false).await.unwrap();
        assert_eq!(logged_out_state["hubAllowed"], Value::Bool(false));
        assert_eq!(logged_out_state["hub_allowed"], Value::Bool(false));

        // 2. paths.is_test == true 且未配置本地 mock URL（走外网默认地址）：严禁发外网请求，fail-closed 返回 false
        save_switch_auth(&paths, Some("sk-local-test"), None, Some("test")).unwrap();
        let mut st_ext = read_switch_state(&paths);
        st_ext.remote_hub_url = Some("https://tako.shiroha.tech/hub".to_string());
        save_switch_state(&paths, &st_ext).unwrap();
        let isolated_state = get_remote_state_for_paths(&paths, false).await.unwrap();
        assert_eq!(isolated_state["hubAllowed"], Value::Bool(false));
        assert_eq!(isolated_state["hub_allowed"], Value::Bool(false));

        // 3. 配置本地 mock http://127.0.0.1:<port>：首次命中服务端，第二次命中内存缓存，清缓存/强刷后重新探测
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mock_hub_url = format!("http://127.0.0.1:{}/hub", addr.port());
        let hit_count = Arc::new(AtomicUsize::new(0));
        let hit_count_srv = hit_count.clone();

        let server = tokio::spawn(async move {
            let payloads = [
                r#"{"ok":true,"allowed":true}"#,
                r#"{"ok":true,"allowed":false,"reason":"gray_required"}"#,
            ];
            for body in payloads {
                let (mut sock, _) = listener.accept().await.unwrap();
                hit_count_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let mut st_local = read_switch_state(&paths);
        st_local.remote_hub_url = Some(mock_hub_url.clone());
        save_switch_state(&paths, &st_local).unwrap();

        let first = get_remote_state_for_paths(&paths, false).await.unwrap();
        assert_eq!(first["hubAllowed"], Value::Bool(true));
        assert_eq!(first["hub_allowed"], Value::Bool(true));
        assert_eq!(hit_count.load(Ordering::SeqCst), 1);

        // 命中 TTL 内内存缓存，不再请求网关
        let cached = get_remote_state_for_paths(&paths, false).await.unwrap();
        assert_eq!(cached["hubAllowed"], Value::Bool(true));
        assert_eq!(hit_count.load(Ordering::SeqCst), 1);

        // 显式强刷重新探测，感知白名单移除
        let refreshed = get_remote_state_for_paths(&paths, true).await.unwrap();
        assert_eq!(refreshed["hubAllowed"], Value::Bool(false));
        assert_eq!(refreshed["hub_allowed"], Value::Bool(false));
        assert_eq!(hit_count.load(Ordering::SeqCst), 2);
        let _ = server.await;
    }

    #[tokio::test]
    async fn ensure_ws_started_skips_bind_and_clears_error_when_hub_access_denied() {
        let _guard = global_bridge_test_lock().lock().await;
        clear_remote_hub_access_cache();
        disconnect_active_ws().await;

        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mock_hub_url = format!("http://127.0.0.1:{}/hub", addr.port());
        let bind_hits = Arc::new(AtomicUsize::new(0));
        let bind_hits_srv = bind_hits.clone();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req_text = String::from_utf8_lossy(&buf[..n]);
            if req_text.contains("/devices/bind") {
                bind_hits_srv.fetch_add(1, Ordering::SeqCst);
            }
            let body = r#"{"ok":true,"allowed":false,"reason":"gray_required"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.switch_dir()).unwrap();
        save_switch_auth(&paths, Some("sk-non-gray"), None, Some("test")).unwrap();
        let mut st = read_switch_state(&paths);
        st.remote_hub_url = Some(mock_hub_url);
        save_switch_state(&paths, &st).unwrap();
        let cfg_path = device_config_path(&paths);
        let mut cfg = DeviceConfigFile::new_default();
        cfg.remote_enabled = true;
        save_device_config(&cfg_path, &cfg).unwrap();

        ensure_ws_started_if_enabled(&paths).await.unwrap();
        let _ = server.await;

        assert_eq!(
            bind_hits.load(Ordering::SeqCst),
            0,
            "denied /access must short-circuit before /devices/bind"
        );
        {
            let rt = runtime_state();
            let runtime = rt.lock().await;
            assert!(!runtime.online);
            assert!(runtime.stop_tx.is_none());
            assert!(runtime.approval_poll_stop_tx.is_none());
            assert!(runtime.last_error.is_none());
        }

        // 校验 WS 升级 403 gray_required 与 Close(1008, "gray_required") 识别器
        let gray_resp = Response::builder()
            .status(403)
            .body(Some(br#"{"code":"gray_required"}"#.to_vec()))
            .unwrap();
        assert!(is_gray_not_allowed_ws_error(&WsError::Http(gray_resp)));
        let revoked_resp = Response::builder()
            .status(403)
            .body(Some(br#"{"code":"device_revoked"}"#.to_vec()))
            .unwrap();
        assert!(!is_gray_not_allowed_ws_error(&WsError::Http(revoked_resp)));
        let close_gray = CloseFrame {
            code: CloseCode::Policy,
            reason: "gray_required".into(),
        };
        assert!(is_gray_not_allowed_close_frame(Some(&close_gray)));
        assert!(!is_revoked_close_frame(Some(&close_gray)));
    }

    #[tokio::test]
    async fn run_local_sync_internal_stops_cleanly_without_error_on_403_gray_required() {
        let _guard = global_bridge_test_lock().lock().await;
        clear_remote_hub_access_cache();
        disconnect_active_ws().await;

        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mock_hub_url = format!("http://127.0.0.1:{}/hub", addr.port());
        let ws_url = format!("ws://127.0.0.1:{}/hub/api/desktop/device/ws", addr.port());

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req_text = String::from_utf8_lossy(&buf[..n]);
            assert!(
                req_text.starts_with("POST /hub/api/desktop/device/sync/entries "),
                "unexpected sync request: {req_text}"
            );
            let body = r#"{"success":false,"data":{"reason":"gray_required"}}"#;
            let resp = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.switch_dir()).unwrap();
        let docs_dir = tmp.path().join("docs");
        fs::create_dir_all(&docs_dir).unwrap();
        fs::write(docs_dir.join("note.md"), "# Note\nhello").unwrap();

        save_switch_auth(&paths, Some("sk-sync-gray"), None, Some("test")).unwrap();
        let key_id = read_switch_auth(&paths).active_key_id.unwrap();
        let mut st_cfg = read_switch_state(&paths);
        st_cfg.remote_hub_url = Some(mock_hub_url.clone());
        save_switch_state(&paths, &st_cfg).unwrap();

        let cfg_path = device_config_path(&paths);
        let mut cfg = DeviceConfigFile::new_default();
        cfg.remote_enabled = true;
        cfg.sync_dirs = vec![docs_dir.to_string_lossy().into_owned()];
        cfg.set_binding(
            &key_id,
            DeviceBinding {
                device_id: "22222222-2222-4222-8222-222222222222".to_string(),
                device_secret: "sync-sec".to_string(),
                ws_url,
                status: "active".to_string(),
            },
        );
        save_device_config(&cfg_path, &cfg).unwrap();

        set_cached_remote_hub_access(&mock_hub_url, &key_id, true);
        let (stop_tx, stop_rx) = watch::channel(false);
        let (watcher_stop_tx, watcher_stop_rx) = watch::channel(false);
        let (timer_stop_tx, timer_stop_rx) = watch::channel(false);
        {
            let mut rt = runtime_state().lock_owned().await;
            rt.online = true;
            rt.active_key_id = Some(key_id.clone());
            rt.stop_tx = Some(stop_tx);
            rt.watcher_stop_tx = Some(watcher_stop_tx);
            rt.periodic_sync_stop_tx = Some(timer_stop_tx);
            rt.last_error = Some("stale error".to_string());
        }

        run_local_sync_internal(&paths)
            .await
            .expect("local_sync 403 gray_required must stop cleanly with Ok(())");
        let _ = server.await;

        assert_eq!(
            get_cached_remote_hub_access(&mock_hub_url, &key_id),
            Some(false)
        );
        assert!(*stop_rx.borrow(), "WS stop signal must be fired");
        assert!(*watcher_stop_rx.borrow(), "watcher stop signal must be fired");
        assert!(*timer_stop_rx.borrow(), "timer stop signal must be fired");
        {
            let rt = runtime_state();
            let runtime = rt.lock().await;
            assert!(!runtime.online);
            assert!(!runtime.syncing);
            assert!(runtime.stop_tx.is_none());
            assert!(runtime.watcher_stop_tx.is_none());
            assert!(runtime.periodic_sync_stop_tx.is_none());
            assert!(runtime.last_error.is_none());
        }
        let reloaded = load_or_init_device_config(&cfg_path);
        assert!(reloaded.remote_enabled);
        assert_eq!(
            reloaded.binding_for_key(&key_id).map(|b| b.status.as_str()),
            Some("active"),
            "local_sync gray_required must never mark device as revoked"
        );
    }

    #[tokio::test]
    async fn disconnect_active_ws_if_matches_guards_account_switch_and_strict_fail_closed_cache() {
        let _guard = global_bridge_test_lock().lock().await;
        clear_remote_hub_access_cache();
        disconnect_active_ws().await;

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.switch_dir()).unwrap();

        save_switch_auth(&paths, Some("sk-account-a"), None, Some("test")).unwrap();
        let key_a = read_switch_auth(&paths).active_key_id.unwrap();
        save_switch_auth(&paths, Some("sk-account-b"), None, Some("test")).unwrap();
        let key_b = read_switch_auth(&paths).active_key_id.unwrap();
        assert_ne!(key_a, key_b);

        let (stop_tx, stop_rx) = watch::channel(false);
        let active_conn_id = {
            let mut rt = runtime_state().lock_owned().await;
            rt.conn_id = rt.conn_id.wrapping_add(1);
            rt.online = true;
            rt.active_key_id = Some(key_b.clone());
            rt.stop_tx = Some(stop_tx);
            rt.conn_id
        };

        // 旧账号 key_a 的慢回调不得误杀新账号 key_b 的连接
        assert!(
            !disconnect_active_ws_if_matches(&paths, &key_a, active_conn_id, true).await,
            "stale account key_a must not disconnect active account key_b"
        );
        // 相同账号但过期 conn_id 亦不得误杀新连接
        assert!(
            !disconnect_active_ws_if_matches(
                &paths,
                &key_b,
                active_conn_id.wrapping_sub(1),
                true
            )
            .await,
            "stale conn_id must not disconnect active connection"
        );
        assert!(!*stop_rx.borrow());
        {
            let rt = runtime_state();
            let runtime = rt.lock().await;
            assert!(runtime.online);
            assert!(runtime.stop_tx.is_some());
            assert_eq!(runtime.conn_id, active_conn_id);
        }

        // 账号与 conn_id 均匹配时精确断连
        assert!(disconnect_active_ws_if_matches(&paths, &key_b, active_conn_id, true).await);
        assert!(*stop_rx.borrow());
        {
            let rt = runtime_state();
            let runtime = rt.lock().await;
            assert!(!runtime.online);
            assert!(runtime.stop_tx.is_none());
        }

        // P1-R2 复核边界：同账号 + 同 Hub URL 且缓存自然过期/清空（None）不误踢；
        // 切号、登出、换 Hub URL、缓存被置 Some(false) 四种情况全部严格 fail-closed 返回 false。
        let hub_url = "http://127.0.0.1:18765/hub";
        let mut st_hub = read_switch_state(&paths);
        st_hub.remote_hub_url = Some(hub_url.to_string());
        save_switch_state(&paths, &st_hub).unwrap();

        set_cached_remote_hub_access(hub_url, &key_b, true);
        assert!(is_hub_access_still_strictly_allowed(
            &paths,
            hub_url,
            Some(&key_b)
        ));
        // 同账号、同 URL，缓存自然过期或并发清空变 None -> 保持 true 不误踢
        clear_remote_hub_access_cache();
        assert!(
            is_hub_access_still_strictly_allowed(&paths, hub_url, Some(&key_b)),
            "same account & hub URL with expired/cleared cache (None) must not falsely evict"
        );
        // 1) 缓存被明确否决 Some(false) -> 严格 false
        set_cached_remote_hub_access(hub_url, &key_b, false);
        assert!(!is_hub_access_still_strictly_allowed(
            &paths,
            hub_url,
            Some(&key_b)
        ));
        // 恢复为 Some(true)，验证其余 3 种失败边界
        set_cached_remote_hub_access(hub_url, &key_b, true);
        // 2) 切号（磁盘是 key_b，但期望是 key_a）-> 严格 false
        assert!(!is_hub_access_still_strictly_allowed(
            &paths,
            hub_url,
            Some(&key_a)
        ));
        // 3) 换 Hub URL -> 严格 false
        let mut st_other_hub = read_switch_state(&paths);
        st_other_hub.remote_hub_url = Some("http://127.0.0.1:19999/hub".to_string());
        save_switch_state(&paths, &st_other_hub).unwrap();
        assert!(!is_hub_access_still_strictly_allowed(
            &paths,
            hub_url,
            Some(&key_b)
        ));
        save_switch_state(&paths, &st_hub).unwrap();
        // 4) 登出 -> 严格 false
        save_switch_auth(&paths, None, None, None).unwrap();
        assert!(!is_hub_access_still_strictly_allowed(
            &paths,
            hub_url,
            Some(&key_b)
        ));

        // P2-1 + P1-R2：force_refresh 仅推进 epoch 并跳过缓存读取，不提前删除旧 entry，
        // 阻止旧在途探测回写覆盖，待新探测返回后原子更新
        set_cached_remote_hub_access(hub_url, &key_b, true);
        let (cached_before, old_epoch) = begin_remote_hub_access_probe(hub_url, &key_b, false);
        assert_eq!(cached_before, Some(true));
        let (forced_cached, new_epoch) = begin_remote_hub_access_probe(hub_url, &key_b, true);
        assert_eq!(forced_cached, None);
        assert_ne!(old_epoch, new_epoch);
        assert_eq!(
            get_cached_remote_hub_access(hub_url, &key_b),
            Some(true),
            "force_refresh must keep existing entry until HTTP response returns"
        );
        store_remote_hub_access_if_epoch(hub_url, &key_b, false, old_epoch);
        assert_eq!(
            get_cached_remote_hub_access(hub_url, &key_b),
            Some(true),
            "stale epoch must not overwrite cache after force_refresh"
        );
        store_remote_hub_access_if_epoch(hub_url, &key_b, false, new_epoch);
        assert_eq!(get_cached_remote_hub_access(hub_url, &key_b), Some(false));
    }

    #[tokio::test]
    async fn ws_403_chunked_header_and_empty_body_recheck_never_false_revokes() {
        let _guard = global_bridge_test_lock().lock().await;
        clear_remote_hub_access_cache();
        disconnect_active_ws().await;

        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // 1. 共享 payload 判定（code / reason / data 嵌套 / 大小写）
        assert!(is_gray_required_payload(&json!({"code": "gray_required"})));
        assert!(is_gray_required_payload(
            &json!({"reason": "GRAY_REQUIRED"})
        ));
        assert!(is_gray_required_payload(
            &json!({"data": {"reason": "gray_required"}})
        ));
        assert!(is_gray_required_payload(
            &json!({"code": "forbidden", "reason": "gray_required"})
        ));
        assert!(!is_gray_required_payload(
            &json!({"code": "device_revoked"})
        ));

        // 2. chunked 403 / 截断 chunked 403 / 自定义头 403 均直接识别为 gray_required
        let chunked_json = r#"{"reason":"gray_required"}"#;
        let chunked_body = format!(
            "{:x}\r\n{chunked_json}\r\n0\r\n\r\n",
            chunked_json.len()
        )
        .into_bytes();
        let chunked_resp = Response::builder()
            .status(403)
            .body(Some(chunked_body))
            .unwrap();
        assert!(is_gray_not_allowed_ws_error(&WsError::Http(chunked_resp)));

        let partial_json = r#"{"code":"gray_required"}"#;
        let partial_chunked = format!("{:x}\r\n{partial_json}", partial_json.len()).into_bytes();
        let partial_resp = Response::builder()
            .status(403)
            .body(Some(partial_chunked))
            .unwrap();
        assert!(is_gray_not_allowed_ws_error(&WsError::Http(partial_resp)));

        let hdr_resp = Response::builder()
            .status(403)
            .header("x-tako-reason", "gray_required")
            .body(None)
            .unwrap();
        assert!(is_gray_not_allowed_ws_error(&WsError::Http(hdr_resp)));

        let explicit_revoked_resp = Response::builder()
            .status(403)
            .body(Some(br#"{"code":"device_revoked"}"#.to_vec()))
            .unwrap();
        assert!(is_explicit_device_revoked_ws_error(&WsError::Http(
            explicit_revoked_resp
        )));
        let empty_403_resp = Response::builder().status(403).body(None).unwrap();
        assert!(!is_explicit_device_revoked_ws_error(&WsError::Http(
            empty_403_resp
        )));

        // 3. bind_if_needed 兼容 reason: "gray_required"
        {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let base_url = format!("http://127.0.0.1:{}/hub", addr.port());
            let srv = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let body = r#"{"success":false,"data":{"reason":"gray_required"}}"#;
                let resp = format!(
                    "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
            let tmp = tempfile::tempdir().unwrap();
            let cfg_path = tmp.path().join("device.json");
            let client = Client::builder().no_proxy().build().unwrap();
            let out = bind_if_needed(&client, &base_url, "sk-r", "k-reason", &cfg_path)
                .await
                .unwrap();
            assert!(matches!(out, BindOutcome::GrayNotAllowed(_)));
            let _ = srv.await;
        }

        // 4. 真实 run_ws_loop：空 body 403 握手失败 -> 复查 /api/desktop/access 返回 false -> 静默停连且绝不误标 revoked
        {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let hub_url = format!("http://127.0.0.1:{}/hub", addr.port());
            let ws_url = format!("ws://127.0.0.1:{}/hub/api/desktop/device/ws", addr.port());

            let srv = tokio::spawn(async move {
                // 请求 1: WS 握手返回空体 403
                let (mut sock1, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n1 = sock1.read(&mut buf).await.unwrap_or(0);
                let req1 = String::from_utf8_lossy(&buf[..n1]);
                assert!(req1.starts_with("GET /hub/api/desktop/device/ws "));
                let resp1 = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = sock1.write_all(resp1.as_bytes()).await;

                // 请求 2: 只读复查 /api/desktop/access 返回 allowed: false
                let (mut sock2, _) = listener.accept().await.unwrap();
                let n2 = sock2.read(&mut buf).await.unwrap_or(0);
                let req2 = String::from_utf8_lossy(&buf[..n2]);
                assert!(req2.starts_with("GET /hub/api/desktop/access "));
                let body2 = r#"{"ok":true,"allowed":false,"reason":"gray_required"}"#;
                let resp2 = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body2}",
                    body2.len()
                );
                let _ = sock2.write_all(resp2.as_bytes()).await;
            });

            let tmp = tempfile::tempdir().unwrap();
            let paths = AppPaths::for_test(tmp.path());
            fs::create_dir_all(paths.switch_dir()).unwrap();
            save_switch_auth(&paths, Some("sk-ws-403-gray"), None, Some("test")).unwrap();
            let key_id = read_switch_auth(&paths).active_key_id.unwrap();
            let cfg_path = device_config_path(&paths);
            let mut cfg = DeviceConfigFile::new_default();
            cfg.remote_enabled = true;
            cfg.set_binding(
                &key_id,
                DeviceBinding {
                    device_id: "33333333-3333-4333-8333-333333333333".to_string(),
                    device_secret: "ws-sec".to_string(),
                    ws_url: ws_url.clone(),
                    status: "active".to_string(),
                },
            );
            save_device_config(&cfg_path, &cfg).unwrap();

            set_cached_remote_hub_access(&hub_url, &key_id, true);
            let (stop_tx, stop_rx) = watch::channel(false);
            let cid = {
                let mut rt = runtime_state().lock_owned().await;
                rt.conn_id = rt.conn_id.wrapping_add(1);
                rt.active_key_id = Some(key_id.clone());
                rt.stop_tx = Some(stop_tx);
                rt.last_error = Some("old".to_string());
                rt.conn_id
            };

            run_ws_loop(
                cid,
                key_id.clone(),
                ws_url,
                "33333333-3333-4333-8333-333333333333".to_string(),
                "ws-sec".to_string(),
                paths.clone(),
                cfg_path.clone(),
                sync_index_path(&paths, &key_id),
                stop_rx,
            )
            .await;
            let _ = srv.await;

            let reloaded = load_or_init_device_config(&cfg_path);
            assert!(reloaded.remote_enabled, "ambiguous 403 + access=false must keep remote_enabled");
            assert_eq!(
                reloaded.binding_for_key(&key_id).map(|b| b.status.as_str()),
                Some("active"),
                "ambiguous 403 + access=false must NOT mark device revoked"
            );
            assert_eq!(get_cached_remote_hub_access(&hub_url, &key_id), Some(false));
            assert!(runtime_state().lock().await.last_error.is_none());
        }

        // 5. 对照：空 body 403 握手失败且 /api/desktop/access 仍返回 allowed: true -> 确认按真吊销标记 revoked
        {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let ws_url = format!("ws://127.0.0.1:{}/hub/api/desktop/device/ws", addr.port());

            let srv = tokio::spawn(async move {
                let (mut sock1, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let _ = sock1.read(&mut buf).await;
                let resp1 = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = sock1.write_all(resp1.as_bytes()).await;

                let (mut sock2, _) = listener.accept().await.unwrap();
                let _ = sock2.read(&mut buf).await;
                let body2 = r#"{"ok":true,"allowed":true}"#;
                let resp2 = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body2}",
                    body2.len()
                );
                let _ = sock2.write_all(resp2.as_bytes()).await;
            });

            let tmp = tempfile::tempdir().unwrap();
            let paths = AppPaths::for_test(tmp.path());
            fs::create_dir_all(paths.switch_dir()).unwrap();
            save_switch_auth(&paths, Some("sk-ws-403-revoked"), None, Some("test")).unwrap();
            let key_id = read_switch_auth(&paths).active_key_id.unwrap();
            let cfg_path = device_config_path(&paths);
            let mut cfg = DeviceConfigFile::new_default();
            cfg.remote_enabled = true;
            cfg.set_binding(
                &key_id,
                DeviceBinding {
                    device_id: "44444444-4444-4444-8444-444444444444".to_string(),
                    device_secret: "ws-sec".to_string(),
                    ws_url: ws_url.clone(),
                    status: "active".to_string(),
                },
            );
            save_device_config(&cfg_path, &cfg).unwrap();

            let (stop_tx, stop_rx) = watch::channel(false);
            let cid = {
                let mut rt = runtime_state().lock_owned().await;
                rt.conn_id = rt.conn_id.wrapping_add(1);
                rt.active_key_id = Some(key_id.clone());
                rt.stop_tx = Some(stop_tx);
                rt.conn_id
            };

            run_ws_loop(
                cid,
                key_id.clone(),
                ws_url,
                "44444444-4444-4444-8444-444444444444".to_string(),
                "ws-sec".to_string(),
                paths.clone(),
                cfg_path.clone(),
                sync_index_path(&paths, &key_id),
                stop_rx,
            )
            .await;
            let _ = srv.await;

            let reloaded = load_or_init_device_config(&cfg_path);
            assert!(!reloaded.remote_enabled);
            assert_eq!(
                reloaded.binding_for_key(&key_id).map(|b| b.status.as_str()),
                Some("revoked")
            );
        }
    }

    #[tokio::test]
    async fn build_remote_http_client_for_paths_respects_auto_mode_system_route_and_direct_bypass()
    {
        let _guard = global_bridge_test_lock().lock().await;
        clear_remote_hub_access_cache();
        crate::network::invalidate_auto_route_cache();

        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        struct ProxyEnvGuard {
            saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
        }
        impl ProxyEnvGuard {
            fn new(keys: &[&'static str]) -> Self {
                let saved = keys
                    .iter()
                    .map(|k| (*k, std::env::var_os(k)))
                    .collect();
                Self { saved }
            }
        }
        impl Drop for ProxyEnvGuard {
            fn drop(&mut self) {
                for (k, _) in &self.saved {
                    std::env::remove_var(k);
                }
                for (k, v) in &self.saved {
                    if let Some(val) = v {
                        std::env::set_var(k, val);
                    }
                }
                crate::network::invalidate_auto_route_cache();
            }
        }

        const PROXY_ENV_KEYS: &[&str] = &[
            "HTTP_PROXY",
            "http_proxy",
            "HTTPS_PROXY",
            "https_proxy",
            "ALL_PROXY",
            "all_proxy",
            "NO_PROXY",
            "no_proxy",
            "REQUEST_METHOD",
        ];
        let _env_guard = ProxyEnvGuard::new(PROXY_ENV_KEYS);

        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let proxy_hits = Arc::new(AtomicUsize::new(0));
        let proxy_hits_srv = proxy_hits.clone();
        let proxy_srv = tokio::spawn(async move {
            let (mut sock, _) = proxy_listener.accept().await.unwrap();
            proxy_hits_srv.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"ok":true,"allowed":true}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });

        let proxy_url = format!("http://127.0.0.1:{}", proxy_addr.port());
        // 先清空全部大小写变体再设值，兼容 Windows 环境变量大小写不敏感特性（避免 remove_var("http_proxy") 误删刚设好的 HTTP_PROXY）。
        for key in PROXY_ENV_KEYS {
            std::env::remove_var(key);
        }
        std::env::set_var("HTTP_PROXY", &proxy_url);
        std::env::set_var("NO_PROXY", "127.0.0.1,localhost,::1");

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.switch_dir()).unwrap();

        // 1. ProxyMode::Auto（compat bypass_system_proxy 仍为 true）+ 路由缓存命中 EffectiveRoute::System：
        //    必须通过系统代理路由命中 mock proxy，而不是硬编码 .no_proxy()。
        let mut state = read_switch_state(&paths);
        state.set_proxy_mode(crate::config::ProxyMode::Auto);
        assert!(state.bypass_system_proxy);
        save_switch_state(&paths, &state).unwrap();

        let remote_origin = "http://remote-hub-auto-route-test.invalid";
        let remote_hub = format!("{remote_origin}/hub");
        let fallback = crate::network::note_route_failure_and_fallback(
            &paths,
            remote_origin,
            crate::config::ProxyMode::Auto,
            crate::network::EffectiveRoute::Direct,
        )
        .await;
        assert_eq!(fallback, Some(crate::network::EffectiveRoute::System));

        let auto_client = build_remote_http_client_for_paths(
            &paths,
            Duration::from_secs(5),
            &remote_hub,
        )
        .await
        .unwrap();
        assert!(
            check_remote_hub_access(&auto_client, &remote_hub, "sk-auto-system-route").await,
            "ProxyMode::Auto with cached EffectiveRoute::System must route through system proxy"
        );
        assert_eq!(proxy_hits.load(Ordering::SeqCst), 1);
        let _ = proxy_srv.await;

        // 2. ProxyMode::Direct：即使 HTTP_PROXY 存在也绝不走代理
        state.set_proxy_mode(crate::config::ProxyMode::Direct);
        save_switch_state(&paths, &state).unwrap();
        let direct_client = build_remote_http_client_for_paths(
            &paths,
            Duration::from_secs(2),
            &remote_hub,
        )
        .await
        .unwrap();
        assert!(!check_remote_hub_access(&direct_client, &remote_hub, "sk-direct-route").await);
        assert_eq!(proxy_hits.load(Ordering::SeqCst), 1);

        // 3. 测试环境本地 loopback mock hub：保持 .no_proxy() 直连，不受代理环境变量干扰
        let local_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local_addr = local_listener.local_addr().unwrap();
        let local_hub = format!("http://127.0.0.1:{}/hub", local_addr.port());
        let local_srv = tokio::spawn(async move {
            let (mut sock, _) = local_listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"ok":true,"allowed":true}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });
        let local_client = build_remote_http_client_for_paths(
            &paths,
            Duration::from_secs(3),
            &local_hub,
        )
        .await
        .unwrap();
        assert!(check_remote_hub_access(&local_client, &local_hub, "sk-local-mock").await);
        let _ = local_srv.await;
    }

    #[tokio::test]
    async fn write_commands_fail_closed_when_not_whitelisted_or_logged_out() {
        let _guard = global_bridge_test_lock().lock().await;
        clear_remote_hub_access_cache();
        disconnect_active_ws().await;

        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.switch_dir()).unwrap();
        let sync_dir = tmp.path().join("docs-sync");
        fs::create_dir_all(&sync_dir).unwrap();
        let cfg_path = device_config_path(&paths);

        // 1. 未登录：所有写命令 fail-closed 且绝不创建 device.json
        assert!(set_remote_prefs_for_paths(&paths, Some(true), Some(false))
            .await
            .is_err());
        assert!(add_sync_dir_for_paths(&paths, sync_dir.clone())
            .await
            .is_err());
        assert!(remove_sync_dir_for_paths(&paths, sync_dir.to_string_lossy().into_owned())
            .await
            .is_err());
        assert!(!cfg_path.exists());

        // 2. 已登录但非白名单（/api/desktop/access 返回 allowed: false）：
        //    全部写命令被拒绝且已有的 device.json 原封不动
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hub_url = format!("http://127.0.0.1:{}/hub", addr.port());
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"ok":true,"allowed":false,"reason":"gray_required"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });

        save_switch_auth(&paths, Some("sk-non-whitelist-guard"), None, Some("test")).unwrap();
        let mut st = read_switch_state(&paths);
        st.remote_hub_url = Some(hub_url.clone());
        save_switch_state(&paths, &st).unwrap();

        let mut initial_cfg = DeviceConfigFile::new_default();
        initial_cfg.remote_enabled = false;
        initial_cfg.require_confirm = true;
        initial_cfg.sync_dirs = vec!["/existing/dir".to_string()];
        save_device_config(&cfg_path, &initial_cfg).unwrap();
        let before_raw = fs::read_to_string(&cfg_path).unwrap();

        let err1 = set_remote_prefs_for_paths(&paths, Some(true), Some(false))
            .await
            .unwrap_err();
        assert!(err1.contains("授权") || err1.contains("权限"));
        let err2 = add_sync_dir_for_paths(&paths, sync_dir.clone())
            .await
            .unwrap_err();
        assert!(err2.contains("授权") || err2.contains("权限"));
        let err3 = remove_sync_dir_for_paths(&paths, "/existing/dir".to_string())
            .await
            .unwrap_err();
        assert!(err3.contains("授权") || err3.contains("权限"));
        assert_eq!(fs::read_to_string(&cfg_path).unwrap(), before_raw);
        let _ = srv.await;
    }

    #[tokio::test]
    async fn bind_if_needed_rejects_untrusted_origin_or_downgraded_ws_url_without_persisting_secret() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // HTTPS Hub 返回明文 ws:// 或带凭据 userinfo 的 ws_url 一律判定非同源
        assert!(!is_same_hub_origin(
            "ws://tako.shiroha.tech/hub/api/desktop/device/ws",
            "https://tako.shiroha.tech/hub"
        ));
        assert!(!is_same_hub_origin(
            "wss://user:pass@tako.shiroha.tech/hub/api/desktop/device/ws",
            "https://tako.shiroha.tech/hub"
        ));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let port = addr.port();
        let base_url = format!("http://127.0.0.1:{port}/hub");

        let bad_ws_urls = vec![
            format!("ws://evil.example:{port}/hub/api/desktop/device/ws"),
            format!("ws://127.0.0.1:{}/hub/api/desktop/device/ws", port.wrapping_add(1)),
            format!("ws://127.0.0.1:{port}/api/desktop/device/ws"),
            format!("wss://127.0.0.1:{port}/hub/api/desktop/device/ws"),
            format!("ws://user:pass@127.0.0.1:{port}/hub/api/desktop/device/ws"),
        ];
        let cases_len = bad_ws_urls.len();

        let server = tokio::spawn(async move {
            for bad_ws in bad_ws_urls {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let body = json!({
                    "success": true,
                    "data": {
                        "device_id": "33333333-3333-4333-8333-333333333333",
                        "device_secret": "should-never-be-saved",
                        "ws_url": bad_ws,
                    }
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("device.json");
        let client = Client::builder().no_proxy().build().unwrap();

        for idx in 0..cases_len {
            let key_id = format!("k-bad-ws-{idx}");
            let res = if idx % 2 == 0 {
                bind_if_needed(&client, &base_url, "sk-bind-origin", &key_id, &cfg_path).await
            } else {
                bind_if_needed_with_wait(
                    &client,
                    &base_url,
                    "sk-bind-origin",
                    &key_id,
                    &cfg_path,
                    10,
                )
                .await
            };
            let err = res.expect_err("untrusted or mismatched ws_url must fail closed");
            assert!(
                err.contains("ws_url"),
                "unexpected bind error message: {err}"
            );

            let disk_cfg = load_or_init_device_config(&cfg_path);
            if let Some(binding) = disk_cfg.binding_for_key(&key_id) {
                assert_ne!(binding.status, "active");
                assert!(
                    binding.device_secret.is_empty(),
                    "device_secret must never be persisted on ws_url origin mismatch"
                );
                assert!(
                    binding.ws_url.is_empty(),
                    "untrusted ws_url must never be persisted"
                );
            }
        }
        let _ = server.await;
    }

    #[tokio::test]
    async fn send_json_via_runtime_aborts_on_account_switch_conn_id_change_without_leaking() {
        let (tx_b, mut rx_b) = mpsc::channel::<Message>(8);
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 200,
            outbound_tx: None,
            ..Default::default()
        }));

        let rt_switch = rt.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            let mut st = rt_switch.lock().await;
            st.conn_id = 201;
            st.outbound_tx = Some(tx_b);
        });

        let started = tokio::time::Instant::now();
        let sent = send_json_via_runtime(
            &rt,
            200,
            json!({
                "type": "task.finished",
                "task_id": "task-account-a",
                "result_summary": "ACCOUNT_A_SECRET_SUMMARY"
            }),
        )
        .await;
        assert!(
            !sent,
            "stale conn_id must abort sending after account switch"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "conn_id mismatch must abort retry loop promptly instead of waiting full 5s"
        );
        assert!(
            rx_b.try_recv().is_err(),
            "Account B channel must receive zero frames from Account A"
        );
    }

    #[tokio::test]
    async fn concurrent_account_switch_isolates_task_pipeline_diff_decision_and_cleans_worktrees() {
        let init_git_worktree = |root: &Path, slug: &str, diff_body: &str| -> (PathBuf, PathBuf, String) {
            let repo_dir = root.join(format!("repo-{slug}"));
            let wt_dir = repo_dir.join(".mesh-worktrees").join(slug);
            fs::create_dir_all(&repo_dir).unwrap();

            let git = |dir: &Path, args: &[&str]| {
                let out = std::process::Command::new("git")
                    .args(args)
                    .current_dir(dir)
                    .output()
                    .expect("git must be installed");
                assert!(
                    out.status.success(),
                    "git {:?} failed: {}",
                    args,
                    String::from_utf8_lossy(&out.stderr)
                );
                String::from_utf8_lossy(&out.stdout).trim().to_string()
            };

            git(&repo_dir, &["init", "-q"]);
            git(&repo_dir, &["config", "user.email", "test@tako.local"]);
            git(&repo_dir, &["config", "user.name", "Tako Test"]);
            git(&repo_dir, &["config", "core.autocrlf", "false"]);
            fs::write(repo_dir.join("README.md"), "base-line\n").unwrap();
            git(&repo_dir, &["add", "README.md"]);
            git(&repo_dir, &["commit", "-q", "-m", "init"]);
            let base_commit = git(&repo_dir, &["rev-parse", "HEAD"]);
            fs::create_dir_all(repo_dir.join(".mesh-worktrees")).unwrap();
            let branch = format!("mesh/{slug}");
            git(
                &repo_dir,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    &branch,
                    wt_dir.to_str().unwrap(),
                    &base_commit,
                ],
            );
            fs::write(wt_dir.join("secret_change.txt"), diff_body).unwrap();
            (repo_dir, wt_dir, base_commit)
        };

        let tmp = tempfile::tempdir().unwrap();
        let confidential_diff = "ALICE_PRIVATE_DIFF_LINE\n".repeat(400);

        // 1. require_confirm = true：inspect_worktree_changes 期间并发切号至账号 B，
        //    必须丢弃审批帧、不入库 pending_approvals，并清理账号 A 的临时 worktree 与分支
        let (repo_1, wt_1, base_1) =
            init_git_worktree(tmp.path(), "task-switch-race1", &confidential_diff);
        let (repo_2, wt_2, base_2) =
            init_git_worktree(tmp.path(), "task-switch-race2", &confidential_diff);

        let (tx_a, _rx_a) = mpsc::channel::<Message>(16);
        let (tx_b, mut rx_b) = mpsc::channel::<Message>(16);
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 300,
            online: true,
            active_device_id: Some("dev-alice".to_string()),
            outbound_tx: Some(tx_a),
            ..Default::default()
        }));
        for (tid, rdir) in [("task-switch-race1", &repo_1), ("task-switch-race2", &repo_2)] {
            rt.lock().await.active_tasks.insert(
                tid.to_string(),
                ActiveTaskEntry {
                    conn_id: 300,
                    info: RemoteTaskItem {
                        id: tid.to_string(),
                        device_id: "dev-alice".to_string(),
                        origin: "mobile_text".to_string(),
                        action: "launch".to_string(),
                        target_client: Some("claude".to_string()),
                        model: None,
                        session_id: Some("claude:alice".to_string()),
                        cwd: Some(rdir.to_string_lossy().into_owned()),
                        instruction: "edit code".to_string(),
                        status: "running".to_string(),
                        approval_payload: None,
                        result_summary: None,
                        created_at: 1,
                        updated_at: 1,
                    },
                    work_name: tid.to_string(),
                    worktree: None,
                },
            );
        }

        let val_1 = json!({
            "ok": true,
            "worktreeCreated": true,
            "repoRoot": repo_1.to_string_lossy(),
            "cwd": wt_1.to_string_lossy(),
            "branchName": "mesh/task-switch-race1",
            "baseCommit": base_1,
        });
        let val_2 = json!({
            "ok": true,
            "worktreeCreated": true,
            "repoRoot": repo_2.to_string_lossy(),
            "cwd": wt_2.to_string_lossy(),
            "branchName": "mesh/task-switch-race2",
            "baseCommit": base_2,
        });

        let rt_fin = rt.clone();
        let rt_sw = rt.clone();
        tokio::join!(
            async move {
                finalize_task_dispatch_result(
                    "launch",
                    &val_1,
                    "task-switch-race1",
                    Some("claude:alice"),
                    true,
                    300,
                    &rt_fin,
                )
                .await;
            },
            async move {
                tokio::task::yield_now().await;
                let mut st = rt_sw.lock().await;
                st.conn_id = 301;
                st.active_device_id = Some("dev-bob".to_string());
                st.outbound_tx = Some(tx_b);
                // 模拟切号清空或保留残留项两种情形：保留 task-switch-race2 但其 conn_id 仍为 300 != 301
                st.active_tasks.remove("task-switch-race1");
                let pending = st.pending_approvals.clone();
                drop(st);
                for (_, stale_wt) in pending.drain_all().await {
                    let _ =
                        tokio::task::spawn_blocking(move || reject_and_cleanup(&stale_wt)).await;
                }
            }
        );

        // 确定性验证：即便 active_tasks 中仍有旧 conn_id=300 条目，当 st.conn_id 已升至 301 时也必须拦截并清理
        finalize_task_dispatch_result(
            "launch",
            &val_2,
            "task-switch-race2",
            Some("claude:alice"),
            true,
            300,
            &rt,
        )
        .await;

        assert!(
            rx_b.try_recv().is_err(),
            "Account B must never receive Account A diff_preview or task frames"
        );
        let pending_ids = rt.lock().await.pending_approvals.list_task_ids().await;
        assert!(
            pending_ids.is_empty(),
            "stale account worktree must not remain in pending_approvals: {pending_ids:?}"
        );
        assert!(!wt_1.exists(), "race1 worktree must be cleaned up");
        assert!(!wt_2.exists(), "race2 worktree must be cleaned up");
        for (repo, br) in [
            (&repo_1, "mesh/task-switch-race1"),
            (&repo_2, "mesh/task-switch-race2"),
        ] {
            let out = std::process::Command::new("git")
                .args(["branch", "--list", br])
                .current_dir(repo)
                .output()
                .unwrap();
            assert!(
                String::from_utf8_lossy(&out.stdout).trim().is_empty(),
                "stale temporary branch {br} must be deleted"
            );
        }

        // 2. require_confirm = false（自动合入分支）：切号后绝不把旧账号补丁合入主仓，且清理临时分支
        let (repo_3, wt_3, base_3) =
            init_git_worktree(tmp.path(), "task-switch-auto", "AUTO_APPLY_SHOULD_NOT_LAND\n");
        let val_3 = json!({
            "ok": true,
            "worktreeCreated": true,
            "repoRoot": repo_3.to_string_lossy(),
            "cwd": wt_3.to_string_lossy(),
            "branchName": "mesh/task-switch-auto",
            "baseCommit": base_3,
        });
        finalize_task_dispatch_result(
            "launch",
            &val_3,
            "task-switch-auto",
            None,
            false,
            300,
            &rt,
        )
        .await;
        assert!(
            !repo_3.join("secret_change.txt").exists(),
            "stale conn_id must never auto-apply worktree changes to main repo"
        );
        assert!(!wt_3.exists(), "stale auto-apply worktree must be cleaned up");
        assert!(rx_b.try_recv().is_err());

        // 3. handle_task_decision 与 handle_task_dispatch 携带旧 conn_id=300 时必须静默丢弃
        let (repo_4, wt_4, base_4) =
            init_git_worktree(tmp.path(), "task-switch-dec", "DECISION_SHOULD_NOT_APPLY\n");
        let target_4 = WorktreeTarget {
            repo_root: repo_4.clone(),
            worktree_path: wt_4.clone(),
            branch_name: "mesh/task-switch-dec".to_string(),
            base_commit: base_4,
        };
        {
            let pending = rt.lock().await.pending_approvals.clone();
            pending
                .insert("task-switch-dec".to_string(), target_4.clone())
                .await;
        }
        handle_task_decision(
            json!({
                "type": "task.decision",
                "task_id": "task-switch-dec",
                "decision": "approve",
            }),
            300,
            rt.clone(),
        )
        .await;
        assert!(
            !repo_4.join("secret_change.txt").exists(),
            "stale conn_id decision must not approve or apply changes"
        );
        let _ = reject_and_cleanup(&target_4);

        handle_task_dispatch(
            json!({
                "type": "task.dispatch",
                "task_id": "task-stale-dispatch",
                "action": "launch",
                "model": "--bad-flag",
            }),
            300,
            "dev-alice".to_string(),
            rt.clone(),
        )
        .await;
        assert!(
            rx_b.try_recv().is_err(),
            "stale conn_id dispatch must not emit frames to Account B"
        );
    }

    #[test]
    fn kill_process_tree_guards_boundary_pids_and_terminates_isolated_child_group() {
        // 边界非法 PID（0、1、i32::MAX+1 溢出边界、u32::MAX）必须安全空操作返回，绝不 panic 或误杀自身进程组
        for invalid_pid in [0u32, 1u32, (i32::MAX as u32) + 1, u32::MAX] {
            kill_process_tree(invalid_pid);
        }

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let mut child = std::process::Command::new("sh")
                .args(["-c", "sleep 30"])
                .process_group(0)
                .spawn()
                .expect("spawn isolated sleep process group");
            let pid = child.id();
            assert!(pid > 1 && pid <= i32::MAX as u32);
            kill_process_tree(pid);
            let status = child.wait().expect("wait killed child");
            assert!(!status.success(), "killed child group must not exit 0");
        }
    }

    #[tokio::test]
    async fn validate_task_id_and_sanitize_short_id_prevent_empty_and_wildcard_injection() {
        for valid in [
            "550e8400-e29b-41d4-a716-446655440000",
            " task_01234567-89ab-4cde-8f01-23456789abcd ",
            "task-123_abc",
            "a1",
            &"t".repeat(MAX_TASK_ID_CHARS),
        ] {
            let checked = validate_task_id(valid).expect("valid task_id must pass");
            assert_eq!(checked, valid.trim());
            let short = sanitize_task_short_id(&checked).expect("short_id must be non-empty");
            assert!(!short.is_empty() && short.len() <= 16);
            assert!(short
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')));
        }

        for invalid in [
            "",
            "   ",
            "*",
            "?",
            "task-*",
            "task-?",
            "task-[a-z]",
            "../escape",
            "mesh/task-1",
            "-leading-dash",
            "---",
            "___",
            "-_-_",
            "task id with spaces",
            "task\nid",
            "task\u{0000}id",
            &"x".repeat(MAX_TASK_ID_CHARS + 1),
        ] {
            assert!(
                validate_task_id(invalid).is_err(),
                "invalid task_id must be rejected: {invalid:?}"
            );
        }

        assert_eq!(sanitize_task_short_id("  **??--abc_123--** "), Some("abc_123".to_string()));
        assert_eq!(sanitize_task_short_id("***???---___"), None);
        assert_eq!(sanitize_task_short_id("   "), None);

        let (tx, mut rx) = mpsc::channel::<Message>(8);
        let rt = Arc::new(Mutex::new(RemoteRuntimeState {
            conn_id: 401,
            outbound_tx: Some(tx),
            ..Default::default()
        }));
        for bad_tid in ["", "   ", "*", "task-*", "../evil", "---"] {
            handle_task_dispatch(
                json!({
                    "type": "task.dispatch",
                    "task_id": bad_tid,
                    "action": "launch",
                    "model": "--bad-model",
                }),
                401,
                "dev-1".to_string(),
                rt.clone(),
            )
            .await;
        }
        assert!(rt.lock().await.active_tasks.is_empty());
        assert!(rx.try_recv().is_err());
    }
}
