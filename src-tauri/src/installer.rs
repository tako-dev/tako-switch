use crate::adapters::{get_adapter, AppId, AppMode, AppSnapshot, InstallInfo, snapshot_app};
use crate::config::AppPaths;
use crate::manifest::PlatformArtifact;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};
use std::fs;
use std::future::Future;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProgressEvent {
    pub app_id: AppId,
    pub stage: String,
    pub percent: u8,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallOutcome {
    pub app_id: AppId,
    pub mode_reapplied: AppMode,
    pub snapshot: AppSnapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_route: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_speed_kbps: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct DownloadMetrics {
    pub route: String,
    pub bytes: u64,
    pub duration_ms: u64,
    pub speed_kbps: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallError {
    pub message: String,
    pub stage: &'static str,
    pub route: Option<String>,
    pub exit_code: Option<i32>,
    pub handoff: bool,
}

impl InstallError {
    pub fn new(stage: &'static str, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            stage,
            route: None,
            exit_code: None,
            handoff: false,
        }
    }

    pub fn with_route(mut self, route: impl Into<String>) -> Self {
        let r = route.into();
        if !r.trim().is_empty() {
            self.route = Some(r);
        }
        self
    }

    pub fn with_exit_code(mut self, exit_code: Option<i32>) -> Self {
        self.exit_code = exit_code;
        self
    }

    pub fn with_handoff(mut self, handoff: bool) -> Self {
        self.handoff = handoff;
        self
    }

    pub fn is_cancelled(&self) -> bool {
        self.message == "已取消下载"
    }
}

pub fn is_external_installer_handoff_message(message: &str) -> bool {
    message.contains("Windows 原生安装窗口")
        || message.contains("手动安装")
        || message.contains("MSIX 安装等待超时")
}

pub fn build_install_failure_location(app_id: AppId, err: &InstallError) -> String {
    format!("installer:{}:{}", app_id.as_str(), err.stage)
}

pub fn build_install_failure_telemetry(
    app_id: AppId,
    err: &InstallError,
) -> (serde_json::Value, serde_json::Value) {
    let mut props = serde_json::json!({
        "stage": err.stage,
        "error": err.message,
    });
    let mut ctx = serde_json::json!({
        "app_id": app_id.as_str(),
        "stage": err.stage,
    });
    if let Some(ref route) = err.route {
        props["route"] = serde_json::json!(route);
        ctx["route"] = serde_json::json!(route);
    }
    if let Some(code) = err.exit_code {
        props["exit_code"] = serde_json::json!(code);
        ctx["exit_code"] = serde_json::json!(code);
    }
    if err.handoff {
        props["handoff"] = serde_json::json!(true);
        ctx["handoff"] = serde_json::json!(true);
    }
    (props, ctx)
}

fn emit_progress(
    app: Option<&AppHandle>,
    app_id: AppId,
    stage: &str,
    percent: u8,
    message: impl Into<String>,
) {
    if let Some(handle) = app {
        let _ = handle.emit(
            "install-progress",
            InstallProgressEvent {
                app_id,
                stage: stage.to_string(),
                percent,
                message: message.into(),
            },
        );
    }
}

fn verify_digests(file_path: &Path, artifact: &PlatformArtifact) -> Result<(), String> {
    if artifact.sha256.is_none() && artifact.sha512.is_none() {
        return Ok(());
    }
    let bytes = fs::read(file_path)
        .map_err(|e| format!("读取下载包以校验哈希失败: {e}"))?;

    if let Some(expected) = artifact.sha256.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let actual = hex::encode(Sha256::digest(&bytes));
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(format!("安装包 SHA-256 校验失败: 期望 {expected}，实际 {actual}"));
        }
    }

    if let Some(expected) = artifact.sha512.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let digest = Sha512::digest(&bytes);
        let actual_hex = hex::encode(digest);
        let actual_b64 = STANDARD.encode(digest);
        if !actual_hex.eq_ignore_ascii_case(expected) && actual_b64 != expected {
            return Err("安装包 SHA-512 校验失败".to_string());
        }
    }

    Ok(())
}

fn format_eta(secs: u64) -> String {
    if secs < 60 {
        format!("约 {secs}s")
    } else {
        format!("约 {}m{}s", secs / 60, secs % 60)
    }
}

fn route_display_label(url: &str) -> &'static str {
    let lower = url.to_ascii_lowercase();
    if lower.contains("dl.lven.asia") || lower.contains("dogedns") {
        "国内加速"
    } else if lower.contains("myqcloud.com") {
        "腾讯云 COS"
    } else if lower.contains("oss-cn-") || lower.contains("aliyuncs.com") {
        "国内 OSS"
    } else if lower.contains("github.com") || lower.contains("githubusercontent.com") {
        "GitHub"
    } else {
        "官方源"
    }
}

const DOWNLOAD_STALL_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_SAME_SOURCE_RESUME_ATTEMPTS: u8 = 2;

#[derive(Debug, Clone, Copy)]
struct DownloadTuning {
    stall_timeout: Duration,
    max_resume_attempts: u8,
}

impl Default for DownloadTuning {
    fn default() -> Self {
        Self {
            stall_timeout: DOWNLOAD_STALL_TIMEOUT,
            max_resume_attempts: MAX_SAME_SOURCE_RESUME_ATTEMPTS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DownloadClientPurpose {
    Probe,
    Download,
}

/// Build HTTP clients whose proxy route is resolved independently for `url`'s own origin.
/// Each candidate download source must get its own client: a domestic mirror may resolve to
/// `Direct` (no_proxy) while the overseas fallback needs the system proxy. In `Auto` mode a
/// system-proxy fallback client is also returned when a live proxy is available, so a direct
/// connect failure on a non-Tako download origin can be retried through the proxy.
async fn build_route_aware_download_client_for_paths(
    paths: &AppPaths,
    purpose: DownloadClientPurpose,
    url: String,
) -> Result<crate::network::DownloadRouteClients, String> {
    let builder = || match purpose {
        DownloadClientPurpose::Probe => Client::builder()
            .connect_timeout(Duration::from_millis(2500))
            .timeout(Duration::from_millis(3800)),
        DownloadClientPurpose::Download => Client::builder()
            .connect_timeout(Duration::from_secs(12))
            .timeout(Duration::from_secs(600)),
    };
    crate::network::build_route_aware_download_clients(paths, builder, &url)
        .await
        .or_else(|_| {
            builder()
                .no_proxy()
                .build()
                .map(crate::network::DownloadRouteClients::direct_only)
                .map_err(|e| e.to_string())
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ContentRange {
    start: u64,
    end: u64,
    total: Option<u64>,
}

fn parse_content_range(value: &str) -> Option<ContentRange> {
    let rest = value.trim().strip_prefix("bytes")?.trim_start();
    let (range_part, total_part) = rest.split_once('/')?;
    let (start_s, end_s) = range_part.trim().split_once('-')?;
    let start = start_s.trim().parse::<u64>().ok()?;
    let end = end_s.trim().parse::<u64>().ok()?;
    if end < start {
        return None;
    }
    let total_raw = total_part.trim();
    let total = if total_raw == "*" {
        None
    } else {
        Some(total_raw.parse::<u64>().ok()?)
    };
    Some(ContentRange { start, end, total })
}

fn response_accepts_ranges(headers: &reqwest::header::HeaderMap) -> bool {
    headers
        .get(reqwest::header::ACCEPT_RANGES)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("bytes"))
}

async fn fetch_full_download_response(
    client: &Client,
    url: &str,
) -> Result<reqwest::Response, String> {
    let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    Ok(resp)
}

fn reset_download_file_for_full_response(
    full_resp: reqwest::Response,
    dest_path: &Path,
    artifact: &PlatformArtifact,
    route_label: &'static str,
) -> Result<(fs::File, Option<u64>, bool, reqwest::Response), InstallError> {
    let new_total = full_resp.content_length().or(artifact.size);
    let new_accept = response_accepts_ranges(full_resp.headers());
    let out = fs::File::create(dest_path).map_err(|e| {
        InstallError::new(
            "download",
            format!("创建临时安装包 {} 失败: {e}", dest_path.display()),
        )
        .with_route(route_label)
    })?;
    Ok((out, new_total, new_accept, full_resp))
}

/// Probe a single candidate URL by fetching up to 256 KiB (via `Range: bytes=0-262143`)
/// so we measure real connection + TLS + TTFB + actual download throughput instead of just HEAD.
/// When the primary route fails to send at all (e.g. direct is blocked) and `Auto` provided a
/// system-proxy fallback, retry the probe once through the proxy.
async fn probe_download_speed(clients: &crate::network::DownloadRouteClients, url: &str) -> Option<f64> {
    const PROBE_CAP_BYTES: usize = 256 * 1024;
    let started = Instant::now();
    let send_probe = |client: &Client| {
        client
            .get(url)
            .header(reqwest::header::RANGE, "bytes=0-262143")
            .send()
    };
    let resp = match send_probe(&clients.primary).await {
        Ok(resp) => resp,
        Err(_primary_err) => {
            let fallback = clients.system_fallback.as_ref()?;
            match send_probe(fallback).await {
                Ok(resp) => resp,
                Err(_) => return None,
            }
        }
    };
    if !resp.status().is_success() {
        return None;
    }

    let mut stream = resp.bytes_stream();
    let mut received: usize = 0;
    while received < PROBE_CAP_BYTES {
        match tokio::time::timeout(Duration::from_millis(1800), stream.next()).await {
            Ok(Some(Ok(chunk))) => {
                received = received.saturating_add(chunk.len());
            }
            Ok(None) => break,
            _ => break,
        }
    }
    if received == 0 {
        return None;
    }
    let elapsed = started.elapsed().as_secs_f64().max(0.001);
    Some(received as f64 / elapsed)
}

/// Concurrently probe multiple candidate download URLs and return them ordered fastest-first.
/// Healthy routes are ranked by measured throughput (bytes/sec); unreachable or timed-out routes
/// are placed at the end in their original order as last-resort fallbacks.
pub async fn rank_fastest_download_urls(
    paths: &AppPaths,
    urls: Vec<String>,
) -> Vec<(String, Option<f64>)> {
    let paths = paths.clone();
    rank_fastest_download_urls_with(urls, move |url| {
        let paths = paths.clone();
        async move {
            build_route_aware_download_client_for_paths(
                &paths,
                DownloadClientPurpose::Probe,
                url,
            )
            .await
        }
    })
    .await
}

async fn rank_fastest_download_urls_with<F, Fut>(
    urls: Vec<String>,
    make_client: F,
) -> Vec<(String, Option<f64>)>
where
    F: Fn(String) -> Fut + Clone + Send + 'static,
    Fut: Future<Output = Result<crate::network::DownloadRouteClients, String>> + Send + 'static,
{
    if urls.len() <= 1 {
        return urls.into_iter().map(|u| (u, None)).collect();
    }

    let mut set = tokio::task::JoinSet::new();
    for (idx, url) in urls.iter().enumerate() {
        let url_owned = url.clone();
        let make_client = make_client.clone();
        set.spawn(async move {
            let speed = match make_client(url_owned.clone()).await {
                Ok(clients) => probe_download_speed(&clients, &url_owned).await,
                Err(_) => None,
            };
            (idx, url_owned, speed)
        });
    }

    let mut probed: Vec<(usize, String, Option<f64>)> = Vec::with_capacity(urls.len());
    while let Some(res) = set.join_next().await {
        if let Ok(item) = res {
            probed.push(item);
        }
    }

    probed.sort_by(|a, b| match (a.2, b.2) {
        (Some(sa), Some(sb)) => sb
            .partial_cmp(&sa)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.0.cmp(&b.0),
    });

    probed.into_iter().map(|(_, u, s)| (u, s)).collect()
}

async fn download_artifact(
    app: Option<&AppHandle>,
    paths: &AppPaths,
    app_id: AppId,
    artifact: &PlatformArtifact,
    dest_path: &Path,
    cancel_flag: Option<&Arc<AtomicBool>>,
) -> Result<DownloadMetrics, InstallError> {
    download_artifact_with_progress(
        paths,
        artifact,
        dest_path,
        cancel_flag,
        |stage, percent, msg| {
            emit_progress(app, app_id, stage, percent, msg);
        },
    )
    .await
}

/// Download a single platform artifact to `dest_path` using the production route-aware
/// client selection (exposed for integration tests and diagnostics).
pub async fn download_artifact_to_path(
    paths: &AppPaths,
    artifact: &PlatformArtifact,
    dest_path: &Path,
) -> Result<DownloadMetrics, InstallError> {
    download_artifact_with_progress(paths, artifact, dest_path, None, |_, _, _| {}).await
}

async fn download_artifact_with_progress(
    paths: &AppPaths,
    artifact: &PlatformArtifact,
    dest_path: &Path,
    cancel_flag: Option<&Arc<AtomicBool>>,
    mut on_progress: impl FnMut(&str, u8, String),
) -> Result<DownloadMetrics, InstallError> {
    let raw_urls = collect_candidate_download_urls(artifact);
    let ranked_urls = if raw_urls.len() > 1 {
        on_progress(
            "downloading",
            1,
            "正在自动测速，选择最快下载线路...".to_string(),
        );
        rank_fastest_download_urls(paths, raw_urls).await
    } else {
        raw_urls.into_iter().map(|u| (u, None)).collect()
    };
    download_ranked_urls_with(
        artifact,
        dest_path,
        cancel_flag,
        on_progress,
        DownloadTuning::default(),
        ranked_urls,
        |url| {
            build_route_aware_download_client_for_paths(
                paths,
                DownloadClientPurpose::Download,
                url,
            )
        },
    )
    .await
}

fn collect_candidate_download_urls(artifact: &PlatformArtifact) -> Vec<String> {
    let mut raw_urls = vec![artifact.url.clone()];
    if let Some(fb) = artifact
        .fallback_url
        .as_ref()
        .filter(|u| !u.is_empty() && *u != &artifact.url)
    {
        raw_urls.push(fb.clone());
    }
    raw_urls
}

async fn download_ranked_urls_with<F, Fut>(
    artifact: &PlatformArtifact,
    dest_path: &Path,
    cancel_flag: Option<&Arc<AtomicBool>>,
    mut on_progress: impl FnMut(&str, u8, String),
    tuning: DownloadTuning,
    ranked_urls: Vec<(String, Option<f64>)>,
    make_client: F,
) -> Result<DownloadMetrics, InstallError>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Result<crate::network::DownloadRouteClients, String>>,
{
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| InstallError::new("download", format!("创建下载缓存目录失败: {e}")))?;
    }

    let is_cancelled = || {
        cancel_flag
            .map(|f| f.load(Ordering::Relaxed))
            .unwrap_or(false)
    };

    let mut attempt_errors: Vec<String> = Vec::new();
    let mut attempted_routes: Vec<&'static str> = Vec::new();
    for (route_idx, (url, probed_bps)) in ranked_urls.into_iter().enumerate() {
        if is_cancelled() {
            let _ = fs::remove_file(dest_path);
            on_progress("cancelled", 0, "已取消下载".to_string());
            return Err(InstallError::new("download", "已取消下载"));
        }

        let route_label = route_display_label(&url);
        if !attempted_routes.contains(&route_label) {
            attempted_routes.push(route_label);
        }
        let connect_msg = if route_idx > 0 {
            format!("正在切换备用线路（{route_label}）...")
        } else if probed_bps.is_some() {
            format!("已自动选定最快线路（{route_label}），正在开始下载...")
        } else {
            format!("正在连接下载源（{route_label}）...")
        };
        on_progress("downloading", 1, connect_msg);

        // Resolve route/client per candidate URL so fallback mirrors never inherit the
        // primary mirror's proxy policy.
        let clients = match make_client(url.clone()).await {
            Ok(c) => c,
            Err(e) => {
                attempt_errors.push(format!("{route_label} ({url}): 创建下载客户端失败: {e}"));
                continue;
            }
        };
        let mut active_client: &Client = &clients.primary;
        let resp = match clients.primary.get(&url).send().await {
            Ok(r) => r,
            Err(primary_err) => {
                // In Auto mode a non-2xx /api/status probe leaves overseas origins on Direct;
                // if the direct transfer cannot even be sent, retry the same candidate URL once
                // through the system proxy before giving up on this route.
                let Some(fallback) = clients.system_fallback.as_ref() else {
                    attempt_errors.push(format!("{route_label} ({url}): {primary_err}"));
                    continue;
                };
                match fallback.get(&url).send().await {
                    Ok(r) => {
                        active_client = fallback;
                        r
                    }
                    Err(fallback_err) => {
                        attempt_errors.push(format!(
                            "{route_label} ({url}): 直连失败: {primary_err}；系统代理重试失败: {fallback_err}"
                        ));
                        continue;
                    }
                }
            }
        };
        let resp = match resp.status().is_success() {
            true => resp,
            false => {
                attempt_errors.push(format!(
                    "{route_label} ({url}): HTTP {}",
                    resp.status().as_u16()
                ));
                continue;
            }
        };

        let mut total = resp.content_length().or(artifact.size);
        let mut accept_ranges = response_accepts_ranges(resp.headers());
        let mut out = fs::File::create(dest_path).map_err(|e| {
            InstallError::new(
                "download",
                format!("创建临时安装包 {} 失败: {e}", dest_path.display()),
            )
            .with_route(route_label)
        })?;
        let mut stream = resp.bytes_stream();
        let started_at = Instant::now();
        let mut last_emit = started_at;
        let mut downloaded: u64 = 0;
        let mut last_pct: u8 = 1;
        let mut resume_attempts: u8 = 0;
        let mut route_err: Option<String> = None;

        'stream: loop {
            let mut stream_failure: Option<String> = None;

            loop {
                let chunk_res =
                    match tokio::time::timeout(tuning.stall_timeout, stream.next()).await {
                        Ok(Some(item)) => item,
                        Ok(None) => {
                            if let Some(expected) = total.filter(|&t| t > 0) {
                                if downloaded < expected {
                                    stream_failure = Some(format!(
                                        "下载提前结束（已接收 {} / {} 字节）",
                                        downloaded, expected
                                    ));
                                }
                            }
                            break;
                        }
                        Err(_) => {
                            stream_failure = Some(format!(
                                "下载停滞超时（{} 秒无数据）",
                                tuning.stall_timeout.as_secs().max(1)
                            ));
                            break;
                        }
                    };
                if is_cancelled() {
                    drop(out);
                    let _ = fs::remove_file(dest_path);
                    on_progress("cancelled", 0, "已取消下载".to_string());
                    return Err(InstallError::new("download", "已取消下载").with_route(route_label));
                }
                match chunk_res {
                    Ok(chunk) => {
                        if let Err(e) = out.write_all(&chunk) {
                            stream_failure = Some(format!("写入磁盘失败: {e}"));
                            break;
                        }
                        downloaded += chunk.len() as u64;
                        let elapsed = started_at.elapsed().as_secs_f64().max(0.1);
                        let speed_mb = (downloaded as f64 / 1_048_576.0) / elapsed;
                        let pct = total
                            .filter(|&t| t > 0)
                            .map(|t| ((downloaded.saturating_mul(75)) / t).min(75) as u8)
                            .unwrap_or_else(|| {
                                // Incremental visual movement when server omits Content-Length
                                (1 + ((downloaded / (8 * 1_048_576)).min(70) as u8)).min(72)
                            });
                        let due_time = last_emit.elapsed() >= Duration::from_millis(250);
                        let due_pct = pct >= last_pct.saturating_add(2);
                        let finished = total.is_some_and(|t| t > 0 && downloaded >= t);
                        if due_time || due_pct || finished {
                            last_pct = pct;
                            last_emit = Instant::now();
                            let msg = if let Some(tot) = total.filter(|&t| t > 0) {
                                let rem_bytes = tot.saturating_sub(downloaded) as f64;
                                let bytes_per_sec = (downloaded as f64 / elapsed).max(1.0);
                                let eta_secs = (rem_bytes / bytes_per_sec).round() as u64;
                                format!(
                                    "{route_label} · 已下载 {:.1} / {:.1} MB · {:.1} MB/s · {}",
                                    downloaded as f64 / 1_048_576.0,
                                    tot as f64 / 1_048_576.0,
                                    speed_mb,
                                    format_eta(eta_secs)
                                )
                            } else {
                                format!(
                                    "{route_label} · 已下载 {:.1} MB · {:.1} MB/s",
                                    downloaded as f64 / 1_048_576.0,
                                    speed_mb
                                )
                            };
                            on_progress("downloading", pct, msg);
                        }
                    }
                    Err(e) => {
                        stream_failure = Some(format!("下载中断: {e}"));
                        break;
                    }
                }
            }
            let _ = out.flush();

            let Some(failure) = stream_failure else {
                break 'stream;
            };

            let can_resume = downloaded > 0
                && accept_ranges
                && resume_attempts < tuning.max_resume_attempts
                && !failure.starts_with("写入磁盘失败");
            if !can_resume {
                route_err = Some(failure);
                break 'stream;
            }

            if is_cancelled() {
                drop(out);
                let _ = fs::remove_file(dest_path);
                on_progress("cancelled", 0, "已取消下载".to_string());
                return Err(InstallError::new("download", "已取消下载").with_route(route_label));
            }

            resume_attempts += 1;
            on_progress(
                "downloading",
                last_pct,
                format!(
                    "{route_label} · {failure}，正在从 {:.1} MB 处断点续传（第 {}/{} 次）...",
                    downloaded as f64 / 1_048_576.0,
                    resume_attempts,
                    tuning.max_resume_attempts
                ),
            );

            let range_header = format!("bytes={downloaded}-");
            let resume_resp = match active_client
                .get(&url)
                .header(reqwest::header::RANGE, range_header)
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    route_err = Some(format!("{failure}；断点续传请求失败: {e}"));
                    break 'stream;
                }
            };

            match resume_resp.status() {
                reqwest::StatusCode::PARTIAL_CONTENT => {
                    let parsed = resume_resp
                        .headers()
                        .get(reqwest::header::CONTENT_RANGE)
                        .and_then(|v| v.to_str().ok())
                        .and_then(parse_content_range);
                    match parsed {
                        Some(range) if range.start == downloaded => {
                            if let Some(cr_total) = range.total.filter(|&t| t > 0) {
                                total = Some(cr_total);
                            }
                            stream = resume_resp.bytes_stream();
                            continue 'stream;
                        }
                        _ => {
                            on_progress(
                                "downloading",
                                last_pct,
                                format!(
                                    "{route_label} · 断点续传响应偏移不匹配，已回退全量重新下载..."
                                ),
                            );
                            match fetch_full_download_response(active_client, &url).await {
                                Ok(full_resp) => {
                                    let (new_out, new_total, new_accept, full_resp) =
                                        reset_download_file_for_full_response(
                                            full_resp,
                                            dest_path,
                                            artifact,
                                            route_label,
                                        )?;
                                    out = new_out;
                                    downloaded = 0;
                                    last_pct = 1;
                                    total = new_total;
                                    accept_ranges = new_accept;
                                    stream = full_resp.bytes_stream();
                                    continue 'stream;
                                }
                                Err(e) => {
                                    route_err = Some(format!("{failure}；回退全量重下失败: {e}"));
                                    break 'stream;
                                }
                            }
                        }
                    }
                }
                reqwest::StatusCode::OK => {
                    // Server ignored Range and returned the full payload; reuse its body.
                    let (new_out, new_total, new_accept, full_resp) =
                        reset_download_file_for_full_response(
                            resume_resp,
                            dest_path,
                            artifact,
                            route_label,
                        )?;
                    out = new_out;
                    downloaded = 0;
                    last_pct = 1;
                    total = new_total;
                    accept_ranges = new_accept;
                    stream = full_resp.bytes_stream();
                    continue 'stream;
                }
                status => {
                    on_progress(
                        "downloading",
                        last_pct,
                        format!(
                            "{route_label} · 断点续传被源拒绝（HTTP {}），已回退全量重新下载...",
                            status.as_u16()
                        ),
                    );
                    match fetch_full_download_response(active_client, &url).await {
                        Ok(full_resp) => {
                            let (new_out, new_total, new_accept, full_resp) =
                                reset_download_file_for_full_response(
                                    full_resp,
                                    dest_path,
                                    artifact,
                                    route_label,
                                )?;
                            out = new_out;
                            downloaded = 0;
                            last_pct = 1;
                            total = new_total;
                            accept_ranges = new_accept;
                            stream = full_resp.bytes_stream();
                            continue 'stream;
                        }
                        Err(e) => {
                            route_err = Some(format!(
                                "{failure}；HTTP {} 后回退全量重下失败: {e}",
                                status.as_u16()
                            ));
                            break 'stream;
                        }
                    }
                }
            }
        }

        if let Some(err) = route_err {
            attempt_errors.push(format!("{route_label} ({url}): {err}"));
            let _ = fs::remove_file(dest_path);
            continue;
        }
        let elapsed_ms = started_at.elapsed().as_millis().max(1) as u64;
        let speed_kbps = (downloaded as f64 / 1024.0 / (elapsed_ms as f64 / 1000.0)).round() as u64;
        return Ok(DownloadMetrics {
            route: route_label.to_string(),
            bytes: downloaded,
            duration_ms: elapsed_ms,
            speed_kbps,
        });
    }

    let route_summary = attempted_routes.join(" -> ");
    let error_summary = if attempt_errors.is_empty() {
        "所有候选下载源均未返回可用响应".to_string()
    } else {
        attempt_errors.join(" | ")
    };
    Err(
        InstallError::new("download", format!("下载安装包失败: {error_summary}"))
            .with_route(route_summary),
    )
}

fn infer_filename(app_id: AppId, artifact: &PlatformArtifact) -> String {
    let raw_name = artifact
        .url
        .split('?')
        .next()
        .and_then(|u| u.rsplit('/').next())
        .filter(|s| !s.is_empty() && s.contains('.'))
        .map(str::to_string);
    raw_name.unwrap_or_else(|| format!("{}-installer.{}", app_id.as_str(), artifact.install_type))
}

#[cfg(target_os = "macos")]
fn default_app_bundle_name(app_id: AppId, artifact: &PlatformArtifact) -> String {
    if let Some(name) = artifact.app_bundle_name.as_deref().filter(|s| s.ends_with(".app")) {
        return name.to_string();
    }
    match app_id {
        AppId::DshTako => "DSH Tako.app".to_string(),
        AppId::Codex => "ChatGPT.app".to_string(),
        AppId::Claude => "Claude.app".to_string(),
        AppId::Antigravity => "Antigravity.app".to_string(),
        AppId::WorkBuddy => "WorkBuddy.app".to_string(),
    }
}

#[cfg(target_os = "macos")]
fn find_extracted_app(dir: &Path, expected_name: &str) -> Option<PathBuf> {
    for candidate in [expected_name, "Codex.app"] {
        let direct = dir.join(candidate);
        if direct.exists() {
            return Some(direct);
        }
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) == Some("app") {
            return Some(p);
        }
        if p.is_dir() {
            let nested = p.join(expected_name);
            if nested.exists() {
                return Some(nested);
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn replace_macos_app_bundle(
    src_app: &Path,
    target_app: &Path,
    work_dir: &Path,
) -> Result<(), InstallError> {
    if let Some(parent) = target_app.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            InstallError::new("installer", format!("创建目标目录 {} 失败: {e}", parent.display()))
        })?;
    }
    let backup_old = work_dir.join("previous.app");
    if backup_old.exists() {
        let _ = fs::remove_dir_all(&backup_old);
    }

    let moved_old = if target_app.exists() {
        fs::rename(target_app, &backup_old).map_err(|e| {
            InstallError::new(
                "installer",
                format!(
                    "无法备份旧应用 {} (请确认有写入权限): {e}",
                    target_app.display()
                ),
            )
        })?;
        true
    } else {
        false
    };

    let stage_out = std::process::Command::new("/usr/bin/ditto")
        .arg(src_app)
        .arg(target_app)
        .output();

    match stage_out {
        Ok(out) if out.status.success() => {
            if moved_old {
                let _ = fs::remove_dir_all(&backup_old);
            }
            Ok(())
        }
        Ok(out) => {
            if moved_old && !target_app.exists() {
                let _ = fs::rename(&backup_old, target_app);
            }
            Err(InstallError::new(
                "installer",
                format!("安装 .app 失败: {}", String::from_utf8_lossy(&out.stderr).trim()),
            )
            .with_exit_code(out.status.code()))
        }
        Err(e) => {
            if moved_old && !target_app.exists() {
                let _ = fs::rename(&backup_old, target_app);
            }
            Err(InstallError::new("installer", format!("调用 ditto 失败: {e}")))
        }
    }
}

#[cfg(target_os = "macos")]
fn install_platform_package(
    paths: &AppPaths,
    app_id: AppId,
    package_path: &Path,
    artifact: &PlatformArtifact,
    work_dir: &Path,
) -> Result<(), InstallError> {
    let adapter = get_adapter(app_id);
    let existing = adapter.detect_install(paths);
    let bundle_name = default_app_bundle_name(app_id, artifact);
    let target_app = existing.install_path.map(PathBuf::from).unwrap_or_else(|| {
        let preferred = PathBuf::from("/Applications").join(&bundle_name);
        if app_id == AppId::Codex
            && preferred.exists()
            && crate::adapters::read_macos_bundle_id(&preferred).as_deref()
                != Some("com.openai.codex")
        {
            return PathBuf::from("/Applications/Codex.app");
        }
        preferred
    });

    let extract_dir = work_dir.join("extracted");
    if extract_dir.exists() {
        let _ = fs::remove_dir_all(&extract_dir);
    }
    fs::create_dir_all(&extract_dir)
        .map_err(|e| InstallError::new("extract", format!("创建解压目录失败: {e}")))?;

    match artifact.install_type.as_str() {
        "zip" => {
            let out = std::process::Command::new("/usr/bin/ditto")
                .args(["-xk"])
                .arg(package_path)
                .arg(&extract_dir)
                .output()
                .map_err(|e| InstallError::new("extract", format!("解压 zip 失败: {e}")))?;
            if !out.status.success() {
                return Err(InstallError::new(
                    "extract",
                    format!("解压 zip 失败: {}", String::from_utf8_lossy(&out.stderr).trim()),
                )
                .with_exit_code(out.status.code()));
            }
            let src_app = find_extracted_app(&extract_dir, &bundle_name)
                .ok_or_else(|| InstallError::new("extract", format!("压缩包中未找到 {bundle_name}")))?;
            replace_macos_app_bundle(&src_app, &target_app, work_dir)
        }
        "dmg" => {
            let mount_point = work_dir.join("mnt");
            fs::create_dir_all(&mount_point)
                .map_err(|e| InstallError::new("extract", format!("创建挂载目录失败: {e}")))?;
            let attach = std::process::Command::new("/usr/bin/hdiutil")
                .arg("attach")
                .arg(package_path)
                .args(["-nobrowse", "-readonly", "-mountpoint"])
                .arg(&mount_point)
                .output()
                .map_err(|e| InstallError::new("extract", format!("挂载 DMG 失败: {e}")))?;
            if !attach.status.success() {
                return Err(InstallError::new(
                    "extract",
                    format!(
                        "挂载 DMG 失败: {}",
                        String::from_utf8_lossy(&attach.stderr).trim()
                    ),
                )
                .with_exit_code(attach.status.code()));
            }

            let install_res = (|| -> Result<(), InstallError> {
                let src_app = find_extracted_app(&mount_point, &bundle_name).ok_or_else(|| {
                    InstallError::new("extract", format!("DMG 镜像中未找到 {bundle_name}"))
                })?;
                let staged_app = extract_dir.join(&bundle_name);
                let cp = std::process::Command::new("/usr/bin/ditto")
                    .arg(&src_app)
                    .arg(&staged_app)
                    .output()
                    .map_err(|e| InstallError::new("extract", format!("拷贝镜像内 .app 失败: {e}")))?;
                if !cp.status.success() {
                    return Err(InstallError::new(
                        "extract",
                        format!(
                            "拷贝镜像内 .app 失败: {}",
                            String::from_utf8_lossy(&cp.stderr).trim()
                        ),
                    )
                    .with_exit_code(cp.status.code()));
                }
                replace_macos_app_bundle(&staged_app, &target_app, work_dir)
            })();

            let _ = std::process::Command::new("/usr/bin/hdiutil")
                .args(["detach"])
                .arg(&mount_point)
                .arg("-force")
                .output();
            install_res
        }
        other => Err(InstallError::new(
            "installer",
            format!("macOS 不支持的包格式: {other}"),
        )),
    }
}

fn is_msix_install_type(install_type: &str) -> bool {
    matches!(install_type, "msix" | "appxbundle" | "msixbundle")
}

fn has_zip_magic(path: &Path) -> bool {
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).is_ok() && magic == [0x50, 0x4B, 0x03, 0x04]
}

fn can_reuse_cached_package(pkg_path: &Path, artifact: &PlatformArtifact) -> bool {
    if !pkg_path.is_file() {
        return false;
    }
    if artifact.sha256.is_some() || artifact.sha512.is_some() {
        return verify_digests(pkg_path, artifact).is_ok();
    }
    let Some(expected_size) = artifact.size.filter(|&s| s > 0) else {
        return false;
    };
    let actual_size = fs::metadata(pkg_path).ok().map(|m| m.len());
    if actual_size != Some(expected_size) {
        return false;
    }
    if is_msix_install_type(&artifact.install_type) || artifact.install_type == "zip" {
        return has_zip_magic(pkg_path);
    }
    true
}

fn resolve_post_install_target_mode(
    paths: &AppPaths,
    app_id: AppId,
    prev_mode: AppMode,
    was_running: bool,
) -> AppMode {
    if prev_mode != AppMode::Official {
        return prev_mode;
    }
    if was_running {
        return AppMode::Official;
    }
    let switch_state = crate::config::read_switch_state(paths);
    if switch_state.is_explicit_official(app_id) {
        return AppMode::Official;
    }
    let has_credentials = match app_id {
        AppId::DshTako => {
            crate::config::read_main_api_key(paths).is_some()
                && !crate::adapters::dsh_tako::has_any_dsh_tako_key(paths)
        }
        AppId::Antigravity => crate::config::effective_agy_api_key(paths).is_some(),
        AppId::Codex | AppId::Claude | AppId::WorkBuddy => {
            crate::config::read_main_api_key(paths).is_some()
        }
    };
    if has_credentials {
        if app_id == AppId::Codex {
            return crate::adapters::codex::CodexAdapter::default_auto_mode(
                paths,
                switch_state.ui_mode,
            );
        }
        AppMode::Tako
    } else {
        AppMode::Official
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn msix_requires_elevation(app_id: AppId, artifact: &PlatformArtifact) -> bool {
    app_id == AppId::Codex
        || artifact
            .package_family_name
            .as_deref()
            .is_some_and(|pfn| pfn.to_ascii_lowercase().starts_with("openai.codex"))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn is_msix_elevation_error(err_text: &str) -> bool {
    let lower = err_text.to_ascii_lowercase();
    [
        "0x80070005",
        "0x80073cf6",
        "0x80073cf9",
        "0x80073d19",
        "0x80073d06",
        "access is denied",
        "administrator",
        "firewall",
        "packagedservices",
        "localsystemservices",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        || err_text.contains("拒绝访问")
        || err_text.contains("管理员")
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn is_uac_cancelled_error(err_text: &str) -> bool {
    let lower = err_text.to_ascii_lowercase();
    lower.contains("1223")
        || lower.contains("canceled by the user")
        || lower.contains("cancelled by the user")
        || err_text.contains("操作已被用户取消")
        || err_text.contains("用户已取消")
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn summarize_msix_error_hint(raw_err: &str) -> &'static str {
    let lower = raw_err.to_ascii_lowercase();
    if is_uac_cancelled_error(raw_err) {
        "管理员授权（UAC）被取消或被安全软件拦截"
    } else if lower.contains("0x80070005")
        || lower.contains("access is denied")
        || raw_err.contains("拒绝访问")
    {
        "缺少管理员权限或安装包被安全软件占用（0x80070005）"
    } else if lower.contains("0x80073cf6")
        || lower.contains("0x80073cf9")
        || lower.contains("firewall")
        || lower.contains("mpssvc")
    {
        "系统服务或防火墙规则注册失败（请确认 Windows Defender 防火墙服务 MpsSvc 已开启，并临时放行安全软件）"
    } else if lower.contains("0x80073cf3") {
        "缺少系统依赖或 Windows 版本过低（需 Windows 10 2004 / Build 19041 及以上）"
    } else if lower.contains("0x80073d02") {
        "相关应用正在运行导致文件占用（请先彻底退出 Codex / ChatGPT 后重试）"
    } else if lower.contains("0x800b0109") || lower.contains("0x80073cff") {
        "系统策略或证书限制禁止侧载 MSIX（请检查 Windows「开发者选项」或企业组策略）"
    } else if lower.contains("0x80073cfd") {
        "系统版本不兼容或已有旧包冲突（0x80073CFD）"
    } else {
        "Windows AppX 部署服务返回错误"
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn compact_msix_detail(raw_err: &str) -> String {
    let mut kept = Vec::new();
    for line in raw_err.lines() {
        let t = line.trim();
        if t.is_empty()
            || t.starts_with("At line:")
            || t.starts_with("+ ")
            || t.starts_with("CategoryInfo")
            || t.starts_with("FullyQualifiedErrorId")
            || t.starts_with("所在位置")
        {
            continue;
        }
        kept.push(t);
        if kept.len() >= 3 {
            break;
        }
    }
    let joined = if kept.is_empty() {
        raw_err.trim().to_string()
    } else {
        kept.join(" | ")
    };
    let mut out = String::new();
    for (idx, ch) in joined.chars().enumerate() {
        if idx >= 260 {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn format_msix_install_error(
    raw_err: &str,
    pkg_path: &Path,
    launched_app_installer: bool,
) -> String {
    let hint = summarize_msix_error_hint(raw_err);
    let detail = compact_msix_detail(raw_err);
    let detail_suffix = if detail.is_empty() {
        String::new()
    } else {
        format!("（详情：{detail}）")
    };
    if launched_app_installer {
        format!(
            "自动静默安装 MSIX 失败：{hint}。已保留下载好的安装包并为你自动打开 Windows 原生安装窗口，请在弹出的微软安装界面中点击「安装 / 更新」完成安装；安装包位置：{0}{detail_suffix}",
            pkg_path.display()
        )
    } else {
        format!(
            "安装 MSIX 失败：{hint}。已保留安装包避免重复下载，可双击手动安装：{0}{detail_suffix}",
            pkg_path.display()
        )
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn is_msix_install_satisfied(
    before: &InstallInfo,
    current: &InstallInfo,
    expected_version: Option<&str>,
) -> bool {
    if !current.installed {
        return false;
    }
    if !before.installed {
        return true;
    }
    let expected = expected_version.map(str::trim).filter(|s| !s.is_empty());
    let before_ver = before.version.as_deref().map(str::trim);
    let current_ver = current.version.as_deref().map(str::trim);
    if let Some(exp) = expected {
        if current_ver == Some(exp) {
            return before_ver != Some(exp) || before.install_path != current.install_path;
        }
    }
    before_ver != current_ver || before.install_path != current.install_path
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn build_msix_ps_script(package_path: &Path, log_path: &Path, done_path: &Path) -> String {
    let pkg_escaped = package_path.to_string_lossy().replace('\'', "''");
    let log_escaped = log_path.to_string_lossy().replace('\'', "''");
    let done_escaped = done_path.to_string_lossy().replace('\'', "''");
    format!(
        "\u{FEFF}$ErrorActionPreference = 'Stop'\r\n\
         $ProgressPreference = 'SilentlyContinue'\r\n\
         [Console]::InputEncoding = [System.Text.UTF8Encoding]::new($false)\r\n\
         [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)\r\n\
         $OutputEncoding = [System.Text.UTF8Encoding]::new($false)\r\n\
         $logFile = '{log_escaped}'\r\n\
         $doneFile = '{done_escaped}'\r\n\
         try {{\r\n\
             Add-AppxPackage -Path '{pkg_escaped}' -ForceApplicationShutdown\r\n\
             [System.IO.File]::WriteAllText($doneFile, 'ok', [System.Text.UTF8Encoding]::new($false))\r\n\
             exit 0\r\n\
         }} catch {{\r\n\
             $msg = if ($_.ErrorDetails -and $_.ErrorDetails.Message) {{ $_.ErrorDetails.Message }} else {{ $_.Exception.Message }}\r\n\
             [System.IO.File]::WriteAllText($logFile, $msg, [System.Text.UTF8Encoding]::new($false))\r\n\
             $detail = ''\r\n\
             try {{\r\n\
                 if ($msg -match 'ActivityId[^0-9a-fA-F]*([0-9a-fA-F-]{{36}})') {{\r\n\
                     $aid = $Matches[1]\r\n\
                     $detail = (Get-AppxLog -ActivityID $aid | Select-Object -First 30 | Out-String)\r\n\
                 }}\r\n\
             }} catch {{}}\r\n\
             if ($detail) {{\r\n\
                 [System.IO.File]::WriteAllText($logFile, \"$msg`n$detail\", [System.Text.UTF8Encoding]::new($false))\r\n\
             }}\r\n\
             exit 1\r\n\
         }}\r\n"
    )
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn build_elevated_msix_wrapper(script_path: &Path, log_path: &Path) -> String {
    let script_escaped = script_path
        .to_string_lossy()
        .replace('"', "")
        .replace('\'', "''");
    let log_escaped = log_path.to_string_lossy().replace('\'', "''");
    format!(
        "$ProgressPreference = 'SilentlyContinue'; \
         [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); \
         $logFile = '{log_escaped}'; \
         try {{ \
           $p = Start-Process -FilePath 'powershell.exe' \
             -ArgumentList @('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File','\"{script_escaped}\"') \
             -Verb RunAs -WindowStyle Hidden -Wait -PassThru; \
           if ($null -eq $p) {{ exit 1 }}; \
           exit $p.ExitCode \
         }} catch {{ \
           $errMsg = $_.Exception.Message; \
           try {{ \
             if (-not (Test-Path -LiteralPath $logFile)) {{ \
               [System.IO.File]::WriteAllText($logFile, $errMsg, [System.Text.UTF8Encoding]::new($false)) \
             }} \
           }} catch {{}}; \
           [Console]::Error.WriteLine($errMsg); \
           exit 1223 \
         }}"
    )
}

#[cfg(target_os = "windows")]
fn open_file_with_windows_shell(file_path: &Path) -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut std::ffi::c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    const SW_SHOWNORMAL: i32 = 1;
    let op: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
    let target: Vec<u16> = file_path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    // SAFETY: `op` and `target` are NUL-terminated UTF-16 strings valid for the call duration.
    let ret = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    ret > 32
}

#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
fn run_msix_ps_script(
    paths: &AppPaths,
    app_id: AppId,
    script_path: &Path,
    log_path: &Path,
    done_path: &Path,
    before_install: &InstallInfo,
    expected_version: Option<&str>,
    elevated: bool,
) -> Result<(), (String, Option<i32>)> {
    use std::process::Stdio;

    const POLL_INTERVAL: Duration = Duration::from_millis(500);
    const DONE_GRACE_TIMEOUT: Duration = Duration::from_secs(5);
    const DETECT_START_DELAY: Duration = Duration::from_secs(15);
    const DETECT_POLL_INTERVAL: Duration = Duration::from_secs(4);
    const SATISFIED_GRACE_TIMEOUT: Duration = Duration::from_secs(20);
    const MAX_MSIX_WAIT: Duration = Duration::from_secs(600);

    let wrapper_stderr_path = log_path.with_extension("stderr.log");
    let _ = fs::remove_file(log_path);
    let _ = fs::remove_file(done_path);
    let _ = fs::remove_file(&wrapper_stderr_path);

    let stderr_stdio = fs::File::create(&wrapper_stderr_path)
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null());

    // Redirect stdin/stdout to null and stderr to a file instead of `.output()` pipes so
    // background AppX / COM helpers inheriting handles can never deadlock completion.
    let mut child = if elevated {
        let wrapper = build_elevated_msix_wrapper(script_path, log_path);
        {
            let mut cmd = std::process::Command::new("powershell.exe");
            cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &wrapper,
            ]);
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(stderr_stdio);
            crate::win_quiet::quiet(cmd)
        }
        .spawn()
        .map_err(|e| (format!("拉起管理员安装进程失败: {e}"), None))?
    } else {
        {
            let mut cmd = std::process::Command::new("powershell.exe");
            cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(script_path);
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(stderr_stdio);
            crate::win_quiet::quiet(cmd)
        }
        .spawn()
        .map_err(|e| (format!("启动 PowerShell 安装进程失败: {e}"), None))?
    };

    let started_at = Instant::now();
    let mut done_seen_at: Option<Instant> = None;
    let mut last_detect_probe = Instant::now();
    let mut install_satisfied_at: Option<Instant> = None;

    let result = loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() || done_path.is_file() {
                    break Ok(());
                }
                let code = status.code();
                if let Ok(logged) = fs::read_to_string(log_path) {
                    let trimmed = logged.trim().to_string();
                    if !trimmed.is_empty() {
                        break Err((trimmed, code));
                    }
                }
                if let Ok(stderr) = fs::read_to_string(&wrapper_stderr_path) {
                    let trimmed = stderr.trim().to_string();
                    if !trimmed.is_empty() {
                        break Err((trimmed, code));
                    }
                }
                if code == Some(1223) {
                    break Err((
                        "1223: 管理员授权（UAC）已被用户取消或被安全软件拦截".to_string(),
                        code,
                    ));
                }
                break Err((format!("exit {:?}", code), code));
            }
            Ok(None) => {}
            Err(e) => {
                if done_path.is_file() {
                    break Ok(());
                }
                break Err((format!("轮询 MSIX 安装进程状态失败: {e}"), None));
            }
        }

        if done_path.is_file() {
            let first = *done_seen_at.get_or_insert_with(Instant::now);
            if first.elapsed() >= DONE_GRACE_TIMEOUT {
                let _ = child.kill();
                let _ = child.wait();
                break Ok(());
            }
        } else if started_at.elapsed() >= DETECT_START_DELAY
            && last_detect_probe.elapsed() >= DETECT_POLL_INTERVAL
        {
            last_detect_probe = Instant::now();
            let current = get_adapter(app_id).detect_install(paths);
            if is_msix_install_satisfied(before_install, &current, expected_version) {
                let first = *install_satisfied_at.get_or_insert_with(Instant::now);
                if first.elapsed() >= SATISFIED_GRACE_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Ok(());
                }
            }
        }

        if started_at.elapsed() >= MAX_MSIX_WAIT {
            let _ = child.kill();
            let _ = child.wait();
            let current = get_adapter(app_id).detect_install(paths);
            if done_path.is_file()
                || is_msix_install_satisfied(before_install, &current, expected_version)
            {
                break Ok(());
            }
            break Err(("MSIX 安装等待超时，系统部署进程未正常返回".to_string(), None));
        }

        std::thread::sleep(POLL_INTERVAL);
    };

    let _ = fs::remove_file(&wrapper_stderr_path);
    result
}

#[cfg(target_os = "windows")]
fn ensure_msix_registered_for_current_user(
    paths: &AppPaths,
    app_id: AppId,
    artifact: &PlatformArtifact,
    before_install: &InstallInfo,
) {
    use std::process::Stdio;

    let expected_ver = artifact.version.as_deref();
    let needs_version_change = before_install.installed
        && expected_ver
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_some_and(|exp| before_install.version.as_deref().map(str::trim) != Some(exp));
    let is_visible = || {
        let curr = get_adapter(app_id).detect_install(paths);
        if !curr.installed {
            return false;
        }
        if needs_version_change {
            is_msix_install_satisfied(before_install, &curr, expected_ver)
        } else {
            true
        }
    };

    if is_visible() {
        return;
    }

    if let Some(pfn) = artifact
        .package_family_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !get_adapter(app_id).detect_install(paths).installed {
            let pfn_escaped = pfn.replace('\'', "''");
            let script = format!(
                "$ProgressPreference = 'SilentlyContinue'; \
                 Add-AppxPackage -RegisterByFamilyName -MainPackage '{pfn_escaped}' -ErrorAction SilentlyContinue"
            );
            let _ = {
                let mut cmd = std::process::Command::new("powershell.exe");
                cmd.args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-WindowStyle",
                    "Hidden",
                    "-Command",
                    &script,
                ]);
                cmd.stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                crate::win_quiet::quiet(cmd)
            }
            .status();
        }
    }

    // Give AppXSvc a brief settle window so the subsequent snapshot sees `installed = true`
    // and the updated package version immediately without requiring a Tako Switch restart.
    for _ in 0..10 {
        if is_visible() {
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(target_os = "windows")]
fn install_windows_msix(
    paths: &AppPaths,
    app_id: AppId,
    package_path: &Path,
    artifact: &PlatformArtifact,
    work_dir: &Path,
) -> Result<(), InstallError> {
    let before_install = get_adapter(app_id).detect_install(paths);
    let expected_version = artifact.version.as_deref();
    let script_path = work_dir.join("install-msix.ps1");
    let log_path = work_dir.join("msix-error.log");
    let done_path = work_dir.join("msix-done.ok");
    let ps_script = build_msix_ps_script(package_path, &log_path, &done_path);
    fs::write(&script_path, ps_script.as_bytes())
        .map_err(|e| InstallError::new("installer", format!("写入 MSIX 安装脚本失败: {e}")))?;

    let prefer_elevated = msix_requires_elevation(app_id, artifact);
    let res = if prefer_elevated {
        run_msix_ps_script(
            paths,
            app_id,
            &script_path,
            &log_path,
            &done_path,
            &before_install,
            expected_version,
            true,
        )
    } else {
        match run_msix_ps_script(
            paths,
            app_id,
            &script_path,
            &log_path,
            &done_path,
            &before_install,
            expected_version,
            false,
        ) {
            Ok(()) => Ok(()),
            Err((first_err, _)) if is_msix_elevation_error(&first_err) => run_msix_ps_script(
                paths,
                app_id,
                &script_path,
                &log_path,
                &done_path,
                &before_install,
                expected_version,
                true,
            ),
            Err(first_err) => Err(first_err),
        }
    };

    let _ = fs::remove_file(&script_path);
    let _ = fs::remove_file(&log_path);
    let _ = fs::remove_file(&done_path);

    match res {
        Ok(()) => {
            ensure_msix_registered_for_current_user(paths, app_id, artifact, &before_install);
            Ok(())
        }
        Err((err, exit_code)) => {
            // Keep the verified .msix package on disk and hand off to Microsoft's native
            // signed App Installer GUI so antivirus/PowerShell blocks never waste a 770 MB download.
            let launched_gui = open_file_with_windows_shell(package_path);
            let msg = format_msix_install_error(&err, package_path, launched_gui);
            let handoff = launched_gui || is_external_installer_handoff_message(&msg);
            Err(InstallError::new("installer", msg)
                .with_exit_code(exit_code)
                .with_handoff(handoff))
        }
    }
}

#[cfg(target_os = "windows")]
fn is_nsis_installer(package_path: &Path) -> bool {
    // NSIS installers carry the `\xef\xbe\xad\xdeNullsoftInst` firstheader magic inside the PE stub.
    // Antigravity switched Inno Setup -> NSIS (electron-builder) in 2.35.x, so never trust fixed args.
    use std::io::Read;
    const NSIS_MAGIC: &[u8] = b"\xef\xbe\xad\xdeNullsoftInst";
    let Ok(mut f) = std::fs::File::open(package_path) else {
        return false;
    };
    let mut scanned: usize = 0;
    let mut tail: Vec<u8> = Vec::with_capacity(NSIS_MAGIC.len());
    while scanned < 1024 * 1024 {
        let mut buf = [0u8; 65536];
        let Ok(n) = f.read(&mut buf) else { break };
        if n == 0 {
            break;
        }
        scanned += n;
        let mut window = tail.clone();
        window.extend_from_slice(&buf[..n]);
        if window
            .windows(NSIS_MAGIC.len())
            .any(|w| w == NSIS_MAGIC)
        {
            return true;
        }
        tail = window[window.len().saturating_sub(NSIS_MAGIC.len())..].to_vec();
    }
    false
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn format_process_output_detail(stdout: &[u8], stderr: &[u8], max_chars: usize) -> String {
    let normalize = |raw: &[u8]| -> String {
        String::from_utf8_lossy(raw)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let err_text = normalize(stderr);
    let out_text = normalize(stdout);
    let combined = match (err_text.is_empty(), out_text.is_empty()) {
        (true, true) => return String::new(),
        (false, true) => err_text,
        (true, false) => out_text,
        (false, false) if err_text == out_text => err_text,
        (false, false) => format!("stderr: {err_text} | stdout: {out_text}"),
    };
    let mut out = String::new();
    for (idx, ch) in combined.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn uses_nsis_silent_flag(args: &[String]) -> bool {
    args.iter().any(|arg| arg.eq_ignore_ascii_case("/S"))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn windows_app_process_image_names(app_id: AppId) -> &'static [&'static str] {
    match app_id {
        AppId::DshTako => &["DSH Tako.exe"],
        AppId::WorkBuddy => &["WorkBuddy.exe"],
        AppId::Antigravity => &["Antigravity.exe"],
        AppId::Claude => &["Claude.exe"],
        // Packaged Codex ChatGPT.exe is handled path-safely by CodexAdapter::quit_app;
        // never kill standalone ChatGPT.exe by bare image name.
        AppId::Codex => &["Codex.exe"],
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn resolve_safe_install_dir(install_path: Option<&str>) -> Option<PathBuf> {
    let raw = install_path?.trim();
    if raw.is_empty() {
        return None;
    }
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim_end_matches('/');
    let dir_str = if trimmed.to_ascii_lowercase().ends_with(".exe") {
        let (parent, _) = trimmed.rsplit_once('/')?;
        parent.trim_end_matches('/')
    } else {
        trimmed
    };
    if dir_str.is_empty() {
        return None;
    }
    let segments: Vec<&str> = dir_str
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    // Require at least `<drive-or-root>/<parent>/<app-dir>` so we never target broad system folders.
    if segments.len() < 3 {
        return None;
    }
    let leaf = segments.last()?.to_ascii_lowercase();
    if matches!(
        leaf.as_str(),
        "program files"
            | "program files (x86)"
            | "programs"
            | "local"
            | "roaming"
            | "appdata"
            | "windows"
            | "users"
            | "system32"
            | "applications"
    ) {
        return None;
    }
    #[cfg(target_os = "windows")]
    {
        Some(PathBuf::from(dir_str.replace('/', "\\")))
    }
    #[cfg(not(target_os = "windows"))]
    {
        Some(PathBuf::from(dir_str))
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn build_install_dir_cleanup_ps_script(install_dir: &Path, self_pid: u32) -> String {
    let raw = install_dir
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_string();
    let escaped_prefix = format!("{raw}\\").replace('\'', "''");
    format!(
        "$ProgressPreference = 'SilentlyContinue'; \
         $prefix = '{escaped_prefix}'; \
         Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | \
         Where-Object {{ \
           $_.ProcessId -ne {self_pid} -and \
           $_.Name -notlike 'tako-switch*' -and \
           $_.ExecutablePath -and \
           $_.ExecutablePath.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase) \
         }} | \
         ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}"
    )
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn format_windows_exe_install_error(
    app_id: AppId,
    package_path: &Path,
    exit_code: Option<i32>,
    detail: &str,
    launched_gui: bool,
) -> String {
    let code_str = exit_code.map_or_else(|| "unknown".to_string(), |c| c.to_string());
    let detail_suffix = if detail.is_empty() {
        String::new()
    } else {
        format!("（详情：{detail}）")
    };
    if launched_gui {
        format!(
            "自动静默安装 {} 失败 (exit {code_str})，可能因目标进程占用安装目录或需要管理员权限。已保留下载好的安装包并为你自动打开 Windows 原生安装窗口，请在弹出的安装界面中按提示完成安装；安装包位置：{}{detail_suffix}",
            app_id.display_name(),
            package_path.display()
        )
    } else if exit_code == Some(2) {
        format!(
            "静默安装 {} 失败 (exit {code_str})，可能因目标进程占用文件或需要管理员权限；已保留安装包避免重复下载，请关闭 {} 后双击手动安装：{}{detail_suffix}",
            app_id.display_name(),
            app_id.display_name(),
            package_path.display()
        )
    } else if detail.is_empty() {
        format!("静默安装 {} 失败 (exit {code_str})", app_id.display_name())
    } else {
        format!(
            "静默安装 {} 失败 (exit {code_str}): {detail}",
            app_id.display_name()
        )
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct SilentExeAttemptResult {
    success: bool,
    exit_code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn run_windows_exe_install_flow<FPrep, FExec, FForce, FGui>(
    app_id: AppId,
    package_path: &Path,
    is_nsis_silent: bool,
    mut prepare_processes: FPrep,
    mut run_silent: FExec,
    mut force_cleanup_processes: FForce,
    mut launch_interactive: FGui,
) -> Result<(), InstallError>
where
    FPrep: FnMut(),
    FExec: FnMut() -> Result<SilentExeAttemptResult, String>,
    FForce: FnMut(),
    FGui: FnMut() -> bool,
{
    prepare_processes();

    let first = run_silent()
        .map_err(|e| InstallError::new("installer", format!("运行安装程序失败: {e}")))?;
    if first.success {
        return Ok(());
    }

    let final_attempt = if is_nsis_silent && first.exit_code == Some(2) {
        force_cleanup_processes();
        let second = run_silent()
            .map_err(|e| InstallError::new("installer", format!("重试运行安装程序失败: {e}")))?;
        if second.success {
            return Ok(());
        }
        second
    } else {
        first
    };

    let detail = format_process_output_detail(&final_attempt.stdout, &final_attempt.stderr, 280);
    if is_nsis_silent && final_attempt.exit_code == Some(2) {
        let launched_gui = launch_interactive();
        let msg = format_windows_exe_install_error(
            app_id,
            package_path,
            final_attempt.exit_code,
            &detail,
            launched_gui,
        );
        return Err(InstallError::new("installer", msg)
            .with_exit_code(final_attempt.exit_code)
            .with_handoff(launched_gui));
    }

    let msg = format_windows_exe_install_error(
        app_id,
        package_path,
        final_attempt.exit_code,
        &detail,
        false,
    );
    Err(InstallError::new("installer", msg).with_exit_code(final_attempt.exit_code))
}

#[cfg(target_os = "windows")]
fn run_hidden_install_dir_cleanup(install_dir: &Path) {
    use std::process::Stdio;
    let script = build_install_dir_cleanup_ps_script(install_dir, std::process::id());
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-Command",
        &script,
    ]);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = crate::win_quiet::quiet(cmd).status();
}

#[cfg(target_os = "windows")]
fn terminate_app_processes(paths: &AppPaths, app_id: AppId, force_only: bool) {
    use std::process::Stdio;
    let adapter = get_adapter(app_id);
    let image_names = windows_app_process_image_names(app_id);
    let install_dir = resolve_safe_install_dir(adapter.detect_install(paths).install_path.as_deref());
    let initially_running = adapter.is_running(paths);

    if !force_only && initially_running {
        // Gentle close first so Electron/tray apps flush state and tear down helpers cleanly.
        for image in image_names {
            let mut cmd = std::process::Command::new("taskkill.exe");
            cmd.args(["/IM", image]);
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let _ = crate::win_quiet::quiet(cmd).status();
        }
        for _ in 0..10 {
            if !adapter.is_running(paths) {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    if force_only || adapter.is_running(paths) {
        let _ = adapter.quit_app(paths);
        for image in image_names {
            let mut cmd = std::process::Command::new("taskkill.exe");
            cmd.args(["/IM", image, "/T", "/F"]);
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let _ = crate::win_quiet::quiet(cmd).status();
        }
    }

    // Also stop lingering background/daemon/language_server helpers still locking files
    // inside the app's install directory (excluding tako-switch itself).
    if let Some(ref dir) = install_dir {
        run_hidden_install_dir_cleanup(dir);
    }

    let max_polls = if force_only { 12 } else { 10 };
    for _ in 0..max_polls {
        if !adapter.is_running(paths) {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }

    // Brief settle window so Windows releases open file handles on the install directory.
    let settle_ms = if force_only {
        1200
    } else if initially_running || install_dir.is_some() {
        600
    } else {
        150
    };
    std::thread::sleep(Duration::from_millis(settle_ms));
}

#[cfg(target_os = "windows")]
fn install_platform_package(
    paths: &AppPaths,
    app_id: AppId,
    package_path: &Path,
    artifact: &PlatformArtifact,
    work_dir: &Path,
) -> Result<(), InstallError> {
    match artifact.install_type.as_str() {
        "msix" | "appxbundle" | "msixbundle" => {
            install_windows_msix(paths, app_id, package_path, artifact, work_dir)
        }
        "exe" => {
            let default_args: Vec<String> = match app_id {
                AppId::DshTako | AppId::WorkBuddy => vec!["/S".to_string()],
                AppId::Claude => vec!["--silent".to_string()],
                AppId::Antigravity => vec![
                    "/VERYSILENT".to_string(),
                    "/NORESTART".to_string(),
                    "/CLOSEAPPLICATIONS".to_string(),
                ],
                AppId::Codex => vec!["/S".to_string()],
            };
            let mut args: Vec<String> = artifact.silent_args.clone().unwrap_or(default_args);
            // Manifest silentArgs can lag a packaging-format switch; the sniffed binary is ground truth.
            let sniffed_nsis = is_nsis_installer(package_path);
            if app_id == AppId::Antigravity && sniffed_nsis {
                args = vec!["/S".to_string()];
            }
            let is_nsis_silent = uses_nsis_silent_flag(&args) || sniffed_nsis;
            run_windows_exe_install_flow(
                app_id,
                package_path,
                is_nsis_silent,
                || terminate_app_processes(paths, app_id, false),
                || {
                    let mut cmd = std::process::Command::new(package_path);
                    cmd.args(&args);
                    let out = crate::win_quiet::quiet(cmd)
                        .output()
                        .map_err(|e| e.to_string())?;
                    Ok(SilentExeAttemptResult {
                        success: out.status.success(),
                        exit_code: out.status.code(),
                        stdout: out.stdout,
                        stderr: out.stderr,
                    })
                },
                || terminate_app_processes(paths, app_id, true),
                || open_file_with_windows_shell(package_path),
            )
        }
        other => Err(InstallError::new(
            "installer",
            format!("Windows 不支持的包格式: {other}"),
        )),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn install_platform_package(
    _paths: &AppPaths,
    _app_id: AppId,
    _package_path: &Path,
    artifact: &PlatformArtifact,
    _work_dir: &Path,
) -> Result<(), InstallError> {
    Err(InstallError::new(
        "installer",
        format!("当前操作系统暂不支持自动安装 ({})", artifact.install_type),
    ))
}

pub async fn install_or_upgrade_app(
    app: Option<&AppHandle>,
    paths: &AppPaths,
    app_id: AppId,
    artifact: &PlatformArtifact,
    cancel_flag: Option<Arc<AtomicBool>>,
) -> Result<InstallOutcome, String> {
    install_or_upgrade_app_with_lock(app, paths, app_id, artifact, cancel_flag, None).await
}

pub async fn install_or_upgrade_app_with_lock(
    app: Option<&AppHandle>,
    paths: &AppPaths,
    app_id: AppId,
    artifact: &PlatformArtifact,
    cancel_flag: Option<Arc<AtomicBool>>,
    install_step_lock: Option<&tokio::sync::Mutex<()>>,
) -> Result<InstallOutcome, String> {
    install_or_upgrade_app_with_lock_detailed(
        app,
        paths,
        app_id,
        artifact,
        cancel_flag,
        install_step_lock,
    )
    .await
    .map_err(|e| e.message)
}

pub async fn install_or_upgrade_app_with_lock_detailed(
    app: Option<&AppHandle>,
    paths: &AppPaths,
    app_id: AppId,
    artifact: &PlatformArtifact,
    cancel_flag: Option<Arc<AtomicBool>>,
    install_step_lock: Option<&tokio::sync::Mutex<()>>,
) -> Result<InstallOutcome, InstallError> {
    let work_dir = paths.switch_dir().join("downloads").join(app_id.as_str());
    fs::create_dir_all(&work_dir)
        .map_err(|e| InstallError::new("download", format!("创建工作目录失败: {e}")))?;
    let pkg_path = work_dir.join(infer_filename(app_id, artifact));

    let download_metrics = if can_reuse_cached_package(&pkg_path, artifact) {
        let cached_bytes = fs::metadata(&pkg_path).map(|m| m.len()).unwrap_or(0);
        emit_progress(
            app,
            app_id,
            "downloading",
            75,
            format!(
                "已命中本地缓存安装包（{:.1} MB），跳过重复下载",
                cached_bytes as f64 / 1_048_576.0
            ),
        );
        DownloadMetrics {
            route: "本地缓存".to_string(),
            bytes: cached_bytes,
            duration_ms: 1,
            speed_kbps: 0,
        }
    } else {
        let _ = fs::remove_dir_all(&work_dir);
        fs::create_dir_all(&work_dir)
            .map_err(|e| InstallError::new("download", format!("创建工作目录失败: {e}")))?;
        match download_artifact(app, paths, app_id, artifact, &pkg_path, cancel_flag.as_ref()).await {
            Ok(m) => m,
            Err(err) => {
                let _ = fs::remove_dir_all(&work_dir);
                if !err.is_cancelled() {
                    emit_progress(app, app_id, "error", 0, &err.message);
                }
                return Err(err);
            }
        }
    };

    emit_progress(app, app_id, "verifying", 80, "正在校验安装包完整性");
    if let Err(err) = verify_digests(&pkg_path, artifact) {
        let _ = fs::remove_dir_all(&work_dir);
        emit_progress(app, app_id, "error", 0, &err);
        return Err(InstallError::new("verify", err).with_route(download_metrics.route));
    }

    if cancel_flag
        .as_ref()
        .is_some_and(|f| f.load(Ordering::Relaxed))
    {
        let _ = fs::remove_dir_all(&work_dir);
        emit_progress(app, app_id, "cancelled", 0, "已取消下载");
        return Err(InstallError::new("download", "已取消下载").with_route(download_metrics.route));
    }

    // Downloads & hash verification run completely concurrently across different apps.
    // Only the short OS-level installation / config / patch step is serialized when two
    // downloads finish together, avoiding Windows AppX/UAC or macOS bundle collisions.
    let _install_step_guard = if let Some(lock) = install_step_lock {
        match lock.try_lock() {
            Ok(guard) => Some(guard),
            Err(_) => {
                emit_progress(
                    app,
                    app_id,
                    "installing",
                    84,
                    "下载已完成，正在等待另一客户端完成系统安装...",
                );
                Some(lock.lock().await)
            }
        }
    } else {
        None
    };

    if cancel_flag
        .as_ref()
        .is_some_and(|f| f.load(Ordering::Relaxed))
    {
        let _ = fs::remove_dir_all(&work_dir);
        emit_progress(app, app_id, "cancelled", 0, "已取消下载");
        return Err(InstallError::new("download", "已取消下载").with_route(download_metrics.route));
    }

    let (prev_mode, was_running) = {
        let adapter = get_adapter(app_id);
        let prev_mode = adapter.read_mode(paths);
        let was_running = adapter.is_running(paths);
        if was_running {
            emit_progress(app, app_id, "closing", 85, "正在退出运行中的旧版本");
            if let Err(err) = adapter.quit_app(paths) {
                emit_progress(app, app_id, "error", 0, &err);
                return Err(InstallError::new("installer", err).with_route(download_metrics.route));
            }
        }
        (prev_mode, was_running)
    };
    if was_running {
        for _ in 0..24 {
            if !get_adapter(app_id).is_running(paths) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    let is_msix = is_msix_install_type(&artifact.install_type);
    emit_progress(
        app,
        app_id,
        "installing",
        90,
        if is_msix {
            "正在解压并注册 MSIX 安装包（大体积包约需 1-2 分钟，如弹出系统管理员确认请点「是」）"
        } else {
            "正在执行静默安装/覆盖升级"
        },
    );

    let app_hb = app.cloned();
    let install_finished = Arc::new(AtomicBool::new(false));
    let install_finished_hb = Arc::clone(&install_finished);
    let hb_handle = tokio::spawn(async move {
        let mut step: u8 = 0;
        loop {
            tokio::time::sleep(Duration::from_secs(8)).await;
            if install_finished_hb.load(Ordering::SeqCst) {
                break;
            }
            step = step.saturating_add(1);
            let pct = 90u8.saturating_add(step.min(4));
            let msg = if is_msix {
                format!(
                    "正在解压并注册 MSIX 安装包（已耗时约 {}s，如弹出管理员授权请点「是」）...",
                    u64::from(step) * 8
                )
            } else {
                format!("正在执行静默安装/覆盖升级（已耗时约 {}s）...", u64::from(step) * 8)
            };
            if install_finished_hb.load(Ordering::SeqCst) {
                break;
            }
            emit_progress(app_hb.as_ref(), app_id, "installing", pct, msg);
        }
    });

    let paths_for_install = paths.clone();
    let pkg_for_install = pkg_path.clone();
    let artifact_for_install = artifact.clone();
    let work_for_install = work_dir.clone();
    let install_res = tauri::async_runtime::spawn_blocking(move || {
        install_platform_package(
            &paths_for_install,
            app_id,
            &pkg_for_install,
            &artifact_for_install,
            &work_for_install,
        )
    })
    .await
    .map_err(|e| InstallError::new("installer", format!("安装线程异常退出: {e}")))
    .and_then(|res| res);
    install_finished.store(true, Ordering::SeqCst);
    hb_handle.abort();
    let _ = hb_handle.await;

    if let Err(mut err) = install_res {
        // Keep verified package cached on failure so retries (or App Installer handoff) never re-download.
        for temp_sub in ["extracted", "mnt", "previous.app"] {
            let p = work_dir.join(temp_sub);
            if p.exists() {
                let _ = fs::remove_dir_all(p);
            }
        }
        if err.route.is_none() {
            err = err.with_route(download_metrics.route);
        }
        emit_progress(app, app_id, "error", 0, &err.message);
        return Err(err);
    }
    let _ = fs::remove_dir_all(&work_dir);

    // Some Windows installers (e.g. Inno Setup / Squirrel) auto-launch the freshly installed client
    // before we have written Tako env vars / config or patched Chinese UI. Stop that instance cleanly
    // first so config & ASAR patches succeed without file locks, then relaunch with Tako active.
    let auto_launched_by_installer = !was_running && get_adapter(app_id).is_running(paths);
    if auto_launched_by_installer {
        let _ = get_adapter(app_id).quit_app(paths);
        for _ in 0..20 {
            if !get_adapter(app_id).is_running(paths) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    let target_mode = resolve_post_install_target_mode(paths, app_id, prev_mode, was_running);
    if target_mode != AppMode::Official {
        let msg = if app_id == AppId::DshTako {
            "正在同步 Tako 账号密钥（开箱即用）"
        } else if prev_mode == AppMode::Official {
            "正在自动配置 Tako 模式（开箱即用）"
        } else {
            "正在无损重放 Tako 配置"
        };
        emit_progress(app, app_id, "configuring", 95, msg);
        let result = {
            let mut revisions = crate::catalog_sync::lock();
            if crate::config::read_switch_state(paths).is_explicit_official(app_id) {
                Ok(())
            } else {
                revisions.invalidate(paths, app_id);
                get_adapter(app_id).apply_mode(paths, target_mode)
            }
        };
        if let Err(err) = result {
            emit_progress(app, app_id, "error", 0, &err);
            return Err(InstallError::new("post_switch", err).with_route(download_metrics.route));
        }
        let _ = crate::refresh_active_client(paths, app_id).await;
    }

    // If user enabled Chinese UI preference, automatically refresh standalone Chinese locale
    // and re-apply UI Chinese patch for the freshly upgraded Claude / Antigravity bundle before relaunch.
    let switch_state = crate::config::read_switch_state(paths);
    if switch_state.prefer_chinese_ui
        && matches!(app_id, AppId::Codex | AppId::Claude | AppId::Antigravity)
    {
        match app_id {
            AppId::Codex => {
                let _ = crate::adapters::codex::CodexAdapter::sync_standalone_chinese_locale(
                    paths, true,
                );
            }
            AppId::Claude => {
                let _ = crate::adapters::claude::ClaudeAdapter::sync_standalone_chinese_locale(
                    paths, true,
                );
            }
            AppId::Antigravity => {
                let _ =
                    crate::adapters::antigravity::AntigravityAdapter::sync_standalone_chinese_locale(
                        paths, true,
                    );
            }
            AppId::DshTako | AppId::WorkBuddy => {}
        }

        if matches!(app_id, AppId::Claude | AppId::Antigravity) {
            emit_progress(
                app,
                app_id,
                "configuring",
                98,
                "正在为新版本自动应用简体中文界面",
            );
            let paths_clone = paths.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || match app_id {
                AppId::Claude => {
                    crate::adapters::claude_i18n::patch_claude_ui_for_paths(&paths_clone)
                        .map(|_| ())
                }
                AppId::Antigravity => {
                    crate::adapters::antigravity_i18n::patch_antigravity_ui_for_paths(&paths_clone)
                        .map(|_| ())
                }
                _ => Ok(()),
            })
            .await;
        }
    }

    if was_running || auto_launched_by_installer {
        let _ = crate::client_monitor::launch_and_monitor(paths, app_id, "post_install");
    }

    let snapshot = snapshot_app(paths, app_id);
    emit_progress(app, app_id, "done", 100, "安装升级完成");

    Ok(InstallOutcome {
        app_id,
        mode_reapplied: target_mode,
        snapshot,
        download_route: Some(download_metrics.route),
        download_bytes: Some(download_metrics.bytes),
        download_duration_ms: Some(download_metrics.duration_ms),
        download_speed_kbps: Some(download_metrics.speed_kbps),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn verifies_sha256_and_sha512_hex_and_base64() {
        let tmp = TempDir::new().unwrap();
        let pkg = tmp.path().join("pkg.bin");
        fs::write(&pkg, b"tako-switch-payload").unwrap();

        let sum256 = hex::encode(Sha256::digest(b"tako-switch-payload"));
        let sum512_b64 = STANDARD.encode(Sha512::digest(b"tako-switch-payload"));

        let good = PlatformArtifact {
            url: "https://example.com/a.zip".into(),
            fallback_url: None,
            version: Some("1.0.0".into()),
            sha256: Some(sum256),
            sha512: Some(sum512_b64),
            size: Some(19),
            install_type: "zip".into(),
            app_bundle_name: None,
            silent_args: None,
            package_family_name: None,
        };
        assert!(verify_digests(&pkg, &good).is_ok());

        let mut bad = good.clone();
        bad.sha256 = Some("0".repeat(64));
        assert!(verify_digests(&pkg, &bad).is_err());
    }

    #[tokio::test]
    async fn rank_fastest_download_urls_prefers_fast_healthy_route_over_slow_or_broken() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // Fast server: responds immediately with 64 KiB
        let fast_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fast_addr = fast_listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = fast_listener.accept().await {
                let mut req = [0u8; 512];
                let _ = sock.read(&mut req).await;
                let payload = vec![b'A'; 64 * 1024];
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = sock.write_all(hdr.as_bytes()).await;
                let _ = sock.write_all(&payload).await;
            }
        });

        // Slow server: sleeps 350ms before sending 8 KiB
        let slow_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let slow_addr = slow_listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = slow_listener.accept().await {
                let mut req = [0u8; 512];
                let _ = sock.read(&mut req).await;
                tokio::time::sleep(Duration::from_millis(350)).await;
                let payload = vec![b'B'; 8 * 1024];
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = sock.write_all(hdr.as_bytes()).await;
                let _ = sock.write_all(&payload).await;
            }
        });

        // Broken server: returns 503
        let broken_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let broken_addr = broken_listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = broken_listener.accept().await {
                let mut req = [0u8; 512];
                let _ = sock.read(&mut req).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n")
                    .await;
            }
        });

        let broken_url = format!("http://{broken_addr}/pkg.zip");
        let slow_url = format!("http://{slow_addr}/pkg.zip");
        let fast_url = format!("http://{fast_addr}/pkg.zip");

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let ranked = rank_fastest_download_urls(
            &paths,
            vec![
                broken_url.clone(),
                slow_url.clone(),
                fast_url.clone(),
            ],
        )
        .await;

        assert_eq!(ranked.len(), 3);
        assert_eq!(ranked[0].0, fast_url);
        assert!(ranked[0].1.is_some());
        assert_eq!(ranked[1].0, slow_url);
        assert!(ranked[1].1.is_some());
        assert_eq!(ranked[2].0, broken_url);
        assert!(ranked[2].1.is_none());
    }

    #[test]
    fn post_install_auto_configures_tako_for_fresh_installs_unless_explicit_official() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        // Not logged in -> stays Official
        assert_eq!(
            resolve_post_install_target_mode(&paths, AppId::Antigravity, AppMode::Official, false),
            AppMode::Official
        );

        // Logged into Tako -> fresh install auto-configures Tako for Antigravity, Codex, Claude
        crate::config::save_switch_auth(&paths, Some("cr_install_test"), Some("1"), Some("oauth"))
            .unwrap();
        assert_eq!(
            resolve_post_install_target_mode(&paths, AppId::Antigravity, AppMode::Official, false),
            AppMode::Tako
        );
        assert_eq!(
            resolve_post_install_target_mode(&paths, AppId::Codex, AppMode::Official, false),
            AppMode::Tako
        );
        // Simple Mode (default): Codex fresh install ALWAYS defaults to full-managed Tako
        // so first launch works out of the box without an OpenAI login wall, even when an
        // official auth.json already exists on disk (apply_mode safely backs it up).
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("auth.json"),
            r#"{"auth_mode":"chatgpt","tokens":{"access_token":"kept"}}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_post_install_target_mode(&paths, AppId::Codex, AppMode::Official, false),
            AppMode::Tako
        );
        // Existing user already configured in Fusion stays in Fusion on upgrade, even in Simple Mode.
        assert_eq!(
            resolve_post_install_target_mode(&paths, AppId::Codex, AppMode::Fusion, false),
            AppMode::Fusion
        );
        // Developer Mode preserves dynamic login probe: official ChatGPT login -> Fusion,
        // no official login -> Tako.
        let mut dev_st = crate::config::read_switch_state(&paths);
        dev_st.ui_mode = crate::config::UiMode::Developer;
        crate::config::save_switch_state(&paths, &dev_st).unwrap();
        assert_eq!(
            resolve_post_install_target_mode(&paths, AppId::Codex, AppMode::Official, false),
            AppMode::Fusion
        );
        fs::remove_file(paths.codex_dir.join("auth.json")).unwrap();
        assert_eq!(
            resolve_post_install_target_mode(&paths, AppId::Codex, AppMode::Official, false),
            AppMode::Tako
        );
        // Reset back to Simple Mode for remaining assertions.
        dev_st.ui_mode = crate::config::UiMode::Simple;
        crate::config::save_switch_state(&paths, &dev_st).unwrap();
        assert_eq!(
            resolve_post_install_target_mode(&paths, AppId::Claude, AppMode::Official, false),
            AppMode::Tako
        );

        // Running official session -> never forced to Tako
        assert_eq!(
            resolve_post_install_target_mode(&paths, AppId::Antigravity, AppMode::Official, true),
            AppMode::Official
        );

        // Explicit official opt-out -> respected even on fresh install
        let mut st = crate::config::read_switch_state(&paths);
        st.set_explicit_official(AppId::Antigravity, true);
        crate::config::save_switch_state(&paths, &st).unwrap();
        assert_eq!(
            resolve_post_install_target_mode(&paths, AppId::Antigravity, AppMode::Official, false),
            AppMode::Official
        );
    }

    #[test]
    fn msix_helpers_classify_elevation_cache_and_diagnostics() {
        let tmp = TempDir::new().unwrap();
        let msix = tmp.path().join("ChatGPT-x64.msix");
        let payload = [0x50u8, 0x4B, 0x03, 0x04, 1, 2, 3, 4];
        fs::write(&msix, payload).unwrap();

        let art = PlatformArtifact {
            url: "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix".into(),
            fallback_url: None,
            version: Some("26.1120.6357.0".into()),
            sha256: None,
            sha512: None,
            size: Some(payload.len() as u64),
            install_type: "msix".into(),
            app_bundle_name: None,
            silent_args: None,
            package_family_name: Some("OpenAI.Codex_2p2nqsd0c76g0".into()),
        };

        assert!(msix_requires_elevation(AppId::Codex, &art));
        assert!(can_reuse_cached_package(&msix, &art));

        // Corrupt magic must NOT be reused
        fs::write(&msix, [0u8; 8]).unwrap();
        assert!(!can_reuse_cached_package(&msix, &art));

        assert!(is_msix_elevation_error("Deployment failed with HRESULT: 0x80070005 Access is denied."));
        assert!(is_msix_elevation_error("HRESULT 0x80073CF6 failed to register windows.firewallRules"));
        assert!(is_uac_cancelled_error("1223: The operation was canceled by the user."));

        let msg_gui = format_msix_install_error(
            "Add-AppxPackage : Deployment failed with HRESULT: 0x80073CF6, Package could not be registered.",
            &msix,
            true,
        );
        assert!(msg_gui.contains("Windows 原生安装窗口"));
        assert!(msg_gui.contains("MpsSvc"));

        let log_path = tmp.path().join("msix-error.log");
        let done_path = tmp.path().join("msix-done.ok");
        let ps = build_msix_ps_script(&msix, &log_path, &done_path);
        assert!(ps.starts_with('\u{FEFF}'));
        assert!(ps.contains("$ProgressPreference = 'SilentlyContinue'"));
        assert!(ps.contains("Get-AppxLog -ActivityID"));
        assert!(ps.contains("Add-AppxPackage -Path"));
        assert!(ps.contains("$doneFile"));

        let spaced_script = PathBuf::from(r"C:\Users\张 三\.tako\switch\downloads\codex\install-msix.ps1");
        let wrapper = build_elevated_msix_wrapper(&spaced_script, &log_path);
        assert!(wrapper.contains("$ProgressPreference = 'SilentlyContinue'"));
        assert!(wrapper.contains(r#"'-File','"C:\Users\张 三\.tako\switch\downloads\codex\install-msix.ps1"'"#));

        // Completion detection helper: fresh install, upgrade, and same-version reinstall.
        let uninstalled = InstallInfo {
            installed: false,
            version: None,
            install_path: None,
            install_kind: None,
        };
        let old_ver = InstallInfo {
            installed: true,
            version: Some("26.1120.6357.0".into()),
            install_path: Some(r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1120.6357.0".into()),
            install_kind: Some("appx".into()),
        };
        let new_ver = InstallInfo {
            installed: true,
            version: Some("26.1212.4238.0".into()),
            install_path: Some(r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1212.4238.0".into()),
            install_kind: Some("appx".into()),
        };
        assert!(!is_msix_install_satisfied(&uninstalled, &uninstalled, Some("26.1212.4238.0")));
        assert!(is_msix_install_satisfied(&uninstalled, &new_ver, Some("26.1212.4238.0")));
        assert!(!is_msix_install_satisfied(&old_ver, &old_ver, Some("26.1212.4238.0")));
        assert!(is_msix_install_satisfied(&old_ver, &new_ver, Some("26.1212.4238.0")));
        assert!(!is_msix_install_satisfied(&new_ver, &new_ver, Some("26.1212.4238.0")));
    }

    #[tokio::test]
    async fn download_artifact_runs_concurrently_across_different_apps() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let tmp = TempDir::new().unwrap();
        let barrier = Arc::new(tokio::sync::Barrier::new(2));

        let mut addrs = Vec::new();
        for payload_byte in *b"AB" {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let b = barrier.clone();
            tokio::spawn(async move {
                if let Ok((mut sock, _)) = listener.accept().await {
                    let mut req = [0u8; 512];
                    let _ = sock.read(&mut req).await;
                    // Both downloads must reach the server concurrently to pass the barrier.
                    b.wait().await;
                    let body = vec![payload_byte; 1024];
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&body).await;
                }
            });
            addrs.push(addr);
        }

        let art_a = PlatformArtifact {
            url: format!("http://{}/a.bin", addrs[0]),
            fallback_url: None,
            version: Some("1.0.0".into()),
            sha256: None,
            sha512: None,
            size: Some(1024),
            install_type: "zip".into(),
            app_bundle_name: None,
            silent_args: None,
            package_family_name: None,
        };
        let art_b = PlatformArtifact {
            url: format!("http://{}/b.bin", addrs[1]),
            fallback_url: None,
            version: Some("1.0.0".into()),
            sha256: None,
            sha512: None,
            size: Some(1024),
            install_type: "zip".into(),
            app_bundle_name: None,
            silent_args: None,
            package_family_name: None,
        };

        let dest_a = tmp.path().join("antigravity").join("a.bin");
        let dest_b = tmp.path().join("claude").join("b.bin");
        let paths = AppPaths::for_test(tmp.path());

        let (res_a, res_b) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(
                download_artifact_with_progress(&paths, &art_a, &dest_a, None, |_, _, _| {}),
                download_artifact_with_progress(&paths, &art_b, &dest_b, None, |_, _, _| {}),
            )
        })
        .await
        .expect("concurrent downloads must not block each other");

        assert_eq!(res_a.unwrap().bytes, 1024);
        assert_eq!(res_b.unwrap().bytes, 1024);
    }

    #[tokio::test]
    async fn download_and_verify_failures_carry_stage_and_attempted_route() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..2 {
                if let Ok((mut sock, _)) = listener.accept().await {
                    let mut req = [0u8; 512];
                    let _ = sock.read(&mut req).await;
                    let _ = sock
                        .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                        .await;
                }
            }
        });

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let dest = tmp.path().join("pkg.zip");
        let art = PlatformArtifact {
            url: format!("http://{addr}/pkg.zip"),
            fallback_url: None,
            version: Some("1.0.0".into()),
            sha256: None,
            sha512: None,
            size: None,
            install_type: "zip".into(),
            app_bundle_name: None,
            silent_args: None,
            package_family_name: None,
        };
        let err = download_artifact_with_progress(&paths, &art, &dest, None, |_, _, _| {})
            .await
            .expect_err("502 must fail download");
        assert_eq!(err.stage, "download");
        assert_eq!(err.route.as_deref(), Some("官方源"));
        assert!(!err.handoff);

        let (props, ctx) = build_install_failure_telemetry(AppId::Codex, &err);
        assert_eq!(props["stage"], serde_json::json!("download"));
        assert_eq!(props["route"], serde_json::json!("官方源"));
        assert_eq!(ctx["app_id"], serde_json::json!("codex"));
        assert_eq!(ctx["stage"], serde_json::json!("download"));
        assert_eq!(ctx["route"], serde_json::json!("官方源"));
    }

    #[test]
    fn install_failure_telemetry_includes_stage_route_exit_code_and_msix_handoff() {
        let tmp = TempDir::new().unwrap();
        let msix = tmp.path().join("ChatGPT-x64.msix");
        let msg = format_msix_install_error(
            "1223: The operation was canceled by the user.",
            &msix,
            true,
        );
        assert!(is_external_installer_handoff_message(&msg));

        let err = InstallError::new("installer", msg.clone())
            .with_route("国内加速")
            .with_exit_code(Some(1223))
            .with_handoff(true);
        let (props, ctx) = build_install_failure_telemetry(AppId::Codex, &err);
        assert_eq!(props["stage"], serde_json::json!("installer"));
        assert_eq!(props["route"], serde_json::json!("国内加速"));
        assert_eq!(props["exit_code"], serde_json::json!(1223));
        assert_eq!(props["handoff"], serde_json::json!(true));
        assert_eq!(props["error"], serde_json::json!(msg));
        assert_eq!(ctx["app_id"], serde_json::json!("codex"));
        assert_eq!(ctx["stage"], serde_json::json!("installer"));
        assert_eq!(ctx["route"], serde_json::json!("国内加速"));
        assert_eq!(ctx["exit_code"], serde_json::json!(1223));
        assert_eq!(ctx["handoff"], serde_json::json!(true));
        assert_eq!(
            build_install_failure_location(AppId::WorkBuddy, &err),
            "installer:workbuddy:installer"
        );
    }

    #[test]
    fn windows_exe_nsis_exit2_retries_then_hands_off_to_interactive_gui() {
        let pkg = PathBuf::from(r"C:\Users\demo\.tako\switch\downloads\workbuddy\WorkBuddy-setup.exe");
        let mut prep_calls = 0usize;
        let mut exec_calls = 0usize;
        let mut force_calls = 0usize;
        let mut gui_calls = 0usize;

        // Case 1: exit 2 on first try, succeeds after secondary process cleanup.
        let ok = run_windows_exe_install_flow(
            AppId::WorkBuddy,
            &pkg,
            true,
            || prep_calls += 1,
            || {
                exec_calls += 1;
                if exec_calls == 1 {
                    Ok(SilentExeAttemptResult {
                        success: false,
                        exit_code: Some(2),
                        stdout: Vec::new(),
                        stderr: Vec::new(),
                    })
                } else {
                    Ok(SilentExeAttemptResult {
                        success: true,
                        exit_code: Some(0),
                        stdout: Vec::new(),
                        stderr: Vec::new(),
                    })
                }
            },
            || force_calls += 1,
            || {
                gui_calls += 1;
                true
            },
        );
        assert!(ok.is_ok());
        assert_eq!((prep_calls, exec_calls, force_calls, gui_calls), (1, 2, 1, 0));

        // Case 2: still exit 2 on retry -> gracefully launches interactive installer & marks handoff=true.
        let mut attempts = 0usize;
        let mut force_count = 0usize;
        let mut gui_launched = 0usize;
        let err = run_windows_exe_install_flow(
            AppId::WorkBuddy,
            &pkg,
            true,
            || {},
            || {
                attempts += 1;
                Ok(SilentExeAttemptResult {
                    success: false,
                    exit_code: Some(2),
                    stdout: b"Installer requires elevation".to_vec(),
                    stderr: b"NSIS aborted".to_vec(),
                })
            },
            || force_count += 1,
            || {
                gui_launched += 1;
                true
            },
        )
        .expect_err("persistent exit 2 must return handoff error");
        assert_eq!((attempts, force_count, gui_launched), (2, 1, 1));
        assert_eq!(err.stage, "installer");
        assert_eq!(err.exit_code, Some(2));
        assert!(err.handoff);
        assert!(is_external_installer_handoff_message(&err.message));
        assert!(err.message.contains("Windows 原生安装窗口"));
        assert!(err.message.contains("NSIS aborted"));
        assert!(err.message.contains("Installer requires elevation"));
        assert_eq!(
            build_install_failure_location(AppId::WorkBuddy, &err),
            "installer:workbuddy:installer"
        );

        // Case 3: non-2 exit code does not retry or launch GUI, and preserves stdout+stderr detail.
        let mut non2_attempts = 0usize;
        let mut non2_gui = 0usize;
        let non2_err = run_windows_exe_install_flow(
            AppId::Antigravity,
            &pkg,
            true,
            || {},
            || {
                non2_attempts += 1;
                Ok(SilentExeAttemptResult {
                    success: false,
                    exit_code: Some(5),
                    stdout: b"Access denied writing target".to_vec(),
                    stderr: Vec::new(),
                })
            },
            || panic!("must not force-retry non-exit-2 failure"),
            || {
                non2_gui += 1;
                true
            },
        )
        .expect_err("exit 5 must fail without handoff");
        assert_eq!((non2_attempts, non2_gui), (1, 0));
        assert_eq!(non2_err.exit_code, Some(5));
        assert!(!non2_err.handoff);
        assert!(non2_err.message.contains("Access denied writing target"));
        assert_eq!(
            build_install_failure_location(AppId::Antigravity, &non2_err),
            "installer:antigravity:installer"
        );
    }

    #[test]
    fn process_output_detail_and_install_dir_cleanup_helpers_are_bounded_and_safe() {
        assert_eq!(format_process_output_detail(b"", b"", 100), "");
        assert_eq!(
            format_process_output_detail(b"  line1 \r\n\r\n line2 ", b"err1", 100),
            "stderr: err1 | stdout: line1 | line2"
        );
        // UTF-8 safe truncation
        let long_cn = "中文报错信息".repeat(20);
        let truncated = format_process_output_detail(long_cn.as_bytes(), b"", 10);
        assert_eq!(truncated.chars().count(), 13); // 10 chars + "..."
        assert!(truncated.ends_with("..."));

        assert!(uses_nsis_silent_flag(&["/S".to_string()]));
        assert!(uses_nsis_silent_flag(&["/s".to_string()]));
        assert!(!uses_nsis_silent_flag(&["--silent".to_string()]));

        // Safe install dir resolution rejects broad system roots and accepts app-specific dirs.
        assert!(resolve_safe_install_dir(Some(r"C:\Program Files")).is_none());
        assert!(resolve_safe_install_dir(Some(r"C:\Users\alice\AppData\Local\Programs")).is_none());
        assert!(resolve_safe_install_dir(Some(r"C:\WorkBuddy.exe")).is_none());
        let resolved = resolve_safe_install_dir(Some(
            r"C:\Users\alice\AppData\Local\Programs\WorkBuddy\WorkBuddy.exe",
        ))
        .expect("app-specific exe parent must resolve");
        assert!(resolved.to_string_lossy().ends_with("WorkBuddy"));

        let ps = build_install_dir_cleanup_ps_script(&resolved, 4242);
        assert!(ps.contains("ProcessId -ne 4242"));
        assert!(ps.contains("tako-switch*"));
        assert!(ps.contains("WorkBuddy\\"));
    }

    type MockResponse = (Vec<u8>, Option<Duration>);

    async fn read_http_request_head(sock: &mut tokio::net::TcpStream) -> String {
        use tokio::io::AsyncReadExt;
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

    async fn spawn_mock_http_server<H>(
        handler: H,
    ) -> (
        std::net::SocketAddr,
        Arc<std::sync::atomic::AtomicUsize>,
        Arc<std::sync::Mutex<Vec<String>>>,
    )
    where
        H: Fn(&str, usize) -> MockResponse + Send + Sync + 'static,
    {
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let requests = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let handler = Arc::new(handler);
        let count_srv = count.clone();
        let requests_srv = requests.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let handler = handler.clone();
                let count = count_srv.clone();
                let requests = requests_srv.clone();
                tokio::spawn(async move {
                    let req = read_http_request_head(&mut sock).await;
                    let idx = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                    requests.lock().unwrap().push(req.clone());
                    let (bytes, delay) = handler(&req, idx);
                    let _ = sock.write_all(&bytes).await;
                    let _ = sock.flush().await;
                    if let Some(delay) = delay {
                        tokio::time::sleep(delay).await;
                    }
                });
            }
        });
        (addr, count, requests)
    }

    fn mock_http_response(status: &str, headers: &[(&str, String)], body: &[u8]) -> Vec<u8> {
        let mut head = format!("HTTP/1.1 {status}\r\n");
        for (k, v) in headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("Connection: close\r\n\r\n");
        let mut out = head.into_bytes();
        out.extend_from_slice(body);
        out
    }

    fn request_range_start(req: &str) -> Option<u64> {
        let lower = req.to_ascii_lowercase();
        let idx = lower.find("range: bytes=")?;
        let rest = &lower[idx + "range: bytes=".len()..];
        let start = rest.split('-').next()?.trim();
        start.parse::<u64>().ok()
    }

    fn proxy_client_builder(proxy_addr: std::net::SocketAddr) -> Client {
        Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(30))
            .no_proxy()
            .proxy(reqwest::Proxy::all(format!("http://{proxy_addr}")).unwrap())
            .build()
            .unwrap()
    }

    fn direct_client_builder() -> Client {
        Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(30))
            .no_proxy()
            .build()
            .unwrap()
    }

    async fn download_with_clients<F, Fut>(
        artifact: &PlatformArtifact,
        dest_path: &Path,
        tuning: DownloadTuning,
        make_client: F,
    ) -> Result<DownloadMetrics, InstallError>
    where
        F: Fn(String) -> Fut + Clone + Send + 'static,
        Fut: Future<Output = Result<crate::network::DownloadRouteClients, String>> + Send + 'static,
    {
        let raw_urls = collect_candidate_download_urls(artifact);
        let ranked_urls = if raw_urls.len() > 1 {
            rank_fastest_download_urls_with(raw_urls, make_client.clone()).await
        } else {
            raw_urls.into_iter().map(|u| (u, None)).collect()
        };
        download_ranked_urls_with(
            artifact,
            dest_path,
            None,
            |_, _, _| {},
            tuning,
            ranked_urls,
            make_client,
        )
        .await
    }

    #[test]
    fn parses_content_range_offsets_and_rejects_malformed_values() {
        assert_eq!(
            parse_content_range("bytes 100-199/200"),
            Some(ContentRange {
                start: 100,
                end: 199,
                total: Some(200),
            })
        );
        assert_eq!(
            parse_content_range("bytes 0-9/*"),
            Some(ContentRange {
                start: 0,
                end: 9,
                total: None,
            })
        );
        assert!(parse_content_range("bytes 200-100/200").is_none());
        assert!(parse_content_range("items 0-1/2").is_none());
        assert!(parse_content_range("bytes 0-1/abc").is_none());
    }

    #[tokio::test]
    async fn rank_fastest_download_urls_resolves_client_per_candidate_url() {
        let payload = vec![b'P'; 64 * 1024];
        let (proxy_addr, proxy_count, _) = {
            let payload = payload.clone();
            spawn_mock_http_server(move |_, _| {
                (
                    mock_http_response(
                        "206 Partial Content",
                        &[
                            ("Content-Length", payload.len().to_string()),
                            (
                                "Content-Range",
                                format!("bytes 0-{}/{}", payload.len() - 1, payload.len()),
                            ),
                        ],
                        &payload,
                    ),
                    None,
                )
            })
            .await
        };
        let direct_payload = payload.clone();
        let (direct_addr, direct_count, _) = spawn_mock_http_server(move |_, _| {
            (
                mock_http_response(
                    "206 Partial Content",
                    &[("Content-Length", direct_payload.len().to_string())],
                    &direct_payload,
                ),
                None,
            )
        })
        .await;

        let primary_url = format!("http://{direct_addr}/pkg.zip");
        let fallback_url = "http://downloads.claude.ai/pkg.zip".to_string();
        let make_client = move |url: String| {
            let proxy_addr = proxy_addr;
            async move {
                if url.contains("downloads.claude.ai") {
                    Ok(crate::network::DownloadRouteClients::direct_only(
                        proxy_client_builder(proxy_addr),
                    ))
                } else {
                    Ok(crate::network::DownloadRouteClients::direct_only(
                        direct_client_builder(),
                    ))
                }
            }
        };

        let ranked = rank_fastest_download_urls_with(
            vec![primary_url.clone(), fallback_url.clone()],
            make_client,
        )
        .await;
        assert_eq!(ranked.len(), 2);
        let primary = ranked.iter().find(|(u, _)| u == &primary_url).unwrap();
        let fallback = ranked.iter().find(|(u, _)| u == &fallback_url).unwrap();
        assert!(
            primary.1.is_some(),
            "primary direct URL should be probed with its own direct client"
        );
        assert!(
            fallback.1.is_some(),
            "fallback overseas URL must be probed through its own proxy client"
        );
        assert_eq!(direct_count.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(proxy_count.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn download_fallback_uses_independently_resolved_proxy_client() {
        let payload = vec![b'F'; 48 * 1024];
        let proxy_payload = payload.clone();
        let (proxy_addr, proxy_count, proxy_requests) = spawn_mock_http_server(move |_, _| {
            (
                mock_http_response(
                    "200 OK",
                    &[
                        ("Content-Length", proxy_payload.len().to_string()),
                        ("Accept-Ranges", "bytes".to_string()),
                    ],
                    &proxy_payload,
                ),
                None,
            )
        })
        .await;
        let (primary_addr, _, _) = spawn_mock_http_server(|_, _| {
            (
                mock_http_response(
                    "502 Bad Gateway",
                    &[("Content-Length", "0".to_string())],
                    b"",
                ),
                None,
            )
        })
        .await;

        let primary_url = format!("http://{primary_addr}/pkg.zip");
        let fallback_url = "http://downloads.claude.ai/releases/pkg.zip".to_string();
        let make_client = move |url: String| {
            let proxy_addr = proxy_addr;
            async move {
                if url.contains("downloads.claude.ai") {
                    Ok(crate::network::DownloadRouteClients::direct_only(
                        proxy_client_builder(proxy_addr),
                    ))
                } else {
                    Ok(crate::network::DownloadRouteClients::direct_only(
                        direct_client_builder(),
                    ))
                }
            }
        };
        let tmp = TempDir::new().unwrap();
        let dest = tmp.path().join("pkg.zip");
        let artifact = PlatformArtifact {
            url: primary_url,
            fallback_url: Some(fallback_url),
            version: Some("19.39161.8".into()),
            sha256: None,
            sha512: None,
            size: Some(payload.len() as u64),
            install_type: "zip".into(),
            app_bundle_name: None,
            silent_args: None,
            package_family_name: None,
        };

        let metrics =
            download_with_clients(&artifact, &dest, DownloadTuning::default(), make_client)
                .await
                .expect("fallback must download through its own proxy client");
        assert_eq!(metrics.bytes, payload.len() as u64);
        assert_eq!(fs::read(&dest).unwrap(), payload);
        assert!(proxy_count.load(std::sync::atomic::Ordering::SeqCst) >= 2);
        assert!(proxy_requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.contains("/releases/pkg.zip")));
    }

    #[tokio::test]
    async fn download_resumes_same_source_with_range_after_stream_interruption() {
        let payload: Vec<u8> = (0..256 * 1024).map(|i| (i % 251) as u8).collect();
        let split = 100 * 1024usize;
        let total = payload.len();
        let server_payload = payload.clone();
        let (addr, count, requests) = spawn_mock_http_server(move |req, idx| {
            if idx == 1 {
                let body = &server_payload[..split];
                (
                    mock_http_response(
                        "200 OK",
                        &[
                            ("Accept-Ranges", "bytes".to_string()),
                            ("Content-Length", total.to_string()),
                        ],
                        body,
                    ),
                    None,
                )
            } else {
                let start = request_range_start(req).unwrap_or(0) as usize;
                let body = &server_payload[start..];
                (
                    mock_http_response(
                        "206 Partial Content",
                        &[
                            (
                                "Content-Range",
                                format!("bytes {start}-{}/{total}", total - 1),
                            ),
                            ("Content-Length", body.len().to_string()),
                        ],
                        body,
                    ),
                    None,
                )
            }
        })
        .await;

        let tmp = TempDir::new().unwrap();
        let dest = tmp.path().join("Claude.zip");
        let artifact = PlatformArtifact {
            url: format!("http://{addr}/Claude.zip"),
            fallback_url: None,
            version: Some("19.39161.8".into()),
            sha256: None,
            sha512: None,
            size: Some(total as u64),
            install_type: "zip".into(),
            app_bundle_name: None,
            silent_args: None,
            package_family_name: None,
        };
        let metrics =
            download_with_clients(&artifact, &dest, DownloadTuning::default(), |_| async {
                Ok(crate::network::DownloadRouteClients::direct_only(
                    direct_client_builder(),
                ))
            })
            .await
            .expect("interrupted stream must resume via Range");
        assert_eq!(metrics.bytes, total as u64);
        assert_eq!(fs::read(&dest).unwrap(), payload);
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 2);
        let reqs = requests.lock().unwrap();
        assert!(reqs[1]
            .to_ascii_lowercase()
            .contains(&format!("range: bytes={split}-")));
    }

    #[tokio::test]
    async fn download_resumes_same_source_after_stall_timeout() {
        let payload: Vec<u8> = (0..64 * 1024).map(|i| (i % 239) as u8).collect();
        let split = 16 * 1024usize;
        let total = payload.len();
        let server_payload = payload.clone();
        let (addr, count, requests) = spawn_mock_http_server(move |req, idx| {
            if idx == 1 {
                let body = &server_payload[..split];
                (
                    mock_http_response(
                        "200 OK",
                        &[
                            ("Accept-Ranges", "bytes".to_string()),
                            ("Content-Length", total.to_string()),
                        ],
                        body,
                    ),
                    Some(Duration::from_secs(2)),
                )
            } else {
                let start = request_range_start(req).unwrap_or(0) as usize;
                let body = &server_payload[start..];
                (
                    mock_http_response(
                        "206 Partial Content",
                        &[
                            (
                                "Content-Range",
                                format!("bytes {start}-{}/{total}", total - 1),
                            ),
                            ("Content-Length", body.len().to_string()),
                        ],
                        body,
                    ),
                    None,
                )
            }
        })
        .await;

        let tmp = TempDir::new().unwrap();
        let dest = tmp.path().join("stalled.zip");
        let artifact = PlatformArtifact {
            url: format!("http://{addr}/stalled.zip"),
            fallback_url: None,
            version: Some("1.0.0".into()),
            sha256: None,
            sha512: None,
            size: Some(total as u64),
            install_type: "zip".into(),
            app_bundle_name: None,
            silent_args: None,
            package_family_name: None,
        };
        let tuning = DownloadTuning {
            stall_timeout: Duration::from_millis(150),
            max_resume_attempts: 2,
        };
        let metrics = download_with_clients(&artifact, &dest, tuning, |_| async {
            Ok(crate::network::DownloadRouteClients::direct_only(
                    direct_client_builder(),
                ))
        })
        .await
        .expect("stalled stream must resume via Range");
        assert_eq!(metrics.bytes, total as u64);
        assert_eq!(fs::read(&dest).unwrap(), payload);
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert!(requests.lock().unwrap()[1]
            .to_ascii_lowercase()
            .contains(&format!("range: bytes={split}-")));
    }

    #[tokio::test]
    async fn download_resume_content_range_mismatch_falls_back_to_full_redownload() {
        let payload: Vec<u8> = (0..64 * 1024).map(|i| (i % 241) as u8).collect();
        let split = 16 * 1024usize;
        let total = payload.len();
        let server_payload = payload.clone();
        let (addr, count, requests) = spawn_mock_http_server(move |_, idx| {
            match idx {
                1 => (
                    mock_http_response(
                        "200 OK",
                        &[
                            ("Accept-Ranges", "bytes".to_string()),
                            ("Content-Length", total.to_string()),
                        ],
                        &server_payload[..split],
                    ),
                    None,
                ),
                2 => (
                    // Wrong Content-Range start offset must be rejected.
                    mock_http_response(
                        "206 Partial Content",
                        &[
                            ("Content-Range", format!("bytes 0-{}/{total}", total - 1)),
                            ("Content-Length", total.to_string()),
                        ],
                        &server_payload,
                    ),
                    None,
                ),
                _ => (
                    mock_http_response(
                        "200 OK",
                        &[
                            ("Accept-Ranges", "bytes".to_string()),
                            ("Content-Length", total.to_string()),
                        ],
                        &server_payload,
                    ),
                    None,
                ),
            }
        })
        .await;

        let tmp = TempDir::new().unwrap();
        let dest = tmp.path().join("mismatch.zip");
        let artifact = PlatformArtifact {
            url: format!("http://{addr}/mismatch.zip"),
            fallback_url: None,
            version: Some("1.0.0".into()),
            sha256: None,
            sha512: None,
            size: Some(total as u64),
            install_type: "zip".into(),
            app_bundle_name: None,
            silent_args: None,
            package_family_name: None,
        };
        let metrics =
            download_with_clients(&artifact, &dest, DownloadTuning::default(), |_| async {
                Ok(crate::network::DownloadRouteClients::direct_only(
                    direct_client_builder(),
                ))
            })
            .await
            .expect("mismatched Content-Range must safely re-download from scratch");
        assert_eq!(metrics.bytes, total as u64);
        assert_eq!(fs::read(&dest).unwrap(), payload);
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 3);
        let reqs = requests.lock().unwrap();
        assert!(reqs[1].to_ascii_lowercase().contains("range: bytes="));
        assert!(!reqs[2].to_ascii_lowercase().contains("range:"));
    }

    #[tokio::test]
    async fn download_resume_range_ignored_with_200_reuses_full_body() {
        let payload: Vec<u8> = (0..32 * 1024).map(|i| (i % 233) as u8).collect();
        let split = 8 * 1024usize;
        let total = payload.len();
        let server_payload = payload.clone();
        let (addr, count, _) = spawn_mock_http_server(move |_, idx| {
            if idx == 1 {
                (
                    mock_http_response(
                        "200 OK",
                        &[
                            ("Accept-Ranges", "bytes".to_string()),
                            ("Content-Length", total.to_string()),
                        ],
                        &server_payload[..split],
                    ),
                    None,
                )
            } else {
                (
                    mock_http_response(
                        "200 OK",
                        &[
                            ("Accept-Ranges", "bytes".to_string()),
                            ("Content-Length", total.to_string()),
                        ],
                        &server_payload,
                    ),
                    None,
                )
            }
        })
        .await;

        let tmp = TempDir::new().unwrap();
        let dest = tmp.path().join("ignored-range.zip");
        let artifact = PlatformArtifact {
            url: format!("http://{addr}/ignored-range.zip"),
            fallback_url: None,
            version: Some("1.0.0".into()),
            sha256: None,
            sha512: None,
            size: Some(total as u64),
            install_type: "zip".into(),
            app_bundle_name: None,
            silent_args: None,
            package_family_name: None,
        };
        let metrics =
            download_with_clients(&artifact, &dest, DownloadTuning::default(), |_| async {
                Ok(crate::network::DownloadRouteClients::direct_only(
                    direct_client_builder(),
                ))
            })
            .await
            .expect("200 response to Range must be reused as full re-download");
        assert_eq!(metrics.bytes, total as u64);
        assert_eq!(fs::read(&dest).unwrap(), payload);
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn download_resume_retries_are_bounded_to_two_per_source() {
        let payload: Vec<u8> = (0..4096).map(|i| (i % 199) as u8).collect();
        let total = payload.len();
        let server_payload = payload.clone();
        let (addr, count, _) = spawn_mock_http_server(move |req, idx| {
            let start = request_range_start(req).unwrap_or(0) as usize;
            let body_end = (start + 100).min(total);
            let body = &server_payload[start..body_end];
            if idx == 1 && start == 0 {
                (
                    mock_http_response(
                        "200 OK",
                        &[
                            ("Accept-Ranges", "bytes".to_string()),
                            ("Content-Length", total.to_string()),
                        ],
                        body,
                    ),
                    None,
                )
            } else {
                (
                    mock_http_response(
                        "206 Partial Content",
                        &[
                            (
                                "Content-Range",
                                format!("bytes {start}-{}/{total}", total - 1),
                            ),
                            ("Content-Length", (total - start).to_string()),
                        ],
                        body,
                    ),
                    None,
                )
            }
        })
        .await;

        let tmp = TempDir::new().unwrap();
        let dest = tmp.path().join("bounded.zip");
        let artifact = PlatformArtifact {
            url: format!("http://{addr}/bounded.zip"),
            fallback_url: None,
            version: Some("1.0.0".into()),
            sha256: None,
            sha512: None,
            size: Some(total as u64),
            install_type: "zip".into(),
            app_bundle_name: None,
            silent_args: None,
            package_family_name: None,
        };
        let err = download_with_clients(&artifact, &dest, DownloadTuning::default(), |_| async {
            Ok(crate::network::DownloadRouteClients::direct_only(
                    direct_client_builder(),
                ))
        })
        .await
        .expect_err("persistent truncation must fail after bounded resume retries");
        assert_eq!(err.stage, "download");
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 3);
        assert!(!dest.exists());
    }

    #[tokio::test]
    async fn download_failure_preserves_all_attempt_route_errors() {
        let (proxy_addr, _, _) = spawn_mock_http_server(|_, _| {
            (
                mock_http_response(
                    "502 Bad Gateway",
                    &[("Content-Length", "0".to_string())],
                    b"",
                ),
                None,
            )
        })
        .await;

        let make_client = move |_url: String| {
            let proxy_addr = proxy_addr;
            async move {
                Ok(crate::network::DownloadRouteClients::direct_only(
                    proxy_client_builder(proxy_addr),
                ))
            }
        };
        let tmp = TempDir::new().unwrap();
        let dest = tmp.path().join("chain.zip");
        let artifact = PlatformArtifact {
            url: "http://dl.lven.asia/apps/claude/pkg.zip".into(),
            fallback_url: Some("http://downloads.claude.ai/releases/pkg.zip".into()),
            version: Some("19.39161.8".into()),
            sha256: None,
            sha512: None,
            size: None,
            install_type: "zip".into(),
            app_bundle_name: None,
            silent_args: None,
            package_family_name: None,
        };
        let err = download_with_clients(&artifact, &dest, DownloadTuning::default(), make_client)
            .await
            .expect_err("all routes returning 502 must fail");
        assert_eq!(err.stage, "download");
        assert_eq!(err.route.as_deref(), Some("国内加速 -> 官方源"));
        assert!(
            err.message.contains("国内加速"),
            "first-hop domestic error must be preserved: {}",
            err.message
        );
        assert!(
            err.message.contains("官方源"),
            "fallback official error must be preserved: {}",
            err.message
        );
        assert!(
            err.message.contains(" | "),
            "errors must be joined: {}",
            err.message
        );
        assert_eq!(
            err.message.matches("HTTP 502").count(),
            2,
            "{}",
            err.message
        );

        let (props, ctx) = build_install_failure_telemetry(AppId::Claude, &err);
        let telemetry_error = props["error"].as_str().unwrap();
        assert!(telemetry_error.contains("国内加速"));
        assert!(telemetry_error.contains("官方源"));
        assert_eq!(props["route"], serde_json::json!("国内加速 -> 官方源"));
        assert_eq!(ctx["route"], serde_json::json!("国内加速 -> 官方源"));
    }
}
