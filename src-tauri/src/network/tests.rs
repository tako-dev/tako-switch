use super::sanitize::sanitize_diagnostic_text_with_username;
use super::*;
use crate::config::ProxyMode;
use std::time::Duration;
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
    assert!(host_matches_bypass_list(
        "tako.shiroha.tech",
        &parsed.bypass_list
    ));
    assert!(!host_matches_bypass_list("chatgpt.com", &parsed.bypass_list));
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
    assert_eq!(multi.https_proxy.as_deref(), Some("http://127.0.0.1:7891"));
    assert_eq!(
        multi.socks_proxy.as_deref(),
        Some("socks5://127.0.0.1:7892")
    );

    let disabled = parse_windows_internet_settings(false, Some("127.0.0.1:7890"), None, None);
    assert!(!disabled.enabled);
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
    assert_eq!(verdict.recommended_mode, Some(ProxyMode::System));
}

#[test]
fn verdict_dead_proxy_port_and_tun_mode_hints_are_actionable() {
    let sys_dead = SystemProxySnapshot {
        enabled: true,
        effective_proxy_url: Some("http://127.0.0.1:7897".to_string()),
        effective_proxy_source: "os_https".to_string(),
        proxy_host_port: Some("127.0.0.1:7897".to_string()),
        port_reachable: Some(false),
        is_dead_port: true,
        ..Default::default()
    };
    let direct_ok = RouteProbeResult {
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
    let proxy_dead = RouteProbeResult {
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
    let v_dead = analyze_diagnostics(ProxyMode::System, &sys_dead, &direct_ok, &proxy_dead);
    assert_eq!(v_dead.code, "dead_proxy_port");
    assert!(v_dead.detail.contains("清理系统代理或重启代理软件"));

    // Slow direct with no OS HTTP proxy configured -> warns about TUN virtual NIC mode & offers *.shiroha.tech rule.
    let sys_none = SystemProxySnapshot::default();
    let direct_slow = RouteProbeResult {
        total_ms: Some(3200),
        ..direct_ok
    };
    let proxy_none = RouteProbeResult {
        route: "system".to_string(),
        configured: false,
        ok: false,
        http_status: None,
        dns_ms: None,
        tcp_ms: None,
        ttfb_ms: None,
        total_ms: None,
        error_category: ProbeErrorCategory::NoProxyConfigured,
        error_detail: None,
        proxy_endpoint: None,
    };
    let v_tun = analyze_diagnostics(ProxyMode::Auto, &sys_none, &direct_slow, &proxy_none);
    assert_eq!(v_tun.code, "direct_slow_possible_tun");
    assert!(v_tun.detail.contains("TUN"));
    assert!(v_tun
        .actions
        .iter()
        .any(|a| a.kind == DiagnosticActionKind::CopyBypassRule));
}

#[test]
fn sanitizer_blocks_quoted_json_jwts_forward_slash_paths_and_os_username() {
    let raw = concat!(
        r#"token="secret123" password='hunter2' {"token": "json_secret_99", "api_key": "my_api_secret"} "#,
        "C:/Users/bob/project C:\\Users\\david\\AppData /Users/charlie/work ",
        "Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.sig123456 ",
        "cr_live_secret_123456 sk-proj-99999999 eo_secret_987654 ghp_1234567890abcdef github_pat_1234567890abcd ",
        "http://alice:pw123@127.0.0.1:7890 host_user=zoe_dev_mac"
    );
    let scrubbed = sanitize_diagnostic_text_with_username(raw, Some("zoe_dev_mac"));
    for forbidden in [
        "secret123",
        "hunter2",
        "json_secret_99",
        "my_api_secret",
        "bob",
        "david",
        "charlie",
        "eyJhbGciOiJIUzI1NiJ9",
        "cr_live_secret_123456",
        "sk-proj-99999999",
        "eo_secret_987654",
        "ghp_1234567890abcdef",
        "github_pat_1234567890abcd",
        "alice:pw123@",
        "zoe_dev_mac",
    ] {
        assert!(
            !scrubbed.contains(forbidden),
            "scrubbed text leaked `{forbidden}`: {scrubbed}"
        );
    }
}

#[tokio::test]
async fn dead_port_detection_catches_closed_loopback_port() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_port = listener.local_addr().unwrap().port();
    drop(listener);
    assert!(probe_tcp_endpoint("127.0.0.1", closed_port, Duration::from_millis(800))
        .await
        .is_err());

    let alive = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let alive_port = alive.local_addr().unwrap().port();
    let accept_task = tokio::spawn(async move {
        let _ = alive.accept().await;
    });
    assert!(probe_tcp_endpoint("127.0.0.1", alive_port, Duration::from_millis(800))
        .await
        .is_ok());
    accept_task.abort();
}

#[tokio::test]
async fn auto_route_probe_picks_healthy_faster_route_on_loopback() {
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
    assert!(d_ms.unwrap() < s_ms.unwrap());
    direct_srv.abort();
    slow_proxy_srv.abort();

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
