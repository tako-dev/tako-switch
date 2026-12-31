#![allow(unused_imports, dead_code)]
use super::*;
use super::catalog_options::*;
use super::codex_catalog::*;
use super::daemon::*;
use super::proxy_handler::*;
use crate::adapters::{get_adapter, AppId, AppMode};
use crate::config::{
    catalog_cred_tag_for_main_key, catalog_credential_tag,
    effective_agy_api_key, extract_preset_string_list, prune_orphan_catalog_buckets,
    read_any_persisted_catalog_body, read_main_api_key, read_persisted_catalog_bucket,
    read_persisted_client_presets, read_switch_auth, read_switch_state,
    remove_persisted_catalog_bucket, write_atomic, write_persisted_catalog_bucket, AppPaths,
    CatalogCapabilityDef, CatalogCapabilityTagDef, ClientModelFilter, ModelFilterMode, ProxyMode,
    UiMode,
};
use crate::network::{self, EffectiveRoute};
use bytes::Bytes;
use futures_util::StreamExt;
use http_body_util::{combinators::BoxBody, BodyExt, Full, StreamBody};
use hyper::body::{Body as HttpBody, Frame, Incoming};
use hyper::header::{HeaderName, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use reqwest::{Client, Method};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream as TokioTcpStream};
use tokio::sync::{Mutex, Notify, RwLock};


pub(super) type ProxyBody = BoxBody<Bytes, std::io::Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientKind {
    Antigravity,
    Codex,
    /// Fusion-mode unprefixed request: forwarded to the official ChatGPT Codex
    /// backend with client headers (incl. Authorization) passed through
    /// verbatim. Must never receive injected Tako credentials and never fall
    /// back to the Tako upstream.
    CodexOfficial,
    Claude,
    WorkBuddy,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelChannelPrice {
    pub name: String,
    pub ratio: f64,
    pub standard_load_usd_per_m: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelPricingInfo {
    pub antigravity_native: Option<bool>,
    pub display_name: Option<String>,
    pub is_free: bool,
    pub is_dynamic_pricing: bool,
    pub standard_load_usd_per_m: Option<f64>,
    pub standard_load_max_usd_per_m: Option<f64>,
    pub realized_usd_per_m: Option<f64>,
    pub cache_hit_rate: Option<f64>,
    pub input_usd_per_m: Option<f64>,
    pub cache_usd_per_m: Option<f64>,
    pub output_usd_per_m: Option<f64>,
    pub request_usd: Option<f64>,
    pub quota_type: i64,
    pub model_ratio: Option<f64>,
    pub official_multiplier: Option<f64>,
    pub promo_ends_on: Option<String>,
    pub capabilities: Vec<String>,
    pub primary_capability: Option<String>,
    pub capability_tags: Vec<String>,
    pub input_modalities: Vec<String>,
    pub output_modalities: Vec<String>,
    pub tags: Vec<String>,
    pub vendor_name: Option<String>,
    pub context_window: Option<u64>,
    pub effective_context_window: Option<u64>,
    pub max_context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub default_reasoning_level: Option<String>,
    pub media_spec: Option<Value>,
    pub supported_clients: Option<Vec<String>>,
    pub client_overrides: Option<Value>,
    pub endpoints: Vec<String>,
    pub context_window_from_server: bool,
    pub channels: Vec<ModelChannelPrice>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelPerfInfo {
    pub avg_tps: Option<f64>,
    pub avg_latency_ms: Option<f64>,
    pub success_rate: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PricingCache {
    pub schema_version: u32,
    pub access_denied: bool,
    pub etag: Option<String>,
    pub capability_defs: Vec<CatalogCapabilityDef>,
    pub capability_tag_defs: Vec<CatalogCapabilityTagDef>,
    pub client_presets: Option<Value>,
    pub extra_antigravity_models: Vec<String>,
    pub reasoning_levels: HashMap<String, Vec<String>>,
    pub descriptions: HashMap<String, String>,
    pub has_flash_image: bool,
    pub prices: HashMap<String, ModelPricingInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct SyntheticRoute {
    pub base_model: String,
    pub effort: String,
}

#[derive(Debug, Default, Serialize, serde::Deserialize)]
pub struct SyntheticRoutes {
    pub(super) by_id: HashMap<String, SyntheticRoute>,
    pub(super) listed: HashSet<String>,
    pub(super) catalog_bound: HashSet<String>,
    #[serde(skip)]
    pub(super) scope: Option<(String, String)>,
}

impl SyntheticRoutes {
    pub fn get(&self, model: &str) -> Option<&SyntheticRoute> {
        self.by_id.get(model)
    }

}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientModelOption {
    pub id: String,
    pub display_name: String,
    pub family: String,
    pub description: String,
    pub context_window: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_context_window: Option<u64>,
    pub recommended: bool,
    pub visible: bool,
    pub effort_levels: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub antigravity_custom_slots: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_reasoning_level: Option<String>,
    pub reasoning_declared: bool,
    pub is_free: bool,
    pub is_dynamic_pricing: bool,
    pub standard_load_usd_per_m: Option<f64>,
    pub standard_load_max_usd_per_m: Option<f64>,
    pub realized_usd_per_m: Option<f64>,
    pub cache_hit_rate: Option<f64>,
    pub input_usd_per_m: Option<f64>,
    pub cache_usd_per_m: Option<f64>,
    pub output_usd_per_m: Option<f64>,
    pub request_usd: Option<f64>,
    pub quota_type: i64,
    pub model_ratio: Option<f64>,
    pub official_multiplier: Option<f64>,
    pub promo_ends_on: Option<String>,
    pub capabilities: Vec<String>,
    pub tags: Vec<String>,
    pub vendor_name: Option<String>,
    pub channels: Vec<ModelChannelPrice>,
    pub avg_tps: Option<f64>,
    pub avg_latency_ms: Option<f64>,
    pub success_rate: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aihot_rank: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aihot_score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aihot_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_capability: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capability_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_modalities: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_modalities: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_spec: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientModelsResponse {
    pub app_id: AppId,
    pub filter: ClientModelFilter,
    pub recommended_ids: Vec<String>,
    pub visible_count: usize,
    pub total_count: usize,
    pub models: Vec<ClientModelOption>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capability_registry: Vec<CatalogCapabilityDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capability_tag_registry: Vec<CatalogCapabilityTagDef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_presets: Option<Value>,
}

pub(super) fn catalog_filter_key(_app_id: AppId, id: &str) -> String {
    id.trim().to_ascii_lowercase()
}

pub(super) fn normalized_filter_set(app_id: AppId, filter: &ClientModelFilter) -> Option<HashSet<String>> {
    match filter.mode {
        ModelFilterMode::All => None,
        ModelFilterMode::Recommended => Some(
            ClientModelFilter::recommended_ids_for(app_id)
                .iter()
                .map(|s| catalog_filter_key(app_id, s))
                .collect(),
        ),
        ModelFilterMode::Custom => Some(
            filter
                .enabled_ids
                .iter()
                .map(|s| catalog_filter_key(app_id, s))
                .filter(|s| !s.is_empty())
                .collect(),
        ),
    }
}

pub(super) fn is_recommended_model_with_presets(
    app_id: AppId,
    id: &str,
    client_presets: Option<&Value>,
) -> bool {
    let key = catalog_filter_key(app_id, id);
    ClientModelFilter::recommended_ids_with_presets(app_id, client_presets)
        .iter()
        .any(|rec| rec.eq_ignore_ascii_case(&key))
}

pub(super) fn is_explicitly_curated_for_desktop_slot(
    slot: &str,
    id: &str,
    client_presets: Option<&Value>,
) -> bool {
    let Some(presets) = client_presets else {
        return false;
    };
    for field in ["pinned_models", "featured_models", "recommended_models", "extra_allowed_models"] {
        if extract_preset_string_list(presets, "desktop", slot, field)
            .iter()
            .any(|m| m.eq_ignore_ascii_case(id))
        {
            return true;
        }
    }
    false
}

pub(super) fn model_family_label(_app_id: AppId, id: &str) -> &'static str {
    let lower = id.trim().to_ascii_lowercase();
    if lower.starts_with("gpt-")
        || lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
    {
        "GPT"
    } else if lower.starts_with("claude-") {
        "Claude"
    } else if lower.starts_with("gemini-") || lower.starts_with("gemma-") {
        "Gemini"
    } else if lower.starts_with("deepseek-") {
        "DeepSeek"
    } else if lower.starts_with("swe-") {
        "SWE"
    } else if lower.starts_with("glm-") {
        "GLM"
    } else if lower.starts_with("kimi-") {
        "Kimi"
    } else if lower.starts_with("grok-") {
        "Grok"
    } else if lower.starts_with("minimax-") {
        "MiniMax"
    } else if lower.starts_with("mimo-") {
        "MiMo"
    } else {
        "其他"
    }
}

pub(super) const PASSTHROUGH_STREAM_THRESHOLD_BYTES: u64 = 64 * 1024;

#[derive(Clone)]
pub(super) struct CachedPricingSnapshot {
    pub(super) base_url: String,
    pub(super) fetched_at: Instant,
    pub(super) raw_body: Value,
    pub(super) parsed: PricingCache,
}

#[derive(Clone)]
pub(super) struct CachedPerfSnapshot {
    pub(super) base_url: String,
    pub(super) fetched_at: Instant,
    pub(super) data: HashMap<String, ModelPerfInfo>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AihotRankInfo {
    pub rank: u32,
    pub score: Option<f64>,
    pub slug: String,
    pub url: String,
}

#[derive(Clone)]
pub(super) struct CachedAihotSnapshot {
    pub(super) base_url: String,
    pub(super) fetched_at: Instant,
    pub(super) data: HashMap<String, AihotRankInfo>,
}

#[derive(Clone)]
pub(super) struct CachedModelsSnapshot {
    pub(super) base_url: String,
    pub(super) credential_tag: String,
    pub(super) fetched_at: Instant,
    pub(super) body: Value,
}

#[derive(Clone)]
pub(super) struct CachedUnifiedCatalogSnapshot {
    pub(super) etag: Option<String>,
    pub(super) fetched_at: Instant,
    pub(super) raw_body: Value,
    pub(super) parsed: PricingCache,
}

pub(super) struct SharedCatalogCache {
    pub(super) unified: RwLock<HashMap<String, CachedUnifiedCatalogSnapshot>>,
    pub(super) unified_fetch_lock: Mutex<()>,
    pub(super) pricing: RwLock<Option<CachedPricingSnapshot>>,
    pub(super) pricing_fetch_lock: Mutex<()>,
    pub(super) perf: RwLock<Option<CachedPerfSnapshot>>,
    pub(super) perf_fetch_lock: Mutex<()>,
    pub(super) aihot: RwLock<Option<CachedAihotSnapshot>>,
    pub(super) aihot_fetch_lock: Mutex<()>,
    pub(super) v1_models: RwLock<Option<CachedModelsSnapshot>>,
    pub(super) v1_models_fetch_lock: Mutex<()>,
    pub(super) v1beta_models: RwLock<Option<CachedModelsSnapshot>>,
    pub(super) v1beta_models_fetch_lock: Mutex<()>,
}

pub(super) static SHARED_CATALOG_CACHE: OnceLock<SharedCatalogCache> = OnceLock::new();
pub(super) static UI_DIRECT_CLIENT: OnceLock<Client> = OnceLock::new();

pub(super) fn shared_catalog_cache() -> &'static SharedCatalogCache {
    SHARED_CATALOG_CACHE.get_or_init(SharedCatalogCache::new)
}

pub(crate) fn credential_fingerprint(secret: &str) -> String {
    catalog_credential_tag(secret)
}

pub(super) enum UnifiedCatalogOutcome {
    Hit(Box<CachedUnifiedCatalogSnapshot>),
    Unavailable,
    Unauthorized(String),
}

pub(super) fn is_active_main_catalog_context(paths: &AppPaths, norm_base_url: &str, api_key: &str) -> bool {
    read_switch_state(paths).normalized_base_url() == norm_base_url
        && read_main_api_key(paths).as_deref() == Some(api_key)
}

pub(super) fn build_metadata_client(bypass_system_proxy: bool) -> Result<Client, String> {
    let route = if bypass_system_proxy {
        EffectiveRoute::Direct
    } else {
        EffectiveRoute::System
    };
    network::build_client_for_route(
        Client::builder()
            .gzip(true)
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(6),
        route,
        None,
        false,
        false,
    )
    .map_err(|e| format!("创建模型请求客户端失败: {e}"))
}

pub(super) fn shared_metadata_client(bypass_system_proxy: bool) -> Result<Client, String> {
    if bypass_system_proxy {
        if let Some(client) = UI_DIRECT_CLIENT.get() {
            return Ok(client.clone());
        }
        let built = build_metadata_client(true)?;
        return Ok(UI_DIRECT_CLIENT.get_or_init(|| built).clone());
    }
    // System proxy configuration can change while Tako Switch is running (e.g. toggling Clash/FlClash),
    // so refresh the system-proxy metadata client on a short TTL instead of freezing startup state.
    static SYSTEM_META_CACHE: OnceLock<std::sync::Mutex<Option<(Instant, Client)>>> =
        OnceLock::new();
    let cache = SYSTEM_META_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((built_at, ref client)) = *guard {
            if built_at.elapsed() < Duration::from_secs(5) {
                return Ok(client.clone());
            }
        }
    }
    let built = build_metadata_client(false)?;
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), built.clone()));
    }
    Ok(built)
}

impl SharedCatalogCache {
    pub(super) fn new() -> Self {
        Self {
            unified: RwLock::new(HashMap::new()),
            unified_fetch_lock: Mutex::new(()),
            pricing: RwLock::new(None),
            pricing_fetch_lock: Mutex::new(()),
            perf: RwLock::new(None),
            perf_fetch_lock: Mutex::new(()),
            aihot: RwLock::new(None),
            aihot_fetch_lock: Mutex::new(()),
            v1_models: RwLock::new(None),
            v1_models_fetch_lock: Mutex::new(()),
            v1beta_models: RwLock::new(None),
            v1beta_models_fetch_lock: Mutex::new(()),
        }
    }

    pub(super) async fn evict_credential_slot(
        &self,
        paths: Option<&AppPaths>,
        norm_base_url: &str,
        cred_tag: &str,
    ) {
        let slot_key = format!("{norm_base_url}|{cred_tag}");
        {
            let mut guard = self.unified.write().await;
            guard.remove(&slot_key);
        }
        {
            let mut guard = self.v1_models.write().await;
            if guard.as_ref().is_some_and(|s| {
                s.base_url.trim().trim_end_matches('/') == norm_base_url
                    && s.credential_tag == cred_tag
            }) {
                *guard = None;
            }
        }
        {
            let mut guard = self.v1beta_models.write().await;
            if guard.as_ref().is_some_and(|s| {
                s.base_url.trim().trim_end_matches('/') == norm_base_url
                    && s.credential_tag == cred_tag
            }) {
                *guard = None;
            }
        }
        if let Some(p) = paths {
            let _ = remove_persisted_catalog_bucket(p, norm_base_url, cred_tag);
            let _ = fs::remove_file(agy_listing_path(p, norm_base_url, cred_tag));
        }
    }

    pub(super) async fn prune_for_paths(&self, paths: &AppPaths, extra_evict_keys: &[&str]) {
        let removed_disk = prune_orphan_catalog_buckets(paths, extra_evict_keys);
        for (base, tag) in &removed_disk {
            let _ = fs::remove_file(agy_listing_path(paths, base, tag));
        }
        let auth = read_switch_auth(paths);
        let state = read_switch_state(paths);
        let norm_base = state.normalized_base_url();

        let mut valid_tags: HashSet<String> = HashSet::new();
        valid_tags.insert("anon".to_string());
        if let Some(key) = auth.api_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            valid_tags.insert(credential_fingerprint(key));
        }
        for saved in &auth.saved_keys {
            let trimmed = saved.api_key.trim();
            if !trimmed.is_empty() {
                valid_tags.insert(credential_fingerprint(trimmed));
            }
        }
        let agy_tag = state
            .agy_api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(credential_fingerprint);
        if let Some(ref tag) = agy_tag {
            valid_tags.insert(tag.clone());
        }

        let mut evict_tags: HashSet<String> = HashSet::new();
        for raw in extra_evict_keys {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let tag = credential_fingerprint(trimmed);
                if agy_tag.as_deref() != Some(tag.as_str()) {
                    evict_tags.insert(tag);
                }
            }
        }

        let removed_slots: HashSet<String> = removed_disk
            .into_iter()
            .map(|(b, t)| format!("{}|{t}", b.trim().trim_end_matches('/')))
            .collect();

        {
            let mut guard = self.unified.write().await;
            guard.retain(|slot_key, _| {
                if removed_slots.contains(slot_key) {
                    return false;
                }
                if let Some((slot_base, slot_tag)) = slot_key.rsplit_once('|') {
                    if slot_base == norm_base {
                        return valid_tags.contains(slot_tag) && !evict_tags.contains(slot_tag);
                    }
                }
                true
            });
        }
        for slot in [&self.v1_models, &self.v1beta_models] {
            let mut guard = slot.write().await;
            if let Some(ref snap) = *guard {
                let snap_base = snap.base_url.trim().trim_end_matches('/');
                let snap_slot = format!("{snap_base}|{}", snap.credential_tag);
                let should_drop = removed_slots.contains(&snap_slot)
                    || (snap_base == norm_base
                        && (!valid_tags.contains(&snap.credential_tag)
                            || evict_tags.contains(&snap.credential_tag)));
                if should_drop {
                    *guard = None;
                }
            }
        }
    }

    pub(super) async fn get_or_fetch_unified_catalog(
        &self,
        paths: Option<&AppPaths>,
        base_url: &str,
        bypass_system_proxy: bool,
        credential: Option<&str>,
        force_refresh: bool,
    ) -> UnifiedCatalogOutcome {
        self.get_or_fetch_unified_catalog_inner(
            paths,
            base_url,
            bypass_system_proxy,
            credential,
            force_refresh,
            false,
        )
        .await
    }

    pub(super) async fn get_or_fetch_unified_catalog_inner(
        &self,
        paths: Option<&AppPaths>,
        base_url: &str,
        bypass_system_proxy: bool,
        credential: Option<&str>,
        force_refresh: bool,
        require_active_main_match: bool,
    ) -> UnifiedCatalogOutcome {
        let norm_base = base_url.trim().trim_end_matches('/');
        let trimmed_cred = credential.map(str::trim).filter(|s| !s.is_empty());
        let cred_tag = trimmed_cred
            .map(credential_fingerprint)
            .unwrap_or_else(|| "anon".to_string());
        let slot_key = format!("{norm_base}|{cred_tag}");

        if require_active_main_match {
            let (Some(p), Some(key)) = (paths, trimmed_cred) else {
                return UnifiedCatalogOutcome::Unavailable;
            };
            if !is_active_main_catalog_context(p, norm_base, key) {
                return UnifiedCatalogOutcome::Unavailable;
            }
        }

        if !force_refresh {
            let guard = self.unified.read().await;
            if let Some(snap) = guard.get(&slot_key) {
                if snap.fetched_at.elapsed() < PRICING_CACHE_TTL && !snap.parsed.prices.is_empty() {
                    return UnifiedCatalogOutcome::Hit(Box::new(snap.clone()));
                }
            }
        }

        let _fetch_guard = self.unified_fetch_lock.lock().await;
        if require_active_main_match {
            let (Some(p), Some(key)) = (paths, trimmed_cred) else {
                return UnifiedCatalogOutcome::Unavailable;
            };
            if !is_active_main_catalog_context(p, norm_base, key) {
                return UnifiedCatalogOutcome::Unavailable;
            }
        }
        if !force_refresh {
            let guard = self.unified.read().await;
            if let Some(snap) = guard.get(&slot_key) {
                if snap.fetched_at.elapsed() < PRICING_CACHE_TTL && !snap.parsed.prices.is_empty() {
                    return UnifiedCatalogOutcome::Hit(Box::new(snap.clone()));
                }
            }
        }

        let disk_fallback = paths.and_then(|p| read_persisted_catalog_bucket(p, norm_base, &cred_tag));
        let known_etag: Option<String> = if force_refresh {
            None
        } else {
            let mem_etag = {
                let guard = self.unified.read().await;
                guard.get(&slot_key).and_then(|s| s.etag.clone())
            };
            mem_etag.or_else(|| disk_fallback.as_ref().and_then(|b| b.etag.clone()))
        };

        if let Ok(client) = shared_metadata_client(bypass_system_proxy) {
            let url = if trimmed_cred.is_some() {
                format!("{norm_base}/api/catalog/me")
            } else {
                format!("{norm_base}/api/catalog")
            };
            let mut req = client.get(&url).timeout(PRICING_FETCH_TIMEOUT);
            if let Some(key) = trimmed_cred {
                req = req.header("Authorization", format!("Bearer {key}"));
            }
            if let Some(ref etag) = known_etag {
                req = req.header("If-None-Match", etag.as_str());
            }

            if let Ok(resp) = req.send().await {
                let status = resp.status();
                if status == reqwest::StatusCode::UNAUTHORIZED
                    || status == reqwest::StatusCode::FORBIDDEN
                {
                    self.evict_credential_slot(paths, norm_base, &cred_tag).await;
                    let body_text = resp.text().await.unwrap_or_default();
                    let snippet: String = body_text.chars().take(160).collect();
                    let msg = if snippet.trim().is_empty() {
                        format!("统一能力目录鉴权失败 (HTTP {})", status.as_u16())
                    } else {
                        format!("统一能力目录鉴权失败 (HTTP {}): {}", status.as_u16(), snippet.trim())
                    };
                    return UnifiedCatalogOutcome::Unauthorized(msg);
                } else if status == reqwest::StatusCode::NOT_MODIFIED {
                    if require_active_main_match {
                        let (Some(p), Some(key)) = (paths, trimmed_cred) else {
                            return UnifiedCatalogOutcome::Unavailable;
                        };
                        if !is_active_main_catalog_context(p, norm_base, key) {
                            return UnifiedCatalogOutcome::Unavailable;
                        }
                    }
                    let mut guard = self.unified.write().await;
                    if let Some(existing) = guard.get_mut(&slot_key) {
                        existing.fetched_at = Instant::now();
                        return UnifiedCatalogOutcome::Hit(Box::new(existing.clone()));
                    }
                    if let Some(ref disk) = disk_fallback {
                        let parsed = parse_pricing_metadata(&disk.body);
                        if !parsed.prices.is_empty() {
                            let snap = CachedUnifiedCatalogSnapshot {
                                etag: disk.etag.clone().or_else(|| parsed.etag.clone()),
                                fetched_at: Instant::now(),
                                raw_body: disk.body.clone(),
                                parsed,
                            };
                            guard.insert(slot_key, snap.clone());
                            return UnifiedCatalogOutcome::Hit(Box::new(snap));
                        }
                    }
                } else if status.is_success() {
                    let header_etag = resp
                        .headers()
                        .get("etag")
                        .and_then(|v| v.to_str().ok())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    if let Ok(raw_body) = resp.json::<Value>().await {
                        let is_unified = raw_body.get("models").and_then(Value::as_array).is_some();
                        if is_unified {
                            let parsed = parse_pricing_metadata(&raw_body);
                            if !parsed.prices.is_empty() || parsed.schema_version >= 2 {
                                if require_active_main_match {
                                    let (Some(p), Some(key)) = (paths, trimmed_cred) else {
                                        return UnifiedCatalogOutcome::Unavailable;
                                    };
                                    if !is_active_main_catalog_context(p, norm_base, key) {
                                        return UnifiedCatalogOutcome::Unavailable;
                                    }
                                }
                                let resolved_etag = header_etag.or_else(|| parsed.etag.clone());
                                if let Some(p) = paths {
                                    let _ = write_persisted_catalog_bucket(
                                        p,
                                        norm_base,
                                        &cred_tag,
                                        resolved_etag.clone(),
                                        raw_body.clone(),
                                    );
                                }
                                let snap = CachedUnifiedCatalogSnapshot {
                                    etag: resolved_etag,
                                    fetched_at: Instant::now(),
                                    raw_body,
                                    parsed,
                                };
                                let mut guard = self.unified.write().await;
                                guard.insert(slot_key, snap.clone());
                                return UnifiedCatalogOutcome::Hit(Box::new(snap));
                            }
                        }
                    }
                } else if status == reqwest::StatusCode::NOT_FOUND {
                    // Older gateway without /api/catalog(/me): return Unavailable so callers use legacy /api/pricing + /v1/models
                    return UnifiedCatalogOutcome::Unavailable;
                }
            }
        }

        if force_refresh {
            return UnifiedCatalogOutcome::Unavailable;
        }

        // Network unreachable / transient error on non-forced read: serve L1 stale or L2 persisted
        // disk snapshot without extending its TTL.
        {
            let guard = self.unified.read().await;
            if let Some(stale) = guard.get(&slot_key) {
                if !stale.parsed.prices.is_empty() {
                    return UnifiedCatalogOutcome::Hit(Box::new(stale.clone()));
                }
            }
        }
        if let Some(disk) = disk_fallback {
            let parsed = parse_pricing_metadata(&disk.body);
            if !parsed.prices.is_empty() {
                let expired_at = Instant::now()
                    .checked_sub(PRICING_CACHE_TTL + Duration::from_secs(1))
                    .unwrap_or_else(Instant::now);
                let snap = CachedUnifiedCatalogSnapshot {
                    etag: disk.etag.or_else(|| parsed.etag.clone()),
                    fetched_at: expired_at,
                    raw_body: disk.body,
                    parsed,
                };
                return UnifiedCatalogOutcome::Hit(Box::new(snap));
            }
        }
        UnifiedCatalogOutcome::Unavailable
    }

    pub(super) async fn read_fresh_pricing(&self, base_url: &str) -> Option<CachedPricingSnapshot> {
        let guard = self.pricing.read().await;
        guard.as_ref().and_then(|snap| {
            if snap.base_url == base_url
                && snap.fetched_at.elapsed() < PRICING_CACHE_TTL
                && !snap.parsed.prices.is_empty()
            {
                Some(snap.clone())
            } else {
                None
            }
        })
    }

    pub(super) async fn read_stale_pricing(&self, base_url: &str) -> Option<CachedPricingSnapshot> {
        let guard = self.pricing.read().await;
        guard.as_ref().and_then(|snap| {
            if snap.base_url == base_url && !snap.parsed.prices.is_empty() {
                Some(snap.clone())
            } else {
                None
            }
        })
    }

    pub(super) async fn get_or_fetch_pricing(
        &self,
        base_url: &str,
        bypass_system_proxy: bool,
        force_refresh: bool,
        allow_stale_fallback: bool,
    ) -> Result<CachedPricingSnapshot, String> {
        if !force_refresh {
            if let Some(cached) = self.read_fresh_pricing(base_url).await {
                return Ok(cached);
            }
        }

        let _fetch_guard = self.pricing_fetch_lock.lock().await;
        if !force_refresh {
            if let Some(cached) = self.read_fresh_pricing(base_url).await {
                return Ok(cached);
            }
        }

        let fetch_result: Result<CachedPricingSnapshot, String> = async {
            let client = shared_metadata_client(bypass_system_proxy)?;
            let pricing_url = format!("{base_url}/api/pricing");
            let resp = client
                .get(&pricing_url)
                .timeout(PRICING_FETCH_TIMEOUT)
                .send()
                .await
                .map_err(|e| format!("拉取模型广场定价失败: {e}"))?;
            let status = resp.status();
            if !status.is_success() {
                let body_text = resp.text().await.unwrap_or_default();
                let snippet: String = body_text.chars().take(160).collect();
                return Err(format!(
                    "模型广场接口返回 HTTP {}: {snippet}",
                    status.as_u16()
                ));
            }
            let raw_body: Value = resp
                .json()
                .await
                .map_err(|e| format!("解析模型广场定价数据失败: {e}"))?;
            let parsed = parse_pricing_metadata(&raw_body);
            Ok(CachedPricingSnapshot {
                base_url: base_url.to_string(),
                fetched_at: Instant::now(),
                raw_body,
                parsed,
            })
        }
        .await;

        match fetch_result {
            Ok(snap) => {
                if !snap.parsed.prices.is_empty() {
                    let mut guard = self.pricing.write().await;
                    *guard = Some(snap.clone());
                    return Ok(snap);
                }
                if allow_stale_fallback {
                    if let Some(stale) = self.read_stale_pricing(base_url).await {
                        return Ok(stale);
                    }
                }
                Ok(snap)
            }
            Err(err) => {
                if allow_stale_fallback {
                    if let Some(stale) = self.read_stale_pricing(base_url).await {
                        return Ok(stale);
                    }
                }
                Err(err)
            }
        }
    }

    pub(super) async fn read_fresh_perf(&self, base_url: &str) -> Option<HashMap<String, ModelPerfInfo>> {
        let guard = self.perf.read().await;
        guard.as_ref().and_then(|snap| {
            if snap.base_url == base_url
                && snap.fetched_at.elapsed() < PERF_CACHE_TTL
                && !snap.data.is_empty()
            {
                Some(snap.data.clone())
            } else {
                None
            }
        })
    }

    pub(super) async fn read_stale_perf(&self, base_url: &str) -> Option<HashMap<String, ModelPerfInfo>> {
        let guard = self.perf.read().await;
        guard.as_ref().and_then(|snap| {
            if snap.base_url == base_url && !snap.data.is_empty() {
                Some(snap.data.clone())
            } else {
                None
            }
        })
    }

    pub(super) async fn get_or_fetch_perf(
        &self,
        base_url: &str,
        bypass_system_proxy: bool,
        force_refresh: bool,
    ) -> HashMap<String, ModelPerfInfo> {
        if !force_refresh {
            if let Some(cached) = self.read_fresh_perf(base_url).await {
                return cached;
            }
        }

        let _fetch_guard = self.perf_fetch_lock.lock().await;
        if !force_refresh {
            if let Some(cached) = self.read_fresh_perf(base_url).await {
                return cached;
            }
        }

        if let Ok(client) = shared_metadata_client(bypass_system_proxy) {
            let perf_url = format!("{base_url}/api/perf-metrics/summary");
            if let Ok(resp) = client.get(&perf_url).timeout(PERF_FETCH_TIMEOUT).send().await {
                if resp.status().is_success() {
                    if let Ok(v) = resp.json::<Value>().await {
                        let parsed = parse_perf_metrics_summary(&v);
                        if !parsed.is_empty() {
                            let mut guard = self.perf.write().await;
                            *guard = Some(CachedPerfSnapshot {
                                base_url: base_url.to_string(),
                                fetched_at: Instant::now(),
                                data: parsed.clone(),
                            });
                            return parsed;
                        }
                    }
                }
            }
        }

        self.read_stale_perf(base_url).await.unwrap_or_default()
    }

    pub(super) async fn read_fresh_aihot(&self, base_url: &str) -> Option<HashMap<String, AihotRankInfo>> {
        let guard = self.aihot.read().await;
        guard.as_ref().and_then(|snap| {
            if snap.base_url == base_url
                && snap.fetched_at.elapsed() < AIHOT_CACHE_TTL
                && !snap.data.is_empty()
            {
                Some(snap.data.clone())
            } else {
                None
            }
        })
    }

    pub(super) async fn read_stale_aihot(&self, base_url: &str) -> Option<HashMap<String, AihotRankInfo>> {
        let guard = self.aihot.read().await;
        guard.as_ref().and_then(|snap| {
            if snap.base_url == base_url && !snap.data.is_empty() {
                Some(snap.data.clone())
            } else {
                None
            }
        })
    }

    pub(super) async fn get_or_fetch_aihot(
        &self,
        base_url: &str,
        bypass_system_proxy: bool,
        force_refresh: bool,
    ) -> HashMap<String, AihotRankInfo> {
        if !force_refresh {
            if let Some(cached) = self.read_fresh_aihot(base_url).await {
                return cached;
            }
        }

        let _fetch_guard = self.aihot_fetch_lock.lock().await;
        if !force_refresh {
            if let Some(cached) = self.read_fresh_aihot(base_url).await {
                return cached;
            }
        }

        if let Ok(client) = shared_metadata_client(bypass_system_proxy) {
            let aihot_url = format!("{base_url}/api/pricing/aihot-leaderboard");
            if let Ok(resp) = client.get(&aihot_url).timeout(AIHOT_FETCH_TIMEOUT).send().await {
                if resp.status().is_success() {
                    if let Ok(v) = resp.json::<Value>().await {
                        let parsed = parse_aihot_leaderboard(&v);
                        if !parsed.is_empty() {
                            let mut guard = self.aihot.write().await;
                            *guard = Some(CachedAihotSnapshot {
                                base_url: base_url.to_string(),
                                fetched_at: Instant::now(),
                                data: parsed.clone(),
                            });
                            return parsed;
                        }
                    }
                }
            }
        }

        self.read_stale_aihot(base_url).await.unwrap_or_default()
    }

    pub(super) async fn get_or_fetch_models_list(
        &self,
        is_v1beta: bool,
        base_url: &str,
        bypass_system_proxy: bool,
        credential: &str,
        force_refresh: bool,
    ) -> Result<Value, String> {
        let (slot, fetch_lock, path) = if is_v1beta {
            (
                &self.v1beta_models,
                &self.v1beta_models_fetch_lock,
                AGY_MODELS_PATH,
            )
        } else {
            (&self.v1_models, &self.v1_models_fetch_lock, "/v1/models")
        };
        let cred_tag = credential_fingerprint(credential);

        if !force_refresh {
            let guard = slot.read().await;
            if let Some(ref snap) = *guard {
                if snap.base_url == base_url
                    && snap.credential_tag == cred_tag
                    && snap.fetched_at.elapsed() < UI_MODELS_CACHE_TTL
                {
                    return Ok(snap.body.clone());
                }
            }
        }

        let _fetch_guard = fetch_lock.lock().await;
        if !force_refresh {
            let guard = slot.read().await;
            if let Some(ref snap) = *guard {
                if snap.base_url == base_url
                    && snap.credential_tag == cred_tag
                    && snap.fetched_at.elapsed() < UI_MODELS_CACHE_TTL
                {
                    return Ok(snap.body.clone());
                }
            }
        }

        let fetch_result: Result<Value, String> = async {
            let client = shared_metadata_client(bypass_system_proxy)?;
            let url = format!("{base_url}{path}");
            let req = if is_v1beta {
                client.get(&url).header("x-goog-api-key", credential)
            } else {
                client.get(&url).bearer_auth(credential)
            };
            let resp = req
                .timeout(MODELS_FETCH_TIMEOUT)
                .send()
                .await
                .map_err(|e| format!("拉取上游模型列表失败: {e}"))?;
            let status = resp.status();
            if is_v1beta && matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                let mut guard = slot.write().await;
                if guard.as_ref().is_some_and(|snap| {
                    snap.base_url == base_url && snap.credential_tag == cred_tag
                }) {
                    *guard = None;
                }
            }
            if !status.is_success() {
                let body_text = resp.text().await.unwrap_or_default();
                let snippet: String = body_text.chars().take(160).collect();
                return Err(format!("上游返回 HTTP {}: {snippet}", status.as_u16()));
            }
            resp.json::<Value>()
                .await
                .map_err(|e| format!("解析上游模型列表失败: {e}"))
        }
        .await;

        match fetch_result {
            Ok(body) => {
                let mut guard = slot.write().await;
                *guard = Some(CachedModelsSnapshot {
                    base_url: base_url.to_string(),
                    credential_tag: cred_tag,
                    fetched_at: Instant::now(),
                    body: body.clone(),
                });
                Ok(body)
            }
            Err(err) => {
                if !force_refresh {
                    let guard = slot.read().await;
                    if let Some(ref snap) = *guard {
                        if snap.base_url == base_url && snap.credential_tag == cred_tag {
                            return Ok(snap.body.clone());
                        }
                    }
                }
                Err(err)
            }
        }
    }
}

pub(super) fn current_utc_ymd() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}")
}

pub fn resolve_promo_ends_on_at_date(
    model_id: &str,
    item: Option<&Value>,
    today_ymd: &str,
) -> Option<String> {
    if let Some(explicit) = item
        .and_then(|v| v.get("promo_ends_on").or_else(|| v.get("promoEndsOn")))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if explicit >= today_ymd {
            return Some(explicit.to_string());
        }
        return None;
    }
    let lower = model_id.trim().to_ascii_lowercase();
    let (base, _) = split_effort_slug(&lower);
    if matches!(base, "gemini-4-carbon") && today_ymd <= GEMINI_4_PROMO_CUTOFF {
        return Some(GEMINI_4_PROMO_CUTOFF.to_string());
    }
    None
}

pub fn resolve_promo_ends_on(model_id: &str, item: Option<&Value>) -> Option<String> {
    let today = current_utc_ymd();
    resolve_promo_ends_on_at_date(model_id, item, &today)
}

pub(super) fn extract_expr_named_f64(expr: &str, keys: &[&str]) -> Option<f64> {
    for &key in keys {
        let mut cursor = expr;
        while let Some(idx) = cursor.find(key) {
            let after_key = &cursor[idx + key.len()..];
            let trimmed = after_key.trim_start_matches(['"', '\'', ' ', '\t', ':', '=']);
            if trimmed.len() < after_key.len() {
                let num_len = trimmed
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .count();
                if num_len > 0 {
                    if let Ok(val) = trimmed[..num_len].parse::<f64>() {
                        if val.is_finite() && val > 0.0 {
                            return Some(val);
                        }
                    }
                }
            }
            cursor = after_key;
        }
    }
    None
}

pub(super) fn extract_first_tier_prices(
    item: &Value,
    billing_expr: &str,
) -> (Option<f64>, Option<f64>, Option<f64>) {
    let read_from_tier_obj = |tier: &Value| -> (Option<f64>, Option<f64>, Option<f64>) {
        let inp = tier
            .get("inputPrice")
            .or_else(|| tier.get("input_price"))
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n > 0.0);
        let cache = tier
            .get("cacheReadPrice")
            .or_else(|| tier.get("cache_read_price"))
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n > 0.0);
        let out = tier
            .get("outputPrice")
            .or_else(|| tier.get("output_price"))
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n > 0.0);
        (inp, cache, out)
    };

    for field in ["tiered_prices", "tiers", "pricing_tiers", "billing_tiers"] {
        if let Some(first) = item
            .get(field)
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
        {
            let res = read_from_tier_obj(first);
            if res.0.is_some() || res.1.is_some() || res.2.is_some() {
                return res;
            }
        }
    }

    if !billing_expr.is_empty() {
        if let Ok(parsed) = serde_json::from_str::<Value>(billing_expr) {
            if let Some(first) = parsed.as_array().and_then(|a| a.first()).or_else(|| {
                parsed
                    .get("tiers")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
            }) {
                let res = read_from_tier_obj(first);
                if res.0.is_some() || res.1.is_some() || res.2.is_some() {
                    return res;
                }
            } else if parsed.is_object() {
                let res = read_from_tier_obj(&parsed);
                if res.0.is_some() || res.1.is_some() || res.2.is_some() {
                    return res;
                }
            }
        }
        let inp = extract_expr_named_f64(billing_expr, &["inputPrice", "input_price"]);
        let cache = extract_expr_named_f64(billing_expr, &["cacheReadPrice", "cache_read_price"]);
        let out = extract_expr_named_f64(billing_expr, &["outputPrice", "output_price"]);
        if inp.is_some() || cache.is_some() || out.is_some() {
            return (inp, cache, out);
        }
    }

    (None, None, None)
}

pub(super) fn has_tiered_plugin_variant(item: &Value) -> bool {
    if item
        .get("has_tiered_plugin_variant")
        .or_else(|| item.get("hasTieredPluginVariant"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        return true;
    }
    item.get("channels")
        .and_then(Value::as_array)
        .is_some_and(|arr| {
            arr.iter().any(|ch| {
                ch.get("has_tiered_plugin_variant")
                    .and_then(Value::as_bool)
                    == Some(true)
                    || ch.get("is_tiered").and_then(Value::as_bool) == Some(true)
                    || ch.get("billing_mode").and_then(Value::as_str) == Some("tiered_expr")
                    || ch
                        .get("billing_expr")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.trim().is_empty())
            })
        })
}

pub(super) fn extract_item_tags(item: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push_tag = |raw: &str| {
        let t = raw.trim();
        if !t.is_empty() && seen.insert(t.to_ascii_lowercase()) {
            out.push(t.to_string());
        }
    };
    if let Some(arr) = item.get("tags").and_then(Value::as_array) {
        for v in arr {
            if let Some(s) = v.as_str() {
                push_tag(s);
            }
        }
    } else if let Some(s) = item.get("tags").and_then(Value::as_str) {
        for part in s.split([',', '，', ';']) {
            push_tag(part);
        }
    }
    out
}

pub fn infer_vendor_name(model_id: &str, item: Option<&Value>) -> Option<String> {
    let from_id = vendor_from_model_id(model_id);
    if let Some(raw_vendor) = item
        .and_then(|v| {
            v.get("vendor_name")
                .or_else(|| v.get("vendorName"))
                .or_else(|| v.get("vendor"))
                .or_else(|| v.get("provider"))
                .or_else(|| v.get("owned_by"))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let owner_lower = raw_vendor.to_ascii_lowercase();
        let owner_says_google = owner_lower.contains("google") || owner_lower.contains("gemini");
        // `/v1/models` stamps multi-endpoint Claude models with `owned_by: "google gemini"`.
        // A recognizable model id wins over that owner string so Claude stays Anthropic.
        if owner_says_google {
            if let Some(id_vendor) = from_id {
                if id_vendor != "Google" {
                    return Some(id_vendor.to_string());
                }
            }
        }
        let norm = match owner_lower.as_str() {
            "openai" => Some("OpenAI"),
            "anthropic" | "claude" => Some("Anthropic"),
            "google" | "gemini" | "vertex" | "vertex-ai" | "google gemini" => Some("Google"),
            "deepseek" => Some("DeepSeek"),
            "xai" | "grok" => Some("xAI"),
            "moonshot" | "kimi" => Some("Moonshot"),
            "zhipu" | "glm" | "bigmodel" => Some("Zhipu"),
            "minimax" => Some("MiniMax"),
            "xiaomi" | "mimo" => Some("Xiaomi"),
            "tencent" | "hunyuan" => Some("Tencent"),
            "bytedance" | "doubao" | "volcengine" | "seed" => Some("ByteDance"),
            "alibaba" | "qwen" | "dashscope" => Some("Alibaba"),
            "custom" | "system" | "default" | "tako" => None,
            _ => Some(raw_vendor),
        };
        if let Some(v) = norm {
            return Some(v.to_string());
        }
    }

    from_id.map(str::to_string)
}

pub(super) fn vendor_from_model_id(model_id: &str) -> Option<&'static str> {
    let lower = model_id.trim().to_ascii_lowercase();
    if lower.starts_with("gpt-")
        || lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
        || lower.starts_with("sora")
        || lower.starts_with("dall-e")
        || lower.starts_with("whisper")
        || lower.starts_with("text-embedding-")
    {
        Some("OpenAI")
    } else if lower.starts_with("claude-") {
        Some("Anthropic")
    } else if lower.starts_with("gemini-")
        || lower.starts_with("gemma-")
        || lower.starts_with("imagen")
        || lower.starts_with("veo")
    {
        Some("Google")
    } else if lower.starts_with("deepseek-") {
        Some("DeepSeek")
    } else if lower.starts_with("grok-") {
        Some("xAI")
    } else if lower.starts_with("kimi-") {
        Some("Moonshot")
    } else if lower.starts_with("glm-") || lower.starts_with("cogvideo") {
        Some("Zhipu")
    } else if lower.starts_with("minimax-") || lower.starts_with("hailuo") {
        Some("MiniMax")
    } else if lower.starts_with("mimo-") {
        Some("Xiaomi")
    } else if lower == "hy3" || lower.starts_with("hunyuan") || lower.starts_with("hy-") {
        Some("Tencent")
    } else if lower.starts_with("qwen") || lower.starts_with("wan") || lower.starts_with("cosyvoice")
    {
        Some("Alibaba")
    } else if lower.starts_with("seed") || lower.starts_with("doubao") {
        Some("ByteDance")
    } else if lower.starts_with("flux") {
        Some("Black Forest Labs")
    } else if lower.starts_with("kling") {
        Some("Kuaishou")
    } else if lower.starts_with("vidu") {
        Some("Shengshu")
    } else if lower.starts_with("swe-") || lower.starts_with("composer-") {
        Some("Cognition / Cursor")
    } else {
        None
    }
}

pub(super) fn parse_compact_token_count(token_str: &str) -> Option<u64> {
    let cleaned = token_str
        .trim()
        .trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '，' | ',' | '。' | '.'))
        .replace("上下文", "")
        .replace("context", "")
        .replace("Context", "")
        .replace("tokens", "")
        .replace("Tokens", "");
    let s = cleaned.trim();
    if s.is_empty() {
        return None;
    }
    let last = s.chars().last()?;
    if matches!(last, 'm' | 'M') {
        let num = s[..s.len() - 1].trim().parse::<f64>().ok()?;
        if (0.1..=100.0).contains(&num) {
            return Some((num * 1_000_000.0).round() as u64);
        }
    } else if matches!(last, 'k' | 'K') {
        let num = s[..s.len() - 1].trim().parse::<f64>().ok()?;
        if (4.0..=9999.0).contains(&num) {
            return Some((num * 1_000.0).round() as u64);
        }
    }
    None
}

pub(super) fn extract_context_from_description(desc: &str) -> Option<u64> {
    if desc.trim().is_empty() {
        return None;
    }
    for marker in ["上下文", "context", "Context"] {
        if let Some(idx) = desc.find(marker) {
            let after = desc[idx + marker.len()..]
                .trim_start_matches([' ', ':', '：', '为', '达', '长']);
            let tok_after: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '.')
                .collect();
            if let Some(v) = parse_compact_token_count(&tok_after) {
                return Some(v);
            }

            let before = desc[..idx].trim_end();
            let rev_tok: String = before
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '.')
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            if let Some(v) = parse_compact_token_count(&rev_tok) {
                return Some(v);
            }
        }
    }
    None
}

pub fn derive_model_capabilities(
    model_id: &str,
    item: Option<&Value>,
    tags: &[String],
    desc: &str,
    has_reasoning_levels: bool,
) -> Vec<String> {
    let lower = model_id.trim().to_ascii_lowercase();
    let desc_lower = desc.to_ascii_lowercase();
    let tags_joined = tags.join(" ").to_ascii_lowercase();
    let endpoints: Vec<String> = item
        .map(extract_endpoint_types)
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();

    let mut set: HashSet<&'static str> = HashSet::new();
    if let Some(arr) = item
        .and_then(|v| v.get("capabilities"))
        .and_then(Value::as_array)
    {
        for cap in arr.iter().filter_map(Value::as_str) {
            match cap.trim().to_ascii_lowercase().as_str() {
                "chat" => {
                    set.insert("chat");
                }
                "reason" | "reasoning" | "thinking" => {
                    set.insert("reason");
                }
                "vision" | "multimodal" => {
                    set.insert("vision");
                }
                "code" | "coding" => {
                    set.insert("code");
                }
                "image" | "images" => {
                    set.insert("image");
                }
                "video" => {
                    set.insert("video");
                }
                "audio" | "speech" | "voice" => {
                    set.insert("audio");
                }
                "embed" | "embedding" | "embeddings" => {
                    set.insert("embed");
                }
                _ => {}
            }
        }
    }

    let is_embed = lower.contains("embed")
        || lower.contains("rerank")
        || lower.starts_with("bge-")
        || endpoints.iter().any(|e| e.contains("embed"))
        || tags_joined.contains("向量")
        || tags_joined.contains("embedding");
    if is_embed {
        set.insert("embed");
    }

    let is_image = lower.contains("image")
        || lower.contains("imagen")
        || lower.starts_with("flux")
        || lower.starts_with("dall-e")
        || lower.contains("ideogram")
        || lower.contains("recraft")
        || lower.contains("midjourney")
        || lower.contains("seedream")
        || lower.contains("kolors")
        || endpoints.iter().any(|e| e.contains("image") || e.contains("dall-e"))
        || tags_joined.contains("生图")
        || tags_joined.contains("文生图")
        || tags_joined.contains("改图")
        || desc_lower.contains("图像生成")
        || desc_lower.contains("生图");
    if is_image {
        set.insert("image");
    }

    let is_video = lower.contains("video")
        || lower.starts_with("veo")
        || lower.contains("-veo")
        || lower.starts_with("sora")
        || lower.starts_with("kling")
        || lower.starts_with("vidu")
        || lower.starts_with("hailuo")
        || lower.starts_with("wan-")
        || lower.starts_with("wan2")
        || lower.contains("seedance")
        || lower.contains("luma")
        || lower.contains("runway")
        || endpoints.iter().any(|e| e.contains("video"))
        || tags_joined.contains("视频")
        || desc_lower.contains("视频生成");
    if is_video {
        set.insert("video");
    }

    let is_audio = lower.contains("tts")
        || lower.contains("asr")
        || lower.contains("whisper")
        || lower.contains("speech")
        || lower.contains("audio")
        || lower.contains("voice")
        || lower.contains("cosyvoice")
        || endpoints.iter().any(|e| e.contains("audio") || e.contains("speech"))
        || tags_joined.contains("语音")
        || tags_joined.contains("声音")
        || tags_joined.contains("tts")
        || desc_lower.contains("语音合成")
        || desc_lower.contains("语音识别");
    if is_audio {
        set.insert("audio");
    }

    let has_chat_endpoint = endpoints.iter().any(|e| {
        matches!(
            e.as_str(),
            "openai" | "openai-response" | "anthropic" | "gemini" | "chat"
        )
    });
    let pure_media_or_embed =
        (is_embed || is_video || is_audio || (is_image && !lower.starts_with("gpt-4o")))
            && !has_chat_endpoint;
    let is_search_tool_only = lower == "web_search";

    if !pure_media_or_embed
        && !is_search_tool_only
        && !is_embed
        && !is_video
        && !(is_image
            && (lower.starts_with("flux")
                || lower.starts_with("dall-e")
                || lower.starts_with("imagen")
                || lower.starts_with("gpt-image")
                || lower.contains("seedream")
                || lower.contains("recraft")
                || lower.contains("ideogram")))
        && !(is_audio
            && (lower.contains("tts") || lower.contains("asr") || lower.contains("whisper")))
    {
        set.insert("chat");
    }

    if set.contains("chat") {
        let is_reason = has_reasoning_levels
            || lower.contains("reason")
            || lower.contains("thinking")
            || lower.contains("qwq")
            || lower.starts_with("o1")
            || lower.starts_with("o3")
            || lower.starts_with("o4")
            || lower.starts_with("gpt-5")
            || lower.starts_with("gpt-6")
            || lower.starts_with("claude-opus")
            || lower.starts_with("claude-sonnet")
            || lower.starts_with("gemini-3")
            || lower.starts_with("gemini-4")
            || lower.starts_with("deepseek-r")
            || lower.starts_with("deepseek-v4")
            || lower.starts_with("kimi-k3")
            || lower.starts_with("glm-5")
            || lower.starts_with("grok-4")
            || lower.starts_with("minimax-m")
            || lower.starts_with("mimo-v2")
            || lower.starts_with("swe-")
            || tags_joined.contains("推理")
            || tags_joined.contains("思考")
            || desc_lower.contains("推理")
            || desc_lower.contains("reasoning");
        if is_reason && !is_image {
            set.insert("reason");
        }

        let is_vision = lower.contains("vision")
            || lower.contains("-vl")
            || lower.contains("4o")
            || lower.starts_with("gpt-5")
            || lower.starts_with("gpt-6")
            || lower.starts_with("claude-")
            || lower.starts_with("gemini-")
            || lower.starts_with("grok-4")
            || lower.starts_with("kimi-k3")
            || lower.starts_with("glm-5")
            || lower.starts_with("deepseek-v4")
            || lower.starts_with("minimax-m3")
            || tags_joined.contains("视觉")
            || tags_joined.contains("看图")
            || tags_joined.contains("多模态")
            || desc_lower.contains("多模态")
            || desc_lower.contains("看图")
            || desc_lower.contains("视觉")
            || desc_lower.contains("vision");
        if is_vision {
            set.insert("vision");
        }

        let is_code = lower.contains("code")
            || lower.contains("codex")
            || lower.starts_with("swe-")
            || lower.starts_with("composer-")
            || lower.starts_with("claude-opus")
            || lower.starts_with("claude-sonnet")
            || lower.starts_with("gpt-5")
            || lower.starts_with("gpt-6")
            || lower.starts_with("deepseek-v")
            || lower.starts_with("deepseek-coder")
            || lower.starts_with("glm-5")
            || lower.starts_with("kimi-k3")
            || lower.starts_with("grok-4")
            || lower.starts_with("minimax-m3")
            || lower.starts_with("mimo-v2")
            || (lower.starts_with("gemini-3") && !is_image && !lower.contains("lite"))
            || (lower.starts_with("gemini-4") && !is_image)
            || tags_joined.contains("编程")
            || tags_joined.contains("编码")
            || tags_joined.contains("代码")
            || desc_lower.contains("编程")
            || desc_lower.contains("编码")
            || desc_lower.contains("代码")
            || desc_lower.contains("coding");
        if is_code {
            set.insert("code");
        }
    }

    const ORDER: &[&str] = &[
        "chat", "reason", "vision", "code", "image", "video", "audio", "embed",
    ];
    ORDER
        .iter()
        .filter(|&&c| set.contains(c))
        .map(|&c| c.to_string())
        .collect()
}

pub(super) fn is_media_only_capabilities(capabilities: &[String]) -> bool {
    let is_chat_llm = capabilities.iter().any(|c| c == "chat");
    !is_chat_llm
        && capabilities
            .iter()
            .any(|c| matches!(c.as_str(), "image" | "video" | "audio" | "embed"))
}

pub(super) fn extract_explicit_context_window_from_map(obj: &Map<String, Value>) -> Option<u64> {
    for field in [
        "context_window",
        "contextWindow",
        "context_length",
        "contextLength",
        "max_context_length",
        "max_input_tokens",
        "maxInputTokens",
        "inputTokenLimit",
        "input_token_limit",
    ] {
        if let Some(n) = obj.get(field).and_then(Value::as_u64) {
            if n >= 1_000 {
                return Some(n);
            }
        }
        if let Some(s) = obj.get(field).and_then(Value::as_str) {
            if let Some(parsed) = parse_compact_token_count(s) {
                return Some(parsed);
            }
        }
    }
    None
}

pub(super) fn extract_explicit_context_window(item: &Value) -> Option<u64> {
    item.as_object()
        .and_then(extract_explicit_context_window_from_map)
}

pub(super) fn collect_upstream_context_windows(upstream_models: &Value) -> HashMap<String, u64> {
    let mut out = HashMap::new();
    let Some(arr) = upstream_models
        .get("data")
        .or_else(|| upstream_models.get("models"))
        .and_then(Value::as_array)
    else {
        return out;
    };
    for item in arr {
        let Some(raw_id) = item
            .get("id")
            .or_else(|| item.get("slug"))
            .or_else(|| item.get("name"))
            .and_then(Value::as_str)
            .map(|s| s.strip_prefix("models/").unwrap_or(s).trim())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if let Some(ctx) = extract_explicit_context_window(item) {
            out.entry(raw_id.to_ascii_lowercase()).or_insert(ctx);
        }
    }
    out
}

pub(super) fn extract_server_pricing_context_window(
    item: Option<&Value>,
    tags: &[String],
    desc: &str,
    capabilities: &[String],
) -> Option<u64> {
    if let Some(ctx) = item.and_then(extract_explicit_context_window) {
        return Some(ctx);
    }

    if is_media_only_capabilities(capabilities) {
        return None;
    }

    for tag in tags {
        if let Some(parsed) = parse_compact_token_count(tag) {
            return Some(parsed);
        }
    }

    if let Some(parsed) = extract_context_from_description(desc) {
        return Some(parsed);
    }

    None
}

pub fn extract_pricing_context_window(
    model_id: &str,
    item: Option<&Value>,
    tags: &[String],
    desc: &str,
    capabilities: &[String],
) -> Option<u64> {
    if let Some(server_ctx) =
        extract_server_pricing_context_window(item, tags, desc, capabilities)
    {
        return Some(server_ctx);
    }

    if is_media_only_capabilities(capabilities) {
        return None;
    }

    let lower = model_id.trim().to_ascii_lowercase();
    if lower.starts_with("claude-")
        || lower.starts_with("gpt-")
        || lower.starts_with("gemini-")
        || lower.starts_with("gemma-")
        || lower.starts_with("deepseek-")
        || lower.starts_with("glm-")
        || lower.starts_with("kimi-")
        || lower.starts_with("grok-")
        || lower.starts_with("minimax-")
        || lower.starts_with("mimo-")
        || lower.starts_with("swe-")
        || lower.starts_with("composer-")
        || lower == "hy3"
    {
        return Some(model_context_window(model_id));
    }
    None
}

pub fn parse_pricing_metadata(body: &Value) -> PricingCache {
    let mut cache = PricingCache {
        schema_version: body
            .get("schema_version")
            .and_then(Value::as_u64)
            .unwrap_or(1) as u32,
        etag: body
            .get("etag")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        ..Default::default()
    };
    if let Some(cap_arr) = body.get("capabilities").and_then(Value::as_array) {
        for raw_cap in cap_arr {
            let Some(id) = raw_cap
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let label_zh = raw_cap
                .get("label_zh")
                .or_else(|| raw_cap.get("labelZh"))
                .or_else(|| raw_cap.get("label"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(id)
                .to_string();
            cache.capability_defs.push(CatalogCapabilityDef {
                id: id.to_string(),
                label_zh,
                label_en: raw_cap
                    .get("label_en")
                    .or_else(|| raw_cap.get("labelEn"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                primary_endpoint: raw_cap
                    .get("primary_endpoint")
                    .or_else(|| raw_cap.get("primaryEndpoint"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                playground_tab: raw_cap
                    .get("playground_tab")
                    .or_else(|| raw_cap.get("playgroundTab"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                mcp_tool: raw_cap
                    .get("mcp_tool")
                    .or_else(|| raw_cap.get("mcpTool"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                order: raw_cap
                    .get("order")
                    .and_then(Value::as_i64)
                    .unwrap_or(100) as i32,
            });
        }
        cache
            .capability_defs
            .sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
    }
    if let Some(tag_arr) = body.get("capability_tags").and_then(Value::as_array) {
        for raw_tag in tag_arr {
            let Some(id) = raw_tag
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let label_zh = raw_tag
                .get("label_zh")
                .or_else(|| raw_tag.get("labelZh"))
                .or_else(|| raw_tag.get("label"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(id)
                .to_string();
            cache.capability_tag_defs.push(CatalogCapabilityTagDef {
                id: id.to_string(),
                capability: raw_tag
                    .get("capability")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                label_zh,
                label_en: raw_tag
                    .get("label_en")
                    .or_else(|| raw_tag.get("labelEn"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                group: raw_tag
                    .get("group")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
        }
    }
    if let Some(presets) = body.get("client_presets").filter(|v| v.is_object()) {
        cache.extra_antigravity_models = extract_preset_string_list(
            presets,
            "desktop",
            "antigravity",
            "extra_allowed_models",
        );
        cache.client_presets = Some(presets.clone());
    }

    let top_group_ratio: HashMap<String, f64> = body
        .get("group_ratio")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(k, v)| v.as_f64().filter(|n| n.is_finite()).map(|n| (k.clone(), n)))
                .collect()
        })
        .unwrap_or_default();

    let Some(items) = body
        .get("models")
        .and_then(Value::as_array)
        .or_else(|| body.get("data").and_then(Value::as_array))
    else {
        return cache;
    };
    for item in items {
        let Some(model_name) = item
            .get("id")
            .or_else(|| item.get("model_name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if model_name == "gemini-3.1-flash-image" {
            cache.has_flash_image = true;
        }
        if let Some(desc) = item
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            cache
                .descriptions
                .insert(model_name.to_string(), desc.to_string());
        }
        if let Some(raw_levels) = item.get("reasoning_levels").filter(|value| !value.is_null()) {
            let mut present = HashSet::new();
            for lvl in raw_levels.as_array().into_iter().flatten() {
                if let Some(s) = lvl.as_str() {
                    let norm = s.trim().to_ascii_lowercase();
                    if ALLOWED_EFFORTS.contains(&norm.as_str()) {
                        present.insert(norm);
                    }
                }
            }
            let ordered: Vec<String> = ALLOWED_EFFORTS
                .iter()
                .filter(|eff| present.contains(**eff))
                .map(|eff| (*eff).to_string())
                .collect();
            cache.reasoning_levels.insert(model_name.to_string(), ordered);
        }

        let item_group_ratio = item.get("group_ratio").and_then(Value::as_object);
        let ch_min_map = item
            .get("group_channel_ratio_min")
            .and_then(Value::as_object);
        let ch_max_map = item
            .get("group_channel_ratio_max")
            .and_then(Value::as_object);
        let enable_groups: Vec<&str> = item
            .get("enable_groups")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();

        let mut min_ratio = f64::INFINITY;
        let mut max_ratio = f64::NEG_INFINITY;
        for g in &enable_groups {
            let gr = item_group_ratio
                .and_then(|m| m.get(*g))
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite())
                .or_else(|| top_group_ratio.get(*g).copied())
                .unwrap_or(1.0);
            let cm = ch_min_map
                .and_then(|m| m.get(*g))
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite())
                .unwrap_or(1.0);
            let cx = ch_max_map
                .and_then(|m| m.get(*g))
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite())
                .unwrap_or(cm);
            min_ratio = min_ratio.min(gr * cm);
            max_ratio = max_ratio.max(gr * cx);
        }
        let display_group_ratio = if min_ratio.is_finite() {
            min_ratio
        } else {
            1.0
        };
        let display_group_ratio_max = if max_ratio.is_finite() {
            max_ratio
        } else {
            display_group_ratio
        };

        let quota_type = item.get("quota_type").and_then(Value::as_i64).unwrap_or(0);
        let billing_mode = item
            .get("billing_mode")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let billing_expr = item
            .get("billing_expr")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let is_dynamic_pricing = billing_mode == "tiered_expr" || !billing_expr.is_empty();
        let model_ratio = item
            .get("model_ratio")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
            .unwrap_or(0.0);
        let completion_ratio = item
            .get("completion_ratio")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
            .unwrap_or(0.0);
        let model_price = item
            .get("model_price")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
            .unwrap_or(0.0);
        let std_load_raw = item
            .get("standard_load_price_per_million")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n > 0.0);
        let realized_usd_per_m = item
            .get("realized_price_per_million")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n > 0.0);
        let cache_hit_rate = item
            .get("cache_hit_rate")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n > 0.0 && *n <= 1.0);

        let has_usage_schema = item
            .get("billing_usage_schema")
            .and_then(Value::as_object)
            .is_some_and(|m| !m.is_empty());
        let is_non_free_special = matches!(
            model_name.to_ascii_lowercase().as_str(),
            "tako-auto" | "web_search" | "speech_tts" | "speech_asr"
        );
        let has_explicit_price_field = item.get("model_ratio").is_some()
            || item.get("model_price").is_some()
            || item.get("quota_type").is_some();
        let is_free = has_explicit_price_field
            && !is_dynamic_pricing
            && !has_usage_schema
            && !is_non_free_special
            && realized_usd_per_m.is_none()
            && ((quota_type == 1 && model_price <= 0.0)
                || (quota_type == 0 && model_ratio <= 0.0 && model_price <= 0.0));

        let standard_load_usd_per_m = if quota_type == 0 {
            std_load_raw
                .map(|base| base * display_group_ratio)
                .filter(|v| v.is_finite() && *v > 0.0)
        } else {
            None
        };
        let standard_load_max_usd_per_m = if quota_type == 0
            && display_group_ratio_max.is_finite()
            && display_group_ratio_max > display_group_ratio + 1e-9
        {
            std_load_raw
                .map(|base| base * display_group_ratio_max)
                .filter(|v| v.is_finite() && *v > 0.0)
        } else {
            None
        };
        let (tier_in, tier_cache, tier_out) = extract_first_tier_prices(item, billing_expr);
        let cache_ratio = item
            .get("cache_ratio")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n > 0.0);

        let input_usd_per_m = if quota_type == 0 && model_ratio > 0.0 {
            Some(model_ratio * 2.0 * display_group_ratio).filter(|v| v.is_finite() && *v > 0.0)
        } else if quota_type == 0 && is_dynamic_pricing {
            tier_in
                .map(|p| p * display_group_ratio)
                .filter(|v| v.is_finite() && *v > 0.0)
        } else {
            None
        };
        let cache_usd_per_m = if quota_type == 0 {
            if is_dynamic_pricing {
                tier_cache
                    .map(|p| p * display_group_ratio)
                    .or_else(|| {
                        input_usd_per_m.zip(cache_ratio).map(|(inp, cr)| inp * cr)
                    })
                    .filter(|v| v.is_finite() && *v > 0.0)
            } else {
                input_usd_per_m
                    .zip(cache_ratio)
                    .map(|(inp, cr)| inp * cr)
                    .filter(|v| v.is_finite() && *v > 0.0)
            }
        } else {
            None
        };
        let output_usd_per_m = if quota_type == 0 && model_ratio > 0.0 && completion_ratio > 0.0 {
            Some(model_ratio * 2.0 * completion_ratio * display_group_ratio)
                .filter(|v| v.is_finite() && *v > 0.0)
        } else if quota_type == 0 && is_dynamic_pricing {
            tier_out
                .map(|p| p * display_group_ratio)
                .filter(|v| v.is_finite() && *v > 0.0)
        } else {
            None
        };
        let request_usd = if quota_type == 1 && model_price > 0.0 {
            Some(model_price * display_group_ratio).filter(|v| v.is_finite() && *v > 0.0)
        } else {
            None
        };
        let channels: Vec<ModelChannelPrice> = item
            .get("channels")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|ch| {
                        let name = ch
                            .get("channel_name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())?
                            .to_string();
                        let ratio = ch
                            .get("channel_ratio")
                            .and_then(Value::as_f64)
                            .filter(|r| r.is_finite() && *r > 0.0)?;
                        let std_load = if quota_type == 0 {
                            ch.get("standard_load_price_per_million")
                                .and_then(Value::as_f64)
                                .filter(|v| v.is_finite() && *v > 0.0)
                        } else {
                            None
                        };
                        Some(ModelChannelPrice {
                            name,
                            ratio,
                            standard_load_usd_per_m: std_load,
                        })
                    })
                    .take(6)
                    .collect()
            })
            .unwrap_or_default();

        let min_channel_ratio = item
            .get("channels")
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter()
                    .filter_map(|ch| {
                        ch.get("channel_ratio")
                            .and_then(Value::as_f64)
                            .filter(|r| r.is_finite() && *r > 0.0)
                    })
                    .reduce(f64::min)
            })
            .or_else(|| {
                if ch_min_map.is_some() && min_ratio.is_finite() && min_ratio > 0.0 {
                    Some(min_ratio)
                } else {
                    None
                }
            });

        let official_multiplier = if quota_type == 0
            && model_ratio > 0.0
            && !has_usage_schema
            && !is_dynamic_pricing
            && !has_tiered_plugin_variant(item)
        {
            min_channel_ratio
                .map(|r| r / OFFICIAL_PRICE_RATIO_BASE)
                .filter(|m| m.is_finite() && *m > 0.0)
        } else {
            None
        };

        let raw_desc = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("");
        let tags = extract_item_tags(item);
        let primary_capability = item
            .get("capability")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let capability_tags: Vec<String> = item
            .get("capability_tags")
            .or_else(|| item.get("features"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let input_modalities: Vec<String> = item
            .get("input_modalities")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let output_modalities: Vec<String> = item
            .get("output_modalities")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let endpoints = extract_endpoint_types(item);
        let has_levels = cache.reasoning_levels.get(model_name).is_some_and(|levels| !levels.is_empty());
        let mut capabilities =
            derive_model_capabilities(model_name, Some(item), &tags, raw_desc, has_levels);
        if let Some(ref pcap) = primary_capability {
            let mapped = match pcap.as_str() {
                "tts" | "asr" => "audio",
                "router" => "chat",
                other => other,
            };
            if !capabilities.iter().any(|c| c == mapped) {
                capabilities.insert(0, mapped.to_string());
            }
            if !capabilities.iter().any(|c| c == pcap) {
                capabilities.push(pcap.clone());
            }
            // If server explicitly classified model as non-chat/non-router, strip guessed "chat"
            if !matches!(pcap.as_str(), "chat" | "router") {
                capabilities.retain(|c| c != "chat");
            }
        }
        if input_modalities.iter().any(|m| m == "image" || m == "video")
            && !capabilities.iter().any(|c| c == "vision")
            && matches!(primary_capability.as_deref(), None | Some("chat") | Some("router"))
        {
            capabilities.push("vision".to_string());
        }
        if capability_tags.iter().any(|t| t == "code") && !capabilities.iter().any(|c| c == "code") {
            capabilities.push("code".to_string());
        }
        if capability_tags.iter().any(|t| t == "reasoning")
            && !capabilities.iter().any(|c| c == "reason")
        {
            capabilities.push("reason".to_string());
        }

        let explicit_eff_ctx = item
            .get("effective_context_window")
            .and_then(Value::as_u64)
            .filter(|&n| n >= 1_000);
        let explicit_raw_ctx = item
            .get("context_window")
            .and_then(Value::as_u64)
            .filter(|&n| n >= 1_000);
        let explicit_max_ctx = item
            .get("max_context_window")
            .and_then(Value::as_u64)
            .filter(|&n| n >= 1_000);
        let server_context_window = explicit_eff_ctx.or(explicit_raw_ctx).or_else(|| {
            extract_server_pricing_context_window(Some(item), &tags, raw_desc, &capabilities)
        });
        let context_window_from_server = server_context_window.is_some();
        let context_window = server_context_window.or_else(|| {
            extract_pricing_context_window(
                model_name,
                Some(item),
                &tags,
                raw_desc,
                &capabilities,
            )
        });
        let max_output_tokens = item
            .get("max_output_tokens")
            .and_then(Value::as_u64)
            .filter(|&n| n > 0);
        let default_reasoning_level = item
            .get("default_reasoning_level")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let media_spec = item.get("media_spec").filter(|v| v.is_object()).cloned();
        let client_overrides = item
            .get("client_overrides")
            .filter(|v| v.is_object())
            .cloned();
        let mut supported_clients: Option<Vec<String>> = item
            .get("supported_clients")
            .and_then(Value::as_array)
            .or_else(|| {
                client_overrides
                    .as_ref()
                    .and_then(|co| co.get("supported_clients"))
                    .and_then(Value::as_array)
            })
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect()
            });
        if let (Some(ref mut sup_list), Some(unsupported)) = (
            &mut supported_clients,
            client_overrides
                .as_ref()
                .and_then(|co| co.get("unsupported_clients"))
                .and_then(Value::as_array),
        ) {
            let blocked: HashSet<String> = unsupported
                .iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .collect();
            sup_list.retain(|c| !blocked.contains(c));
        }
        let promo_ends_on = resolve_promo_ends_on(model_name, Some(item));
        let vendor_name = item
            .get("vendor")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| infer_vendor_name(model_name, Some(item)));

        cache.prices.insert(
            model_name.to_ascii_lowercase(),
            ModelPricingInfo {
                antigravity_native: item.get("antigravity_native").and_then(Value::as_bool),
                display_name: item.get("display_name").and_then(Value::as_str).map(str::to_owned),
                is_free,
                is_dynamic_pricing,
                standard_load_usd_per_m,
                standard_load_max_usd_per_m,
                realized_usd_per_m,
                cache_hit_rate,
                input_usd_per_m,
                cache_usd_per_m,
                output_usd_per_m,
                request_usd,
                quota_type,
                model_ratio: (model_ratio > 0.0).then_some(model_ratio),
                official_multiplier,
                promo_ends_on,
                capabilities,
                primary_capability,
                capability_tags,
                input_modalities,
                output_modalities,
                tags,
                vendor_name,
                context_window,
                effective_context_window: explicit_eff_ctx.or(server_context_window),
                max_context_window: explicit_max_ctx,
                max_output_tokens,
                default_reasoning_level,
                media_spec,
                supported_clients,
                client_overrides,
                endpoints,
                context_window_from_server,
                channels,
            },
        );
    }
    cache
}

pub fn parse_perf_metrics_summary(body: &Value) -> HashMap<String, ModelPerfInfo> {
    let mut map = HashMap::new();
    let models = body
        .get("data")
        .and_then(|d| d.get("models"))
        .and_then(Value::as_array)
        .or_else(|| body.get("models").and_then(Value::as_array));
    let Some(models) = models else {
        return map;
    };
    for item in models {
        let Some(name) = item
            .get("model_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let avg_tps = item
            .get("avg_tps")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v > 0.0);
        let avg_latency_ms = item
            .get("avg_latency_ms")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v > 0.0);
        let success_rate = item
            .get("success_rate")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0);
        if avg_tps.is_some() || avg_latency_ms.is_some() || success_rate.is_some() {
            map.insert(
                name.to_ascii_lowercase(),
                ModelPerfInfo {
                    avg_tps,
                    avg_latency_ms,
                    success_rate,
                },
            );
        }
    }
    map
}

pub fn effective_effort_levels(base_id: &str, pricing: &PricingCache) -> Option<Vec<String>> {
    let levels: Vec<_> = pricing.reasoning_levels.get(base_id)?.iter()
        .filter(|level| !matches!(level.as_str(), "off" | "none"))
        .cloned().collect();
    (levels.len() >= 2).then_some(levels)
}

pub(super) fn agy_allowed(base: &str, pricing: &PricingCache) -> bool {
    if pricing.access_denied {
        return false;
    }
    let Some(info) = pricing.prices.get(&base.to_ascii_lowercase()) else {
        return pricing.schema_version < 2 || !base.to_ascii_lowercase().starts_with("gemini-");
    };
    if info.supported_clients.as_ref().is_some_and(|clients| {
        !clients.iter().any(|client| client_id_matches_app(client, AppId::Antigravity))
    }) {
        return false;
    }
    let Some(overrides) = info.client_overrides.as_ref() else { return true };
    overrides.pointer("/antigravity/visible").and_then(Value::as_bool) != Some(false)
        && !overrides.get("unsupported_clients").and_then(Value::as_array).is_some_and(|clients| {
            clients.iter().filter_map(Value::as_str).any(|client| client_id_matches_app(client, AppId::Antigravity))
        })
}

pub(super) fn agy_google_chat(base: &str, pricing: &PricingCache) -> bool {
    let lower = base.to_ascii_lowercase();
    let info = pricing.prices.get(&lower);
    if let Some(capability) = info.and_then(|entry| entry.primary_capability.as_deref()) {
        if capability != "chat" {
            return false;
        }
    } else if matches!(lower.as_str(), "gemini-3.1-flash-image" | "gemini-3-pro-image") {
        return false;
    }
    info.and_then(|entry| entry.vendor_name.as_deref())
        .map_or_else(|| lower.starts_with("gemini-"), |vendor| vendor.eq_ignore_ascii_case("google"))
}

pub(super) fn agy_native(base: &str, pricing: &PricingCache) -> bool {
    agy_google_chat(base, pricing)
        && pricing.prices.get(&base.to_ascii_lowercase())
            .and_then(|info| info.antigravity_native).unwrap_or(true)
}

pub(super) fn antigravity_effort_levels(
    base_id: &str,
    pricing: &PricingCache,
    supported_efforts: Option<&Value>,
) -> Option<Vec<String>> {
    if !agy_allowed(base_id, pricing) || split_synthetic_model_id(base_id).is_some() {
        return None;
    }
    if !agy_google_chat(base_id, pricing) {
        return effective_effort_levels(base_id, pricing);
    }
    let catalog = pricing.reasoning_levels.get(base_id);
    let listed = supported_efforts.filter(|value| !value.is_null());
    if catalog.is_none() && pricing.schema_version >= 2 {
        return Some(Vec::new());
    }
    if catalog.is_none() && listed.is_none() {
        if pricing.schema_version < 2 && (pricing.prices.is_empty() || crate::config::legacy_agy_alias(base_id).is_some()) {
            if let Some((_, levels)) = crate::config::OFFLINE_AGY_GOOGLE_LEVELS.iter()
                .find(|(name, _)| *name == base_id)
            {
                return Some(levels.iter().map(|level| (*level).to_string()).collect());
            }
        }
        return effective_effort_levels(base_id, pricing);
    }
    Some(
        AGY_GOOGLE_EFFORTS
            .iter()
            .copied()
            .filter(|level| catalog.is_none_or(|levels| levels.iter().any(|item| item == level)))
            .filter(|level| {
                listed.is_none_or(|levels| {
                    levels.as_array().into_iter().flatten().filter_map(Value::as_str)
                        .any(|item| item.trim().eq_ignore_ascii_case(level))
                })
            })
            .map(str::to_string)
            .collect(),
    )
}

pub(super) fn strip_effort_display_suffix(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    for eff in ALLOWED_EFFORTS {
        for pat in [format!(" ({eff})"), format!(" ({eff} thinking)")] {
            if lower.ends_with(&pat) && trimmed.len() > pat.len() {
                return trimmed[..trimmed.len() - pat.len()].trim().to_string();
            }
        }
    }
    trimmed.to_string()
}

pub fn display_base_name(base_id: &str, orig_display: Option<&str>) -> String {
    let lower = base_id.trim().to_ascii_lowercase();
    match lower.as_str() {
        "gemini-3.8-flash" => "Gemini 3.8 Flash".to_string(),
        "gemini-3.7-flash" => "Gemini 3.7 Flash".to_string(),
        "gemini-3.6-flash" => "Gemini 3.6 Flash".to_string(),
        "gemini-3.5-flash" => "Gemini 3.5 Flash".to_string(),
        "gemini-3.5-flash-lite" => "Gemini 3.5 Flash Lite".to_string(),
        "gemini-3.1-pro-preview" | "gemini-3.1-pro" => "Gemini 3.1 Pro".to_string(),
        "gemini-3-pro-preview" | "gemini-3-pro" => "Gemini 3 Pro".to_string(),
        "gemini-3.1-flash-image" => "Gemini 3.1 Flash Image".to_string(),
        "gemini-3-pro-image" => "Gemini 3 Pro Image".to_string(),
        "claude-opus-5-5" => "Claude Opus 5.5".to_string(),
        "claude-sonnet-5-5" => "Claude Sonnet 5.5".to_string(),
        "swe-2-1" => "SWE-2.1".to_string(),
        "swe-2" => "SWE-2".to_string(),
        "swe-2-flash" => "SWE-2 Flash".to_string(),
        _ => {
            if let Some(cand) = orig_display.map(str::trim).filter(|s| !s.is_empty()) {
                let stripped = strip_effort_display_suffix(cand);
                if !stripped.eq_ignore_ascii_case(&lower) && stripped.chars().any(char::is_uppercase)
                {
                    return stripped;
                }
            }
            pretty_model_display_name(base_id)
        }
    }
}

pub fn effort_label(effort: &str) -> &'static str {
    match effort {
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "XHigh",
        "max" => "Max",
        _ => "Medium",
    }
}

pub(super) fn split_effort_slug(id: &str) -> (&str, u8) {
    let lower = id.trim();
    for (idx, effort) in ALLOWED_EFFORTS.iter().enumerate() {
        let suffix_len = effort.len() + 1;
        if lower.len() > suffix_len
            && lower.as_bytes()[lower.len() - suffix_len] == b'-'
            && lower[lower.len() - effort.len()..].eq_ignore_ascii_case(effort)
        {
            return (&lower[..lower.len() - suffix_len], idx as u8);
        }
    }
    (lower, 0)
}

pub(super) fn antigravity_model_sort_key(id: &str) -> (u16, String, u8) {
    let lower_id = id.trim().to_ascii_lowercase();
    let (base, eff_rank) = split_effort_slug(&lower_id);
    let family_prio: u16 = match base {
        "gemini-3.8-flash" => 14,
        "gemini-3.7-flash" => 15,
        "gemini-3.6-flash" => 16,
        "gemini-3.5-flash" => 17,
        "gemini-3.1-pro" | "gemini-3.1-pro-preview" => 18,
        "gemini-3-pro" | "gemini-3-pro-preview" => 19,
        "gemini-3.5-flash-lite" => 20,
        "claude-opus-5-5" => 30,
        "claude-opus-5" => 31,
        "claude-opus-4-8" => 32,
        "claude-opus-4-7" => 33,
        "claude-opus-4-6" => 34,
        "claude-sonnet-5-5" => 35,
        "claude-sonnet-5" => 36,
        "claude-sonnet-4-6" => 37,
        "claude-haiku-5-5" => 38,
        "claude-fable-5-2" => 39,
        "claude-haiku-4-5" => 40,
        "gpt-6.2-sol" => 50,
        "gpt-6.2-astra" => 51,
        "gpt-6.1-sol" => 52,
        "gpt-6-astra" => 53,
        "gpt-6.1-terra" => 54,
        "gpt-6-sol" => 55,
        "gpt-6-luna" => 56,
        "deepseek-v4-pro" => 60,
        "deepseek-v4.1-flash" => 61,
        "deepseek-v4-flash" => 62,
        "kimi-k3.1-pro" => 65,
        "kimi-k3.1-pro-highspeed" => 66,
        "kimi-k3" => 67,
        "glm-5.3" => 70,
        "glm-5.3-flash" => 71,
        "grok-4.7" => 75,
        "grok-4.6" => 76,
        "grok-4.5" => 77,
        "minimax-m3" => 80,
        "mimo-v2.6-pro" => 81,
        "mimo-v2.6-flash" => 82,
        "swe-2-1" => 84,
        "swe-2" => 85,
        "swe-2-flash" => 86,
        "composer-2.5" => 88,
        "hy3" => 89,
        "gemma-4-31b-it" => 90,
        "tako-auto" => 91,
        "gemini-3.1-flash-image" | "gemini-3-pro-image" => 98,
        _ if base.starts_with("gemini-") => 10,
        _ if base.starts_with("claude-") => 45,
        _ if base.starts_with("gpt-") => 58,
        _ if base.starts_with("deepseek-") => 63,
        _ => 94,
    };
    (family_prio, base.to_string(), eff_rank)
}

pub(super) struct AgyBaseCandidate {
    pub(super) upstream_listed: bool,
    pub(super) base_id: String,
    pub(super) variant_prefix: String,
    pub(super) display_name: String,
    pub(super) effort_levels: Vec<String>,
    pub(super) raw_obj: Map<String, Value>,
}

impl AgyBaseCandidate {
    pub(super) fn is_builtin(&self, pricing: &PricingCache) -> bool {
        if !self.effort_levels.is_empty() {
            return agy_native(&self.base_id, pricing);
        }
        pricing.prices.get(&self.base_id.to_ascii_lowercase())
            .and_then(|info| info.antigravity_native)
            .unwrap_or_else(|| crate::config::OFFLINE_AGY_BUILTINS.contains(&self.base_id.as_str()))
    }
}

pub(super) fn collect_antigravity_base_candidates(body: &Value, pricing: &PricingCache) -> Vec<AgyBaseCandidate> {
    let Some(models) = body.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut all_base_ids = HashSet::new();
    for item in models {
        if let Some(raw_name) = item
            .as_object()
            .and_then(|o| o.get("name"))
            .and_then(Value::as_str)
        {
            let base_id = raw_name.strip_prefix("models/").unwrap_or(raw_name).trim();
            if !base_id.is_empty() {
                all_base_ids.insert(base_id.to_string());
            }
        }
    }

    let mut candidates = Vec::with_capacity(models.len() + 2);
    let mut seen_base = HashSet::new();
    let mut has_flash_image_entry = false;

    for item in models {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let raw_name = obj.get("name").and_then(Value::as_str).unwrap_or("");
        let base_id = raw_name.strip_prefix("models/").unwrap_or(raw_name).trim();
        if base_id.is_empty() {
            continue;
        }
        let lower_base = base_id.to_ascii_lowercase();
        if lower_base == "codex-auto-review"
            || lower_base == "hy4flash-free"
            || lower_base.starts_with("jev-")
            || is_duplicate_alias(base_id, &all_base_ids)
        {
            continue;
        }
        if !agy_allowed(base_id, pricing) {
            continue;
        }
        if lower_base == "gemini-3.1-flash-image" {
            has_flash_image_entry = true;
        }
        if !seen_base.insert(lower_base) {
            continue;
        }

        let levels = antigravity_effort_levels(base_id, pricing, obj.get("supportedEffortLevels"));
        let mut raw_obj = obj.clone();
        if let Some(efforts) = &levels {
            raw_obj.insert("supportedEffortLevels".to_string(), json!(efforts));
            if efforts.is_empty() {
                raw_obj.remove("thinking");
            }
        }
        let effort_levels = levels.unwrap_or_default();
        let display_name = display_base_name(
            base_id,
            pricing.prices.get(&base_id.to_ascii_lowercase()).and_then(|info| info.display_name.as_deref())
                .or_else(|| obj.get("displayName").and_then(Value::as_str)),
        );
        let variant_prefix = crate::config::legacy_agy_alias(base_id).unwrap_or(base_id).to_string();

        candidates.push(AgyBaseCandidate {
            upstream_listed: true,
            base_id: base_id.to_string(),
            variant_prefix,
            display_name,
            effort_levels,
            raw_obj,
        });
    }

    let mut extra_agy_models = pricing.extra_antigravity_models.clone();
    if let Some(presets) = pricing.client_presets.as_ref() {
        for field in ["pinned_models", "featured_models", "recommended_models"] {
            for id in extract_preset_string_list(presets, "desktop", "antigravity", field) {
                let info = pricing.prices.get(&id.to_ascii_lowercase());
                let legacy = pricing.schema_version < 2 && (pricing.prices.is_empty() || info.is_some());
                if legacy || info.is_some_and(|entry| is_media_only_capabilities(&entry.capabilities)) {
                    extra_agy_models.push(id);
                }
            }
        }
    }
    if extra_agy_models.is_empty() && pricing.has_flash_image {
        extra_agy_models.push("gemini-3.1-flash-image".to_string());
    }
    for extra_id in extra_agy_models {
        let lower_extra = extra_id.trim().to_ascii_lowercase();
        if lower_extra.is_empty()
            || (lower_extra == "gemini-3.1-flash-image" && has_flash_image_entry)
            || (pricing.schema_version >= 2 && agy_google_chat(&extra_id, pricing))
        {
            continue;
        }
        if agy_allowed(&extra_id, pricing) && seen_base.insert(lower_extra) {
            let disp = display_base_name(&extra_id, pricing.prices.get(&extra_id.to_ascii_lowercase())
                .and_then(|info| info.display_name.as_deref()));
            let effort_levels = antigravity_effort_levels(&extra_id, pricing, None).unwrap_or_default();
            let raw_val = json!({
                "name": format!("models/{extra_id}"),
                "displayName": disp,
                "supportedGenerationMethods": ["generateContent", "streamGenerateContent"]
            });
            if let Some(raw_obj) = raw_val.as_object() {
                candidates.push(AgyBaseCandidate {
                    upstream_listed: false,
                    base_id: extra_id.clone(),
                    variant_prefix: extra_id,
                    display_name: disp,
                    effort_levels,
                    raw_obj: raw_obj.clone(),
                });
            }
        }
    }

    candidates.sort_by_key(|c| antigravity_model_sort_key(&c.base_id));
    candidates
}

pub(super) fn antigravity_candidate_matches(
    cand: &AgyBaseCandidate,
    allowed: &HashSet<String>,
) -> bool {
    let lower_base = cand.base_id.to_ascii_lowercase();
    let lower_prefix = cand.variant_prefix.to_ascii_lowercase();
    allowed.contains(&lower_base)
        || allowed.contains(&lower_prefix)
        || crate::config::legacy_agy_base(&lower_base).is_some_and(|base| allowed.contains(base))
}

pub(super) fn resolve_antigravity_selected_base_ids(
    candidates: &[AgyBaseCandidate],
    filter: &ClientModelFilter,
) -> HashSet<String> {
    let Some(allowed) = normalized_filter_set(AppId::Antigravity, filter) else {
        return candidates
            .iter()
            .map(|c| c.base_id.to_ascii_lowercase())
            .collect();
    };
    let mut selected: HashSet<String> = candidates
        .iter()
        .filter(|cand| antigravity_candidate_matches(cand, &allowed))
        .map(|c| c.base_id.to_ascii_lowercase())
        .collect();
    if selected.is_empty() && !candidates.is_empty() {
        for cand in candidates.iter().take(3) {
            selected.insert(cand.base_id.to_ascii_lowercase());
        }
    }
    selected
}

pub(super) fn resolve_antigravity_input_token_limit(
    base_id: &str,
    upstream_limit: Option<u64>,
    pricing: &PricingCache,
    user_pref: Option<u64>,
) -> Option<u64> {
    let lower = base_id.to_ascii_lowercase();
    let info = pricing.prices.get(&lower);
    let server_ctx = info
        .filter(|entry| entry.context_window_from_server)
        .and_then(|entry| entry.context_window)
        .filter(|&n| n >= 1_000);
    let upstream_ctx = upstream_limit.filter(|&n| n >= 1_000);
    let base_ctx = server_ctx.or(upstream_ctx)?;
    let physical_cap = info
        .and_then(|entry| entry.max_context_window)
        .filter(|&n| n >= 1_000)
        .or_else(|| Some(base_ctx.max(upstream_ctx.unwrap_or(0))));
    Some(apply_user_max_context_window(
        base_id,
        base_ctx,
        physical_cap,
        user_pref,
    ))
}

pub fn expand_models_catalog(
    body: Value,
    pricing: &PricingCache,
) -> (Value, SyntheticRoutes) {
    expand_models_catalog_with_filter(body, pricing, None)
}

pub fn expand_models_catalog_with_filter(
    body: Value,
    pricing: &PricingCache,
    filter: Option<&ClientModelFilter>,
) -> (Value, SyntheticRoutes) {
    expand_models_catalog_with_context(body, pricing, filter, |_| None)
}

pub fn expand_models_catalog_with_context<F>(
    mut body: Value,
    pricing: &PricingCache,
    filter: Option<&ClientModelFilter>,
    context_pref: F,
) -> (Value, SyntheticRoutes)
where
    F: Fn(&str) -> Option<u64>,
{
    let mut routes = SyntheticRoutes::default();
    if body.get("models").and_then(Value::as_array).is_none() {
        return (body, routes);
    }

    let candidates = collect_antigravity_base_candidates(&body, pricing);
    let selected_set = filter.map(|f| resolve_antigravity_selected_base_ids(&candidates, f));

    struct ExpandedEntry {
        id: String,
        value: Value,
        builtin: bool,
    }

    let mut entries: Vec<ExpandedEntry> = Vec::with_capacity(candidates.len() * 2 + 4);
    let mut seen_ids = HashSet::new();

    for cand in candidates {
        if cand.upstream_listed {
            routes.listed.insert(cand.base_id.clone());
            routes.listed.insert(cand.variant_prefix.clone());
        }
        if pricing.reasoning_levels.contains_key(&cand.base_id) {
            routes.catalog_bound.insert(cand.base_id.clone());
        }
        let keep_candidate = selected_set
            .as_ref()
            .map(|set| set.contains(&cand.base_id.to_ascii_lowercase()))
            .unwrap_or(true);
        let upstream_input_limit = cand
            .raw_obj
            .get("inputTokenLimit")
            .and_then(Value::as_u64)
            .filter(|&n| n > 0);
        let resolved_input_token_limit = resolve_antigravity_input_token_limit(
            &cand.base_id,
            upstream_input_limit,
            pricing,
            context_pref(&cand.base_id),
        );

        let builtin = cand.is_builtin(pricing);
        if !cand.effort_levels.is_empty() {
            for effort in cand.effort_levels {
                let synth_id = format!("{}-{effort}", cand.variant_prefix);
                let route = SyntheticRoute {
                    base_model: cand.base_id.clone(),
                    effort: effort.clone(),
                };
                routes.by_id.insert(synth_id.clone(), route.clone());
                if cand.variant_prefix != cand.base_id {
                    routes.by_id.insert(format!("{}-{effort}", cand.base_id), route);
                }

                if keep_candidate && seen_ids.insert(synth_id.clone()) {
                    let mut variant = cand.raw_obj.clone();
                    variant.insert("name".to_string(), Value::String(format!("models/{synth_id}")));
                    variant.insert(
                        "displayName".to_string(),
                        Value::String(format!("{} ({})", cand.display_name, effort_label(&effort))),
                    );
                    variant.insert("thinking".to_string(), Value::Bool(true));
                    if let Some(limit) = resolved_input_token_limit {
                        variant.insert("inputTokenLimit".to_string(), json!(limit));
                    }
                    entries.push(ExpandedEntry {
                        builtin,
                        id: synth_id,
                        value: Value::Object(variant),
                    });
                }
            }
        } else if keep_candidate && seen_ids.insert(cand.base_id.clone()) {
            let mut next_obj = cand.raw_obj;
            next_obj.insert("displayName".to_string(), Value::String(cand.display_name));
            if let Some(limit) = resolved_input_token_limit {
                next_obj.insert("inputTokenLimit".to_string(), json!(limit));
            }
            entries.push(ExpandedEntry {
                builtin,
                id: cand.base_id,
                value: Value::Object(next_obj),
            });
        }
    }

    let mut builtins = Vec::new();
    let mut customs = Vec::new();
    for entry in entries {
        if entry.builtin {
            builtins.push(entry);
        } else {
            customs.push(entry);
        }
    }

    // Antigravity language_server allocates at most 32 custom placeholder model enums;
    // keep the highest-priority custom models so flagship entries are never silently dropped.
    customs.sort_by_key(|e| antigravity_model_sort_key(&e.id));
    customs.truncate(AGY_MAX_CUSTOM_PLACEHOLDERS);

    let mut kept: Vec<ExpandedEntry> = Vec::with_capacity(builtins.len() + customs.len());
    kept.extend(builtins);
    kept.extend(customs);
    kept.sort_by_key(|e| antigravity_model_sort_key(&e.id));

    let expanded: Vec<Value> = kept.into_iter().map(|e| e.value).collect();

    if let Some(root) = body.as_object_mut() {
        root.insert("models".to_string(), Value::Array(expanded));
    }

    (body, routes)
}

pub fn parse_gemini_action_path(path: &str) -> Option<(String, String)> {
    let rest = path.strip_prefix("/v1beta/models/")?;
    let colon_idx = rest.rfind(':')?;
    let model = rest[..colon_idx].trim();
    let action = rest[colon_idx + 1..].trim();
    if model.is_empty() || action.is_empty() {
        return None;
    }
    Some((model.to_string(), action.to_string()))
}

pub(super) fn parse_gemini_model_info_path(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/v1beta/models/")?.trim();
    let rest = rest.trim_end_matches('/');
    if rest.is_empty() || rest.contains(':') || rest.contains('/') {
        return None;
    }
    Some(rest.to_string())
}

pub(super) fn split_synthetic_model_id(model: &str) -> Option<(&str, &str)> {
    let (base, effort) = model.rsplit_once('-')?;
    (!base.is_empty() && ALLOWED_EFFORTS.contains(&effort))
        .then_some((base, effort))
}

pub fn resolve_synthetic_route(
    model: &str,
    routes: &SyntheticRoutes,
    pricing: &PricingCache,
) -> Option<SyntheticRoute> {
    let (base, effort) = split_synthetic_model_id(model)?;
    if routes.listed.contains(model) || pricing.prices.contains_key(&model.to_ascii_lowercase()) {
        return None;
    }
    let cached = routes.get(model);
    if cached.is_none() && routes.listed.contains(base) {
        return None;
    }
    let target_base = if let Some(hit) = cached {
        hit.base_model.as_str()
    } else if !pricing.prices.contains_key(base) {
        crate::config::legacy_agy_base(base).unwrap_or(base)
    } else {
        base
    };
    if !agy_allowed(target_base, pricing) {
        return None;
    }
    if pricing.schema_version >= 2 && agy_google_chat(target_base, pricing)
        && (cached.is_none() || !routes.listed.contains(target_base))
    {
        return None;
    }
    let declared = pricing.reasoning_levels.contains_key(target_base);
    if pricing.schema_version >= 2 && (!pricing.prices.contains_key(&target_base.to_ascii_lowercase())
        || (!declared && routes.catalog_bound.contains(target_base))) {
        return None;
    }
    if (cached.is_none() || declared) && !antigravity_effort_levels(target_base, pricing, None)?
        .iter().any(|level| level == effort) {
        return None;
    }
    Some(SyntheticRoute {
        base_model: target_base.to_string(),
        effort: effort.to_string(),
    })
}

pub fn inject_thinking_effort(body_bytes: &[u8], effort: &str) -> Vec<u8> {
    let Ok(mut root) = serde_json::from_slice::<Value>(body_bytes) else {
        return body_bytes.to_vec();
    };
    let Some(root_obj) = root.as_object_mut() else {
        return body_bytes.to_vec();
    };

    let gen_cfg = root_obj
        .entry("generationConfig".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !gen_cfg.is_object() {
        *gen_cfg = Value::Object(Map::new());
    }
    let Some(gen_obj) = gen_cfg.as_object_mut() else {
        return body_bytes.to_vec();
    };

    let thinking_cfg = gen_obj
        .entry("thinkingConfig".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !thinking_cfg.is_object() {
        *thinking_cfg = Value::Object(Map::new());
    }
    if let Some(tc_obj) = thinking_cfg.as_object_mut() {
        tc_obj.remove("thinkingBudget");
        tc_obj.remove("thinking_budget");
        tc_obj.remove("thinking_level");
        tc_obj.insert(
            "thinkingLevel".to_string(),
            Value::String(effort.to_ascii_uppercase()),
        );
        if !tc_obj.contains_key("includeThoughts") && !tc_obj.contains_key("include_thoughts") {
            tc_obj.insert("includeThoughts".to_string(), Value::Bool(true));
        }
    }

    serde_json::to_vec(&root).unwrap_or_else(|_| body_bytes.to_vec())
}

