//! Smart `Auto` route resolution, singleflight probe caching, failure fallback,
//! and proxy-aware `reqwest::Client` helpers shared across Tako Switch.

use super::proxy_inspect::{
    build_client_for_route, clear_system_proxy_cache, current_system_proxy_signature,
    resolve_proxy_config,
};
use super::{EffectiveRoute, NetworkRuntimeStatus};
use crate::config::{read_switch_state, AppPaths, ProxyMode, SwitchState};
use reqwest::{Client, ClientBuilder};
use std::collections::HashMap;
use std::future::Future;
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::Mutex as AsyncMutex;

const AUTO_PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const AUTO_CACHE_HEALTHY_TTL: Duration = Duration::from_secs(90);
const AUTO_CACHE_FALLBACK_TTL: Duration = Duration::from_secs(30);
const AUTO_CACHE_RETRY_TTL: Duration = Duration::from_secs(15);
/// Small latency tie-breaker (ms) favoring direct when both routes are healthy & fast.
const AUTO_DIRECT_TIEBREAK_MS: u64 = 50;

#[derive(Debug, Clone)]
pub(crate) struct AutoRouteDecision {
    pub chosen: EffectiveRoute,
    pub decided_at: Instant,
    pub ttl: Duration,
    pub proxy_signature: String,
    pub direct_ms: Option<u64>,
    pub system_ms: Option<u64>,
}

fn auto_route_cache() -> &'static RwLock<HashMap<String, AutoRouteDecision>> {
    static CACHE: OnceLock<RwLock<HashMap<String, AutoRouteDecision>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn auto_probe_lock() -> &'static AsyncMutex<()> {
    static LOCK: OnceLock<AsyncMutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| AsyncMutex::new(()))
}

pub fn invalidate_auto_route_cache() {
    if let Ok(mut guard) = auto_route_cache().write() {
        guard.clear();
    }
    clear_system_proxy_cache();
}

pub(crate) fn normalize_base_key(base_url: &str) -> String {
    base_url.trim().trim_end_matches('/').to_string()
}

pub(crate) fn store_auto_decision(key: &str, decision: AutoRouteDecision) {
    if let Ok(mut guard) = auto_route_cache().write() {
        guard.insert(key.to_string(), decision);
    }
}

/// Synchronous fast lookup of cached effective route (zero network I/O).
pub fn cached_effective_route(base_url: &str, mode: ProxyMode) -> EffectiveRoute {
    match mode {
        ProxyMode::Direct => EffectiveRoute::Direct,
        ProxyMode::System => EffectiveRoute::System,
        ProxyMode::Auto => {
            let key = normalize_base_key(base_url);
            if let Ok(guard) = auto_route_cache().read() {
                if let Some(entry) = guard.get(&key) {
                    if entry.decided_at.elapsed() < entry.ttl {
                        return entry.chosen;
                    }
                }
            }
            EffectiveRoute::Direct
        }
    }
}

/// Synchronous helper returning `bypass_system_proxy` for non-async callers.
pub fn effective_bypass_for_state(state: &SwitchState) -> bool {
    cached_effective_route(&state.normalized_base_url(), state.proxy_mode).bypass_system_proxy()
}

/// Sync helper that builds an HTTP client obeying `SwitchState.proxy_mode`
/// (in `Direct` or cached `Auto -> Direct`, always sets `.no_proxy()` so dead system proxies cannot break callers).
pub fn build_http_client_for_state_sync(
    builder: ClientBuilder,
    state: &SwitchState,
) -> Result<Client, String> {
    let bypass = effective_bypass_for_state(state);
    crate::config::apply_proxy_policy(builder, bypass)
        .build()
        .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))
}

/// Client pair used for downloads: a primary client on the chosen route and, in `Auto`
/// mode when a live system proxy is available and does not bypass the target host, a
/// system-proxy fallback client.
///
/// Download origins such as `downloads.claude.ai` or `github.com` do not expose the
/// Tako `/api/status` probe endpoint, so the auto probe observes non-2xx (or connect
/// failure) on both routes and falls back to `Direct`. That must not permanently lock
/// the download to `.no_proxy()`: when direct transfer fails, callers retry the same
/// candidate URL once through `system_fallback`.
#[derive(Debug, Clone)]
pub struct DownloadRouteClients {
    pub primary: Client,
    pub system_fallback: Option<Client>,
}

impl DownloadRouteClients {
    pub fn direct_only(client: Client) -> Self {
        Self {
            primary: client,
            system_fallback: None,
        }
    }
}

/// Build route-aware download clients for `target_url`'s own origin.
pub async fn build_route_aware_download_clients(
    paths: &AppPaths,
    builder: impl Fn() -> ClientBuilder,
    target_url: &str,
) -> Result<DownloadRouteClients, String> {
    let state = read_switch_state(paths);
    let base_for_route = extract_origin(target_url).unwrap_or_else(|| state.normalized_base_url());
    let route = resolve_effective_route(paths, &base_for_route, state.proxy_mode).await;

    match route {
        EffectiveRoute::Direct => {
            let primary =
                build_client_for_route(builder(), EffectiveRoute::Direct, None, false, paths.is_test)?;
            let system_fallback = if state.proxy_mode == ProxyMode::Auto {
                let probe_target = format!("{}/api/status", base_for_route.trim_end_matches('/'));
                let proxy_cfg =
                    resolve_proxy_config(paths, &probe_target, true, !paths.is_test, false).await;
                let proxy_viable = proxy_cfg
                    .raw_effective_proxy_url
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
                    && !proxy_cfg.snapshot.target_bypassed_by_rule
                    && !proxy_cfg.snapshot.is_dead_port;
                if proxy_viable {
                    build_client_for_route(
                        builder(),
                        EffectiveRoute::System,
                        proxy_cfg.raw_effective_proxy_url.as_deref(),
                        proxy_cfg.snapshot.target_bypassed_by_rule,
                        paths.is_test,
                    )
                    .ok()
                } else {
                    None
                }
            } else {
                None
            };
            Ok(DownloadRouteClients {
                primary,
                system_fallback,
            })
        }
        EffectiveRoute::System => {
            let (_, raw_proxy, bypassed, _) =
                current_system_proxy_signature(paths, &base_for_route).await;
            let primary = build_client_for_route(
                builder(),
                EffectiveRoute::System,
                raw_proxy.as_deref(),
                bypassed,
                paths.is_test,
            )?;
            Ok(DownloadRouteClients {
                primary,
                system_fallback: None,
            })
        }
    }
}

/// Async helper that builds a fresh proxy-aware client for `target_url` obeying `SwitchState.proxy_mode`
/// and automatically skipping dead system proxy ports in `Auto`/`Direct` modes.
pub async fn build_http_client_for_paths(
    paths: &AppPaths,
    builder: ClientBuilder,
    target_url: &str,
) -> Result<Client, String> {
    let state = read_switch_state(paths);
    let base_for_route = extract_origin(target_url).unwrap_or_else(|| state.normalized_base_url());
    let route = resolve_effective_route(paths, &base_for_route, state.proxy_mode).await;
    match route {
        EffectiveRoute::Direct => build_client_for_route(builder, route, None, false, paths.is_test),
        EffectiveRoute::System => {
            let (_, raw_proxy, bypassed, _) =
                current_system_proxy_signature(paths, &base_for_route).await;
            build_client_for_route(builder, route, raw_proxy.as_deref(), bypassed, paths.is_test)
        }
    }
}

fn extract_origin(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    let port = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
    Some(format!("{}://{host}{port}", parsed.scheme()))
}

/// Async resolver for `ProxyMode` (`Auto` probes direct vs system proxy and caches winner).
pub async fn resolve_effective_route(
    paths: &AppPaths,
    base_url: &str,
    mode: ProxyMode,
) -> EffectiveRoute {
    match mode {
        ProxyMode::Direct => EffectiveRoute::Direct,
        ProxyMode::System => EffectiveRoute::System,
        ProxyMode::Auto => {
            if paths.is_test {
                return cached_effective_route(base_url, mode);
            }
            resolve_auto_route_inner(paths, base_url).await
        }
    }
}

pub async fn resolve_bypass_for_state(paths: &AppPaths, state: &SwitchState) -> bool {
    resolve_effective_route(paths, &state.normalized_base_url(), state.proxy_mode)
        .await
        .bypass_system_proxy()
}

async fn resolve_auto_route_inner(paths: &AppPaths, base_url: &str) -> EffectiveRoute {
    let key = normalize_base_key(base_url);
    let target_url = format!("{key}/api/status");
    let proxy_cfg = resolve_proxy_config(paths, &target_url, true, true, false).await;

    if proxy_cfg.raw_effective_proxy_url.is_none()
        || proxy_cfg.snapshot.target_bypassed_by_rule
        || proxy_cfg.snapshot.is_dead_port
    {
        store_auto_decision(
            &key,
            AutoRouteDecision {
                chosen: EffectiveRoute::Direct,
                decided_at: Instant::now(),
                ttl: AUTO_CACHE_HEALTHY_TTL,
                proxy_signature: proxy_cfg.signature,
                direct_ms: None,
                system_ms: None,
            },
        );
        return EffectiveRoute::Direct;
    }

    if let Ok(guard) = auto_route_cache().read() {
        if let Some(entry) = guard.get(&key) {
            if entry.proxy_signature == proxy_cfg.signature
                && entry.decided_at.elapsed() < entry.ttl
            {
                return entry.chosen;
            }
        }
    }

    let _lock = auto_probe_lock().lock().await;
    if let Ok(guard) = auto_route_cache().read() {
        if let Some(entry) = guard.get(&key) {
            if entry.proxy_signature == proxy_cfg.signature
                && entry.decided_at.elapsed() < entry.ttl
            {
                return entry.chosen;
            }
        }
    }

    let (chosen, d_ms, s_ms) = probe_and_decide_auto_route(
        &target_url,
        proxy_cfg.raw_effective_proxy_url.as_deref(),
        proxy_cfg.snapshot.target_bypassed_by_rule,
        paths.is_test,
        AUTO_PROBE_TIMEOUT,
    )
    .await;

    store_auto_decision(
        &key,
        AutoRouteDecision {
            chosen,
            decided_at: Instant::now(),
            ttl: if d_ms.is_some() || s_ms.is_some() {
                AUTO_CACHE_HEALTHY_TTL
            } else {
                AUTO_CACHE_RETRY_TTL
            },
            proxy_signature: proxy_cfg.signature,
            direct_ms: d_ms,
            system_ms: s_ms,
        },
    );
    chosen
}

/// Core testable auto-route race between Direct and SystemProxy.
pub async fn probe_and_decide_auto_route(
    target_url: &str,
    raw_proxy_url: Option<&str>,
    target_bypassed_by_rule: bool,
    is_test: bool,
    timeout: Duration,
) -> (EffectiveRoute, Option<u64>, Option<u64>) {
    let direct_client = build_client_for_route(
        Client::builder()
            .connect_timeout(timeout)
            .timeout(timeout)
            .user_agent(concat!("TakoSwitch/", env!("CARGO_PKG_VERSION"))),
        EffectiveRoute::Direct,
        None,
        false,
        is_test,
    );
    let system_client = build_client_for_route(
        Client::builder()
            .connect_timeout(timeout)
            .timeout(timeout)
            .user_agent(concat!("TakoSwitch/", env!("CARGO_PKG_VERSION"))),
        EffectiveRoute::System,
        raw_proxy_url,
        target_bypassed_by_rule,
        is_test,
    );

    let (direct_ms, system_ms) = tokio::join!(
        quick_http_probe(direct_client, target_url),
        quick_http_probe(system_client, target_url),
    );
    (pick_auto_route_from_latencies(direct_ms, system_ms), direct_ms, system_ms)
}

pub fn pick_auto_route_from_latencies(
    direct_ok_ms: Option<u64>,
    system_ok_ms: Option<u64>,
) -> EffectiveRoute {
    match (direct_ok_ms, system_ok_ms) {
        (Some(d), Some(s)) => {
            if s + AUTO_DIRECT_TIEBREAK_MS < d {
                EffectiveRoute::System
            } else {
                EffectiveRoute::Direct
            }
        }
        (Some(_), None) => EffectiveRoute::Direct,
        (None, Some(_)) => EffectiveRoute::System,
        (None, None) => EffectiveRoute::Direct,
    }
}

async fn quick_http_probe(client: Result<Client, String>, url: &str) -> Option<u64> {
    let client = client.ok()?;
    let start = Instant::now();
    let resp = client.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let _ = resp.bytes().await;
    Some(start.elapsed().as_millis() as u64)
}

/// Record a transport failure on `failed` route in `Auto` mode and smoothly flip to
/// the alternative route when viable.
pub async fn note_route_failure_and_fallback(
    paths: &AppPaths,
    base_url: &str,
    mode: ProxyMode,
    failed: EffectiveRoute,
) -> Option<EffectiveRoute> {
    if mode != ProxyMode::Auto {
        return None;
    }
    let key = normalize_base_key(base_url);
    let target_url = format!("{key}/api/status");
    let proxy_cfg = resolve_proxy_config(paths, &target_url, false, !paths.is_test, false).await;
    let alt = failed.other();
    let alt_viable = match alt {
        EffectiveRoute::Direct => true,
        EffectiveRoute::System => {
            proxy_cfg.raw_effective_proxy_url.is_some()
                && !proxy_cfg.snapshot.target_bypassed_by_rule
                && !proxy_cfg.snapshot.is_dead_port
        }
    };
    if !alt_viable {
        return None;
    }
    store_auto_decision(
        &key,
        AutoRouteDecision {
            chosen: alt,
            decided_at: Instant::now(),
            ttl: AUTO_CACHE_FALLBACK_TTL,
            proxy_signature: proxy_cfg.signature,
            direct_ms: None,
            system_ms: None,
        },
    );
    Some(alt)
}

/// Strict pre-connect failure check for non-idempotent billing POST requests:
/// ONLY retries when the TCP/TLS/proxy connection itself could not be established
/// (never retries after a POST body may have reached the upstream server).
pub fn is_connect_retryable_error(err: &reqwest::Error) -> bool {
    err.is_connect()
}

/// Broader transport retry check safe for idempotent GET/HEAD/status/catalog/balance calls.
pub fn is_idempotent_transport_retryable_error(err: &reqwest::Error) -> bool {
    err.is_connect() || err.is_timeout()
}

/// Execute an idempotent async HTTP operation with automatic single-retry fallback
/// to the alternative route when `ProxyMode::Auto` hits a transport failure.
pub async fn execute_with_auto_fallback<T, F, Fut>(
    paths: &AppPaths,
    base_url: &str,
    mode: ProxyMode,
    mut op: F,
) -> Result<T, reqwest::Error>
where
    F: FnMut(EffectiveRoute) -> Fut,
    Fut: Future<Output = Result<T, reqwest::Error>>,
{
    let primary = resolve_effective_route(paths, base_url, mode).await;
    match op(primary).await {
        Ok(val) => Ok(val),
        Err(err) => {
            if mode == ProxyMode::Auto && is_idempotent_transport_retryable_error(&err) {
                if let Some(alt) =
                    note_route_failure_and_fallback(paths, base_url, mode, primary).await
                {
                    if let Ok(val) = op(alt).await {
                        return Ok(val);
                    }
                }
            }
            Err(err)
        }
    }
}

/// Lightweight runtime status snapshot for UI display (does not run HTTP probes).
pub async fn get_network_runtime_status(paths: &AppPaths) -> NetworkRuntimeStatus {
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    let key = normalize_base_key(&base_url);
    let target_url = format!("{key}/api/status");
    let proxy_cfg = resolve_proxy_config(paths, &target_url, true, !paths.is_test, false).await;

    let (active_route, auto_decided, last_direct_ms, last_system_ms) = match state.proxy_mode {
        ProxyMode::Direct => (EffectiveRoute::Direct, false, None, None),
        ProxyMode::System => (EffectiveRoute::System, false, None, None),
        ProxyMode::Auto => {
            let cached = auto_route_cache()
                .read()
                .ok()
                .and_then(|g| g.get(&key).cloned())
                .filter(|e| e.decided_at.elapsed() < e.ttl);
            match cached {
                Some(entry) => (entry.chosen, true, entry.direct_ms, entry.system_ms),
                None => (EffectiveRoute::Direct, false, None, None),
            }
        }
    };

    NetworkRuntimeStatus {
        proxy_mode: state.proxy_mode,
        active_route,
        auto_decided,
        last_direct_ms,
        last_system_ms,
        system_proxy_enabled: proxy_cfg.snapshot.enabled,
        proxy_host_port: proxy_cfg.snapshot.proxy_host_port,
        is_dead_port: proxy_cfg.snapshot.is_dead_port,
    }
}
