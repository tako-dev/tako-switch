//! Regression tests for installer download routing in default `Auto` proxy mode.
//!
//! Overseas download origins (e.g. `downloads.claude.ai`, `github.com`) do not expose the
//! Tako `/api/status` probe endpoint, so the auto route probe observes non-2xx on both direct
//! and system-proxy routes and historically chose `Direct` (`no_proxy`). These tests exercise
//! the real production routing path (`download_artifact_to_path` -> route-aware client
//! construction -> auto probe -> fallback retry) with loopback mock servers and a real proxy
//! listener, without injecting a stubbed client factory.

use std::ffi::OsString;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tako_switch_lib::config::{read_switch_state, save_switch_state, AppPaths, ProxyMode};
use tako_switch_lib::installer::download_artifact_to_path;
use tako_switch_lib::manifest::PlatformArtifact;
use tako_switch_lib::network::invalidate_auto_route_cache;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex as AsyncMutex;

const PROXY_ENV_KEYS: [&str; 9] = [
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

static ENV_LOCK: AsyncMutex<()> = AsyncMutex::const_new(());

struct ProxyEnvGuard {
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl ProxyEnvGuard {
    fn new() -> Self {
        let saved = PROXY_ENV_KEYS
            .iter()
            .map(|k| (*k, std::env::var_os(k)))
            .collect();
        for key in PROXY_ENV_KEYS {
            std::env::remove_var(key);
        }
        Self { saved }
    }

    fn set_proxy(&self, address: std::net::SocketAddr) {
        let url = format!("http://{address}");
        std::env::set_var("HTTP_PROXY", &url);
        std::env::set_var("HTTPS_PROXY", &url);
        std::env::set_var("NO_PROXY", "example.invalid");
    }
}

impl Drop for ProxyEnvGuard {
    fn drop(&mut self) {
        for key in PROXY_ENV_KEYS {
            std::env::remove_var(key);
        }
        for (key, value) in &self.saved {
            if let Some(val) = value {
                std::env::set_var(key, val);
            }
        }
        invalidate_auto_route_cache();
    }
}

async fn read_request_head(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        match tokio::time::timeout(Duration::from_secs(2), sock.read(&mut chunk)).await {
            Ok(Ok(0)) | Err(_) | Ok(Err(_)) => break,
            Ok(Ok(n)) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 16 * 1024 {
                    break;
                }
            }
        }
    }
    String::from_utf8_lossy(&buf).to_string()
}

fn http_response(status: &str, body: &[u8], extra_headers: &[(&str, String)]) -> Vec<u8> {
    let mut head = format!("HTTP/1.1 {status}\r\n");
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

fn request_target(request: &str) -> String {
    request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or_default()
        .to_string()
}

/// Mock origin server for a domestic mirror. `/api/status` is 2xx (healthy direct route) and
/// range probes for `/domestic.zip` succeed directly after a deliberate delay. When
/// `fail_full_download` is set, the non-range package request returns 502 so the installer must
/// fall back to the overseas mirror regardless of which route wins the throughput ranking.
async fn spawn_domestic_origin(
    payload: Vec<u8>,
    fail_full_download: bool,
) -> (
    std::net::SocketAddr,
    Arc<AtomicUsize>,
    Arc<Mutex<Vec<String>>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let count_srv = count.clone();
    let requests_srv = requests.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let payload = payload.clone();
            let count = count_srv.clone();
            let requests = requests_srv.clone();
            tokio::spawn(async move {
                let req = read_request_head(&mut sock).await;
                let target = request_target(&req);
                let is_range_probe = req.to_ascii_lowercase().contains("range:");
                count.fetch_add(1, Ordering::SeqCst);
                requests.lock().unwrap().push(req);
                let response = if target.contains("/api/status") {
                    http_response("200 OK", b"{}", &[])
                } else if fail_full_download && !is_range_probe {
                    http_response("502 Bad Gateway", b"mirror down", &[])
                } else {
                    tokio::time::sleep(Duration::from_millis(700)).await;
                    http_response(
                        "200 OK",
                        &payload,
                        &[("Accept-Ranges", "bytes".to_string())],
                    )
                };
                let _ = sock.write_all(&response).await;
                let _ = sock.flush().await;
            });
        }
    });
    (addr, count, requests)
}

/// Mock HTTP proxy listener. Absolute-form requests are parsed by path:
/// `/api/status` returns 404 (non-2xx), package paths return the payload.
async fn spawn_mock_proxy(
    payload: Vec<u8>,
) -> (
    std::net::SocketAddr,
    Arc<Mutex<Vec<String>>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let requests_srv = requests.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let payload = payload.clone();
            let requests = requests_srv.clone();
            tokio::spawn(async move {
                let req = read_request_head(&mut sock).await;
                let target = request_target(&req);
                requests.lock().unwrap().push(req);
                let response = if target.contains("/api/status") {
                    http_response("404 Not Found", b"not found", &[])
                } else if target.ends_with(".zip") {
                    http_response(
                        "200 OK",
                        &payload,
                        &[("Accept-Ranges", "bytes".to_string())],
                    )
                } else {
                    http_response("404 Not Found", b"not found", &[])
                };
                let _ = sock.write_all(&response).await;
                let _ = sock.flush().await;
            });
        }
    });
    (addr, requests)
}

async fn closed_loopback_addr() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    addr
}

fn artifact(url: String, fallback_url: Option<String>, size: u64) -> PlatformArtifact {
    PlatformArtifact {
        url,
        fallback_url,
        version: Some("19.39161.8".into()),
        sha256: None,
        sha512: None,
        size: Some(size),
        install_type: "zip".into(),
        app_bundle_name: None,
        silent_args: None,
        package_family_name: None,
    }
}

fn has_package_request(requests: &[String], needle: &str) -> bool {
    requests.iter().any(|req| {
        let lower = req.to_ascii_lowercase();
        let target = request_target(req);
        target.contains(needle) && !lower.contains("range:")
    })
}

#[tokio::test]
async fn auto_mode_overseas_download_retries_direct_failure_through_system_proxy() {
    let _env_lock = ENV_LOCK.lock().await;
    let env = ProxyEnvGuard::new();
    let payload: Vec<u8> = (0..96 * 1024).map(|i| (i % 251) as u8).collect();

    let (domestic_addr, domestic_count, domestic_requests) =
        spawn_domestic_origin(payload.clone(), true).await;
    let (proxy_addr, proxy_requests) = spawn_mock_proxy(payload.clone()).await;
    env.set_proxy(proxy_addr);

    let tmp = TempDir::new().unwrap();
    // `for_sandbox` keeps all state inside the temp dir while letting the real production
    // auto-route probe run (is_test = false), matching a real user in default Auto mode.
    let paths = AppPaths::for_sandbox(tmp.path());
    let mut state = read_switch_state(&paths);
    state.set_proxy_mode(ProxyMode::Auto);
    save_switch_state(&paths, &state).unwrap();
    invalidate_auto_route_cache();

    let overseas_addr = closed_loopback_addr().await;
    let domestic_url = format!("http://{domestic_addr}/domestic.zip");
    let overseas_url = format!("http://{overseas_addr}/overseas.zip");

    let dest = tmp.path().join("downloads").join("Claude.zip");
    let art = artifact(
        domestic_url.clone(),
        Some(overseas_url.clone()),
        payload.len() as u64,
    );
    let metrics = download_artifact_to_path(&paths, &art, &dest)
        .await
        .expect("Auto mode must retry overseas direct failure through the system proxy");

    assert_eq!(metrics.bytes, payload.len() as u64);
    assert_eq!(std::fs::read(&dest).unwrap(), payload);

    let domestic_reqs = domestic_requests.lock().unwrap().clone();
    assert!(
        domestic_reqs
            .iter()
            .any(|req| request_target(req).contains("/domestic.zip")),
        "domestic mirror must be probed directly: {domestic_reqs:?}"
    );
    assert!(
        domestic_reqs
            .iter()
            .any(|req| request_target(req).contains("/api/status")),
        "domestic origin /api/status must be probed directly: {domestic_reqs:?}"
    );
    assert!(domestic_count.load(Ordering::SeqCst) >= 1);

    let proxy_reqs = proxy_requests.lock().unwrap().clone();
    assert!(
        proxy_reqs.iter().any(|req| {
            request_target(req).contains("/api/status")
                && request_target(req).contains(&overseas_addr.to_string())
        }),
        "overseas /api/status must be probed through the system proxy and get non-2xx: {proxy_reqs:?}"
    );
    assert!(
        has_package_request(&proxy_reqs, "/overseas.zip"),
        "final overseas installer package request must reach the proxy listener: {proxy_reqs:?}"
    );
    assert!(
        !proxy_reqs
            .iter()
            .any(|req| request_target(req).contains("/domestic.zip")),
        "domestic download must stay direct and never be sent through the proxy: {proxy_reqs:?}"
    );
}

#[tokio::test]
async fn auto_mode_domestic_download_stays_direct_without_proxy_retry() {
    let _env_lock = ENV_LOCK.lock().await;
    let env = ProxyEnvGuard::new();
    let payload: Vec<u8> = (0..32 * 1024).map(|i| (i % 239) as u8).collect();

    let (domestic_addr, _domestic_count, _domestic_requests) =
        spawn_domestic_origin(payload.clone(), false).await;
    let (proxy_addr, proxy_requests) = spawn_mock_proxy(payload.clone()).await;
    env.set_proxy(proxy_addr);

    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::for_sandbox(tmp.path());
    let mut state = read_switch_state(&paths);
    state.set_proxy_mode(ProxyMode::Auto);
    save_switch_state(&paths, &state).unwrap();
    invalidate_auto_route_cache();

    let dest = tmp.path().join("domestic.zip");
    let art = artifact(
        format!("http://{domestic_addr}/domestic.zip"),
        None,
        payload.len() as u64,
    );
    let metrics = download_artifact_to_path(&paths, &art, &dest)
        .await
        .expect("domestic direct download must succeed in Auto mode");
    assert_eq!(metrics.bytes, payload.len() as u64);
    assert_eq!(std::fs::read(&dest).unwrap(), payload);

    let proxy_reqs = proxy_requests.lock().unwrap().clone();
    assert!(
        !proxy_reqs
            .iter()
            .any(|req| request_target(req).contains("/domestic.zip")),
        "domestic download must not be routed through the system proxy: {proxy_reqs:?}"
    );
}

#[tokio::test]
async fn auto_mode_overseas_only_download_reaches_proxy_listener() {
    let _env_lock = ENV_LOCK.lock().await;
    let env = ProxyEnvGuard::new();
    let payload: Vec<u8> = (0..48 * 1024).map(|i| (i % 233) as u8).collect();

    let (proxy_addr, proxy_requests) = spawn_mock_proxy(payload.clone()).await;
    env.set_proxy(proxy_addr);

    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::for_sandbox(tmp.path());
    let mut state = read_switch_state(&paths);
    state.set_proxy_mode(ProxyMode::Auto);
    save_switch_state(&paths, &state).unwrap();
    invalidate_auto_route_cache();

    let overseas_addr = closed_loopback_addr().await;
    let dest = tmp.path().join("overseas.zip");
    let art = artifact(
        format!("http://{overseas_addr}/overseas.zip"),
        None,
        payload.len() as u64,
    );
    let metrics = download_artifact_to_path(&paths, &art, &dest)
        .await
        .expect("overseas download must succeed via system proxy retry in Auto mode");
    assert_eq!(metrics.bytes, payload.len() as u64);
    assert_eq!(std::fs::read(&dest).unwrap(), payload);

    let proxy_reqs = proxy_requests.lock().unwrap().clone();
    assert!(
        has_package_request(&proxy_reqs, "/overseas.zip"),
        "final overseas installer package request must reach the proxy listener: {proxy_reqs:?}"
    );
}
