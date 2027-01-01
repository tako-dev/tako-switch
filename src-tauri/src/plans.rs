//! First-class Compute Plan manager, `0600` secret handle store, and DNS-pinned SSRF-safe quota prober.

use crate::adapters::AppId;
use crate::config::{read_main_api_key, read_switch_state, write_atomic, AppPaths};
use crate::plan_types::{ComputePlan, PlanKind, PlanRegistry, ProtocolDialect, QuotaTrackerSpec};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{fs, path::PathBuf};

pub const PLAN_ID_OFFICIAL: &str = "official";
pub const PLAN_ID_TAKO_DEFAULT: &str = "tako-default";
pub const PLAN_ID_CLOUD_SEATS: &str = "cloud-seats";
const CLOUD_SEATS_BASE_URL: &str = "https://seat.shiroha.tech";
const PROBE_TIMEOUT_SECS: u64 = 8;

fn secrets_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(())).lock().unwrap_or_else(|e| e.into_inner())
}
fn now_epoch_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}
pub fn plans_registry_path(paths: &AppPaths) -> PathBuf { paths.switch_dir().join("plans.json") }
pub fn plan_secrets_path(paths: &AppPaths) -> PathBuf { paths.switch_dir().join("plan_secrets.json") }

pub fn mask_api_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return String::new(); }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 { return "••••".to_string(); }
    let (h, t) = if chars.len() <= 10 { (3, 3) } else { (5, 4) };
    format!("{}•••{}", chars[..h].iter().collect::<String>(), chars[chars.len() - t..].iter().collect::<String>())
}

fn read_secrets_unlocked(paths: &AppPaths) -> BTreeMap<String, String> {
    fs::read_to_string(plan_secrets_path(paths)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
fn write_secrets_unlocked(paths: &AppPaths, map: &BTreeMap<String, String>) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(map).map_err(|e| format!("序列化套餐密钥失败: {e}"))?;
    write_atomic(&plan_secrets_path(paths), &bytes, true)
}

pub fn store_plan_secret(paths: &AppPaths, raw_secret: &str) -> Result<(String, String), String> {
    let trimmed = raw_secret.trim();
    if trimmed.is_empty() { return Err("API Key 不能为空".into()); }
    let _g = secrets_lock();
    let mut map = read_secrets_unlocked(paths);
    let handle = format!("sec_{}", uuid::Uuid::new_v4().simple());
    map.insert(handle.clone(), trimmed.to_string());
    write_secrets_unlocked(paths, &map)?;
    Ok((handle, mask_api_key(trimmed)))
}

pub fn resolve_plan_secret(paths: &AppPaths, plan: &ComputePlan) -> Option<String> {
    let handle = plan.secret_handle.trim();
    if !handle.is_empty() {
        let _g = secrets_lock();
        return read_secrets_unlocked(paths).get(handle).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    }
    if plan.kind == PlanKind::TakoPayg { return read_main_api_key(paths); }
    None
}

pub fn delete_plan_secret(paths: &AppPaths, handle: &str) -> Result<(), String> {
    let trimmed = handle.trim();
    if trimmed.is_empty() { return Ok(()); }
    let _g = secrets_lock();
    let mut map = read_secrets_unlocked(paths);
    if map.remove(trimmed).is_some() { write_secrets_unlocked(paths, &map)?; }
    Ok(())
}

pub fn gc_orphan_plan_secrets(paths: &AppPaths, reg: &PlanRegistry) -> Result<usize, String> {
    let _g = secrets_lock();
    let mut map = read_secrets_unlocked(paths);
    if map.is_empty() { return Ok(0); }
    let referenced: HashSet<&str> = reg.plans.iter().map(|p| p.secret_handle.trim()).filter(|h| !h.is_empty()).collect();
    let before = map.len();
    map.retain(|k, _| referenced.contains(k.as_str()));
    let removed = before.saturating_sub(map.len());
    if removed > 0 { write_secrets_unlocked(paths, &map)?; }
    Ok(removed)
}

fn seed_plan(id: &str, name: &str, kind: PlanKind, protocol: ProtocolDialect, base_url: String, masked_key: String, now: u64) -> ComputePlan {
    ComputePlan {
        id: id.into(),
        name: name.into(),
        kind,
        protocol,
        base_url,
        anthropic_base_url: None,
        secret_handle: String::new(),
        masked_key,
        append_to_menus: false,
        models: Vec::new(),
        opus_model: None,
        sonnet_model: None,
        haiku_model: None,
        model_mappings: BTreeMap::new(),
        default_upstream_model: None,
        extra_headers: BTreeMap::new(),
        quota_tracker: QuotaTrackerSpec::None,
        enabled: true,
        updated_at_ms: now,
    }
}

/// Automatically infers the vendor's official native Anthropic endpoint for known dual-channel hosts.
pub fn infer_official_anthropic_base_url(base_url: &str, protocol: ProtocolDialect) -> Option<String> {
    if protocol == ProtocolDialect::AnthropicMessages {
        return None;
    }
    let parsed = Url::parse(base_url.trim()).ok()?;
    let host = parsed.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    match host.as_str() {
        "api.deepseek.com" => Some("https://api.deepseek.com/anthropic".to_string()),
        "open.bigmodel.cn" => Some("https://open.bigmodel.cn/api/anthropic".to_string()),
        "api.moonshot.cn" => Some("https://api.moonshot.cn/api/anthropic".to_string()),
        "dashscope.aliyuncs.com" => Some("https://dashscope.aliyuncs.com/apps/anthropic".to_string()),
        "api.minimaxi.com" | "api.minimax.chat" => Some("https://api.minimaxi.com/anthropic".to_string()),
        _ => None,
    }
}

/// Returns enabled 3rd-party BYOK plans eligible for "Append to Software Model Menus" while Tako stays primary.
pub fn active_appended_byok_plans(reg: &PlanRegistry) -> Vec<ComputePlan> {
    reg.plans
        .iter()
        .filter(|p| {
            p.enabled
                && p.kind == PlanKind::ThirdPartyTokenPlan
                && p.append_to_menus
                && !p.secret_handle.trim().is_empty()
                && !p.advertised_models().is_empty()
        })
        .cloned()
        .collect()
}

pub fn build_default_plan_registry(paths: &AppPaths) -> PlanRegistry {
    let (state, main_key, now) = (read_switch_state(paths), read_main_api_key(paths), now_epoch_ms());
    let default_plan_id = if main_key.is_some() { PLAN_ID_TAKO_DEFAULT } else { PLAN_ID_OFFICIAL }.to_string();
    let client_bindings = state.explicit_official_apps.iter()
        .map(|a| (a.as_str().to_string(), PLAN_ID_OFFICIAL.to_string())).collect();
    PlanRegistry {
        schema_version: 1, default_plan_id, client_bindings, cli_bindings: BTreeMap::new(),
        plans: vec![
            seed_plan(PLAN_ID_TAKO_DEFAULT, "Tako 账号", PlanKind::TakoPayg, ProtocolDialect::OpenAiChat, state.normalized_base_url(), main_key.as_deref().map(mask_api_key).unwrap_or_default(), now),
            seed_plan(PLAN_ID_CLOUD_SEATS, "云端包月坐席", PlanKind::CloudSeats, ProtocolDialect::GeminiNative, CLOUD_SEATS_BASE_URL.into(), String::new(), now),
            seed_plan(PLAN_ID_OFFICIAL, "软件官方原版", PlanKind::Official, ProtocolDialect::OpenAiChat, String::new(), String::new(), now),
        ],
    }
}

pub fn load_plan_registry(paths: &AppPaths) -> PlanRegistry {
    fs::read_to_string(plans_registry_path(paths)).ok()
        .and_then(|raw| serde_json::from_str::<PlanRegistry>(&raw).ok())
        .unwrap_or_else(|| build_default_plan_registry(paths))
}

pub fn save_plan_registry(paths: &AppPaths, reg: &PlanRegistry) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(reg).map_err(|e| format!("序列化套餐注册表失败: {e}"))?;
    write_atomic(&plans_registry_path(paths), &bytes, false)?;
    let _ = gc_orphan_plan_secrets(paths, reg);
    Ok(())
}

/// Validates `http://` / `https://` base URL, trims `/`, and strips trailing `/v1` for OpenAI dialects to prevent `/v1/v1`.
pub fn normalize_plan_base_url(raw: &str, protocol: ProtocolDialect, kind: PlanKind) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if kind == PlanKind::Official && trimmed.is_empty() { return Ok(String::new()); }
    let parsed = Url::parse(trimmed).map_err(|e| format!("无效的上游 Base URL: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") { return Err("上游 Base URL 必须使用 http:// 或 https://".into()); }
    if parsed.host_str().is_none() || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("上游 Base URL 缺少合法主机名或包含非法凭据段".into());
    }
    let mut normalized = parsed.as_str().trim_end_matches('/').to_string();
    if matches!(protocol, ProtocolDialect::OpenAiChat | ProtocolDialect::OpenAiResponses) {
        while let Some(stripped) = normalized.strip_suffix("/v1") { normalized = stripped.trim_end_matches('/').to_string(); }
    }
    Ok(normalized)
}

fn default_enabled_true() -> bool { true }

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertPlanInput {
    #[serde(default)] pub id: Option<String>,
    pub name: String,
    pub kind: PlanKind,
    pub protocol: ProtocolDialect,
    #[serde(default)] pub base_url: String,
    #[serde(default)] pub anthropic_base_url: Option<String>,
    #[serde(default)] pub raw_api_key: Option<String>,
    #[serde(default)] pub existing_secret_handle: Option<String>,
    #[serde(default)] pub append_to_menus: Option<bool>,
    #[serde(default)] pub models: Vec<String>,
    #[serde(default)] pub opus_model: Option<String>,
    #[serde(default)] pub sonnet_model: Option<String>,
    #[serde(default)] pub haiku_model: Option<String>,
    #[serde(default)] pub model_mappings: BTreeMap<String, String>,
    #[serde(default)] pub default_upstream_model: Option<String>,
    #[serde(default)] pub extra_headers: BTreeMap<String, String>,
    #[serde(default)] pub quota_tracker: QuotaTrackerSpec,
    #[serde(default = "default_enabled_true")] pub enabled: bool,
}

fn clean_opt_str(opt: Option<String>) -> Option<String> {
    opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn upsert_plan(paths: &AppPaths, input: UpsertPlanInput) -> Result<ComputePlan, String> {
    let name = input.name.trim();
    if name.is_empty() { return Err("套餐名称不能为空".into()); }
    let base_url = normalize_plan_base_url(&input.base_url, input.protocol, input.kind)?;
    let plan_id = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
        .unwrap_or_else(|| format!("plan_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]));
    let mut reg = load_plan_registry(paths);
    let existing = reg.plans.iter().find(|p| p.id == plan_id).cloned();

    let anthropic_base_url = match input.anthropic_base_url.as_deref().map(str::trim) {
        Some("") => None,
        Some(raw_anth) => Some(normalize_plan_base_url(
            raw_anth,
            ProtocolDialect::AnthropicMessages,
            input.kind,
        )?),
        None => infer_official_anthropic_base_url(&base_url, input.protocol)
            .or_else(|| existing.as_ref().and_then(|p| p.anthropic_base_url.clone())),
    };

    let append_to_menus = input.append_to_menus.unwrap_or_else(|| {
        existing
            .as_ref()
            .map(|p| p.append_to_menus)
            .unwrap_or(input.kind == PlanKind::ThirdPartyTokenPlan)
    });

    let mut clean_models: Vec<String> = Vec::new();
    for m in input.models {
        let trimmed = m.trim();
        if !trimmed.is_empty()
            && !clean_models.iter().any(|e| e.eq_ignore_ascii_case(trimmed))
        {
            clean_models.push(trimmed.to_string());
        }
    }
    if clean_models.is_empty() {
        if let Some(prev) = existing.as_ref() {
            clean_models = prev.models.clone();
        }
    }

    let (secret_handle, masked_key, old_handle) =
        if let Some(raw_key) = input.raw_api_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let (new_h, new_m) = store_plan_secret(paths, raw_key)?;
            let old = existing.as_ref().map(|p| p.secret_handle.clone()).filter(|h| !h.is_empty() && h != &new_h);
            (new_h, new_m, old)
        } else if let Some(h) = input.existing_secret_handle.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if h.starts_with("eph_sec_") {
                let raw = crate::doctor_harness::take_ephemeral_draft_secret(h)
                    .ok_or_else(|| "临时预览密钥已过期或已使用，请重新解析文档或输入 API Key".to_string())?;
                let (new_h, new_m) = store_plan_secret(paths, &raw)?;
                let old = existing.as_ref().map(|p| p.secret_handle.clone()).filter(|oh| !oh.is_empty() && oh != &new_h);
                (new_h, new_m, old)
            } else {
                let m = existing.as_ref().filter(|p| p.secret_handle == h && !p.masked_key.is_empty())
                    .map(|p| p.masked_key.clone()).unwrap_or_else(|| "••••".into());
                (h.to_string(), m, None)
            }
        } else if let Some(prev) = existing.as_ref() {
            (prev.secret_handle.clone(), prev.masked_key.clone(), None)
        } else {
            let m = if input.kind == PlanKind::TakoPayg { read_main_api_key(paths).as_deref().map(mask_api_key).unwrap_or_default() } else { String::new() };
            (String::new(), m, None)
        };

    let plan = ComputePlan {
        id: plan_id.clone(),
        name: name.to_string(),
        kind: input.kind,
        protocol: input.protocol,
        base_url,
        anthropic_base_url,
        secret_handle,
        masked_key,
        append_to_menus,
        models: clean_models,
        opus_model: clean_opt_str(input.opus_model),
        sonnet_model: clean_opt_str(input.sonnet_model),
        haiku_model: clean_opt_str(input.haiku_model),
        model_mappings: input.model_mappings,
        default_upstream_model: clean_opt_str(input.default_upstream_model),
        extra_headers: input.extra_headers,
        quota_tracker: input.quota_tracker,
        enabled: input.enabled,
        updated_at_ms: now_epoch_ms(),
    };
    if let Some(slot) = reg.plans.iter_mut().find(|p| p.id == plan_id) { *slot = plan.clone(); } else { reg.plans.push(plan.clone()); }
    save_plan_registry(paths, &reg)?;
    if let Some(old_h) = old_handle { let _ = delete_plan_secret(paths, &old_h); }
    Ok(plan)
}

pub fn remove_plan(paths: &AppPaths, plan_id: &str) -> Result<PlanRegistry, String> {
    let target = plan_id.trim();
    if matches!(target, PLAN_ID_OFFICIAL | PLAN_ID_TAKO_DEFAULT | PLAN_ID_CLOUD_SEATS) {
        return Err(format!("内置套餐 {target} 不可删除"));
    }
    let mut reg = load_plan_registry(paths);
    let pos = reg.plans.iter().position(|p| p.id == target).ok_or_else(|| format!("未找到套餐 {target}"))?;
    let removed = reg.plans.remove(pos);
    if reg.default_plan_id == target {
        reg.default_plan_id = if reg.plans.iter().any(|p| p.id == PLAN_ID_TAKO_DEFAULT && p.enabled) { PLAN_ID_TAKO_DEFAULT } else { PLAN_ID_OFFICIAL }.to_string();
    }
    for bound in reg.client_bindings.values_mut().chain(reg.cli_bindings.values_mut()) {
        if bound == target { *bound = reg.default_plan_id.clone(); }
    }
    save_plan_registry(paths, &reg)?;
    let _ = delete_plan_secret(paths, &removed.secret_handle);
    Ok(reg)
}

pub fn bind_client_plan(paths: &AppPaths, client_key: &str, is_cli: bool, plan_id: Option<&str>) -> Result<PlanRegistry, String> {
    let key = client_key.trim();
    if key.is_empty() { return Err("客户端标识不能为空".into()); }
    let mut reg = load_plan_registry(paths);
    if let Some(pid) = plan_id.map(str::trim).filter(|s| !s.is_empty()) {
        if !reg.plans.iter().any(|p| p.id == pid) { return Err(format!("目标套餐 {pid} 不存在")); }
        let map = if is_cli { &mut reg.cli_bindings } else { &mut reg.client_bindings };
        map.insert(key.to_string(), pid.to_string());
    } else {
        let map = if is_cli { &mut reg.cli_bindings } else { &mut reg.client_bindings };
        map.remove(key);
    }
    save_plan_registry(paths, &reg)?;
    Ok(reg)
}

pub fn set_default_plan(paths: &AppPaths, plan_id: &str) -> Result<PlanRegistry, String> {
    let pid = plan_id.trim();
    let mut reg = load_plan_registry(paths);
    if !reg.plans.iter().any(|p| p.id == pid && p.enabled) { return Err(format!("默认套餐 {pid} 不存在或未启用")); }
    reg.default_plan_id = pid.to_string();
    save_plan_registry(paths, &reg)?;
    Ok(reg)
}

pub fn all_clients_are_official(paths: &AppPaths) -> bool {
    let reg = load_plan_registry(paths);
    let apps_ok = AppId::all().iter().all(|a| reg.resolve_plan_for_app(*a).is_some_and(|p| p.kind == PlanKind::Official));
    let clis_ok = reg.cli_bindings.values().all(|pid| {
        reg.plans.iter().find(|p| p.id == *pid && p.enabled)
            .or_else(|| reg.plans.iter().find(|p| p.id == reg.default_plan_id && p.enabled))
            .is_some_and(|p| p.kind == PlanKind::Official)
    });
    apps_ok && clis_ok
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanQuotaStatus {
    pub plan_id: String, pub mode: String, pub remaining: Option<f64>, pub total: Option<f64>,
    pub used: Option<f64>, pub remaining_pct: Option<f64>, pub currency_label: String,
    pub checked_at_ms: u64, pub error: Option<String>,
}

fn quota_err(plan_id: &str, mode: &str, currency: &str, now: u64, msg: String) -> PlanQuotaStatus {
    PlanQuotaStatus {
        plan_id: plan_id.into(), mode: mode.into(), remaining: None, total: None, used: None,
        remaining_pct: None, currency_label: currency.into(), checked_at_ms: now, error: Some(msg),
    }
}

pub fn is_forbidden_probe_ip(ip: IpAddr, allow_loopback_for_test: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            if allow_loopback_for_test && v4 == Ipv4Addr::LOCALHOST { return false; }
            let o = v4.octets();
            v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()
                || v4.is_multicast() || v4.is_broadcast() || v4.is_documentation() || o[0] == 0
                || (o[0] == 100 && (64..=127).contains(&o[1])) || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19)) || o[0] >= 240
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped().or_else(|| v6.to_ipv4()) {
                return is_forbidden_probe_ip(IpAddr::V4(v4), false);
            }
            let s = v6.segments();
            v6.is_loopback() || v6.is_unspecified() || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80 || (s[0] == 0x2001 && s[1] == 0x0db8)
        }
    }
}

fn normalize_probe_host(url: &Url) -> Result<(String, String), String> {
    let raw = url.host_str().ok_or_else(|| "URL 缺少主机名".to_string())?.trim_matches(['[', ']']).to_ascii_lowercase();
    let clean = raw.trim_end_matches('.').to_string();
    if clean.is_empty() { return Err("URL 主机名为空".into()); }
    Ok((raw, clean))
}

fn is_blocked_probe_hostname(h: &str) -> bool {
    h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local")
        || h.ends_with(".internal") || h == "metadata.google.internal" || h.parse::<u32>().is_ok()
}

pub fn validate_same_origin_https_probe(base_url: &str, endpoint_path: &str, allow_loopback_for_test: bool) -> Result<Url, String> {
    let base = Url::parse(base_url.trim()).map_err(|e| format!("无效 base_url: {e}"))?;
    if !base.username().is_empty() || base.password().is_some() { return Err("base_url 不允许携带凭据".into()); }
    let (raw_host, clean_host) = normalize_probe_host(&base)?;
    let ep = endpoint_path.trim();
    if !ep.starts_with('/') || ep.starts_with("//") || ep.contains('@') || ep.contains('\\') {
        return Err("探测路径必须为同源相对路径且禁止包含 @ 或 //".into());
    }
    let parsed_ip = clean_host.parse::<IpAddr>().ok();
    let is_test_loopback = allow_loopback_for_test && base.scheme() == "http" && raw_host == "127.0.0.1" && base.port().is_some();
    if !is_test_loopback {
        if base.scheme() != "https" { return Err("余额探测仅允许 HTTPS 协议".into()); }
        if let Some(ip) = parsed_ip {
            if is_forbidden_probe_ip(ip, false) { return Err(format!("禁止探测内网/保留地址 {ip}")); }
        } else if is_blocked_probe_hostname(&clean_host) {
            return Err(format!("禁止探测本地/内网主机 {raw_host}"));
        }
    }
    let resolved = base.join(ep).map_err(|e| format!("拼接探测路径失败: {e}"))?;
    if !resolved.username().is_empty() || resolved.password().is_some() { return Err("探测 URL 不允许携带凭据".into()); }
    let (_, res_clean) = normalize_probe_host(&resolved)?;
    if resolved.scheme() != base.scheme() || res_clean != clean_host || resolved.port_or_known_default() != base.port_or_known_default() {
        return Err("探测 URL 发生跨源偏移，已拦截".into());
    }
    Ok(resolved)
}

pub async fn build_dns_pinned_same_origin_probe(base_url: &str, endpoint_path: &str, allow_loopback_for_test: bool) -> Result<(Client, Url), String> {
    let resolved = validate_same_origin_https_probe(base_url, endpoint_path, allow_loopback_for_test)?;
    let (raw_host, clean_host) = normalize_probe_host(&resolved)?;
    let port = resolved.port_or_known_default().ok_or_else(|| "探测 URL 缺少端口".to_string())?;
    let is_test_loopback = allow_loopback_for_test && resolved.scheme() == "http" && raw_host == "127.0.0.1" && resolved.port().is_some();
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((clean_host.as_str(), port)).await
        .map_err(|e| format!("DNS 解析失败 ({clean_host}): {e}"))?.collect();
    if addrs.is_empty() { return Err(format!("DNS 解析未返回有效地址: {clean_host}")); }
    for addr in &addrs {
        if is_forbidden_probe_ip(addr.ip(), is_test_loopback) {
            return Err(format!("DNS 解析命中禁止探测的内网/保留地址: {}", addr.ip()));
        }
    }
    let mut builder = Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(PROBE_TIMEOUT_SECS));
    if clean_host.parse::<IpAddr>().is_err() {
        builder = builder.resolve_to_addrs(&raw_host, &addrs);
        if raw_host != clean_host { builder = builder.resolve_to_addrs(&clean_host, &addrs); }
    }
    let client = builder.build().map_err(|e| format!("初始化探测 HTTP 客户端失败: {e}"))?;
    Ok((client, resolved))
}

pub fn extract_json_dot_f64(val: &serde_json::Value, path: &str) -> Option<f64> {
    let mut cur = val;
    for seg in path.trim().split('.').filter(|s| !s.is_empty()) {
        cur = match cur {
            serde_json::Value::Object(map) => map.get(seg)?,
            serde_json::Value::Array(arr) => arr.get(seg.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    cur.as_f64().or_else(|| cur.as_str().and_then(|s| s.trim().parse::<f64>().ok())).filter(|n| n.is_finite())
}

pub async fn probe_http_plan_quota(paths: &AppPaths, plan: &ComputePlan) -> PlanQuotaStatus {
    probe_http_plan_quota_with_opt(paths, plan, false).await
}

async fn probe_http_plan_quota_with_opt(paths: &AppPaths, plan: &ComputePlan, allow_loopback: bool) -> PlanQuotaStatus {
    let now = now_epoch_ms();
    let QuotaTrackerSpec::HttpProbe { endpoint_path, remain_json_path, total_json_path, used_json_path, unit_scale, currency_label } = &plan.quota_tracker else {
        return quota_err(&plan.id, "none", "USD", now, "当前套餐未配置 HTTP 余额探测".into());
    };
    let (client, url) = match build_dns_pinned_same_origin_probe(&plan.base_url, endpoint_path, allow_loopback).await {
        Ok(v) => v, Err(e) => return quota_err(&plan.id, "http_probe", currency_label, now, e),
    };
    let mut req = client.get(url);
    if let Some(secret) = resolve_plan_secret(paths, plan) { req = req.bearer_auth(secret); }
    let resp = match req.send().await {
        Ok(r) => r, Err(e) => return quota_err(&plan.id, "http_probe", currency_label, now, format!("余额探测请求失败: {e}")),
    };
    if resp.status().is_redirection() { return quota_err(&plan.id, "http_probe", currency_label, now, "探测接口返回重定向，已拦截".into()); }
    if !resp.status().is_success() { return quota_err(&plan.id, "http_probe", currency_label, now, format!("探测接口返回 HTTP {}", resp.status().as_u16())); }
    let body: serde_json::Value = match resp.json().await {
        Ok(v) => v, Err(e) => return quota_err(&plan.id, "http_probe", currency_label, now, format!("解析探测 JSON 失败: {e}")),
    };
    let scale = if unit_scale.is_finite() && *unit_scale > 0.0 { *unit_scale } else { 1.0 };
    let remaining = extract_json_dot_f64(&body, remain_json_path).map(|v| v * scale);
    let total = total_json_path.as_deref().and_then(|p| extract_json_dot_f64(&body, p)).map(|v| v * scale);
    let used = used_json_path.as_deref().and_then(|p| extract_json_dot_f64(&body, p)).map(|v| v * scale);
    let remaining_pct = match (remaining, total, used) {
        (Some(r), Some(t), _) if t > 0.0 => Some((r / t * 100.0).clamp(0.0, 100.0)),
        (None, Some(t), Some(u)) if t > 0.0 => Some(((t - u).max(0.0) / t * 100.0).clamp(0.0, 100.0)),
        _ => None,
    };
    PlanQuotaStatus {
        plan_id: plan.id.clone(), mode: "http_probe".into(), remaining, total, used,
        remaining_pct, currency_label: currency_label.clone(), checked_at_ms: now, error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::save_switch_auth;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn secret_handle_isolation_crud_ephemeral_promotion_and_orphan_gc() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("sk-main-1234567890"), None, None).unwrap();
        assert_eq!((mask_api_key("short"), mask_api_key("sk-abcdefgh1234")), ("••••".into(), "sk-ab•••1234".into()));
        let (orphan_h, _) = store_plan_secret(&paths, "sk-orphan-unused-0000").unwrap();
        let eph_h = crate::doctor_harness::store_ephemeral_draft_secret("sk-or-v1-supersecret9999");
        assert!(eph_h.starts_with("eph_sec_"));
        let plan = upsert_plan(&paths, UpsertPlanInput {
            id: Some("or-plan".into()), name: "OpenRouter".into(), kind: PlanKind::ThirdPartyTokenPlan,
            protocol: ProtocolDialect::OpenAiChat, base_url: "https://openrouter.ai/api/v1/v1/".into(),
            existing_secret_handle: Some(eph_h.clone()), enabled: true, ..Default::default()
        }).unwrap();
        assert_eq!(plan.base_url, "https://openrouter.ai/api");
        assert!(plan.secret_handle.starts_with("sec_") && crate::doctor_harness::peek_ephemeral_draft_secret(&eph_h).is_none());
        assert!(!fs::read_to_string(plans_registry_path(&paths)).unwrap().contains("supersecret9999"));
        assert!(!fs::read_to_string(plan_secrets_path(&paths)).unwrap().contains(&orphan_h));
        assert_eq!(resolve_plan_secret(&paths, &plan).as_deref(), Some("sk-or-v1-supersecret9999"));
        bind_client_plan(&paths, "claude", false, Some("or-plan")).unwrap();
        bind_client_plan(&paths, "claude-code", true, Some("or-plan")).unwrap();
        assert!(!all_clients_are_official(&paths) && remove_plan(&paths, PLAN_ID_OFFICIAL).is_err());
        let reg = remove_plan(&paths, "or-plan").unwrap();
        assert_eq!(reg.client_bindings.get("claude").map(String::as_str), Some(PLAN_ID_TAKO_DEFAULT));
        assert_eq!(reg.cli_bindings.get("claude-code").map(String::as_str), Some(PLAN_ID_TAKO_DEFAULT));
        assert!(resolve_plan_secret(&paths, &plan).is_none());
        set_default_plan(&paths, PLAN_ID_OFFICIAL).unwrap();
        bind_client_plan(&paths, "claude", false, None).unwrap();
        bind_client_plan(&paths, "claude-code", true, Some(PLAN_ID_OFFICIAL)).unwrap();
        assert!(all_clients_are_official(&paths));
    }

    #[tokio::test]
    async fn ssrf_and_dns_rebinding_blocks_unsafe_targets() {
        for ip in ["127.0.0.1", "10.0.0.1", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.5", "0.0.0.0", "192.0.2.1", "::1", "::", "fc00::1", "fe80::1", "::ffff:127.0.0.1", "::ffff:169.254.169.254"] {
            assert!(is_forbidden_probe_ip(ip.parse().unwrap(), false), "{ip}");
        }
        assert!(!is_forbidden_probe_ip("1.1.1.1".parse().unwrap(), false) && !is_forbidden_probe_ip("127.0.0.1".parse().unwrap(), true));
        for (b, p) in [
            ("http://example.com", "/v1/quota"), ("https://169.254.169.254", "/latest/meta-data"),
            ("https://10.0.0.1", "/quota"), ("https://100.64.0.5", "/quota"), ("https://[::1]", "/quota"),
            ("https://[::ffff:127.0.0.1]", "/quota"), ("https://localhost.", "/quota"), ("https://metadata.internal.", "/quota"),
            ("https://user:pass@api.example.com", "/quota"), ("https://api.example.com", "//attacker.com/leak"), ("https://api.example.com", "/@attacker.com"),
        ] { assert!(validate_same_origin_https_probe(b, p, false).is_err(), "{b}{p}"); }
        assert!(build_dns_pinned_same_origin_probe("https://127.0.0.1.nip.io", "/v1/quota", false).await.is_err());
        assert!(build_dns_pinned_same_origin_probe("https://localhost.", "/v1/quota", false).await.is_err());
        assert_eq!(validate_same_origin_https_probe("https://api.example.com/v1", "/api/user/self", false).unwrap().as_str(), "https://api.example.com/api/user/self");
    }

    #[tokio::test]
    async fn loopback_probe_extracts_quota_and_blocks_redirects() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp = if req.starts_with("GET /redirect ") {
                    "HTTP/1.1 302 Found\r\nLocation: https://evil.example/steal\r\nContent-Length: 0\r\n\r\n".into()
                } else {
                    assert!(req.to_ascii_lowercase().contains("authorization: bearer sk-probe-secret-7777"));
                    let body = r#"{"data":{"remain":2500,"total":10000,"used":7500}}"#;
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())
                };
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });
        let (handle, masked) = store_plan_secret(&paths, "sk-probe-secret-7777").unwrap();
        let mut plan = seed_plan("test-probe", "Test", PlanKind::ThirdPartyTokenPlan, ProtocolDialect::OpenAiChat, format!("http://127.0.0.1:{port}"), masked, 0);
        plan.secret_handle = handle;
        plan.quota_tracker = QuotaTrackerSpec::HttpProbe { endpoint_path: "/quota".into(), remain_json_path: "data.remain".into(), total_json_path: Some("data.total".into()), used_json_path: Some("data.used".into()), unit_scale: 0.01, currency_label: "USD".into() };
        let status = probe_http_plan_quota_with_opt(&paths, &plan, true).await;
        assert!(status.error.is_none() && (status.remaining, status.total, status.remaining_pct) == (Some(25.0), Some(100.0), Some(25.0)));
        plan.quota_tracker = QuotaTrackerSpec::HttpProbe { endpoint_path: "/redirect".into(), remain_json_path: "data.remain".into(), total_json_path: None, used_json_path: None, unit_scale: 1.0, currency_label: "USD".into() };
        assert!(probe_http_plan_quota_with_opt(&paths, &plan, true).await.error.as_deref().unwrap_or("").contains("重定向"));
        srv.await.unwrap();
    }
}
