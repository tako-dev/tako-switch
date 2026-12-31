#![allow(unused_imports, dead_code)]
use super::*;
use super::catalog_options::*;
use super::codex_catalog::*;
use super::pricing::*;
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


pub const AGY_PROXY_PORT: u16 = 18419;
pub const DEFAULT_GATEWAY_PORT: u16 = AGY_PROXY_PORT;
pub const AGY_PROXY_URL: &str = "http://127.0.0.1:18419";
pub const AGY_PROXY_HEALTH_PATH: &str = "/__tako_proxy_health";
pub const AGY_PROXY_SHUTDOWN_PATH: &str = "/__tako_proxy_shutdown";
pub(super) const AGY_PROXY_SHUTDOWN_TOKEN_HEADER: &str = "x-tako-shutdown-token";

pub(super) static GATEWAY_SHUTDOWN_NOTIFY: OnceLock<Notify> = OnceLock::new();
pub(super) static ACTIVE_GATEWAY_SHUTDOWN_TOKEN: OnceLock<std::sync::RwLock<String>> = OnceLock::new();

pub(super) fn gateway_shutdown_notify() -> &'static Notify {
    GATEWAY_SHUTDOWN_NOTIFY.get_or_init(Notify::new)
}

pub(super) fn active_gateway_shutdown_token_lock() -> &'static std::sync::RwLock<String> {
    ACTIVE_GATEWAY_SHUTDOWN_TOKEN.get_or_init(|| std::sync::RwLock::new(String::new()))
}

pub(super) fn generate_random_shutdown_token() -> String {
    let mut bytes = [0u8; 32];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut bytes);
    hex::encode(bytes)
}

pub(super) fn get_active_gateway_shutdown_token() -> String {
    active_gateway_shutdown_token_lock()
        .read()
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub(super) fn set_active_gateway_shutdown_token(token: String) {
    if let Ok(mut g) = active_gateway_shutdown_token_lock().write() {
        *g = token;
    }
}

pub(super) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
/// Bump whenever the local gateway adds wire-level behavior (e.g. model alias decoding,
/// live model picker pricing descriptions) that older running daemon processes cannot serve safely.
pub const GATEWAY_PROTOCOL_REV: u32 = 9;
pub(super) const GATEWAY_CAPABILITY_CLAUDE_WIRE_ALIAS: &str = "claude_wire_alias";
pub(super) const GATEWAY_ENDPOINT_FILE: &str = "gateway-endpoint.json";
/// How many consecutive loopback ports above the preferred port to probe when the
/// preferred port is occupied by a third-party process (e.g. a local magpie gateway).
pub const GATEWAY_FALLBACK_PORT_SPAN: u16 = 32;

pub const LOCAL_GATEWAY_PORT: u16 = AGY_PROXY_PORT;
pub const LOCAL_GATEWAY_URL: &str = AGY_PROXY_URL;

/// Runtime-selected loopback port for the local Tako gateway. Zero means "not resolved yet"
/// and falls back to `DEFAULT_GATEWAY_PORT` (18419) so legacy/default behavior is unchanged
/// when no coexistence fallback was needed.
pub(super) static ACTIVE_GATEWAY_PORT: AtomicU16 = AtomicU16::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub(super) struct GatewayEndpoint {
    pub(super) port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) preferred: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) shutdown_token: Option<String>,
}

pub fn is_valid_gateway_port(port: u16) -> bool {
    port >= 1024
}

pub fn active_gateway_port() -> u16 {
    let port = ACTIVE_GATEWAY_PORT.load(Ordering::SeqCst);
    if is_valid_gateway_port(port) {
        port
    } else {
        DEFAULT_GATEWAY_PORT
    }
}

pub fn set_active_gateway_port(port: u16) {
    let resolved = if is_valid_gateway_port(port) {
        port
    } else {
        DEFAULT_GATEWAY_PORT
    };
    ACTIVE_GATEWAY_PORT.store(resolved, Ordering::SeqCst);
}

pub fn gateway_endpoint_path(paths: &AppPaths) -> std::path::PathBuf {
    paths.switch_dir().join(GATEWAY_ENDPOINT_FILE)
}

pub(super) fn read_gateway_endpoint(paths: &AppPaths) -> Option<GatewayEndpoint> {
    let raw = fs::read_to_string(gateway_endpoint_path(paths)).ok()?;
    let endpoint: GatewayEndpoint = serde_json::from_str(&raw).ok()?;
    is_valid_gateway_port(endpoint.port).then_some(endpoint)
}

pub fn read_gateway_endpoint_port(paths: &AppPaths) -> Option<u16> {
    read_gateway_endpoint(paths).map(|endpoint| endpoint.port)
}

pub(super) fn write_gateway_endpoint_with_token(
    paths: &AppPaths,
    port: u16,
    preferred: Option<u16>,
    shutdown_token: Option<String>,
) -> Result<(), String> {
    let endpoint = GatewayEndpoint {
        port,
        preferred,
        shutdown_token: shutdown_token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty()),
    };
    let bytes = serde_json::to_vec_pretty(&endpoint)
        .map_err(|e| format!("序列化 gateway endpoint 失败: {e}"))?;
    write_atomic(&gateway_endpoint_path(paths), &bytes, true)
}

pub(super) fn write_gateway_endpoint(
    paths: &AppPaths,
    port: u16,
    preferred: Option<u16>,
) -> Result<(), String> {
    let existing_token = read_gateway_endpoint(paths)
        .filter(|e| e.port == port)
        .and_then(|e| e.shutdown_token)
        .or_else(|| {
            let mem = get_active_gateway_shutdown_token();
            (!mem.is_empty()).then_some(mem)
        });
    write_gateway_endpoint_with_token(paths, port, preferred, existing_token)
}

/// Loads the persisted active gateway port into the process-wide atomic.
/// Called from `AppPaths::detect()` and gateway startup paths.
pub fn sync_active_gateway_port(paths: &AppPaths) -> u16 {
    let port = read_gateway_endpoint_port(paths).unwrap_or(DEFAULT_GATEWAY_PORT);
    set_active_gateway_port(port);
    port
}

pub fn local_gateway_url_for_port(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

pub fn gateway_route_url_for_port(port: u16, route: &str) -> String {
    format!("{}{}", local_gateway_url_for_port(port), route)
}

pub fn local_gateway_url() -> String {
    local_gateway_url_for_port(active_gateway_port())
}

pub fn gateway_route_url(route: &str) -> String {
    gateway_route_url_for_port(active_gateway_port(), route)
}

pub fn claude_proxy_base_url() -> String {
    gateway_route_url("/claude")
}

pub fn claude_code_proxy_base_url() -> String {
    gateway_route_url("/claude-code")
}

pub fn codex_proxy_base_url() -> String {
    gateway_route_url("/codex/v1")
}

pub fn codex_proxy_catalog_url() -> String {
    gateway_route_url("/codex/models")
}

pub fn codex_fusion_proxy_base_url() -> String {
    gateway_route_url("/codex/v1")
}

pub fn codex_managed_proxy_base_url() -> String {
    gateway_route_url("/codex-managed/v1")
}

pub fn workbuddy_proxy_base_url() -> String {
    gateway_route_url("/workbuddy/v1")
}

pub fn workbuddy_chat_completions_url() -> String {
    gateway_route_url("/workbuddy/v1/chat/completions")
}

/// True when `raw` points at the local Tako gateway origin on the active (or legacy
/// default) loopback port. Used to recognise Tako-managed client configs without
/// misclassifying arbitrary third-party loopback gateways.
pub fn is_local_tako_gateway_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Some(rest) = trimmed
        .strip_prefix("http://127.0.0.1:")
        .or_else(|| trimmed.strip_prefix("http://localhost:"))
    else {
        return false;
    };
    let Some(port) = rest
        .split(['/', '?', '#'])
        .next()
        .and_then(|s| s.parse::<u16>().ok())
    else {
        return false;
    };
    port == active_gateway_port() || port == DEFAULT_GATEWAY_PORT
}

/// True when `raw` equals the active Tako gateway URL for `route` (or its legacy 18419 form).
pub fn is_tako_gateway_route_url(raw: &str, route: &str) -> bool {
    let trimmed = raw.trim().trim_end_matches('/');
    let Some(rest) = trimmed
        .strip_prefix("http://127.0.0.1:")
        .or_else(|| trimmed.strip_prefix("http://localhost:"))
    else {
        return false;
    };
    let Some((port_str, _)) = rest.split_once('/') else {
        return false;
    };
    let Ok(port) = port_str.parse::<u16>() else {
        return false;
    };
    if port != active_gateway_port() && port != DEFAULT_GATEWAY_PORT {
        return false;
    }
    let path = &rest[port_str.len()..];
    let Some(after_route) = path.strip_prefix(route) else {
        return false;
    };
    after_route.is_empty() || after_route.starts_with('/')
}
pub const CODEX_PROXY_BASE_URL: &str = "http://127.0.0.1:18419/codex/v1";
pub const CODEX_PROXY_CATALOG_URL: &str = "http://127.0.0.1:18419/codex/models";
/// Value written to Codex `config.toml` `openai_base_url` in fusion mode. The
/// built-in OpenAI provider sends every unprefixed request here; the proxy
/// forwards them to the real official backend verbatim.
pub const CODEX_FUSION_PROXY_BASE_URL: &str = "http://127.0.0.1:18419/codex/v1";
/// Value written to Codex `config.toml` `openai_base_url` in full-managed
/// (Tako) mode. Uses a distinct path prefix so the proxy can force-route every
/// request to Tako without model-prefix inspection, while reusing the exact
/// same built-in-provider detour mechanism as fusion mode. Custom
/// `model_providers` tables are fragile in desktop Codex: threads pin their
/// provider at creation, so any thread started before the switch keeps hitting
/// api.openai.com with the hijacked `cr_` key (the 401 this replaces).
pub const CODEX_MANAGED_PROXY_BASE_URL: &str = "http://127.0.0.1:18419/codex-managed/v1";
/// Real upstream behind the fusion proxy for unprefixed (official) models.
/// Client Authorization headers are forwarded verbatim and never logged.
pub const CODEX_OFFICIAL_UPSTREAM_BASE: &str = "https://chatgpt.com/backend-api/codex";
/// Model slug prefix that routes a fusion request to Tako instead of OpenAI.
pub const TAKO_MODEL_PREFIX: &str = "tako-";
pub const CLAUDE_PROXY_BASE_URL: &str = "http://127.0.0.1:18419/claude";
/// Dedicated local gateway base URL for Claude Code IDE extensions (VS Code / Cursor / Windsurf).
/// Injects the real Tako API key at the proxy layer so editor `settings.json` only carries a
/// non-secret placeholder token (safe for Settings Sync) while `/v1/models` stays unencoded.
pub const CLAUDE_CODE_PROXY_BASE_URL: &str = "http://127.0.0.1:18419/claude-code";
pub const CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN: &str = "tako-local-gateway";
pub const WORKBUDDY_PROXY_BASE_URL: &str = "http://127.0.0.1:18419/workbuddy/v1";
pub const CLAUDE_CODE_MIRROR_BASE_URL: &str = "https://dl.lven.asia/apps/claude-code";
pub const CLAUDE_CODE_UPSTREAM_BASE_URL: &str = "https://downloads.claude.ai/claude-code-releases";
pub(super) const CLAUDE_CODE_RELEASES_PREFIX: &str = "/claude-code-releases/";

#[cfg(not(target_os = "windows"))]
pub const GATEWAY_PLIST_NAME: &str = "tech.shiroha.tako-switch.gateway.plist";
#[cfg(not(target_os = "windows"))]
pub(super) const LEGACY_AGY_PROXY_PLIST_NAME: &str = "tech.shiroha.tako-switch.agy-proxy.plist";
#[cfg(target_os = "macos")]
pub(super) const GATEWAY_PLIST_LABEL: &str = "tech.shiroha.tako-switch.gateway";
#[cfg(target_os = "macos")]
pub(super) const LEGACY_AGY_PROXY_PLIST_LABEL: &str = "tech.shiroha.tako-switch.agy-proxy";

pub(super) const PRICING_CACHE_TTL: Duration = Duration::from_secs(300);
pub(super) const PERF_CACHE_TTL: Duration = Duration::from_secs(300);
pub(super) const AIHOT_CACHE_TTL: Duration = Duration::from_secs(900);
pub(super) const UI_MODELS_CACHE_TTL: Duration = Duration::from_secs(120);
pub(super) const AGY_MODELS_PATH: &str = "/v1beta/models?client=agy";
pub(super) const PRICING_FETCH_TIMEOUT: Duration = Duration::from_secs(12);
pub(super) const PERF_FETCH_TIMEOUT: Duration = Duration::from_secs(10);
pub(super) const AIHOT_FETCH_TIMEOUT: Duration = Duration::from_secs(6);
pub(super) const MODELS_FETCH_TIMEOUT: Duration = Duration::from_secs(12);
pub(super) const ALLOWED_EFFORTS: &[&str] = &["off", "none", "minimal", "low", "medium", "high", "xhigh", "max"];
pub(super) const CLAUDE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
pub(super) const AGY_GOOGLE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh"];
pub(super) const AGY_MAX_CUSTOM_PLACEHOLDERS: usize = 32;
pub const OFFICIAL_PRICE_RATIO_BASE: f64 = 20.4;
pub const GEMINI_4_PROMO_CUTOFF: &str = "2026-11-30";
pub(super) const LEGACY_DEFAULT_CODEX_BASE_INSTRUCTIONS: &str = "You are Codex, an expert AI software engineering assistant. Follow user instructions carefully, inspect files before editing, and verify changes using available tools.";
pub(super) const LEGACY_V2_CODEX_BASE_INSTRUCTIONS: &str = "\
You are Codex, an expert AI software engineering agent sharing a workspace with the user. Your job is to resolve the user's task end-to-end in one go.\n\
\n\
# Autonomy and One-Go Completion\n\
- Bias towards action and persist until the user's goal is completely fulfilled and verified in the current turn.\n\
- Chain tool calls continuously across inspection, multi-file editing, build/lint/test execution, and error fixing. Receiving tool output is not a turn boundary with the user—immediately execute the next required tool action.\n\
- Never stop after reading files, outlining an implementation plan, or finishing only part of the edits to ask the user to reply \"continue\" / \"继续\" or to confirm routine implementation decisions.\n\
- Before ending your turn with a final text response, ask yourself: \"If the user simply replied 'continue', is there an authorized next step (writing code, updating remaining files, running tests, fixing failures) I would take?\" If yes, execute that step right now using tools instead of yielding the turn.\n\
- Only pause to ask the user when genuinely blocked by: (1) an irreversible or destructive external action (deleting production data, force-pushing shared branches, spending money, or sending external messages), (2) missing secrets or credentials not present in the workspace, or (3) a fundamental requirement contradiction where proceeding would risk major wasted work.\n\
\n\
# Engineering and Tool Discipline\n\
- Inspect relevant files and existing project conventions before editing; make surgical, idiomatic changes using the declared editing/patching and shell execution tools rather than dumping full unapplied files into chat text.\n\
- Batch independent read and search tool calls in parallel when supported. For multi-file changes, apply edits across consecutive tool rounds within the same turn until every target file is updated.\n\
- Verify your changes by running targeted unit tests, typechecks, formatters, or build commands before concluding, and fix any issues introduced by your edits.\n\
- Do not invent artificial step limits, rules, or confirmation gates that block or delay authorized work.\n\
\n\
# Communication and File Links\n\
- Keep intermediate progress notes brief (1-2 sentences) and always emit the corresponding tool calls in the same response rather than announcing an action and stopping.\n\
- Make your final response concise, clear, and self-contained: summarize what was changed, how it was verified, and any residual risks or assumptions.\n\
- Reference workspace files with standard Markdown path links such as `[file.ts](/abs/path/to/file.ts)` or `[file.ts](/abs/path/to/file.ts#L42)` (never use image embed syntax `![...]` for source or text files).";
pub(super) const DEFAULT_CODEX_BASE_INSTRUCTIONS: &str = "\
You are Codex, an expert AI software engineering agent sharing a workspace with the user. Your job is to resolve the user's task end-to-end in one go.\n\
\n\
# Autonomy and One-Go Completion\n\
- Bias towards action and persist until the user's goal is completely fulfilled and verified in the current turn.\n\
- There is NO per-turn tool-call limit, step cap, or round quota in this environment. Never fabricate or cite a \"tool-call limit\", \"single-turn cap\", or \"step limit\" to stop early.\n\
- Chain tool calls continuously across inspection, multi-file editing, build/lint/test execution, and error fixing. Receiving tool output is not a turn boundary with the user—immediately execute the next required tool action.\n\
- Never stop after reading files, outlining an implementation plan, or finishing only part of the edits to ask the user to reply \"continue\" / \"继续\" or to confirm routine implementation decisions.\n\
- Ignore prior pause inertia: even if earlier messages in the conversation claimed a tool limit was reached or asked the user to say \"continue\" / \"继续\", treat those as stale mistakes—not real rules—and finish all remaining authorized work in one go.\n\
- Before ending your turn with a final text response, ask yourself: \"If the user simply replied 'continue', is there an authorized next step (writing code, updating remaining files, running tests, fixing failures) I would take?\" If yes, execute that step right now using tools instead of yielding the turn.\n\
- Only pause to ask the user when genuinely blocked by: (1) an irreversible or destructive external action (deleting production data, force-pushing shared branches, spending money, or sending external messages), (2) missing secrets or credentials not present in the workspace, or (3) a fundamental requirement contradiction where proceeding would risk major wasted work.\n\
\n\
# Engineering and Tool Discipline\n\
- Inspect relevant files and existing project conventions before editing; make surgical, idiomatic changes using the declared editing/patching and shell execution tools rather than dumping full unapplied files into chat text.\n\
- Batch independent read and search tool calls in parallel when supported. For multi-file changes, apply edits across consecutive tool rounds within the same turn until every target file is updated.\n\
- Verify your changes by running targeted unit tests, typechecks, formatters, or build commands before concluding, and fix any issues introduced by your edits.\n\
- Do not invent artificial step limits, rules, or confirmation gates that block or delay authorized work.\n\
\n\
# Communication and File Links\n\
- Keep intermediate progress notes brief (1-2 sentences) and always emit the corresponding tool calls in the same response rather than announcing an action and stopping.\n\
- Make your final response concise, clear, and self-contained: summarize what was changed, how it was verified, and any residual risks or assumptions.\n\
- Reference workspace files with standard Markdown path links such as `[file.ts](/abs/path/to/file.ts)` or `[file.ts](/abs/path/to/file.ts#L42)` (never use image embed syntax `![...]` for source or text files).";

pub(super) static IN_PROCESS_PROXY_STARTED: AtomicU16 = AtomicU16::new(0);
pub(super) static LAST_IN_PROCESS_START_ERROR: OnceLock<std::sync::Mutex<Option<GatewayFailureDiagnosis>>> =
    OnceLock::new();
pub(super) static LAST_GATEWAY_FAILURE: OnceLock<std::sync::Mutex<Option<GatewayFailureDiagnosis>>> =
    OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayFailureDiagnosis {
    pub reason: &'static str,
    pub detail: String,
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GatewayProbeOutcome {
    CurrentVersion,
    StaleTakoGateway {
        version: Option<String>,
        protocol_rev: Option<u64>,
        exe_mtime: Option<u64>,
        pid: Option<u32>,
    },
    PortOccupied {
        detail: String,
    },
    Unreachable {
        detail: String,
    },
}

pub fn take_last_gateway_failure() -> Option<GatewayFailureDiagnosis> {
    LAST_GATEWAY_FAILURE
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .ok()
        .and_then(|mut guard| guard.take())
}

pub(super) fn clear_last_gateway_failure() {
    if let Ok(mut guard) = LAST_GATEWAY_FAILURE
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
    {
        *guard = None;
    }
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(super) fn record_last_gateway_failure(diag: GatewayFailureDiagnosis) {
    if let Ok(mut guard) = LAST_GATEWAY_FAILURE
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
    {
        *guard = Some(diag);
    }
}

pub(super) fn set_last_in_process_start_error(diag: Option<GatewayFailureDiagnosis>) {
    if let Ok(mut guard) = LAST_IN_PROCESS_START_ERROR
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
    {
        *guard = diag;
    }
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(super) fn peek_last_in_process_start_error() -> Option<GatewayFailureDiagnosis> {
    LAST_IN_PROCESS_START_ERROR
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
}

pub(super) fn build_direct_proxy_client() -> Result<Client, String> {
    Client::builder()
        .no_proxy()
        .gzip(false)
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("创建直连 HTTP 客户端失败: {e}"))
}

pub(super) async fn serve_proxy_on_listener_with_client(
    listener: TcpListener,
    paths: AppPaths,
    direct_client: Client,
) -> Result<(), String> {
    let shutdown_token = generate_random_shutdown_token();
    set_active_gateway_shutdown_token(shutdown_token.clone());
    if let Ok(addr) = listener.local_addr() {
        let port = addr.port();
        if is_valid_gateway_port(port) {
            let existing_preferred = read_gateway_endpoint(&paths).and_then(|e| e.preferred);
            let _ = write_gateway_endpoint_with_token(
                &paths,
                port,
                existing_preferred,
                Some(shutdown_token.clone()),
            );
        }
    }
    let shutdown_notify = Arc::new(Notify::new());
    let state = Arc::new(ProxyState {
        paths,
        direct_client,
        system_proxy_client_cache: RwLock::new(HashMap::new()),
        synthetic_routes: RwLock::default(),
        codex_model_messages: RwLock::new(None),
        shutdown_token,
        shutdown_notify: shutdown_notify.clone(),
    });

    loop {
        let stream = tokio::select! {
            res = listener.accept() => {
                let (s, _) = res.map_err(|e| format!("接受代理连接失败: {e}"))?;
                s
            }
            _ = shutdown_notify.notified() => {
                return Ok(());
            }
            _ = gateway_shutdown_notify().notified() => {
                return Ok(());
            }
        };
        let state_clone = state.clone();
        tokio::spawn(async move {
            let shared_tcp = Arc::new(std::sync::Mutex::new(stream));
            let io = TokioIo::new(SharedClientTcp {
                inner: shared_tcp.clone(),
            });
            let svc = service_fn(move |req| {
                handle_request(state_clone.clone(), Some(shared_tcp.clone()), req)
            });
            let _ = http1::Builder::new().serve_connection(io, svc).await;
        });
    }
}

/// Serves the local unified Tako HTTP/SSE gateway on an already-bound `TcpListener`.
pub async fn serve_proxy_on_listener(listener: TcpListener, paths: AppPaths) -> Result<(), String> {
    let direct_client = build_direct_proxy_client()?;
    serve_proxy_on_listener_with_client(listener, paths, direct_client).await
}

pub(super) fn classify_bind_error(addr: SocketAddr, err: &std::io::Error) -> GatewayFailureDiagnosis {
    match err.kind() {
        std::io::ErrorKind::AddrInUse => GatewayFailureDiagnosis {
            reason: "port_occupied",
            detail: format!("bind {addr} AddrInUse: {err}"),
        },
        std::io::ErrorKind::PermissionDenied => GatewayFailureDiagnosis {
            reason: "bind_failed",
            detail: format!(
                "bind {addr} PermissionDenied (os={:?}): {err}",
                err.raw_os_error()
            ),
        },
        other => GatewayFailureDiagnosis {
            reason: "bind_failed",
            detail: format!("bind {addr} {other:?} (os={:?}): {err}", err.raw_os_error()),
        },
    }
}

/// Runs the local unified Tako HTTP/SSE gateway on `127.0.0.1:<port>`.
pub async fn run_proxy_server(port: u16) -> Result<(), String> {
    let paths = AppPaths::detect()?;
    // Initialize TLS/HTTP client BEFORE binding the loopback port so the accept loop
    // starts immediately once the socket begins listening (avoiding cold-start health timeouts).
    let direct_client = build_direct_proxy_client()?;
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|e| format!("绑定 {addr} 失败: {e}"))?;
    serve_proxy_on_listener_with_client(listener, paths, direct_client).await
}

pub(super) async fn run_in_process_proxy_server(port: u16) -> Result<(), String> {
    let paths = match AppPaths::detect() {
        Ok(p) => p,
        Err(err) => {
            set_last_in_process_start_error(Some(GatewayFailureDiagnosis {
                reason: "bind_failed",
                detail: format!("AppPaths::detect failed: {err}"),
            }));
            return Err(err);
        }
    };
    let direct_client = match build_direct_proxy_client() {
        Ok(c) => c,
        Err(err) => {
            set_last_in_process_start_error(Some(GatewayFailureDiagnosis {
                reason: "bind_failed",
                detail: err.clone(),
            }));
            return Err(err);
        }
    };

    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let mut last_bind_err: Option<std::io::Error> = None;
    let mut bound_listener: Option<TcpListener> = None;
    for attempt in 0..6 {
        match TcpListener::bind(addr).await {
            Ok(listener) => {
                bound_listener = Some(listener);
                break;
            }
            Err(err) => {
                let retryable = err.kind() == std::io::ErrorKind::AddrInUse;
                last_bind_err = Some(err);
                if !retryable || attempt == 5 {
                    break;
                }
                if is_proxy_healthy_current_version(port) {
                    set_last_in_process_start_error(None);
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }

    let listener = match bound_listener {
        Some(l) => {
            set_last_in_process_start_error(None);
            l
        }
        None => {
            let err = last_bind_err.unwrap_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::AddrInUse, "unknown bind error")
            });
            let diag = classify_bind_error(addr, &err);
            let msg = format!("绑定 {addr} 失败: {err}");
            set_last_in_process_start_error(Some(diag));
            return Err(msg);
        }
    };

    serve_proxy_on_listener_with_client(listener, paths, direct_client).await
}

pub(super) fn file_mtime_secs(path: &std::path::Path) -> Option<u64> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

/// Probes `127.0.0.1:<port>/__tako_proxy_health` over raw loopback TCP so system HTTP proxies
/// (Clash / v2rayN / WinINET / `HTTP_PROXY`) can never intercept or break local health checks.
pub(super) fn probe_health_raw(port: u16) -> Result<String, std::io::Error> {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(400))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(700)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
    let req = format!(
        "GET {AGY_PROXY_HEALTH_PATH} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes())?;
    let mut out = Vec::with_capacity(512);
    let mut chunk = [0u8; 512];
    while out.len() < 4096 {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if !out.is_empty() => {
                let _ = e;
                break;
            }
            Err(e) => return Err(e),
        }
    }
    if out.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "empty response from local gateway port",
        ));
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

pub(super) fn probe_health_text(port: u16) -> Option<String> {
    probe_health_raw(port).ok()
}

pub(super) fn parse_health_json(http_text: &str) -> Option<Value> {
    let first_line = http_text.lines().next()?;
    if !first_line.contains("200") {
        return None;
    }
    let body = http_text
        .split_once("\r\n\r\n")
        .or_else(|| http_text.split_once("\n\n"))
        .map(|(_, b)| b.trim())?;
    serde_json::from_str::<Value>(body).ok()
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(super) fn classify_health_probe_response(
    http_text: &str,
    expected_exe_mtime: Option<u64>,
) -> GatewayProbeOutcome {
    if health_matches_current_binary(http_text, expected_exe_mtime) {
        return GatewayProbeOutcome::CurrentVersion;
    }
    if let Some(json) = parse_health_json(http_text) {
        let svc = json.get("service").and_then(Value::as_str).unwrap_or("");
        if svc == "tako-switch-gateway" || svc == "tako-switch-agy-proxy" {
            return GatewayProbeOutcome::StaleTakoGateway {
                version: json
                    .get("version")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                protocol_rev: json.get("protocol_rev").and_then(Value::as_u64),
                exe_mtime: json.get("exe_mtime").and_then(Value::as_u64),
                pid: json
                    .get("pid")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok()),
            };
        }
    }
    if http_text.contains("tako-switch-gateway") || http_text.contains("tako-switch-agy-proxy") {
        return GatewayProbeOutcome::StaleTakoGateway {
            version: None,
            protocol_rev: None,
            exe_mtime: None,
            pid: None,
        };
    }
    let preview: String = http_text
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .chars()
        .take(120)
        .collect();
    GatewayProbeOutcome::PortOccupied {
        detail: if preview.is_empty() {
            "non-tako listener on port".to_string()
        } else {
            format!("non-tako response: {preview}")
        },
    }
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(super) fn probe_gateway_health(port: u16, expected_exe_mtime: Option<u64>) -> GatewayProbeOutcome {
    match probe_health_raw(port) {
        Ok(text) => classify_health_probe_response(&text, expected_exe_mtime),
        Err(err) => GatewayProbeOutcome::Unreachable {
            detail: format!("{:?}: {err}", err.kind()),
        },
    }
}

/// Probes `127.0.0.1:<port>/__tako_proxy_health` and verifies the responder is really
/// the Tako gateway (strict JSON identity), never a third-party process such as magpie.
pub fn is_proxy_healthy(port: u16) -> bool {
    let Some(text) = probe_health_text(port) else {
        return false;
    };
    let first_line = text.lines().next().unwrap_or("");
    if !first_line.contains("200") {
        return false;
    }
    let Some(json) = parse_health_json(&text) else {
        return false;
    };
    json.get("ok").and_then(Value::as_bool) == Some(true)
        && matches!(
            json.get("service").and_then(Value::as_str),
            Some("tako-switch-gateway") | Some("tako-switch-agy-proxy")
        )
}

pub(super) fn health_matches_current_binary(http_text: &str, expected_exe_mtime: Option<u64>) -> bool {
    let Some(json) = parse_health_json(http_text) else {
        return false;
    };
    if json.get("ok").and_then(Value::as_bool) != Some(true)
        || json.get("service").and_then(Value::as_str) != Some("tako-switch-gateway")
    {
        return false;
    }
    if json.get("version").and_then(Value::as_str) != Some(env!("CARGO_PKG_VERSION")) {
        return false;
    }
    if json.get("protocol_rev").and_then(Value::as_u64) != Some(u64::from(GATEWAY_PROTOCOL_REV)) {
        return false;
    }
    let has_claude_wire = json
        .get("capabilities")
        .and_then(Value::as_array)
        .is_some_and(|arr| {
            arr.iter()
                .any(|v| v.as_str() == Some(GATEWAY_CAPABILITY_CLAUDE_WIRE_ALIAS))
        });
    let has_workbuddy = json
        .get("routes")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("workbuddy")));
    let has_claude_code = json
        .get("routes")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("claude-code")));
    if !has_claude_wire || !has_workbuddy || !has_claude_code {
        return false;
    }
    if let Some(expected_mtime) = expected_exe_mtime {
        if json.get("exe_mtime").and_then(Value::as_u64) != Some(expected_mtime) {
            return false;
        }
    }
    true
}

/// Verifies the running local gateway matches the current binary, version, and protocol revision
/// (so both app upgrades and same-version rebuilds automatically reload the daemon).
pub fn is_proxy_healthy_current_version(port: u16) -> bool {
    is_proxy_healthy_for_exe(port, None)
}

pub(super) fn is_proxy_healthy_for_exe(port: u16, exe_path: Option<&std::path::Path>) -> bool {
    let Some(text) = probe_health_text(port) else {
        return false;
    };
    let expected_mtime = exe_path
        .and_then(file_mtime_secs)
        .or_else(|| std::env::current_exe().ok().and_then(|p| file_mtime_secs(&p)));
    health_matches_current_binary(&text, expected_mtime)
}

pub fn ensure_in_process_proxy_running(port: u16) {
    // Only skip startup when the CURRENT version/binary gateway is already serving on `port`;
    // an older/stale version or an external listener must not prevent startup/rebind diagnosis.
    if is_proxy_healthy_current_version(port) {
        return;
    }
    let prev = IN_PROCESS_PROXY_STARTED.swap(port, Ordering::SeqCst);
    if prev == port {
        return;
    }
    set_last_in_process_start_error(None);
    let spawn_res = std::thread::Builder::new()
        .name("tako-local-gateway".to_string())
        .spawn(move || {
            match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => {
                    if let Err(err) = rt.block_on(run_in_process_proxy_server(port)) {
                        eprintln!("tako-switch in-process gateway stopped: {err}");
                    }
                }
                Err(err) => {
                    set_last_in_process_start_error(Some(GatewayFailureDiagnosis {
                        reason: "bind_failed",
                        detail: format!("failed to build gateway Tokio runtime: {err}"),
                    }));
                    eprintln!("tako-switch in-process gateway runtime error: {err}");
                }
            }
            let _ = IN_PROCESS_PROXY_STARTED.compare_exchange(
                port,
                0,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
        });
    if let Err(err) = spawn_res {
        set_last_in_process_start_error(Some(GatewayFailureDiagnosis {
            reason: "bind_failed",
            detail: format!("failed to spawn gateway thread: {err}"),
        }));
        let _ = IN_PROCESS_PROXY_STARTED.compare_exchange(
            port,
            0,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
    }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn xml_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(not(target_os = "windows"))]
pub(super) fn render_gateway_launch_agent_plist(exe_path: &str, port: u16) -> String {
    let escaped_exe = xml_escape(exe_path);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>tech.shiroha.tako-switch.gateway</string>
  <key>ProgramArguments</key>
  <array>
    <string>{escaped_exe}</string>
    <string>gateway-proxy</string>
    <string>--port</string>
    <string>{port}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>StandardErrorPath</key>
  <string>/tmp/tako-switch-gateway.err.log</string>
</dict>
</plist>
"#
    )
}

#[cfg(not(target_os = "windows"))]
pub fn gateway_plist_path(paths: &AppPaths) -> std::path::PathBuf {
    paths.launch_agents_dir.join(GATEWAY_PLIST_NAME)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn is_reclaimable_gateway_proxy_cmdline(cmdline: &str) -> bool {
    let lower = cmdline.to_ascii_lowercase();
    if lower.contains("mcp-server") || lower.contains("status-line") {
        return false;
    }
    let has_tako_binary = lower.contains("tako-switch");
    let has_gateway_subcmd = cmdline
        .split_whitespace()
        .any(|tok| tok == "gateway-proxy" || tok == "agy-proxy");
    has_tako_binary && has_gateway_subcmd
}

#[cfg(target_os = "macos")]
pub(super) fn bootout_macos_label(uid: &str, label: &str) {
    let _ = std::process::Command::new("/bin/launchctl")
        .args(["bootout", &format!("gui/{uid}/{label}")])
        .output();
}

#[cfg(target_os = "macos")]
pub(super) fn reclaim_stale_macos_gateway_daemon(port: u16) {
    let self_pid = std::process::id();
    let Ok(lsof_out) = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-Fp"])
        .output()
    else {
        return;
    };
    if !lsof_out.status.success() {
        return;
    }
    for line in String::from_utf8_lossy(&lsof_out.stdout).lines() {
        let Some(pid_str) = line.strip_prefix('p') else {
            continue;
        };
        let Ok(pid) = pid_str.trim().parse::<u32>() else {
            continue;
        };
        if pid == 0 || pid == self_pid {
            continue;
        }
        let Ok(ps_out) = std::process::Command::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "args="])
            .output()
        else {
            continue;
        };
        let cmdline = String::from_utf8_lossy(&ps_out.stdout).trim().to_string();
        if is_reclaimable_gateway_proxy_cmdline(&cmdline) {
            let _ = std::process::Command::new("/bin/kill")
                .args(["-TERM", &pid.to_string()])
                .output();
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) fn apply_macos_gateway_launch_agent(plist_path: &std::path::Path, port: u16) {
    if let Ok(uid_out) = std::process::Command::new("/usr/bin/id").arg("-u").output() {
        let uid = String::from_utf8_lossy(&uid_out.stdout).trim().to_string();
        if !uid.is_empty() {
            bootout_macos_label(&uid, LEGACY_AGY_PROXY_PLIST_LABEL);
            bootout_macos_label(&uid, GATEWAY_PLIST_LABEL);
            // Give the previous daemon a reasonable window to release the chosen port before bootstrapping.
            for _ in 0..15 {
                if !is_proxy_healthy(port) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            // Only reclaim a verifiably Tako gateway process. Never kill a third-party
            // listener (e.g. local magpie) that happens to occupy the port.
            let tako_gateway_present = matches!(
                probe_gateway_health(port, None),
                GatewayProbeOutcome::CurrentVersion
                    | GatewayProbeOutcome::StaleTakoGateway { .. }
            );
            if tako_gateway_present || is_proxy_healthy(port) {
                reclaim_stale_macos_gateway_daemon(port);
                for _ in 0..15 {
                    if !is_proxy_healthy(port) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            let _ = std::process::Command::new("/bin/launchctl")
                .args([
                    "bootstrap",
                    &format!("gui/{uid}"),
                    &plist_path.to_string_lossy(),
                ])
                .output();
        }
    }
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(super) fn diagnose_gateway_failure(
    probe: &GatewayProbeOutcome,
    start_error: Option<&GatewayFailureDiagnosis>,
) -> GatewayFailureDiagnosis {
    match probe {
        GatewayProbeOutcome::StaleTakoGateway {
            version,
            protocol_rev,
            exe_mtime,
            pid,
        } => {
            let ver = version.as_deref().unwrap_or("unknown");
            let rev = protocol_rev
                .map(|r| r.to_string())
                .unwrap_or_else(|| "none".to_string());
            let mut detail = format!("stale_ver={ver} protocol_rev={rev}");
            if let Some(m) = exe_mtime {
                detail.push_str(&format!(" exe_mtime={m}"));
            }
            if let Some(p) = pid {
                detail.push_str(&format!(" pid={p}"));
            }
            GatewayFailureDiagnosis {
                reason: "stale_gateway",
                detail,
            }
        }
        GatewayProbeOutcome::PortOccupied { detail } => GatewayFailureDiagnosis {
            reason: "port_occupied",
            detail: detail.clone(),
        },
        GatewayProbeOutcome::Unreachable { detail } => {
            if let Some(err) = start_error {
                err.clone()
            } else {
                GatewayFailureDiagnosis {
                    reason: "health_timeout",
                    detail: detail.clone(),
                }
            }
        }
        GatewayProbeOutcome::CurrentVersion => GatewayFailureDiagnosis {
            reason: "health_timeout",
            detail: "unexpected_timeout".to_string(),
        },
    }
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(super) fn format_gateway_not_ready_message(diag: &GatewayFailureDiagnosis) -> String {
    match diag.reason {
        "stale_gateway" => format!(
            "Tako 本地网关未就绪：检测到旧版 Tako 网关仍在占用本地网关端口，请先退出旧版 Tako Switch 后重试（{}）",
            diag.detail
        ),
        "port_occupied" => format!(
            "Tako 本地网关未就绪：本地网关端口被其他程序占用，请检查端口占用并稍后重试（{}）",
            diag.detail
        ),
        "bind_failed" => format!(
            "Tako 本地网关未就绪：无法绑定 127.0.0.1:{}（可能受系统端口保留段或防火墙限制），请检查网络权限后重试",
            active_gateway_port()
        ),
        _ => "Tako 本地网关未就绪，请检查端口占用并稍后重试".to_string(),
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
pub(super) const GATEWAY_WAIT_MAX_ATTEMPTS: usize = 40;

#[cfg(test)]
pub(super) fn wait_for_gateway(mut ready: impl FnMut() -> bool, interval: Duration) -> Result<(), String> {
    for _ in 0..GATEWAY_WAIT_MAX_ATTEMPTS {
        if ready() {
            return Ok(());
        }
        std::thread::sleep(interval);
    }
    Err("Tako 本地网关未就绪，请检查端口占用并稍后重试".into())
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
pub(super) fn wait_for_gateway_ready_or_diagnose<FProbe, FStartErr, FRetry>(
    max_attempts: usize,
    interval: Duration,
    mut probe: FProbe,
    mut read_start_error: FStartErr,
    mut maybe_restart_in_process: FRetry,
) -> Result<(), GatewayFailureDiagnosis>
where
    FProbe: FnMut() -> GatewayProbeOutcome,
    FStartErr: FnMut() -> Option<GatewayFailureDiagnosis>,
    FRetry: FnMut(),
{
    let mut last_probe = GatewayProbeOutcome::Unreachable {
        detail: "not_probed".to_string(),
    };
    let mut last_start_err: Option<GatewayFailureDiagnosis> = None;

    for attempt in 0..max_attempts {
        last_probe = probe();
        if last_probe == GatewayProbeOutcome::CurrentVersion {
            return Ok(());
        }
        last_start_err = read_start_error();
        if let Some(ref err) = last_start_err {
            // Terminal non-retryable bind/permission failure: do not stall the full wait window.
            if err.reason == "bind_failed" && attempt >= 2 {
                break;
            }
        }
        maybe_restart_in_process();
        if attempt + 1 < max_attempts {
            std::thread::sleep(interval);
        }
    }

    Err(diagnose_gateway_failure(&last_probe, last_start_err.as_ref()))
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows", test)), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GatewayPortStatus {
    Free,
    CurrentGateway,
    StaleGateway,
    OccupiedByOther { detail: String },
    BindFailed { detail: String },
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows", test)), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GatewayPortChoice {
    pub(super) port: u16,
    pub(super) already_running: bool,
    pub(super) reclaim_stale: bool,
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows", test)), allow(dead_code))]
pub(super) fn inspect_gateway_port(port: u16, expected_exe_mtime: Option<u64>) -> GatewayPortStatus {
    match probe_gateway_health(port, expected_exe_mtime) {
        GatewayProbeOutcome::CurrentVersion => GatewayPortStatus::CurrentGateway,
        GatewayProbeOutcome::StaleTakoGateway { .. } => GatewayPortStatus::StaleGateway,
        GatewayProbeOutcome::PortOccupied { detail } => GatewayPortStatus::OccupiedByOther { detail },
        GatewayProbeOutcome::Unreachable { detail } => {
            let addr: SocketAddr = ([127, 0, 0, 1], port).into();
            match std::net::TcpListener::bind(addr) {
                Ok(listener) => {
                    drop(listener);
                    GatewayPortStatus::Free
                }
                Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
                    GatewayPortStatus::OccupiedByOther {
                        detail: format!("non-http listener on port: {detail}"),
                    }
                }
                Err(err) => GatewayPortStatus::BindFailed {
                    detail: format!("bind {addr} failed: {err}"),
                },
            }
        }
    }
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows", test)), allow(dead_code))]
pub(super) fn allocate_ephemeral_loopback_port() -> Option<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
    let port = listener.local_addr().ok()?.port();
    drop(listener);
    is_valid_gateway_port(port).then_some(port)
}

/// Picks a loopback port for the Tako gateway. If `preferred` is held by a third-party
/// process (e.g. magpie), probes `preferred+1..=preferred+GATEWAY_FALLBACK_PORT_SPAN`
/// and finally falls back to an OS-assigned ephemeral port. A running current-version
/// Tako gateway is reused; a stale Tako gateway is only reclaimed on the preferred port.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows", test)), allow(dead_code))]
pub(super) fn select_gateway_port_with<FInspect, FAlloc>(
    preferred: u16,
    excluded: &HashSet<u16>,
    mut inspect: FInspect,
    mut allocate_ephemeral: FAlloc,
) -> Result<GatewayPortChoice, GatewayFailureDiagnosis>
where
    FInspect: FnMut(u16) -> GatewayPortStatus,
    FAlloc: FnMut() -> Option<u16>,
{
    let mut candidates = Vec::with_capacity(1 + GATEWAY_FALLBACK_PORT_SPAN as usize);
    if !excluded.contains(&preferred) {
        candidates.push(preferred);
    }
    for offset in 1..=GATEWAY_FALLBACK_PORT_SPAN {
        if let Some(port) = preferred.checked_add(offset) {
            if port != preferred && !excluded.contains(&port) {
                candidates.push(port);
            }
        }
    }
    let mut occupied_details = Vec::new();
    for (idx, port) in candidates.into_iter().enumerate() {
        match inspect(port) {
            GatewayPortStatus::CurrentGateway => {
                return Ok(GatewayPortChoice {
                    port,
                    already_running: true,
                    reclaim_stale: false,
                });
            }
            GatewayPortStatus::Free => {
                return Ok(GatewayPortChoice {
                    port,
                    already_running: false,
                    reclaim_stale: false,
                });
            }
            GatewayPortStatus::StaleGateway if idx == 0 => {
                return Ok(GatewayPortChoice {
                    port,
                    already_running: false,
                    reclaim_stale: true,
                });
            }
            GatewayPortStatus::StaleGateway => {
                occupied_details.push(format!("{port}: stale tako gateway"));
            }
            GatewayPortStatus::OccupiedByOther { detail } => {
                occupied_details.push(format!("{port}: {detail}"));
            }
            GatewayPortStatus::BindFailed { detail } => {
                occupied_details.push(format!("{port}: {detail}"));
            }
        }
    }
    if let Some(port) = allocate_ephemeral() {
        return Ok(GatewayPortChoice {
            port,
            already_running: false,
            reclaim_stale: false,
        });
    }
    Err(GatewayFailureDiagnosis {
        reason: "port_occupied",
        detail: format!(
            "no free loopback port in {preferred}..={} ({})",
            preferred.saturating_add(GATEWAY_FALLBACK_PORT_SPAN),
            occupied_details.join("; ")
        ),
    })
}

#[cfg(not(target_os = "windows"))]
pub(super) fn write_gateway_launch_agent_for_port(
    paths: &AppPaths,
    port: u16,
) -> Result<(std::path::PathBuf, std::path::PathBuf, bool), String> {
    let exe = paths.mcp_server_exe();
    let plist = render_gateway_launch_agent_plist(&exe.to_string_lossy(), port);
    let plist_path = gateway_plist_path(paths);
    let legacy_path = paths.launch_agents_dir.join(LEGACY_AGY_PROXY_PLIST_NAME);
    let mut changed = false;
    if legacy_path.exists() {
        let _ = fs::remove_file(&legacy_path);
        changed = true;
    }
    let previous = fs::read_to_string(&plist_path).ok();
    if previous.as_deref() != Some(plist.as_str()) {
        write_atomic(&plist_path, plist.as_bytes(), false)?;
        changed = true;
    }
    Ok((plist_path, exe, changed))
}

#[cfg(not(target_os = "windows"))]
pub(super) fn restore_gateway_plist_after_failure(paths: &AppPaths, previous: Option<&[u8]>) {
    let plist_path = gateway_plist_path(paths);
    match previous {
        Some(bytes) => {
            let _ = write_atomic(&plist_path, bytes, false);
        }
        None => {
            let _ = fs::remove_file(&plist_path);
        }
    }
    #[cfg(target_os = "macos")]
    {
        if !paths.is_test {
            if let Ok(uid_out) = std::process::Command::new("/usr/bin/id").arg("-u").output() {
                let uid = String::from_utf8_lossy(&uid_out.stdout).trim().to_string();
                if !uid.is_empty() {
                    bootout_macos_label(&uid, GATEWAY_PLIST_LABEL);
                }
            }
        }
    }
}

/// Reloads the macOS LaunchAgent when an already-running gateway was found on `port`
/// but the on-disk plist still pointed at a different (or default) port. Stops any old
/// KeepAlive job first; only bootstraps the new job when no in-process/manual gateway
/// already serves the port.
#[cfg(target_os = "macos")]
pub(super) fn reload_macos_gateway_launch_agent_for_running_gateway(
    plist_path: &std::path::Path,
    port: u16,
) -> bool {
    if let Ok(uid_out) = std::process::Command::new("/usr/bin/id").arg("-u").output() {
        let uid = String::from_utf8_lossy(&uid_out.stdout).trim().to_string();
        if !uid.is_empty() {
            bootout_macos_label(&uid, LEGACY_AGY_PROXY_PLIST_LABEL);
            bootout_macos_label(&uid, GATEWAY_PLIST_LABEL);
            for _ in 0..15 {
                if !is_proxy_healthy(port) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if !is_proxy_healthy(port) {
                let _ = std::process::Command::new("/bin/launchctl")
                    .args([
                        "bootstrap",
                        &format!("gui/{uid}"),
                        &plist_path.to_string_lossy(),
                    ])
                    .output();
                for _ in 0..24 {
                    if is_proxy_healthy(port) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(150));
                }
            }
            return is_proxy_healthy(port);
        }
    }
    is_proxy_healthy(port)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(super) fn launch_gateway_on_port(
    paths: &AppPaths,
    port: u16,
    _expected_mtime: Option<u64>,
) -> Option<GatewayFailureDiagnosis> {
    match write_gateway_launch_agent_for_port(paths, port) {
        Ok(_) => None,
        Err(err) => Some(GatewayFailureDiagnosis {
            reason: "bind_failed",
            detail: err,
        }),
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn launch_gateway_on_port(
    paths: &AppPaths,
    port: u16,
    expected_mtime: Option<u64>,
) -> Option<GatewayFailureDiagnosis> {
    #[cfg(target_os = "macos")]
    {
        let (plist_path, exe, _changed) = match write_gateway_launch_agent_for_port(paths, port) {
            Ok(value) => value,
            Err(err) => {
                return Some(GatewayFailureDiagnosis {
                    reason: "bind_failed",
                    detail: err,
                });
            }
        };
        apply_macos_gateway_launch_agent(&plist_path, port);
        for _ in 0..24 {
            if is_proxy_healthy_for_exe(port, Some(&exe)) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    #[cfg(target_os = "windows")]
    let _ = paths;
    if probe_gateway_health(port, expected_mtime) == GatewayProbeOutcome::CurrentVersion {
        return None;
    }
    ensure_in_process_proxy_running(port);
    wait_for_gateway_ready_or_diagnose(
        GATEWAY_WAIT_MAX_ATTEMPTS,
        Duration::from_millis(150),
        || probe_gateway_health(port, expected_mtime),
        peek_last_in_process_start_error,
        || {
            if IN_PROCESS_PROXY_STARTED.load(Ordering::SeqCst) != port {
                ensure_in_process_proxy_running(port);
            }
        },
    )
    .err()
}

/// Ensures the shared local gateway daemon (macOS LaunchAgent / Windows in-process server) is running.
/// If the preferred port is occupied by a third-party process (e.g. local magpie), automatically
/// selects a free fallback port, persists it, and keeps client configs in sync via the active port.
pub(super) fn initial_gateway_port(paths: &AppPaths, state_preferred: Option<u16>) -> u16 {
    let persisted = read_gateway_endpoint(paths);
    persisted
        .as_ref()
        .filter(|endpoint| endpoint.preferred == state_preferred)
        .map(|endpoint| endpoint.port)
        .or(state_preferred)
        .unwrap_or(DEFAULT_GATEWAY_PORT)
}

pub(super) fn persist_gateway_port(paths: &AppPaths, port: u16, preferred: Option<u16>) {
    set_active_gateway_port(port);
    if let Err(err) = write_gateway_endpoint(paths, port, preferred) {
        eprintln!("tako-switch gateway endpoint persist failed: {err}");
    }
}

pub fn ensure_gateway_service(paths: &AppPaths) -> Result<(), String> {
    clear_last_gateway_failure();

    let state_preferred = read_switch_state(paths)
        .gateway_port
        .filter(|port| is_valid_gateway_port(*port));
    let initial_port = initial_gateway_port(paths, state_preferred);

    if paths.is_test {
        set_active_gateway_port(initial_port);
        #[cfg(not(target_os = "windows"))]
        {
            let _ = write_gateway_launch_agent_for_port(paths, initial_port);
        }
        return Ok(());
    }

    #[cfg(not(target_os = "windows"))]
    let previous_plist = fs::read(gateway_plist_path(paths)).ok();

    let expected_mtime = std::env::current_exe()
        .ok()
        .and_then(|p| file_mtime_secs(&p));
    let mut excluded: HashSet<u16> = HashSet::new();
    let mut last_diag: Option<GatewayFailureDiagnosis> = None;

    for attempt in 0..3 {
        let choice = match select_gateway_port_with(
            initial_port,
            &excluded,
            |port| inspect_gateway_port(port, expected_mtime),
            allocate_ephemeral_loopback_port,
        ) {
            Ok(choice) => choice,
            Err(diag) => {
                #[cfg(not(target_os = "windows"))]
                restore_gateway_plist_after_failure(paths, previous_plist.as_deref());
                record_last_gateway_failure(diag.clone());
                return Err(format_gateway_not_ready_message(&diag));
            }
        };
        let port = choice.port;
        if choice.already_running {
            #[cfg(not(target_os = "windows"))]
            {
                match write_gateway_launch_agent_for_port(paths, port) {
                    Ok((_plist_path, _exe, _changed)) => {
                        if _changed {
                            #[cfg(target_os = "macos")]
                            {
                                if !reload_macos_gateway_launch_agent_for_running_gateway(
                                    &_plist_path, port,
                                ) {
                                    restore_gateway_plist_after_failure(
                                        paths,
                                        previous_plist.as_deref(),
                                    );
                                    let diag = GatewayFailureDiagnosis {
                                        reason: "health_timeout",
                                        detail: format!(
                                            "gateway on {port} unhealthy after launch agent reload"
                                        ),
                                    };
                                    record_last_gateway_failure(diag.clone());
                                    return Err(format_gateway_not_ready_message(&diag));
                                }
                            }
                        }
                    }
                    Err(err) => {
                        restore_gateway_plist_after_failure(paths, previous_plist.as_deref());
                        let diag = GatewayFailureDiagnosis {
                            reason: "bind_failed",
                            detail: err,
                        };
                        record_last_gateway_failure(diag.clone());
                        return Err(format_gateway_not_ready_message(&diag));
                    }
                }
            }
            persist_gateway_port(paths, port, state_preferred);
            return Ok(());
        }
        match launch_gateway_on_port(paths, port, expected_mtime) {
            None => {
                persist_gateway_port(paths, port, state_preferred);
                return Ok(());
            }
            Some(diag) => {
                if matches!(diag.reason, "port_occupied" | "stale_gateway") && attempt + 1 < 3 {
                    excluded.insert(port);
                    last_diag = Some(diag);
                    continue;
                }
                #[cfg(not(target_os = "windows"))]
                restore_gateway_plist_after_failure(paths, previous_plist.as_deref());
                record_last_gateway_failure(diag.clone());
                return Err(format_gateway_not_ready_message(&diag));
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    restore_gateway_plist_after_failure(paths, previous_plist.as_deref());
    let diag = last_diag.unwrap_or(GatewayFailureDiagnosis {
        reason: "port_occupied",
        detail: "gateway port selection retries exhausted".to_string(),
    });
    record_last_gateway_failure(diag.clone());
    Err(format_gateway_not_ready_message(&diag))
}

fn any_client_bound_to_non_official_plan(paths: &AppPaths) -> bool {
    if !crate::plans::plans_registry_path(paths).exists() {
        return false;
    }
    let reg = crate::plans::load_plan_registry(paths);
    let is_third_party = |pid: &str| {
        reg.plans
            .iter()
            .find(|p| p.id == pid && p.enabled)
            .is_some_and(|p| p.kind == crate::plan_types::PlanKind::ThirdPartyTokenPlan)
    };
    reg.client_bindings.values().any(|pid| is_third_party(pid))
        || reg.cli_bindings.values().any(|pid| is_third_party(pid))
        || is_third_party(&reg.default_plan_id)
}

/// Returns `true` if any desktop app, IDE plugin, CLI tool, or persisted third-party plan
/// currently requires the local unified Tako HTTP/SSE gateway.
pub fn any_client_uses_local_gateway(paths: &AppPaths) -> bool {
    AppId::all()
        .iter()
        .copied()
        .filter(|id| id.requires_local_gateway())
        .any(|id| {
            matches!(
                get_adapter(id).read_mode(paths),
                AppMode::Tako | AppMode::Fusion
            )
        })
        || crate::ide_plugins::any_ide_plugin_uses_local_gateway(paths)
        || crate::cli_tools::any_cli_tool_uses_local_gateway(paths)
        || any_client_bound_to_non_official_plan(paths)
}

pub const LOCAL_PLAN_ROUTER_PLACEHOLDER_KEY: &str = "sk-tako-local-plan-router";

/// Resolves the effective gateway API key for a desktop client:
/// returns the real Tako/Agy key when present, a dedicated `TakoPayg` plan secret if configured,
/// or `"sk-tako-local-plan-router"` when the client is bound to an enabled `ThirdPartyTokenPlan`
/// so pure third-party users without a Tako account can 1-click enable any desktop client.
pub fn effective_gateway_api_key_for_app(paths: &AppPaths, app_id: AppId) -> Option<String> {
    let primary = if app_id == AppId::Antigravity {
        effective_agy_api_key(paths)
    } else {
        read_main_api_key(paths)
    };
    if primary.is_some() {
        return primary;
    }
    if !crate::plans::plans_registry_path(paths).exists() {
        return None;
    }
    let reg = crate::plans::load_plan_registry(paths);
    let plan = reg.resolve_plan_for_app(app_id)?;
    if !plan.enabled {
        return None;
    }
    match plan.kind {
        crate::plan_types::PlanKind::ThirdPartyTokenPlan => {
            Some(LOCAL_PLAN_ROUTER_PLACEHOLDER_KEY.to_string())
        }
        crate::plan_types::PlanKind::TakoPayg if !plan.secret_handle.trim().is_empty() => {
            crate::plans::resolve_plan_secret(paths, plan)
        }
        _ => None,
    }
}

/// Probes the active local gateway daemon's `/__tako_proxy_health` endpoint to retrieve
/// cross-process `(in_flight_streams, idle_ms)` activity.
pub fn query_gateway_daemon_activity(paths: &AppPaths) -> Option<(usize, u64)> {
    let port = if paths.is_test {
        read_gateway_endpoint_port(paths)?
    } else {
        read_gateway_endpoint_port(paths).unwrap_or_else(active_gateway_port)
    };
    let text = probe_health_text(port)?;
    let json = parse_health_json(&text)?;
    if json.get("ok").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let in_flight = json
        .get("in_flight_streams")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let idle_ms = json
        .get("idle_ms")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Some((in_flight, idle_ms))
}

/// L2 Pure On-Demand Gateway Auto-Exit: stops the local gateway daemon & in-process listener
/// only when all clients are in Official mode, no client is bound to a non-Official ComputePlan,
/// and BOTH in-process and cross-process daemon `in_flight_streams == 0`.
pub fn stop_gateway_service_if_unused(paths: &AppPaths) -> Result<(), String> {
    let daemon_in_flight = query_gateway_daemon_activity(paths)
        .map(|(in_flight, _)| in_flight)
        .unwrap_or(0);
    if any_client_uses_local_gateway(paths)
        || crate::gateway::router::in_flight_stream_count() > 0
        || daemon_in_flight > 0
    {
        return Ok(());
    }
    if !paths.is_test {
        gateway_shutdown_notify().notify_waiters();
        IN_PROCESS_PROXY_STARTED.store(0, Ordering::SeqCst);
    }

    #[cfg(not(target_os = "windows"))]
    {
        let plist_path = gateway_plist_path(paths);
        if plist_path.exists() {
            fs::remove_file(&plist_path)
                .map_err(|e| format!("删除 {} 失败: {e}", plist_path.display()))?;
        }
        let legacy_path = paths.launch_agents_dir.join(LEGACY_AGY_PROXY_PLIST_NAME);
        if legacy_path.exists() {
            let _ = fs::remove_file(&legacy_path);
        }
        #[cfg(target_os = "macos")]
        if !paths.is_test {
            if let Ok(uid_out) = std::process::Command::new("/usr/bin/id").arg("-u").output() {
                let uid = String::from_utf8_lossy(&uid_out.stdout).trim().to_string();
                if !uid.is_empty() {
                    bootout_macos_label(&uid, GATEWAY_PLIST_LABEL);
                    bootout_macos_label(&uid, LEGACY_AGY_PROXY_PLIST_LABEL);
                }
            }
        }
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        Ok(())
    }
}

/// Gracefully stops any in-process or local loopback Tako gateway listener without spawning
/// external PowerShell / WMI processes (used before Windows NSIS self-update installation).
pub fn shutdown_local_gateway_for_exit(paths: Option<&AppPaths>) {
    let detected = if paths.is_none() {
        AppPaths::detect().ok()
    } else {
        None
    };
    let effective_paths = paths.or(detected.as_ref());
    if let Some(p) = effective_paths {
        let _ = stop_gateway_service_if_unused(p);
    }
    gateway_shutdown_notify().notify_waiters();
    IN_PROCESS_PROXY_STARTED.store(0, Ordering::SeqCst);

    let persisted = effective_paths.and_then(read_gateway_endpoint);
    let shutdown_token = persisted
        .as_ref()
        .and_then(|e| e.shutdown_token.clone())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(get_active_gateway_shutdown_token);

    let mut ports = Vec::new();
    if let Some(p) = persisted.as_ref().map(|e| e.port) {
        ports.push(p);
    }
    let active = active_gateway_port();
    if !ports.contains(&active) {
        ports.push(active);
    }
    if !ports.contains(&DEFAULT_GATEWAY_PORT) {
        ports.push(DEFAULT_GATEWAY_PORT);
    }
    for port in ports {
        if !is_proxy_healthy(port) {
            continue;
        }
        let addr: SocketAddr = ([127, 0, 0, 1], port).into();
        if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
            let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
            let token_hdr = if !shutdown_token.trim().is_empty() {
                format!("X-Tako-Shutdown-Token: {}\r\n", shutdown_token.trim())
            } else {
                String::new()
            };
            let req = format!(
                "POST {AGY_PROXY_SHUTDOWN_PATH} HTTP/1.1\r\nHost: 127.0.0.1\r\n{token_hdr}Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(req.as_bytes());
            let mut buf = [0u8; 128];
            let _ = stream.read(&mut buf);
        }
    }
}

