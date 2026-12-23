//! OS system proxy & environment variable inspection, bypass-list matching,
//! TCP dead-port probing, and proxy-aware `reqwest::Client` construction.

use super::sanitize::{redact_proxy_url, sanitize_diagnostic_text};
use super::{EffectiveRoute, ProxyEnvVarEntry, SystemProxySnapshot};
use crate::config::AppPaths;
use super::os_proxy::{read_os_system_proxy_blocking, read_raw_env_proxies_blocking, RawOsProxySettings};
use reqwest::{Client, ClientBuilder, Proxy, Url};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

const TCP_PORT_CHECK_TIMEOUT: Duration = Duration::from_millis(1200);
const SYS_PROXY_CACHE_TTL: Duration = Duration::from_secs(5);

use std::collections::HashMap;

#[derive(Debug, Clone)]
pub(crate) struct ResolvedProxyConfig {
    pub snapshot: SystemProxySnapshot,
    /// Unredacted proxy URL kept strictly in memory for connecting (never serialized or logged).
    pub raw_effective_proxy_url: Option<String>,
    pub signature: String,
}

#[derive(Debug, Clone)]
struct CachedSystemProxy {
    fetched_at: Instant,
    is_test: bool,
    include_user_env: bool,
    port_probed: bool,
    resolved: ResolvedProxyConfig,
}

fn system_proxy_cache() -> &'static RwLock<HashMap<String, CachedSystemProxy>> {
    static CACHE: OnceLock<RwLock<HashMap<String, CachedSystemProxy>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

pub(crate) fn clear_system_proxy_cache() {
    if let Ok(mut guard) = system_proxy_cache().write() {
        guard.clear();
    }
}


pub fn extract_proxy_host_port(raw: &str) -> Option<(String, u16)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    let parsed = Url::parse(&with_scheme).ok()?;
    let host = parsed.host_str()?.trim_matches(['[', ']']).to_string();
    if host.is_empty() {
        return None;
    }
    let port = parsed.port_or_known_default().or_else(|| {
        match parsed.scheme().to_ascii_lowercase().as_str() {
            "socks" | "socks4" | "socks4a" | "socks5" | "socks5h" => Some(1080),
            _ => Some(80),
        }
    })?;
    Some((host, port))
}

/// Check if a target hostname matches a proxy bypass / NO_PROXY list.
pub fn host_matches_bypass_list(host: &str, rules: &[String]) -> bool {
    let host_lower = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host_lower.is_empty() {
        return false;
    }
    for raw_rule in rules {
        let rule = raw_rule.trim().to_ascii_lowercase();
        if rule.is_empty() {
            continue;
        }
        if rule == "*" {
            return true;
        }
        if rule == "<local>" {
            if !host_lower.contains('.') || host_lower == "localhost" {
                return true;
            }
            continue;
        }
        let rule_host = rule.split(':').next().unwrap_or(&rule);
        if let Some(suffix) = rule_host.strip_prefix("*.") {
            if host_lower == suffix || host_lower.ends_with(&format!(".{suffix}")) {
                return true;
            }
        } else if let Some(suffix) = rule_host.strip_prefix('.') {
            if host_lower == suffix || host_lower.ends_with(&format!(".{suffix}")) {
                return true;
            }
        } else if host_lower == rule_host || host_lower.ends_with(&format!(".{rule_host}")) {
            return true;
        }
    }
    false
}

pub async fn probe_tcp_endpoint(host: &str, port: u16, timeout: Duration) -> Result<u64, String> {
    let start = Instant::now();
    match tokio::time::timeout(timeout, TcpStream::connect((host, port))).await {
        Ok(Ok(_)) => Ok(start.elapsed().as_millis() as u64),
        Ok(Err(err)) => Err(err.to_string()),
        Err(_) => Err("TCP 连接超时".to_string()),
    }
}

/// Inspect current OS system proxy + env vars + TCP liveness check for `target_url`.
pub async fn inspect_system_proxy(paths: &AppPaths, target_url: &str) -> SystemProxySnapshot {
    resolve_proxy_config(paths, target_url, false, true, true)
        .await
        .snapshot
}

pub(crate) async fn resolve_proxy_config(
    paths: &AppPaths,
    target_url: &str,
    use_cache: bool,
    probe_port: bool,
    include_user_env: bool,
) -> ResolvedProxyConfig {
    let target_key = Url::parse(target_url)
        .ok()
        .map(|u| format!("{}://{}", u.scheme(), u.host_str().unwrap_or("")))
        .unwrap_or_else(|| target_url.to_string());

    if use_cache {
        if let Ok(guard) = system_proxy_cache().read() {
            if let Some(cached) = guard.get(&target_key) {
                let port_ok = !probe_port || cached.port_probed;
                let user_env_ok = !include_user_env || cached.include_user_env;
                if cached.is_test == paths.is_test
                    && port_ok
                    && user_env_ok
                    && cached.fetched_at.elapsed() < SYS_PROXY_CACHE_TTL
                {
                    return cached.resolved.clone();
                }
            }
        }
    }

    // Offload blocking OS/subprocess reads (`scutil`, `launchctl`, `winreg`) off Tokio async workers.
    let is_test = paths.is_test;
    let (os_proxy, raw_env) = tokio::task::spawn_blocking(move || {
        (
            read_os_system_proxy_blocking(is_test),
            read_raw_env_proxies_blocking(is_test, include_user_env),
        )
    })
    .await
    .unwrap_or_else(|_| (RawOsProxySettings::default(), Vec::new()));

    let parsed_target = Url::parse(target_url).ok();
    let target_scheme = parsed_target
        .as_ref()
        .map(|u| u.scheme().to_ascii_lowercase())
        .unwrap_or_else(|| "https".to_string());
    let target_host = parsed_target
        .as_ref()
        .and_then(|u| u.host_str())
        .unwrap_or("")
        .to_string();

    let mut env_no_proxy: Vec<String> = Vec::new();
    let mut env_proxies: Vec<ProxyEnvVarEntry> = Vec::new();
    let mut env_http: Option<String> = None;
    let mut env_https: Option<String> = None;
    let mut env_all: Option<String> = None;

    for (name, val, source) in &raw_env {
        let upper = name.to_ascii_uppercase();
        if upper == "NO_PROXY" {
            for item in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                env_no_proxy.push(item.to_string());
            }
            env_proxies.push(ProxyEnvVarEntry {
                name: name.clone(),
                value: sanitize_diagnostic_text(val),
                source: (*source).to_string(),
            });
            continue;
        }
        match upper.as_str() {
            "HTTPS_PROXY" => env_https = Some(val.clone()),
            "HTTP_PROXY" => env_http = Some(val.clone()),
            "ALL_PROXY" => env_all = Some(val.clone()),
            _ => {}
        }
        env_proxies.push(ProxyEnvVarEntry {
            name: name.clone(),
            value: redact_proxy_url(val),
            source: (*source).to_string(),
        });
    }

    let env_bypassed = host_matches_bypass_list(&target_host, &env_no_proxy);
    let os_bypassed = host_matches_bypass_list(&target_host, &os_proxy.bypass_list);
    let env_candidate = if target_scheme == "https" {
        env_https.or_else(|| env_all.clone())
    } else {
        env_http.or(env_all)
    };

    let (raw_effective_proxy_url, effective_proxy_source, target_bypassed_by_rule) =
        if let Some(url) = env_candidate {
            (Some(url), "env".to_string(), env_bypassed)
        } else if target_scheme == "https" && os_proxy.https_proxy.is_some() {
            (os_proxy.https_proxy.clone(), "os_https".to_string(), os_bypassed)
        } else if os_proxy.http_proxy.is_some() {
            (os_proxy.http_proxy.clone(), "os_http".to_string(), os_bypassed)
        } else if os_proxy.socks_proxy.is_some() {
            (os_proxy.socks_proxy.clone(), "os_socks".to_string(), os_bypassed)
        } else if os_proxy.pac_url.is_some() {
            (None, "pac".to_string(), os_bypassed)
        } else {
            (None, "none".to_string(), false)
        };

    let proxy_host_port_pair = raw_effective_proxy_url
        .as_deref()
        .and_then(extract_proxy_host_port);
    let proxy_host_port = proxy_host_port_pair
        .as_ref()
        .map(|(h, p)| format!("{h}:{p}"));

    let (port_reachable, port_check_ms) = if probe_port {
        match proxy_host_port_pair {
            Some((ref host, port)) => {
                match probe_tcp_endpoint(host, port, TCP_PORT_CHECK_TIMEOUT).await {
                    Ok(ms) => (Some(true), Some(ms)),
                    Err(_) => (Some(false), None),
                }
            }
            None => (None, None),
        }
    } else {
        (None, None)
    };

    let is_dead_port = proxy_host_port.is_some() && port_reachable == Some(false);
    let enabled = os_proxy.enabled || raw_effective_proxy_url.is_some();

    let snapshot = SystemProxySnapshot {
        enabled,
        http_proxy: os_proxy.http_proxy.as_deref().map(redact_proxy_url),
        https_proxy: os_proxy.https_proxy.as_deref().map(redact_proxy_url),
        socks_proxy: os_proxy.socks_proxy.as_deref().map(redact_proxy_url),
        pac_url: os_proxy.pac_url.as_deref().map(redact_proxy_url),
        bypass_list: os_proxy
            .bypass_list
            .iter()
            .map(|s| sanitize_diagnostic_text(s))
            .collect(),
        env_proxies,
        effective_proxy_url: raw_effective_proxy_url.as_deref().map(redact_proxy_url),
        effective_proxy_source,
        target_bypassed_by_rule,
        proxy_host_port,
        port_reachable,
        port_check_ms,
        is_dead_port,
    };

    let signature = format!(
        "{}|{}|{}|{}|{}",
        target_key,
        snapshot.effective_proxy_source,
        snapshot.effective_proxy_url.as_deref().unwrap_or(""),
        snapshot.target_bypassed_by_rule,
        snapshot.is_dead_port
    );

    let resolved = ResolvedProxyConfig {
        snapshot,
        raw_effective_proxy_url,
        signature,
    };

    if use_cache {
        if let Ok(mut guard) = system_proxy_cache().write() {
            if guard.len() > 32 {
                guard.clear();
            }
            guard.insert(
                target_key,
                CachedSystemProxy {
                    fetched_at: Instant::now(),
                    is_test,
                    include_user_env,
                    port_probed: probe_port,
                    resolved: resolved.clone(),
                },
            );
        }
    }

    resolved
}

/// Build a reqwest client configured for a specific `EffectiveRoute` and target host's proxy config.
pub fn build_client_for_route(
    builder: ClientBuilder,
    route: EffectiveRoute,
    raw_proxy_url: Option<&str>,
    target_bypassed_by_rule: bool,
    is_test: bool,
) -> Result<Client, String> {
    match route {
        EffectiveRoute::Direct => builder
            .no_proxy()
            .build()
            .map_err(|e| format!("初始化直连 HTTP 客户端失败: {e}")),
        EffectiveRoute::System => {
            if is_test {
                return builder
                    .build()
                    .map_err(|e| format!("初始化代理 HTTP 客户端失败: {e}"));
            }
            if target_bypassed_by_rule {
                return builder
                    .no_proxy()
                    .build()
                    .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"));
            }
            if let Some(proxy_url) = raw_proxy_url.filter(|s| !s.trim().is_empty()) {
                let normalized = if proxy_url.contains("://") {
                    proxy_url.to_string()
                } else {
                    format!("http://{proxy_url}")
                };
                if let Ok(proxy) = Proxy::all(&normalized) {
                    return builder
                        .no_proxy()
                        .proxy(proxy)
                        .build()
                        .map_err(|e| format!("初始化系统代理 HTTP 客户端失败: {e}"));
                }
            }
            builder
                .build()
                .map_err(|e| format!("初始化系统代理 HTTP 客户端失败: {e}"))
        }
    }
}

/// Return the live system-proxy signature + optional explicit proxy URL for a target base URL.
/// Hot-path safe: runs OS lookup in `spawn_blocking`, skips `launchctl` fanout and skips TCP probe.
pub async fn current_system_proxy_signature(
    paths: &AppPaths,
    base_url: &str,
) -> (String, Option<String>, bool, bool) {
    let target = format!("{}/api/status", base_url.trim().trim_end_matches('/'));
    let cfg = resolve_proxy_config(paths, &target, true, false, false).await;
    (
        cfg.signature,
        cfg.raw_effective_proxy_url,
        cfg.snapshot.target_bypassed_by_rule,
        cfg.snapshot.is_dead_port,
    )
}
