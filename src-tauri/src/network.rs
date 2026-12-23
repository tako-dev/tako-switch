//! Network diagnostics, OS/env proxy inspection, and three-state (`auto`/`direct`/`system`)
//! smart route selection for Tako Switch and its built-in local gateway.

use crate::config::{read_switch_state, AppPaths, ProxyMode, SwitchState};
use reqwest::{Client, ClientBuilder, Proxy, Url};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::SocketAddr;
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::{lookup_host, TcpStream};
use tokio::sync::Mutex as AsyncMutex;

pub const SHIROHA_BYPASS_DOMAIN_RULE: &str = "*.shiroha.tech";
const TCP_PORT_CHECK_TIMEOUT: Duration = Duration::from_millis(1200);
const DIAG_STAGE_TIMEOUT: Duration = Duration::from_secs(4);
const DIAG_HTTP_TIMEOUT: Duration = Duration::from_secs(8);
const AUTO_PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const AUTO_CACHE_HEALTHY_TTL: Duration = Duration::from_secs(90);
const AUTO_CACHE_FALLBACK_TTL: Duration = Duration::from_secs(30);
const AUTO_CACHE_RETRY_TTL: Duration = Duration::from_secs(15);
const SYS_PROXY_CACHE_TTL: Duration = Duration::from_secs(5);
/// Small latency tie-breaker (ms) favoring direct when both routes are healthy & fast.
const AUTO_DIRECT_TIEBREAK_MS: u64 = 50;
/// Latency thresholds for deciding that system proxy is noticeably slower than direct.
const PROXY_SLOWER_ABS_MS: u64 = 350;
const PROXY_SLOWER_MIN_MS: u64 = 500;
const DIRECT_FAST_CEIL_MS: u64 = 1200;
const PROXY_SLOW_FLOOR_MS: u64 = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EffectiveRoute {
    Direct,
    System,
}

impl EffectiveRoute {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::System => "system",
        }
    }

    pub fn bypass_system_proxy(self) -> bool {
        matches!(self, Self::Direct)
    }

    pub fn other(self) -> Self {
        match self {
            Self::Direct => Self::System,
            Self::System => Self::Direct,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyEnvVarEntry {
    pub name: String,
    pub value: String,
    pub source: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemProxySnapshot {
    pub enabled: bool,
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub socks_proxy: Option<String>,
    pub pac_url: Option<String>,
    pub bypass_list: Vec<String>,
    pub env_proxies: Vec<ProxyEnvVarEntry>,
    pub effective_proxy_url: Option<String>,
    pub effective_proxy_source: String,
    pub target_bypassed_by_rule: bool,
    pub proxy_host_port: Option<String>,
    pub port_reachable: Option<bool>,
    pub port_check_ms: Option<u64>,
    pub is_dead_port: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeErrorCategory {
    Ok,
    NoProxyConfigured,
    DeadProxyPort,
    ProxyError,
    DnsError,
    Timeout,
    TlsError,
    ConnectError,
    HttpError,
    Unknown,
}

impl ProbeErrorCategory {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Ok => "正常",
            Self::NoProxyConfigured => "未配置代理",
            Self::DeadProxyPort => "代理端口未监听",
            Self::ProxyError => "代理连接异常",
            Self::DnsError => "DNS 解析失败",
            Self::Timeout => "连接超时",
            Self::TlsError => "TLS 握手失败",
            Self::ConnectError => "网络连接失败",
            Self::HttpError => "服务端返回异常",
            Self::Unknown => "未知错误",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteProbeResult {
    pub route: String,
    pub configured: bool,
    pub ok: bool,
    pub http_status: Option<u16>,
    pub dns_ms: Option<u64>,
    pub tcp_ms: Option<u64>,
    pub ttfb_ms: Option<u64>,
    pub total_ms: Option<u64>,
    pub error_category: ProbeErrorCategory,
    pub error_detail: Option<String>,
    pub proxy_endpoint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticActionKind {
    SetProxyMode,
    CopyBypassRule,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticAction {
    pub id: String,
    pub label: String,
    pub kind: DiagnosticActionKind,
    pub primary: bool,
    pub target_mode: Option<ProxyMode>,
    pub copy_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosisVerdict {
    pub code: String,
    pub severity: String,
    pub headline: String,
    pub detail: String,
    pub recommended_mode: Option<ProxyMode>,
    pub bypass_rule_domain: Option<String>,
    pub actions: Vec<DiagnosticAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDiagnosticsReport {
    pub checked_at: String,
    pub target_url: String,
    pub current_mode: ProxyMode,
    pub active_route: EffectiveRoute,
    pub system_proxy: SystemProxySnapshot,
    pub direct: RouteProbeResult,
    pub system_proxy_probe: RouteProbeResult,
    pub verdict: DiagnosisVerdict,
    pub sanitized_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkRuntimeStatus {
    pub proxy_mode: ProxyMode,
    pub active_route: EffectiveRoute,
    pub auto_decided: bool,
    pub last_direct_ms: Option<u64>,
    pub last_system_ms: Option<u64>,
    pub system_proxy_enabled: bool,
    pub proxy_host_port: Option<String>,
    pub is_dead_port: bool,
}

/// Raw OS system proxy settings (before redaction/liveness check).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawOsProxySettings {
    pub enabled: bool,
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub socks_proxy: Option<String>,
    pub pac_url: Option<String>,
    pub bypass_list: Vec<String>,
}

#[derive(Debug, Clone)]
struct ResolvedProxyConfig {
    snapshot: SystemProxySnapshot,
    /// Unredacted proxy URL kept strictly in memory for connecting (never serialized or logged).
    raw_effective_proxy_url: Option<String>,
    signature: String,
}

#[derive(Debug, Clone)]
struct CachedSystemProxy {
    fetched_at: Instant,
    target_key: String,
    is_test: bool,
    resolved: ResolvedProxyConfig,
}

#[derive(Debug, Clone)]
struct AutoRouteDecision {
    chosen: EffectiveRoute,
    decided_at: Instant,
    ttl: Duration,
    proxy_signature: String,
    direct_ms: Option<u64>,
    system_ms: Option<u64>,
}

fn auto_route_cache() -> &'static RwLock<HashMap<String, AutoRouteDecision>> {
    static CACHE: OnceLock<RwLock<HashMap<String, AutoRouteDecision>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn auto_probe_lock() -> &'static AsyncMutex<()> {
    static LOCK: OnceLock<AsyncMutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| AsyncMutex::new(()))
}

fn system_proxy_cache() -> &'static RwLock<Option<CachedSystemProxy>> {
    static CACHE: OnceLock<RwLock<Option<CachedSystemProxy>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

pub fn invalidate_auto_route_cache() {
    if let Ok(mut guard) = auto_route_cache().write() {
        guard.clear();
    }
    if let Ok(mut guard) = system_proxy_cache().write() {
        *guard = None;
    }
}

/// Parse `scutil --proxy` output on macOS into structured proxy settings.
pub fn parse_macos_scutil_proxy(output: &str) -> RawOsProxySettings {
    let mut http_enable = false;
    let mut http_host: Option<String> = None;
    let mut http_port: Option<u16> = None;
    let mut https_enable = false;
    let mut https_host: Option<String> = None;
    let mut https_port: Option<u16> = None;
    let mut socks_enable = false;
    let mut socks_host: Option<String> = None;
    let mut socks_port: Option<u16> = None;
    let mut pac_enable = false;
    let mut pac_url: Option<String> = None;
    let mut bypass_list: Vec<String> = Vec::new();
    let mut in_exceptions = false;

    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if in_exceptions {
            if line == "}" {
                in_exceptions = false;
                continue;
            }
            if let Some((_, val)) = line.split_once(':') {
                let entry = val.trim();
                if !entry.is_empty() {
                    bypass_list.push(entry.to_string());
                }
            }
            continue;
        }
        if line.starts_with("ExceptionsList") && line.contains('{') {
            in_exceptions = true;
            continue;
        }
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "HTTPEnable" => http_enable = val == "1",
            "HTTPProxy" if !val.is_empty() => http_host = Some(val.to_string()),
            "HTTPPort" => http_port = val.parse::<u16>().ok().filter(|p| *p > 0),
            "HTTPSEnable" => https_enable = val == "1",
            "HTTPSProxy" if !val.is_empty() => https_host = Some(val.to_string()),
            "HTTPSPort" => https_port = val.parse::<u16>().ok().filter(|p| *p > 0),
            "SOCKSEnable" => socks_enable = val == "1",
            "SOCKSProxy" if !val.is_empty() => socks_host = Some(val.to_string()),
            "SOCKSPort" => socks_port = val.parse::<u16>().ok().filter(|p| *p > 0),
            "ProxyAutoConfigEnable" => pac_enable = val == "1",
            "ProxyAutoConfigURLString" if !val.is_empty() => pac_url = Some(val.to_string()),
            _ => {}
        }
    }

    let format_host_port = |scheme: &str, host: Option<String>, port: Option<u16>| -> Option<String> {
        let h = host?;
        if h.contains("://") {
            return Some(h);
        }
        let h_fmt = if h.contains(':') && !h.starts_with('[') {
            format!("[{h}]")
        } else {
            h
        };
        match port {
            Some(p) => Some(format!("{scheme}://{h_fmt}:{p}")),
            None => Some(format!("{scheme}://{h_fmt}")),
        }
    };

    let http_proxy = if http_enable {
        format_host_port("http", http_host, http_port)
    } else {
        None
    };
    let https_proxy = if https_enable {
        format_host_port("http", https_host, https_port)
    } else {
        None
    };
    let socks_proxy = if socks_enable {
        format_host_port("socks5", socks_host, socks_port)
    } else {
        None
    };
    let pac = if pac_enable { pac_url } else { None };
    let enabled = http_proxy.is_some()
        || https_proxy.is_some()
        || socks_proxy.is_some()
        || pac.is_some();

    RawOsProxySettings {
        enabled,
        http_proxy,
        https_proxy,
        socks_proxy,
        pac_url: pac,
        bypass_list,
    }
}

/// Parse Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings` values.
pub fn parse_windows_internet_settings(
    proxy_enable: bool,
    proxy_server: Option<&str>,
    proxy_override: Option<&str>,
    auto_config_url: Option<&str>,
) -> RawOsProxySettings {
    let mut http_proxy = None;
    let mut https_proxy = None;
    let mut socks_proxy = None;

    if proxy_enable {
        if let Some(raw) = proxy_server.map(str::trim).filter(|s| !s.is_empty()) {
            if raw.contains('=') {
                for entry in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                    let Some((proto, addr)) = entry.split_once('=') else {
                        continue;
                    };
                    let proto = proto.trim().to_ascii_lowercase();
                    let addr = addr.trim();
                    if addr.is_empty() {
                        continue;
                    }
                    let with_scheme = |default_scheme: &str| {
                        if addr.contains("://") {
                            addr.to_string()
                        } else {
                            format!("{default_scheme}://{addr}")
                        }
                    };
                    match proto.as_str() {
                        "http" => http_proxy = Some(with_scheme("http")),
                        "https" => https_proxy = Some(with_scheme("http")),
                        "socks" | "socks5" => socks_proxy = Some(with_scheme("socks5")),
                        _ => {}
                    }
                }
            } else {
                let normalized = if raw.contains("://") {
                    raw.to_string()
                } else {
                    format!("http://{raw}")
                };
                http_proxy = Some(normalized.clone());
                https_proxy = Some(normalized);
            }
        }
    }

    let pac_url = auto_config_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let bypass_list: Vec<String> = proxy_override
        .unwrap_or_default()
        .split([';', ','])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let enabled = http_proxy.is_some()
        || https_proxy.is_some()
        || socks_proxy.is_some()
        || pac_url.is_some();

    RawOsProxySettings {
        enabled,
        http_proxy,
        https_proxy,
        socks_proxy,
        pac_url,
        bypass_list,
    }
}

fn read_os_system_proxy(is_test: bool) -> RawOsProxySettings {
    if is_test {
        return RawOsProxySettings::default();
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("/usr/sbin/scutil")
            .arg("--proxy")
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                return parse_macos_scutil_proxy(&text);
            }
        }
        RawOsProxySettings::default()
    }
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let Ok(key) = hkcu
            .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings")
        else {
            return RawOsProxySettings::default();
        };
        let proxy_enable = key.get_value::<u32, _>("ProxyEnable").unwrap_or(0) != 0;
        let proxy_server = key.get_value::<String, _>("ProxyServer").ok();
        let proxy_override = key.get_value::<String, _>("ProxyOverride").ok();
        let auto_config_url = key.get_value::<String, _>("AutoConfigURL").ok();
        parse_windows_internet_settings(
            proxy_enable,
            proxy_server.as_deref(),
            proxy_override.as_deref(),
            auto_config_url.as_deref(),
        )
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        RawOsProxySettings::default()
    }
}

/// Collect proxy-related environment variables (process env + user-level OS env when available).
fn read_raw_env_proxies(is_test: bool) -> Vec<(String, String, &'static str)> {
    const KEYS: &[&str] = &[
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
    ];
    let mut entries: Vec<(String, String, &'static str)> = Vec::new();
    let mut seen_upper: HashSet<String> = HashSet::new();

    for &k in KEYS {
        if let Ok(val) = std::env::var(k) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                let upper = k.to_ascii_uppercase();
                if seen_upper.insert(upper) {
                    entries.push((k.to_string(), trimmed.to_string(), "process"));
                }
            }
        }
    }

    if !is_test {
        #[cfg(windows)]
        {
            use winreg::enums::HKEY_CURRENT_USER;
            use winreg::RegKey;
            if let Ok(env_key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Environment") {
                for &k in &["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY", "NO_PROXY"] {
                    if seen_upper.contains(k) {
                        continue;
                    }
                    if let Ok(val) = env_key.get_value::<String, _>(k) {
                        let trimmed = val.trim();
                        if !trimmed.is_empty() && seen_upper.insert(k.to_string()) {
                            entries.push((k.to_string(), trimmed.to_string(), "user_env"));
                        }
                    }
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            for &k in &["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY", "NO_PROXY"] {
                if seen_upper.contains(k) {
                    continue;
                }
                if let Ok(out) = std::process::Command::new("/bin/launchctl")
                    .args(["getenv", k])
                    .output()
                {
                    if out.status.success() {
                        let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        if !val.is_empty() && seen_upper.insert(k.to_string()) {
                            entries.push((k.to_string(), val, "user_env"));
                        }
                    }
                }
            }
        }
    }

    entries
}

/// Strip credentials/query/fragment from a proxy URL so secrets never leak to UI or logs.
pub fn redact_proxy_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    if let Ok(mut parsed) = Url::parse(&with_scheme) {
        let had_auth = !parsed.username().is_empty() || parsed.password().is_some();
        let _ = parsed.set_password(None);
        if had_auth {
            let _ = parsed.set_username("***");
        }
        parsed.set_query(None);
        parsed.set_fragment(None);
        let scheme = parsed.scheme();
        let host = parsed.host_str().unwrap_or("");
        let port_part = parsed
            .port()
            .map(|p| format!(":{p}"))
            .unwrap_or_default();
        if had_auth {
            return format!("{scheme}://***@{host}{port_part}");
        }
        return format!("{scheme}://{host}{port_part}");
    }
    // Fallback string redaction if URL parser rejects unusual syntax.
    if let Some((left, right)) = trimmed.split_once("://") {
        if let Some((_, host_part)) = right.rsplit_once('@') {
            let host_only = host_part.split(['/', '?', '#']).next().unwrap_or("");
            return format!("{left}://***@{host_only}");
        }
    }
    sanitize_diagnostic_text(trimmed)
}

/// Extract `(host, port)` from a proxy URL or `host:port` string.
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
        // Strip optional :port suffix from rule.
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

/// Scrub API keys, tokens, credentials, and local usernames/home paths from text.
pub fn sanitize_diagnostic_text(input: &str) -> String {
    let mut out = input.to_string();

    // 1. Scrub URL userinfo: `scheme://user:pass@host` -> `scheme://***@host`
    out = scrub_url_userinfo(&out);

    // 2. Scrub Bearer / token / key patterns.
    out = scrub_prefixed_secrets(&out, "cr_");
    out = scrub_prefixed_secrets(&out, "sk-");
    out = scrub_bearer_tokens(&out);
    out = scrub_kv_secrets(&out, &["token", "password", "passwd", "secret", "apikey", "api_key", "api-key", "authorization"]);

    // 3. Scrub local home directory paths (/Users/<name>, /home/<name>, C:\Users\<name>).
    out = scrub_home_path_prefix(&out, "/Users/");
    out = scrub_home_path_prefix(&out, "/home/");
    out = scrub_windows_users_path(&out);

    out
}

fn scrub_url_userinfo(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find("://") {
        result.push_str(&rest[..idx + 3]);
        rest = &rest[idx + 3..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\'' | ')' | ']' | '>'))
            .unwrap_or(rest.len());
        let authority = &rest[..end];
        if let Some((_, host)) = authority.rsplit_once('@') {
            result.push_str("***@");
            result.push_str(host);
        } else {
            result.push_str(authority);
        }
        rest = &rest[end..];
    }
    result.push_str(rest);
    result
}

fn scrub_prefixed_secrets(input: &str, prefix: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find(prefix) {
        let before_ok = idx == 0
            || !rest[..idx]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let after = &rest[idx + prefix.len()..];
        let token_len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            .count();
        if before_ok && token_len >= 6 {
            result.push_str(&rest[..idx]);
            result.push_str("[REDACTED_KEY]");
            rest = &after[token_len..];
        } else {
            result.push_str(&rest[..idx + prefix.len()]);
            rest = after;
        }
    }
    result.push_str(rest);
    result
}

fn scrub_bearer_tokens(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut result = String::with_capacity(input.len());
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find("bearer ") {
        let idx = pos + rel;
        result.push_str(&input[pos..idx + 7]);
        let after = &input[idx + 7..];
        let tok_len = after
            .bytes()
            .take_while(|b| !b.is_ascii_whitespace() && !matches!(b, b'"' | b'\'' | b',' | b';' | b')'))
            .count();
        if tok_len > 0 {
            result.push_str("[REDACTED]");
            pos = idx + 7 + tok_len;
        } else {
            pos = idx + 7;
        }
    }
    result.push_str(&input[pos..]);
    result
}

fn scrub_kv_secrets(input: &str, keys: &[&str]) -> String {
    let mut current = input.to_string();
    for key in keys {
        let lower = current.to_ascii_lowercase();
        let mut out = String::with_capacity(current.len());
        let mut pos = 0;
        while let Some(rel) = lower[pos..].find(key) {
            let idx = pos + rel;
            let after_key_idx = idx + key.len();
            let before_ok = idx == 0
                || !current[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            let sep = current.as_bytes().get(after_key_idx).copied();
            if before_ok && matches!(sep, Some(b'=') | Some(b':')) {
                out.push_str(&current[pos..=after_key_idx]);
                let mut val_start = after_key_idx + 1;
                while current
                    .as_bytes()
                    .get(val_start)
                    .is_some_and(|b| *b == b' ')
                {
                    out.push(' ');
                    val_start += 1;
                }
                let val_len = current[val_start..]
                    .bytes()
                    .take_while(|b| {
                        !b.is_ascii_whitespace() && !matches!(b, b'&' | b';' | b',' | b'"' | b'\'' | b')')
                    })
                    .count();
                if val_len > 0 {
                    out.push_str("[REDACTED]");
                    pos = val_start + val_len;
                    continue;
                }
            }
            out.push_str(&current[pos..after_key_idx]);
            pos = after_key_idx;
        }
        out.push_str(&current[pos..]);
        current = out;
    }
    current
}

fn scrub_home_path_prefix(input: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find(prefix) {
        out.push_str(&rest[..idx + prefix.len()]);
        let after = &rest[idx + prefix.len()..];
        let seg_len = after
            .bytes()
            .take_while(|b| !b.is_ascii_whitespace() && !matches!(b, b'/' | b'\\' | b'"' | b'\'' | b')' | b':'))
            .count();
        if seg_len > 0 {
            out.push_str("***");
            rest = &after[seg_len..];
        } else {
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn scrub_windows_users_path(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let needle = ":\\users\\";
    let mut out = String::with_capacity(input.len());
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find(needle) {
        let idx = pos + rel;
        let after_idx = idx + needle.len();
        out.push_str(&input[pos..after_idx]);
        let after = &input[after_idx..];
        let seg_len = after
            .bytes()
            .take_while(|b| !b.is_ascii_whitespace() && !matches!(b, b'\\' | b'/' | b'"' | b'\'' | b')'))
            .count();
        if seg_len > 0 {
            out.push_str("***");
            pos = after_idx + seg_len;
        } else {
            pos = after_idx;
        }
    }
    out.push_str(&input[pos..]);
    out
}

/// Inspect current OS system proxy + env vars and perform a fast TCP liveness check
/// on the effective proxy endpoint for `target_url`.
pub async fn inspect_system_proxy(paths: &AppPaths, target_url: &str) -> SystemProxySnapshot {
    resolve_proxy_config(paths, target_url, false, true)
        .await
        .snapshot
}

async fn resolve_proxy_config(
    paths: &AppPaths,
    target_url: &str,
    use_cache: bool,
    probe_port: bool,
) -> ResolvedProxyConfig {
    let target_key = Url::parse(target_url)
        .ok()
        .map(|u| format!("{}://{}", u.scheme(), u.host_str().unwrap_or("")))
        .unwrap_or_else(|| target_url.to_string());

    if use_cache {
        if let Ok(guard) = system_proxy_cache().read() {
            if let Some(ref cached) = *guard {
                let port_satisfied = !probe_port || cached.resolved.snapshot.port_reachable.is_some()
                    || cached.resolved.snapshot.proxy_host_port.is_none();
                if cached.is_test == paths.is_test
                    && cached.target_key == target_key
                    && port_satisfied
                    && cached.fetched_at.elapsed() < SYS_PROXY_CACHE_TTL
                {
                    return cached.resolved.clone();
                }
            }
        }
    }

    let os_proxy = read_os_system_proxy(paths.is_test);
    let raw_env = read_raw_env_proxies(paths.is_test);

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

    // Collect NO_PROXY rules from env.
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

    // Determine effective proxy URL matching reqwest/OS precedence.
    let env_candidate = if target_scheme == "https" {
        env_https.clone().or_else(|| env_all.clone())
    } else {
        env_http.clone().or_else(|| env_all.clone())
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
        "{}|{}|{}|{}",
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
            *guard = Some(CachedSystemProxy {
                fetched_at: Instant::now(),
                target_key,
                is_test: paths.is_test,
                resolved: resolved.clone(),
            });
        }
    }

    resolved
}

async fn probe_tcp_endpoint(host: &str, port: u16, timeout: Duration) -> Result<u64, String> {
    let start = Instant::now();
    let connect_res = tokio::time::timeout(timeout, TcpStream::connect((host, port))).await;
    match connect_res {
        Ok(Ok(_stream)) => Ok(start.elapsed().as_millis() as u64),
        Ok(Err(err)) => Err(err.to_string()),
        Err(_) => Err("TCP 连接超时".to_string()),
    }
}

/// Build a reqwest client configured for a specific `EffectiveRoute` using fresh proxy state.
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
/// Intentionally avoids opening a probe TCP socket so hot-path proxy traffic never injects
/// synthetic empty connections into local proxy servers.
pub async fn current_system_proxy_signature(
    paths: &AppPaths,
    base_url: &str,
) -> (String, Option<String>, bool, bool) {
    let target = format!("{}/api/status", base_url.trim().trim_end_matches('/'));
    let cfg = resolve_proxy_config(paths, &target, true, false).await;
    (
        cfg.signature,
        cfg.raw_effective_proxy_url,
        cfg.snapshot.target_bypassed_by_rule,
        cfg.snapshot.is_dead_port,
    )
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
                // Keep unit/blackbox tests deterministic unless explicitly probing via `resolve_auto_route_for_probe`.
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
    let proxy_cfg = resolve_proxy_config(paths, &target_url, true, true).await;

    // If no proxy is configured, target is already bypassed, or proxy port is dead -> direct immediately.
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
    // Double-check after acquiring singleflight lock.
    if let Ok(guard) = auto_route_cache().read() {
        if let Some(entry) = guard.get(&key) {
            if entry.proxy_signature == proxy_cfg.signature
                && entry.decided_at.elapsed() < entry.ttl
            {
                return entry.chosen;
            }
        }
    }

    let decision = probe_and_decide_auto_route(
        &target_url,
        proxy_cfg.raw_effective_proxy_url.as_deref(),
        proxy_cfg.snapshot.target_bypassed_by_rule,
        paths.is_test,
        AUTO_PROBE_TIMEOUT,
    )
    .await;

    let chosen = decision.0;
    store_auto_decision(
        &key,
        AutoRouteDecision {
            chosen,
            decided_at: Instant::now(),
            ttl: if decision.1.is_some() || decision.2.is_some() {
                AUTO_CACHE_HEALTHY_TTL
            } else {
                AUTO_CACHE_RETRY_TTL
            },
            proxy_signature: proxy_cfg.signature,
            direct_ms: decision.1,
            system_ms: decision.2,
        },
    );
    chosen
}

/// Core testable auto-route race between Direct and SystemProxy.
/// Returns `(chosen_route, direct_ok_ms, system_ok_ms)`.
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

    let chosen = pick_auto_route_from_latencies(direct_ms, system_ms);
    (chosen, direct_ms, system_ms)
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

fn store_auto_decision(key: &str, decision: AutoRouteDecision) {
    if let Ok(mut guard) = auto_route_cache().write() {
        guard.insert(key.to_string(), decision);
    }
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
    // Refresh proxy snapshot so we know whether the fallback route is actually viable.
    let proxy_cfg = resolve_proxy_config(paths, &target_url, false, !paths.is_test).await;
    let alt = failed.other();
    let alt_viable = match alt {
        EffectiveRoute::Direct => true,
        EffectiveRoute::System => {
            (proxy_cfg.raw_effective_proxy_url.is_some()
                || proxy_cfg.snapshot.pac_url.is_some())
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

/// Execute an async HTTP operation with automatic single-retry fallback to the alternative
/// route when `ProxyMode::Auto` encounters a transport-level failure.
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
            if mode == ProxyMode::Auto && is_transport_retryable_error(&err) {
                if let Some(alt) = note_route_failure_and_fallback(paths, base_url, mode, primary).await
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

pub fn is_transport_retryable_error(err: &reqwest::Error) -> bool {
    err.is_connect() || err.is_timeout() || err.is_request()
}

/// Lightweight runtime status snapshot for UI display (does not run HTTP probes).
pub async fn get_network_runtime_status(paths: &AppPaths) -> NetworkRuntimeStatus {
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    let key = normalize_base_key(&base_url);
    let target_url = format!("{key}/api/status");
    let proxy_cfg = resolve_proxy_config(paths, &target_url, true, !paths.is_test).await;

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

/// Run full one-click network diagnostics:
/// 1. Inspect OS system proxy, proxy env vars, and proxy TCP port liveness.
/// 2. Concurrently probe `GET <base_url>/api/status` via Direct and System Proxy.
/// 3. Produce Chinese diagnosis verdict, one-click actions, and redacted summary report.
/// 4. Seed the Auto route cache with fresh probe measurements.
pub async fn run_network_diagnostics(paths: &AppPaths) -> NetworkDiagnosticsReport {
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    let target_url = format!("{}/api/status", base_url.trim_end_matches('/'));
    run_network_diagnostics_against(paths, &state, &target_url).await
}

pub async fn run_network_diagnostics_against(
    paths: &AppPaths,
    state: &SwitchState,
    target_url: &str,
) -> NetworkDiagnosticsReport {
    let proxy_cfg = resolve_proxy_config(paths, target_url, false, true).await;

    let (direct, system_proxy_probe) = tokio::join!(
        probe_direct_route(target_url),
        probe_system_proxy_route(target_url, &proxy_cfg, paths.is_test),
    );

    // Seed Auto cache with fresh probe results when applicable.
    let key = normalize_base_key(&state.normalized_base_url());
    let direct_ok_ms = direct.ok.then_some(direct.total_ms).flatten();
    let system_ok_ms = (system_proxy_probe.configured && system_proxy_probe.ok)
        .then_some(system_proxy_probe.total_ms)
        .flatten();
    let auto_winner = pick_auto_route_from_latencies(direct_ok_ms, system_ok_ms);
    store_auto_decision(
        &key,
        AutoRouteDecision {
            chosen: auto_winner,
            decided_at: Instant::now(),
            ttl: AUTO_CACHE_HEALTHY_TTL,
            proxy_signature: proxy_cfg.signature.clone(),
            direct_ms: direct_ok_ms,
            system_ms: system_ok_ms,
        },
    );

    let active_route = match state.proxy_mode {
        ProxyMode::Direct => EffectiveRoute::Direct,
        ProxyMode::System => EffectiveRoute::System,
        ProxyMode::Auto => auto_winner,
    };

    let verdict = analyze_diagnostics(
        state.proxy_mode,
        &proxy_cfg.snapshot,
        &direct,
        &system_proxy_probe,
    );

    let checked_at = format_utc_now_iso();
    let sanitized_target = sanitize_target_url(target_url);
    let sanitized_summary = build_sanitized_summary(
        &checked_at,
        &sanitized_target,
        state.proxy_mode,
        active_route,
        &proxy_cfg.snapshot,
        &direct,
        &system_proxy_probe,
        &verdict,
    );

    NetworkDiagnosticsReport {
        checked_at,
        target_url: sanitized_target,
        current_mode: state.proxy_mode,
        active_route,
        system_proxy: proxy_cfg.snapshot,
        direct,
        system_proxy_probe,
        verdict,
        sanitized_summary,
    }
}

async fn probe_direct_route(target_url: &str) -> RouteProbeResult {
    let parsed = match Url::parse(target_url) {
        Ok(u) => u,
        Err(e) => {
            return RouteProbeResult {
                route: "direct".to_string(),
                configured: true,
                ok: false,
                http_status: None,
                dns_ms: None,
                tcp_ms: None,
                ttfb_ms: None,
                total_ms: None,
                error_category: ProbeErrorCategory::Unknown,
                error_detail: Some(sanitize_diagnostic_text(&format!("无效的目标地址: {e}"))),
                proxy_endpoint: None,
            };
        }
    };
    let host = parsed.host_str().unwrap_or("").to_string();
    let port = parsed.port_or_known_default().unwrap_or(443);

    // Stage 1: DNS lookup
    let dns_start = Instant::now();
    let dns_res = tokio::time::timeout(DIAG_STAGE_TIMEOUT, lookup_host((host.as_str(), port))).await;
    let resolved_addrs: Vec<SocketAddr> = match dns_res {
        Ok(Ok(iter)) => iter.collect(),
        Ok(Err(err)) => {
            return RouteProbeResult {
                route: "direct".to_string(),
                configured: true,
                ok: false,
                http_status: None,
                dns_ms: Some(dns_start.elapsed().as_millis() as u64),
                tcp_ms: None,
                ttfb_ms: None,
                total_ms: Some(dns_start.elapsed().as_millis() as u64),
                error_category: ProbeErrorCategory::DnsError,
                error_detail: Some(sanitize_diagnostic_text(&format!("DNS 解析失败: {err}"))),
                proxy_endpoint: None,
            };
        }
        Err(_) => {
            return RouteProbeResult {
                route: "direct".to_string(),
                configured: true,
                ok: false,
                http_status: None,
                dns_ms: Some(dns_start.elapsed().as_millis() as u64),
                tcp_ms: None,
                ttfb_ms: None,
                total_ms: Some(dns_start.elapsed().as_millis() as u64),
                error_category: ProbeErrorCategory::DnsError,
                error_detail: Some("DNS 解析超时".to_string()),
                proxy_endpoint: None,
            };
        }
    };
    let dns_ms = Some(dns_start.elapsed().as_millis() as u64);

    // Stage 2: TCP connect to first reachable resolved IP
    let tcp_start = Instant::now();
    let mut tcp_ok_ms: Option<u64> = None;
    let mut tcp_err_msg: Option<String> = None;
    for addr in resolved_addrs.iter().take(2) {
        match tokio::time::timeout(DIAG_STAGE_TIMEOUT, TcpStream::connect(addr)).await {
            Ok(Ok(_)) => {
                tcp_ok_ms = Some(tcp_start.elapsed().as_millis() as u64);
                break;
            }
            Ok(Err(e)) => tcp_err_msg = Some(e.to_string()),
            Err(_) => tcp_err_msg = Some("TCP 连接超时".to_string()),
        }
    }

    // Stage 3: Full HTTP GET /api/status via direct client (no_proxy)
    let client = match Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(6))
        .timeout(DIAG_HTTP_TIMEOUT)
        .user_agent(concat!("TakoSwitch/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return RouteProbeResult {
                route: "direct".to_string(),
                configured: true,
                ok: false,
                http_status: None,
                dns_ms,
                tcp_ms: tcp_ok_ms,
                ttfb_ms: None,
                total_ms: None,
                error_category: ProbeErrorCategory::Unknown,
                error_detail: Some(sanitize_diagnostic_text(&e.to_string())),
                proxy_endpoint: None,
            };
        }
    };

    let req_start = Instant::now();
    match client.get(target_url).send().await {
        Ok(resp) => {
            let ttfb_ms = Some(req_start.elapsed().as_millis() as u64);
            let status = resp.status().as_u16();
            let _ = resp.bytes().await;
            let total_ms = Some(req_start.elapsed().as_millis() as u64);
            let ok = (200..300).contains(&status);
            RouteProbeResult {
                route: "direct".to_string(),
                configured: true,
                ok,
                http_status: Some(status),
                dns_ms,
                tcp_ms: tcp_ok_ms,
                ttfb_ms,
                total_ms,
                error_category: if ok {
                    ProbeErrorCategory::Ok
                } else {
                    ProbeErrorCategory::HttpError
                },
                error_detail: if ok {
                    None
                } else {
                    Some(format!("服务端返回 HTTP {status}"))
                },
                proxy_endpoint: None,
            }
        }
        Err(err) => {
            let total_ms = Some(req_start.elapsed().as_millis() as u64);
            let (cat, detail) = classify_reqwest_error(&err, false, tcp_err_msg.as_deref());
            RouteProbeResult {
                route: "direct".to_string(),
                configured: true,
                ok: false,
                http_status: err.status().map(|s| s.as_u16()),
                dns_ms,
                tcp_ms: tcp_ok_ms,
                ttfb_ms: None,
                total_ms,
                error_category: cat,
                error_detail: Some(sanitize_diagnostic_text(&detail)),
                proxy_endpoint: None,
            }
        }
    }
}

async fn probe_system_proxy_route(
    target_url: &str,
    proxy_cfg: &ResolvedProxyConfig,
    is_test: bool,
) -> RouteProbeResult {
    let endpoint = proxy_cfg.snapshot.effective_proxy_url.clone();

    if !proxy_cfg.snapshot.enabled && proxy_cfg.raw_effective_proxy_url.is_none() {
        return RouteProbeResult {
            route: "system".to_string(),
            configured: false,
            ok: false,
            http_status: None,
            dns_ms: None,
            tcp_ms: None,
            ttfb_ms: None,
            total_ms: None,
            error_category: ProbeErrorCategory::NoProxyConfigured,
            error_detail: Some("当前未检测到开启的系统代理或代理环境变量".to_string()),
            proxy_endpoint: None,
        };
    }

    if proxy_cfg.snapshot.is_dead_port {
        let hp = proxy_cfg
            .snapshot
            .proxy_host_port
            .as_deref()
            .unwrap_or("代理端口");
        return RouteProbeResult {
            route: "system".to_string(),
            configured: true,
            ok: false,
            http_status: None,
            dns_ms: None,
            tcp_ms: None,
            ttfb_ms: None,
            total_ms: Some(0),
            error_category: ProbeErrorCategory::DeadProxyPort,
            error_detail: Some(format!("代理端口 {hp} 未监听（连接被拒绝或无响应）")),
            proxy_endpoint: endpoint,
        };
    }

    let client = match build_client_for_route(
        Client::builder()
            .connect_timeout(Duration::from_secs(6))
            .timeout(DIAG_HTTP_TIMEOUT)
            .user_agent(concat!("TakoSwitch/", env!("CARGO_PKG_VERSION"))),
        EffectiveRoute::System,
        proxy_cfg.raw_effective_proxy_url.as_deref(),
        proxy_cfg.snapshot.target_bypassed_by_rule,
        is_test,
    ) {
        Ok(c) => c,
        Err(e) => {
            return RouteProbeResult {
                route: "system".to_string(),
                configured: true,
                ok: false,
                http_status: None,
                dns_ms: None,
                tcp_ms: proxy_cfg.snapshot.port_check_ms,
                ttfb_ms: None,
                total_ms: None,
                error_category: ProbeErrorCategory::ProxyError,
                error_detail: Some(sanitize_diagnostic_text(&e)),
                proxy_endpoint: endpoint,
            };
        }
    };

    let req_start = Instant::now();
    match client.get(target_url).send().await {
        Ok(resp) => {
            let ttfb_ms = Some(req_start.elapsed().as_millis() as u64);
            let status = resp.status().as_u16();
            let _ = resp.bytes().await;
            let total_ms = Some(req_start.elapsed().as_millis() as u64);
            let ok = (200..300).contains(&status);
            RouteProbeResult {
                route: "system".to_string(),
                configured: true,
                ok,
                http_status: Some(status),
                dns_ms: None,
                tcp_ms: proxy_cfg.snapshot.port_check_ms,
                ttfb_ms,
                total_ms,
                error_category: if ok {
                    ProbeErrorCategory::Ok
                } else {
                    ProbeErrorCategory::HttpError
                },
                error_detail: if ok {
                    None
                } else {
                    Some(format!("经代理请求返回 HTTP {status}"))
                },
                proxy_endpoint: endpoint,
            }
        }
        Err(err) => {
            let total_ms = Some(req_start.elapsed().as_millis() as u64);
            let (cat, detail) = classify_reqwest_error(&err, true, None);
            RouteProbeResult {
                route: "system".to_string(),
                configured: true,
                ok: false,
                http_status: err.status().map(|s| s.as_u16()),
                dns_ms: None,
                tcp_ms: proxy_cfg.snapshot.port_check_ms,
                ttfb_ms: None,
                total_ms,
                error_category: cat,
                error_detail: Some(sanitize_diagnostic_text(&detail)),
                proxy_endpoint: endpoint,
            }
        }
    }
}

pub fn classify_reqwest_error(
    err: &reqwest::Error,
    via_proxy: bool,
    extra_hint: Option<&str>,
) -> (ProbeErrorCategory, String) {
    let raw_lower = format!("{err:?}").to_ascii_lowercase();
    if err.is_timeout() || raw_lower.contains("timed out") || raw_lower.contains("timeout") {
        let msg = if via_proxy {
            "经系统代理请求超时（可能是代理规则触发海外回落 DNS 或节点卡顿）".to_string()
        } else {
            "直连请求超时（可能是运营商链路抖动或丢包）".to_string()
        };
        return (ProbeErrorCategory::Timeout, msg);
    }
    if raw_lower.contains("dns")
        || raw_lower.contains("failed to lookup address")
        || raw_lower.contains("no such host")
        || raw_lower.contains("name or service not known")
    {
        return (
            ProbeErrorCategory::DnsError,
            "域名 DNS 解析失败，请检查 DNS 或代理设置".to_string(),
        );
    }
    if raw_lower.contains("tls")
        || raw_lower.contains("ssl")
        || raw_lower.contains("certificate")
        || raw_lower.contains("handshake")
    {
        return (
            ProbeErrorCategory::TlsError,
            "TLS 安全握手失败，可能被代理或杀软劫持证书".to_string(),
        );
    }
    if via_proxy {
        if raw_lower.contains("connection refused") {
            return (
                ProbeErrorCategory::DeadProxyPort,
                "代理端口拒绝连接，代理软件可能已关闭".to_string(),
            );
        }
        return (
            ProbeErrorCategory::ProxyError,
            format!("代理通道异常：{}", sanitize_diagnostic_text(&err.to_string())),
        );
    }
    if err.is_connect() {
        let detail = extra_hint
            .map(|h| format!("无法建立直连 TCP 连接：{h}"))
            .unwrap_or_else(|| "无法建立直连 TCP 连接".to_string());
        return (ProbeErrorCategory::ConnectError, detail);
    }
    (
        ProbeErrorCategory::Unknown,
        sanitize_diagnostic_text(&err.to_string()),
    )
}

/// Pure diagnosis decision engine producing Chinese conclusions & one-click remediation actions.
pub fn analyze_diagnostics(
    current_mode: ProxyMode,
    sys: &SystemProxySnapshot,
    direct: &RouteProbeResult,
    proxy: &RouteProbeResult,
) -> DiagnosisVerdict {
    // 1. Dead system proxy port detected (highest priority actionable finding)
    if sys.is_dead_port || proxy.error_category == ProbeErrorCategory::DeadProxyPort {
        let hp = sys
            .proxy_host_port
            .as_deref()
            .or(proxy.proxy_endpoint.as_deref())
            .unwrap_or("本地代理端口");
        let mut actions = Vec::new();
        let detail = if direct.ok {
            let d_ms = direct.total_ms.unwrap_or(0);
            actions.push(DiagnosticAction {
                id: "switch-auto".to_string(),
                label: "切换为智能择优（推荐）".to_string(),
                kind: DiagnosticActionKind::SetProxyMode,
                primary: true,
                target_mode: Some(ProxyMode::Auto),
                copy_text: None,
            });
            actions.push(DiagnosticAction {
                id: "switch-direct".to_string(),
                label: "强制直连（绕过代理）".to_string(),
                kind: DiagnosticActionKind::SetProxyMode,
                primary: false,
                target_mode: Some(ProxyMode::Direct),
                copy_text: None,
            });
            format!(
                "检测到残留系统代理端口（{hp}）未监听，请清理系统代理或重启代理软件。当前直连 Tako 正常（{d_ms} ms），可一键切换连接模式立即恢复。"
            )
        } else {
            format!(
                "检测到残留系统代理端口（{hp}）未监听，请清理系统代理或重启代理软件；同时当前直连也不可达（{}），请检查本机网络。",
                direct.error_category.label_zh()
            )
        };
        let severity = if !direct.ok || current_mode == ProxyMode::System {
            "error"
        } else {
            "warning"
        };
        return DiagnosisVerdict {
            code: "dead_proxy_port".to_string(),
            severity: severity.to_string(),
            headline: "检测到残留系统代理端口未监听".to_string(),
            detail,
            recommended_mode: direct.ok.then_some(ProxyMode::Auto),
            bypass_rule_domain: Some(SHIROHA_BYPASS_DOMAIN_RULE.to_string()),
            actions,
        };
    }

    // 2. Direct healthy, System proxy configured and either failed OR noticeably slower
    if direct.ok && proxy.configured {
        let d_ms = direct.total_ms.unwrap_or(0);
        let p_ms = proxy.total_ms.unwrap_or(0);
        let proxy_noticeably_slower = proxy.ok
            && ((p_ms >= PROXY_SLOWER_MIN_MS
                && p_ms > d_ms.saturating_add(PROXY_SLOWER_ABS_MS)
                && p_ms * 10 > d_ms * 18)
                || (p_ms >= PROXY_SLOW_FLOOR_MS && d_ms <= DIRECT_FAST_CEIL_MS));

        if !proxy.ok || proxy_noticeably_slower {
            let reason = if !proxy.ok {
                format!("代理通道异常（{}）", proxy.error_category.label_zh())
            } else {
                format!("代理耗时 {p_ms} ms 明显偏慢")
            };
            let actions = vec![
                DiagnosticAction {
                    id: "switch-auto".to_string(),
                    label: "切换为智能择优".to_string(),
                    kind: DiagnosticActionKind::SetProxyMode,
                    primary: current_mode != ProxyMode::Auto,
                    target_mode: Some(ProxyMode::Auto),
                    copy_text: None,
                },
                DiagnosticAction {
                    id: "switch-direct".to_string(),
                    label: "强制直连（绕过代理）".to_string(),
                    kind: DiagnosticActionKind::SetProxyMode,
                    primary: false,
                    target_mode: Some(ProxyMode::Direct),
                    copy_text: None,
                },
                DiagnosticAction {
                    id: "copy-bypass-rule".to_string(),
                    label: format!("复制 {SHIROHA_BYPASS_DOMAIN_RULE} 绕过规则"),
                    kind: DiagnosticActionKind::CopyBypassRule,
                    primary: false,
                    target_mode: None,
                    copy_text: Some(SHIROHA_BYPASS_DOMAIN_RULE.to_string()),
                },
            ];
            let severity = if current_mode == ProxyMode::System {
                "warning"
            } else {
                "ok"
            };
            return DiagnosisVerdict {
                code: "direct_faster".to_string(),
                severity: severity.to_string(),
                headline: "直连更快且正常，建议绕过代理".to_string(),
                detail: format!(
                    "直连 Tako 耗时 {d_ms} ms，而{reason}。建议启用「智能择优」或「强制直连」，并在 Clash / FlClash / 蜂窝等代理软件中将 {SHIROHA_BYPASS_DOMAIN_RULE} 加入绕过/直连规则。"
                ),
                recommended_mode: Some(ProxyMode::Auto),
                bypass_rule_domain: Some(SHIROHA_BYPASS_DOMAIN_RULE.to_string()),
                actions,
            };
        }
    }

    // 3. Direct failed, System proxy healthy
    if !direct.ok && proxy.configured && proxy.ok {
        let p_ms = proxy.total_ms.unwrap_or(0);
        let actions = vec![
            DiagnosticAction {
                id: "switch-system".to_string(),
                label: "切回跟随系统代理".to_string(),
                kind: DiagnosticActionKind::SetProxyMode,
                primary: current_mode != ProxyMode::System,
                target_mode: Some(ProxyMode::System),
                copy_text: None,
            },
            DiagnosticAction {
                id: "switch-auto".to_string(),
                label: "启用智能择优（自动回退）".to_string(),
                kind: DiagnosticActionKind::SetProxyMode,
                primary: false,
                target_mode: Some(ProxyMode::Auto),
                copy_text: None,
            },
        ];
        let severity = if current_mode == ProxyMode::Direct {
            "warning"
        } else {
            "ok"
        };
        return DiagnosisVerdict {
            code: "proxy_only".to_string(),
            severity: severity.to_string(),
            headline: "直连失败，当前系统代理通路正常".to_string(),
            detail: format!(
                "直连 Tako 失败（{}），经当前系统代理连通正常（{p_ms} ms）。建议保持走系统代理，或启用「智能择优」在直连受阻时自动回退代理。",
                direct.error_category.label_zh()
            ),
            recommended_mode: Some(ProxyMode::System),
            bypass_rule_domain: None,
            actions,
        };
    }

    // 4. Both healthy: check if proxy is dramatically faster than direct
    if direct.ok && proxy.configured && proxy.ok {
        let d_ms = direct.total_ms.unwrap_or(0);
        let p_ms = proxy.total_ms.unwrap_or(0);
        if d_ms >= 1500 && p_ms * 10 < d_ms * 6 {
            let mut actions = Vec::new();
            if current_mode != ProxyMode::Auto {
                actions.push(DiagnosticAction {
                    id: "switch-auto".to_string(),
                    label: "启用智能择优".to_string(),
                    kind: DiagnosticActionKind::SetProxyMode,
                    primary: true,
                    target_mode: Some(ProxyMode::Auto),
                    copy_text: None,
                });
            }
            if current_mode != ProxyMode::System {
                actions.push(DiagnosticAction {
                    id: "switch-system".to_string(),
                    label: "跟随系统代理".to_string(),
                    kind: DiagnosticActionKind::SetProxyMode,
                    primary: false,
                    target_mode: Some(ProxyMode::System),
                    copy_text: None,
                });
            }
            return DiagnosisVerdict {
                code: "proxy_faster".to_string(),
                severity: "ok".to_string(),
                headline: "系统代理明显更快，推荐智能择优".to_string(),
                detail: format!(
                    "直连耗时 {d_ms} ms，经系统代理仅需 {p_ms} ms。「智能择优」会自动优先走更快通道并在代理关闭时平滑切回直连。"
                ),
                recommended_mode: Some(ProxyMode::Auto),
                bypass_rule_domain: None,
                actions,
            };
        }
        return DiagnosisVerdict {
            code: "healthy".to_string(),
            severity: "ok".to_string(),
            headline: "网络连接正常".to_string(),
            detail: format!(
                "直连（{d_ms} ms）与系统代理（{p_ms} ms）均连通正常，Tako 网关访问畅通。"
            ),
            recommended_mode: Some(ProxyMode::Auto),
            bypass_rule_domain: Some(SHIROHA_BYPASS_DOMAIN_RULE.to_string()),
            actions: if current_mode != ProxyMode::Auto {
                vec![DiagnosticAction {
                    id: "switch-auto".to_string(),
                    label: "启用智能择优".to_string(),
                    kind: DiagnosticActionKind::SetProxyMode,
                    primary: false,
                    target_mode: Some(ProxyMode::Auto),
                    copy_text: None,
                }]
            } else {
                Vec::new()
            },
        };
    }

    // 5. Direct healthy & no system proxy configured
    if direct.ok && !proxy.configured {
        let d_ms = direct.total_ms.unwrap_or(0);
        return DiagnosisVerdict {
            code: "healthy".to_string(),
            severity: "ok".to_string(),
            headline: "网络连接正常".to_string(),
            detail: format!(
                "直连 Tako 网关正常（{d_ms} ms，HTTP {}），当前未启用系统代理。",
                direct.http_status.unwrap_or(200)
            ),
            recommended_mode: Some(ProxyMode::Auto),
            bypass_rule_domain: None,
            actions: Vec::new(),
        };
    }

    // 6. All available paths failed
    let detail = if proxy.configured {
        format!(
            "直连（{}）与系统代理（{}）均无法访问 Tako 网关。请检查本机网络、代理节点状态，或点击下方「复制脱敏诊断摘要」发给客服协助定位。",
            direct.error_category.label_zh(),
            proxy.error_category.label_zh()
        )
    } else {
        format!(
            "直连 Tako 网关失败（{}），且当前未启用系统代理。请检查网络连接或防火墙，或复制脱敏诊断摘要发给客服。",
            direct.error_category.label_zh()
        )
    };
    DiagnosisVerdict {
        code: "all_failed".to_string(),
        severity: "error".to_string(),
        headline: "无法连接到 Tako 网关".to_string(),
        detail,
        recommended_mode: None,
        bypass_rule_domain: None,
        actions: Vec::new(),
    }
}

/// Build a strictly redacted, support-friendly diagnostic summary (zero keys/tokens/usernames).
#[allow(clippy::too_many_arguments)]
pub fn build_sanitized_summary(
    checked_at: &str,
    sanitized_target_url: &str,
    current_mode: ProxyMode,
    active_route: EffectiveRoute,
    sys: &SystemProxySnapshot,
    direct: &RouteProbeResult,
    proxy: &RouteProbeResult,
    verdict: &DiagnosisVerdict,
) -> String {
    let mut lines = Vec::new();
    lines.push("Tako Switch 网络诊断摘要（已脱敏）".to_string());
    lines.push(format!(
        "版本: v{} | 系统: {}/{} | 时间: {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        checked_at
    ));
    lines.push(format!(
        "连接模式: {} | 当前通路: {} | 目标: {}",
        current_mode.as_str(),
        active_route.as_str(),
        sanitized_target_url
    ));

    let proxy_state = if sys.is_dead_port {
        format!(
            "异常（端口未监听: {}）",
            sys.proxy_host_port.as_deref().unwrap_or("unknown")
        )
    } else if sys.enabled {
        format!(
            "已开启（来源: {}, 端点: {}, 端口存活: {}, 命中绕过规则: {}）",
            sys.effective_proxy_source,
            sys.effective_proxy_url.as_deref().unwrap_or("PAC/未指定"),
            match sys.port_reachable {
                Some(true) => "是",
                Some(false) => "否",
                None => "未知",
            },
            if sys.target_bypassed_by_rule { "是" } else { "否" }
        )
    } else {
        "未开启".to_string()
    };
    lines.push(format!("系统代理: {proxy_state}"));

    if sys.env_proxies.is_empty() {
        lines.push("代理环境变量: 无".to_string());
    } else {
        let env_desc: Vec<String> = sys
            .env_proxies
            .iter()
            .map(|e| format!("{}={} ({})", e.name, e.value, e.source))
            .collect();
        lines.push(format!("代理环境变量: {}", env_desc.join(", ")));
    }

    lines.push(format!("直连探测: {}", format_probe_summary_line(direct)));
    lines.push(format!("系统代理探测: {}", format_probe_summary_line(proxy)));
    lines.push(format!("诊断结论: {} [{}]", verdict.headline, verdict.code));

    sanitize_diagnostic_text(&lines.join("\n"))
}

fn format_probe_summary_line(p: &RouteProbeResult) -> String {
    if !p.configured {
        return "未配置代理（已跳过）".to_string();
    }
    let status = p
        .http_status
        .map(|s| format!("HTTP {s}"))
        .unwrap_or_else(|| "-".to_string());
    let mut timings = Vec::new();
    if let Some(v) = p.dns_ms {
        timings.push(format!("DNS {v}ms"));
    }
    if let Some(v) = p.tcp_ms {
        timings.push(format!("TCP {v}ms"));
    }
    if let Some(v) = p.ttfb_ms {
        timings.push(format!("TTFB {v}ms"));
    }
    if let Some(v) = p.total_ms {
        timings.push(format!("总计 {v}ms"));
    }
    let timing_str = if timings.is_empty() {
        "-".to_string()
    } else {
        timings.join(" / ")
    };
    if p.ok {
        format!("成功 | {status} | {timing_str}")
    } else {
        format!(
            "失败 ({}) | {status} | {timing_str}",
            p.error_category.label_zh()
        )
    }
}

fn sanitize_target_url(raw: &str) -> String {
    if let Ok(mut parsed) = Url::parse(raw) {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        parsed.set_query(None);
        parsed.set_fragment(None);
        return parsed.to_string();
    }
    sanitize_diagnostic_text(raw)
}

fn normalize_base_key(base_url: &str) -> String {
    base_url.trim().trim_end_matches('/').to_string()
}

fn format_utc_now_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Civil date conversion from Unix epoch seconds (Howard Hinnant algorithm).
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn parses_macos_scutil_proxy_with_http_https_socks_and_exceptions() {
        let sample = r#"
<dictionary> {
  ExceptionsList : <array> {
    0 : 127.0.0.1
    1 : localhost
    2 : *.shiroha.tech
  }
  HTTPEnable : 1
  HTTPPort : 7897
  HTTPProxy : 127.0.0.1
  HTTPSEnable : 1
  HTTPSPort : 7897
  HTTPSProxy : 127.0.0.1
  SOCKSEnable : 1
  SOCKSPort : 7898
  SOCKSProxy : 127.0.0.1
}
"#;
        let parsed = parse_macos_scutil_proxy(sample);
        assert!(parsed.enabled);
        assert_eq!(parsed.http_proxy.as_deref(), Some("http://127.0.0.1:7897"));
        assert_eq!(parsed.https_proxy.as_deref(), Some("http://127.0.0.1:7897"));
        assert_eq!(
            parsed.socks_proxy.as_deref(),
            Some("socks5://127.0.0.1:7898")
        );
        assert_eq!(
            parsed.bypass_list,
            vec!["127.0.0.1", "localhost", "*.shiroha.tech"]
        );
        assert!(host_matches_bypass_list(
            "tako.shiroha.tech",
            &parsed.bypass_list
        ));
        assert!(!host_matches_bypass_list("example.com", &parsed.bypass_list));
    }

    #[test]
    fn parses_windows_internet_settings_variants() {
        let single = parse_windows_internet_settings(
            true,
            Some("127.0.0.1:7890"),
            Some("localhost;*.shiroha.tech;<local>"),
            None,
        );
        assert!(single.enabled);
        assert_eq!(single.http_proxy.as_deref(), Some("http://127.0.0.1:7890"));
        assert_eq!(single.https_proxy.as_deref(), Some("http://127.0.0.1:7890"));
        assert!(host_matches_bypass_list(
            "tako.shiroha.tech",
            &single.bypass_list
        ));

        let multi = parse_windows_internet_settings(
            true,
            Some("http=127.0.0.1:7890;https=127.0.0.1:7891;socks=127.0.0.1:7892"),
            None,
            None,
        );
        assert_eq!(multi.http_proxy.as_deref(), Some("http://127.0.0.1:7890"));
        assert_eq!(multi.https_proxy.as_deref(), Some("http://127.0.0.1:7891"));
        assert_eq!(
            multi.socks_proxy.as_deref(),
            Some("socks5://127.0.0.1:7892")
        );

        let disabled = parse_windows_internet_settings(false, Some("127.0.0.1:7890"), None, None);
        assert!(!disabled.enabled);
        assert!(disabled.http_proxy.is_none());
    }

    #[test]
    fn verdict_direct_fast_proxy_slow_recommends_bypass_and_rule() {
        let sys = SystemProxySnapshot {
            enabled: true,
            effective_proxy_url: Some("http://127.0.0.1:7890".to_string()),
            effective_proxy_source: "os_https".to_string(),
            proxy_host_port: Some("127.0.0.1:7890".to_string()),
            port_reachable: Some(true),
            port_check_ms: Some(1),
            ..Default::default()
        };
        let direct = RouteProbeResult {
            route: "direct".to_string(),
            configured: true,
            ok: true,
            http_status: Some(200),
            dns_ms: Some(12),
            tcp_ms: Some(25),
            ttfb_ms: Some(80),
            total_ms: Some(95),
            error_category: ProbeErrorCategory::Ok,
            error_detail: None,
            proxy_endpoint: None,
        };
        let proxy = RouteProbeResult {
            route: "system".to_string(),
            configured: true,
            ok: true,
            http_status: Some(200),
            dns_ms: None,
            tcp_ms: Some(1),
            ttfb_ms: Some(2400),
            total_ms: Some(2600),
            error_category: ProbeErrorCategory::Ok,
            error_detail: None,
            proxy_endpoint: Some("http://127.0.0.1:7890".to_string()),
        };

        let verdict = analyze_diagnostics(ProxyMode::System, &sys, &direct, &proxy);
        assert_eq!(verdict.code, "direct_faster");
        assert_eq!(verdict.severity, "warning");
        assert_eq!(verdict.recommended_mode, Some(ProxyMode::Auto));
        assert_eq!(
            verdict.bypass_rule_domain.as_deref(),
            Some(SHIROHA_BYPASS_DOMAIN_RULE)
        );
        assert!(verdict
            .actions
            .iter()
            .any(|a| a.kind == DiagnosticActionKind::CopyBypassRule
                && a.copy_text.as_deref() == Some("*.shiroha.tech")));
    }

    #[test]
    fn verdict_direct_failed_proxy_ok_recommends_system_proxy() {
        let sys = SystemProxySnapshot {
            enabled: true,
            effective_proxy_url: Some("http://127.0.0.1:7890".to_string()),
            effective_proxy_source: "os_https".to_string(),
            proxy_host_port: Some("127.0.0.1:7890".to_string()),
            port_reachable: Some(true),
            ..Default::default()
        };
        let direct = RouteProbeResult {
            route: "direct".to_string(),
            configured: true,
            ok: false,
            http_status: None,
            dns_ms: Some(15),
            tcp_ms: None,
            ttfb_ms: None,
            total_ms: Some(4000),
            error_category: ProbeErrorCategory::Timeout,
            error_detail: Some("直连超时".to_string()),
            proxy_endpoint: None,
        };
        let proxy = RouteProbeResult {
            route: "system".to_string(),
            configured: true,
            ok: true,
            http_status: Some(200),
            dns_ms: None,
            tcp_ms: Some(1),
            ttfb_ms: Some(180),
            total_ms: Some(210),
            error_category: ProbeErrorCategory::Ok,
            error_detail: None,
            proxy_endpoint: Some("http://127.0.0.1:7890".to_string()),
        };

        let verdict = analyze_diagnostics(ProxyMode::Direct, &sys, &direct, &proxy);
        assert_eq!(verdict.code, "proxy_only");
        assert_eq!(verdict.severity, "warning");
        assert_eq!(verdict.recommended_mode, Some(ProxyMode::System));
        assert!(verdict
            .actions
            .iter()
            .any(|a| a.target_mode == Some(ProxyMode::System)));
    }

    #[test]
    fn verdict_dead_proxy_port_surfaces_clear_remediation() {
        let sys = SystemProxySnapshot {
            enabled: true,
            effective_proxy_url: Some("http://127.0.0.1:7897".to_string()),
            effective_proxy_source: "os_https".to_string(),
            proxy_host_port: Some("127.0.0.1:7897".to_string()),
            port_reachable: Some(false),
            is_dead_port: true,
            ..Default::default()
        };
        let direct = RouteProbeResult {
            route: "direct".to_string(),
            configured: true,
            ok: true,
            http_status: Some(200),
            dns_ms: Some(10),
            tcp_ms: Some(20),
            ttfb_ms: Some(70),
            total_ms: Some(80),
            error_category: ProbeErrorCategory::Ok,
            error_detail: None,
            proxy_endpoint: None,
        };
        let proxy = RouteProbeResult {
            route: "system".to_string(),
            configured: true,
            ok: false,
            http_status: None,
            dns_ms: None,
            tcp_ms: None,
            ttfb_ms: None,
            total_ms: Some(0),
            error_category: ProbeErrorCategory::DeadProxyPort,
            error_detail: Some("代理端口 127.0.0.1:7897 未监听".to_string()),
            proxy_endpoint: Some("http://127.0.0.1:7897".to_string()),
        };

        let verdict = analyze_diagnostics(ProxyMode::System, &sys, &direct, &proxy);
        assert_eq!(verdict.code, "dead_proxy_port");
        assert_eq!(verdict.severity, "error");
        assert!(verdict.detail.contains("清理系统代理或重启代理软件"));
        assert!(verdict.detail.contains("127.0.0.1:7897"));
    }

    #[test]
    fn sanitized_summary_never_leaks_keys_tokens_or_local_usernames() {
        let poisoned_proxy = redact_proxy_url("http://alice:hunter2@127.0.0.1:7890/path?token=abc");
        assert_eq!(poisoned_proxy, "http://***@127.0.0.1:7890");
        assert!(!poisoned_proxy.contains("alice"));
        assert!(!poisoned_proxy.contains("hunter2"));

        let sys = SystemProxySnapshot {
            enabled: true,
            effective_proxy_url: Some(poisoned_proxy.clone()),
            effective_proxy_source: "env".to_string(),
            env_proxies: vec![ProxyEnvVarEntry {
                name: "HTTPS_PROXY".to_string(),
                value: poisoned_proxy,
                source: "process".to_string(),
            }],
            proxy_host_port: Some("127.0.0.1:7890".to_string()),
            port_reachable: Some(true),
            ..Default::default()
        };
        let direct = RouteProbeResult {
            route: "direct".to_string(),
            configured: true,
            ok: false,
            http_status: None,
            dns_ms: None,
            tcp_ms: None,
            ttfb_ms: None,
            total_ms: Some(100),
            error_category: ProbeErrorCategory::ConnectError,
            error_detail: Some(
                "failed reading /Users/alice/.tako with cr_live_secret_123456 and sk-proj-99999999 Bearer jwt_secret_token"
                    .to_string(),
            ),
            proxy_endpoint: None,
        };
        let proxy = RouteProbeResult {
            route: "system".to_string(),
            configured: true,
            ok: true,
            http_status: Some(200),
            dns_ms: None,
            tcp_ms: Some(1),
            ttfb_ms: Some(120),
            total_ms: Some(150),
            error_category: ProbeErrorCategory::Ok,
            error_detail: None,
            proxy_endpoint: Some("http://***@127.0.0.1:7890".to_string()),
        };
        let verdict = analyze_diagnostics(ProxyMode::Direct, &sys, &direct, &proxy);
        let summary = build_sanitized_summary(
            "2026-12-23T08:00:00Z",
            "https://tako.shiroha.tech/api/status",
            ProxyMode::Direct,
            EffectiveRoute::Direct,
            &sys,
            &direct,
            &proxy,
            &verdict,
        );
        for forbidden in [
            "alice",
            "hunter2",
            "cr_live_secret_123456",
            "sk-proj-99999999",
            "jwt_secret_token",
        ] {
            assert!(
                !summary.contains(forbidden),
                "summary leaked secret `{forbidden}`:\n{summary}"
            );
        }

        let scrubbed = sanitize_diagnostic_text(
            "err at C:\\Users\\bob\\AppData and /Users/charlie/work key=cr_abcdef123456 sk-xyz9876543 Bearer secret.tok token=mysecret http://u:p@127.0.0.1:7890",
        );
        for forbidden in [
            "bob",
            "charlie",
            "cr_abcdef123456",
            "sk-xyz9876543",
            "secret.tok",
            "mysecret",
            "u:p@",
        ] {
            assert!(
                !scrubbed.contains(forbidden),
                "scrubbed text leaked `{forbidden}`: {scrubbed}"
            );
        }
    }

    #[tokio::test]
    async fn dead_port_detection_catches_closed_loopback_port() {
        // Bind and immediately drop a listener to obtain a guaranteed closed loopback port.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_port = listener.local_addr().unwrap().port();
        drop(listener);

        let res = probe_tcp_endpoint("127.0.0.1", closed_port, Duration::from_millis(800)).await;
        assert!(res.is_err(), "closed loopback port must be detected as dead");

        // Now verify an active listener is detected as live.
        let alive = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let alive_port = alive.local_addr().unwrap().port();
        let accept_task = tokio::spawn(async move {
            let _ = alive.accept().await;
        });
        let res_alive =
            probe_tcp_endpoint("127.0.0.1", alive_port, Duration::from_millis(800)).await;
        assert!(res_alive.is_ok(), "listening loopback port must be reachable");
        accept_task.abort();
    }

    #[tokio::test]
    async fn auto_route_probe_picks_healthy_faster_route_on_loopback() {
        // 1. Direct fast (200 OK), Proxy slow (200 OK after 300ms) -> Auto picks Direct.
        let direct_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let direct_addr = direct_listener.local_addr().unwrap();
        let direct_srv = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = direct_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                    .await;
            }
        });

        let slow_proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let slow_proxy_addr = slow_proxy_listener.local_addr().unwrap();
        let slow_proxy_srv = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = slow_proxy_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                tokio::time::sleep(Duration::from_millis(280)).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                    .await;
            }
        });

        let target = format!("http://{direct_addr}/api/status");
        let proxy_url = format!("http://{slow_proxy_addr}");
        let (chosen, d_ms, s_ms) = probe_and_decide_auto_route(
            &target,
            Some(&proxy_url),
            false,
            false,
            Duration::from_secs(3),
        )
        .await;
        assert_eq!(chosen, EffectiveRoute::Direct);
        assert!(d_ms.is_some());
        assert!(s_ms.is_some());
        assert!(d_ms.unwrap() < s_ms.unwrap());

        direct_srv.abort();
        slow_proxy_srv.abort();

        // 2. Direct fails (503), Proxy succeeds (200) -> Auto picks System.
        let bad_direct = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bad_direct_addr = bad_direct.local_addr().unwrap();
        let bad_direct_srv = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = bad_direct.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
            }
        });

        let good_proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let good_proxy_addr = good_proxy.local_addr().unwrap();
        let good_proxy_srv = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = good_proxy.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                    .await;
            }
        });

        let target2 = format!("http://{bad_direct_addr}/api/status");
        let proxy_url2 = format!("http://{good_proxy_addr}");
        let (chosen2, d_ms2, s_ms2) = probe_and_decide_auto_route(
            &target2,
            Some(&proxy_url2),
            false,
            false,
            Duration::from_secs(3),
        )
        .await;
        assert_eq!(chosen2, EffectiveRoute::System);
        assert!(d_ms2.is_none());
        assert!(s_ms2.is_some());

        bad_direct_srv.abort();
        good_proxy_srv.abort();
    }
}
