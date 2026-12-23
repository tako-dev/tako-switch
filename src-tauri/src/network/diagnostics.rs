//! One-click concurrent network diagnostics (Direct vs System Proxy),
//! Chinese verdict engine (including dead-port, TUN virtual NIC, PAC, and scope guidance),
//! and strictly redacted support summary builder.

use super::proxy_inspect::{build_client_for_route, resolve_proxy_config, ResolvedProxyConfig};
use super::routing::{
    normalize_base_key, pick_auto_route_from_latencies, store_auto_decision, AutoRouteDecision,
};
use super::verdict::{analyze_diagnostics, build_sanitized_summary};
use super::sanitize::{sanitize_diagnostic_text, sanitize_target_url};
use super::{EffectiveRoute, NetworkDiagnosticsReport, ProbeErrorCategory, RouteProbeResult};
use crate::config::{read_switch_state, AppPaths, ProxyMode, SwitchState};
use reqwest::{Client, Url};
use std::net::SocketAddr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::{lookup_host, TcpStream};

const DIAG_DNS_TIMEOUT: Duration = Duration::from_secs(4);
const DIAG_TCP_TIMEOUT: Duration = Duration::from_millis(2500);
const DIAG_HTTP_TIMEOUT: Duration = Duration::from_secs(8);
const AUTO_CACHE_HEALTHY_TTL: Duration = Duration::from_secs(90);

/// Run full one-click network diagnostics against `<baseUrl>/api/status`.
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
    let proxy_cfg = resolve_proxy_config(paths, target_url, false, true, true).await;

    let (direct, system_proxy_probe) = tokio::join!(
        probe_direct_route(target_url),
        probe_system_proxy_route(target_url, &proxy_cfg, paths.is_test),
    );

    let key = normalize_base_key(&state.normalized_base_url());
    let direct_ok_ms = direct.ok.then_some(direct.total_ms).flatten();
    let system_ok_ms = (system_proxy_probe.configured
        && system_proxy_probe.ok
        && !proxy_cfg.snapshot.target_bypassed_by_rule
        && proxy_cfg.snapshot.effective_proxy_source != "pac")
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
    let resolved_addrs: Vec<SocketAddr> =
        match tokio::time::timeout(DIAG_DNS_TIMEOUT, lookup_host((host.as_str(), port))).await {
            Ok(Ok(iter)) => iter.collect(),
            Ok(Err(err)) => {
                let elapsed = dns_start.elapsed().as_millis() as u64;
                return RouteProbeResult {
                    route: "direct".to_string(),
                    configured: true,
                    ok: false,
                    http_status: None,
                    dns_ms: Some(elapsed),
                    tcp_ms: None,
                    ttfb_ms: None,
                    total_ms: Some(elapsed),
                    error_category: ProbeErrorCategory::DnsError,
                    error_detail: Some(sanitize_diagnostic_text(&format!("DNS 解析失败: {err}"))),
                    proxy_endpoint: None,
                };
            }
            Err(_) => {
                let elapsed = dns_start.elapsed().as_millis() as u64;
                return RouteProbeResult {
                    route: "direct".to_string(),
                    configured: true,
                    ok: false,
                    http_status: None,
                    dns_ms: Some(elapsed),
                    tcp_ms: None,
                    ttfb_ms: None,
                    total_ms: Some(elapsed),
                    error_category: ProbeErrorCategory::DnsError,
                    error_detail: Some("DNS 解析超时".to_string()),
                    proxy_endpoint: None,
                };
            }
        };
    let dns_ms = Some(dns_start.elapsed().as_millis() as u64);

    // Stage 2: Concurrent TCP connect to up to 2 resolved IPs; short-circuit immediately if all fail
    // so blackholed direct links never suffer double-timeout (Stage 2 + Stage 3 reqwest).
    let tcp_start = Instant::now();
    let mut tcp_ok_ms: Option<u64> = None;
    let mut tcp_timed_out = false;
    let mut tcp_err_msg: Option<String> = None;
    let mut tcp_tasks = tokio::task::JoinSet::new();
    for &addr in resolved_addrs.iter().take(2) {
        tcp_tasks.spawn(async move {
            tokio::time::timeout(DIAG_TCP_TIMEOUT, TcpStream::connect(addr)).await
        });
    }
    while let Some(joined) = tcp_tasks.join_next().await {
        match joined {
            Ok(Ok(Ok(_))) => {
                tcp_ok_ms = Some(tcp_start.elapsed().as_millis() as u64);
                tcp_tasks.abort_all();
                break;
            }
            Ok(Ok(Err(e))) => tcp_err_msg = Some(e.to_string()),
            Ok(Err(_)) => {
                tcp_timed_out = true;
                tcp_err_msg = Some("直连 TCP 建连超时（可能是运营商丢包或代理 TUN 模式劫持）".to_string());
            }
            Err(_) => {}
        }
    }

    if tcp_ok_ms.is_none() && !resolved_addrs.is_empty() {
        let total = dns_start.elapsed().as_millis() as u64;
        return RouteProbeResult {
            route: "direct".to_string(),
            configured: true,
            ok: false,
            http_status: None,
            dns_ms,
            tcp_ms: None,
            ttfb_ms: None,
            total_ms: Some(total),
            error_category: if tcp_timed_out {
                ProbeErrorCategory::Timeout
            } else {
                ProbeErrorCategory::ConnectError
            },
            error_detail: Some(sanitize_diagnostic_text(
                tcp_err_msg
                    .as_deref()
                    .unwrap_or("无法建立直连 TCP 连接"),
            )),
            proxy_endpoint: None,
        };
    }

    // Stage 3: Full HTTP GET /api/status via direct client (no_proxy)
    let client = match Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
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

    // PAC-only OS config: reqwest does not execute PAC JS scripts; avoid mislabeling a direct call as proxy.
    if proxy_cfg.snapshot.effective_proxy_source == "pac"
        && proxy_cfg.raw_effective_proxy_url.is_none()
    {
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
            error_detail: Some(
                "当前系统仅配置了 PAC 自动脚本，桌面端 HTTP 客户端不执行 PAC 脚本（请在代理软件或浏览器侧配置 *.shiroha.tech 绕过）"
                    .to_string(),
            ),
            proxy_endpoint: proxy_cfg.snapshot.pac_url.clone(),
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
            let detail = if !ok {
                Some(format!("经代理请求返回 HTTP {status}"))
            } else if proxy_cfg.snapshot.target_bypassed_by_rule {
                Some("目标域名已命中系统代理绕过规则（实际走直连）".to_string())
            } else {
                None
            };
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
                error_detail: detail,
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
            "直连请求超时（可能是运营商链路抖动或代理 TUN 虚拟网卡接管）".to_string()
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

fn format_utc_now_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (hour, min, sec) = (rem / 3600, (rem % 3600) / 60, rem % 60);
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
