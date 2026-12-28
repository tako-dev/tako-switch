//! HMAC-SHA256 防重放远程接入、载荷绑定 PIN 校验、本机防爆破锁定、Fail-Closed 门禁与 Tauri 控制命令。

#[path = "remote_control_ops.rs"]
mod ops;
#[path = "remote_control_policy.rs"]
mod policy;

#[cfg(test)]
#[path = "remote_control_tests.rs"]
mod tests;

pub use ops::parse_jpeg_dimensions;
pub use policy::{check_command_blacklist, classify_command_risk, is_valid_pin, redact_remote_output};

use crate::config::AppPaths;
use crate::keep_awake;
use crate::remote_bridge::{
    device_config_path, load_or_init_device_config, save_device_config, DeviceConfigFile,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;
use uuid::Uuid;

pub const SIG_WINDOW_MS: i64 = 30_000;
pub const NONCE_CACHE_CAPACITY: usize = 1024;
pub const NONCE_CACHE_TTL_MS: i64 = 60_000;
pub const AUDIT_RING_CAPACITY: usize = 50;
pub const MAX_SCREENSHOT_BYTES: usize = 512 * 1024;
pub const MAX_EXEC_OUTPUT_BYTES: usize = 16 * 1024;
pub const PIN_MAX_FAILURES: u32 = 5;
pub const PIN_LOCKOUT_SECS: u64 = 15 * 60;
pub const REMOTE_CONTROL_DISABLED_ERR: &str =
    "remote_control_disabled: 请先在电脑端 Tako Switch 开启「允许远程接入与 AI 操控」";

const CTRL_KEY_DOMAIN: &[u8] = b"tako-remote-ctrl-v1:";
const PIN_KEY_DOMAIN: &[u8] = b"tako-remote-pin-v1:";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAuditEntry {
    pub id: String,
    pub ts_ms: i64,
    pub method: String,
    pub summary: String,
    pub ok: bool,
    pub risk_level: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteControlStatus {
    pub keep_awake: bool,
    pub keep_awake_active: bool,
    pub keep_awake_backend: String,
    pub remote_control_enabled: bool,
    pub remote_control_require_confirm: bool,
    pub remote_control_has_pin: bool,
    pub active_remote_ops: u32,
    pub audit_log: Vec<RemoteAuditEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecRiskLevel { Readonly, Standard, HighRisk }

impl ExecRiskLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Readonly => "readonly",
            Self::Standard => "standard",
            Self::HighRisk => "high_risk",
        }
    }
}

#[derive(Debug, Clone)]
struct CachedPrefs {
    keep_awake: bool,
    remote_control_enabled: bool,
    remote_control_require_confirm: bool,
    remote_control_has_pin: bool,
}

impl Default for CachedPrefs {
    fn default() -> Self {
        Self { keep_awake: true, remote_control_enabled: false, remote_control_require_confirm: true, remote_control_has_pin: false }
    }
}

pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().into()
}

pub fn sha256_hex(data: &[u8]) -> String { hex::encode(sha256_bytes(data)) }

/// 纯 RFC 2104 HMAC-SHA256（基于已有 `sha2::Sha256`，零外部依赖）。
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k_block = [0u8; 64];
    if key.len() > 64 { k_block[..32].copy_from_slice(&sha256_bytes(key)); } else { k_block[..key.len()].copy_from_slice(key); }
    let (mut ipad, mut opad) = ([0x36u8; 64], [0x5cu8; 64]);
    for i in 0..64 { ipad[i] ^= k_block[i]; opad[i] ^= k_block[i]; }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_digest = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_digest);
    outer.finalize().into()
}

pub fn hmac_sha256_hex(key: &[u8], msg: &[u8]) -> String { hex::encode(hmac_sha256(key, msg)) }

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() { return false; }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) { diff |= x ^ y; }
    diff == 0
}

pub fn derive_remote_ctrl_key(device_secret: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(CTRL_KEY_DOMAIN);
    h.update(device_secret.as_bytes());
    h.finalize().into()
}

pub fn derive_pin_key_hex(pin: &str) -> String {
    let mut h = Sha256::new();
    h.update(PIN_KEY_DOMAIN);
    h.update(pin.as_bytes());
    hex::encode(h.finalize())
}

pub fn compute_request_hmac(
    ctrl_key: &[u8; 32], req_id: &str, method: &str, ts_ms: i64, nonce: &str, payload_sha256: &str,
) -> String {
    hmac_sha256_hex(ctrl_key, format!("v1|{req_id}|{method}|{ts_ms}|{nonce}|{payload_sha256}").as_bytes())
}

/// 载荷绑定的 PIN 校验摘要（与 Go 端 `ComputeRemotePinProof` 逐字节一致）。
pub fn compute_pin_proof(pin_key: &[u8], method: &str, ts_ms: i64, nonce: &str, payload_sha256: &str) -> String {
    hmac_sha256_hex(pin_key, format!("{method}|{ts_ms}|{nonce}|{payload_sha256}").as_bytes())
}

type NonceReplayState = (VecDeque<(String, Instant)>, HashMap<String, Instant>);

/// 有界单调时钟防重放 Nonce 缓存：不受系统挂钟回拨影响，满容且均在窗口内时拒绝新请求而非淘汰窗口内记录。
pub struct NonceReplayCache {
    capacity: usize,
    ttl: Duration,
    inner: Mutex<NonceReplayState>,
}

impl NonceReplayCache {
    pub fn new(capacity: usize, ttl_ms: i64) -> Self {
        Self {
            capacity: capacity.max(1),
            ttl: Duration::from_millis(ttl_ms.max(1) as u64),
            inner: Mutex::new((VecDeque::new(), HashMap::new())),
        }
    }

    pub fn check_and_record(&self, nonce: &str, _wall_now_ms: i64) -> bool {
        self.check_and_record_at(nonce, Instant::now())
    }

    pub fn check_and_record_at(&self, nonce: &str, now: Instant) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (queue, map) = &mut *guard;
        while let Some((old, inserted)) = queue.front() {
            if now.saturating_duration_since(*inserted) > self.ttl {
                let (exp_k, exp_t) = (old.clone(), *inserted);
                queue.pop_front();
                if map.get(&exp_k) == Some(&exp_t) { map.remove(&exp_k); }
            } else { break; }
        }
        if map.contains_key(nonce) || map.len() >= self.capacity {
            return false;
        }
        queue.push_back((nonce.to_string(), now));
        map.insert(nonce.to_string(), now);
        true
    }
}

/// 本机权威 PIN 防爆破锁定器（单调时钟，连续 5 次错误锁定 15 分钟，成功或修改 PIN 后清零）。
pub struct PinLockout {
    max_failures: u32,
    lockout_dur: Duration,
    inner: Mutex<(u32, Option<Instant>)>,
}

impl PinLockout {
    pub fn new(max_failures: u32, lockout_secs: u64) -> Self {
        Self {
            max_failures: max_failures.max(1),
            lockout_dur: Duration::from_secs(lockout_secs.max(1)),
            inner: Mutex::new((0, None)),
        }
    }

    pub fn is_locked_at(&self, now: Instant) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(until) = guard.1 {
            if now < until { return true; }
            guard.1 = None;
        }
        false
    }

    /// 记录一次错误 PIN；若达到阈值并进入锁定则返回 `true`。
    pub fn record_failure_at(&self, now: Instant) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.0 = guard.0.saturating_add(1);
        if guard.0 >= self.max_failures {
            guard.0 = 0;
            guard.1 = Some(now + self.lockout_dur);
            return true;
        }
        false
    }

    pub fn reset(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.0 = 0;
        guard.1 = None;
    }
}

struct RemoteControlRuntime {
    nonce_cache: NonceReplayCache,
    pin_lockout: PinLockout,
    audit_ring: Mutex<VecDeque<RemoteAuditEntry>>,
    cached_prefs: Mutex<CachedPrefs>,
    config_mu: Mutex<()>,
    active_ops: AtomicU32,
    sig_failures: AtomicU64,
    cancel_tx: watch::Sender<u64>,
}

impl RemoteControlRuntime {
    fn new() -> Self {
        let (cancel_tx, _) = watch::channel(0u64);
        Self {
            nonce_cache: NonceReplayCache::new(NONCE_CACHE_CAPACITY, NONCE_CACHE_TTL_MS),
            pin_lockout: PinLockout::new(PIN_MAX_FAILURES, PIN_LOCKOUT_SECS),
            audit_ring: Mutex::new(VecDeque::with_capacity(AUDIT_RING_CAPACITY)),
            cached_prefs: Mutex::new(CachedPrefs::default()),
            config_mu: Mutex::new(()),
            active_ops: AtomicU32::new(0),
            sig_failures: AtomicU64::new(0),
            cancel_tx,
        }
    }

    fn record_audit(&self, method: &str, summary: &str, ok: bool, risk_level: &str) {
        let entry = RemoteAuditEntry {
            id: Uuid::new_v4().to_string(), ts_ms: now_millis(),
            method: method.to_string(),
            summary: truncate_utf8(&redact_remote_output(summary), 240),
            ok, risk_level: risk_level.to_string(),
        };
        let mut ring = self.audit_ring.lock().unwrap_or_else(|e| e.into_inner());
        ring.push_front(entry);
        while ring.len() > AUDIT_RING_CAPACITY { ring.pop_back(); }
    }

    fn snapshot_audit(&self) -> Vec<RemoteAuditEntry> {
        self.audit_ring.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect()
    }

    fn cancel_inflight(&self) {
        let next = self.cancel_tx.borrow().saturating_add(1);
        let _ = self.cancel_tx.send(next);
    }

    fn subscribe_cancel(&self) -> watch::Receiver<u64> { self.cancel_tx.subscribe() }
}

struct ActiveOpGuard(&'static RemoteControlRuntime);
impl Drop for ActiveOpGuard {
    fn drop(&mut self) { self.0.active_ops.fetch_sub(1, Ordering::SeqCst); }
}

static RUNTIME: OnceLock<RemoteControlRuntime> = OnceLock::new();
fn runtime() -> &'static RemoteControlRuntime { RUNTIME.get_or_init(RemoteControlRuntime::new) }

pub fn failed_signature_count() -> u64 { runtime().sig_failures.load(Ordering::Relaxed) }

pub(crate) fn now_millis() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub(crate) fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes { return s.to_string(); }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) { end -= 1; }
    format!("{}…", &s[..end])
}

pub fn sync_cached_prefs(cfg: &DeviceConfigFile) {
    let mut p = runtime().cached_prefs.lock().unwrap_or_else(|e| e.into_inner());
    p.keep_awake = cfg.keep_awake;
    p.remote_control_enabled = cfg.remote_control_enabled;
    p.remote_control_require_confirm = cfg.remote_control_require_confirm;
    p.remote_control_has_pin = !cfg.remote_pin_key_hex.trim().is_empty();
}

/// 在 `device.hello` 与 `device.heartbeat` 帧中注入防休眠与远控能力字段。
pub fn attach_capability_fields(frame: &mut Value, cfg: Option<&DeviceConfigFile>) {
    if let Some(c) = cfg { sync_cached_prefs(c); }
    let prefs = runtime().cached_prefs.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let ka = keep_awake::current_status();
    let caps: Vec<&str> = if prefs.remote_control_enabled { vec!["mesh", "fs", "remote_control_v1"] } else { vec!["mesh", "fs"] };
    if let Some(obj) = frame.as_object_mut() {
        obj.insert("keep_awake".into(), json!(prefs.keep_awake));
        obj.insert("keep_awake_active".into(), json!(ka.active));
        obj.insert("remote_control_enabled".into(), json!(prefs.remote_control_enabled));
        obj.insert("remote_control_require_confirm".into(), json!(prefs.remote_control_require_confirm));
        obj.insert("remote_control_has_pin".into(), json!(prefs.remote_control_has_pin));
        obj.insert("capabilities".into(), json!(caps));
    }
}

pub struct VerifiedEnvelope {
    pub payload: Value,
    pub payload_sha256: String,
    pub ts_ms: i64,
    pub nonce: String,
    pub pin_proof: Option<String>,
}

/// 校验 `_sig`（v=1、±30s 窗口、16..64 hex nonce、payload_sha256、HMAC-SHA256、有界防重放）。
pub fn verify_hmac_and_replay(
    req_id: &str, method: &str, params: &Value, device_secret: &str, now_ms: i64, replay_cache: &NonceReplayCache,
) -> Result<VerifiedEnvelope, String> {
    if device_secret.trim().is_empty() { return Err("sig_invalid: missing device secret".into()); }
    let payload_json = params.get("payload_json").and_then(|v| v.as_str()).ok_or_else(|| "sig_invalid: missing payload_json".to_string())?;
    let sig = params.get("_sig").and_then(|v| v.as_object()).ok_or_else(|| "sig_invalid: missing _sig".to_string())?;
    if sig.get("v").and_then(|v| v.as_i64()) != Some(1) { return Err("sig_invalid: unsupported signature version".into()); }
    let ts_ms = sig.get("ts_ms").and_then(|v| v.as_i64()).ok_or_else(|| "sig_invalid: missing ts_ms".to_string())?;
    if (now_ms as i128 - ts_ms as i128).abs() > SIG_WINDOW_MS as i128 { return Err("sig_expired: timestamp outside 30s window".into()); }
    let nonce = sig.get("nonce").and_then(|v| v.as_str()).ok_or_else(|| "sig_invalid: missing nonce".to_string())?;
    if !(16..=64).contains(&nonce.len()) || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("sig_invalid: invalid nonce format".into()); }
    let payload_sha = sig.get("payload_sha256").and_then(|v| v.as_str()).ok_or_else(|| "sig_invalid: missing payload_sha256".to_string())?;
    let actual_sha = sha256_hex(payload_json.as_bytes());
    if !constant_time_eq(actual_sha.as_bytes(), payload_sha.as_bytes()) { return Err("sig_invalid: payload_sha256 mismatch".into()); }
    let provided_hmac = sig.get("hmac").and_then(|v| v.as_str()).ok_or_else(|| "sig_invalid: missing hmac".to_string())?;
    let expected_hmac = compute_request_hmac(&derive_remote_ctrl_key(device_secret), req_id, method, ts_ms, nonce, payload_sha);
    if !constant_time_eq(expected_hmac.as_bytes(), provided_hmac.as_bytes()) { return Err("sig_invalid: hmac verification failed".into()); }
    if !replay_cache.check_and_record(nonce, now_ms) { return Err("sig_replay: nonce already used or cache saturated".into()); }
    let payload: Value = serde_json::from_str(payload_json).map_err(|e| format!("sig_invalid: invalid payload_json: {e}"))?;
    let pin_proof = sig.get("pin_proof").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(ToString::to_string);
    Ok(VerifiedEnvelope { payload, payload_sha256: actual_sha, ts_ms, nonce: nonce.to_string(), pin_proof })
}

pub fn verify_pin_proof(
    remote_pin_key_hex: &str, method: &str, ts_ms: i64, nonce: &str, payload_sha256: &str, pin_proof: Option<&str>,
) -> Result<(), String> {
    let trimmed_key = remote_pin_key_hex.trim();
    if trimmed_key.is_empty() { return Ok(()); }
    let proof = pin_proof.map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| "pin_required: 该电脑已启用本地远控安全口令，请输入安全口令".to_string())?;
    let key_bytes = hex::decode(trimmed_key).map_err(|_| "pin_invalid: 本地口令密钥异常".to_string())?;
    let expected = compute_pin_proof(&key_bytes, method, ts_ms, nonce, payload_sha256);
    if !constant_time_eq(expected.as_bytes(), proof.as_bytes()) {
        return Err("pin_invalid: 本地远控安全口令错误".into());
    }
    Ok(())
}

fn rpc_ok(req_id: &str, data: Value) -> Value {
    json!({ "type": "rpc.response", "req_id": req_id, "ok": true, "data": data, "error": "" })
}

fn rpc_err(req_id: &str, err: impl Into<String>) -> Value {
    json!({ "type": "rpc.response", "req_id": req_id, "ok": false, "data": Value::Null, "error": redact_remote_output(&err.into()) })
}

pub async fn handle_device_rpc_frame(frame: &Value, device_secret: &str, paths: &AppPaths) -> Value {
    handle_device_rpc_inner(frame, device_secret, paths, now_millis(), &runtime().nonce_cache, &runtime().pin_lockout).await
}

pub async fn handle_device_rpc_with_clock(
    frame: &Value, device_secret: &str, paths: &AppPaths, now_ms: i64, replay_cache: &NonceReplayCache,
) -> Value {
    handle_device_rpc_inner(frame, device_secret, paths, now_ms, replay_cache, &runtime().pin_lockout).await
}

pub async fn handle_device_rpc_with_lockout(
    frame: &Value, device_secret: &str, paths: &AppPaths, now_ms: i64, replay_cache: &NonceReplayCache, pin_lockout: &PinLockout,
) -> Value {
    handle_device_rpc_inner(frame, device_secret, paths, now_ms, replay_cache, pin_lockout).await
}

async fn handle_device_rpc_inner(
    frame: &Value, device_secret: &str, paths: &AppPaths, now_ms: i64, replay_cache: &NonceReplayCache, pin_lockout: &PinLockout,
) -> Value {
    let req_id = frame.get("req_id").and_then(|v| v.as_str()).unwrap_or("").trim();
    let method = frame.get("method").and_then(|v| v.as_str()).unwrap_or("").trim();
    let params = frame.get("params").cloned().unwrap_or(Value::Null);
    if req_id.is_empty() || method.is_empty() { return rpc_err(req_id, "sig_invalid: missing req_id or method"); }
    let env = match verify_hmac_and_replay(req_id, method, &params, device_secret, now_ms, replay_cache) {
        Ok(e) => e,
        Err(err) => {
            // 验签失败只累加独立计数器，不写入 50 条审计环，防垃圾帧冲掉真实审计记录
            runtime().sig_failures.fetch_add(1, Ordering::Relaxed);
            return rpc_err(req_id, err);
        }
    };
    // 先订阅取消信号再读配置，杜绝紧急断开 TOCTOU 竞态
    let cancel_rx = runtime().subscribe_cancel();
    let cfg = load_or_init_device_config(&device_config_path(paths));
    sync_cached_prefs(&cfg);
    if !cfg.remote_enabled {
        runtime().record_audit(method, "手机协作未开启，拒绝远控", false, "high_risk");
        return rpc_err(req_id, "remote_disabled: 请先在电脑端开启手机协作");
    }
    if matches!(method, "device.screenshot" | "device.switch_fix" | "device.exec") && !cfg.remote_control_enabled {
        runtime().record_audit(method, "远控主开关已关闭，已拦截", false, "high_risk");
        return rpc_err(req_id, REMOTE_CONTROL_DISABLED_ERR);
    }
    let has_pin = !cfg.remote_pin_key_hex.trim().is_empty();
    let mut pin_verified = false;
    if method != "device.disconnect" && has_pin {
        let now_mono = Instant::now();
        if pin_lockout.is_locked_at(now_mono) {
            runtime().record_audit(method, "本地口令已锁定，拒绝远控", false, "high_risk");
            return rpc_err(req_id, "pin_locked: 本地远控口令连续错误过多，已临时锁定 15 分钟");
        }
        match verify_pin_proof(&cfg.remote_pin_key_hex, method, env.ts_ms, &env.nonce, &env.payload_sha256, env.pin_proof.as_deref()) {
            Ok(()) => {
                pin_lockout.reset();
                pin_verified = true;
            }
            Err(err) => {
                if err.starts_with("pin_invalid") && pin_lockout.record_failure_at(now_mono) {
                    runtime().record_audit(method, "本地口令连续 5 次错误，已锁定 15 分钟", false, "high_risk");
                    return rpc_err(req_id, "pin_locked: 本地远控口令连续 5 次错误，已临时锁定 15 分钟");
                }
                runtime().record_audit(method, &format!("口令拦截: {err}"), false, "high_risk");
                return rpc_err(req_id, err);
            }
        }
    }
    runtime().active_ops.fetch_add(1, Ordering::SeqCst);
    let _guard = ActiveOpGuard(runtime());
    match method {
        "device.health" => match ops::handle_device_health(paths, &cfg, cancel_rx).await {
            Ok(d) => {
                let msg = if cfg.remote_control_enabled { "采集本机健康诊断与 Top 进程" } else { "采集本机基础在线状态（远控未开）" };
                runtime().record_audit(method, msg, true, "readonly");
                rpc_ok(req_id, d)
            }
            Err(e) => { runtime().record_audit(method, &e, false, "readonly"); rpc_err(req_id, e) }
        },
        "device.screenshot" => match ops::handle_device_screenshot(&env.payload, cancel_rx).await {
            Ok(d) => {
                let sz = d.get("size_bytes").and_then(|v| v.as_u64()).unwrap_or(0);
                runtime().record_audit(method, &format!("抓取轻量屏幕画面 ({} KiB)", sz / 1024), true, "standard");
                rpc_ok(req_id, d)
            }
            Err(e) => { runtime().record_audit(method, &e, false, "standard"); rpc_err(req_id, e) }
        },
        "device.switch_fix" => match ops::handle_switch_fix(paths, &env.payload, cancel_rx).await {
            Ok(d) => {
                let ok = d.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                let act = d.get("action").and_then(|v| v.as_str()).unwrap_or("switch_fix");
                runtime().record_audit(method, &format!("自愈动作 {act}"), ok, "standard");
                rpc_ok(req_id, d)
            }
            Err(e) => { runtime().record_audit(method, &e, false, "standard"); rpc_err(req_id, e) }
        },
        "device.exec" => match ops::handle_device_exec(&cfg, &env.payload, pin_verified, cancel_rx).await {
            Ok((d, risk)) => {
                let ok = d.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                let preview = env.payload.get("command").and_then(|v| v.as_str()).unwrap_or("");
                runtime().record_audit(method, &format!("执行命令: {preview}"), ok, risk.as_str());
                rpc_ok(req_id, d)
            }
            Err(e) => {
                let risk_tag = if e.starts_with("command_blocked") { "blocked" } else { "high_risk" };
                runtime().record_audit(method, &e, false, risk_tag);
                rpc_err(req_id, e)
            }
        },
        "device.disconnect" => match remote_emergency_disconnect_for_paths(paths).await {
            Ok(_) => rpc_ok(req_id, json!({ "disconnected": true })),
            Err(e) => rpc_err(req_id, e),
        },
        other => rpc_err(req_id, format!("unsupported device rpc method: {other}")),
    }
}

pub fn build_control_status_for_paths(paths: &AppPaths) -> RemoteControlStatus {
    let cfg = load_or_init_device_config(&device_config_path(paths));
    sync_cached_prefs(&cfg);
    let ka = keep_awake::current_status();
    RemoteControlStatus {
        keep_awake: cfg.keep_awake, keep_awake_active: ka.active, keep_awake_backend: ka.platform_backend,
        remote_control_enabled: cfg.remote_control_enabled,
        remote_control_require_confirm: cfg.remote_control_require_confirm,
        remote_control_has_pin: !cfg.remote_pin_key_hex.trim().is_empty(),
        active_remote_ops: runtime().active_ops.load(Ordering::SeqCst),
        audit_log: runtime().snapshot_audit(),
    }
}

/// 按 patch 语义仅更新传入的 `Some(...)` 字段，防止旧前端快照覆盖远端紧急断开。
pub async fn remote_set_control_prefs_for_paths(
    paths: &AppPaths,
    keep_awake_pref: Option<bool>,
    remote_control_enabled: Option<bool>,
    remote_control_require_confirm: Option<bool>,
    new_pin: Option<String>,
    clear_pin: Option<bool>,
) -> Result<RemoteControlStatus, String> {
    let cfg_path = device_config_path(paths);
    let cfg = {
        let _lock = runtime().config_mu.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = load_or_init_device_config(&cfg_path);
        if let Some(v) = keep_awake_pref { cfg.keep_awake = v; }
        if let Some(v) = remote_control_enabled { cfg.remote_control_enabled = v; }
        if let Some(v) = remote_control_require_confirm { cfg.remote_control_require_confirm = v; }
        if clear_pin.unwrap_or(false) {
            cfg.remote_pin_key_hex.clear();
            runtime().pin_lockout.reset();
        } else if let Some(pin) = new_pin.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if !is_valid_pin(pin) {
                return Err("本地远控安全口令须为 4~32 位可见字符（不含控制字符或零宽字符）".into());
            }
            cfg.remote_pin_key_hex = derive_pin_key_hex(pin);
            runtime().pin_lockout.reset();
        }
        save_device_config(&cfg_path, &cfg)?;
        sync_cached_prefs(&cfg);
        cfg
    };
    if !paths.is_test {
        let _ = keep_awake::sync_keep_awake(cfg.remote_enabled, cfg.keep_awake);
        crate::remote_bridge::send_hello_if_online(paths).await;
    }
    Ok(build_control_status_for_paths(paths))
}

pub async fn remote_emergency_disconnect_for_paths(paths: &AppPaths) -> Result<RemoteControlStatus, String> {
    let cfg_path = device_config_path(paths);
    {
        let _lock = runtime().config_mu.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = load_or_init_device_config(&cfg_path);
        cfg.remote_control_enabled = false;
        save_device_config(&cfg_path, &cfg)?;
        sync_cached_prefs(&cfg);
    }
    runtime().cancel_inflight();
    runtime().record_audit("remote.emergency_disconnect", "已紧急断开并关闭远程操控", true, "high_risk");
    if !paths.is_test { crate::remote_bridge::send_hello_if_online(paths).await; }
    Ok(build_control_status_for_paths(paths))
}

#[tauri::command]
pub async fn remote_get_control_status() -> Result<RemoteControlStatus, String> {
    Ok(build_control_status_for_paths(&AppPaths::detect()?))
}

#[tauri::command]
pub async fn remote_set_control_prefs(
    keep_awake: Option<bool>,
    remote_control_enabled: Option<bool>,
    remote_control_require_confirm: Option<bool>,
    new_pin: Option<String>,
    clear_pin: Option<bool>,
) -> Result<RemoteControlStatus, String> {
    remote_set_control_prefs_for_paths(
        &AppPaths::detect()?, keep_awake, remote_control_enabled, remote_control_require_confirm, new_pin, clear_pin,
    ).await
}

#[tauri::command]
pub async fn remote_emergency_disconnect() -> Result<RemoteControlStatus, String> {
    remote_emergency_disconnect_for_paths(&AppPaths::detect()?).await
}
