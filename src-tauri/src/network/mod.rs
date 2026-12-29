//! Network diagnostics, OS/env proxy inspection, and three-state (`auto`/`direct`/`system`)
//! smart route selection for Tako Switch and its built-in local gateway.

mod diagnostics;
mod os_proxy;
mod proxy_inspect;
mod routing;
mod sanitize;
#[cfg(test)]
mod tests;
mod verdict;

use crate::config::ProxyMode;
use serde::{Deserialize, Serialize};

pub const SHIROHA_BYPASS_DOMAIN_RULE: &str = "*.shiroha.tech";
pub const SCOPE_NOTE_ZH: &str =
    "覆盖范围：Tako Switch 与内置本地网关（127.0.0.1:18419）；浏览器与直连外网的外部 CLI 需在代理软件侧配置 *.shiroha.tech 绕过规则。";

pub use diagnostics::{
    classify_reqwest_error, run_network_diagnostics, run_network_diagnostics_against,
};
pub use os_proxy::{
    parse_macos_scutil_proxy, parse_windows_internet_settings, RawOsProxySettings,
};
pub use proxy_inspect::{
    build_client_for_route, current_system_proxy_signature, extract_proxy_host_port,
    host_matches_bypass_list, inspect_system_proxy, probe_tcp_endpoint,
};
pub use verdict::{analyze_diagnostics, build_sanitized_summary};
pub use routing::{
    build_http_client_for_paths, build_http_client_for_state_sync,
    build_route_aware_download_clients, cached_effective_route, effective_bypass_for_state,
    execute_with_auto_fallback, get_network_runtime_status, invalidate_auto_route_cache,
    is_connect_retryable_error, is_idempotent_transport_retryable_error,
    note_route_failure_and_fallback, pick_auto_route_from_latencies,
    probe_and_decide_auto_route, resolve_bypass_for_state, resolve_effective_route,
    DownloadRouteClients,
};
pub use sanitize::{redact_proxy_url, sanitize_diagnostic_text, sanitize_target_url};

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
