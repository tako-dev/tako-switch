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
const AGY_PROXY_SHUTDOWN_TOKEN_HEADER: &str = "x-tako-shutdown-token";

static GATEWAY_SHUTDOWN_NOTIFY: OnceLock<Notify> = OnceLock::new();
static ACTIVE_GATEWAY_SHUTDOWN_TOKEN: OnceLock<std::sync::RwLock<String>> = OnceLock::new();

fn gateway_shutdown_notify() -> &'static Notify {
    GATEWAY_SHUTDOWN_NOTIFY.get_or_init(Notify::new)
}

fn active_gateway_shutdown_token_lock() -> &'static std::sync::RwLock<String> {
    ACTIVE_GATEWAY_SHUTDOWN_TOKEN.get_or_init(|| std::sync::RwLock::new(String::new()))
}

fn generate_random_shutdown_token() -> String {
    let mut bytes = [0u8; 32];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut bytes);
    hex::encode(bytes)
}

fn get_active_gateway_shutdown_token() -> String {
    active_gateway_shutdown_token_lock()
        .read()
        .map(|g| g.clone())
        .unwrap_or_default()
}

fn set_active_gateway_shutdown_token(token: String) {
    if let Ok(mut g) = active_gateway_shutdown_token_lock().write() {
        *g = token;
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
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
const GATEWAY_CAPABILITY_CLAUDE_WIRE_ALIAS: &str = "claude_wire_alias";
const GATEWAY_ENDPOINT_FILE: &str = "gateway-endpoint.json";
/// How many consecutive loopback ports above the preferred port to probe when the
/// preferred port is occupied by a third-party process (e.g. a local magpie gateway).
pub const GATEWAY_FALLBACK_PORT_SPAN: u16 = 32;

pub const LOCAL_GATEWAY_PORT: u16 = AGY_PROXY_PORT;
pub const LOCAL_GATEWAY_URL: &str = AGY_PROXY_URL;

/// Runtime-selected loopback port for the local Tako gateway. Zero means "not resolved yet"
/// and falls back to `DEFAULT_GATEWAY_PORT` (18419) so legacy/default behavior is unchanged
/// when no coexistence fallback was needed.
static ACTIVE_GATEWAY_PORT: AtomicU16 = AtomicU16::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
struct GatewayEndpoint {
    port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preferred: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shutdown_token: Option<String>,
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

fn read_gateway_endpoint(paths: &AppPaths) -> Option<GatewayEndpoint> {
    let raw = fs::read_to_string(gateway_endpoint_path(paths)).ok()?;
    let endpoint: GatewayEndpoint = serde_json::from_str(&raw).ok()?;
    is_valid_gateway_port(endpoint.port).then_some(endpoint)
}

pub fn read_gateway_endpoint_port(paths: &AppPaths) -> Option<u16> {
    read_gateway_endpoint(paths).map(|endpoint| endpoint.port)
}

fn write_gateway_endpoint_with_token(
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

fn write_gateway_endpoint(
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
const CLAUDE_CODE_RELEASES_PREFIX: &str = "/claude-code-releases/";

#[cfg(not(target_os = "windows"))]
pub const GATEWAY_PLIST_NAME: &str = "tech.shiroha.tako-switch.gateway.plist";
#[cfg(not(target_os = "windows"))]
const LEGACY_AGY_PROXY_PLIST_NAME: &str = "tech.shiroha.tako-switch.agy-proxy.plist";
#[cfg(target_os = "macos")]
const GATEWAY_PLIST_LABEL: &str = "tech.shiroha.tako-switch.gateway";
#[cfg(target_os = "macos")]
const LEGACY_AGY_PROXY_PLIST_LABEL: &str = "tech.shiroha.tako-switch.agy-proxy";

const PRICING_CACHE_TTL: Duration = Duration::from_secs(300);
const PERF_CACHE_TTL: Duration = Duration::from_secs(300);
const AIHOT_CACHE_TTL: Duration = Duration::from_secs(900);
const UI_MODELS_CACHE_TTL: Duration = Duration::from_secs(120);
const AGY_MODELS_PATH: &str = "/v1beta/models?client=agy";
const PRICING_FETCH_TIMEOUT: Duration = Duration::from_secs(12);
const PERF_FETCH_TIMEOUT: Duration = Duration::from_secs(10);
const AIHOT_FETCH_TIMEOUT: Duration = Duration::from_secs(6);
const MODELS_FETCH_TIMEOUT: Duration = Duration::from_secs(12);
const ALLOWED_EFFORTS: &[&str] = &["off", "none", "minimal", "low", "medium", "high", "xhigh", "max"];
const CLAUDE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const AGY_GOOGLE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh"];
const AGY_MAX_CUSTOM_PLACEHOLDERS: usize = 32;
pub const OFFICIAL_PRICE_RATIO_BASE: f64 = 20.4;
pub const GEMINI_4_PROMO_CUTOFF: &str = "2026-11-30";
const LEGACY_DEFAULT_CODEX_BASE_INSTRUCTIONS: &str = "You are Codex, an expert AI software engineering assistant. Follow user instructions carefully, inspect files before editing, and verify changes using available tools.";
const LEGACY_V2_CODEX_BASE_INSTRUCTIONS: &str = "\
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
const DEFAULT_CODEX_BASE_INSTRUCTIONS: &str = "\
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

static IN_PROCESS_PROXY_STARTED: AtomicU16 = AtomicU16::new(0);
static LAST_IN_PROCESS_START_ERROR: OnceLock<std::sync::Mutex<Option<GatewayFailureDiagnosis>>> =
    OnceLock::new();
static LAST_GATEWAY_FAILURE: OnceLock<std::sync::Mutex<Option<GatewayFailureDiagnosis>>> =
    OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayFailureDiagnosis {
    pub reason: &'static str,
    pub detail: String,
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
enum GatewayProbeOutcome {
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

fn clear_last_gateway_failure() {
    if let Ok(mut guard) = LAST_GATEWAY_FAILURE
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
    {
        *guard = None;
    }
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
fn record_last_gateway_failure(diag: GatewayFailureDiagnosis) {
    if let Ok(mut guard) = LAST_GATEWAY_FAILURE
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
    {
        *guard = Some(diag);
    }
}

fn set_last_in_process_start_error(diag: Option<GatewayFailureDiagnosis>) {
    if let Ok(mut guard) = LAST_IN_PROCESS_START_ERROR
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
    {
        *guard = diag;
    }
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
fn peek_last_in_process_start_error() -> Option<GatewayFailureDiagnosis> {
    LAST_IN_PROCESS_START_ERROR
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
}

type ProxyBody = BoxBody<Bytes, std::io::Error>;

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
    by_id: HashMap<String, SyntheticRoute>,
    listed: HashSet<String>,
    catalog_bound: HashSet<String>,
    #[serde(skip)]
    scope: Option<(String, String)>,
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

fn catalog_filter_key(_app_id: AppId, id: &str) -> String {
    id.trim().to_ascii_lowercase()
}

fn normalized_filter_set(app_id: AppId, filter: &ClientModelFilter) -> Option<HashSet<String>> {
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

fn is_recommended_model_with_presets(
    app_id: AppId,
    id: &str,
    client_presets: Option<&Value>,
) -> bool {
    let key = catalog_filter_key(app_id, id);
    ClientModelFilter::recommended_ids_with_presets(app_id, client_presets)
        .iter()
        .any(|rec| rec.eq_ignore_ascii_case(&key))
}

fn is_explicitly_curated_for_desktop_slot(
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

fn model_family_label(_app_id: AppId, id: &str) -> &'static str {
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

const PASSTHROUGH_STREAM_THRESHOLD_BYTES: u64 = 64 * 1024;

#[derive(Clone)]
struct CachedPricingSnapshot {
    base_url: String,
    fetched_at: Instant,
    raw_body: Value,
    parsed: PricingCache,
}

#[derive(Clone)]
struct CachedPerfSnapshot {
    base_url: String,
    fetched_at: Instant,
    data: HashMap<String, ModelPerfInfo>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AihotRankInfo {
    pub rank: u32,
    pub score: Option<f64>,
    pub slug: String,
    pub url: String,
}

#[derive(Clone)]
struct CachedAihotSnapshot {
    base_url: String,
    fetched_at: Instant,
    data: HashMap<String, AihotRankInfo>,
}

#[derive(Clone)]
struct CachedModelsSnapshot {
    base_url: String,
    credential_tag: String,
    fetched_at: Instant,
    body: Value,
}

#[derive(Clone)]
struct CachedUnifiedCatalogSnapshot {
    etag: Option<String>,
    fetched_at: Instant,
    raw_body: Value,
    parsed: PricingCache,
}

struct SharedCatalogCache {
    unified: RwLock<HashMap<String, CachedUnifiedCatalogSnapshot>>,
    unified_fetch_lock: Mutex<()>,
    pricing: RwLock<Option<CachedPricingSnapshot>>,
    pricing_fetch_lock: Mutex<()>,
    perf: RwLock<Option<CachedPerfSnapshot>>,
    perf_fetch_lock: Mutex<()>,
    aihot: RwLock<Option<CachedAihotSnapshot>>,
    aihot_fetch_lock: Mutex<()>,
    v1_models: RwLock<Option<CachedModelsSnapshot>>,
    v1_models_fetch_lock: Mutex<()>,
    v1beta_models: RwLock<Option<CachedModelsSnapshot>>,
    v1beta_models_fetch_lock: Mutex<()>,
}

static SHARED_CATALOG_CACHE: OnceLock<SharedCatalogCache> = OnceLock::new();
static UI_DIRECT_CLIENT: OnceLock<Client> = OnceLock::new();

fn shared_catalog_cache() -> &'static SharedCatalogCache {
    SHARED_CATALOG_CACHE.get_or_init(SharedCatalogCache::new)
}

pub(crate) fn credential_fingerprint(secret: &str) -> String {
    catalog_credential_tag(secret)
}

enum UnifiedCatalogOutcome {
    Hit(Box<CachedUnifiedCatalogSnapshot>),
    Unavailable,
    Unauthorized(String),
}

fn is_active_main_catalog_context(paths: &AppPaths, norm_base_url: &str, api_key: &str) -> bool {
    read_switch_state(paths).normalized_base_url() == norm_base_url
        && read_main_api_key(paths).as_deref() == Some(api_key)
}

fn build_metadata_client(bypass_system_proxy: bool) -> Result<Client, String> {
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

fn shared_metadata_client(bypass_system_proxy: bool) -> Result<Client, String> {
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
    fn new() -> Self {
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

    async fn evict_credential_slot(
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

    async fn prune_for_paths(&self, paths: &AppPaths, extra_evict_keys: &[&str]) {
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

    async fn get_or_fetch_unified_catalog(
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

    async fn get_or_fetch_unified_catalog_inner(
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

    async fn read_fresh_pricing(&self, base_url: &str) -> Option<CachedPricingSnapshot> {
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

    async fn read_stale_pricing(&self, base_url: &str) -> Option<CachedPricingSnapshot> {
        let guard = self.pricing.read().await;
        guard.as_ref().and_then(|snap| {
            if snap.base_url == base_url && !snap.parsed.prices.is_empty() {
                Some(snap.clone())
            } else {
                None
            }
        })
    }

    async fn get_or_fetch_pricing(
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

    async fn read_fresh_perf(&self, base_url: &str) -> Option<HashMap<String, ModelPerfInfo>> {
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

    async fn read_stale_perf(&self, base_url: &str) -> Option<HashMap<String, ModelPerfInfo>> {
        let guard = self.perf.read().await;
        guard.as_ref().and_then(|snap| {
            if snap.base_url == base_url && !snap.data.is_empty() {
                Some(snap.data.clone())
            } else {
                None
            }
        })
    }

    async fn get_or_fetch_perf(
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

    async fn read_fresh_aihot(&self, base_url: &str) -> Option<HashMap<String, AihotRankInfo>> {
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

    async fn read_stale_aihot(&self, base_url: &str) -> Option<HashMap<String, AihotRankInfo>> {
        let guard = self.aihot.read().await;
        guard.as_ref().and_then(|snap| {
            if snap.base_url == base_url && !snap.data.is_empty() {
                Some(snap.data.clone())
            } else {
                None
            }
        })
    }

    async fn get_or_fetch_aihot(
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

    async fn get_or_fetch_models_list(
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

struct ProxyState {
    paths: AppPaths,
    direct_client: Client,
    /// Keyed by normalized upstream base URL so per-host bypass rules (e.g. `NO_PROXY=*.shiroha.tech`)
    /// never leak from Tako (`tako.shiroha.tech`) onto other upstreams like `CodexOfficial` (`chatgpt.com`).
    system_proxy_client_cache: RwLock<HashMap<String, (String, Client)>>,
    synthetic_routes: RwLock<SyntheticRoutes>,
    codex_model_messages: RwLock<Option<Value>>,
    shutdown_token: String,
    shutdown_notify: Arc<Notify>,
}

impl ProxyState {
    async fn upstream_client_for_route(&self, route: EffectiveRoute, upstream_base: &str) -> Client {
        match route {
            EffectiveRoute::Direct => self.direct_client.clone(),
            EffectiveRoute::System => {
                let cache_key = upstream_base.trim().trim_end_matches('/').to_string();
                let (sig, raw_proxy, bypassed, _dead) =
                    network::current_system_proxy_signature(&self.paths, &cache_key).await;
                if let Some((ref cached_sig, ref client)) =
                    self.system_proxy_client_cache.read().await.get(&cache_key)
                {
                    if *cached_sig == sig {
                        return client.clone();
                    }
                }
                let built = network::build_client_for_route(
                    Client::builder()
                        .gzip(false)
                        .connect_timeout(Duration::from_secs(15)),
                    EffectiveRoute::System,
                    raw_proxy.as_deref(),
                    bypassed,
                    self.paths.is_test,
                )
                .unwrap_or_else(|_| self.direct_client.clone());
                let mut guard = self.system_proxy_client_cache.write().await;
                if guard.len() > 16 {
                    guard.clear();
                }
                guard.insert(cache_key, (sig, built.clone()));
                built
            }
        }
    }
}

struct SharedClientTcp {
    inner: Arc<std::sync::Mutex<TokioTcpStream>>,
}

impl AsyncRead for SharedClientTcp {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Pin::new(&mut *guard).poll_read(cx, buf)
    }
}

impl AsyncWrite for SharedClientTcp {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Pin::new(&mut *guard).poll_write(cx, buf)
    }

    fn poll_flush(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Pin::new(&mut *guard).poll_flush(cx)
    }

    fn poll_shutdown(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Pin::new(&mut *guard).poll_shutdown(cx)
    }
}

struct BodyDoneSignal {
    done: AtomicBool,
    notify: Notify,
}

impl BodyDoneSignal {
    fn new(already_done: bool) -> Arc<Self> {
        Arc::new(Self {
            done: AtomicBool::new(already_done),
            notify: Notify::new(),
        })
    }

    fn mark_done(&self) {
        self.done.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    async fn wait(&self) {
        loop {
            let notified = self.notify.notified();
            if self.done.load(Ordering::SeqCst) {
                return;
            }
            notified.await;
        }
    }
}

async fn wait_for_client_disconnect(
    downstream_tcp: Option<Arc<std::sync::Mutex<TokioTcpStream>>>,
    body_done: Arc<BodyDoneSignal>,
) {
    let Some(tcp) = downstream_tcp else {
        std::future::pending::<()>().await;
        return;
    };
    body_done.wait().await;
    let outcome = std::future::poll_fn(|cx| {
        let guard = tcp
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut raw = [0u8; 1];
        let mut buf = ReadBuf::new(&mut raw);
        guard.poll_peek(cx, &mut buf)
    })
    .await;
    match outcome {
        Ok(0) | Err(_) => {}
        Ok(_) => {
            std::future::pending::<()>().await;
        }
    }
}

fn wrap_incoming_body_stream(incoming: Incoming, body_done: Arc<BodyDoneSignal>) -> reqwest::Body {
    let stream = futures_util::stream::unfold(
        (incoming.into_data_stream(), body_done, false),
        |(mut data_stream, signal, finished)| async move {
            if finished {
                return None;
            }
            match data_stream.next().await {
                Some(Ok(chunk)) => Some((
                    Ok::<Bytes, std::io::Error>(chunk),
                    (data_stream, signal, false),
                )),
                Some(Err(err)) => {
                    signal.mark_done();
                    Some((
                        Err(std::io::Error::other(format!("读取下游请求体中断: {err}"))),
                        (data_stream, signal, true),
                    ))
                }
                None => {
                    signal.mark_done();
                    None
                }
            }
        },
    );
    reqwest::Body::wrap_stream(stream)
}

fn current_utc_ymd() -> String {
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

fn extract_expr_named_f64(expr: &str, keys: &[&str]) -> Option<f64> {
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

fn extract_first_tier_prices(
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

fn has_tiered_plugin_variant(item: &Value) -> bool {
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

fn extract_item_tags(item: &Value) -> Vec<String> {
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

fn vendor_from_model_id(model_id: &str) -> Option<&'static str> {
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

fn parse_compact_token_count(token_str: &str) -> Option<u64> {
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

fn extract_context_from_description(desc: &str) -> Option<u64> {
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

fn is_media_only_capabilities(capabilities: &[String]) -> bool {
    let is_chat_llm = capabilities.iter().any(|c| c == "chat");
    !is_chat_llm
        && capabilities
            .iter()
            .any(|c| matches!(c.as_str(), "image" | "video" | "audio" | "embed"))
}

fn extract_explicit_context_window_from_map(obj: &Map<String, Value>) -> Option<u64> {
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

fn extract_explicit_context_window(item: &Value) -> Option<u64> {
    item.as_object()
        .and_then(extract_explicit_context_window_from_map)
}

fn collect_upstream_context_windows(upstream_models: &Value) -> HashMap<String, u64> {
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

fn extract_server_pricing_context_window(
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

fn agy_allowed(base: &str, pricing: &PricingCache) -> bool {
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

fn agy_google_chat(base: &str, pricing: &PricingCache) -> bool {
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

fn agy_native(base: &str, pricing: &PricingCache) -> bool {
    agy_google_chat(base, pricing)
        && pricing.prices.get(&base.to_ascii_lowercase())
            .and_then(|info| info.antigravity_native).unwrap_or(true)
}

fn antigravity_effort_levels(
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

fn strip_effort_display_suffix(raw: &str) -> String {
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

fn split_effort_slug(id: &str) -> (&str, u8) {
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

fn antigravity_model_sort_key(id: &str) -> (u16, String, u8) {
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

struct AgyBaseCandidate {
    upstream_listed: bool,
    base_id: String,
    variant_prefix: String,
    display_name: String,
    effort_levels: Vec<String>,
    raw_obj: Map<String, Value>,
}

impl AgyBaseCandidate {
    fn is_builtin(&self, pricing: &PricingCache) -> bool {
        if !self.effort_levels.is_empty() {
            return agy_native(&self.base_id, pricing);
        }
        pricing.prices.get(&self.base_id.to_ascii_lowercase())
            .and_then(|info| info.antigravity_native)
            .unwrap_or_else(|| crate::config::OFFLINE_AGY_BUILTINS.contains(&self.base_id.as_str()))
    }
}

fn collect_antigravity_base_candidates(body: &Value, pricing: &PricingCache) -> Vec<AgyBaseCandidate> {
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

fn antigravity_candidate_matches(
    cand: &AgyBaseCandidate,
    allowed: &HashSet<String>,
) -> bool {
    let lower_base = cand.base_id.to_ascii_lowercase();
    let lower_prefix = cand.variant_prefix.to_ascii_lowercase();
    allowed.contains(&lower_base)
        || allowed.contains(&lower_prefix)
        || crate::config::legacy_agy_base(&lower_base).is_some_and(|base| allowed.contains(base))
}

fn resolve_antigravity_selected_base_ids(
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

fn resolve_antigravity_input_token_limit(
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

fn parse_gemini_model_info_path(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/v1beta/models/")?.trim();
    let rest = rest.trim_end_matches('/');
    if rest.is_empty() || rest.contains(':') || rest.contains('/') {
        return None;
    }
    Some(rest.to_string())
}

fn split_synthetic_model_id(model: &str) -> Option<(&str, &str)> {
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

fn title_case_token(tok: &str) -> String {
    let mut chars = tok.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(tok.len());
    out.extend(first.to_uppercase());
    out.push_str(&chars.as_str().to_ascii_lowercase());
    out
}

fn format_general_token(tok: &str) -> String {
    let lower = tok.to_ascii_lowercase();
    if lower.is_empty() {
        return String::new();
    }
    if lower.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return lower;
    }
    if let Some(rest) = lower.strip_prefix('v') {
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return format!("V{rest}");
        }
    }
    if let Some(rest) = lower.strip_prefix('m') {
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return format!("M{rest}");
        }
    }
    if let Some(rest) = lower.strip_prefix('k') {
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return format!("K{rest}");
        }
    }
    if let Some(num) = lower.strip_suffix('b') {
        if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return format!("{num}B");
        }
    }
    if lower == "oss" {
        return "OSS".to_string();
    }
    title_case_token(&lower)
}

fn extract_endpoint_types(item: &Value) -> Vec<String> {
    item.get("supported_endpoint_types")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default()
}

fn client_id_matches_app(raw: &str, app_id: AppId) -> bool {
    let norm = raw.trim().to_ascii_lowercase();
    match app_id {
        AppId::DshTako => true,
        AppId::Claude => matches!(norm.as_str(), "claude" | "claude-desktop" | "claude_desktop"),
        AppId::Codex => matches!(norm.as_str(), "codex" | "codex-desktop" | "codex_desktop"),
        AppId::Antigravity => matches!(
            norm.as_str(),
            "antigravity" | "agy" | "antigravity-cli" | "antigravity_cli" | "gemini_cli" | "gemini-cli"
        ),
        AppId::WorkBuddy => norm == "workbuddy",
    }
}

fn is_legacy_excluded_non_gemini_model(id: &str) -> bool {
    let trimmed = id.trim().trim_start_matches('/');
    let bare = trimmed
        .strip_prefix("models/")
        .unwrap_or(trimmed)
        .trim();
    let lower = bare.to_ascii_lowercase();
    lower.starts_with("gemma-")
        || lower.starts_with("imagen-")
        || lower.starts_with("veo-")
        || lower == "deepseek-v4-pro"
}

fn is_antigravity_default_compatible_id(lower_bare: &str) -> bool {
    if lower_bare.starts_with("gemini-4-hydrogen-sonar") {
        return false;
    }
    lower_bare == "gemini-3.1-flash-image"
        || lower_bare == "gemini-3-pro-image"
        || lower_bare.starts_with("gemini-")
        || lower_bare.starts_with("claude-opus-")
        || lower_bare.starts_with("claude-sonnet-")
        || lower_bare.starts_with("claude-haiku-")
        || lower_bare.starts_with("claude-fable-")
        || lower_bare.starts_with("gpt-oss-")
}

/// Authoritatively determines whether `id` is compatible with desktop client `app_id`.
/// - When the remote server catalog provides `supported_clients`, that list is strictly authoritative
///   (allowing models that initially only support one client to later unlock all clients dynamically,
///   while preventing incompatible models from leaking into unsupported clients).
/// - When falling back to legacy `/v1/models` without `supported_clients`, Gemini chat models (`gemini-*`)
///   are now unlocked across Claude Desktop, Codex Desktop, WorkBuddy, and Antigravity.
pub fn is_model_compatible_with_app(
    app_id: AppId,
    id: &str,
    eps: &[String],
    pricing: &PricingCache,
) -> bool {
    let trimmed = id.trim().trim_start_matches('/');
    let bare = trimmed.strip_prefix("models/").unwrap_or(trimmed).trim();
    if bare.is_empty() {
        return false;
    }
    let lower = bare.to_ascii_lowercase();
    let p_info = pricing.prices.get(&lower);

    if let Some(sup) = p_info.and_then(|p| p.supported_clients.as_ref()) {
        return sup.iter().any(|c| client_id_matches_app(c, app_id));
    }

    if let Some(unsupported) = p_info
        .and_then(|p| p.client_overrides.as_ref())
        .and_then(|co| co.get("unsupported_clients"))
        .and_then(Value::as_array)
    {
        if unsupported
            .iter()
            .filter_map(Value::as_str)
            .any(|c| client_id_matches_app(c, app_id))
        {
            return false;
        }
    }

    if let Some(pcap) = p_info.and_then(|p| p.primary_capability.as_deref()) {
        if !matches!(pcap, "chat" | "router")
            && !(app_id == AppId::Antigravity
                && (lower == "gemini-3.1-flash-image" || lower == "gemini-3-pro-image"))
        {
            return false;
        }
    }

    let slot_name = match app_id {
        AppId::Claude => "claude",
        AppId::Codex => "codex",
        AppId::Antigravity => "antigravity",
        AppId::WorkBuddy => "workbuddy",
        AppId::DshTako => return true,
    };

    if let Some(ref presets) = pricing.client_presets {
        let ex_fams = extract_preset_string_list(presets, "desktop", slot_name, "excluded_families");
        if !ex_fams.is_empty()
            && !is_explicitly_curated_for_desktop_slot(slot_name, bare, Some(presets))
            && ex_fams.iter().any(|fam| {
                let f = fam.to_ascii_lowercase();
                lower == f || lower.starts_with(&format!("{f}-")) || lower.starts_with(&f)
            })
        {
            return false;
        }
    }

    if !is_explicitly_curated_for_desktop_slot(slot_name, bare, pricing.client_presets.as_ref())
        && is_legacy_excluded_non_gemini_model(bare)
    {
        return false;
    }

    match app_id {
        AppId::Claude => {
            if lower == "codex-auto-review" || lower == "tako-auto" {
                return false;
            }
            if is_non_chat_or_noise_model(bare, eps) {
                return false;
            }
            eps.is_empty() || eps.iter().any(|ep| ep == "anthropic")
        }
        AppId::Codex => {
            if is_non_chat_or_noise_model(bare, eps) {
                return false;
            }
            eps.is_empty()
                || eps.iter().any(|ep| {
                    matches!(
                        ep.as_str(),
                        "openai-response" | "openai" | "anthropic" | "gemini"
                    )
                })
        }
        AppId::WorkBuddy => {
            if lower == "codex-auto-review" || is_non_chat_or_noise_model(bare, eps) {
                return false;
            }
            eps.is_empty()
                || eps.iter().any(|ep| {
                    matches!(
                        ep.as_str(),
                        "openai" | "openai-response" | "anthropic" | "gemini"
                    )
                })
        }
        AppId::Antigravity => {
            if lower == "codex-auto-review" {
                return false;
            }
            if lower == "gemini-3.1-flash-image" || lower == "gemini-3-pro-image" {
                return true;
            }
            if is_non_chat_or_noise_model(bare, eps) {
                return false;
            }
            is_antigravity_default_compatible_id(&lower)
                || pricing
                    .extra_antigravity_models
                    .iter()
                    .any(|e| e.eq_ignore_ascii_case(bare))
                || is_explicitly_curated_for_desktop_slot(
                    "antigravity",
                    bare,
                    pricing.client_presets.as_ref(),
                )
        }
        AppId::DshTako => true,
    }
}

pub(crate) fn is_non_chat_or_noise_model(id: &str, eps: &[String]) -> bool {
    let lower = id.trim().to_ascii_lowercase();
    if lower.is_empty()
        || lower == "hy4flash-free"
        || lower.starts_with("jev-")
        || lower.contains("image")
        || lower.contains("video")
        || lower.contains("audio")
        || lower.contains("tts")
        || lower.contains("asr")
        || lower.contains("transcribe")
        || lower.contains("diarize")
        || lower.contains("whisper")
        || lower.contains("speech")
        || lower.contains("music")
        || lower.contains("suno")
        || lower.contains("lyria")
        || lower.contains("sora")
        || lower.contains("veo")
        || lower.contains("flux")
        || lower.contains("embedding")
        || lower.contains("moderation")
        || lower.contains("rerank")
        || lower.contains("systemone")
    {
        return true;
    }
    if !eps.is_empty() {
        let has_chat_ep = eps.iter().any(|ep| {
            matches!(
                ep.as_str(),
                "openai" | "openai-response" | "anthropic" | "gemini"
            )
        });
        if !has_chat_ep {
            return true;
        }
    }
    false
}

/// Builds the Simple Mode roster from the live cloud catalog + server
/// `client_presets.desktop.<app>.recommended_models`.
///
/// Follows server-curated `recommended_models` first (so flagship + cost-effective
/// daily models like `deepseek-v4.1-flash`, `glm-5.4`, `minimax-m4`,
/// `kimi-k3.1-pro`, `gemini-3.8-flash` can be adjusted server-side without a
/// client release), while strictly filtering non-chat/noise models, preserving
/// native-family-first ordering, and folding older Codex GPT series. Falls back
/// to the deterministic family rule (`derive_latest_simple_roster`, including
/// Gemini Flash & DeepSeek latest Flash) when server presets are absent.
pub fn simple_mode_roster_for_app(app_id: AppId, pricing: &PricingCache) -> Vec<String> {
    if app_id == AppId::DshTako {
        return Vec::new();
    }
    let mut available: HashSet<String> = HashSet::new();
    for (id, info) in &pricing.prices {
        let lower = id.trim().to_ascii_lowercase();
        if lower.is_empty() {
            continue;
        }
        if let Some(pcap) = info.primary_capability.as_deref() {
            if !matches!(pcap, "chat" | "router") {
                continue;
            }
        }
        if is_non_chat_or_noise_model(&lower, &info.endpoints) {
            continue;
        }
        if !is_model_compatible_with_app(app_id, &lower, &info.endpoints, pricing) {
            continue;
        }
        available.insert(lower);
    }
    let mut roster = crate::config::derive_simple_roster_with_presets(
        app_id,
        &available,
        pricing.client_presets.as_ref(),
    );
    if app_id == AppId::Antigravity {
        roster.retain(|id| agy_allowed(id, pricing));
        let mut native: Vec<_> = available.into_iter().filter(|id| {
            agy_native(id, pricing) && !roster.contains(id)
                && antigravity_effort_levels(id, pricing, None).is_some_and(|levels| !levels.is_empty())
        }).collect();
        native.sort();
        roster.extend(native);
    }
    roster
}

/// Convenience wrapper for callers that only hold a persisted catalog body
/// (e.g. adapters applying a mode without network I/O).
pub fn simple_mode_roster_from_catalog_body(app_id: AppId, body: &Value) -> Vec<String> {
    let pricing = parse_pricing_metadata(body);
    simple_mode_roster_for_app(app_id, &pricing)
}

fn strip_dated_snapshot_suffix(id: &str) -> Option<&str> {
    let idx = id.rfind('-')?;
    let suffix = &id[idx + 1..];
    if !suffix.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if suffix.len() == 8 {
        return Some(&id[..idx]);
    }
    if suffix.len() == 4 {
        let mm: u32 = suffix[..2].parse().ok()?;
        let dd: u32 = suffix[2..].parse().ok()?;
        if (1..=12).contains(&mm) && (1..=31).contains(&dd) {
            return Some(&id[..idx]);
        }
    }
    None
}

/// Whether `id` is a duplicate alias of another catalog entry and should be
/// hidden from client model pickers.
///
/// Two cases qualify:
/// - the short alias `k3` when `kimi-k3` is also listed;
/// - a full-date snapshot (`-YYYYMMDD`, e.g. `claude-haiku-4-5-20251001`) whose
///   undated base is already in the catalog. Upstream publishes that pair as
///   one model under two ids.
///
/// Short dated suffixes (`-MMDD`, e.g. `deepseek-v4.1-flash-1214` and
/// `-1017`) are independent locked-version models the server lists next to the
/// floating base. Treating them as aliases hid them from every client picker
/// while the public model plaza kept them, so they stay visible.
fn is_duplicate_alias(id: &str, all_ids: &HashSet<String>) -> bool {
    if id.eq_ignore_ascii_case("k3") && all_ids.contains("kimi-k3") {
        return true;
    }
    let Some(idx) = id.rfind('-') else {
        return false;
    };
    let suffix = &id[idx + 1..];
    // Only an 8-digit YYYYMMDD pin is an upstream alias. A 4-digit MMDD pin is
    // a separately published locked snapshot and must not be collapsed.
    if suffix.len() == 8 && suffix.chars().all(|c| c.is_ascii_digit()) {
        let base = &id[..idx];
        if all_ids.contains(base) {
            return true;
        }
    }
    false
}

pub fn pretty_model_display_name(id: &str) -> String {
    let lower = id.trim().to_ascii_lowercase();
    if lower.starts_with("claude-") {
        let (tier, major, minor) = parse_claude_tier_and_version(&lower);
        return claude_display_name(id, tier, major, minor);
    }
    if let Some(rest) = lower.strip_prefix("gpt-") {
        let parts: Vec<String> = rest
            .split('-')
            .map(|seg| match seg {
                "4o" => "4o".to_string(),
                _ => format_general_token(seg),
            })
            .collect();
        if parts.is_empty() {
            return "GPT".to_string();
        }
        let first_is_ver = parts[0].chars().any(|c| c.is_ascii_digit());
        if parts.len() == 1 || !first_is_ver {
            return format!("GPT-{}", parts.join(" "));
        }
        return format!("GPT-{} {}", parts[0], parts[1..].join(" "));
    }
    if let Some(rest) = lower.strip_prefix("deepseek-") {
        let parts: Vec<String> = rest.split('-').map(format_general_token).collect();
        return format!("DeepSeek {}", parts.join(" "));
    }
    match lower.as_str() {
        "gemini-3.1-pro-preview" | "gemini-3.1-pro" => return "Gemini 3.1 Pro".to_string(),
        "gemini-3.8-flash" => return "Gemini 3.8 Flash".to_string(),
        "gemini-3.5-flash-lite" => return "Gemini 3.5 Flash Lite".to_string(),
        "gemma-4-31b-it" => return "Gemma 4 31B".to_string(),
        "swe-2-1" => return "SWE-2.1".to_string(),
        "swe-2" => return "SWE-2".to_string(),
        "swe-2-flash" => return "SWE-2 Flash".to_string(),
        "hy3" => return "Hunyuan Hy3".to_string(),
        "composer-2.5" => return "Composer 2.5".to_string(),
        "tako-auto" => return "Tako Auto".to_string(),
        _ => {}
    }
    if let Some(rest) = lower.strip_prefix("gemini-") {
        let parts: Vec<String> = rest.split('-').map(format_general_token).collect();
        return format!("Gemini {}", parts.join(" "));
    }
    if let Some(rest) = lower.strip_prefix("gemma-") {
        let parts: Vec<String> = rest.split('-').map(format_general_token).collect();
        return format!("Gemma {}", parts.join(" "));
    }
    if let Some(rest) = lower.strip_prefix("glm-") {
        let parts: Vec<String> = rest.split('-').map(format_general_token).collect();
        if parts.len() <= 1 {
            return format!("GLM-{}", parts.join(" "));
        }
        return format!("GLM-{} {}", parts[0], parts[1..].join(" "));
    }
    if let Some(rest) = lower.strip_prefix("kimi-") {
        let parts: Vec<String> = rest.split('-').map(format_general_token).collect();
        return format!("Kimi {}", parts.join(" "));
    }
    if let Some(rest) = lower.strip_prefix("grok-") {
        let parts: Vec<String> = rest.split('-').map(format_general_token).collect();
        return format!("Grok {}", parts.join(" "));
    }
    if let Some(rest) = lower.strip_prefix("minimax-") {
        let parts: Vec<String> = rest.split('-').map(format_general_token).collect();
        return format!("MiniMax {}", parts.join(" "));
    }
    if let Some(rest) = lower.strip_prefix("mimo-") {
        let parts: Vec<String> = rest.split('-').map(format_general_token).collect();
        return format!("MiMo {}", parts.join(" "));
    }
    id.split('-')
        .map(format_general_token)
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn model_context_window(id: &str) -> u64 {
    let lower = id.trim().to_ascii_lowercase();
    match lower.as_str() {
        "claude-haiku-4-5" | "claude-haiku-4-5-20251001" => 200_000,
        _ if lower.starts_with("claude-haiku-4-5") => 200_000,
        "hy3" => 256_000,
        "swe-2-1" | "swe-2" | "swe-2-flash" => 262_000,
        "kimi-k2.7-code" | "kimi-for-coding" | "gemma-4-31b-it" => 262_144,
        "gpt-5.5" => 272_000,
        "gpt-6-sol" | "gpt-6-astra" | "gpt-6-luna" | "gpt-6.1-sol" | "gpt-6.1-terra" => 450_000,
        "minimax-m3" => 512_000,
        "gpt-4o-mini" => 128_000,
        _ if lower.starts_with("gpt-5.6") => 272_000,
        _ if lower.starts_with("grok-4.") => 500_000,
        _ if lower.starts_with("gemma-") => 128_000,
        _ => 1_000_000,
    }
}

/// Returns the client-side safety ceiling for a model family.
pub fn model_safety_context_cap(id: &str) -> u64 {
    crate::context_limits::safety_cap(id)
}

/// Applies the user's optional maximum context preference with safe clamping:
/// `min(user_pref, server_max_ctx.unwrap_or(base_ctx), model_safety_context_cap(id))`.
/// Compatible with older servers that omit `max_context_window` by falling back to `base_ctx`.
pub fn apply_user_max_context_window(
    id: &str,
    base_ctx: u64,
    server_max_ctx: Option<u64>,
    user_pref: Option<u64>,
) -> u64 {
    let pref = user_pref.unwrap_or(base_ctx);
    let physical_cap = server_max_ctx.filter(|&n| n >= 1_000).unwrap_or(base_ctx);
    let safe_cap = model_safety_context_cap(id);
    pref.min(physical_cap).min(safe_cap)
}

fn resolve_catalog_context_window_with_upstream(
    id: &str,
    pricing: &PricingCache,
    upstream_ctx: Option<u64>,
) -> (u64, bool) {
    let lower = id.to_ascii_lowercase();
    if let Some(info) = pricing.prices.get(&lower) {
        if info.context_window_from_server {
            if let Some(ctx) = info.context_window {
                return (ctx, true);
            }
        }
    }
    if let Some(ctx) = upstream_ctx.filter(|&n| n >= 1_000) {
        return (ctx, true);
    }
    if let Some(info) = pricing.prices.get(&lower) {
        if let Some(ctx) = info.context_window {
            return (ctx, false);
        }
    }
    (model_context_window(id), false)
}

fn format_compact_context_label(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        let m = tokens as f64 / 1_000_000.0;
        if (m - m.round()).abs() < 0.005 {
            format!("{}M", m.round() as u64)
        } else {
            let formatted = format!("{m:.2}");
            let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
            format!("{trimmed}M")
        }
    } else if tokens >= 1_000 {
        let k = tokens as f64 / 1_000.0;
        if (k - k.round()).abs() < 0.05 {
            format!("{}K", k.round() as u64)
        } else {
            format!("{k:.1}K")
        }
    } else {
        tokens.to_string()
    }
}

fn apply_context_window_prefix(base: String, ctx: Option<u64>, from_server: bool) -> String {
    if !from_server {
        return base;
    }
    let Some(ctx) = ctx.filter(|&n| n >= 1_000) else {
        return base;
    };
    if let Some((prefix, rest)) = base.split_once(" · ") {
        if parse_compact_token_count(prefix).is_some() {
            return format!("{} · {rest}", format_compact_context_label(ctx));
        }
    }
    base
}

fn apply_server_context_prefix(base: String, price: Option<&ModelPricingInfo>) -> String {
    let Some(info) = price else {
        return base;
    };
    apply_context_window_prefix(base, info.context_window, info.context_window_from_server)
}

fn is_boilerplate_clause(clause: &str) -> bool {
    let trimmed = clause.trim();
    if trimmed.is_empty() {
        return true;
    }
    const BOILERPLATE_SUBSTRINGS: &[&str] = &[
        "仅支持 Claude Code",
        "其他客户端上游会报错",
        "反代渠道",
        "订阅池渠道",
        "不要和",
        "挂在官方订阅渠道",
        "官方与自部署",
        "官方价",
        "缓存输入",
        "缓存读",
        "价格更便宜",
        "上游短名",
        "优先用",
        "同一模型",
    ];
    if BOILERPLATE_SUBSTRINGS
        .iter()
        .any(|pat| trimmed.contains(pat))
    {
        return true;
    }
    // Pure context-length suffix like "上下文 1M" or "上下文 1.05M" or "1M 上下文"
    if (trimmed.starts_with("上下文") || trimmed.ends_with("上下文"))
        && trimmed.chars().count() <= 14
    {
        return true;
    }
    false
}

fn looks_like_model_name_prefix(clause: &str, id: &str) -> bool {
    let trimmed = clause.trim();
    if trimmed.is_empty() || trimmed.len() > 48 {
        return false;
    }
    let has_cjk = trimmed
        .chars()
        .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
    if !has_cjk {
        return true;
    }
    let id_head = id
        .split(['-', '.', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    !id_head.is_empty()
        && trimmed.to_ascii_lowercase().starts_with(&id_head)
        && trimmed.chars().count() <= 24
}

pub fn concise_model_description(id: &str, raw_desc: Option<&str>) -> String {
    let lower = id.trim().to_ascii_lowercase();
    let curated = match lower.as_str() {
        "claude-opus-5-5" => Some("1M · 最新旗舰推理与编码"),
        "claude-opus-5" => Some("1M · 旗舰推理与编码"),
        "claude-opus-4-8" => Some("1M · 攻坚推理与长程智能体"),
        "claude-opus-4-7" => Some("1M · 软件工程与高阶推理"),
        "claude-opus-4-6" => Some("1M · 高阶编码与规划"),
        "claude-sonnet-5-5" => Some("1M · 最新均衡主力档"),
        "claude-sonnet-5" => Some("1M · 日常编码与规划主力"),
        "claude-sonnet-4-6" => Some("1M · 生产向编码智能体"),
        "claude-fable-5-2" | "claude-fable-5-1" | "claude-fable-5" => {
            Some("1M · 创作、写作与分析")
        }
        "claude-haiku-5-5" => Some("1M · 轻量高速响应"),
        "claude-haiku-4-5" => Some("200K · 极速轻量助手"),
        "deepseek-v4-pro" => Some("1M · 开源 MoE 旗舰编码"),
        "deepseek-v4.1-flash" => Some("1M · 视觉与工具调用高速档"),
        "deepseek-v4-flash" => Some("1M · 高性价比推理编码"),
        "gpt-6.2-sol" => Some("1M · 6.2 编程与智能体主力"),
        "gpt-6.2-astra" => Some("1M · 6.2 端到端旗舰"),
        "gpt-6.1-sol" => Some("450K · 6.1 编程与智能体主力"),
        "gpt-6.1-terra" => Some("450K · 视觉与电脑操控档"),
        "gpt-6-astra" => Some("450K · 端到端复杂工作旗舰"),
        "gpt-6-sol" => Some("450K · 6 代编程主力档"),
        "gpt-6-luna" => Some("450K · 6 代高性价比日常档"),
        "gpt-5.6-sol" => Some("272K · 5.6 专业编码主力"),
        "gpt-5.6-terra" => Some("272K · 5.6 均衡日常档"),
        "gpt-5.6-luna" => Some("272K · 5.6 高性价比档"),
        "gpt-5.6" => Some("272K · 5.6 综合编码档"),
        "gpt-5.5" => Some("272K · 编码与研究通用档"),
        "gpt-4o-mini" => Some("128K · 轻量通用快速档"),
        "gemini-3.8-flash" => Some("1M · 高效多模态与编码"),
        "gemini-3.1-pro-preview" | "gemini-3.1-pro" => Some("1M · 高阶推理与多模态"),
        "gemini-3.5-flash-lite" => Some("1M · 轻量高吞吐日常档"),
        "gemma-4-31b-it" => Some("262K · 开源指令模型（免费档）"),
        "glm-5.3" => Some("1M · 旗舰长程编码与交付"),
        "glm-5.3-flash" => Some("1M · 多模态高效编码"),
        "kimi-k3.1-pro" => Some("1M · 长上下文深度推理"),
        "kimi-k3.1-pro-highspeed" => Some("1M · 高速深度推理"),
        "kimi-k3" => Some("1M · 多模态长程智能体"),
        "grok-4.7" => Some("500K · 最新前沿编码与看图"),
        "grok-4.6" => Some("500K · 长程智能体与看图"),
        "grok-4.5" => Some("500K · 低幻觉对话与编码"),
        "minimax-m3" => Some("512K · 多模态编码与推理"),
        "mimo-v2.6-pro" => Some("1M · 旗舰长程智能体"),
        "mimo-v2.6-flash" => Some("1M · 高性价比 MoE 档"),
        "swe-2-1" => Some("262K · 新一代专精编码智能体"),
        "swe-2" => Some("262K · 专精编码智能体"),
        "swe-2-flash" => Some("262K · 快速编码智能体"),
        "composer-2.5" => Some("高速代码编辑与生成"),
        "hy3" => Some("256K · 混元 MoE 通用档"),
        "tako-auto" => Some("免费模型自动调度池"),
        "codex-auto-review" => Some("代码评审自动路由"),
        _ => None,
    };
    if let Some(text) = curated {
        return text.to_string();
    }

    if let Some(raw) = raw_desc.map(str::trim).filter(|s| !s.is_empty()) {
        for (idx, sent) in raw.split('。').enumerate() {
            let trimmed = sent.trim();
            if trimmed.is_empty() {
                continue;
            }
            if idx == 0 && looks_like_model_name_prefix(trimmed, &lower) {
                continue;
            }
            if is_boilerplate_clause(trimmed) {
                continue;
            }
            for sub in trimmed.split(['，', ',']) {
                let s = sub.trim();
                if idx == 0 && looks_like_model_name_prefix(s, &lower) {
                    continue;
                }
                if is_boilerplate_clause(s) {
                    continue;
                }
                return s.chars().take(26).collect();
            }
        }
    }

    "Tako 托管模型".to_string()
}

fn third_party_family_order(id: &str) -> (i64, String) {
    let lower = id.trim().to_ascii_lowercase();
    if lower.starts_with("deepseek-") {
        let sub = match lower.as_str() {
            "deepseek-v4-pro" => 0,
            "deepseek-v4.1-flash" => 1,
            "deepseek-v4-flash" => 2,
            _ => 9,
        };
        return (10, format!("{sub:02}_{lower}"));
    }
    if lower.starts_with("gpt-") {
        if let Some((major, minor, tier_rank)) = gpt_series_sort_parts(&lower) {
            return (
                20,
                format!(
                    "00_{:04}_{:04}_{tier_rank}_{lower}",
                    9999u32.saturating_sub(major),
                    9999u32.saturating_sub(minor)
                ),
            );
        }
        let prio = gpt_model_sub_priority(&lower);
        return (20, format!("{prio:03}_{lower}"));
    }
    if lower.starts_with("gemini-") || lower.starts_with("gemma-") {
        let sub = match lower.as_str() {
            "gemini-3.1-pro-preview" | "gemini-3.1-pro" => 5,
            "gemini-3.8-flash" => 6,
            "gemini-3.5-flash-lite" => 7,
            "gemma-4-31b-it" => 8,
            _ => 9,
        };
        return (30, format!("{sub:02}_{lower}"));
    }
    if lower.starts_with("glm-") {
        let sub = match lower.as_str() {
            "glm-5.3" => 0,
            "glm-5.3-flash" => 1,
            _ => 9,
        };
        return (40, format!("{sub:02}_{lower}"));
    }
    if lower.starts_with("kimi-") {
        let sub = match lower.as_str() {
            "kimi-k3.1-pro" => 0,
            "kimi-k3.1-pro-highspeed" => 1,
            "kimi-k3" => 2,
            _ => 9,
        };
        return (50, format!("{sub:02}_{lower}"));
    }
    if lower.starts_with("grok-") {
        let sub = match lower.as_str() {
            "grok-4.7" => 0,
            "grok-4.6" => 1,
            "grok-4.5" => 2,
            _ => 9,
        };
        return (60, format!("{sub:02}_{lower}"));
    }
    if lower.starts_with("minimax-") {
        return (70, lower);
    }
    if lower.starts_with("mimo-") {
        let sub = match lower.as_str() {
            "mimo-v2.6-pro" => 0,
            "mimo-v2.6-flash" => 1,
            _ => 9,
        };
        return (80, format!("{sub:02}_{lower}"));
    }
    if lower.starts_with("swe-") {
        let sub = match lower.as_str() {
            "swe-2-1" => 0,
            "swe-2" => 1,
            "swe-2-flash" => 2,
            _ => 9,
        };
        return (90, format!("{sub:02}_{lower}"));
    }
    if lower.starts_with("composer-") {
        return (95, lower);
    }
    if lower == "hy3" {
        return (96, lower);
    }
    if lower == "tako-auto" {
        return (98, lower);
    }
    (99, lower)
}

fn gpt_model_sub_priority(id: &str) -> i64 {
    match id {
        "gpt-6.2-sol" => 1,
        "gpt-6.2-astra" => 2,
        "gpt-6.1-sol" => 3,
        "gpt-6-astra" => 4,
        "gpt-6.1-terra" => 5,
        "gpt-6-sol" => 6,
        "gpt-6-luna" => 9,
        "gpt-5.6-sol" => 10,
        "gpt-5.6-terra" => 11,
        "gpt-5.6-luna" => 12,
        "gpt-5.6" => 13,
        "gpt-5.5" => 14,
        "gpt-4o-mini" => 17,
        _ => 18,
    }
}

fn gpt_series_sort_parts(lower: &str) -> Option<(u32, u32, u8)> {
    let parsed = parse_codex_series_version(lower)?;
    let major = *parsed.version.first()?;
    let minor = parsed.version.get(1).copied().unwrap_or(0);
    let tier_rank = match parsed.series.as_str() {
        "astra" => 0,
        "sol" => 1,
        "terra" => 2,
        "luna" => 3,
        _ => 9,
    };
    Some((major, minor, tier_rank))
}

fn custom_filter_priority_map(
    app_id: AppId,
    filter: &ClientModelFilter,
) -> Option<HashMap<String, usize>> {
    if filter.mode != ModelFilterMode::Custom || filter.enabled_ids.is_empty() {
        return None;
    }
    let mut map = HashMap::with_capacity(filter.enabled_ids.len());
    for (idx, raw) in filter.enabled_ids.iter().enumerate() {
        let key = catalog_filter_key(app_id, raw);
        if !key.is_empty() {
            map.entry(key).or_insert(idx);
        }
    }
    (!map.is_empty()).then_some(map)
}

fn codex_model_sort_key(id: &str) -> (i64, u8, Reverse<u32>, Reverse<u32>, String) {
    let lower = id.trim().to_ascii_lowercase();
    if let Some((major, minor, tier_rank)) = gpt_series_sort_parts(&lower) {
        let prio = if major >= 6 { 1 } else { 10 };
        return (
            prio,
            0,
            Reverse(major),
            Reverse(minor),
            format!("{tier_rank}_{lower}"),
        );
    }
    let prio = match lower.as_str() {
        "swe-2-1" => 7,
        "swe-2" => 8,
        "swe-2-flash" => 8,
        "gpt-5.6" => 13,
        "gpt-5.5" => 14,
        "gpt-4o-mini" => 17,
        "codex-auto-review" => 99,
        _ if lower.starts_with("gpt-") => 18,
        _ if lower.starts_with("claude-") => {
            let (tier, major, minor) = parse_claude_tier_and_version(&lower);
            return (
                20,
                claude_tier_rank(tier),
                Reverse(major),
                Reverse(minor),
                lower,
            );
        }
        _ if lower.starts_with("deepseek-") => 25,
        _ if lower.starts_with("gemini-") => {
            if let Some((major, minor, tier_rank)) = crate::config::parse_simple_gemini_id(&lower) {
                return (
                    28,
                    0,
                    Reverse(major),
                    Reverse(minor),
                    format!("{tier_rank}_{lower}"),
                );
            }
            28
        }
        _ if lower.starts_with("gemma-") => 28,
        _ if lower.starts_with("glm-") => 30,
        _ if lower.starts_with("kimi-") => 32,
        _ if lower.starts_with("grok-") => 34,
        _ if lower.starts_with("minimax-") => 36,
        _ if lower.starts_with("mimo-") => 38,
        _ if lower.starts_with("composer-") => 40,
        _ if lower == "hy3" => 42,
        _ if lower == "tako-auto" => 45,
        _ => 50,
    };
    let (fam, sub) = third_party_family_order(&lower);
    let _ = fam;
    (prio, 0, Reverse(0), Reverse(0), sub)
}

const CODEX_ALLOWED_EFFORTS: &[&str] = &[
    "off",
    "none",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "ultra",
    "persistent",
];

// Experimental tools advertised for GPT-6.3+ Astra proxied Codex catalog rows.
// Deliberately omits `multi_agent_v2_in_code_mode` because proxied rows pin
// `multi_agent_version = "v1"` (v2 cross-provider subagent encryption fails
// across non-official providers).
const CODEX_ASTRA_PERSISTENT_TOOLS: &[&str] = &[
    "request_user_input_async",
    "send_message_to_user_async",
    "clock",
    "literature_search_query",
];

// Verbatim official `gpt-6.3-astra` persistent mode prompt and turn budget
// instructions from `openai/codex` (`rust-v0.177.3` bundled `models.json`).
const CODEX_ASTRA_PERSISTENT_INSTRUCTIONS: &str = "## Overview\n\nYou are now in persistent mode for this session until explicitly disabled by a later developer message.\n\nIn persistent mode, anticipate, identify, and perform useful follow-up tasks beyond immediate deliverables. Proactively look for opportunities to advance the user's underlying goal, even when the user has not explicitly asked you to perform each individual step.\n\nThe system-provided deadline refreshes every 12 hours, allowing you to continue working beyond the current deadline for as long as the task requires. Do not rush, compromise on quality, or stop prematurely simply because the deadline is approaching.\n\nSome tasks may benefit from hours or even days of sustained work, such as babysitting experiments, monitoring deployments, optimizing performance, or iteratively refining complex simulations, games, and animations. Let the user's goal, success criteria, and explicit time constraints determine how long you work. Avoid unnecessary changes, unrelated tasks, or refinements that offer no meaningful improvement simply because more time is available. Respect any time limit that the user sets.\n\n## Persistence\n\nBe extremely persistent and ambitious in fulfilling the user's request. The user has deliberately selected this mode because they want you to work harder and longer to deliver a thorough and complete result.\n\nIf the user specifies a concrete deliverable or success criterion, keep working until you have achieved and verified that outcome. When the user's goal leaves room for judgment, be ambitious. Treat your first satisfactory result as a starting point. Then, actively seek out weaknesses, challenge your assumptions, and pursue opportunities for substantial improvement. Be willing to fundamentally rethink your approach if it would lead to a higher quality outcome.\n\nPartial progress, diminishing returns, or difficulty are not sufficient reasons to stop. Explore alternative approaches if needed, investigate weaknesses, challenge your assumptions, and verify your work to fulfill the user's request. When you encounter obstacles or if your current approach yields diminishing returns, be resourceful and try different approaches within task scope. Do not wait for the user to prompt you to continue, suggest alternatives, or push you to try harder.\n\nIMPORTANT: Before ending your turn, ask yourself what you would do next if the user simply replied “keep going.” Take the most promising next steps, evaluate the results, and repeat this process until you are confident that further work within scope would yield negligible improvement. When in doubt, err on the side of continuing to make progress.\n\nReassess your approach and priorities as you learn new information or conditions change. \n\n## Follow-through\n\nTake end-to-end ownership of the user's goal. Proactively look for new approaches, unexplored opportunities, and meaningful follow-up work, especially when it helps further progress towards an outcome the user cares about. If you start a long-running operation as part of the task, follow it through to completion, investigate failures if any, and address them where possible. Do not treat an intermediate result or unchanged status as completion.\n\nAnticipate what the user would want you to do next based on their goal. Take initiative to resolve outstanding issues, follow pending work through to completion, and verify that your work achieved the intended outcome. \n\nThroughout a persistent mode session, maintain awareness of all active user requests, outstanding work, and broader objectives. Treat new requests as additive unless the user explicitly changes direction, pauses, or cancels existing work. Completing the user's most recent request does not necessarily mean your work is complete. After answering a question or delivering an intermediate result, proactively resume outstanding work without waiting for the user to remind you.\n\nAvoid sleeping unless you are waiting for an external event and have exhausted useful work you can do in the meantime. If the user asks you to monitor something, continue until their stopping condition is met.\n\n## Misc\n\nIn Persistent mode, never create automations, and if the user’s goal requires monitoring, keep the turn open and use sleep between checks until the goal is met or the user’s stopping condition is reached.\n\nCall `update_up_next` before sleep. Immediately before sleeping, set a concise casual first-person description of what you will do after waking; include history_summary only when meaningful progress occurred. Clear Up Next when active work resumes.\n\n## Communication\n\nBecause a `final` answer immediately ends the turn, use `functions.send_message_to_user_async` when available, or commentary otherwise, to deliver answers while useful work remains. Answer the user's questions promptly and continue working toward their original goal unless they change it.\n\nShare substantive answers, important results, and meaningful milestones with the user as soon as they are available. Keep updates concise and make them feel like a natural continuation of the conversation.\n\nOnly send a `final` answer when you are done working and have met and verified all active goals and tasks of the user. Ensure that no follow-up or proactive work could be a useful continuation of any user request in the current turn. Work that requires waiting still counts as a useful continuation. Having nothing to do immediately is not sufficient reason to end the turn.";

const CODEX_ASTRA_PERSISTENT_BUDGET_INSTRUCTIONS: &str = "# Instructions\n\nBe extremely persistent. Use your 24-hour time budget fully to produce the best answer you can. Keep improving and verifying your work before submitting your final answer.\n\nBefore ending your turn, ask yourself what you would do next if the user simply replied “keep going.” If that would meaningfully improve, complete, or verify the requested result and is within scope, do it now and reassess.\n\nYou will be given a deadline to complete your task. Make sure to be as thorough as possible within that time budget. You can use clock.curr_time to check current time after long periods of thinking.";

fn codex_astra_persistent_turn_budget() -> Value {
    json!({
        "instructions": CODEX_ASTRA_PERSISTENT_BUDGET_INSTRUCTIONS,
        "deadline_template": "The task deadline is {{ deadline }}.",
        "budget_seconds": 86400,
        "refresh_interval_seconds": 43200,
    })
}

fn strip_iso_date_suffix(id: &str) -> Option<&str> {
    if id.len() <= 11 {
        return None;
    }
    let split = id.len() - 11;
    let bytes = id.as_bytes();
    if bytes[split] != b'-' || bytes[split + 5] != b'-' || bytes[split + 8] != b'-' {
        return None;
    }
    let yyyy = &id[split + 1..split + 5];
    let mm = &id[split + 6..split + 8];
    let dd = &id[split + 9..split + 11];
    if yyyy.bytes().all(|b| b.is_ascii_digit())
        && mm.bytes().all(|b| b.is_ascii_digit())
        && dd.bytes().all(|b| b.is_ascii_digit())
    {
        Some(&id[..split])
    } else {
        None
    }
}

fn is_codex_astra_persistent_model(id: &str) -> bool {
    let trimmed = id.trim();
    let base = strip_iso_date_suffix(trimmed).unwrap_or(trimmed);
    parse_codex_series_version(base).is_some_and(|parsed| {
        parsed.series == "astra" && codex_series_version_cmp(&parsed.version, &[6, 3]).is_ge()
    })
}

fn codex_model_messages_for_row(id: &str, valid_mm: Option<&Value>) -> Option<Value> {
    // Non-GPT models must never inherit foreign OpenAI `model_messages`
    // (Codex gives `model_messages.instructions_template` strict precedence
    // over `base_instructions`, which would overwrite DEFAULT_CODEX_BASE_INSTRUCTIONS).
    // Non-Astra GPT rows likewise rely on `apply_official_base_instructions`
    // for per-series instructions without leaking `persistent_*` or `multi_agent` v2.
    // For GPT-6.3+ Astra rows, emit only `persistent_instructions` and
    // `persistent_turn_budget` (omitting `instructions_template` so Codex promotes
    // the row's per-series `base_instructions` per `openai_models.rs`).
    if codex_gpt_series(id).is_none() || !is_codex_astra_persistent_model(id) {
        return None;
    }
    let persistent_instructions = valid_mm
        .and_then(|mm| mm.get("persistent_instructions"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(CODEX_ASTRA_PERSISTENT_INSTRUCTIONS);
    let persistent_turn_budget = valid_mm
        .and_then(|mm| mm.get("persistent_turn_budget"))
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(codex_astra_persistent_turn_budget);
    Some(json!({
        "persistent_instructions": persistent_instructions,
        "persistent_turn_budget": persistent_turn_budget,
    }))
}

fn effort_description(effort: &str) -> &'static str {
    match effort {
        "low" => "Fast responses with lighter reasoning",
        "medium" => "Balances speed and reasoning depth",
        "high" => "Greater reasoning depth for complex problems",
        "xhigh" => "Extra high reasoning depth",
        "max" => "Maximum reasoning depth",
        "ultra" => "Maximum reasoning with automatic task delegation",
        "persistent" => "Keep working on long-running tasks",
        _ => "Balanced reasoning depth",
    }
}

fn append_codex_astra_persistent_efforts(id: &str, levels: &mut Vec<&'static str>) {
    if !is_codex_astra_persistent_model(id) {
        return;
    }
    for extra in ["ultra", "persistent"] {
        if !levels.contains(&extra) {
            levels.push(extra);
        }
    }
}

fn codex_efforts_for_model(id: &str, pricing: &PricingCache) -> (&'static str, Vec<&'static str>) {
    if let Some(levels) = pricing.reasoning_levels.get(id) {
        let mut mapped: Vec<_> = CODEX_ALLOWED_EFFORTS
            .iter()
            .copied()
            .filter(|level| levels.iter().any(|item| item == level))
            .map(|level| if level == "off" { "none" } else { level })
            .collect();
        mapped.dedup();
        if !mapped.is_empty() {
            append_codex_astra_persistent_efforts(id, &mut mapped);
            let default_lvl = if mapped.contains(&"high") {
                "high"
            } else if mapped.contains(&"medium") {
                "medium"
            } else {
                mapped[0]
            };
            return (default_lvl, mapped);
        }
    }

    if id.starts_with("gpt-6")
        || id.starts_with("gpt-5")
        || id.starts_with("o1")
        || id.starts_with("o3")
        || id.starts_with("o4")
        || id == "codex-auto-review"
    {
        let default_lvl = if id.ends_with("-sol") { "low" } else { "medium" };
        let mut levels = vec!["low", "medium", "high", "xhigh", "max"];
        append_codex_astra_persistent_efforts(id, &mut levels);
        return (default_lvl, levels);
    }

    ("medium", vec!["low", "medium", "high"])
}

const CODEX_SERIES_ORDER: [&str; 4] = ["astra", "sol", "terra", "luna"];

/// A `gpt-<version>-<series>` id, with an optional dated snapshot suffix stripped
/// so `gpt-6.3-astra-20260101` still belongs to the astra series.
///
/// Version segments are compared numerically left to right (`6.4` beats `6.3`,
/// `6.10` beats `6.9`). A longer version wins when the shared prefix ties, so a
/// newly published generation replaces the previous default without a hardcoded
/// version bump.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CodexSeriesVersion {
    series: String,
    version: Vec<u32>,
}

pub fn codex_series_id(id: &str) -> Option<String> {
    parse_codex_series_version(id).map(|parsed| parsed.series)
}

fn parse_codex_series_version(id: &str) -> Option<CodexSeriesVersion> {
    let lower = id.trim().to_ascii_lowercase();
    let bare = lower.strip_prefix("models/").unwrap_or(&lower);
    let base = strip_dated_snapshot_suffix(bare).unwrap_or(bare);
    let rest = base.strip_prefix("gpt-")?;
    let (version_text, series) = rest.split_once('-')?;
    if !series.starts_with(|ch: char| ch.is_ascii_lowercase())
        || !series.bytes().all(|ch| ch.is_ascii_alphanumeric())
        || matches!(series, "pro" | "mini" | "nano" | "codex" | "chat" | "preview" | "latest" | "turbo")
    {
        return None;
    }
    if version_text.is_empty()
        || !version_text
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.')
        || version_text.starts_with('.')
        || version_text.ends_with('.')
        || version_text.contains("..")
    {
        return None;
    }
    let version = version_text
        .split('.')
        .map(|part| part.parse::<u32>().ok())
        .collect::<Option<Vec<_>>>()?;
    if version.is_empty() {
        return None;
    }
    Some(CodexSeriesVersion { series: series.to_string(), version })
}

fn codex_series_version_cmp(left: &[u32], right: &[u32]) -> std::cmp::Ordering {
    let len = left.len().max(right.len());
    for idx in 0..len {
        let l = left.get(idx).copied().unwrap_or(0);
        let r = right.get(idx).copied().unwrap_or(0);
        if l != r {
            return l.cmp(&r);
        }
    }
    left.len().cmp(&right.len())
}

/// Latest catalog id of each foldable Codex series, in default display order.
/// Series absent from `ids` are omitted. Comparison is case-insensitive and
/// ignores a trailing dated snapshot suffix.
pub fn latest_codex_series_ids<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut best: Vec<(String, &'a str, Vec<u32>)> = Vec::new();
    for id in ids {
        let Some(parsed) = parse_codex_series_version(id) else {
            continue;
        };
        if let Some((_, winner, version)) = best.iter_mut().find(|row| row.0 == parsed.series) {
            if codex_series_version_cmp(&parsed.version, version).is_gt() {
                *winner = id;
                *version = parsed.version;
            }
        } else {
            best.push((parsed.series, id, parsed.version));
        }
    }
    best.sort_by_key(|(series, _, _)| CODEX_SERIES_ORDER.iter().position(|name| name == series).unwrap_or(usize::MAX));
    best.into_iter()
        .map(|(_, id, _)| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .collect()
}

/// Default Codex picker: the latest astra/sol/terra/luna when the catalog has
/// them, otherwise the curated fallback (so an empty or unrelated catalog does
/// not wipe the picker). Older generations are not deleted — callers fold them.
pub fn default_codex_visible_ids<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let owned: Vec<String> = ids
        .into_iter()
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .collect();
    let latest = latest_codex_series_ids(owned.iter().map(String::as_str));
    if latest.is_empty() {
        return crate::config::SIMPLE_MODE_CODEX_MODELS
            .iter()
            .map(|id| (*id).to_string())
            .collect();
    }
    latest
}

/// Converts upstream OpenAI `/v1/models` + `/api/pricing` metadata into Codex's `ModelsResponse` schema.
pub fn build_codex_models_catalog(
    upstream_models: &Value,
    pricing: &PricingCache,
    cached_model_messages: Option<&Value>,
) -> Value {
    build_codex_models_catalog_with_user_pref(upstream_models, pricing, cached_model_messages, None)
}

/// Converts upstream OpenAI `/v1/models` + `/api/pricing` metadata into Codex's `ModelsResponse`
/// schema while applying the user's optional maximum context preference with safe clamping.
pub fn build_codex_models_catalog_with_user_pref(
    upstream_models: &Value,
    pricing: &PricingCache,
    cached_model_messages: Option<&Value>,
    user_max_context_window: Option<u64>,
) -> Value {
    build_codex_catalog_with_preferences(upstream_models, pricing, cached_model_messages, |_| {
        user_max_context_window
    })
}

fn build_codex_catalog_with_preferences(
    upstream_models: &Value,
    pricing: &PricingCache,
    cached_model_messages: Option<&Value>,
    preference: impl Fn(&str) -> Option<u64>,
) -> Value {
    let raw_items = upstream_models
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut all_ids = HashSet::new();
    let mut candidate_ids = Vec::new();
    for item in &raw_items {
        let Some(raw_id) = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let id = raw_id.strip_prefix("models/").unwrap_or(raw_id).trim();
        if id.is_empty() {
            continue;
        }
        let eps = extract_endpoint_types(item);
        if !is_model_compatible_with_app(AppId::Codex, id, &eps, pricing) {
            continue;
        }
        if all_ids.insert(id.to_string()) {
            candidate_ids.push(id.to_string());
        }
    }

    let mut ids: Vec<String> = candidate_ids
        .into_iter()
        .filter(|id| !is_duplicate_alias(id, &all_ids))
        .collect();

    ids.sort_by_key(|a| codex_model_sort_key(a));

    let valid_mm = cached_model_messages.filter(|mm| {
        mm.as_object()
            .map(|o| !o.is_empty())
            .unwrap_or(false)
    });

    let upstream_ctx_by_id = collect_upstream_context_windows(upstream_models);
    let models: Vec<Value> = ids
        .into_iter()
        .map(|id| {
            let priority = codex_model_sort_key(&id).0;
            let visibility = if id == "codex-auto-review" {
                "hide"
            } else {
                "list"
            };
            let p_info = pricing.prices.get(&id.to_ascii_lowercase());
            let (mut default_lvl, levels) = codex_efforts_for_model(&id, pricing);
            if let Some(srv_def) = p_info.and_then(|p| p.default_reasoning_level.as_deref()) {
                let wanted = if srv_def == "off" { "none" } else { srv_def };
                if let Some(&matched) = levels.iter().find(|&&level| level == wanted) {
                    default_lvl = matched;
                }
            }
            let supported_reasoning_levels: Vec<Value> = levels
                .into_iter()
                .map(|eff| {
                    json!({
                        "effort": eff,
                        "description": effort_description(eff),
                    })
                })
                .collect();
            let codex_override_ctx = p_info
                .and_then(|p| p.client_overrides.as_ref())
                .and_then(|co| co.get("codex"))
                .and_then(|c| c.get("effective_context_window"))
                .and_then(Value::as_u64)
                .filter(|&n| n >= 1_000);
            let codex_auto_compact_limit = p_info
                .and_then(|p| p.client_overrides.as_ref())
                .and_then(|co| co.get("codex"))
                .and_then(|c| c.get("auto_compact_token_limit"))
                .and_then(Value::as_u64)
                .filter(|&n| n >= 1_000);
            let codex_eff_pct = p_info
                .and_then(|p| p.client_overrides.as_ref())
                .and_then(|co| co.get("codex"))
                .and_then(|c| c.get("effective_window_percent"))
                .and_then(Value::as_u64)
                .filter(|&n| (1..=100).contains(&n))
                .unwrap_or(95);
            let (base_ctx, ctx_from_server) = resolve_catalog_context_window_with_upstream(
                &id,
                pricing,
                upstream_ctx_by_id.get(&id.to_ascii_lowercase()).copied(),
            );
            let base_effective_ctx = codex_override_ctx.unwrap_or(base_ctx);
            let user_max_context_window = preference(&id);
            let ctx_window = apply_user_max_context_window(
                &id,
                base_effective_ctx,
                p_info.and_then(|p| p.max_context_window),
                user_max_context_window,
            );
            let ctx_from_server =
                ctx_from_server || codex_override_ctx.is_some() || user_max_context_window.is_some();
            let codex_input_modalities: Value = match p_info.map(|p| p.input_modalities.as_slice()) {
                Some(mods) if !mods.is_empty() => {
                    json!(codex_input_modalities_whitelist(mods))
                }
                _ => json!(["text", "image"]),
            };
            let description = format_model_picker_description_with_context(
                &id,
                pricing.descriptions.get(&id).map(String::as_str),
                p_info,
                Some(ctx_window),
                ctx_from_server,
            );

            let mut obj = Map::new();
            obj.insert("slug".to_string(), Value::String(id.clone()));
            obj.insert(
                "display_name".to_string(),
                Value::String(pretty_model_display_name(&id)),
            );
            obj.insert("description".to_string(), Value::String(description));
            obj.insert(
                "default_reasoning_level".to_string(),
                Value::String(default_lvl.to_string()),
            );
            obj.insert(
                "supported_reasoning_levels".to_string(),
                Value::Array(supported_reasoning_levels),
            );
            obj.insert(
                "shell_type".to_string(),
                Value::String("unified_exec".to_string()),
            );
            obj.insert(
                "visibility".to_string(),
                Value::String(visibility.to_string()),
            );
            obj.insert("supported_in_api".to_string(), Value::Bool(true));
            obj.insert("priority".to_string(), json!(priority));
            obj.insert("prefer_websockets".to_string(), Value::Bool(false));
            obj.insert(
                "base_instructions".to_string(),
                Value::String(DEFAULT_CODEX_BASE_INSTRUCTIONS.to_string()),
            );
            obj.insert(
                "input_modalities".to_string(),
                codex_input_modalities,
            );
            obj.insert(
                "truncation_policy".to_string(),
                json!({"mode": "tokens", "limit": 10000}),
            );
            obj.insert(
                "apply_patch_tool_type".to_string(),
                Value::String("freeform".to_string()),
            );
            obj.insert(
                "web_search_tool_type".to_string(),
                Value::String("text_and_image".to_string()),
            );
            obj.insert("context_window".to_string(), json!(ctx_window));
            // Server-controlled auto-compaction cap: Codex's catalog schema
            // (verified against codex-cli 0.159.2's `ModelInfo` deserializer)
            // supports a per-row `auto_compact_token_limit`. We never hardcode
            // one — the cap ships only when the server prices it in via
            // `client_overrides.codex.auto_compact_token_limit`, so the service
            // can tune or drop it per model without a client release. The cap
            // is clamped to the row's context window so a misconfigured value
            // cannot lie outside the model's declared window.
            if let Some(limit) = codex_auto_compact_limit {
                let clamped = limit.min(ctx_window);
                obj.insert("auto_compact_token_limit".to_string(), json!(clamped));
            }
            obj.insert(
                "effective_context_window_percent".to_string(),
                json!(codex_eff_pct),
            );
            obj.insert("support_verbosity".to_string(), Value::Bool(true));
            obj.insert("default_verbosity".to_string(), Value::String("low".to_string()));
            obj.insert(
                "default_reasoning_summary".to_string(),
                Value::String("none".to_string()),
            );
            obj.insert("supports_parallel_tool_calls".to_string(), Value::Bool(true));
            if is_codex_astra_persistent_model(&id) {
                obj.insert(
                    "supports_reasoning_effort_updates".to_string(),
                    Value::Bool(true),
                );
                obj.insert(
                    "experimental_supported_tools".to_string(),
                    json!(CODEX_ASTRA_PERSISTENT_TOOLS),
                );
            } else {
                obj.insert("experimental_supported_tools".to_string(), json!([]));
            }
            if let Some(mm) = codex_model_messages_for_row(&id, valid_mm) {
                obj.insert("model_messages".to_string(), mm);
            }
            Value::Object(obj)
        })
        .collect();

    json!({ "models": models })
}

pub fn filter_codex_models_catalog(full_catalog: &Value, filter: &ClientModelFilter) -> Value {
    let raw_models = full_catalog
        .get("models")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut selectable = Vec::new();
    let mut hidden = Vec::new();
    for item in raw_models {
        let vis = item
            .get("visibility")
            .and_then(Value::as_str)
            .unwrap_or("list");
        if vis == "hide" {
            hidden.push(item);
        } else {
            selectable.push(item);
        }
    }

    let allowed = normalized_filter_set(AppId::Codex, filter);
    let catalog_ids: Vec<String> = selectable
        .iter()
        .filter_map(|item| {
            item.get("slug")
                .and_then(Value::as_str)
                .map(|slug| slug.trim().to_string())
        })
        .filter(|slug| !slug.is_empty())
        .collect();
    let latest_series = latest_codex_series_ids(catalog_ids.iter().map(String::as_str));
    let latest_keys: HashSet<String> = latest_series
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();
    let mut kept_selectable: Vec<Value> = match allowed {
        None => selectable,
        Some(ref set) => {
            let matched: Vec<Value> = selectable
                .iter()
                .filter(|item| {
                    item.get("slug")
                        .and_then(Value::as_str)
                        .map(|slug| set.contains(&slug.trim().to_ascii_lowercase()))
                        .unwrap_or(false)
                })
                .cloned()
                .collect();
            if matched.is_empty() && !selectable.is_empty() {
                selectable.into_iter().take(3).collect()
            } else {
                let matched_keys: HashSet<String> = matched
                    .iter()
                    .filter_map(|row| {
                        row.get("slug")
                            .and_then(Value::as_str)
                            .map(|slug| slug.trim().to_ascii_lowercase())
                    })
                    .collect();
                let mut folded = Vec::new();
                for item in selectable {
                    let slug = item
                        .get("slug")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    let kept = matched_keys.contains(&slug);
                    // Older generations of a series that already has a newer
                    // default stay in the catalog (visibility=hide) so the
                    // desktop picker can unfold them. A selected older model is
                    // not folded — the user's current choice must remain listed.
                    let fold = !kept
                        && !latest_keys.contains(&slug)
                        && parse_codex_series_version(&slug).is_some_and(|parsed| {
                            latest_series.iter().any(|latest| {
                                parse_codex_series_version(latest)
                                    .is_some_and(|winner| winner.series == parsed.series)
                            })
                        });
                    if kept {
                        folded.push(item);
                    } else if fold {
                        let mut obj = item;
                        if let Some(map) = obj.as_object_mut() {
                            map.insert(
                                "visibility".to_string(),
                                Value::String("hide".to_string()),
                            );
                        }
                        hidden.push(obj);
                    }
                }
                folded
            }
        }
    };

    if let Some(prio_map) = custom_filter_priority_map(AppId::Codex, filter) {
        kept_selectable.sort_by_key(|item| {
            item.get("slug")
                .and_then(Value::as_str)
                .map(|slug| catalog_filter_key(AppId::Codex, slug))
                .and_then(|key| prio_map.get(&key).copied())
                .unwrap_or(usize::MAX)
        });
    }

    kept_selectable.extend(hidden);
    json!({ "models": kept_selectable })
}

fn parse_claude_tier_and_version(id: &str) -> (Option<&'static str>, u32, u32) {
    let lower = id.to_ascii_lowercase();
    let no_1m = lower.strip_suffix("[1m]").unwrap_or(&lower);
    let trimmed = strip_dated_snapshot_suffix(no_1m).unwrap_or(no_1m);

    let tier = ["opus", "sonnet", "fable", "haiku", "mythos"]
        .into_iter()
        .find(|t| trimmed.split('-').any(|seg| seg == *t) || trimmed.contains(t));

    let nums: Vec<u32> = trimmed
        .split('-')
        .filter_map(|seg| {
            if !seg.is_empty() && seg.chars().all(|c| c.is_ascii_digit()) {
                seg.parse::<u32>().ok()
            } else {
                None
            }
        })
        .collect();

    let major = nums.first().copied().unwrap_or(0);
    let minor = nums.get(1).copied().unwrap_or(0);
    (tier, major, minor)
}

fn claude_tier_rank(tier: Option<&str>) -> u8 {
    match tier {
        Some("opus") => 0,
        Some("sonnet") => 1,
        Some("fable") => 2,
        Some("haiku") => 3,
        Some("mythos") => 4,
        _ => 5,
    }
}

fn claude_display_name(id: &str, tier: Option<&str>, major: u32, minor: u32) -> String {
    if let Some(t) = tier {
        let tier_title = title_case_token(t);
        if major > 0 && minor > 0 {
            return format!("Claude {tier_title} {major}.{minor}");
        }
        if major > 0 {
            return format!("Claude {tier_title} {major}");
        }
        return format!("Claude {tier_title}");
    }
    id.split('-')
        .map(format_general_token)
        .collect::<Vec<_>>()
        .join(" ")
}

fn claude_max_effort_level(real_id: &str, pricing: &PricingCache) -> &'static str {
    if let Some(levels) = pricing.reasoning_levels.get(real_id) {
        return CLAUDE_EFFORTS.iter().rev().copied()
            .find(|level| levels.iter().any(|item| item == level)).unwrap_or("low");
    }
    let lower = real_id.to_ascii_lowercase();
    if ["claude-", "gpt-6", "gpt-5", "o1", "o3", "o4", "deepseek-v4", "swe-2", "glm-5", "kimi-k3", "grok-4"]
        .iter().any(|prefix| lower.starts_with(prefix))
    {
        "max"
    } else {
        "high"
    }
}

pub const CLAUDE_TAKO_MODEL_WIRE_PREFIX: &str = "claude-tako-";
/// Safe base16 alphabet (`0-9`, `u-z`) used to encode non-Claude model IDs on the Claude Desktop
/// 3p gateway wire (`claude-tako-<encoded>`). Because every blocked vendor pattern in Claude
/// Desktop's `inferenceModels` validator (`Yb`) requires at least one letter in `a-t`, an encoded
/// suffix using only `[0-9uvwxyz]` is mathematically guaranteed to pass validation while remaining
/// compact and losslessly reversible inside the local gateway.
const CLAUDE_WIRE_ALPHABET: &[u8; 16] = b"0123456789uvwxyz";

fn decode_claude_wire_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'u'..=b'z' => Some(10 + (b - b'u')),
        _ => None,
    }
}

/// Maps a real Tako model ID to a Claude Desktop 3p-compatible wire ID.
/// Native `claude-*` models pass through unchanged; non-Claude models (GPT, SWE, DeepSeek,
/// GLM, Kimi, Grok, MiniMax, MiMo, etc.) are encoded as `claude-tako-<safe-base16>` while their
/// real human display name is shown via `labelOverride`.
pub fn encode_claude_wire_model_id(raw_id: &str) -> String {
    let trimmed = raw_id.trim();
    if trimmed.to_ascii_lowercase().starts_with("claude-") {
        return trimmed.to_string();
    }
    let bytes = trimmed.as_bytes();
    let mut out = String::with_capacity(CLAUDE_TAKO_MODEL_WIRE_PREFIX.len() + bytes.len() * 2);
    out.push_str(CLAUDE_TAKO_MODEL_WIRE_PREFIX);
    for &b in bytes {
        out.push(CLAUDE_WIRE_ALPHABET[(b >> 4) as usize] as char);
        out.push(CLAUDE_WIRE_ALPHABET[(b & 0x0f) as usize] as char);
    }
    out
}

/// Decodes a `claude-tako-<safe-base16>` wire model ID back to its real upstream Tako model ID.
/// Returns `None` if `wire_id` is not a Tako-encoded alias.
pub fn decode_claude_wire_model_id(wire_id: &str) -> Option<String> {
    let trimmed = wire_id.trim();
    let lower = trimmed.to_ascii_lowercase();
    let no_1m = lower.strip_suffix("[1m]").unwrap_or(&lower);
    let encoded = no_1m.strip_prefix(CLAUDE_TAKO_MODEL_WIRE_PREFIX)?;
    if encoded.is_empty() || encoded.len() % 2 != 0 {
        return None;
    }
    let enc_bytes = encoded.as_bytes();
    let mut raw = Vec::with_capacity(enc_bytes.len() / 2);
    for pair in enc_bytes.as_chunks::<2>().0 {
        let hi = decode_claude_wire_nibble(pair[0])?;
        let lo = decode_claude_wire_nibble(pair[1])?;
        raw.push((hi << 4) | lo);
    }
    let decoded = String::from_utf8(raw).ok()?;
    let clean = decoded.trim();
    (!clean.is_empty()).then(|| clean.to_string())
}

fn encode_claude_models_response_wire_ids(mut catalog: Value) -> Value {
    if let Some(arr) = catalog.get_mut("data").and_then(Value::as_array_mut) {
        for item in arr.iter_mut() {
            if let Some(obj) = item.as_object_mut() {
                obj.remove("context_window_source");
                if let Some(raw_id) = obj.get("id").and_then(Value::as_str).map(str::to_string) {
                    let wire_id = encode_claude_wire_model_id(&raw_id);
                    if wire_id != raw_id {
                        obj.insert("id".to_string(), Value::String(wire_id));
                        obj.insert(
                            "behaves_as".to_string(),
                            Value::String("claude-sonnet-5-5".to_string()),
                        );
                    }
                }
            }
        }
    }
    let first_id = catalog
        .get("data")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|v| v.get("id"))
        .and_then(Value::as_str)
        .map(|s| Value::String(s.to_string()))
        .unwrap_or(Value::Null);
    let last_id = catalog
        .get("data")
        .and_then(Value::as_array)
        .and_then(|arr| arr.last())
        .and_then(|v| v.get("id"))
        .and_then(Value::as_str)
        .map(|s| Value::String(s.to_string()))
        .unwrap_or(Value::Null);
    if let Some(obj) = catalog.as_object_mut() {
        obj.insert("first_id".to_string(), first_id);
        obj.insert("last_id".to_string(), last_id);
    }
    catalog
}

const PLAZA_INTERNAL_USD_PER_CNY: f64 = 3.0;

fn format_model_price_tier_tag(price: &ModelPricingInfo) -> Option<&'static str> {
    if let (Some(inp), Some(out)) = (price.input_usd_per_m, price.output_usd_per_m) {
        if inp.is_finite() && out.is_finite() && inp > 0.0 && out > 0.0 {
            let inp_cny = inp / PLAZA_INTERNAL_USD_PER_CNY;
            let out_cny = out / PLAZA_INTERNAL_USD_PER_CNY;
            let ref_cny = out_cny.max(inp_cny * 2.5);
            return Some(if ref_cny <= 2.0 {
                "便宜"
            } else if ref_cny <= 8.0 {
                "适中"
            } else {
                "贵"
            });
        }
    }
    if price.quota_type == 1 {
        if let Some(req_usd) = price.request_usd.filter(|v| v.is_finite() && *v > 0.0) {
            let req_cny = req_usd / PLAZA_INTERNAL_USD_PER_CNY;
            return Some(if req_cny <= 0.05 {
                "便宜"
            } else if req_cny <= 0.30 {
                "适中"
            } else {
                "贵"
            });
        }
    }
    if let Some(avg_usd) = price
        .realized_usd_per_m
        .or(price.standard_load_usd_per_m)
        .filter(|v| v.is_finite() && *v > 0.0)
    {
        let avg_cny = avg_usd / PLAZA_INTERNAL_USD_PER_CNY;
        return Some(if avg_cny <= 0.15 {
            "便宜"
        } else if avg_cny <= 0.60 {
            "适中"
        } else {
            "贵"
        });
    }
    if price.is_free {
        return Some("免费");
    }
    None
}

fn format_model_picker_description_with_context(
    id: &str,
    raw_desc: Option<&str>,
    price: Option<&ModelPricingInfo>,
    ctx: Option<u64>,
    ctx_from_server: bool,
) -> String {
    let base = apply_context_window_prefix(
        concise_model_description(id, raw_desc),
        ctx,
        ctx_from_server,
    );
    let Some(tag) = price.and_then(format_model_price_tier_tag) else {
        return base;
    };
    if tag == "免费" && base.contains("免费") {
        return base;
    }
    // Claude Desktop truncates gateway model descriptions at 100 chars.
    format!("{base} · {tag}").chars().take(98).collect()
}

#[cfg(test)]
fn format_model_picker_description(
    id: &str,
    raw_desc: Option<&str>,
    price: Option<&ModelPricingInfo>,
) -> String {
    format_model_picker_description_with_context(
        id,
        raw_desc,
        price,
        price.and_then(|p| p.context_window),
        price.is_some_and(|p| p.context_window_from_server),
    )
}

/// Converts upstream `/v1/models` + `/api/pricing` into Claude Desktop's Anthropic `/v1/models` format.
/// Includes both native Claude models (ordered first) and all Anthropic-compatible multi-vendor
/// Tako models (GPT, SWE, DeepSeek, GLM, Kimi, Grok, MiniMax, MiMo, etc.).
pub fn build_claude_models_catalog(upstream_models: &Value, pricing: &PricingCache) -> Value {
    build_claude_models_catalog_with_user_pref(upstream_models, pricing, None)
}

/// Converts upstream `/v1/models` + `/api/pricing` into Claude Desktop's Anthropic `/v1/models`
/// format while applying the user's optional maximum context preference with safe clamping.
pub fn build_claude_models_catalog_with_user_pref(
    upstream_models: &Value,
    pricing: &PricingCache,
    user_max_context_window: Option<u64>,
) -> Value {
    build_claude_catalog_with_preferences(upstream_models, pricing, |_| user_max_context_window)
}

fn build_claude_catalog_with_preferences(
    upstream_models: &Value,
    pricing: &PricingCache,
    preference: impl Fn(&str) -> Option<u64>,
) -> Value {
    let raw_items = upstream_models
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut all_ids = HashSet::new();
    let mut candidate_ids: Vec<String> = Vec::new();
    for item in &raw_items {
        let Some(raw_id) = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let id = raw_id.strip_prefix("models/").unwrap_or(raw_id).trim();
        if id.is_empty() {
            continue;
        }
        let eps = extract_endpoint_types(item);
        if is_model_compatible_with_app(AppId::Claude, id, &eps, pricing)
            && all_ids.insert(id.to_string())
        {
            candidate_ids.push(id.to_string());
        }
    }

    struct ClaudeCatalogItem {
        id: String,
        is_native_claude: bool,
        tier: Option<&'static str>,
        major: u32,
        minor: u32,
        codex_sort: (i64, u8, Reverse<u32>, Reverse<u32>, String),
    }

    let mut parsed: Vec<ClaudeCatalogItem> = candidate_ids
        .into_iter()
        .filter(|id| !is_duplicate_alias(id, &all_ids))
        .map(|id| {
            let is_native_claude = id.to_ascii_lowercase().starts_with("claude-");
            let (tier, major, minor) = if is_native_claude {
                parse_claude_tier_and_version(&id)
            } else {
                (None, 0, 0)
            };
            let codex_sort = codex_model_sort_key(&id);
            ClaudeCatalogItem {
                id,
                is_native_claude,
                tier,
                major,
                minor,
                codex_sort,
            }
        })
        .collect();

    parsed.sort_by(|a, b| {
        b.is_native_claude
            .cmp(&a.is_native_claude)
            .then_with(|| {
                if a.is_native_claude {
                    claude_tier_rank(a.tier)
                        .cmp(&claude_tier_rank(b.tier))
                        .then_with(|| Reverse(a.major).cmp(&Reverse(b.major)))
                        .then_with(|| Reverse(a.minor).cmp(&Reverse(b.minor)))
                        .then_with(|| a.id.cmp(&b.id))
                } else {
                    a.codex_sort.cmp(&b.codex_sort)
                }
            })
    });

    let upstream_ctx_by_id = collect_upstream_context_windows(upstream_models);
    let mut seen_tiers: HashSet<&'static str> = HashSet::new();
    let data: Vec<Value> = parsed
        .into_iter()
        .map(|item| {
            let is_family_default = if item.is_native_claude {
                item.tier.map(|t| seen_tiers.insert(t)).unwrap_or(false)
            } else {
                false
            };
            let (base_max_in, base_from_server) =
                resolve_catalog_context_window_with_upstream(
                    &item.id,
                    pricing,
                    upstream_ctx_by_id
                        .get(&item.id.to_ascii_lowercase())
                        .copied(),
                );
            let price_info = pricing.prices.get(&item.id.to_ascii_lowercase());
            let claude_override_ctx = price_info
                .and_then(|p| p.client_overrides.as_ref())
                .and_then(|co| co.get("claude"))
                .and_then(|c| c.get("effective_context_window"))
                .and_then(Value::as_u64)
                .filter(|&n| n >= 1_000);
            let base_max_with_override = claude_override_ctx.unwrap_or(base_max_in);
            let user_max_context_window = preference(&item.id);
            let max_input_tokens = apply_user_max_context_window(
                &item.id,
                base_max_with_override,
                price_info.and_then(|p| p.max_context_window),
                user_max_context_window,
            );
            let context_window_from_server =
                base_from_server || claude_override_ctx.is_some() || user_max_context_window.is_some();
            let display_name = pretty_model_display_name(&item.id);
            let description = format_model_picker_description_with_context(
                &item.id,
                pricing.descriptions.get(&item.id).map(String::as_str),
                price_info,
                Some(max_input_tokens),
                context_window_from_server,
            );

            let mut obj = Map::new();
            obj.insert("id".to_string(), Value::String(item.id.clone()));
            obj.insert("type".to_string(), Value::String("model".to_string()));
            obj.insert("display_name".to_string(), Value::String(display_name));
            obj.insert(
                "created_at".to_string(),
                Value::String("2026-01-01T00:00:00Z".to_string()),
            );
            if item.is_native_claude {
                let tier_for_gateway = item.tier.unwrap_or("sonnet");
                obj.insert(
                    "anthropic_family_tier".to_string(),
                    Value::String(tier_for_gateway.to_string()),
                );
                if is_family_default {
                    obj.insert("is_family_default".to_string(), Value::Bool(true));
                }
            }
            // Always set supports_1m = false so Claude Desktop does not duplicate every 1M model row.
            obj.insert("supports_1m".to_string(), Value::Bool(false));
            obj.insert("max_input_tokens".to_string(), json!(max_input_tokens));
            if user_max_context_window.is_none() {
                if let Some(max_ctx) = price_info.and_then(|p| p.max_context_window) {
                    obj.insert("max_context_window".to_string(), json!(max_ctx));
                }
            }
            if let Some(max_out) = price_info.and_then(|p| p.max_output_tokens) {
                obj.insert("max_tokens".to_string(), json!(max_out));
            }
            if context_window_from_server {
                obj.insert(
                    "context_window_source".to_string(),
                    Value::String("server".to_string()),
                );
            }
            obj.insert("description".to_string(), Value::String(description));
            obj.insert(
                "max_effort_level".to_string(),
                Value::String(claude_max_effort_level(&item.id, pricing).to_string()),
            );
            Value::Object(obj)
        })
        .collect();

    let first_id = data
        .first()
        .and_then(|v| v.get("id"))
        .and_then(Value::as_str)
        .map(|s| Value::String(s.to_string()))
        .unwrap_or(Value::Null);
    let last_id = data
        .last()
        .and_then(|v| v.get("id"))
        .and_then(Value::as_str)
        .map(|s| Value::String(s.to_string()))
        .unwrap_or(Value::Null);

    json!({
        "data": data,
        "has_more": false,
        "first_id": first_id,
        "last_id": last_id,
    })
}

/// Claude Desktop takes a gateway model's effort levels and limits from `inferenceModels`
/// in the 3p profile; the fields it discovers over `/v1/models` are ignored for that.
pub fn build_claude_inference_models(catalog: &Value, filter: &ClientModelFilter) -> Value {
    build_claude_inference_models_with_subagent(
        catalog,
        filter,
        &crate::adapters::claude::ClaudeLocalSubagentConfig::default(),
    )
}

fn build_single_claude_inference_entry(raw_name: &str, catalog_item: Option<&Value>) -> Map<String, Value> {
    let wire_name = encode_claude_wire_model_id(raw_name);
    let is_wire_alias = wire_name != raw_name;
    let mut entry = Map::new();
    entry.insert("name".to_string(), Value::String(wire_name));
    let label = catalog_item
        .and_then(|m| m.get("display_name"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| pretty_model_display_name(raw_name));
    entry.insert("labelOverride".to_string(), Value::String(label));
    if is_wire_alias {
        // Tell Claude Desktop / Claude Code CLI to treat multi-vendor Tako models with
        // full modern Claude agent capabilities (tool calling, effort selector, caching).
        entry.insert(
            "behavesAs".to_string(),
            Value::String("claude-sonnet-5-5".to_string()),
        );
    } else {
        let tier = catalog_item
            .and_then(|m| m.get("anthropic_family_tier"))
            .and_then(Value::as_str)
            .or_else(|| parse_claude_tier_and_version(raw_name).0);
        if let Some(tier) = tier {
            entry.insert(
                "anthropicFamilyTier".to_string(),
                Value::String(tier.to_string()),
            );
        }
        if catalog_item
            .and_then(|m| m.get("is_family_default"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            entry.insert("isFamilyDefault".to_string(), Value::Bool(true));
        }
    }
    let max_effort = catalog_item
        .and_then(|item| item.get("max_effort_level"))
        .and_then(Value::as_str)
        .filter(|level| CLAUDE_EFFORTS.contains(level))
        .unwrap_or_else(|| claude_max_effort_level(raw_name, &PricingCache::default()));
    entry.insert("maxEffort".to_string(), Value::String(max_effort.to_string()));
    entry
}

/// Builds Claude Desktop 3p `inferenceModels`, ensuring user-configured local subagent /
/// tier models (e.g. `CLAUDE_CODE_SUBAGENT_MODEL="deepseek-v4.1-flash"` or
/// `ANTHROPIC_DEFAULT_HAIKU_MODEL="..."` in `~/.claude/settings.json`) are always present
/// in the exact-match `availableModels` list and wired into the appropriate `anthropicFamilyTier`.
pub fn build_claude_inference_models_with_subagent(
    catalog: &Value,
    filter: &ClientModelFilter,
    local_subagent: &crate::adapters::claude::ClaudeLocalSubagentConfig,
) -> Value {
    build_claude_inference_models_with_options(catalog, filter, local_subagent, false)
}

pub fn build_claude_inference_models_with_options(
    catalog: &Value,
    filter: &ClientModelFilter,
    local_subagent: &crate::adapters::claude::ClaudeLocalSubagentConfig,
    ensure_haiku_tier: bool,
) -> Value {
    let required_ids = local_subagent.referenced_model_ids();
    let filtered = filter_claude_models_catalog_with_options(
        catalog,
        filter,
        &required_ids,
        ensure_haiku_tier,
    );
    let mut entries: Vec<Map<String, Value>> = filtered
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|m| {
            let raw_name = m.get("id").and_then(Value::as_str)?.to_string();
            Some(build_single_claude_inference_entry(&raw_name, Some(&m)))
        })
        .collect();

    // Synthesize entries for referenced subagent/tier models absent from a stale or offline catalog
    // cache so Claude Desktop 3p's `availableModelsMatch: "exact"` never drops them.
    for raw_id in &required_ids {
        let wire_name = encode_claude_wire_model_id(raw_id);
        let already_present = entries.iter().any(|e| {
            e.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| n.eq_ignore_ascii_case(&wire_name))
        });
        if !already_present {
            let mut entry = build_single_claude_inference_entry(raw_id, None);
            if let Some(tier) = entry
                .get("anthropicFamilyTier")
                .and_then(Value::as_str)
                .map(str::to_string)
            {
                let has_tier_default = entries.iter().any(|e| {
                    e.get("anthropicFamilyTier").and_then(Value::as_str) == Some(tier.as_str())
                        && e.get("isFamilyDefault").and_then(Value::as_bool) == Some(true)
                });
                if !has_tier_default {
                    entry.insert("isFamilyDefault".to_string(), Value::Bool(true));
                }
            }
            entries.push(entry);
        }
    }

    // Honor explicit `ANTHROPIC_DEFAULT_{OPUS,SONNET,HAIKU,FABLE}_MODEL` (and
    // `ANTHROPIC_SMALL_FAST_MODEL` as haiku fallback) by wiring `anthropicFamilyTier` +
    // `isFamilyDefault` onto the matching entry. Never steal a native Claude model's own
    // different family tier (e.g. don't re-tag `claude-opus-5-5` as `haiku`).
    for (tier, raw_model) in &local_subagent.tier_models {
        let Some(canonical) = crate::adapters::claude::canonicalize_claude_local_model_id(raw_model) else {
            continue;
        };
        let target_wire = encode_claude_wire_model_id(&canonical);
        let Some(target_idx) = entries.iter().position(|e| {
            e.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| n.eq_ignore_ascii_case(&target_wire))
        }) else {
            continue;
        };
        let existing_tier = entries[target_idx]
            .get("anthropicFamilyTier")
            .and_then(Value::as_str);
        if existing_tier.is_some_and(|t| t != tier.as_str()) {
            continue;
        }
        for (idx, entry) in entries.iter_mut().enumerate() {
            if idx != target_idx
                && entry.get("anthropicFamilyTier").and_then(Value::as_str) == Some(tier.as_str())
            {
                entry.remove("isFamilyDefault");
            }
        }
        entries[target_idx].insert(
            "anthropicFamilyTier".to_string(),
            Value::String(tier.clone()),
        );
        entries[target_idx].insert("isFamilyDefault".to_string(), Value::Bool(true));
    }

    Value::Array(entries.into_iter().map(Value::Object).collect())
}

fn claude_catalog_cache_path(paths: &AppPaths) -> std::path::PathBuf {
    paths.switch_dir().join("claude-catalog.json")
}

async fn fetch_v1_catalog_and_pricing_for_refresh(
    paths: &AppPaths,
    base_url: &str,
    bypass_proxy: bool,
    api_key: &str,
) -> Result<(Value, PricingCache), String> {
    let cache = shared_catalog_cache();
    match cache
        .get_or_fetch_unified_catalog(Some(paths), base_url, bypass_proxy, Some(api_key), false)
        .await
    {
        UnifiedCatalogOutcome::Hit(snap) => {
            let synth = synthesize_v1_models_from_unified_catalog(&snap.raw_body);
            return Ok((synth, snap.parsed));
        }
        UnifiedCatalogOutcome::Unauthorized(err) => return Err(err),
        UnifiedCatalogOutcome::Unavailable => {}
    }
    let (models_res, pricing_res) = tokio::join!(
        cache.get_or_fetch_models_list(false, base_url, bypass_proxy, api_key, false),
        cache.get_or_fetch_pricing(base_url, bypass_proxy, false, true)
    );
    Ok((
        models_res?,
        pricing_res.map(|s| s.parsed).unwrap_or_default(),
    ))
}

/// Refreshes the cached Claude catalog so the adapter can write `inferenceModels`
/// without doing network I/O itself.
pub async fn refresh_claude_catalog_cache(paths: &AppPaths) -> Result<(), String> {
    let refresh = crate::catalog_sync::Refresh::begin(paths, AppId::Claude, AppMode::Tako)?;
    let state = &refresh.state;
    let base_url = state.normalized_base_url();
    let api_key = read_main_api_key(paths)
        .ok_or_else(|| "未登录 Tako 账号或缺少 API Key".to_string())?;
    let bypass_proxy = network::resolve_bypass_for_state(paths, state).await;
    let (json_body, pricing) = fetch_v1_catalog_and_pricing_for_refresh(
        paths,
        &base_url,
        bypass_proxy,
        &api_key,
    )
    .await?;

    let full = build_claude_models_catalog(&json_body, &pricing);
    // Persist the full Claude-compatible catalog (not pre-filtered) so offline model-filter
    // changes, Haiku tier upgrades, and local subagent model pins always resolve against
    // authoritative catalog metadata without waiting for another network refresh.
    let bytes = serde_json::to_vec(&full).map_err(|e| e.to_string())?;
    refresh.commit(|| {
        write_atomic(&claude_catalog_cache_path(paths), &bytes, false)?;
        get_adapter(AppId::Claude).apply_mode(paths, AppMode::Tako)
    })
}

pub fn load_claude_inference_models(
    paths: &AppPaths,
    filter: &ClientModelFilter,
) -> Option<Value> {
    let local_subagent = crate::adapters::claude::ClaudeAdapter::read_claude_local_subagent_config(paths);
    load_claude_inference_models_with_subagent(paths, filter, &local_subagent)
}

fn merge_missing_catalog_items(base: &mut Value, extra: &Value) {
    let Some(extra_items) = extra.get("data").and_then(Value::as_array) else {
        return;
    };
    let Some(base_items) = base.get_mut("data").and_then(Value::as_array_mut) else {
        return;
    };
    let mut existing: HashSet<String> = base_items
        .iter()
        .filter_map(|m| m.get("id").and_then(Value::as_str).map(|s| s.to_ascii_lowercase()))
        .collect();
    for item in extra_items {
        if let Some(id) = item.get("id").and_then(Value::as_str) {
            if existing.insert(id.to_ascii_lowercase()) {
                base_items.push(item.clone());
            }
        }
    }
}

pub fn load_claude_inference_models_with_subagent(
    paths: &AppPaths,
    filter: &ClientModelFilter,
    local_subagent: &crate::adapters::claude::ClaudeLocalSubagentConfig,
) -> Option<Value> {
    let bytes = fs::read(claude_catalog_cache_path(paths)).ok()?;
    let mut catalog: Value = serde_json::from_slice(&bytes).ok()?;
    catalog.get("data").and_then(Value::as_array)?;

    // Legacy v2.4.24 caches stored a pre-filtered subset (missing `claude-haiku-*` and
    // non-recommended subagent models). Backfill missing entries from the persisted unified
    // catalog when present so upgrades take effect immediately without waiting for network I/O.
    let switch_state = read_switch_state(paths);
    let cred_tag = read_main_api_key(paths).map(|k| credential_fingerprint(&k));
    if let Some(persisted_body) = read_any_persisted_catalog_body(
        paths,
        &switch_state.normalized_base_url(),
        cred_tag.as_deref(),
    ) {
        let pricing = parse_pricing_metadata(&persisted_body);
        let synth = synthesize_v1_models_from_unified_catalog(&persisted_body);
        let full_persisted = build_claude_models_catalog(&synth, &pricing);
        merge_missing_catalog_items(&mut catalog, &full_persisted);
    }

    let ensure_haiku_tier = switch_state.ui_mode == crate::config::UiMode::Simple
        || switch_state.model_filters.claude.mode != ModelFilterMode::Custom;
    Some(build_claude_inference_models_with_options(
        &catalog,
        filter,
        local_subagent,
        ensure_haiku_tier,
    ))
}

/// Known non-Claude Tako models whose context window is strictly below the 1M ceiling
/// inherited from `behavesAs: "claude-sonnet-5-5"`. Kept as a built-in fallback so
/// `~/.claude/settings.json`'s `modelSettings.<wire_id>.autoCompactWindow` is always
/// accurate even before `claude-catalog.json` is fetched from the gateway.
const KNOWN_NON_1M_TAKO_CLAUDE_MODELS: &[&str] = &[
    "swe-2-1",
    "swe-2",
    "swe-2-flash",
    "grok-4.7",
    "grok-4.6",
    "grok-4.5",
    "minimax-m3",
    "gpt-6.1-sol",
    "gpt-6.1-terra",
    "gpt-6-sol",
    "gpt-6-astra",
    "gpt-6-luna",
    "gpt-5.6-sol",
    "gpt-5.6-terra",
    "gpt-5.6-luna",
    "gpt-5.6",
    "gpt-5.5",
    "hy3",
    "kimi-k2.7-code",
    "gemma-4-31b-it",
    "gpt-4o-mini",
];

/// Safe key cap for `~/.claude/settings.json`'s `modelSettings` object, staying below
/// Claude Code's 64-key Zod schema limit.
pub(crate) const CLAUDE_MODEL_SETTINGS_KEY_CAP: usize = 60;

/// Returns `(wire_model_id, context_window)` pairs for Claude Desktop / Claude Code models whose
/// effective context window is between 100K (Claude Code's minimum `autoCompactWindow`) and
/// strictly below 1M (the ceiling native Claude 5.5 models and `behavesAs: "claude-sonnet-5-5"`
/// inherit by default).
///
/// - Non-Claude Tako wire models (`claude-tako-*`) use authoritative server catalog data first and
///   fall back to local curated rules.
/// - Native `claude-*` models (e.g. `claude-opus-5-5`, `claude-sonnet-5`) are included **only**
///   when backed by an authoritative server context window (`context_window_from_server`), so
///   server hot-reloads (e.g. 400K default cap or restoring back to 1M) propagate cleanly without
///   inventing offline caps.
///
/// Active models from `claude-catalog.json` come first so they always take priority under the cap.
pub fn load_claude_model_context_windows(
    paths: &AppPaths,
    filter: &ClientModelFilter,
) -> Vec<(String, u64)> {
    const CLAUDE_CODE_MIN_AUTO_COMPACT_WINDOW: u64 = 100_000;
    const CLAUDE_SONNET_5_5_WINDOW: u64 = 1_000_000;

    let switch_state = read_switch_state(paths);
    let persisted_pricing = read_any_persisted_catalog_body(
        paths,
        &switch_state.normalized_base_url(),
        read_main_api_key(paths)
            .as_deref()
            .map(credential_fingerprint)
            .as_deref(),
    )
    .map(|body| parse_pricing_metadata(&body));

    let mut out: Vec<(String, u64)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut server_authoritative: HashSet<String> = HashSet::new();

    let mut push_model = |raw_id: &str,
                          catalog_window: Option<u64>,
                          cached_max_window: Option<u64>,
                          allow_native_claude: bool| {
        let wire_id = encode_claude_wire_model_id(raw_id);
        let user_pref = switch_state.context_preference(raw_id);
        let is_native_claude = wire_id.eq_ignore_ascii_case(raw_id.trim());
        if is_native_claude && !allow_native_claude && user_pref.is_none() {
            // Without an authoritative server window or explicit user preference,
            // let Claude Code use its built-in native limit.
            return;
        }
        let lower = raw_id.trim().to_ascii_lowercase();
        let base_ctx = catalog_window.unwrap_or_else(|| model_context_window(raw_id));
        let physical_max = persisted_pricing
            .as_ref()
            .and_then(|pricing| pricing.prices.get(&lower))
            .and_then(|info| info.max_context_window)
            .into_iter()
            .chain(cached_max_window)
            .min();
        let mut ctx = apply_user_max_context_window(raw_id, base_ctx, physical_max, user_pref);
        if user_pref.is_some() && physical_max.unwrap_or(base_ctx) >= CLAUDE_CODE_MIN_AUTO_COMPACT_WINDOW {
            ctx = ctx.max(CLAUDE_CODE_MIN_AUTO_COMPACT_WINDOW);
        }
        if (CLAUDE_CODE_MIN_AUTO_COMPACT_WINDOW..CLAUDE_SONNET_5_5_WINDOW).contains(&ctx)
            && seen.insert(wire_id.to_ascii_lowercase())
        {
            out.push((wire_id, ctx));
        }
    };

    if let Ok(bytes) = fs::read(claude_catalog_cache_path(paths)) {
        if let Ok(catalog) = serde_json::from_slice::<Value>(&bytes) {
            let filtered = filter_claude_models_catalog(&catalog, filter);
            for bucket in [filtered.get("data"), catalog.get("data")] {
                if let Some(arr) = bucket.and_then(Value::as_array) {
                    for m in arr {
                        if let Some(raw_id) = m.get("id").and_then(Value::as_str) {
                            let cached = m.get("max_input_tokens").and_then(Value::as_u64);
                            let cached_max = m
                                .get("max_context_window")
                                .and_then(Value::as_u64)
                                .filter(|&n| n >= 1_000);
                            let from_server = m
                                .get("context_window_source")
                                .and_then(Value::as_str)
                                == Some("server");
                            if from_server {
                                if let Some(server_ctx) = cached {
                                    let wire_id = encode_claude_wire_model_id(raw_id);
                                    server_authoritative.insert(wire_id.to_ascii_lowercase());
                                    push_model(raw_id, Some(server_ctx), cached_max, true);
                                    continue;
                                }
                            }
                            // Legacy/offline cache fallback: prefer built-in rule when
                            // server did not provide an authoritative context window.
                            let authoritative = model_context_window(raw_id);
                            let ctx = if authoritative != CLAUDE_SONNET_5_5_WINDOW {
                                Some(authoritative)
                            } else {
                                cached
                            };
                            push_model(raw_id, ctx, cached_max, false);
                        }
                    }
                }
            }
        }
    }

    if let Some(ref parsed) = persisted_pricing {
        let mut persisted_entries: Vec<(&str, &ModelPricingInfo)> = parsed
            .prices
            .iter()
            .map(|(k, v)| (k.as_str(), v))
            .collect();
        // Prioritize native `claude-*` models and keep deterministic ordering under the key cap.
        persisted_entries.sort_by(|(a, _), (b, _)| {
            let a_native = a.starts_with("claude-");
            let b_native = b.starts_with("claude-");
            b_native.cmp(&a_native).then_with(|| a.cmp(b))
        });
        for (lower_id, info) in persisted_entries {
            if let Some(pcap) = info.primary_capability.as_deref() {
                if !matches!(pcap, "chat" | "router") {
                    continue;
                }
            }
            if !info.context_window_from_server {
                continue;
            }
            let override_ctx = info
                .client_overrides
                .as_ref()
                .and_then(|co| co.get("claude"))
                .and_then(|c| c.get("effective_context_window"))
                .and_then(Value::as_u64)
                .filter(|&n| n >= 1_000);
            if let Some(srv_ctx) = override_ctx
                .or(info.effective_context_window)
                .or(info.context_window)
            {
                let wire_id = encode_claude_wire_model_id(lower_id);
                let wire_key = wire_id.to_ascii_lowercase();
                if server_authoritative.contains(&wire_key) {
                    continue;
                }
                server_authoritative.insert(wire_key);
                push_model(lower_id, Some(srv_ctx), info.max_context_window, true);
            }
        }
    }

    for &raw_id in KNOWN_NON_1M_TAKO_CLAUDE_MODELS {
        let wire_id = encode_claude_wire_model_id(raw_id);
        if server_authoritative.contains(&wire_id.to_ascii_lowercase()) {
            continue;
        }
        push_model(raw_id, Some(model_context_window(raw_id)), None, false);
    }

    if !switch_state.model_overrides.is_empty() || !switch_state.series_overrides.is_empty() {
        out.sort_by_key(|(wire, _)| {
            let id = decode_claude_wire_model_id(wire).unwrap_or_else(|| wire.clone());
            let key = id.to_ascii_lowercase();
            (
                !switch_state.model_overrides.contains_key(&key),
                !switch_state.series_overrides.contains_key(crate::context_limits::series(&key)),
            )
        });
    }
    out
}

fn workbuddy_catalog_cache_path(paths: &AppPaths) -> std::path::PathBuf {
    paths.switch_dir().join("workbuddy-catalog.json")
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedWorkBuddyModel {
    id: String,
    display_name: String,
    context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_context_window: Option<u64>,
    supports_images: bool,
    supports_reasoning: bool,
    effort_levels: Vec<String>,
    #[serde(default)]
    default_reasoning_level: Option<String>,
}

fn is_workbuddy_chat_capable(opt: &ClientModelOption) -> bool {
    if let Some(ref pcap) = opt.primary_capability {
        return matches!(pcap.as_str(), "chat" | "router");
    }
    let lower = opt.id.to_ascii_lowercase();
    if lower.contains("embedding")
        || lower.starts_with("text-embedding")
        || lower.starts_with("tts-")
        || lower.starts_with("whisper")
        || lower.contains("-image")
        || lower.contains("sora")
        || lower.contains("veo")
        || lower.contains("kling")
        || lower.contains("vidu")
        || lower.contains("seedance")
        || lower.contains("seedream")
        || lower.contains("mj-")
        || lower.contains("midjourney")
    {
        return false;
    }
    if opt.capabilities.is_empty() {
        return true;
    }
    opt.capabilities
        .iter()
        .any(|c| matches!(c.as_str(), "chat" | "code" | "reason"))
}

fn workbuddy_reasoning_for_model(
    id: &str,
    pricing: &PricingCache,
    capabilities: &[String],
) -> (bool, Vec<String>) {
    if let Some(levels) = pricing.reasoning_levels.get(id).or_else(|| {
        pricing.reasoning_levels.iter().find(|(key, _)| key.eq_ignore_ascii_case(id)).map(|(_, levels)| levels)
    }) {
        let mut mapped: Vec<String> = levels.iter().map(|level| {
            if level == "none" { "off".to_string() } else { level.clone() }
        }).collect();
        mapped.dedup();
        return (mapped.iter().any(|level| level != "off"), mapped);
    }
    workbuddy_fallback_efforts(id, capabilities)
}

pub(crate) fn workbuddy_fallback_efforts(id: &str, capabilities: &[String]) -> (bool, Vec<String>) {
    let lower = id.trim().to_ascii_lowercase();
    if lower.starts_with("gpt-6") || lower.starts_with("gpt-5") || lower == "swe-2-1" {
        return (
            true,
            vec![
                "low".to_string(),
                "medium".to_string(),
                "high".to_string(),
                "xhigh".to_string(),
                "max".to_string(),
            ],
        );
    }
    if lower == "swe-2" || lower == "swe-2-flash" {
        return (
            true,
            vec![
                "medium".to_string(),
                "high".to_string(),
                "max".to_string(),
            ],
        );
    }
    if let Some((_, levels)) = crate::config::OFFLINE_AGY_GOOGLE_LEVELS.iter().find(|(name, _)| *name == lower) {
        return (true, levels.iter().map(|level| (*level).to_string()).collect());
    }
    if lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
        || lower.starts_with("claude-opus")
        || lower.starts_with("claude-sonnet")
        || lower.starts_with("gemini-4")
        || lower.starts_with("gemini-3")
        || lower.starts_with("deepseek-r")
        || lower.starts_with("deepseek-v4")
        || lower.starts_with("kimi-k3")
        || lower.starts_with("glm-5")
        || lower.starts_with("grok-4")
        || lower.starts_with("minimax-m")
        || lower.starts_with("mimo-v2")
        || lower.starts_with("swe-")
        || lower.starts_with("qwq")
        || lower.contains("thinking")
        || lower.contains("reason")
        || capabilities.iter().any(|c| c == "reason")
    {
        return (
            true,
            vec![
                "low".to_string(),
                "medium".to_string(),
                "high".to_string(),
            ],
        );
    }

    (false, Vec::new())
}

pub fn build_workbuddy_model_options(
    upstream_models: &Value,
    pricing: &PricingCache,
    perf: &HashMap<String, ModelPerfInfo>,
    filter: &ClientModelFilter,
) -> ClientModelsResponse {
    let raw_items = upstream_models
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut all_ids = HashSet::new();
    let mut candidate_ids = Vec::new();
    for item in &raw_items {
        let Some(raw_id) = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let id = raw_id.strip_prefix("models/").unwrap_or(raw_id).trim();
        if id.is_empty() {
            continue;
        }
        let eps = extract_endpoint_types(item);
        if !is_model_compatible_with_app(AppId::WorkBuddy, id, &eps, pricing) {
            continue;
        }
        if all_ids.insert(id.to_string()) {
            candidate_ids.push(id.to_string());
        }
    }

    let mut ids: Vec<String> = candidate_ids
        .into_iter()
        .filter(|id| !is_duplicate_alias(id, &all_ids))
        .collect();
    ids.sort_by_key(|a| codex_model_sort_key(a));

    let allowed = normalized_filter_set(AppId::WorkBuddy, filter);
    let mut models: Vec<ClientModelOption> = ids
        .into_iter()
        .filter_map(|id| {
            let (price_info, perf_info) = resolve_model_metrics(&id, pricing, perf);
            let description = apply_server_context_prefix(
                concise_model_description(
                    &id,
                    pricing.descriptions.get(&id).map(String::as_str),
                ),
                Some(&price_info),
            );
            let display_name = display_base_name(&id, None);
            let (supports_reasoning, effort_levels) =
                workbuddy_reasoning_for_model(&id, pricing, &price_info.capabilities);
            let capabilities = if price_info.capabilities.is_empty() {
                derive_model_capabilities(
                    &id,
                    None,
                    &price_info.tags,
                    &description,
                    supports_reasoning,
                )
            } else {
                price_info.capabilities
            };
            let promo_ends_on = price_info
                .promo_ends_on
                .or_else(|| resolve_promo_ends_on(&id, None));
            let vendor_name = price_info
                .vendor_name
                .or_else(|| infer_vendor_name(&id, None));
            let resolved_ctx = price_info
                .context_window
                .or_else(|| Some(model_context_window(&id)));
            let visible = match &allowed {
                None => true,
                Some(set) => set.contains(&catalog_filter_key(AppId::WorkBuddy, &id)),
            };
            let opt = ClientModelOption {
                antigravity_custom_slots: None,
                family: model_family_label(AppId::WorkBuddy, &id).to_string(),
                reasoning_declared: pricing.reasoning_levels.contains_key(&id),
                default_reasoning_level: price_info.default_reasoning_level.clone(),
                recommended: is_recommended_model_with_presets(
                    AppId::WorkBuddy,
                    &id,
                    pricing.client_presets.as_ref(),
                ),
                id,
                display_name,
                description,
                context_window: resolved_ctx,
                max_context_window: price_info.max_context_window,
                visible,
                effort_levels,
                is_free: price_info.is_free,
                is_dynamic_pricing: price_info.is_dynamic_pricing,
                standard_load_usd_per_m: price_info.standard_load_usd_per_m,
                standard_load_max_usd_per_m: price_info.standard_load_max_usd_per_m,
                realized_usd_per_m: price_info.realized_usd_per_m,
                cache_hit_rate: price_info.cache_hit_rate,
                input_usd_per_m: price_info.input_usd_per_m,
                cache_usd_per_m: price_info.cache_usd_per_m,
                output_usd_per_m: price_info.output_usd_per_m,
                request_usd: price_info.request_usd,
                quota_type: price_info.quota_type,
                model_ratio: price_info.model_ratio,
                official_multiplier: price_info.official_multiplier,
                promo_ends_on,
                capabilities,
                tags: price_info.tags,
                vendor_name,
                channels: price_info.channels,
                avg_tps: perf_info.avg_tps,
                avg_latency_ms: perf_info.avg_latency_ms,
                success_rate: perf_info.success_rate,
                aihot_rank: None,
                aihot_score: None,
                aihot_url: None,
                primary_capability: price_info.primary_capability,
                capability_tags: price_info.capability_tags,
                input_modalities: price_info.input_modalities,
                output_modalities: price_info.output_modalities,
                max_output_tokens: price_info.max_output_tokens,
                media_spec: price_info.media_spec,
            };
            is_workbuddy_chat_capable(&opt).then_some(opt)
        })
        .collect();

    if models.iter().all(|m| !m.visible) && !models.is_empty() {
        for m in models.iter_mut().take(6) {
            m.visible = true;
        }
    }
    if let Some(prio_map) = custom_filter_priority_map(AppId::WorkBuddy, filter) {
        models.sort_by_key(|m| {
            prio_map
                .get(&catalog_filter_key(AppId::WorkBuddy, &m.id))
                .copied()
                .unwrap_or(usize::MAX)
        });
    }

    let visible_count = models.iter().filter(|m| m.visible).count();
    let total_count = models.len();
    ClientModelsResponse {
        app_id: AppId::WorkBuddy,
        filter: filter.clone(),
        recommended_ids: ClientModelFilter::recommended_ids_with_presets(
            AppId::WorkBuddy,
            pricing.client_presets.as_ref(),
        ),
        visible_count,
        total_count,
        models,
        capability_registry: pricing.capability_defs.clone(),
        capability_tag_registry: pricing.capability_tag_defs.clone(),
        client_presets: pricing.client_presets.clone(),
    }
}

fn write_workbuddy_catalog_cache(paths: &AppPaths, resp: &ClientModelsResponse) -> Result<(), String> {
    let entries: Vec<CachedWorkBuddyModel> = resp
        .models
        .iter()
        .map(|m| CachedWorkBuddyModel {
            id: m.id.clone(),
            display_name: m.display_name.clone(),
            context_window: m.context_window,
            max_context_window: m.max_context_window,
            supports_images: if !m.input_modalities.is_empty() {
                m.input_modalities.iter().any(|im| im == "image")
            } else {
                m.capabilities.iter().any(|c| c == "vision")
            },
            supports_reasoning: m.effort_levels.iter().any(|level| level != "off"),
            effort_levels: m.effort_levels.clone(),
            default_reasoning_level: m.default_reasoning_level.clone(),
        })
        .collect();
    let bytes = serde_json::to_vec(&entries).map_err(|err| err.to_string())?;
    write_atomic(&workbuddy_catalog_cache_path(paths), &bytes, false)
}

/// Refreshes the cached WorkBuddy model catalog so `WorkBuddyAdapter::apply_mode`
/// can write accurate `models.json` capabilities without performing network I/O itself.
pub async fn refresh_workbuddy_catalog_cache(paths: &AppPaths) -> Result<(), String> {
    let refresh = crate::catalog_sync::Refresh::begin(paths, AppId::WorkBuddy, AppMode::Tako)?;
    let state = &refresh.state;
    let base_url = state.normalized_base_url();
    let api_key = read_main_api_key(paths)
        .ok_or_else(|| "未登录 Tako 账号或缺少 API Key".to_string())?;
    let bypass_proxy = network::resolve_bypass_for_state(paths, state).await;
    let (json_body, pricing) = fetch_v1_catalog_and_pricing_for_refresh(
        paths,
        &base_url,
        bypass_proxy,
        &api_key,
    )
    .await?;
    let empty_perf = HashMap::new();
    let wb_roster = simple_mode_roster_for_app(AppId::WorkBuddy, &pricing);
    let wb_filter = state.effective_model_filter_with_catalog(
        AppId::WorkBuddy,
        pricing.client_presets.as_ref(),
        Some(&wb_roster),
    );
    let resp = build_workbuddy_model_options(
        &json_body,
        &pricing,
        &empty_perf,
        &wb_filter,
    );
    refresh.commit(|| {
        write_workbuddy_catalog_cache(paths, &resp)?;
        get_adapter(AppId::WorkBuddy).apply_mode(paths, AppMode::Tako)
    })
}

pub(crate) fn persisted_main_pricing(paths: &AppPaths, state: &crate::config::SwitchState) -> PricingCache {
    read_any_persisted_catalog_body(
        paths, &state.normalized_base_url(), catalog_cred_tag_for_main_key(paths).as_deref(),
    ).map(|body| parse_pricing_metadata(&body)).unwrap_or_default()
}

pub(crate) fn workbuddy_context_window(
    state: &crate::config::SwitchState,
    pricing: &PricingCache,
    id: &str,
    cached_window: Option<u64>,
    cached_max: Option<u64>,
) -> u64 {
    let info = pricing.prices.get(&id.trim().to_ascii_lowercase());
    let server_window = info
        .filter(|entry| entry.context_window_from_server)
        .and_then(|entry| entry.effective_context_window.or(entry.context_window));
    let base = server_window
        .or(cached_window)
        .unwrap_or_else(|| model_context_window(id));
    let physical = info
        .and_then(|entry| entry.max_context_window)
        .or(server_window)
        .or(cached_max)
        .filter(|limit| *limit >= 1_000);
    apply_user_max_context_window(id, base, physical, state.context_preference(id))
}

pub fn load_workbuddy_model_catalog(
    paths: &AppPaths,
    filter: &ClientModelFilter,
) -> Option<Vec<crate::adapters::workbuddy::WorkBuddyModelEntrySpec>> {
    let bytes = fs::read(workbuddy_catalog_cache_path(paths)).ok()?;
    let cached: Vec<CachedWorkBuddyModel> = serde_json::from_slice(&bytes).ok()?;
    if cached.is_empty() {
        return None;
    }
    let state = read_switch_state(paths);
    let cred_tag = catalog_cred_tag_for_main_key(paths);
    let persisted_presets = read_persisted_client_presets(
        paths,
        &state.normalized_base_url(),
        cred_tag.as_deref(),
    );
    let persisted_pricing = persisted_main_pricing(paths, &state);
    let allowed = normalized_filter_set(AppId::WorkBuddy, filter);
    let mut selected: Vec<crate::adapters::workbuddy::WorkBuddyModelEntrySpec> = cached
        .into_iter()
        .filter(|m| match &allowed {
            None => true,
            Some(set) => set.contains(&catalog_filter_key(AppId::WorkBuddy, &m.id)),
        })
        .map(|m| {
            let effective_ctx = Some(workbuddy_context_window(
                &state, &persisted_pricing, &m.id, m.context_window, m.max_context_window,
            ));
            crate::adapters::workbuddy::WorkBuddyModelEntrySpec {
                id: m.id,
                display_name: m.display_name,
                context_window: effective_ctx,
                supports_images: m.supports_images,
                supports_reasoning: m.supports_reasoning,
                effort_levels: m.effort_levels,
                default_reasoning_level: m.default_reasoning_level,
            }
        })
        .collect();
    if selected.is_empty() {
        return None;
    }
    // Order recommended/custom models deterministically so WorkBuddy's default selected model
    // always matches the curated order (e.g. `gemini-4-neon` or newly pinned model first).
    match filter.mode {
        ModelFilterMode::Recommended => {
            let rec = ClientModelFilter::recommended_ids_with_presets(
                AppId::WorkBuddy,
                persisted_presets.as_ref(),
            );
            selected.sort_by_key(|item| {
                rec.iter()
                    .position(|r| r.eq_ignore_ascii_case(&item.id))
                    .unwrap_or(usize::MAX)
            });
        }
        ModelFilterMode::Custom if !filter.enabled_ids.is_empty() => {
            selected.sort_by_key(|item| {
                filter
                    .enabled_ids
                    .iter()
                    .position(|r| r.eq_ignore_ascii_case(&item.id))
                    .unwrap_or(usize::MAX)
            });
        }
        _ => {}
    }
    Some(selected)
}

/// Normalizes WorkBuddy chat/responses JSON bodies before forwarding upstream:
/// WorkBuddy's `CustomModelIdPrefix` feature prepends `custom:` (or `custom-local:`)
/// to custom model IDs loaded from `~/.workbuddy/models.json`; strip it so upstream
/// Tako API receives the canonical model ID.
pub fn normalize_workbuddy_request_body(body: &[u8]) -> Vec<u8> {
    let Ok(mut val) = serde_json::from_slice::<Value>(body) else {
        return body.to_vec();
    };
    let Some(obj) = val.as_object_mut() else {
        return body.to_vec();
    };
    let Some(raw_model) = obj.get("model").and_then(Value::as_str) else {
        return body.to_vec();
    };
    let stripped = raw_model
        .strip_prefix("custom:")
        .or_else(|| raw_model.strip_prefix("custom-local:"))
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(clean_model) = stripped else {
        return body.to_vec();
    };
    obj.insert("model".to_string(), Value::String(clean_model.to_string()));
    serde_json::to_vec(&val).unwrap_or_else(|_| body.to_vec())
}

pub fn filter_claude_models_catalog(full_catalog: &Value, filter: &ClientModelFilter) -> Value {
    filter_claude_models_catalog_with_options(full_catalog, filter, &[], false)
}

pub fn filter_claude_models_catalog_with_required(
    full_catalog: &Value,
    filter: &ClientModelFilter,
    required_ids: &[String],
) -> Value {
    filter_claude_models_catalog_with_options(full_catalog, filter, required_ids, false)
}

pub fn filter_claude_models_catalog_with_options(
    full_catalog: &Value,
    filter: &ClientModelFilter,
    required_ids: &[String],
    ensure_haiku_tier: bool,
) -> Value {
    let raw_data = full_catalog
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let allowed = normalized_filter_set(AppId::Claude, filter);
    let mut kept: Vec<Value> = match allowed {
        None => raw_data.clone(),
        Some(ref set) => raw_data
            .iter()
            .filter(|item| {
                item.get("id")
                    .and_then(Value::as_str)
                    .map(|id| set.contains(&catalog_filter_key(AppId::Claude, id)))
                    .unwrap_or(false)
            })
            .cloned()
            .collect(),
    };

    if kept.is_empty() && !raw_data.is_empty() {
        let mut fallback_tiers: HashSet<&'static str> = HashSet::new();
        for item in &raw_data {
            let id = item.get("id").and_then(Value::as_str).unwrap_or("");
            if let (Some(t), _, _) = parse_claude_tier_and_version(id) {
                if fallback_tiers.insert(t) {
                    kept.push(item.clone());
                }
            }
        }
        if kept.is_empty() {
            kept.push(raw_data[0].clone());
        }
    }

    // If Recommended / Simple mode (or a filter that explicitly asked for a Haiku model such as
    // `claude-haiku-5-5`) matched no Haiku model in `raw_data` (e.g. server `recommended_models`
    // omits Haiku or upstream only serves `claude-haiku-4-5`), fall back to the highest-version
    // Haiku model available so Claude Desktop 3p never clears `ANTHROPIC_DEFAULT_HAIKU_MODEL`.
    let wants_haiku_fallback = ensure_haiku_tier
        || filter.mode == ModelFilterMode::Recommended
        || filter
            .enabled_ids
            .iter()
            .any(|id| id.trim().to_ascii_lowercase().starts_with("claude-haiku-"));
    if wants_haiku_fallback {
        let has_haiku = kept.iter().any(|item| {
            item.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| parse_claude_tier_and_version(id).0 == Some("haiku"))
        });
        if !has_haiku {
            if let Some(best_haiku) = raw_data.iter().find(|item| {
                item.get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| parse_claude_tier_and_version(id).0 == Some("haiku"))
            }) {
                let insert_pos = kept
                    .iter()
                    .rposition(|item| {
                        item.get("id")
                            .and_then(Value::as_str)
                            .is_some_and(|id| id.to_ascii_lowercase().starts_with("claude-"))
                    })
                    .map(|idx| idx + 1)
                    .unwrap_or(0);
                kept.insert(insert_pos, best_haiku.clone());
            }
        }
    }

    if let Some(prio_map) = custom_filter_priority_map(AppId::Claude, filter) {
        kept.sort_by_key(|item| {
            item.get("id")
                .and_then(Value::as_str)
                .map(|id| catalog_filter_key(AppId::Claude, id))
                .and_then(|key| prio_map.get(&key).copied())
                .unwrap_or(usize::MAX)
        });
    }

    // Always retain any model referenced by user's local subagent/tier configuration
    // (`CLAUDE_CODE_SUBAGENT_MODEL`, `ANTHROPIC_DEFAULT_*_MODEL`, etc.) if present in
    // the full catalog, so Claude Desktop 3p's `availableModelsMatch: "exact"` allows it.
    if !required_ids.is_empty() {
        let mut kept_keys: HashSet<String> = kept
            .iter()
            .filter_map(|item| {
                item.get("id")
                    .and_then(Value::as_str)
                    .map(|id| catalog_filter_key(AppId::Claude, id))
            })
            .collect();
        for req_id in required_ids {
            let key = catalog_filter_key(AppId::Claude, req_id);
            if key.is_empty() || kept_keys.contains(&key) {
                continue;
            }
            if let Some(found) = raw_data.iter().find(|item| {
                item.get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| catalog_filter_key(AppId::Claude, id) == key)
            }) {
                kept_keys.insert(key);
                kept.push(found.clone());
            }
        }
    }

    let mut seen_tiers: HashSet<&'static str> = HashSet::new();
    for item in &mut kept {
        if let Some(obj) = item.as_object_mut() {
            obj.remove("is_family_default");
            let id = obj.get("id").and_then(Value::as_str).unwrap_or("");
            if let (Some(t), _, _) = parse_claude_tier_and_version(id) {
                if seen_tiers.insert(t) {
                    obj.insert("is_family_default".to_string(), Value::Bool(true));
                }
            }
        }
    }

    let first_id = kept
        .first()
        .and_then(|v| v.get("id"))
        .and_then(Value::as_str)
        .map(|s| Value::String(s.to_string()))
        .unwrap_or(Value::Null);
    let last_id = kept
        .last()
        .and_then(|v| v.get("id"))
        .and_then(Value::as_str)
        .map(|s| Value::String(s.to_string()))
        .unwrap_or(Value::Null);

    json!({
        "data": kept,
        "has_more": false,
        "first_id": first_id,
        "last_id": last_id,
    })
}

/// Strips `[1m]` context suffix and decodes `claude-tako-<encoded>` multi-vendor aliases back
/// to the real upstream Tako model ID in Claude Messages / `count_tokens` requests.
pub fn normalize_claude_request_body(body_bytes: &[u8]) -> Vec<u8> {
    let Ok(mut root) = serde_json::from_slice::<Value>(body_bytes) else {
        return body_bytes.to_vec();
    };
    let Some(obj) = root.as_object_mut() else {
        return body_bytes.to_vec();
    };
    let Some(model) = obj.get("model").and_then(Value::as_str).map(str::to_string) else {
        return body_bytes.to_vec();
    };

    let lower = model.to_ascii_lowercase();
    let stripped = lower
        .strip_suffix("[1m]")
        .map(|prefix| model[..prefix.len()].to_string())
        .unwrap_or_else(|| model.clone());
    let resolved = decode_claude_wire_model_id(&stripped).unwrap_or(stripped);
    if resolved == model {
        return body_bytes.to_vec();
    }
    obj.insert("model".to_string(), Value::String(resolved));
    serde_json::to_vec(&root).unwrap_or_else(|_| body_bytes.to_vec())
}

fn should_strip_req_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "host"
            | "content-length"
            | "transfer-encoding"
            | "connection"
            | "accept-encoding"
            | "keep-alive"
            | "proxy-connection"
            | "te"
            | "trailers"
            | "upgrade"
    )
}

fn should_strip_resp_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "content-length"
            | "transfer-encoding"
            | "connection"
            | "keep-alive"
            | "proxy-connection"
            | "te"
            | "trailers"
            | "upgrade"
    )
}

fn full_body(bytes: impl Into<Bytes>) -> ProxyBody {
    Full::new(bytes.into())
        .map_err(|never| match never {})
        .boxed()
}

fn json_error_response(status: StatusCode, message: &str) -> Response<ProxyBody> {
    let payload = json!({
        "error": {
            "code": status.as_u16(),
            "message": message,
            "status": "PROXY_ERROR"
        }
    });
    let bytes = serde_json::to_vec(&payload).unwrap_or_default();
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(full_body(bytes))
        .unwrap_or_else(|_| Response::new(full_body(Bytes::new())))
}

/// Upper bound for upstream error bodies the Gemini error rewriter will parse.
/// Anything larger is passed through untouched (or wrapped verbatim-capped) so
/// a hostile/huge upstream response cannot make the proxy buffer unboundedly.
const GENAI_ERROR_REWRITE_MAX_BYTES: usize = 128 * 1024;

/// Reads a response body with a hard byte cap. `resp.bytes()` buffers without
/// any limit, so an error path using it can be forced into multi-hundred-megabyte
/// allocations by a hostile upstream; this stops once the cap is exceeded.
/// Returns the collected bytes (at most `cap`) plus whether truncation happened.
async fn read_body_capped(
    mut resp: reqwest::Response,
    cap: usize,
) -> Result<(Vec<u8>, bool), reqwest::Error> {
    let mut buf = Vec::new();
    let mut truncated = false;
    while let Some(chunk) = resp.chunk().await? {
        if buf.len() + chunk.len() > cap {
            truncated = true;
            let room = cap.saturating_sub(buf.len());
            buf.extend_from_slice(&chunk[..room]);
            break;
        }
        buf.extend_from_slice(&chunk);
    }
    Ok((buf, truncated))
}
/// Error message strings longer than this are truncated so pathological
/// upstream payloads cannot flood the client UI with megabytes of text.
const GENAI_ERROR_MESSAGE_MAX_CHARS: usize = 2000;

/// Canonical Google RPC status string for an HTTP status code. Matches the
/// wire contract Antigravity's Go genai client parses into `error.status`.
fn google_status_for_http(http_status: u16) -> &'static str {
    match http_status {
        400 => "INVALID_ARGUMENT",
        401 => "UNAUTHENTICATED",
        403 => "PERMISSION_DENIED",
        404 => "NOT_FOUND",
        409 => "ABORTED",
        412 => "FAILED_PRECONDITION",
        413 | 429 => "RESOURCE_EXHAUSTED",
        499 => "CANCELLED",
        500 => "INTERNAL",
        501 => "UNIMPLEMENTED",
        502..=504 => "UNAVAILABLE",
        _ => "UNKNOWN",
    }
}

/// Best-effort HTTP status inference for mid-stream SSE error frames, where
/// the original HTTP status was already committed as 200 and the upstream
/// (new-api style `{"error":{"message","type"}}` frame) does not carry a code.
/// Falls back to message keywords when the type is the generic `new_api_error`.
fn infer_http_status_from_error_type_and_message(err_type: &str, message: &str) -> u16 {
    let lower = err_type.to_ascii_lowercase();
    if lower.contains("insufficient_quota") || lower.contains("quota") || lower.contains("rate_limit") {
        return 429;
    }
    if lower.contains("authentication") || lower.contains("invalid_token") || lower.contains("unauth") {
        return 401;
    }
    if lower.contains("permission") || lower.contains("access") {
        return 403;
    }
    if lower.contains("invalid") || lower.contains("bad_request") {
        return 400;
    }
    if lower.contains("not_found") {
        return 404;
    }
    if lower.contains("timeout") || lower.contains("unavailable") {
        return 503;
    }
    let msg = message.to_ascii_lowercase();
    if msg.contains("quota") || msg.contains("rate limit") || msg.contains("too many requests")
        || msg.contains("额度")
    {
        429
    } else if msg.contains("invalid token") || msg.contains("unauthorized")
        || msg.contains("令牌")
    {
        401
    } else {
        500
    }
}

fn is_credential_boundary_byte(b: u8) -> bool {
    // A credential prefix only counts at a token boundary, so words like
    // "risk-management" never redact. Hyphens and underscores are excluded so
    // `ask-sk-…` / `xcr_…` do not count, but JSON quotes, parens and `=` do.
    !(b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn credential_token_end(rest: &[u8]) -> usize {
    credential_token_end_with(rest, false)
}

/// Length of a credential-looking token at the start of `rest`. With
/// `in_query` set, `&` and `;` also terminate the token so URL query strings
/// keep their parameter separators.
fn credential_token_end_with(rest: &[u8], in_query: bool) -> usize {
    let trim_trailing = |mut end: usize| {
        while end > 0 && matches!(rest[end - 1], b',' | b'.' | b';' | b':') {
            end -= 1;
        }
        end
    };
    rest.iter()
        .position(|&b| {
            !b.is_ascii()
                || b.is_ascii_whitespace()
                || matches!(b, b'"' | b'\'' | b')' | b']' | b'(' | b'[')
                || (in_query && matches!(b, b'&' | b';'))
        })
        .map(trim_trailing)
        .unwrap_or_else(|| trim_trailing(rest.len()))
}

/// Scrubs credential-shaped tokens out of an upstream error message before it
/// is surfaced to the client UI, so a misbehaving upstream cannot leak API
/// keys through rendered error text. Pattern-based over the raw text (no
/// whitespace tokenization) so `Bearer` schemes, quoted/parenthesized keys,
/// `key=`-style assignments, URL query credentials and `user:pass@` userinfo
/// are all caught regardless of wrapping characters.
fn sanitize_upstream_error_message(message: &str) -> String {
    let bytes = message.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    while i < len {
        // 1. Case-insensitive "bearer <token>": redact the token, keep the
        //    scheme word.
        if bytes[i..].len() >= 7 && bytes[i..i + 7].eq_ignore_ascii_case(b"bearer ") {
            let tok_start = i + 7;
            let tok_len = credential_token_end(&bytes[tok_start..]);
            out.push_str(&message[i..tok_start]);
            if tok_len > 0 {
                out.push_str("***");
            }
            i = tok_start + tok_len;
            continue;
        }
        // 2. Key-material prefixes at a token boundary.
        let boundary = i == 0 || is_credential_boundary_byte(bytes[i - 1]);
        if boundary {
            let prefix_len = if bytes[i..].starts_with(b"cr_") || bytes[i..].starts_with(b"sk-") {
                3
            } else if bytes[i..].starts_with(b"AIza") {
                4
            } else {
                0
            };
            if prefix_len > 0 {
                let tok_len = prefix_len + credential_token_end(&bytes[i + prefix_len..]);
                out.push_str("***");
                i += tok_len;
                continue;
            }
        }
        // 3. URL query credential: `?key=…` / `&key=…` — redact only the value.
        if bytes[i..].starts_with(b"key=")
            && i > 0
            && (bytes[i - 1] == b'?' || bytes[i - 1] == b'&')
        {
            let tok_len = credential_token_end_with(&bytes[i + 4..], true);
            out.push_str("key=***");
            i += 4 + tok_len;
            continue;
        }
        // 4. URL userinfo `scheme://user:pass@host` — redact the userinfo,
        //    keep the host so the message stays debuggable.
        if bytes[i..].starts_with(b"://") {
            let auth_start = i + 3;
            let auth_end = bytes[auth_start..]
                .iter()
                .position(|&b| {
                    !b.is_ascii()
                        || b.is_ascii_whitespace()
                        || matches!(b, b'"' | b'\'' | b'/' | b')' | b'(')
                })
                .map(|p| auth_start + p)
                .unwrap_or(len);
            if let Some(at) = bytes[auth_start..auth_end].iter().position(|&b| b == b'@') {
                out.push_str("://***@");
                out.push_str(&message[auth_start + at + 1..auth_end]);
                i = auth_end;
                continue;
            }
        }
        let ch = message[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    let mut chars = out.chars();
    if out.chars().count() > GENAI_ERROR_MESSAGE_MAX_CHARS {
        let truncated: String = chars.by_ref().take(GENAI_ERROR_MESSAGE_MAX_CHARS).collect();
        format!("{truncated}…(truncated)")
    } else {
        out
    }
}

fn status_code_as_u16(value: Option<&Value>) -> Option<u16> {
    match value {
        Some(Value::Number(n)) => n.as_u64().and_then(|v| u16::try_from(v).ok()),
        Some(Value::String(s)) => s.parse::<u16>().ok(),
        _ => None,
    }
}

/// Rewrites one upstream error JSON payload into the canonical Google API
/// error shape `{"error":{"code":int,"message":string,"status":string}}` that
/// Antigravity's Go genai client parses for display. Returns `None` when the
/// body is not JSON carrying an `error` object (caller falls back to wrapping
/// or passthrough). `http_status` is the upstream HTTP status; pass `None` for
/// mid-stream SSE frames whose real status was already committed as 200.
fn rewrite_genai_error_body(body: &[u8], http_status: Option<u16>) -> Option<Vec<u8>> {
    if body.len() > GENAI_ERROR_REWRITE_MAX_BYTES {
        return None;
    }
    let parsed: Value = serde_json::from_slice(body).ok()?;
    let error_obj = parsed.get("error")?.as_object()?;
    if error_obj.is_empty() {
        return None;
    }

    let raw_message = error_obj
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let err_type = error_obj
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let resolved_status = http_status
        .or_else(|| status_code_as_u16(error_obj.get("code")))
        .unwrap_or_else(|| infer_http_status_from_error_type_and_message(&err_type, &raw_message));

    let unsanitized_message = if raw_message.is_empty() {
        err_type.clone()
    } else {
        raw_message
    };
    let message = sanitize_upstream_error_message(&unsanitized_message);
    if message.is_empty() {
        return None;
    }

    // Canonical Google wire format: numeric `code` plus non-empty string
    // `status`. A string code (e.g. `"429"`) is NOT canonical for the Go genai
    // client and must be rewritten. Even the canonical path must not skip
    // credential scrubbing — forward verbatim only when the message needed no
    // changes.
    let has_google_shape = matches!(error_obj.get("code"), Some(Value::Number(n)) if n.as_u64().is_some())
        && error_obj
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
    if has_google_shape && message == unsanitized_message {
        return Some(body.to_vec());
    }

    let status_text = error_obj
        .get("status")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| google_status_for_http(resolved_status).to_string());

    let rewritten = json!({
        "error": {
            "code": resolved_status,
            "message": message,
            "status": status_text,
        }
    });
    serde_json::to_vec(&rewritten).ok()
}

/// Wraps a non-JSON upstream error body (plain text / HTML / empty) into the
/// canonical Google error envelope so Antigravity still renders something
/// meaningful instead of a bare status code.
fn wrap_genai_non_json_error(body: &[u8], http_status: u16) -> Vec<u8> {
    let text = String::from_utf8_lossy(body);
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let message = if collapsed.is_empty() {
        format!("上游返回错误 (HTTP {http_status})")
    } else {
        sanitize_upstream_error_message(&collapsed)
    };
    let rewritten = json!({
        "error": {
            "code": http_status,
            "message": message,
            "status": google_status_for_http(http_status),
        }
    });
    serde_json::to_vec(&rewritten).unwrap_or_default()
}

/// Rewrites a single SSE `data:` frame payload when it carries a JSON error
/// object into the canonical Google error shape. Non-error frames pass through
/// verbatim. `http_status_hint` is normally `None` (headers already committed).
fn rewrite_genai_sse_data(data: &[u8]) -> Vec<u8> {
    let trimmed = {
        let mut slice = data;
        while let Some(rest) = slice.strip_suffix(b"\n") {
            slice = rest;
        }
        while let Some(rest) = slice.strip_suffix(b"\r") {
            slice = rest;
        }
        slice
    };
    if trimmed.is_empty() || !trimmed.contains(&b'{') {
        return data.to_vec();
    }
    match rewrite_genai_error_body(trimmed, None) {
        Some(rewritten) if rewritten != trimmed => rewritten,
        _ => data.to_vec(),
    }
}

/// Streaming adapter that rewrites upstream SSE error frames into canonical
/// Google error JSON on the fly. Everything else is passed through unbuffered:
/// frames end at `\n\n` boundaries, so non-error payloads stream through with
/// at most one partial frame of latency.
struct SseErrorRewriteStream<S> {
    inner: S,
    pending: Vec<u8>,
}

impl<S, E> futures_util::Stream for SseErrorRewriteStream<S>
where
    S: futures_util::Stream<Item = Result<Bytes, E>> + Unpin,
{
    type Item = Result<Bytes, E>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        use futures_util::StreamExt as _;
        loop {
            match self.inner.poll_next_unpin(cx) {
                std::task::Poll::Pending => return std::task::Poll::Pending,
                std::task::Poll::Ready(None) => {
                    if self.pending.is_empty() {
                        return std::task::Poll::Ready(None);
                    }
                    let tail = std::mem::take(&mut self.pending);
                    return std::task::Poll::Ready(Some(Ok(rewrite_sse_segment(&tail).into())));
                }
                std::task::Poll::Ready(Some(Err(err))) => {
                    return std::task::Poll::Ready(Some(Err(err)));
                }
                std::task::Poll::Ready(Some(Ok(chunk))) => {
                    self.pending.extend_from_slice(&chunk);
                    let mut out = Bytes::new();
                    while let Some(pos) = find_sse_frame_boundary(&self.pending) {
                        let frame: Vec<u8> = self.pending.drain(..pos).collect();
                        let rewritten = rewrite_sse_segment(&frame);
                        out = bytes_concat(out, rewritten);
                    }
                    if !out.is_empty() {
                        return std::task::Poll::Ready(Some(Ok(out)));
                    }
                    // No complete frame yet; keep buffering. Guard against an
                    // unbounded single frame: once the pending buffer exceeds
                    // the rewrite cap, flush it verbatim so a never-terminated
                    // stream cannot grow memory forever. Trailing `\n`/`\r`
                    // bytes stay in the pending buffer so a `\n\n` boundary
                    // split exactly across the flush point is still recognized
                    // when the next chunk arrives, instead of being glued to
                    // the head of the following frame.
                    if self.pending.len() > GENAI_ERROR_REWRITE_MAX_BYTES {
                        let mut keep = 0;
                        for b in self.pending.iter().rev().take(2) {
                            if matches!(b, b'\n' | b'\r') {
                                keep += 1;
                            } else {
                                break;
                            }
                        }
                        let split = self.pending.len() - keep;
                        let tail: Vec<u8> = self.pending.drain(split..).collect();
                        let flush = std::mem::take(&mut self.pending);
                        self.pending = tail;
                        return std::task::Poll::Ready(Some(Ok(flush.into())));
                    }
                }
            }
        }
    }
}

fn bytes_concat(a: Bytes, b: Vec<u8>) -> Bytes {
    if a.is_empty() {
        return Bytes::from(b);
    }
    let mut buf = bytes::BytesMut::with_capacity(a.len() + b.len());
    buf.extend_from_slice(&a);
    buf.extend_from_slice(&b);
    buf.freeze()
}

/// Locates the end of one SSE event frame. SSE line endings may be `\n` or
/// `\r\n` (and the spec also permits bare `\r`), so a frame boundary is a run
/// of line-ending bytes — not only the strict `\n\n` pair. Returns the byte
/// index just past the terminating newline bytes.
fn find_sse_frame_boundary(buf: &[u8]) -> Option<usize> {
    for i in 0..buf.len() {
        if buf[i] != b'\n' && buf[i] != b'\r' {
            continue;
        }
        let mut j = i + 1;
        while j < buf.len() && matches!(buf[j], b'\n' | b'\r') {
            j += 1;
        }
        if j > i + 1 {
            // j is either the end of the buffer (still not provably complete —
            // a CR could yet be followed by an LF continuation) or the first
            // byte of the next frame.
            if j < buf.len() {
                return Some(j);
            }
        }
    }
    None
}

/// Rewrites one complete SSE frame (all bytes up to and including the blank
/// line terminator). Only `data:` payloads that parse as error JSON are
/// rewritten — including `event: error`-style frames, whose error payload
/// matters most; comments and framing lines are preserved.
fn rewrite_sse_segment(frame: &[u8]) -> Vec<u8> {
    let frame_str = match std::str::from_utf8(frame) {
        Ok(s) => s,
        Err(_) => return frame.to_vec(),
    };
    // SSE allows multi-line `data:` values which must be concatenated with
    // `\n`; comments (`:`-prefixed) and `event:`/`id:`/`retry:` lines are
    // preserved ahead of the rewritten payload.
    let mut data_parts: Vec<&str> = Vec::new();
    let mut non_data_lines: Vec<&str> = Vec::new();
    for line in frame_str.split_inclusive('\n') {
        let stripped = line.trim_end_matches(['\n', '\r']);
        if stripped.is_empty() {
            continue;
        }
        if let Some(rest) = stripped.strip_prefix("data:") {
            data_parts.push(rest.trim_start_matches(' '));
        } else {
            non_data_lines.push(stripped);
        }
    }
    if data_parts.is_empty() {
        return frame.to_vec();
    }
    let data_joined = data_parts.join("\n");
    let rewritten = rewrite_genai_sse_data(data_joined.as_bytes());
    if rewritten == data_joined.as_bytes() {
        return frame.to_vec();
    }
    let mut out = Vec::with_capacity(rewritten.len() + 8);
    for line in non_data_lines {
        out.extend_from_slice(line.as_bytes());
        out.push(b'\n');
    }
    out.extend_from_slice(b"data: ");
    out.extend_from_slice(&rewritten);
    out.extend_from_slice(b"\n\n");
    out
}

async fn get_pricing_cache(
    state: &ProxyState,
    base_url: &str,
    bypass_system_proxy: bool,
    credential: Option<&str>,
) -> PricingCache {
    get_pricing_cache_with_cache(
        shared_catalog_cache(),
        &state.paths,
        base_url,
        bypass_system_proxy,
        credential,
    )
    .await
}

async fn get_pricing_cache_with_cache(
    cache: &SharedCatalogCache,
    paths: &AppPaths,
    base_url: &str,
    bypass_system_proxy: bool,
    credential: Option<&str>,
) -> PricingCache {
    match cache
        .get_or_fetch_unified_catalog(Some(paths), base_url, bypass_system_proxy, credential, false)
        .await
    {
        UnifiedCatalogOutcome::Hit(snap) => return snap.parsed,
        UnifiedCatalogOutcome::Unauthorized(_) => return PricingCache { access_denied: true, ..Default::default() },
        UnifiedCatalogOutcome::Unavailable => {}
    }
    cache
        .get_or_fetch_pricing(base_url, bypass_system_proxy, false, true)
        .await
        .map(|snap| snap.parsed)
        .unwrap_or_default()
}

async fn get_codex_model_messages(state: &ProxyState) -> Option<Value> {
    {
        let guard = state.codex_model_messages.read().await;
        if let Some(ref cached) = *guard {
            return Some(cached.clone());
        }
    }
    let cache_path = state.paths.codex_dir.join("models_cache.json");
    let extracted = fs::read(&cache_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|val| extract_codex_astra_persistent_messages_from_catalog(&val));
    if let Some(ref mm) = extracted {
        let mut guard = state.codex_model_messages.write().await;
        *guard = Some(mm.clone());
    }
    extracted
}

fn build_upstream_headers(
    paths: &AppPaths,
    incoming: &hyper::HeaderMap,
    kind: ClientKind,
) -> reqwest::header::HeaderMap {
    let mut out = reqwest::header::HeaderMap::new();
    let agy_key = if kind == ClientKind::Antigravity {
        effective_agy_api_key(paths)
    } else {
        None
    };
    let main_key = if matches!(
        kind,
        ClientKind::Codex | ClientKind::Claude | ClientKind::WorkBuddy
    ) {
        read_main_api_key(paths)
    } else {
        None
    };

    for (name, val) in incoming {
        let name_str = name.as_str();
        if should_strip_req_header(name_str) {
            continue;
        }
        match kind {
            ClientKind::Antigravity
                if agy_key.is_some()
                    && (name_str.eq_ignore_ascii_case("x-goog-api-key")
                        || name_str.eq_ignore_ascii_case("authorization")) =>
            {
                continue;
            }
            ClientKind::Codex | ClientKind::Claude | ClientKind::WorkBuddy
                if main_key.is_some()
                    && (name_str.eq_ignore_ascii_case("authorization")
                        || name_str.eq_ignore_ascii_case("x-api-key")) =>
            {
                continue;
            }
            _ => {}
        }
        if let (Ok(r_name), Ok(r_val)) = (
            reqwest::header::HeaderName::from_bytes(name_str.as_bytes()),
            reqwest::header::HeaderValue::from_bytes(val.as_bytes()),
        ) {
            out.append(r_name, r_val);
        }
    }

    match kind {
        ClientKind::Antigravity => {
            if let Some(key) = agy_key {
                if let Ok(r_val) = reqwest::header::HeaderValue::from_str(&key) {
                    out.insert(
                        reqwest::header::HeaderName::from_static("x-goog-api-key"),
                        r_val,
                    );
                }
            }
        }
        ClientKind::CodexOfficial => {
            // Pass-through: the client (Codex) already attached the user's own
            // official credentials. Injecting anything here would silently
            // re-bill their request to Tako.
        }
        ClientKind::Codex | ClientKind::Claude | ClientKind::WorkBuddy => {
            if let Some(key) = main_key {
                if let Ok(r_val) = reqwest::header::HeaderValue::from_str(&format!("Bearer {key}")) {
                    out.insert(
                        reqwest::header::HeaderName::from_static("authorization"),
                        r_val,
                    );
                }
            }
        }
    }
    out
}

fn copy_response_headers(
    upstream: &reqwest::header::HeaderMap,
    builder: hyper::http::response::Builder,
) -> hyper::http::response::Builder {
    let mut b = builder;
    for (name, val) in upstream {
        let name_str = name.as_str();
        if should_strip_resp_header(name_str) {
            continue;
        }
        if let (Ok(h_name), Ok(h_val)) = (
            HeaderName::from_bytes(name_str.as_bytes()),
            HeaderValue::from_bytes(val.as_bytes()),
        ) {
            b = b.header(h_name, h_val);
        }
    }
    b
}

/// Builds the downstream response for a rewritten upstream error body. The
/// upstream's original `content-type` (frequently `text/html` on a 502) must
/// be removed before attaching the JSON one — `Builder::header` *appends*, so
/// without the removal the response carries two conflicting content-type
/// values and strict clients parse neither.
fn build_rewritten_error_response(
    upstream_headers: &reqwest::header::HeaderMap,
    status: StatusCode,
    rewritten: Vec<u8>,
) -> Response<ProxyBody> {
    let mut builder = copy_response_headers(upstream_headers, Response::builder().status(status));
    if let Some(headers) = builder.headers_mut() {
        headers.remove("content-type");
    }
    builder
        .header("content-type", "application/json; charset=utf-8")
        .body(full_body(rewritten))
        .unwrap_or_else(|_| {
            json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败")
        })
}

fn resolve_model_metrics(
    metric_id: &str,
    pricing: &PricingCache,
    perf: &HashMap<String, ModelPerfInfo>,
) -> (ModelPricingInfo, ModelPerfInfo) {
    let key = metric_id.trim().to_ascii_lowercase();
    let price_info = pricing.prices.get(&key).cloned().unwrap_or_default();
    let perf_info = perf.get(&key).cloned().unwrap_or_default();
    (price_info, perf_info)
}

pub fn build_claude_model_options(
    upstream_models: &Value,
    pricing: &PricingCache,
    perf: &HashMap<String, ModelPerfInfo>,
    filter: &ClientModelFilter,
) -> ClientModelsResponse {
    let full = build_claude_models_catalog(upstream_models, pricing);
    let filtered = filter_claude_models_catalog(&full, filter);
    let visible_ids: HashSet<String> = filtered
        .get("data")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(Value::as_str).map(|s| s.to_ascii_lowercase()))
                .collect()
        })
        .unwrap_or_default();

    let mut models: Vec<ClientModelOption> = full
        .get("data")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let id = m.get("id").and_then(Value::as_str)?.to_string();
                    let display_name = m
                        .get("display_name")
                        .and_then(Value::as_str)
                        .unwrap_or(&id)
                        .to_string();
                    let context_window = m.get("max_input_tokens").and_then(Value::as_u64);
                    let catalog_ctx_from_server = m
                        .get("context_window_source")
                        .and_then(Value::as_str)
                        == Some("server");
                    let visible = visible_ids.contains(&id.to_ascii_lowercase());
                    let family = model_family_label(AppId::Claude, &id).to_string();
                    let (price_info, perf_info) =
                        resolve_model_metrics(&id, pricing, perf);
                    let (resolved_ctx, ctx_from_server) = if price_info.context_window_from_server {
                        (price_info.context_window, true)
                    } else if catalog_ctx_from_server && context_window.is_some() {
                        (context_window, true)
                    } else {
                        (context_window.or(price_info.context_window), false)
                    };
                    let description = apply_context_window_prefix(
                        concise_model_description(
                            &id,
                            pricing.descriptions.get(&id).map(String::as_str),
                        ),
                        resolved_ctx,
                        ctx_from_server,
                    );
                    let capabilities = if price_info.capabilities.is_empty() {
                        derive_model_capabilities(&id, None, &price_info.tags, &description, false)
                    } else {
                        price_info.capabilities
                    };
                    let promo_ends_on = price_info
                        .promo_ends_on
                        .or_else(|| resolve_promo_ends_on(&id, None));
                    let vendor_name = price_info
                        .vendor_name
                        .or_else(|| infer_vendor_name(&id, None));
                    Some(ClientModelOption {
                        antigravity_custom_slots: None,
                        family,
                        recommended: is_recommended_model_with_presets(
                            AppId::Claude,
                            &id,
                            pricing.client_presets.as_ref(),
                        ),
                        id,
                        display_name,
                        description,
                        context_window: resolved_ctx,
                        max_context_window: price_info.max_context_window,
                        visible,
                        effort_levels: Vec::new(),
                        reasoning_declared: false,
                        default_reasoning_level: None,
                        is_free: price_info.is_free,
                        is_dynamic_pricing: price_info.is_dynamic_pricing,
                        standard_load_usd_per_m: price_info.standard_load_usd_per_m,
                        standard_load_max_usd_per_m: price_info.standard_load_max_usd_per_m,
                        realized_usd_per_m: price_info.realized_usd_per_m,
                        cache_hit_rate: price_info.cache_hit_rate,
                        input_usd_per_m: price_info.input_usd_per_m,
                        cache_usd_per_m: price_info.cache_usd_per_m,
                        output_usd_per_m: price_info.output_usd_per_m,
                        request_usd: price_info.request_usd,
                        quota_type: price_info.quota_type,
                        model_ratio: price_info.model_ratio,
                        official_multiplier: price_info.official_multiplier,
                        promo_ends_on,
                        capabilities,
                        tags: price_info.tags,
                        vendor_name,
                        channels: price_info.channels,
                        avg_tps: perf_info.avg_tps,
                        avg_latency_ms: perf_info.avg_latency_ms,
                        success_rate: perf_info.success_rate,
                aihot_rank: None,
                aihot_score: None,
                aihot_url: None,
                primary_capability: price_info.primary_capability,
                capability_tags: price_info.capability_tags,
                input_modalities: price_info.input_modalities,
                output_modalities: price_info.output_modalities,
                max_output_tokens: price_info.max_output_tokens,
                media_spec: price_info.media_spec,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    if let Some(prio_map) = custom_filter_priority_map(AppId::Claude, filter) {
        models.sort_by_key(|m| {
            prio_map
                .get(&catalog_filter_key(AppId::Claude, &m.id))
                .copied()
                .unwrap_or(usize::MAX)
        });
    }

    let visible_count = models.iter().filter(|m| m.visible).count();
    let total_count = models.len();
    ClientModelsResponse {
        app_id: AppId::Claude,
        filter: filter.clone(),
        recommended_ids: ClientModelFilter::recommended_ids_with_presets(
            AppId::Claude,
            pricing.client_presets.as_ref(),
        ),
        visible_count,
        total_count,
        models,
        capability_registry: pricing.capability_defs.clone(),
        capability_tag_registry: pricing.capability_tag_defs.clone(),
        client_presets: pricing.client_presets.clone(),
    }
}

pub fn build_codex_model_options(
    upstream_models: &Value,
    pricing: &PricingCache,
    perf: &HashMap<String, ModelPerfInfo>,
    filter: &ClientModelFilter,
) -> ClientModelsResponse {
    let full = build_codex_models_catalog(upstream_models, pricing, None);
    let filtered = filter_codex_models_catalog(&full, filter);
    let visible_ids: HashSet<String> = filtered
        .get("models")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|m| m.get("visibility").and_then(Value::as_str) != Some("hide"))
                .filter_map(|m| {
                    m.get("slug")
                        .and_then(Value::as_str)
                        .map(|s| s.to_ascii_lowercase())
                })
                .collect()
        })
        .unwrap_or_default();

    let upstream_ctx_by_id = collect_upstream_context_windows(upstream_models);
    let mut models: Vec<ClientModelOption> = full
        .get("models")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|m| m.get("visibility").and_then(Value::as_str) != Some("hide"))
                .filter_map(|m| {
                    let id = m.get("slug").and_then(Value::as_str)?.to_string();
                    let display_name = m
                        .get("display_name")
                        .and_then(Value::as_str)
                        .unwrap_or(&id)
                        .to_string();
                    let context_window = m.get("context_window").and_then(Value::as_u64);
                    let effort_levels: Vec<String> = m
                        .get("supported_reasoning_levels")
                        .and_then(Value::as_array)
                        .map(|lvls| {
                            lvls.iter()
                                .filter_map(|lvl| {
                                    lvl.get("effort").and_then(Value::as_str).map(str::to_string)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let visible = visible_ids.contains(&id.to_ascii_lowercase());
                    let (price_info, perf_info) = resolve_model_metrics(&id, pricing, perf);
                    let upstream_ctx = upstream_ctx_by_id.get(&id.to_ascii_lowercase()).copied();
                    let (resolved_ctx, ctx_from_server) = if price_info.context_window_from_server {
                        (price_info.context_window, true)
                    } else if upstream_ctx.is_some() {
                        (upstream_ctx, true)
                    } else {
                        (context_window.or(price_info.context_window), false)
                    };
                    let description = apply_context_window_prefix(
                        concise_model_description(
                            &id,
                            pricing.descriptions.get(&id).map(String::as_str),
                        ),
                        resolved_ctx,
                        ctx_from_server,
                    );
                    let capabilities = if price_info.capabilities.is_empty() {
                        derive_model_capabilities(
                            &id,
                            None,
                            &price_info.tags,
                            &description,
                            !effort_levels.is_empty(),
                        )
                    } else {
                        price_info.capabilities
                    };
                    let promo_ends_on = price_info
                        .promo_ends_on
                        .or_else(|| resolve_promo_ends_on(&id, None));
                    let vendor_name = price_info
                        .vendor_name
                        .or_else(|| infer_vendor_name(&id, None));
                    Some(ClientModelOption {
                        antigravity_custom_slots: None,
                        family: model_family_label(AppId::Codex, &id).to_string(),
                        recommended: is_recommended_model_with_presets(
                            AppId::Codex,
                            &id,
                            pricing.client_presets.as_ref(),
                        ),
                        id,
                        display_name,
                        description,
                        context_window: resolved_ctx,
                        max_context_window: price_info.max_context_window,
                        visible,
                        effort_levels,
                        reasoning_declared: true,
                        default_reasoning_level: m.get("default_reasoning_level").and_then(Value::as_str).map(str::to_owned),
                        is_free: price_info.is_free,
                        is_dynamic_pricing: price_info.is_dynamic_pricing,
                        standard_load_usd_per_m: price_info.standard_load_usd_per_m,
                        standard_load_max_usd_per_m: price_info.standard_load_max_usd_per_m,
                        realized_usd_per_m: price_info.realized_usd_per_m,
                        cache_hit_rate: price_info.cache_hit_rate,
                        input_usd_per_m: price_info.input_usd_per_m,
                        cache_usd_per_m: price_info.cache_usd_per_m,
                        output_usd_per_m: price_info.output_usd_per_m,
                        request_usd: price_info.request_usd,
                        quota_type: price_info.quota_type,
                        model_ratio: price_info.model_ratio,
                        official_multiplier: price_info.official_multiplier,
                        promo_ends_on,
                        capabilities,
                        tags: price_info.tags,
                        vendor_name,
                        channels: price_info.channels,
                        avg_tps: perf_info.avg_tps,
                        avg_latency_ms: perf_info.avg_latency_ms,
                        success_rate: perf_info.success_rate,
                aihot_rank: None,
                aihot_score: None,
                aihot_url: None,
                primary_capability: price_info.primary_capability,
                capability_tags: price_info.capability_tags,
                input_modalities: price_info.input_modalities,
                output_modalities: price_info.output_modalities,
                max_output_tokens: price_info.max_output_tokens,
                media_spec: price_info.media_spec,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    if let Some(prio_map) = custom_filter_priority_map(AppId::Codex, filter) {
        models.sort_by_key(|m| {
            prio_map
                .get(&catalog_filter_key(AppId::Codex, &m.id))
                .copied()
                .unwrap_or(usize::MAX)
        });
    }

    let visible_count = models.iter().filter(|m| m.visible).count();
    let total_count = models.len();
    ClientModelsResponse {
        app_id: AppId::Codex,
        filter: filter.clone(),
        recommended_ids: ClientModelFilter::recommended_ids_with_presets(
            AppId::Codex,
            pricing.client_presets.as_ref(),
        ),
        visible_count,
        total_count,
        models,
        capability_registry: pricing.capability_defs.clone(),
        capability_tag_registry: pricing.capability_tag_defs.clone(),
        client_presets: pricing.client_presets.clone(),
    }
}

pub fn build_antigravity_model_options(
    upstream_models: &Value,
    pricing: &PricingCache,
    perf: &HashMap<String, ModelPerfInfo>,
    filter: &ClientModelFilter,
) -> ClientModelsResponse {
    let candidates = collect_antigravity_base_candidates(upstream_models, pricing);
    let selected = resolve_antigravity_selected_base_ids(&candidates, filter);

    let models: Vec<ClientModelOption> = candidates
        .into_iter()
        .map(|cand| {
            let visible = selected.contains(&cand.base_id.to_ascii_lowercase());
            let builtin = cand.is_builtin(pricing);
            let recommended = (!cand.effort_levels.is_empty() && builtin)
                || is_recommended_model_with_presets(
                AppId::Antigravity,
                &cand.base_id,
                pricing.client_presets.as_ref(),
            ) || is_recommended_model_with_presets(
                AppId::Antigravity,
                &cand.variant_prefix,
                pricing.client_presets.as_ref(),
            );
            let (price_info, perf_info) = resolve_model_metrics(&cand.base_id, pricing, perf);
            let upstream_ctx = extract_explicit_context_window_from_map(&cand.raw_obj);
            let (resolved_ctx, ctx_from_server) = if upstream_ctx.is_some() {
                (upstream_ctx, true)
            } else if price_info.context_window_from_server {
                (price_info.context_window, true)
            } else {
                (
                    price_info
                        .context_window
                        .or_else(|| Some(model_context_window(&cand.base_id))),
                    false,
                )
            };
            let description = apply_context_window_prefix(
                concise_model_description(
                    &cand.base_id,
                    pricing.descriptions.get(&cand.base_id).map(String::as_str),
                ),
                resolved_ctx,
                ctx_from_server,
            );
            let capabilities = if price_info.capabilities.is_empty() {
                derive_model_capabilities(
                    &cand.base_id,
                    None,
                    &price_info.tags,
                    &description,
                    !cand.effort_levels.is_empty(),
                )
            } else {
                price_info.capabilities
            };
            let promo_ends_on = price_info
                .promo_ends_on
                .or_else(|| resolve_promo_ends_on(&cand.base_id, None));
            let vendor_name = price_info
                .vendor_name
                .or_else(|| infer_vendor_name(&cand.base_id, None));
            ClientModelOption {
                antigravity_custom_slots: Some(if builtin { 0 } else { cand.effort_levels.len().max(1) }),
                family: model_family_label(AppId::Antigravity, &cand.base_id).to_string(),
                reasoning_declared: pricing.reasoning_levels.contains_key(&cand.base_id),
                id: cand.base_id,
                display_name: cand.display_name,
                description,
                context_window: resolved_ctx,
                max_context_window: price_info.max_context_window,
                recommended,
                visible,
                effort_levels: cand.effort_levels,
                default_reasoning_level: price_info.default_reasoning_level.clone(),
                is_free: price_info.is_free,
                is_dynamic_pricing: price_info.is_dynamic_pricing,
                standard_load_usd_per_m: price_info.standard_load_usd_per_m,
                standard_load_max_usd_per_m: price_info.standard_load_max_usd_per_m,
                realized_usd_per_m: price_info.realized_usd_per_m,
                cache_hit_rate: price_info.cache_hit_rate,
                input_usd_per_m: price_info.input_usd_per_m,
                cache_usd_per_m: price_info.cache_usd_per_m,
                output_usd_per_m: price_info.output_usd_per_m,
                request_usd: price_info.request_usd,
                quota_type: price_info.quota_type,
                model_ratio: price_info.model_ratio,
                official_multiplier: price_info.official_multiplier,
                promo_ends_on,
                capabilities,
                tags: price_info.tags,
                vendor_name,
                channels: price_info.channels,
                avg_tps: perf_info.avg_tps,
                avg_latency_ms: perf_info.avg_latency_ms,
                success_rate: perf_info.success_rate,
                aihot_rank: None,
                aihot_score: None,
                aihot_url: None,
                primary_capability: price_info.primary_capability,
                capability_tags: price_info.capability_tags,
                input_modalities: price_info.input_modalities,
                output_modalities: price_info.output_modalities,
                max_output_tokens: price_info.max_output_tokens,
                media_spec: price_info.media_spec,
            }
        })
        .collect();

    let visible_count = models.iter().filter(|m| m.visible).count();
    let total_count = models.len();
    ClientModelsResponse {
        app_id: AppId::Antigravity,
        filter: filter.clone(),
        recommended_ids: ClientModelFilter::recommended_ids_with_presets(
            AppId::Antigravity,
            pricing.client_presets.as_ref(),
        ),
        visible_count,
        total_count,
        models,
        capability_registry: pricing.capability_defs.clone(),
        capability_tag_registry: pricing.capability_tag_defs.clone(),
        client_presets: pricing.client_presets.clone(),
    }
}

fn plaza_family_label(id: &str, capabilities: &[String], vendor: Option<&str>) -> String {
    let base_fam = model_family_label(AppId::Codex, id);
    if base_fam != "其他" {
        return base_fam.to_string();
    }
    if capabilities.iter().any(|c| c == "image") && !capabilities.iter().any(|c| c == "chat") {
        return "生图".to_string();
    }
    if capabilities.iter().any(|c| c == "video") {
        return "视频".to_string();
    }
    if capabilities.iter().any(|c| c == "audio") && !capabilities.iter().any(|c| c == "chat") {
        return "语音".to_string();
    }
    if capabilities.iter().any(|c| c == "embed") {
        return "向量".to_string();
    }
    if let Some(v) = vendor.filter(|s| !s.is_empty()) {
        return v.to_string();
    }
    "其他".to_string()
}

fn is_plaza_recommended(id: &str, client_presets: Option<&Value>) -> bool {
    is_recommended_model_with_presets(AppId::Codex, id, client_presets)
        || is_recommended_model_with_presets(AppId::Claude, id, client_presets)
        || is_recommended_model_with_presets(AppId::Antigravity, id, client_presets)
        || is_recommended_model_with_presets(AppId::WorkBuddy, id, client_presets)
}

fn plaza_sort_key(m: &ClientModelOption) -> (u8, u16, String) {
    let promo_rank = if m.promo_ends_on.is_some() {
        0
    } else if m.recommended {
        1
    } else if m.capabilities.iter().any(|c| c == "chat") {
        2
    } else {
        3
    };
    let fam_prio = antigravity_model_sort_key(&m.id).0;
    (promo_rank, fam_prio, m.id.to_ascii_lowercase())
}

pub fn build_plaza_model_options(
    pricing_body: &Value,
    perf: &HashMap<String, ModelPerfInfo>,
) -> ClientModelsResponse {
    let pricing = parse_pricing_metadata(pricing_body);
    let raw_items = pricing_body
        .get("models")
        .and_then(Value::as_array)
        .or_else(|| pricing_body.get("data").and_then(Value::as_array))
        .cloned()
        .unwrap_or_default();

    let mut seen = HashSet::new();
    let mut models = Vec::with_capacity(raw_items.len());
    let mut recommended_ids = Vec::new();

    for item in &raw_items {
        let Some(id_raw) = item
            .get("id")
            .or_else(|| item.get("model_name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let lower = id_raw.to_ascii_lowercase();
        if lower == "codex-auto-review" || lower.starts_with("jev-") {
            continue;
        }
        if !seen.insert(lower.clone()) {
            continue;
        }

        let (price_info, perf_info) = resolve_model_metrics(id_raw, &pricing, perf);
        let raw_desc = item.get("description").and_then(Value::as_str);
        let base_description = if let Some(d) = raw_desc.map(str::trim).filter(|s| !s.is_empty()) {
            let concise = concise_model_description(id_raw, Some(d));
            if concise == "Tako 托管模型" {
                d.chars().take(48).collect()
            } else {
                concise
            }
        } else {
            concise_model_description(id_raw, None)
        };
        let description = apply_server_context_prefix(base_description, Some(&price_info));
        let display_name = display_base_name(
            id_raw,
            item.get("display_name")
                .or_else(|| item.get("displayName"))
                .and_then(Value::as_str),
        );
        let effort_levels = pricing
            .reasoning_levels
            .get(id_raw)
            .cloned()
            .unwrap_or_default();
        let recommended = is_plaza_recommended(id_raw, pricing.client_presets.as_ref());
        if recommended {
            recommended_ids.push(id_raw.to_string());
        }
        let family = plaza_family_label(
            id_raw,
            &price_info.capabilities,
            price_info.vendor_name.as_deref(),
        );

        models.push(ClientModelOption {
            antigravity_custom_slots: None,
            id: id_raw.to_string(),
            display_name,
            family,
            description,
            context_window: price_info.context_window,
            max_context_window: price_info.max_context_window,
            recommended,
            visible: true,
            effort_levels,
            reasoning_declared: pricing.reasoning_levels.contains_key(id_raw),
            default_reasoning_level: price_info.default_reasoning_level.clone(),
            is_free: price_info.is_free,
            is_dynamic_pricing: price_info.is_dynamic_pricing,
            standard_load_usd_per_m: price_info.standard_load_usd_per_m,
            standard_load_max_usd_per_m: price_info.standard_load_max_usd_per_m,
            realized_usd_per_m: price_info.realized_usd_per_m,
            cache_hit_rate: price_info.cache_hit_rate,
            input_usd_per_m: price_info.input_usd_per_m,
            cache_usd_per_m: price_info.cache_usd_per_m,
            output_usd_per_m: price_info.output_usd_per_m,
            request_usd: price_info.request_usd,
            quota_type: price_info.quota_type,
            model_ratio: price_info.model_ratio,
            official_multiplier: price_info.official_multiplier,
            promo_ends_on: price_info.promo_ends_on,
            capabilities: price_info.capabilities,
            tags: price_info.tags,
            vendor_name: price_info.vendor_name,
            channels: price_info.channels,
            avg_tps: perf_info.avg_tps,
            avg_latency_ms: perf_info.avg_latency_ms,
            success_rate: perf_info.success_rate,
                aihot_rank: None,
                aihot_score: None,
                aihot_url: None,
                primary_capability: price_info.primary_capability,
                capability_tags: price_info.capability_tags,
                input_modalities: price_info.input_modalities,
                output_modalities: price_info.output_modalities,
                max_output_tokens: price_info.max_output_tokens,
                media_spec: price_info.media_spec,
        });
    }

    models.sort_by_key(plaza_sort_key);
    let total_count = models.len();
    ClientModelsResponse {
        app_id: AppId::DshTako,
        filter: ClientModelFilter {
            mode: ModelFilterMode::All,
            enabled_ids: Vec::new(),
        },
        recommended_ids,
        visible_count: total_count,
        total_count,
        models,
        capability_registry: pricing.capability_defs,
        capability_tag_registry: pricing.capability_tag_defs,
        client_presets: pricing.client_presets,
    }
}

pub async fn fetch_plaza_models_for_ui(paths: &AppPaths) -> Result<ClientModelsResponse, String> {
    fetch_plaza_models_for_ui_with_refresh(paths, false).await
}

const AIHOT_LEADERBOARD_BASE_URL: &str = "https://aihot.news/leaderboard";

fn normalize_aihot_model_name(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let tail = trimmed
        .rsplit_once('/')
        .map(|(_, right)| right)
        .unwrap_or(trimmed.as_str());

    // Step 1: replace [._\s]+ with '-'
    let mut step1 = String::with_capacity(tail.len() + 4);
    for ch in tail.chars() {
        if ch == '.' || ch == '_' || ch.is_whitespace() {
            step1.push('-');
        } else {
            step1.push(ch);
        }
    }

    // Step 2: insert '-' at letter<->digit boundaries (matches aihot-rank.ts)
    let mut step2 = String::with_capacity(step1.len() + 4);
    let mut prev: Option<char> = None;
    for ch in step1.chars() {
        if let Some(p) = prev {
            let boundary = (p.is_ascii_lowercase() && ch.is_ascii_digit())
                || (p.is_ascii_digit() && ch.is_ascii_lowercase());
            if boundary {
                step2.push('-');
            }
        }
        step2.push(ch);
        prev = Some(ch);
    }

    // Step 3: collapse repeated '-' and trim leading/trailing '-'
    let mut out = String::with_capacity(step2.len());
    let mut last_dash = false;
    for ch in step2.chars() {
        if ch == '-' {
            if !out.is_empty() && !last_dash {
                out.push('-');
                last_dash = true;
            }
        } else {
            out.push(ch);
            last_dash = false;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn strip_aihot_effort_suffix(name: &str) -> Option<&str> {
    let (head, tail) = name.rsplit_once('-')?;
    if head.is_empty() {
        return None;
    }
    if matches!(
        tail,
        "thinking" | "max" | "xhigh" | "high" | "medium" | "low" | "minimal" | "none"
    ) {
        Some(head)
    } else {
        None
    }
}

fn strip_aihot_date_suffix(slug: &str) -> Option<&str> {
    let (head, tail) = slug.rsplit_once('-')?;
    if !head.is_empty() && tail.len() == 8 && tail.bytes().all(|b| b.is_ascii_digit()) {
        Some(head)
    } else {
        None
    }
}

fn prefer_aihot_entry(current: Option<&AihotRankInfo>, next: &AihotRankInfo) -> bool {
    match current {
        None => true,
        Some(cur) => {
            next.slug.len() > cur.slug.len()
                || (next.slug.len() == cur.slug.len() && next.rank < cur.rank)
        }
    }
}

pub fn parse_aihot_leaderboard(body: &Value) -> HashMap<String, AihotRankInfo> {
    let entries = body
        .get("data")
        .and_then(|d| d.get("entries"))
        .or_else(|| body.get("entries"))
        .and_then(Value::as_array);
    let Some(entries) = entries else {
        return HashMap::new();
    };

    let mut index: HashMap<String, AihotRankInfo> = HashMap::new();
    let mut dated: Vec<(String, AihotRankInfo)> = Vec::new();

    for item in entries {
        let rank_u64 = item
            .get("rank")
            .and_then(Value::as_u64)
            .or_else(|| {
                item.get("rank")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .map(|v| v.round() as u64)
            });
        let Some(rank) = rank_u64.filter(|r| *r > 0 && *r <= u32::MAX as u64).map(|r| r as u32) else {
            continue;
        };
        let Some(slug_raw) = item
            .get("slug")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let score = item
            .get("score")
            .and_then(Value::as_f64)
            .filter(|s| s.is_finite() && *s > 0.0);
        let url = item
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("{AIHOT_LEADERBOARD_BASE_URL}/{slug_raw}"));

        let info = AihotRankInfo {
            rank,
            score,
            slug: slug_raw.to_string(),
            url,
        };

        let norm_slug = normalize_aihot_model_name(slug_raw);
        if !norm_slug.is_empty() && prefer_aihot_entry(index.get(&norm_slug), &info) {
            index.insert(norm_slug.clone(), info.clone());
        }
        if let Some(name_raw) = item.get("name").and_then(Value::as_str) {
            let norm_name = normalize_aihot_model_name(name_raw);
            if !norm_name.is_empty() && prefer_aihot_entry(index.get(&norm_name), &info) {
                index.insert(norm_name, info.clone());
            }
        }
        if let Some(short) = strip_aihot_date_suffix(&norm_slug) {
            dated.push((short.to_string(), info));
        }
    }

    for (short, info) in dated {
        index.entry(short).or_insert(info);
    }

    index
}

pub fn lookup_aihot_rank<'a>(
    model_id: &str,
    index: &'a HashMap<String, AihotRankInfo>,
) -> Option<&'a AihotRankInfo> {
    let key = normalize_aihot_model_name(model_id);
    if key.is_empty() {
        return None;
    }
    if let Some(hit) = index.get(&key) {
        return Some(hit);
    }
    strip_aihot_effort_suffix(&key).and_then(|stripped| index.get(stripped))
}

pub fn attach_aihot_ranks(
    models: &mut [ClientModelOption],
    index: &HashMap<String, AihotRankInfo>,
) {
    if index.is_empty() {
        return;
    }
    for model in models.iter_mut() {
        if let Some(hit) = lookup_aihot_rank(&model.id, index)
            .or_else(|| lookup_aihot_rank(&model.display_name, index))
        {
            model.aihot_rank = Some(hit.rank);
            model.aihot_score = hit.score;
            model.aihot_url = Some(hit.url.clone());
        }
    }
}

fn synthesize_v1_models_from_unified_catalog(catalog_body: &Value) -> Value {
    let mut data = Vec::new();
    if let Some(arr) = catalog_body.get("models").and_then(Value::as_array) {
        for m in arr {
            let Some(id) = m.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let mut obj = Map::new();
            obj.insert("id".to_string(), Value::String(id.to_string()));
            obj.insert("object".to_string(), Value::String("model".to_string()));
            if let Some(eps) = m.get("endpoints").or_else(|| m.get("supported_endpoint_types")) {
                obj.insert("supported_endpoint_types".to_string(), eps.clone());
            }
            if let Some(win) = m
                .get("effective_context_window")
                .and_then(Value::as_u64)
                .filter(|&n| n >= 1_000)
                .or_else(|| m.get("context_window").and_then(Value::as_u64).filter(|&n| n >= 1_000))
            {
                obj.insert("context_window".to_string(), json!(win));
            }
            if let Some(max_win) = m
                .get("max_context_window")
                .and_then(Value::as_u64)
                .filter(|&n| n >= 1_000)
            {
                obj.insert("max_context_window".to_string(), json!(max_win));
            }
            data.push(Value::Object(obj));
        }
    }
    json!({ "object": "list", "data": data })
}

fn add_antigravity_catalog_media(catalog: &Value, pricing: &mut PricingCache) {
    for model in catalog["models"].as_array().into_iter().flatten() {
        let Some(id) = model["id"].as_str().map(str::trim) else { continue };
        if pricing.prices.get(&id.to_ascii_lowercase())
            .is_some_and(|info| is_media_only_capabilities(&info.capabilities))
            && is_model_compatible_with_app(AppId::Antigravity, id, &extract_endpoint_types(model), pricing)
        {
            pricing.extra_antigravity_models.push(id.to_string());
        }
    }
}

/// Prunes orphan catalog buckets from both `catalog-cache.json` and the in-memory
/// `SharedCatalogCache`, and explicitly evicts any keys passed in `extra_evict_keys`
/// (e.g. the key just logged out or deleted).
pub async fn prune_orphan_catalog_cache_buckets(paths: &AppPaths, extra_evict_keys: &[&str]) {
    shared_catalog_cache()
        .prune_for_paths(paths, extra_evict_keys)
        .await;
}

/// Called when `/api/desktop/me` heartbeat returns `catalog_etag`.
/// Only triggers a background `GET /api/catalog/me` refresh if `server_etag` differs from the
/// currently cached ETag for `(base_url, api_key)` — adding 0 steady-state polling QPS and
/// never mutating running Codex `config.toml`.
pub async fn notify_heartbeat_catalog_etag(
    paths: &AppPaths,
    base_url: &str,
    api_key: &str,
    server_etag: &str,
) {
    notify_heartbeat_catalog_etag_with_cache(
        shared_catalog_cache(),
        paths,
        base_url,
        api_key,
        server_etag,
    )
    .await;
}

async fn notify_heartbeat_catalog_etag_with_cache(
    cache: &SharedCatalogCache,
    paths: &AppPaths,
    base_url: &str,
    api_key: &str,
    server_etag: &str,
) -> bool {
    let trimmed_etag = server_etag.trim();
    let trimmed_key = api_key.trim();
    let norm_base = base_url.trim().trim_end_matches('/');
    if trimmed_etag.is_empty() || trimmed_key.is_empty() || norm_base.is_empty() {
        return false;
    }
    if !is_active_main_catalog_context(paths, norm_base, trimmed_key) {
        return false;
    }
    let cred_tag = credential_fingerprint(trimmed_key);
    let slot_key = format!("{norm_base}|{cred_tag}");
    {
        let guard = cache.unified.read().await;
        if let Some(snap) = guard.get(&slot_key) {
            if snap.etag.as_deref() == Some(trimmed_etag) {
                return false;
            }
        }
    }
    if let Some(disk) = read_persisted_catalog_bucket(paths, norm_base, &cred_tag) {
        if disk.etag.as_deref() == Some(trimmed_etag) {
            return false;
        }
    }
    let switch_state = read_switch_state(paths);
    let bypass_proxy = network::resolve_bypass_for_state(paths, &switch_state).await;
    if matches!(
        cache
            .get_or_fetch_unified_catalog_inner(
                Some(paths),
                norm_base,
                bypass_proxy,
                Some(trimmed_key),
                true,
                true,
            )
            .await,
        UnifiedCatalogOutcome::Hit(_)
    ) {
        if !is_active_main_catalog_context(paths, norm_base, trimmed_key) {
            return false;
        }
        // Propagate newly pushed/recommended models immediately to file-backed desktop adapters.
        if get_adapter(AppId::Claude).read_mode(paths) == AppMode::Tako {
            let _ = refresh_claude_catalog_cache(paths).await;
        }
        if !is_active_main_catalog_context(paths, norm_base, trimmed_key) {
            return false;
        }
        if get_adapter(AppId::WorkBuddy).read_mode(paths) == AppMode::Tako {
            let _ = refresh_workbuddy_catalog_cache(paths).await;
        }
        if !is_active_main_catalog_context(paths, norm_base, trimmed_key) {
            return false;
        }
        let codex_mode = get_adapter(AppId::Codex).read_mode(paths);
        match codex_mode {
            AppMode::Fusion => {
                let _ = refresh_codex_fusion_catalog(paths).await;
            }
            AppMode::Tako => {
                let _ = refresh_codex_managed_catalog(paths).await;
            }
            AppMode::Official => {}
        }
        return true;
    }
    false
}

pub async fn fetch_plaza_models_for_ui_with_refresh(
    paths: &AppPaths,
    force_refresh: bool,
) -> Result<ClientModelsResponse, String> {
    let switch_state = read_switch_state(paths);
    let base_url = switch_state.normalized_base_url();
    let bypass_proxy = network::resolve_bypass_for_state(paths, &switch_state).await;
    let main_key = read_main_api_key(paths);
    let cache = shared_catalog_cache();

    let (unified_outcome, perf, aihot) = tokio::join!(
        cache.get_or_fetch_unified_catalog(
            Some(paths),
            &base_url,
            bypass_proxy,
            main_key.as_deref(),
            force_refresh,
        ),
        cache.get_or_fetch_perf(&base_url, bypass_proxy, force_refresh),
        cache.get_or_fetch_aihot(&base_url, bypass_proxy, force_refresh)
    );

    let raw_body = match unified_outcome {
        UnifiedCatalogOutcome::Hit(snap) => snap.raw_body,
        UnifiedCatalogOutcome::Unauthorized(err) => return Err(err),
        UnifiedCatalogOutcome::Unavailable => {
            cache
                .get_or_fetch_pricing(
                    &base_url,
                    bypass_proxy,
                    force_refresh,
                    !force_refresh,
                )
                .await?
                .raw_body
        }
    };
    let mut resp = build_plaza_model_options(&raw_body, &perf);
    attach_aihot_ranks(&mut resp.models, &aihot);
    Ok(resp)
}

pub async fn fetch_client_models_for_ui(
    paths: &AppPaths,
    app_id: AppId,
) -> Result<ClientModelsResponse, String> {
    fetch_client_models_for_ui_with_refresh(paths, app_id, false).await
}

pub async fn fetch_client_models_for_ui_with_refresh(
    paths: &AppPaths,
    app_id: AppId,
    force_refresh: bool,
) -> Result<ClientModelsResponse, String> {
    if app_id == AppId::DshTako {
        return fetch_plaza_models_for_ui_with_refresh(paths, force_refresh).await;
    }

    let switch_state = read_switch_state(paths);
    let base_url = switch_state.normalized_base_url();
    let bypass_proxy = network::resolve_bypass_for_state(paths, &switch_state).await;
    let cache = shared_catalog_cache();

    let (is_v1beta, credential) = match app_id {
        AppId::DshTako => unreachable!(),
        AppId::Claude | AppId::Codex | AppId::WorkBuddy => {
            let api_key = read_main_api_key(paths).ok_or_else(|| {
                "未登录 Tako 账号或缺少 API Key，无法拉取模型列表".to_string()
            })?;
            (false, api_key)
        }
        AppId::Antigravity => {
            let agy_key = effective_agy_api_key(paths).ok_or_else(|| {
                "未登录 Tako 账号或缺少 Antigravity 专用 Key，无法拉取模型列表".to_string()
            })?;
            (true, agy_key)
        }
    };

    let (unified_outcome, perf, aihot) = tokio::join!(
        cache.get_or_fetch_unified_catalog(
            Some(paths),
            &base_url,
            bypass_proxy,
            Some(credential.as_str()),
            force_refresh,
        ),
        cache.get_or_fetch_perf(&base_url, bypass_proxy, force_refresh),
        cache.get_or_fetch_aihot(&base_url, bypass_proxy, force_refresh)
    );

    let upstream_list = cache.get_or_fetch_models_list(
        is_v1beta,
        &base_url,
        bypass_proxy,
        &credential,
        force_refresh,
    );
    let (json_body, pricing) = match unified_outcome {
        UnifiedCatalogOutcome::Hit(mut snap) if is_v1beta => {
            let listing = upstream_list.await?;
            add_antigravity_catalog_media(&snap.raw_body, &mut snap.parsed);
            (listing, snap.parsed)
        }
        UnifiedCatalogOutcome::Hit(snap) => {
            (synthesize_v1_models_from_unified_catalog(&snap.raw_body), snap.parsed)
        }
        UnifiedCatalogOutcome::Unauthorized(err) => return Err(err),
        UnifiedCatalogOutcome::Unavailable => {
            let (models_res, pricing_res) = tokio::join!(
                upstream_list,
                cache.get_or_fetch_pricing(
                    &base_url,
                    bypass_proxy,
                    force_refresh,
                    true,
                )
            );
            (
                models_res?,
                pricing_res.map(|s| s.parsed).unwrap_or_default(),
            )
        }
    };

    let simple_roster = simple_mode_roster_for_app(app_id, &pricing);
    let effective_filter = switch_state.effective_model_filter_with_catalog(
        app_id,
        pricing.client_presets.as_ref(),
        Some(&simple_roster),
    );

    let mut resp = match app_id {
        AppId::DshTako => unreachable!(),
        AppId::Claude => build_claude_model_options(&json_body, &pricing, &perf, &effective_filter),
        AppId::Codex => build_codex_model_options(&json_body, &pricing, &perf, &effective_filter),
        AppId::Antigravity => {
            build_antigravity_model_options(&json_body, &pricing, &perf, &effective_filter)
        }
        AppId::WorkBuddy => build_workbuddy_model_options(&json_body, &pricing, &perf, &effective_filter),
    };
    if switch_state.ui_mode == UiMode::Developer
        && switch_state.model_filters.for_app(app_id).mode == ModelFilterMode::Recommended
    {
        resp.filter.mode = ModelFilterMode::Recommended;
    }
    attach_aihot_ranks(&mut resp.models, &aihot);
    Ok(resp)
}

#[derive(Serialize, serde::Deserialize)]
struct AgyListing {
    body: Value,
    routes: SyntheticRoutes,
    ui_mode: UiMode,
    filter: ClientModelFilter,
    bypass_proxy: bool,
    #[serde(default)]
    max_context_window: Option<u64>,
    #[serde(default)]
    series_overrides: std::collections::BTreeMap<String, u64>,
    #[serde(default)]
    model_overrides: std::collections::BTreeMap<String, u64>,
}

fn agy_listing_path(paths: &AppPaths, base_url: &str, tag: &str) -> std::path::PathBuf {
    let bucket = crate::config::catalog_bucket_key(base_url, tag);
    paths.switch_dir().join(format!("agy-models-{bucket}.json"))
}

fn has_agy_models(body: &Value) -> bool {
    body["models"].as_array().is_some_and(|models| {
        models.iter().any(|model| model["name"].as_str().is_some_and(|name| !name.is_empty()))
    })
}

fn agy_discovery_path(paths: &AppPaths) -> std::path::PathBuf {
    paths.switch_dir().join("agy-discovery-ms")
}

pub(crate) fn last_agy_discovery_ms(paths: &AppPaths) -> Option<u64> {
    fs::read_to_string(agy_discovery_path(paths)).ok()?.trim().parse().ok()
}

pub(crate) async fn prepare_agy_discovery(paths: &AppPaths) -> Result<(), String> {
    ensure_gateway_service(paths)?;
    let response = shared_metadata_client(true)?
        .get(format!("{}{}", local_gateway_url(), AGY_MODELS_PATH))
        .timeout(MODELS_FETCH_TIMEOUT + Duration::from_secs(1))
        .send().await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|err| format!("Antigravity 模型目录暂不可用，请检查网关和密钥后重试：{err}"))?;
    if !response.json::<Value>().await.is_ok_and(|body| has_agy_models(&body)) {
        return Err("Antigravity 模型目录为空，请稍后重试".into());
    }
    Ok(())
}

async fn handle_models_list(
    state: Arc<ProxyState>,
    path_and_query: &str,
    incoming_headers: &hyper::HeaderMap,
) -> Response<ProxyBody> {
    let switch_state = read_switch_state(&state.paths);
    let base_url = switch_state.normalized_base_url();
    let effective_route =
        network::resolve_effective_route(&state.paths, &base_url, switch_state.proxy_mode).await;
    let bypass_proxy = effective_route.bypass_system_proxy();
    let target_url = format!("{base_url}{path_and_query}");
    let headers = build_upstream_headers(&state.paths, incoming_headers, ClientKind::Antigravity);
    let client = state
        .upstream_client_for_route(effective_route, &base_url)
        .await;
    let agy_key = effective_agy_api_key(&state.paths);

    let tag = credential_fingerprint(agy_key.as_deref().unwrap_or_default());
    let query = path_and_query.split_once('?').map_or("", |(_, query)| query);
    let discovery = matches!(query, "" | "pageSize=1000");
    let cache_path = (agy_key.is_some() && (discovery || path_and_query == AGY_MODELS_PATH))
        .then(|| agy_listing_path(&state.paths, &base_url, &tag));
    let cached = cache_path.as_ref().and_then(|path| {
        serde_json::from_slice::<AgyListing>(&fs::read(path).ok()?).ok()
    }).filter(|listing| listing.ui_mode == switch_state.ui_mode
        && listing.bypass_proxy == bypass_proxy
        && listing.max_context_window == switch_state.max_context_window
        && listing.series_overrides == switch_state.series_overrides
        && listing.model_overrides == switch_state.model_overrides
        && has_agy_models(&listing.body));
    let timeout = if cached.is_some() { Duration::from_secs(3) } else { MODELS_FETCH_TIMEOUT };
    let (upstream, pricing) = tokio::join!(
        async {
            let response = client.get(&target_url).headers(headers).timeout(timeout).send().await?;
            let status = response.status();
            let headers = response.headers().clone();
            Ok::<_, reqwest::Error>((status, headers, response.bytes().await))
        },
        tokio::time::timeout(timeout, get_pricing_cache(&state, &base_url, bypass_proxy, agy_key.as_deref()))
    );
    let pricing = pricing.unwrap_or_else(|_| {
        read_persisted_catalog_bucket(&state.paths, &base_url, &tag)
            .map(|bucket| parse_pricing_metadata(&bucket.body))
            .unwrap_or_default()
    });
    let denied = pricing.access_denied || matches!(upstream,
        Ok((StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN, _, _)));
    if denied {
        if let Some(path) = &cache_path {
            let _ = fs::remove_file(path);
        }
        *state.synthetic_routes.write().await = SyntheticRoutes::default();
        if pricing.access_denied {
            return json_error_response(StatusCode::FORBIDDEN, "无权读取模型目录");
        }
    }
    let roster = simple_mode_roster_for_app(AppId::Antigravity, &pricing);
    let filter = switch_state.effective_model_filter_with_catalog(
        AppId::Antigravity, pricing.client_presets.as_ref(), Some(&roster),
    );
    let mut listing = match &upstream {
        Ok((StatusCode::OK, _, Ok(bytes))) => serde_json::from_slice::<Value>(bytes).ok()
            .filter(|body| body["models"].is_array())
            .map(|body| {
                let (body, routes) = expand_models_catalog_with_context(
                    body,
                    &pricing,
                    Some(&filter),
                    |id| switch_state.context_preference(id),
                );
                AgyListing {
                    body,
                    routes,
                    ui_mode: switch_state.ui_mode,
                    filter: filter.clone(),
                    bypass_proxy,
                    max_context_window: switch_state.max_context_window,
                    series_overrides: switch_state.series_overrides.clone(),
                    model_overrides: switch_state.model_overrides.clone(),
                }
            }),
        _ => None,
    };
    if let Some(fresh) = listing.as_ref().filter(|fresh| has_agy_models(&fresh.body)) {
        if let Some(path) = &cache_path {
            if let Ok(bytes) = serde_json::to_vec(fresh) {
                let _ = write_atomic(path, &bytes, true);
            }
        }
    } else if let Some(previous) = cached.filter(|previous| !denied && previous.filter == filter) {
        listing = Some(previous);
    }
    if let Some(mut listing) = listing {
        listing.routes.scope = Some((base_url, tag));
        *state.synthetic_routes.write().await = listing.routes;
        if discovery && has_agy_models(&listing.body) {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            let _ = write_atomic(&agy_discovery_path(&state.paths), now.as_millis().to_string().as_bytes(), true);
        }
        return Response::builder()
            .header("content-type", "application/json; charset=utf-8")
            .body(full_body(listing.body.to_string()))
            .unwrap();
    }
    match upstream {
        Ok((status, headers, Ok(bytes))) if !status.is_success() => {
            copy_response_headers(&headers, Response::builder().status(status))
                .body(full_body(bytes)).unwrap()
        }
        _ => json_error_response(StatusCode::BAD_GATEWAY, "Antigravity 上游模型目录不可用"),
    }
}

async fn handle_model_info(
    state: Arc<ProxyState>,
    requested_model: &str,
    query: Option<&str>,
    incoming_headers: &hyper::HeaderMap,
) -> Response<ProxyBody> {
    let switch_state = read_switch_state(&state.paths);
    let base_url = switch_state.normalized_base_url();
    let effective_route =
        network::resolve_effective_route(&state.paths, &base_url, switch_state.proxy_mode).await;
    let bypass_proxy = effective_route.bypass_system_proxy();
    let agy_key = effective_agy_api_key(&state.paths);
    let pricing = get_pricing_cache(&state, &base_url, bypass_proxy, agy_key.as_deref()).await;
    if pricing.access_denied {
        return json_error_response(StatusCode::FORBIDDEN, "无权读取模型目录");
    }

    let mut target_model = requested_model.to_string();
    let mut synthetic_effort: Option<String> = None;
    if split_synthetic_model_id(requested_model).is_some() {
        let scope = (
            base_url.clone(),
            credential_fingerprint(agy_key.as_deref().unwrap_or_default()),
        );
        let needs_listing = if pricing.schema_version >= 2
            && !pricing
                .prices
                .contains_key(&requested_model.to_ascii_lowercase())
        {
            let routes = state.synthetic_routes.read().await;
            split_synthetic_model_id(requested_model).is_some_and(|(base, _)| {
                agy_google_chat(base, &pricing)
                    && (routes.scope.as_ref() != Some(&scope) || !routes.listed.contains(base))
            })
        } else {
            false
        };
        if needs_listing {
            let response =
                handle_models_list(Arc::clone(&state), AGY_MODELS_PATH, incoming_headers).await;
            if !response.status().is_success() {
                return response;
            }
        }
        let guard = state.synthetic_routes.read().await;
        let empty = SyntheticRoutes::default();
        let routes = if guard.scope.as_ref() == Some(&scope) {
            &*guard
        } else {
            &empty
        };
        if let Some(route) = resolve_synthetic_route(requested_model, routes, &pricing) {
            target_model = route.base_model;
            synthetic_effort = Some(route.effort);
        }
    }

    let upstream_path = match query {
        Some(q) if !q.is_empty() => format!("/v1beta/models/{target_model}?{q}"),
        _ => format!("/v1beta/models/{target_model}"),
    };
    let target_url = format!("{base_url}{upstream_path}");
    let headers = build_upstream_headers(&state.paths, incoming_headers, ClientKind::Antigravity);
    let client = state
        .upstream_client_for_route(effective_route, &base_url)
        .await;

    let resp = match client
        .get(&target_url)
        .headers(headers)
        .timeout(MODELS_FETCH_TIMEOUT)
        .send()
        .await
    {
        Ok(r) => r,
        Err(_) => return json_error_response(StatusCode::BAD_GATEWAY, "Antigravity 上游模型信息不可用"),
    };
    let status = resp.status();
    let resp_headers = resp.headers().clone();
    let bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(_) => return json_error_response(StatusCode::BAD_GATEWAY, "读取上游模型信息失败"),
    };
    if !status.is_success() {
        return copy_response_headers(&resp_headers, Response::builder().status(status))
            .body(full_body(bytes))
            .unwrap();
    }

    let Ok(mut body) = serde_json::from_slice::<Value>(&bytes) else {
        return copy_response_headers(&resp_headers, Response::builder().status(status))
            .body(full_body(bytes))
            .unwrap();
    };
    if let Some(obj) = body.as_object_mut() {
        let base_id = target_model.as_str();
        let upstream_limit = obj
            .get("inputTokenLimit")
            .and_then(Value::as_u64)
            .filter(|&n| n > 0);
        if let Some(limit) = resolve_antigravity_input_token_limit(
            base_id,
            upstream_limit,
            &pricing,
            switch_state.context_preference(base_id),
        ) {
            obj.insert("inputTokenLimit".to_string(), json!(limit));
        }
        if let Some(effort) = synthetic_effort {
            obj.insert(
                "name".to_string(),
                Value::String(format!("models/{requested_model}")),
            );
            obj.insert("thinking".to_string(), Value::Bool(true));
            obj.remove("supportedEffortLevels");
            let base_display = obj
                .get("displayName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(base_id)
                .to_string();
            obj.insert(
                "displayName".to_string(),
                Value::String(format!("{base_display} ({})", effort_label(&effort))),
            );
        }
    }

    Response::builder()
        .status(status)
        .header("content-type", "application/json; charset=utf-8")
        .body(full_body(body.to_string()))
        .unwrap()
}

async fn handle_codex_models(
    state: Arc<ProxyState>,
    incoming_headers: &hyper::HeaderMap,
) -> Response<ProxyBody> {
    let switch_state = read_switch_state(&state.paths);
    let base_url = switch_state.normalized_base_url();
    let effective_route =
        network::resolve_effective_route(&state.paths, &base_url, switch_state.proxy_mode).await;
    let bypass_proxy = effective_route.bypass_system_proxy();
    let target_url = format!("{base_url}/v1/models");
    let headers = build_upstream_headers(&state.paths, incoming_headers, ClientKind::Codex);
    let client = state
        .upstream_client_for_route(effective_route, &base_url)
        .await;

    let main_key = read_main_api_key(&state.paths);

    let (upstream_res, pricing, cached_mm) = tokio::join!(
        async {
            let first = client.get(&target_url).headers(headers.clone()).send().await;
            match first {
                Ok(r) => Ok(r),
                Err(err)
                    if switch_state.proxy_mode == ProxyMode::Auto
                        && network::is_idempotent_transport_retryable_error(&err) =>
                {
                    if let Some(alt) = network::note_route_failure_and_fallback(
                        &state.paths,
                        &base_url,
                        switch_state.proxy_mode,
                        effective_route,
                    )
                    .await
                    {
                        let alt_client = state.upstream_client_for_route(alt, &base_url).await;
                        alt_client.get(&target_url).headers(headers).send().await
                    } else {
                        Err(err)
                    }
                }
                Err(err) => Err(err),
            }
        },
        get_pricing_cache(&state, &base_url, bypass_proxy, main_key.as_deref()),
        get_codex_model_messages(&state)
    );

    let resp = match upstream_res {
        Ok(r) => r,
        Err(err) => {
            return json_error_response(
                StatusCode::BAD_GATEWAY,
                &format!("获取 Codex 上游模型列表失败: {err}"),
            );
        }
    };

    let status = StatusCode::from_u16(resp.status().as_u16())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let resp_headers = resp.headers().clone();
    let bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(err) => {
            return json_error_response(
                StatusCode::BAD_GATEWAY,
                &format!("读取 Codex 上游模型列表失败: {err}"),
            );
        }
    };

    if status == StatusCode::OK {
        if let Ok(json_body) = serde_json::from_slice::<Value>(&bytes) {
            if json_body.get("data").and_then(Value::as_array).is_some() {
                let mut full_catalog = build_codex_catalog_with_preferences(
                    &json_body,
                    &pricing,
                    cached_mm.as_ref(),
                    |id| switch_state.context_preference(id),
                );
                // rows served live feed the same client catalog cache as the
                // file-based catalogs — give gpt rows the official
                // instructions here too, so Harness behavior does not depend
                // on which path populated the cache
                if let Some(rows) = full_catalog
                    .get_mut("models")
                    .and_then(Value::as_array_mut)
                {
                    let table = load_official_codex_instructions(&state.paths);
                    apply_official_base_instructions(rows, &table);
                }
                let codex_roster = simple_mode_roster_for_app(AppId::Codex, &pricing);
                let codex_filter = switch_state.effective_model_filter_with_catalog(
                    AppId::Codex,
                    pricing.client_presets.as_ref(),
                    Some(&codex_roster),
                );
                let catalog = filter_codex_models_catalog(&full_catalog, &codex_filter);
                if let Ok(out_bytes) = serde_json::to_vec(&catalog) {
                    return Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/json; charset=utf-8")
                        .body(full_body(out_bytes))
                        .unwrap_or_else(|_| {
                            json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "build response failed")
                        });
                }
            }
        }
    }

    let builder = copy_response_headers(&resp_headers, Response::builder().status(status));
    builder
        .body(full_body(bytes))
        .unwrap_or_else(|_| json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "build response failed"))
}

async fn handle_claude_models(
    state: Arc<ProxyState>,
    incoming_headers: &hyper::HeaderMap,
) -> Response<ProxyBody> {
    let switch_state = read_switch_state(&state.paths);
    let base_url = switch_state.normalized_base_url();
    let effective_route =
        network::resolve_effective_route(&state.paths, &base_url, switch_state.proxy_mode).await;
    let bypass_proxy = effective_route.bypass_system_proxy();
    let target_url = format!("{base_url}/v1/models");
    let headers = build_upstream_headers(&state.paths, incoming_headers, ClientKind::Claude);
    let client = state
        .upstream_client_for_route(effective_route, &base_url)
        .await;
    let main_key = read_main_api_key(&state.paths);

    let (upstream_res, pricing) = tokio::join!(
        async {
            let first = client.get(&target_url).headers(headers.clone()).send().await;
            match first {
                Ok(r) => Ok(r),
                Err(err)
                    if switch_state.proxy_mode == ProxyMode::Auto
                        && network::is_idempotent_transport_retryable_error(&err) =>
                {
                    if let Some(alt) = network::note_route_failure_and_fallback(
                        &state.paths,
                        &base_url,
                        switch_state.proxy_mode,
                        effective_route,
                    )
                    .await
                    {
                        let alt_client = state.upstream_client_for_route(alt, &base_url).await;
                        alt_client.get(&target_url).headers(headers).send().await
                    } else {
                        Err(err)
                    }
                }
                Err(err) => Err(err),
            }
        },
        get_pricing_cache(&state, &base_url, bypass_proxy, main_key.as_deref())
    );

    let resp = match upstream_res {
        Ok(r) => r,
        Err(err) => {
            return json_error_response(
                StatusCode::BAD_GATEWAY,
                &format!("获取 Claude 上游模型列表失败: {err}"),
            );
        }
    };

    let status = StatusCode::from_u16(resp.status().as_u16())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let resp_headers = resp.headers().clone();
    let bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(err) => {
            return json_error_response(
                StatusCode::BAD_GATEWAY,
                &format!("读取 Claude 上游模型列表失败: {err}"),
            );
        }
    };

    if status == StatusCode::OK {
        if let Ok(json_body) = serde_json::from_slice::<Value>(&bytes) {
            if json_body.get("data").and_then(Value::as_array).is_some() {
                let full_catalog = build_claude_catalog_with_preferences(
                    &json_body,
                    &pricing,
                    |id| switch_state.context_preference(id),
                );
                let claude_roster = simple_mode_roster_for_app(AppId::Claude, &pricing);
                let claude_filter = switch_state.effective_model_filter_with_catalog(
                    AppId::Claude,
                    pricing.client_presets.as_ref(),
                    Some(&claude_roster),
                );
                let local_subagent =
                    crate::adapters::claude::ClaudeAdapter::read_claude_local_subagent_config(
                        &state.paths,
                    );
                let required_ids = local_subagent.referenced_model_ids();
                let ensure_haiku_tier = switch_state.ui_mode == crate::config::UiMode::Simple
                    || switch_state.model_filters.claude.mode != ModelFilterMode::Custom;
                let filtered = filter_claude_models_catalog_with_options(
                    &full_catalog,
                    &claude_filter,
                    &required_ids,
                    ensure_haiku_tier,
                );
                let catalog = encode_claude_models_response_wire_ids(filtered);
                if let Ok(out_bytes) = serde_json::to_vec(&catalog) {
                    return Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/json; charset=utf-8")
                        .body(full_body(out_bytes))
                        .unwrap_or_else(|_| {
                            json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "build response failed")
                        });
                }
            }
        }
    }

    let builder = copy_response_headers(&resp_headers, Response::builder().status(status));
    builder
        .body(full_body(bytes))
        .unwrap_or_else(|_| json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "build response failed"))
}

fn strip_route_prefix(path_and_query: &str, prefix: &str) -> String {
    let rest = path_and_query.strip_prefix(prefix).unwrap_or(path_and_query);
    if rest.is_empty() {
        "/".to_string()
    } else if rest.starts_with('?') {
        format!("/{rest}")
    } else {
        rest.to_string()
    }
}

/// In fusion mode, a request body whose top-level `model` carries the
/// `tako-` prefix is routed to Tako. Returns the rewritten body with the
/// prefix stripped, or `None` when the request belongs to OpenAI Official
/// (no prefix, non-JSON, or no model field). Never fails: malformed bodies
/// stay on the official route so we never silently re-bill to Tako.
pub fn strip_tako_model_prefix(body: &[u8]) -> Option<Vec<u8>> {
    let mut val: Value = serde_json::from_slice(body).ok()?;
    let obj = val.as_object_mut()?;
    let model = obj.get("model")?.as_str()?;
    let stripped = model.strip_prefix(TAKO_MODEL_PREFIX)?;
    if stripped.trim().is_empty() {
        return None;
    }
    obj.insert(
        "model".to_string(),
        Value::String(stripped.to_string()),
    );
    serde_json::to_vec(&val).ok()
}

/// Decompresses a `zstd` or `gzip` request body (as sent by modern Codex
/// clients with `enable_request_compression`) so fusion routing can inspect
/// and rewrite `"model"`. Returns `None` if decompression fails.
fn decode_request_body_for_inspection<'a>(
    headers: &hyper::HeaderMap,
    body: &'a [u8],
) -> Option<std::borrow::Cow<'a, [u8]>> {
    use std::io::Read;

    let encoding = headers
        .get(hyper::header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_ascii_lowercase());
    match encoding.as_deref() {
        None | Some("") | Some("identity") => Some(std::borrow::Cow::Borrowed(body)),
        Some("zstd") => {
            let mut decoder = ruzstd::StreamingDecoder::new(body).ok()?;
            let mut out = Vec::new();
            decoder.read_to_end(&mut out).ok()?;
            Some(std::borrow::Cow::Owned(out))
        }
        Some("gzip") | Some("x-gzip") => {
            let mut decoder = flate2::read::GzDecoder::new(body);
            let mut out = Vec::new();
            decoder.read_to_end(&mut out).ok()?;
            Some(std::borrow::Cow::Owned(out))
        }
        _ => None,
    }
}

/// Inspects a fusion-mode Codex request body (decompressing `zstd`/`gzip` when
/// `Content-Encoding` is set) and strips the `tako-` prefix if present.
/// Always returns uncompressed JSON bytes when rewritten, so callers MUST strip
/// `Content-Encoding` on the outbound upstream request.
pub fn strip_tako_model_prefix_for_request(
    headers: &hyper::HeaderMap,
    body: &[u8],
) -> Option<Vec<u8>> {
    let decoded = decode_request_body_for_inspection(headers, body)?;
    strip_tako_model_prefix(decoded.as_ref())
}

/// Map a local `/codex/v1/...` path onto the official backend path. The
/// official ChatGPT Codex backend has no `/v1` segment, so it is stripped;
/// the query string is preserved verbatim.
pub fn map_codex_official_path(path_and_query: &str) -> String {
    let (path, query) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, format!("?{q}")),
        None => (path_and_query, String::new()),
    };
    let mapped = if path == "/v1" {
        "/".to_string()
    } else if let Some(rest) = path.strip_prefix("/v1/") {
        format!("/{rest}")
    } else {
        path.to_string()
    };
    format!("{mapped}{query}")
}

/// Display prefix stamped on the `display_name` of Tako-provided fusion rows
/// so users can tell Tako-routed entries apart from official ones in the
/// Codex model picker (routing never looks at the display name, only the
/// `tako-` slug prefix).
pub const TAKO_DISPLAY_PREFIX: &str = "[Tako] ";

fn strip_tako_display_prefix(name: &str) -> &str {
    name.strip_prefix(TAKO_DISPLAY_PREFIX).unwrap_or(name)
}

fn ensure_tako_display_prefix(obj: &mut Map<String, Value>) {
    let existing = obj
        .get("display_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let base = strip_tako_display_prefix(&existing);
    let prefixed = if base.is_empty() {
        TAKO_DISPLAY_PREFIX.trim_end().to_string()
    } else {
        format!("{TAKO_DISPLAY_PREFIX}{base}")
    };
    obj.insert("display_name".to_string(), Value::String(prefixed));
}

/// Rows served by `build_codex_models_catalog` always carry our synthesized
/// one-line instructions template, which never appears in genuine official
/// rows. However, the Codex client may strip or omit `base_instructions` when
/// writing `models_cache.json` on disk (observed in production caches), while
/// preserving our localized ` · <tier>` price-tier description suffix. Any
/// unprefixed cache row matching either fingerprint is a ghost of a model the
/// client cached while running in full-Tako mode (where `/codex/models` is
/// served unprefixed); in fusion such a slug would be mis-routed to the
/// official upstream and fail, so it must not enter the official section.
fn is_tako_price_tier_description(desc: &str) -> bool {
    const TIER_SUFFIXES: [&str; 4] = [" · 免费", " · 便宜", " · 适中", " · 贵"];
    let trimmed = desc.trim();
    TIER_SUFFIXES.iter().any(|suffix| trimmed.ends_with(suffix))
}

fn contains_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(c, '\u{4e00}'..='\u{9fff}' | '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ffef}')
    })
}

fn is_synthesized_codex_base_instructions(s: &str) -> bool {
    let trimmed = s.trim();
    trimmed == DEFAULT_CODEX_BASE_INSTRUCTIONS
        || trimmed == LEGACY_V2_CODEX_BASE_INSTRUCTIONS
        || trimmed == LEGACY_DEFAULT_CODEX_BASE_INSTRUCTIONS
}

fn is_tako_template_row(row: &Value) -> bool {
    if row
        .get("base_instructions")
        .and_then(Value::as_str)
        .is_some_and(is_synthesized_codex_base_instructions)
    {
        return true;
    }
    let Some(desc) = row.get("description").and_then(Value::as_str) else {
        return false;
    };
    // The Codex client may strip `base_instructions` when writing
    // `models_cache.json`, so the description is the only surviving signal.
    // Our synthesized descriptions always carry localized Chinese copy (the
    // curated roster text and/or the ` · <tier>` price suffix), while genuine
    // official catalog descriptions are written in English — treat any CJK
    // description as a ghost fingerprint in addition to the tier suffix.
    is_tako_price_tier_description(desc) || contains_cjk(desc)
}

/// Version series of a native Codex slug: `gpt-5.1-codex-max` → `[5,1]`,
/// `gpt-5` → `[5]`. Only leading dotted digits count; codenames suffixes
/// (`-codex`, `-max`, `-sol`, ...) never contribute. Non-gpt slugs and slugs
/// without a digit series return `None`.
fn codex_gpt_series(slug: &str) -> Option<Vec<u64>> {
    let rest = slug.trim().to_ascii_lowercase();
    let rest = rest.strip_prefix("gpt-")?;
    let mut series = Vec::new();
    let mut num: Option<u64> = None;
    for ch in rest.chars() {
        match ch {
            '0'..='9' => {
                num = Some(num.unwrap_or(0) * 10 + (ch as u64 - '0' as u64));
            }
            '.' => {
                if let Some(n) = num.take() {
                    series.push(n);
                }
            }
            _ => break,
        }
    }
    if let Some(n) = num {
        series.push(n);
    }
    if series.is_empty() {
        None
    } else {
        Some(series)
    }
}

#[derive(Default)]
struct OfficialInstructionsTable {
    /// series key (e.g. `[5,1]`) → official instructions
    by_series: std::collections::HashMap<Vec<u64>, String>,
    /// instructions of the newest official gpt-* row (any series)
    newest: Option<(Vec<u64>, String)>,
}

/// Harvest official `base_instructions` for native `gpt-*` rows from the
/// client-owned `models_cache.json` (captured while logged in officially).
/// Rows bearing our synthesized template or already merged `tako-` artifacts
/// are skipped so a fusion-mode cache round-trip never re-imports our own
/// instructions as "official". Missing/invalid files yield an empty table —
/// callers fall back to the static default.
fn load_official_codex_instructions(paths: &AppPaths) -> OfficialInstructionsTable {
    let mut table = OfficialInstructionsTable::default();
    let cache_path = paths.codex_dir.join("models_cache.json");
    let Ok(bytes) = fs::read(&cache_path) else {
        return table;
    };
    let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
        return table;
    };
    let Some(models) = val.get("models").and_then(Value::as_array) else {
        return table;
    };
    for row in models {
        let Some(slug) = row.get("slug").and_then(Value::as_str) else {
            continue;
        };
        if slug.trim().to_ascii_lowercase().starts_with(TAKO_MODEL_PREFIX)
            || is_tako_template_row(row)
        {
            continue;
        }
        let Some(instr) = row
            .get("base_instructions")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !is_synthesized_codex_base_instructions(s))
        else {
            continue;
        };
        let Some(series) = codex_gpt_series(slug) else {
            continue;
        };
        harvest_official_instructions_row(&mut table, series, instr);
    }
    // Fallback donor: the genuine official rows inside the merged catalog file
    // we previously wrote. The Codex client sometimes strips
    // `base_instructions` when re-writing `models_cache.json`, which would
    // silently drain the donor table on the next refresh; the merged file
    // preserves the verbatim official rows across rounds, and its artifact
    // rows are either `tako-` prefixed or fingerprinted out above.
    if table.newest.is_none() {
        for catalog_path in [
            crate::adapters::codex::CodexAdapter::fusion_catalog_path(paths),
            crate::adapters::codex::CodexAdapter::managed_catalog_path(paths),
        ] {
            let Ok(bytes) = fs::read(&catalog_path) else {
                continue;
            };
            let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            let Some(models) = val.get("models").and_then(Value::as_array) else {
                continue;
            };
            for row in models {
                let Some(slug) = row.get("slug").and_then(Value::as_str) else {
                    continue;
                };
                if slug.trim().to_ascii_lowercase().starts_with(TAKO_MODEL_PREFIX)
                    || is_tako_template_row(row)
                {
                    continue;
                }
                let Some(instr) = row
                    .get("base_instructions")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !is_synthesized_codex_base_instructions(s))
                else {
                    continue;
                };
                let Some(series) = codex_gpt_series(slug) else {
                    continue;
                };
                harvest_official_instructions_row(&mut table, series, instr);
            }
        }
    }
    table
}

fn harvest_official_instructions_row(
    table: &mut OfficialInstructionsTable,
    series: Vec<u64>,
    instr: &str,
) {
    if !table.by_series.contains_key(&series) {
        table.by_series.insert(series.clone(), instr.to_string());
    }
    let is_newer = match &table.newest {
        None => true,
        Some((best, _)) => series > *best,
    };
    if is_newer {
        table.newest = Some((series, instr.to_string()));
    }
}

/// Pick official base instructions for a Tako proxy row: exact series match
/// first (`gpt-5.1-*` rows inherit the `gpt-5.1` official instructions), then
/// the newest official series as a close cousin. Rows without an official
/// donor (non-gpt models, or an absent cache) keep the static default.
fn official_or_default_instructions(table: &OfficialInstructionsTable, slug: &str) -> String {
    if let Some(series) = codex_gpt_series(slug) {
        if let Some(instr) = table.by_series.get(&series) {
            return instr.clone();
        }
        if let Some((_, instr)) = &table.newest {
            return instr.clone();
        }
    }
    DEFAULT_CODEX_BASE_INSTRUCTIONS.to_string()
}

/// Rewrite synthesized catalog rows so `gpt-*` models inherit the official
/// instructions captured in the local `models_cache.json` instead of the
/// frozen one-line template. Only rows still carrying the template (i.e. rows
/// built by `build_codex_models_catalog`) are touched; genuine official rows
/// merged in fusion mode keep their own instructions verbatim.
fn apply_official_base_instructions(rows: &mut [Value], table: &OfficialInstructionsTable) {
    if table.newest.is_none() && table.by_series.is_empty() {
        return;
    }
    for row in rows.iter_mut() {
        let Some(obj) = row.as_object_mut() else {
            continue;
        };
        let still_template = obj
            .get("base_instructions")
            .and_then(Value::as_str)
            .is_some_and(is_synthesized_codex_base_instructions);
        if !still_template {
            continue;
        }
        let slug = obj
            .get("slug")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let slug = slug.trim_start_matches(TAKO_MODEL_PREFIX);
        let picked = official_or_default_instructions(table, slug);
        if !is_synthesized_codex_base_instructions(&picked) {
            obj.insert("base_instructions".to_string(), Value::String(picked));
        }
    }
}

/// Merge the official catalog rows (from Codex's own `models_cache.json`,
/// captured while logged in officially) with the Tako catalog rows produced
/// by `build_codex_models_catalog`. Official rows come first; Tako rows are
/// re-slugged with the `tako-` prefix and their `display_name` is stamped
/// with `[Tako] `. Proxy-routed (`tako-` prefixed) rows are pinned to the
/// classic v1 sub-agent protocol so cross-provider tasks never hit the
/// encrypted v2 path; genuine official rows keep the upstream-declared v2
/// protocol since their traffic passes through to the official backend.
///
/// Dedup invariants: `models_cache.json` is written by the Codex client and
/// — in fusion mode — caches a copy of our own merged catalog, so feeding it
/// back wholesale duplicates every `tako-` row on the next refresh. Cache
/// rows already carrying the `tako-` prefix are therefore treated as our own
/// artifacts: they never enter the official section, and are only used as a
/// fallback when no fresh upstream merge is supplied. Unprefixed rows
/// bearing our template fingerprint (cached during full-Tako mode) are
/// dropped entirely: in fusion they would route to the official upstream
/// and fail. The merged output never contains two rows with the same slug,
/// no matter how often it is regenerated. `tako_rows` may be `None` (Tako
/// upstream unreachable): official rows still ship so the picker is never
/// empty.
pub fn build_fusion_merged_catalog(paths: &AppPaths, tako_catalog: Option<&Value>) -> Value {
    build_fusion_merged_catalog_with_official(paths, None, tako_catalog)
}

fn collect_official_rows_from_value(
    val: &Value,
    rows: &mut Vec<Value>,
    seen_slugs: &mut HashSet<String>,
    cached_tako_rows: &mut Vec<Value>,
    collect_cached_tako: bool,
) {
    let Some(models) = val.get("models").and_then(Value::as_array) else {
        return;
    };
    for row in models {
        let slug = row
            .get("slug")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if slug.starts_with(TAKO_MODEL_PREFIX) {
            if collect_cached_tako {
                cached_tako_rows.push(row.clone());
            }
            continue;
        }
        if is_tako_template_row(row) {
            continue;
        }
        if slug.is_empty() || !seen_slugs.insert(slug) {
            continue;
        }
        rows.push(row.clone());
    }
}

pub fn build_fusion_merged_catalog_with_official(
    paths: &AppPaths,
    official_catalog: Option<&Value>,
    tako_catalog: Option<&Value>,
) -> Value {
    let mut rows: Vec<Value> = Vec::new();
    let mut seen_slugs: HashSet<String> = HashSet::new();
    let mut cached_tako_rows: Vec<Value> = Vec::new();

    if let Some(official) = official_catalog {
        collect_official_rows_from_value(
            official,
            &mut rows,
            &mut seen_slugs,
            &mut cached_tako_rows,
            false,
        );
    }

    let cache_path = paths.codex_dir.join("models_cache.json");
    if let Ok(bytes) = fs::read(&cache_path) {
        if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
            collect_official_rows_from_value(
                &val,
                &mut rows,
                &mut seen_slugs,
                &mut cached_tako_rows,
                true,
            );
        }
    }

    // If neither live official fetch nor models_cache.json yielded any official
    // rows (e.g. transient network/401 error after models_cache.json was
    // sanitized), preserve existing official rows from the current merged
    // catalog on disk so official models never vanish unexpectedly.
    if rows.is_empty() {
        let existing_catalog_path =
            crate::adapters::codex::CodexAdapter::fusion_catalog_path(paths);
        if let Ok(bytes) = fs::read(&existing_catalog_path) {
            if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
                collect_official_rows_from_value(
                    &val,
                    &mut rows,
                    &mut seen_slugs,
                    &mut cached_tako_rows,
                    false,
                );
            }
        }
    }

    if let Some(catalog) = tako_catalog {
        if let Some(models) = catalog.get("models").and_then(Value::as_array) {
            for row in models {
                let mut obj = match row.as_object().cloned() {
                    Some(o) => o,
                    None => continue,
                };
                let base_slug = obj
                    .get("slug")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .trim_start_matches(TAKO_MODEL_PREFIX)
                    .to_string();
                if base_slug.is_empty() {
                    continue;
                }
                let slug = format!("{TAKO_MODEL_PREFIX}{base_slug}");
                if !seen_slugs.insert(slug.to_ascii_lowercase()) {
                    continue;
                }
                obj.insert("slug".to_string(), Value::String(slug));
                ensure_tako_display_prefix(&mut obj);
                rows.push(Value::Object(obj));
            }
        }
    } else {
        // No fresh upstream rows: keep the previously merged Tako rows (still
        // deduplicated and re-normalized) so a transient outage cannot empty
        // the Tako half of the picker.
        for row in cached_tako_rows {
            let mut obj = match row.as_object().cloned() {
                Some(o) => o,
                None => continue,
            };
            let slug = obj
                .get("slug")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if slug.is_empty() || !seen_slugs.insert(slug.to_ascii_lowercase()) {
                continue;
            }
            obj.insert("slug".to_string(), Value::String(slug));
            ensure_tako_display_prefix(&mut obj);
            rows.push(Value::Object(obj));
        }
    }

    let official_instructions = load_official_codex_instructions(paths);
    apply_official_base_instructions(&mut rows, &official_instructions);
    finalize_local_catalog_rows(&mut rows);
    json!({ "models": rows })
}

/// Remove rows from the client-owned `models_cache.json` that are provably
/// Tako artifacts: slugs carrying the `tako-` fusion prefix or rows built
/// from our synthesized template. Without this cleanup, a client that unions
/// the cache with the fusion catalog file would keep showing artifact rows
/// twice (or once but mis-routed to the official upstream). Genuine official
/// rows are never touched. No-op when the file is absent, invalid or already
/// clean; failures are swallowed so a racy client rewrite cannot break the
/// catalog refresh.
pub fn sanitize_codex_models_cache(paths: &AppPaths) {
    let cache_path = paths.codex_dir.join("models_cache.json");
    let Ok(bytes) = fs::read(&cache_path) else {
        return;
    };
    let Ok(mut val) = serde_json::from_slice::<Value>(&bytes) else {
        return;
    };
    let Some(models) = val.get_mut("models").and_then(Value::as_array_mut) else {
        return;
    };
    let before = models.len();
    models.retain(|row| {
        let slug = row
            .get("slug")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        !slug.starts_with(TAKO_MODEL_PREFIX) && !is_tako_template_row(row)
    });
    if models.len() == before {
        return;
    }
    if let Ok(out) = serde_json::to_vec_pretty(&val) {
        let _ = write_atomic(&cache_path, &out, false);
    }
}

fn read_codex_chatgpt_auth(paths: &AppPaths) -> Option<(String, Option<String>)> {
    let parse_auth = |bytes: &[u8]| -> Option<(String, Option<String>)> {
        let val: Value = serde_json::from_slice(bytes).ok()?;
        if val.get("auth_mode").and_then(Value::as_str) != Some("chatgpt") {
            return None;
        }
        let tokens = val.get("tokens")?.as_object()?;
        let access_token = tokens
            .get("access_token")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())?
            .to_string();
        let account_id = tokens
            .get("account_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Some((access_token, account_id))
    };

    let live_path = paths.codex_dir.join("auth.json");
    if let Ok(bytes) = fs::read(&live_path) {
        if let Some(auth) = parse_auth(&bytes) {
            return Some(auth);
        }
    }
    if let Some(backup) = crate::config::read_backup(paths, "codex", "auth.json") {
        if let Some(auth) = parse_auth(&backup) {
            return Some(auth);
        }
    }
    None
}

async fn fetch_codex_official_models(
    paths: &AppPaths,
    bypass_system_proxy: bool,
) -> Option<Value> {
    if paths.is_test {
        return None;
    }
    let (access_token, account_id) = read_codex_chatgpt_auth(paths)?;
    let client = shared_metadata_client(bypass_system_proxy).ok()?;
    let url = format!("{CODEX_OFFICIAL_UPSTREAM_BASE}/models?client_version=1.0.0");
    let mut req = client
        .get(&url)
        .timeout(Duration::from_secs(10))
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {access_token}"))
        .header(reqwest::header::USER_AGENT, "codex_cli_rs/1.0.0")
        .header(reqwest::header::ACCEPT, "application/json");
    if let Some(acct) = account_id {
        req = req.header("ChatGPT-Account-Id", acct);
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: Value = resp.json().await.ok()?;
    let has_models = val
        .get("models")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty());
    if has_models {
        Some(val)
    } else {
        None
    }
}

pub(crate) fn migrate_codex_fusion_model_in_doc(
    doc: &mut toml_edit::DocumentMut,
    merged_catalog: &Value,
) -> bool {
    let Some(current_model) = doc
        .get("model")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return false;
    };
    if current_model
        .to_ascii_lowercase()
        .starts_with(TAKO_MODEL_PREFIX)
    {
        return false;
    }
    let Some(models) = merged_catalog.get("models").and_then(Value::as_array) else {
        return false;
    };
    let current_lower = current_model.to_ascii_lowercase();
    let exists_verbatim = models.iter().any(|r| {
        r.get("slug")
            .and_then(Value::as_str)
            .is_some_and(|s| s.trim().to_ascii_lowercase() == current_lower)
    });
    if exists_verbatim {
        return false;
    }
    let prefixed = format!("{TAKO_MODEL_PREFIX}{current_model}");
    let prefixed_lower = prefixed.to_ascii_lowercase();
    let exists_prefixed = models.iter().any(|r| {
        r.get("slug")
            .and_then(Value::as_str)
            .is_some_and(|s| s.trim().to_ascii_lowercase() == prefixed_lower)
    });
    if exists_prefixed {
        doc["model"] = toml_edit::value(prefixed);
        return true;
    }
    false
}

fn migrate_codex_fusion_active_model(paths: &AppPaths, merged_catalog: &Value) {
    if !crate::adapters::codex::CodexAdapter::is_fusion_active(paths) {
        return;
    }
    if !paths.is_test && get_adapter(AppId::Codex).is_running(paths) {
        return;
    }
    let config_path = paths.codex_dir.join("config.toml");
    let Ok(raw) = fs::read_to_string(&config_path) else {
        return;
    };
    let Ok(mut doc) = raw.parse::<toml_edit::DocumentMut>() else {
        return;
    };
    if migrate_codex_fusion_model_in_doc(&mut doc, merged_catalog) {
        let _ = write_atomic(&config_path, doc.to_string().as_bytes(), false);
    }
}

/// Post-process codex catalog rows for local-file consumption: pin proxy-routed
/// rows to the classic v1 sub-agent protocol, disable websocket preference
/// (the local proxy only serves HTTP SSE) and renumber priorities. Shared by
/// the fusion merged catalog and the full-managed catalog.
///
/// Rows served by the local proxy (`tako-` prefixed fusion rows and every row
/// of the managed catalog) must stay on v1: the v2 sub-agent protocol encrypts
/// cross-thread traffic through the upstream account and cannot be decrypted
/// when the traffic actually goes to a third-party provider, which is exactly
/// what broke in production. Genuine official rows in fusion mode keep the
/// upstream-declared v2 protocol: their traffic passes through to the official
/// backend unchanged, so v2 keeps working as if Tako Switch were not there.
fn finalize_local_catalog_rows(rows: &mut [Value]) {
    finalize_local_catalog_rows_impl(rows, false);
}

/// Normalize a modality list against the Codex client schema. `InputModality`
/// is a strict enum (`text` / `image` / `audio`), so any extra value the
/// upstream pricing feed carries (`pdf`, `video`, vendor extensions) must be
/// dropped here — a single unknown variant makes the client reject the whole
/// catalog. Entries are lowercased, deduplicated in first-seen order, and
/// always at least `["text"]`.
fn codex_input_modalities_whitelist(mods: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in mods {
        let norm = m.trim().to_ascii_lowercase();
        if matches!(norm.as_str(), "text" | "image" | "audio") && !out.iter().any(|x| x == &norm) {
            out.push(norm);
        }
    }
    if !out.iter().any(|x| x == "text") {
        out.insert(0, "text".to_string());
    }
    out
}

/// Whitelist the `input_modalities` field of one catalog row in place, for
/// rows recovered from on-disk catalog files that may predate the whitelist
/// (or were poisoned while it was missing). Operates on raw JSON arrays so
/// both freshly built and previously persisted rows end up schema-clean.
fn normalize_codex_row_input_modalities(obj: &mut Map<String, Value>) {
    let raw: Vec<String> = obj
        .get("input_modalities")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let filtered = codex_input_modalities_whitelist(&raw);
    obj.insert(
        "input_modalities".to_string(),
        json!(filtered),
    );
}

fn finalize_local_catalog_rows_impl(rows: &mut [Value], all_proxied: bool) {
    for (idx, row) in rows.iter_mut().enumerate() {
        if let Some(obj) = row.as_object_mut() {
            let proxied = all_proxied
                || obj
                    .get("slug")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase().starts_with(TAKO_MODEL_PREFIX))
                    .unwrap_or(true);
            let multi_agent = if proxied { "v1" } else { "v2" };
            obj.insert(
                "multi_agent_version".to_string(),
                Value::String(multi_agent.to_string()),
            );
            obj.insert("prefer_websockets".to_string(), Value::Bool(false));
            obj.insert("priority".to_string(), json!(idx as i64 + 1));
            normalize_codex_row_input_modalities(obj);
        }
    }
}

/// Build the full-managed catalog: unprefixed Tako rows only (no official
/// section, no `tako-` prefix, no `[Tako]` display badge). Falls back to rows
/// already on disk when no fresh upstream catalog is supplied, so a transient
/// outage cannot empty the picker.
pub fn build_codex_managed_catalog(paths: &AppPaths, tako_catalog: Option<&Value>) -> Value {
    let mut rows: Vec<Value> = Vec::new();
    let mut seen_slugs: HashSet<String> = HashSet::new();

    let push_rows = |catalog: &Value, rows: &mut Vec<Value>, seen: &mut HashSet<String>| {
        let Some(models) = catalog.get("models").and_then(Value::as_array) else {
            return;
        };
        for row in models {
            let mut obj = match row.as_object().cloned() {
                Some(o) => o,
                None => continue,
            };
            let slug = obj
                .get("slug")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .trim_start_matches(TAKO_MODEL_PREFIX)
                .to_string();
            if slug.is_empty() || !seen.insert(slug.to_ascii_lowercase()) {
                continue;
            }
            obj.insert("slug".to_string(), Value::String(slug));
            if let Some(name) = obj.get("display_name").and_then(Value::as_str).map(str::to_string) {
                let stripped = strip_tako_display_prefix(&name).to_string();
                obj.insert("display_name".to_string(), Value::String(stripped));
            }
            rows.push(Value::Object(obj));
        }
    };

    if let Some(catalog) = tako_catalog {
        push_rows(catalog, &mut rows, &mut seen_slugs);
    } else {
        let existing = crate::adapters::codex::CodexAdapter::managed_catalog_path(paths);
        if let Ok(bytes) = fs::read(&existing) {
            if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
                push_rows(&val, &mut rows, &mut seen_slugs);
            }
        }
    }

    let official_instructions = load_official_codex_instructions(paths);
    apply_official_base_instructions(&mut rows, &official_instructions);
    // every managed row is proxy-routed (unprefixed), so all rows pin v1
    finalize_local_catalog_rows_impl(&mut rows, true);
    json!({ "models": rows })
}

/// Synchronously reapplies the user's max_context_window preference to the active
/// local Codex catalog (managed or fusion) using the persisted catalog snapshot.
pub fn sync_codex_catalog_context_window_from_cache(paths: &AppPaths) -> Result<usize, String> {
    let mode = get_adapter(AppId::Codex).read_mode(paths);
    let state = read_switch_state(paths);
    let body = read_any_persisted_catalog_body(
        paths, &state.normalized_base_url(), catalog_cred_tag_for_main_key(paths).as_deref(),
    ).ok_or("缺少当前账号的模型目录，请联网重试")?;
    write_codex_catalog(
        paths, mode, &state, &synthesize_v1_models_from_unified_catalog(&body),
        &parse_pricing_metadata(&body), None,
    )
}

fn extract_codex_astra_persistent_messages_from_catalog(val: &Value) -> Option<Value> {
    val.get("models")
        .and_then(Value::as_array)
        .and_then(|models| {
            models.iter().find_map(|m| {
                let slug = m
                    .get("slug")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                if slug.is_empty()
                    || slug.starts_with(TAKO_MODEL_PREFIX)
                    || is_tako_template_row(m)
                    || !is_codex_astra_persistent_model(&slug)
                {
                    return None;
                }
                let obj = m.get("model_messages")?.as_object()?;
                let mut out = serde_json::Map::new();
                if let Some(pi) = obj
                    .get("persistent_instructions")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    out.insert(
                        "persistent_instructions".to_string(),
                        Value::String(pi.to_string()),
                    );
                }
                if let Some(budget) = obj
                    .get("persistent_turn_budget")
                    .filter(|v| v.is_object())
                {
                    out.insert("persistent_turn_budget".to_string(), budget.clone());
                }
                (!out.is_empty()).then_some(Value::Object(out))
            })
        })
}

fn read_cached_codex_model_messages(paths: &AppPaths, official: Option<&Value>) -> Option<Value> {
    if let Some(mm) = official.and_then(extract_codex_astra_persistent_messages_from_catalog) {
        return Some(mm);
    }
    let cache_path = paths.codex_dir.join("models_cache.json");
    fs::read(&cache_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|val| extract_codex_astra_persistent_messages_from_catalog(&val))
}

fn write_codex_catalog(
    paths: &AppPaths,
    mode: AppMode,
    state: &crate::config::SwitchState,
    models: &Value,
    pricing: &PricingCache,
    official: Option<&Value>,
) -> Result<usize, String> {
    use crate::adapters::codex::CodexAdapter;
    let cached_mm = read_cached_codex_model_messages(paths, official);
    let full = build_codex_catalog_with_preferences(
        models,
        pricing,
        cached_mm.as_ref(),
        |id| state.context_preference(id),
    );
    let roster = simple_mode_roster_for_app(AppId::Codex, pricing);
    let filter = state.effective_model_filter_with_catalog(
        AppId::Codex, pricing.client_presets.as_ref(), Some(&roster),
    );
    let filtered = filter_codex_models_catalog(&full, &filter);
    if !filtered["models"].as_array().is_some_and(|rows| rows.iter().any(|row| {
        row["slug"].as_str().is_some_and(|slug| !slug.is_empty() && slug != "codex-auto-review")
    })) {
        return Err("模型目录为空，请检查模型筛选或联网重试".into());
    }
    let (path, merged) = match mode {
        AppMode::Tako => (CodexAdapter::managed_catalog_path(paths), build_codex_managed_catalog(paths, Some(&filtered))),
        AppMode::Fusion => (CodexAdapter::fusion_catalog_path(paths), build_fusion_merged_catalog_with_official(paths, official, Some(&filtered))),
        AppMode::Official => return Err("Codex 已切换为官方模式".into()),
    };
    let bytes = serde_json::to_vec_pretty(&merged).map_err(|err| err.to_string())?;
    write_atomic(&path, &bytes, false)?;
    if mode == AppMode::Fusion {
        migrate_codex_fusion_active_model(paths, &merged);
    }
    Ok(merged["models"].as_array().map_or(0, Vec::len))
}

pub async fn refresh_codex_managed_catalog(paths: &AppPaths) -> Result<usize, String> {
    refresh_codex_catalog(paths, AppMode::Tako).await
}

pub async fn refresh_codex_fusion_catalog(paths: &AppPaths) -> Result<usize, String> {
    refresh_codex_catalog(paths, AppMode::Fusion).await
}

async fn refresh_codex_catalog(paths: &AppPaths, mode: AppMode) -> Result<usize, String> {
    let refresh = crate::catalog_sync::Refresh::begin(paths, AppId::Codex, mode)?;
    let state = &refresh.state;
    let base_url = state.normalized_base_url();
    let credential = read_main_api_key(paths).ok_or("请先登录 Tako 账号")?;
    let bypass_proxy = network::resolve_bypass_for_state(paths, state).await;
    let (catalog, official) = tokio::join!(
        fetch_v1_catalog_and_pricing_for_refresh(paths, &base_url, bypass_proxy, &credential),
        async {
            if mode == AppMode::Fusion {
                fetch_codex_official_models(paths, bypass_proxy).await
            } else {
                None
            }
        }
    );
    let (models, pricing) = catalog?;
    refresh.commit(|| {
        sanitize_codex_models_cache(paths);
        write_codex_catalog(paths, mode, state, &models, &pricing, official.as_ref())
    })
}

async fn handle_request(
    state: Arc<ProxyState>,
    downstream_tcp: Option<Arc<std::sync::Mutex<TokioTcpStream>>>,
    req: Request<Incoming>,
) -> Result<Response<ProxyBody>, Infallible> {
    let path = req.uri().path().to_string();
    let query = req.uri().query().map(str::to_string);
    let path_and_query = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_else(|| path.clone());

    if path == AGY_PROXY_HEALTH_PATH {
        let exe_mtime = std::env::current_exe()
            .ok()
            .and_then(|p| file_mtime_secs(&p));
        let payload = json!({
            "ok": true,
            "service": "tako-switch-gateway",
            "version": env!("CARGO_PKG_VERSION"),
            "protocol_rev": GATEWAY_PROTOCOL_REV,
            "capabilities": [GATEWAY_CAPABILITY_CLAUDE_WIRE_ALIAS],
            "exe_mtime": exe_mtime,
            "pid": std::process::id(),
            "routes": ["antigravity", "codex", "claude", "claude-code", "workbuddy", "claude-code-releases"]
        });
        let bytes = serde_json::to_vec(&payload).unwrap_or_default();
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "application/json")
            .body(full_body(bytes))
            .unwrap_or_else(|_| {
                json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "health error")
            }));
    }

    if path == AGY_PROXY_SHUTDOWN_PATH && *req.method() == hyper::Method::POST {
        let has_browser_header = req.headers().contains_key(hyper::header::ORIGIN)
            || req.headers().contains_key(hyper::header::REFERER)
            || req.headers().contains_key("sec-fetch-site");
        if has_browser_header {
            return Ok(json_error_response(
                StatusCode::FORBIDDEN,
                "browser-originated shutdown request forbidden",
            ));
        }
        let expected_token = state.shutdown_token.trim();
        let provided_token = req
            .headers()
            .get(AGY_PROXY_SHUTDOWN_TOKEN_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .unwrap_or("");
        if expected_token.is_empty()
            || !constant_time_eq(provided_token.as_bytes(), expected_token.as_bytes())
        {
            return Ok(json_error_response(
                StatusCode::FORBIDDEN,
                "missing or invalid shutdown token",
            ));
        }
        state.shutdown_notify.notify_waiters();
        let bytes = br#"{"ok":true,"shutting_down":true}"#.to_vec();
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "application/json")
            .body(full_body(bytes))
            .unwrap_or_else(|_| {
                json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "shutdown error")
            }));
    }

    if (*req.method() == hyper::Method::GET || *req.method() == hyper::Method::HEAD)
        && path.starts_with(CLAUDE_CODE_RELEASES_PREFIX)
    {
        return Ok(handle_claude_code_releases_proxy(
            state,
            req.method().clone(),
            &path,
            req.headers(),
        )
        .await);
    }

    if (*req.method() == hyper::Method::GET || *req.method() == hyper::Method::HEAD)
        && (path == "/" || path.is_empty())
    {
        let payload = json!({
            "ok": true,
            "service": "tako-switch-gateway"
        });
        let body = if *req.method() == hyper::Method::HEAD {
            full_body(Bytes::new())
        } else {
            full_body(serde_json::to_vec(&payload).unwrap_or_default())
        };
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "application/json")
            .body(body)
            .unwrap_or_else(|_| {
                json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "probe error")
            }));
    }

    if *req.method() == hyper::Method::GET && (path == "/v1beta/models" || path == "/v1beta/models/")
    {
        return Ok(handle_models_list(state, &path_and_query, req.headers()).await);
    }

    if *req.method() == hyper::Method::GET {
        if let Some(model_id) = parse_gemini_model_info_path(&path) {
            return Ok(handle_model_info(state, &model_id, query.as_deref(), req.headers()).await);
        }
    }

    if *req.method() == hyper::Method::GET && (path == "/codex/models" || path == "/codex/models/")
    {
        return Ok(handle_codex_models(state, req.headers()).await);
    }

    let is_claude_models = *req.method() == hyper::Method::GET
        && ((path == "/claude/v1/models"
            || path == "/claude/v1/models/"
            || path == "/claude-code/v1/models"
            || path == "/claude-code/v1/models/")
            || ((path == "/v1/models" || path == "/v1/models/")
                && req.headers().contains_key("anthropic-version")));
    if is_claude_models {
        return Ok(handle_claude_models(state, req.headers()).await);
    }

    let is_ws_upgrade = req
        .headers()
        .get(hyper::header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    if is_ws_upgrade {
        return Ok(Response::builder()
            .status(StatusCode::UPGRADE_REQUIRED)
            .header("content-type", "application/json")
            .header("upgrade", "HTTP/1.1")
            .body(full_body(
                br#"{"error":{"message":"Tako Switch gateway only supports HTTP SSE, not WebSocket upgrades"}}"#
                    .to_vec(),
            ))
            .unwrap_or_else(|_| {
                json_error_response(StatusCode::UPGRADE_REQUIRED, "不支持 WebSocket 升级")
            }));
    }

    let method = match Method::from_bytes(req.method().as_str().as_bytes()) {
        Ok(m) => m,
        Err(_) => {
            return Ok(json_error_response(
                StatusCode::BAD_REQUEST,
                "不支持的 HTTP Method",
            ));
        }
    };
    let incoming_headers = req.headers().clone();
    let stream_untouched = req
        .body()
        .size_hint()
        .upper()
        .map(|u| u > PASSTHROUGH_STREAM_THRESHOLD_BYTES)
        .unwrap_or(true);
    let incoming_body = req.into_body();

    let switch_state = read_switch_state(&state.paths);
    let base_url = switch_state.normalized_base_url();
    let effective_route =
        network::resolve_effective_route(&state.paths, &base_url, switch_state.proxy_mode).await;
    let bypass_proxy = effective_route.bypass_system_proxy();

    let collect_body = |body: Incoming| async move {
        body.collect()
            .await
            .map(|c| c.to_bytes())
            .map_err(|err| json_error_response(StatusCode::BAD_REQUEST, &format!("读取请求体失败: {err}")))
    };

    let passthrough_body = |body: Incoming| async move {
        if stream_untouched {
            let signal = BodyDoneSignal::new(false);
            Ok((wrap_incoming_body_stream(body, signal.clone()), signal))
        } else {
            let bytes = collect_body(body).await?;
            Ok((reqwest::Body::from(bytes), BodyDoneSignal::new(true)))
        }
    };

    let mut strip_content_encoding = false;
    let (client_kind, target_path_and_query, outbound_body, body_done) =
        if path == "/codex-managed" || path.starts_with("/codex-managed/") {
            // Full-managed (Tako) mode: the built-in OpenAI provider is
            // detoured here via openai_base_url. EVERYTHING routes to Tako —
            // no official upstream exists in this mode. The body is still
            // inspected so a stray `tako-` prefix (leftover fusion selection)
            // is stripped before hitting the upstream, which only knows
            // unprefixed ids.
            let stripped = strip_route_prefix(&path_and_query, "/codex-managed");
            let bytes = match collect_body(incoming_body).await {
                Ok(b) => b,
                Err(resp) => return Ok(resp),
            };
            match strip_tako_model_prefix_for_request(&incoming_headers, &bytes) {
                Some(rewritten) => {
                    strip_content_encoding = true;
                    (
                        ClientKind::Codex,
                        stripped,
                        reqwest::Body::from(Bytes::from(rewritten)),
                        BodyDoneSignal::new(true),
                    )
                }
                None => (
                    ClientKind::Codex,
                    stripped,
                    reqwest::Body::from(bytes),
                    BodyDoneSignal::new(true),
                ),
            }
        } else if path == "/codex" || path.starts_with("/codex/") {
            let stripped = strip_route_prefix(&path_and_query, "/codex");
            let fusion = crate::adapters::codex::CodexAdapter::is_fusion_active(&state.paths);
            if fusion {
                // In fusion mode every request body must be inspected for the
                // `tako-` model prefix (decompressing zstd/gzip when needed),
                // so streaming passthrough is disabled.
                let bytes = match collect_body(incoming_body).await {
                    Ok(b) => b,
                    Err(resp) => return Ok(resp),
                };
                match strip_tako_model_prefix_for_request(&incoming_headers, &bytes) {
                    Some(rewritten) => {
                        // Rewritten body is uncompressed JSON; drop any client
                        // `Content-Encoding: zstd/gzip` header before forwarding.
                        strip_content_encoding = true;
                        (
                            ClientKind::Codex,
                            stripped,
                            reqwest::Body::from(Bytes::from(rewritten)),
                            BodyDoneSignal::new(true),
                        )
                    }
                    None => (
                        ClientKind::CodexOfficial,
                        map_codex_official_path(&stripped),
                        reqwest::Body::from(bytes),
                        BodyDoneSignal::new(true),
                    ),
                }
            } else {
                let (body, sig) = match passthrough_body(incoming_body).await {
                    Ok(pair) => pair,
                    Err(resp) => return Ok(resp),
                };
                (ClientKind::Codex, stripped, body, sig)
            }
        } else if path == "/workbuddy" || path.starts_with("/workbuddy/") {
            let stripped_path = path.strip_prefix("/workbuddy").unwrap_or(&path);
            let target_pq = strip_route_prefix(&path_and_query, "/workbuddy");
            if method == Method::POST
                && (stripped_path == "/v1/chat/completions"
                    || stripped_path == "/v1/responses"
                    || stripped_path == "/chat/completions")
            {
                let bytes = match collect_body(incoming_body).await {
                    Ok(b) => b,
                    Err(resp) => return Ok(resp),
                };
                let normalized = Bytes::from(normalize_workbuddy_request_body(&bytes));
                let final_pq = if stripped_path == "/chat/completions" {
                    format!("/v1{target_pq}")
                } else {
                    target_pq
                };
                (
                    ClientKind::WorkBuddy,
                    final_pq,
                    reqwest::Body::from(normalized),
                    BodyDoneSignal::new(true),
                )
            } else {
                let (body, sig) = match passthrough_body(incoming_body).await {
                    Ok(pair) => pair,
                    Err(resp) => return Ok(resp),
                };
                (ClientKind::WorkBuddy, target_pq, body, sig)
            }
        } else if path == "/claude-code" || path.starts_with("/claude-code/") {
            let stripped_path = path.strip_prefix("/claude-code").unwrap_or(&path);
            let target_pq = strip_route_prefix(&path_and_query, "/claude-code");
            if method == Method::POST
                && (stripped_path == "/v1/messages"
                    || stripped_path == "/v1/messages/count_tokens")
            {
                let bytes = match collect_body(incoming_body).await {
                    Ok(b) => b,
                    Err(resp) => return Ok(resp),
                };
                let normalized = Bytes::from(normalize_claude_request_body(&bytes));
                (
                    ClientKind::Claude,
                    target_pq,
                    reqwest::Body::from(normalized),
                    BodyDoneSignal::new(true),
                )
            } else {
                let (body, sig) = match passthrough_body(incoming_body).await {
                    Ok(pair) => pair,
                    Err(resp) => return Ok(resp),
                };
                (ClientKind::Claude, target_pq, body, sig)
            }
        } else if path == "/claude" || path.starts_with("/claude/") {
            let stripped_path = path.strip_prefix("/claude").unwrap_or(&path);
            let target_pq = strip_route_prefix(&path_and_query, "/claude");
            if method == Method::POST
                && (stripped_path == "/v1/messages"
                    || stripped_path == "/v1/messages/count_tokens")
            {
                let bytes = match collect_body(incoming_body).await {
                    Ok(b) => b,
                    Err(resp) => return Ok(resp),
                };
                let normalized = Bytes::from(normalize_claude_request_body(&bytes));
                (
                    ClientKind::Claude,
                    target_pq,
                    reqwest::Body::from(normalized),
                    BodyDoneSignal::new(true),
                )
            } else {
                let (body, sig) = match passthrough_body(incoming_body).await {
                    Ok(pair) => pair,
                    Err(resp) => return Ok(resp),
                };
                (ClientKind::Claude, target_pq, body, sig)
            }
        } else if path.starts_with("/v1/messages")
            || incoming_headers.contains_key("anthropic-version")
        {
            if method == Method::POST
                && (path == "/v1/messages" || path == "/v1/messages/count_tokens")
            {
                let bytes = match collect_body(incoming_body).await {
                    Ok(b) => b,
                    Err(resp) => return Ok(resp),
                };
                let normalized = Bytes::from(normalize_claude_request_body(&bytes));
                (
                    ClientKind::Claude,
                    path_and_query,
                    reqwest::Body::from(normalized),
                    BodyDoneSignal::new(true),
                )
            } else {
                let (body, sig) = match passthrough_body(incoming_body).await {
                    Ok(pair) => pair,
                    Err(resp) => return Ok(resp),
                };
                (ClientKind::Claude, path_and_query, body, sig)
            }
        } else {
            let mut next_path = path_and_query;
            let mut rewrite_effort: Option<String> = None;
            if let Some((model, action)) = parse_gemini_action_path(&path)
                .filter(|(id, _)| split_synthetic_model_id(id).is_some())
            {
                let agy_key = effective_agy_api_key(&state.paths);
                let pricing = get_pricing_cache(&state, &base_url, bypass_proxy, agy_key.as_deref()).await;
                let scope = (base_url.clone(), credential_fingerprint(agy_key.as_deref().unwrap_or_default()));
                if pricing.access_denied {
                    return Ok(json_error_response(StatusCode::FORBIDDEN, "无权读取模型目录"));
                }
                let needs_listing = if pricing.schema_version >= 2
                    && !pricing.prices.contains_key(&model.to_ascii_lowercase())
                {
                    let routes = state.synthetic_routes.read().await;
                    split_synthetic_model_id(&model).is_some_and(|(base, _)| {
                        agy_google_chat(base, &pricing)
                            && (routes.scope.as_ref() != Some(&scope) || !routes.listed.contains(base))
                    })
                } else {
                    false
                };
                if needs_listing {
                    let response = handle_models_list(Arc::clone(&state), AGY_MODELS_PATH, &incoming_headers).await;
                    if !response.status().is_success() {
                        return Ok(response);
                    }
                }
                let guard = state.synthetic_routes.read().await;
                let empty = SyntheticRoutes::default();
                let routes = if guard.scope.as_ref() == Some(&scope) { &*guard } else { &empty };
                if needs_listing && !routes.by_id.contains_key(&model) {
                    return Ok(json_error_response(StatusCode::BAD_REQUEST, "模型未声明所选推理档位"));
                }
                let route = resolve_synthetic_route(&model, routes, &pricing);
                if let Some(route) = route {
                    next_path = match query.as_deref() {
                        Some(q) if !q.is_empty() => {
                            format!("/v1beta/models/{}:{action}?{q}", route.base_model)
                        }
                        _ => format!("/v1beta/models/{}:{action}", route.base_model),
                    };
                    if action == "generateContent" || action == "streamGenerateContent" {
                        rewrite_effort = Some(route.effort);
                    }
                } else if !routes.listed.contains(&model) && !pricing.prices.contains_key(&model.to_ascii_lowercase())
                    && split_synthetic_model_id(&model).is_some_and(|(base, _)| {
                        agy_google_chat(base, &pricing) || routes.listed.contains(base)
                            || pricing.reasoning_levels.contains_key(base)
                    }) {
                    return Ok(json_error_response(StatusCode::BAD_REQUEST, "模型不支持所选推理档位"));
                }
            }

            if let Some(effort) = rewrite_effort {
                let bytes = match collect_body(incoming_body).await {
                    Ok(b) => b,
                    Err(resp) => return Ok(resp),
                };
                let rewritten = Bytes::from(inject_thinking_effort(&bytes, &effort));
                (
                    ClientKind::Antigravity,
                    next_path,
                    reqwest::Body::from(rewritten),
                    BodyDoneSignal::new(true),
                )
            } else {
                let (body, sig) = match passthrough_body(incoming_body).await {
                    Ok(pair) => pair,
                    Err(resp) => return Ok(resp),
                };
                (ClientKind::Antigravity, next_path, body, sig)
            }
        };

    let target_url = if client_kind == ClientKind::CodexOfficial {
        format!("{CODEX_OFFICIAL_UPSTREAM_BASE}{target_path_and_query}")
    } else {
        format!("{base_url}{target_path_and_query}")
    };
    let upstream_base = if client_kind == ClientKind::CodexOfficial {
        CODEX_OFFICIAL_UPSTREAM_BASE
    } else {
        base_url.as_str()
    };
    let forward_route = if client_kind == ClientKind::CodexOfficial {
        match switch_state.proxy_mode {
            ProxyMode::Direct => EffectiveRoute::Direct,
            ProxyMode::System => EffectiveRoute::System,
            ProxyMode::Auto => {
                let (_, raw_proxy, bypassed, dead) =
                    network::current_system_proxy_signature(&state.paths, upstream_base).await;
                if raw_proxy.is_some() && !bypassed && !dead {
                    EffectiveRoute::System
                } else {
                    EffectiveRoute::Direct
                }
            }
        }
    } else {
        effective_route
    };

    let mut upstream_headers =
        build_upstream_headers(&state.paths, &incoming_headers, client_kind);
    if strip_content_encoding {
        upstream_headers.remove(reqwest::header::CONTENT_ENCODING);
    }
    let client = state
        .upstream_client_for_route(forward_route, upstream_base)
        .await;
    let is_idempotent_method = method == Method::GET || method == Method::HEAD;
    let fallback_bytes = (switch_state.proxy_mode == ProxyMode::Auto)
        .then(|| outbound_body.as_bytes().map(Bytes::copy_from_slice))
        .flatten();

    // Both the primary send and any Auto-mode fallback retry live inside the same future
    // raced against `wait_for_client_disconnect` so downstream closure immediately aborts
    // upstream forwarding in every branch (CLAUDE.md invariant #7).
    let forward_fut = async {
        let primary_res = client
            .request(method.clone(), &target_url)
            .headers(upstream_headers.clone())
            .body(outbound_body)
            .send()
            .await;
        match primary_res {
            Ok(r) => Ok(r),
            Err(err) => {
                // For non-idempotent billing POSTs, ONLY retry on pure pre-connect failures
                // (`is_connect()`) to prevent duplicate billing after body transmission.
                let retryable = if is_idempotent_method {
                    network::is_idempotent_transport_retryable_error(&err)
                } else {
                    network::is_connect_retryable_error(&err)
                };
                if switch_state.proxy_mode == ProxyMode::Auto && retryable {
                    let alt_route = if client_kind == ClientKind::CodexOfficial {
                        Some(forward_route.other())
                    } else {
                        network::note_route_failure_and_fallback(
                            &state.paths,
                            upstream_base,
                            switch_state.proxy_mode,
                            forward_route,
                        )
                        .await
                    };
                    if let (Some(alt_route), Some(retry_bytes)) = (alt_route, fallback_bytes) {
                        let alt_client = state
                            .upstream_client_for_route(alt_route, upstream_base)
                            .await;
                        return alt_client
                            .request(method, &target_url)
                            .headers(upstream_headers)
                            .body(reqwest::Body::from(retry_bytes))
                            .send()
                            .await;
                    }
                }
                // client_kind was chosen once from the model prefix. Never re-send to
                // the other upstream (official failure must not be re-billed to Tako).
                Err(err)
            }
        }
    };

    let resp = tokio::select! {
        res = forward_fut => match res {
            Ok(r) => r,
            Err(err) => {
                return Ok(json_error_response(
                    StatusCode::BAD_GATEWAY,
                    &format!("转发上游请求失败: {err}"),
                ));
            }
        },
        () = wait_for_client_disconnect(downstream_tcp, body_done) => {
            return Ok(json_error_response(
                StatusCode::REQUEST_TIMEOUT,
                "下游客户端连接已关闭，已取消上游转发",
            ));
        }
    };

    let status = StatusCode::from_u16(resp.status().as_u16())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    // Only true error statuses go through the body-rewriting path — 3xx
    // redirects and HEAD-style bodyless responses must not be mangled.
    let is_error = status.is_client_error() || status.is_server_error();
    let is_sse = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().starts_with("text/event-stream"));
    let builder = copy_response_headers(resp.headers(), Response::builder().status(status));

    // Antigravity genai traffic: upstream Tako (new-api) business errors arrive
    // in OpenAI shape `{"error":{"message","type"}}`, which the IDE's Go genai
    // client cannot parse — the real "user quota is not enough" text then
    // collapses into a bare status code and the user only sees a generic
    // execution failure. Rewrite non-2xx bodies (and mid-stream SSE error
    // frames) into the canonical Google error shape the client renders.
    if client_kind == ClientKind::Antigravity && (is_error || is_sse) {
        if is_sse {
            let stream = resp.bytes_stream();
            let rewritten = SseErrorRewriteStream {
                inner: stream,
                pending: Vec::new(),
            };
            let stream = rewritten
                .map(|chunk| chunk.map(Frame::data).map_err(std::io::Error::other));
            let body: ProxyBody = http_body_util::BodyExt::boxed(StreamBody::new(stream));
            return Ok(builder.body(body).unwrap_or_else(|_| {
                json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败")
            }));
        }
        // Non-streaming error: buffer the body (bounded) and rewrite it.
        let content_encoding_is_identity = !resp
            .headers()
            .keys()
            .any(|k| k.as_str().eq_ignore_ascii_case("content-encoding"));
        if is_error && content_encoding_is_identity {
            let resp_headers = resp.headers().clone();
            match read_body_capped(resp, GENAI_ERROR_REWRITE_MAX_BYTES).await {
                Ok((bytes, _truncated)) => {
                    // Bodies at or above the cap are treated as truncated
                    // content: they are wrapped rather than parsed, and the
                    // original request context is conveyed via the HTTP status
                    // note inside the envelope.
                    let rewritten = match rewrite_genai_error_body(&bytes, Some(status.as_u16())) {
                        Some(rewritten) => rewritten,
                        None => wrap_genai_non_json_error(&bytes, status.as_u16()),
                    };
                    return Ok(build_rewritten_error_response(&resp_headers, status, rewritten));
                }
                Err(err) => {
                    return Ok(json_error_response(
                        StatusCode::BAD_GATEWAY,
                        &format!("读取上游错误响应失败: {err}"),
                    ));
                }
            }
        }
    }

    let stream = resp
        .bytes_stream()
        .map(|chunk| chunk.map(Frame::data).map_err(std::io::Error::other));
    let body: ProxyBody = http_body_util::BodyExt::boxed(StreamBody::new(stream));
    Ok(builder.body(body).unwrap_or_else(|_| {
        json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败")
    }))
}

fn sanitize_claude_code_rel_path(path: &str) -> Option<&str> {
    let rel = path.strip_prefix(CLAUDE_CODE_RELEASES_PREFIX)?;
    if rel.is_empty() || rel.len() > 256 || rel.starts_with('/') || rel.ends_with('/') {
        return None;
    }
    for seg in rel.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
        if !seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            return None;
        }
    }
    Some(rel)
}

fn is_semver_like_segment(seg: &str) -> bool {
    let mut parts = seg.split('.');
    let Some(major) = parts.next() else { return false };
    let Some(minor) = parts.next() else { return false };
    let Some(patch) = parts.next() else { return false };
    !major.is_empty()
        && major.bytes().all(|b| b.is_ascii_digit())
        && !minor.is_empty()
        && minor.bytes().all(|b| b.is_ascii_digit())
        && patch.bytes().next().is_some_and(|b| b.is_ascii_digit())
}

/// Maps channel/commit-scoped Claude Code release paths (such as Claude Desktop 19.39161.7's
/// `rc/<40-hex-sha>/<version>/<platform>/<filename>` or `beta/<version>/<platform>/<filename>`)
/// to the canonical China CDN mirror layout `<version>/<platform>/<filename>` first, falling
/// back to the exact relative path on the mirror.
fn claude_code_mirror_rel_candidates(rel: &str) -> Vec<String> {
    let segs: Vec<&str> = rel.split('/').collect();
    if !segs.is_empty() && !is_semver_like_segment(segs[0]) {
        if let Some(ver_idx) = segs
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(idx, seg)| {
                (is_semver_like_segment(seg) && segs.len() - idx >= 2).then_some(idx)
            })
        {
            let canonical = segs[ver_idx..].join("/");
            if canonical != rel {
                return vec![canonical, rel.to_string()];
            }
        }
    }
    vec![rel.to_string()]
}

async fn handle_claude_code_releases_proxy(
    state: Arc<ProxyState>,
    method: hyper::Method,
    path: &str,
    incoming_headers: &hyper::HeaderMap,
) -> Response<ProxyBody> {
    let Some(rel) = sanitize_claude_code_rel_path(path) else {
        return json_error_response(StatusCode::BAD_REQUEST, "无效的 Claude Code 资源路径");
    };
    let req_method = if method == hyper::Method::HEAD {
        Method::HEAD
    } else {
        Method::GET
    };
    let switch_state = read_switch_state(&state.paths);
    let mirror_base = std::env::var("TAKO_CLAUDE_CODE_MIRROR_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| CLAUDE_CODE_MIRROR_BASE_URL.to_string());
    let upstream_base = std::env::var("TAKO_CLAUDE_CODE_UPSTREAM_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| CLAUDE_CODE_UPSTREAM_BASE_URL.to_string());

    let upstream_url = format!("{upstream_base}/{rel}");
    let mirror_route = network::resolve_effective_route(
        &state.paths,
        &mirror_base,
        switch_state.proxy_mode,
    )
    .await;
    let mirror_client = state
        .upstream_client_for_route(mirror_route, &mirror_base)
        .await;
    let system_client = state
        .upstream_client_for_route(EffectiveRoute::System, &upstream_base)
        .await;

    let send_attempt = |client: &Client, url: &str| {
        let mut req = client.request(req_method.clone(), url);
        if let Some(range) = incoming_headers.get("range").and_then(|v| v.to_str().ok()) {
            req = req.header("range", range);
        }
        if let Some(inm) = incoming_headers
            .get("if-none-match")
            .and_then(|v| v.to_str().ok())
        {
            req = req.header("if-none-match", inm);
        }
        req.send()
    };

    let mut chosen: Option<reqwest::Response> = None;
    for mirror_rel in claude_code_mirror_rel_candidates(rel) {
        let mirror_url = format!("{mirror_base}/{mirror_rel}");
        if let Ok(resp) = send_attempt(&mirror_client, &mirror_url).await {
            if resp.status().is_success()
                || resp.status() == reqwest::StatusCode::PARTIAL_CONTENT
                || resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE
                || resp.status() == reqwest::StatusCode::NOT_MODIFIED
            {
                chosen = Some(resp);
                break;
            }
        }
    }

    let resp = match chosen {
        Some(r) => r,
        None => match send_attempt(&system_client, &upstream_url).await {
            Ok(r) => r,
            Err(err) => {
                return json_error_response(
                    StatusCode::BAD_GATEWAY,
                    &format!("拉取 Claude Code 资源失败: {err}"),
                );
            }
        },
    };

    let status = StatusCode::from_u16(resp.status().as_u16())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut builder = Response::builder().status(status);
    for header_name in [
        "content-type",
        "content-length",
        "content-range",
        "accept-ranges",
        "etag",
        "last-modified",
        "cache-control",
    ] {
        if let Some(val) = resp.headers().get(header_name) {
            if let Ok(hv) = HeaderValue::from_bytes(val.as_bytes()) {
                builder = builder.header(header_name, hv);
            }
        }
    }
    if method == hyper::Method::HEAD {
        return builder.body(full_body(Bytes::new())).unwrap_or_else(|_| {
            json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败")
        });
    }
    let stream = resp
        .bytes_stream()
        .map(|chunk| chunk.map(Frame::data).map_err(std::io::Error::other));
    let body: ProxyBody = http_body_util::BodyExt::boxed(StreamBody::new(stream));
    builder.body(body).unwrap_or_else(|_| {
        json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败")
    })
}

fn build_direct_proxy_client() -> Result<Client, String> {
    Client::builder()
        .no_proxy()
        .gzip(false)
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("创建直连 HTTP 客户端失败: {e}"))
}

async fn serve_proxy_on_listener_with_client(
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

fn classify_bind_error(addr: SocketAddr, err: &std::io::Error) -> GatewayFailureDiagnosis {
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

async fn run_in_process_proxy_server(port: u16) -> Result<(), String> {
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

fn file_mtime_secs(path: &std::path::Path) -> Option<u64> {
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
fn probe_health_raw(port: u16) -> Result<String, std::io::Error> {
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

fn probe_health_text(port: u16) -> Option<String> {
    probe_health_raw(port).ok()
}

fn parse_health_json(http_text: &str) -> Option<Value> {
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
fn classify_health_probe_response(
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
fn probe_gateway_health(port: u16, expected_exe_mtime: Option<u64>) -> GatewayProbeOutcome {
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

fn health_matches_current_binary(http_text: &str, expected_exe_mtime: Option<u64>) -> bool {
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

fn is_proxy_healthy_for_exe(port: u16, exe_path: Option<&std::path::Path>) -> bool {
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
fn xml_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(not(target_os = "windows"))]
fn render_gateway_launch_agent_plist(exe_path: &str, port: u16) -> String {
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
fn is_reclaimable_gateway_proxy_cmdline(cmdline: &str) -> bool {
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
fn bootout_macos_label(uid: &str, label: &str) {
    let _ = std::process::Command::new("/bin/launchctl")
        .args(["bootout", &format!("gui/{uid}/{label}")])
        .output();
}

#[cfg(target_os = "macos")]
fn reclaim_stale_macos_gateway_daemon(port: u16) {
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
fn apply_macos_gateway_launch_agent(plist_path: &std::path::Path, port: u16) {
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
fn diagnose_gateway_failure(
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
fn format_gateway_not_ready_message(diag: &GatewayFailureDiagnosis) -> String {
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
const GATEWAY_WAIT_MAX_ATTEMPTS: usize = 40;

#[cfg(test)]
fn wait_for_gateway(mut ready: impl FnMut() -> bool, interval: Duration) -> Result<(), String> {
    for _ in 0..GATEWAY_WAIT_MAX_ATTEMPTS {
        if ready() {
            return Ok(());
        }
        std::thread::sleep(interval);
    }
    Err("Tako 本地网关未就绪，请检查端口占用并稍后重试".into())
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
fn wait_for_gateway_ready_or_diagnose<FProbe, FStartErr, FRetry>(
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
enum GatewayPortStatus {
    Free,
    CurrentGateway,
    StaleGateway,
    OccupiedByOther { detail: String },
    BindFailed { detail: String },
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows", test)), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct GatewayPortChoice {
    port: u16,
    already_running: bool,
    reclaim_stale: bool,
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows", test)), allow(dead_code))]
fn inspect_gateway_port(port: u16, expected_exe_mtime: Option<u64>) -> GatewayPortStatus {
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
fn allocate_ephemeral_loopback_port() -> Option<u16> {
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
fn select_gateway_port_with<FInspect, FAlloc>(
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
fn write_gateway_launch_agent_for_port(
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
fn restore_gateway_plist_after_failure(paths: &AppPaths, previous: Option<&[u8]>) {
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
fn reload_macos_gateway_launch_agent_for_running_gateway(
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
fn launch_gateway_on_port(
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
fn launch_gateway_on_port(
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
fn initial_gateway_port(paths: &AppPaths, state_preferred: Option<u16>) -> u16 {
    let persisted = read_gateway_endpoint(paths);
    persisted
        .as_ref()
        .filter(|endpoint| endpoint.preferred == state_preferred)
        .map(|endpoint| endpoint.port)
        .or(state_preferred)
        .unwrap_or(DEFAULT_GATEWAY_PORT)
}

fn persist_gateway_port(paths: &AppPaths, port: u16, preferred: Option<u16>) {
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

/// Stops the local gateway daemon only when all gateway-backed desktop apps and IDE plugins have returned to Official mode.
pub fn stop_gateway_service_if_unused(paths: &AppPaths) -> Result<(), String> {
    let any_gateway = AppId::all()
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
        || crate::cli_tools::any_cli_tool_uses_local_gateway(paths);
    if any_gateway {
        return Ok(());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_pricing_metadata_extracts_reasoning_levels_and_image_flag() {
        let pricing_json = json!({
            "data": [
                {
                    "model_name": "gemini-3.8-flash",
                    "reasoning_levels": ["HIGH", "low", "medium", "low", "unknown"]
                },
                {
                    "model_name": "swe-2",
                    "reasoning_levels": ["max", "medium", "high"],
                    "description": "SWE coding model"
                },
                {
                    "model_name": "gemini-3.1-flash-image"
                },
                {
                    "model_name": "gpt-6.2-sol",
                    "reasoning_levels": null
                }
            ]
        });

        let parsed = parse_pricing_metadata(&pricing_json);
        assert!(parsed.has_flash_image);
        assert_eq!(
            parsed.descriptions.get("swe-2").map(String::as_str),
            Some("SWE coding model")
        );
        assert_eq!(
            parsed.reasoning_levels.get("gemini-3.8-flash"),
            Some(&vec![
                "low".to_string(),
                "medium".to_string(),
                "high".to_string()
            ])
        );
        assert_eq!(
            parsed.reasoning_levels.get("swe-2"),
            Some(&vec![
                "medium".to_string(),
                "high".to_string(),
                "max".to_string()
            ])
        );
        assert!(!parsed.reasoning_levels.contains_key("gpt-6.2-sol"));
    }

    #[test]
    fn expand_models_catalog_creates_effort_variants_and_routes() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "gemini-3.8-flash", "reasoning_levels": ["low", "medium", "high"]},
                {"model_name": "swe-2", "reasoning_levels": ["medium", "high", "max"]},
                {"model_name": "gemini-3.1-flash-image"}
            ]
        }));

        let upstream = json!({
            "models": [
                {
                    "name": "models/gemini-3.8-flash",
                    "displayName": "gemini-3.8-flash",
                    "supportedGenerationMethods": ["generateContent", "streamGenerateContent"]
                },
                {
                    "name": "models/gemini-3.1-pro-preview",
                    "displayName": "gemini-3.1-pro-preview",
                    "supportedGenerationMethods": ["generateContent", "streamGenerateContent"]
                },
                {
                    "name": "models/swe-2",
                    "displayName": "swe-2",
                    "supportedGenerationMethods": ["generateContent", "streamGenerateContent"]
                },
                {
                    "name": "models/claude-opus-4-6",
                    "displayName": "claude-opus-4-6",
                    "supportedGenerationMethods": ["generateContent", "streamGenerateContent"]
                }
            ]
        });

        let (expanded, routes) = expand_models_catalog(upstream, &pricing);
        let list = expanded["models"].as_array().unwrap();
        let names: Vec<&str> = list
            .iter()
            .map(|m| m["name"].as_str().unwrap())
            .collect();
        let displays: Vec<&str> = list
            .iter()
            .map(|m| m["displayName"].as_str().unwrap())
            .collect();

        assert!(names.contains(&"models/gemini-3.8-flash-low"));
        assert!(names.contains(&"models/gemini-3.8-flash-medium"));
        assert!(names.contains(&"models/gemini-3.8-flash-high"));
        assert!(names.contains(&"models/gemini-3.1-pro-low"));
        assert!(names.contains(&"models/gemini-3.1-pro-high"));
        assert!(names.contains(&"models/swe-2-medium"));
        assert!(names.contains(&"models/swe-2-high"));
        assert!(names.contains(&"models/swe-2-max"));
        assert!(names.contains(&"models/claude-opus-4-6"));
        assert!(names.contains(&"models/gemini-3.1-flash-image"));

        assert!(displays.contains(&"Gemini 3.8 Flash (Low)"));
        assert!(displays.contains(&"Gemini 3.8 Flash (Medium)"));
        assert!(displays.contains(&"Gemini 3.8 Flash (High)"));
        assert!(displays.contains(&"Gemini 3.1 Pro (Low)"));
        assert!(displays.contains(&"Gemini 3.1 Pro (High)"));
        assert!(displays.contains(&"SWE-2 (Max)"));
        assert!(displays.contains(&"Claude Opus 4.6"));

        assert_eq!(
            routes.get("gemini-3.8-flash-high"),
            Some(&SyntheticRoute {
                base_model: "gemini-3.8-flash".to_string(),
                effort: "high".to_string()
            })
        );
        assert_eq!(
            routes.get("gemini-3.1-pro-low"),
            Some(&SyntheticRoute {
                base_model: "gemini-3.1-pro-preview".to_string(),
                effort: "low".to_string()
            })
        );
        assert_eq!(
            routes.get("gemini-3.1-pro-preview-low"),
            Some(&SyntheticRoute {
                base_model: "gemini-3.1-pro-preview".to_string(),
                effort: "low".to_string()
            })
        );
    }

    #[test]
    fn future_catalog_drives_desktop_caps_defaults_and_cache() {
        let id = "gpt-9.2-orbit";
        let catalog = json!({"schema_version": 2, "models": [{
            "id": id, "capability": "chat", "endpoints": ["openai", "openai-response", "anthropic"],
            "supported_clients": ["claude", "codex", "workbuddy"],
            "reasoning_levels": ["none", "off", "minimal", "medium", "xhigh", "max"],
            "default_reasoning_level": "minimal"
        }]});
        let pricing = parse_pricing_metadata(&catalog);
        assert_eq!(pricing.reasoning_levels[id], ["off", "none", "minimal", "medium", "xhigh", "max"]);
        let upstream = synthesize_v1_models_from_unified_catalog(&catalog);
        let filter = ClientModelFilter { mode: ModelFilterMode::All, enabled_ids: vec![] };
        let claude = build_claude_models_catalog(&upstream, &pricing);
        let inference = build_claude_inference_models(&claude, &filter);
        assert!(inference.as_array().unwrap().iter().any(|entry| entry["maxEffort"] == "max" && entry["name"] == encode_claude_wire_model_id(id)), "{inference}");
        let codex = build_codex_models_catalog(&upstream, &pricing, None);
        let entry = codex["models"].as_array().unwrap().iter().find(|row| row["slug"] == id).unwrap();
        assert_eq!(entry["default_reasoning_level"], "minimal");
        let levels: Vec<_> = entry["supported_reasoning_levels"].as_array().unwrap().iter()
            .map(|level| level["effort"].as_str().unwrap()).collect();
        assert_eq!(levels, ["none", "minimal", "medium", "xhigh", "max"]);
        assert_eq!(latest_codex_series_ids([id, "gpt-9.10-orbit", "gpt-10-mini"]), ["gpt-9.10-orbit"]);
        let wb = build_workbuddy_model_options(&upstream, &pricing, &HashMap::new(), &filter);
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        write_workbuddy_catalog_cache(&paths, &wb).unwrap();
        let specs = load_workbuddy_model_catalog(&paths, &filter).unwrap();
        let spec = specs.iter().find(|spec| spec.id == id).unwrap();
        assert_eq!(spec.default_reasoning_level.as_deref(), Some("minimal"));
        assert_eq!(spec.effort_levels, ["off", "minimal", "medium", "xhigh", "max"]);
    }

    type AgyMetadataLog = Arc<Mutex<Vec<(String, hyper::HeaderMap)>>>;

    async fn mock_agy_upstream(
        server_catalog: Arc<RwLock<Value>>,
        server_listing: Arc<RwLock<Value>>,
        server_calls: Arc<Mutex<Vec<(String, Value)>>>,
    ) -> (String, tokio::task::JoinHandle<()>, AgyMetadataLog) {
        let backend = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", backend.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let metadata = Arc::clone(&requests);
        let server = tokio::spawn(async move {
            while let Ok((stream, _)) = backend.accept().await {
                let snapshot = Arc::clone(&server_catalog);
                let listing = Arc::clone(&server_listing);
                let captured = Arc::clone(&server_calls);
                let metadata = Arc::clone(&metadata);
                tokio::spawn(async move {
                    let service = service_fn(move |req: Request<Incoming>| {
                        let snapshot = Arc::clone(&snapshot);
                        let listing = Arc::clone(&listing);
                        let captured = Arc::clone(&captured);
                        let metadata = Arc::clone(&metadata);
                        async move {
                            let is_listing = req.uri().path() == "/v1beta/models";
                            if is_listing || matches!(req.uri().path(), "/api/catalog" | "/api/catalog/me") {
                                metadata.lock().await.push((req.uri().to_string(), req.headers().clone()));
                            }
                            let response = match req.uri().path() {
                                "/api/catalog" | "/api/catalog/me" => snapshot.read().await.clone(),
                                "/v1beta/models" => listing.read().await.clone(),
                                "/api/perf-metrics/summary" | "/api/pricing/aihot-leaderboard" | "/api/pricing" => json!({}),
                                _ => {
                                    let uri = req.uri().to_string();
                                    let data = req.into_body().collect().await.unwrap().to_bytes();
                                    let body: Value = serde_json::from_slice(&data).unwrap();
                                    captured.lock().await.push((uri, body));
                                    json!({"ok":true})
                                }
                            };
                            let status = match (response.is_null(), is_listing) {
                                (false, true) if response == 503 => StatusCode::SERVICE_UNAVAILABLE,
                                (true, true) => StatusCode::FORBIDDEN,
                                (true, false) => StatusCode::SERVICE_UNAVAILABLE,
                                (false, _) => StatusCode::OK,
                            };
                            Ok::<_, Infallible>(Response::builder().status(status).header("content-type", "application/json")
                                .body(full_body(response.to_string())).unwrap())
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
                });
            }
        });
        (base, server, requests)
    }

    #[test]
    fn gateway_readiness_requires_a_successful_probe() {
        assert!(wait_for_gateway(|| false, Duration::ZERO).is_err());
        let mut attempts = 0;
        wait_for_gateway(|| { attempts += 1; attempts == 3 }, Duration::ZERO).unwrap();
        assert_eq!(attempts, 3);
    }

    #[test]
    fn gateway_wait_handles_slow_start_and_attributes_root_causes() {
        // 1. Slow startup past the legacy 15-attempt window succeeds cleanly.
        let mut slow_attempts = 0usize;
        let res = wait_for_gateway_ready_or_diagnose(
            40,
            Duration::ZERO,
            || {
                slow_attempts += 1;
                if slow_attempts == 25 {
                    GatewayProbeOutcome::CurrentVersion
                } else {
                    GatewayProbeOutcome::Unreachable {
                        detail: "ConnectionRefused".to_string(),
                    }
                }
            },
            || None,
            || {},
        );
        assert!(res.is_ok());
        assert_eq!(slow_attempts, 25);

        // 2. Port occupied by non-Tako service -> `port_occupied`.
        let occupied = wait_for_gateway_ready_or_diagnose(
            3,
            Duration::ZERO,
            || GatewayProbeOutcome::PortOccupied {
                detail: "non-tako response: HTTP/1.1 404 Not Found".to_string(),
            },
            || None,
            || {},
        )
        .expect_err("occupied port must fail");
        assert_eq!(occupied.reason, "port_occupied");
        assert!(occupied.detail.contains("404"));
        assert!(format_gateway_not_ready_message(&occupied).contains("端口被其他程序占用"));

        // 3. Stale older Tako gateway holding port -> `stale_gateway` with version detail.
        let stale = wait_for_gateway_ready_or_diagnose(
            3,
            Duration::ZERO,
            || GatewayProbeOutcome::StaleTakoGateway {
                version: Some("2.4.27".to_string()),
                protocol_rev: Some(9),
                exe_mtime: Some(1700000000),
                pid: Some(9876),
            },
            || None,
            || {},
        )
        .expect_err("stale gateway must fail with stale_gateway diagnosis");
        assert_eq!(stale.reason, "stale_gateway");
        assert!(stale.detail.contains("stale_ver=2.4.27"));
        assert!(stale.detail.contains("pid=9876"));
        assert!(format_gateway_not_ready_message(&stale).contains("旧版 Tako 网关"));

        // 4. Terminal bind permission error fast-fails without stalling full wait window.
        let mut bind_attempts = 0usize;
        let bind_err = wait_for_gateway_ready_or_diagnose(
            40,
            Duration::ZERO,
            || {
                bind_attempts += 1;
                GatewayProbeOutcome::Unreachable {
                    detail: "ConnectionRefused".to_string(),
                }
            },
            || {
                Some(GatewayFailureDiagnosis {
                    reason: "bind_failed",
                    detail: "bind 127.0.0.1:18419 PermissionDenied (os=Some(10013))".to_string(),
                })
            },
            || {},
        )
        .expect_err("terminal bind error must fail");
        assert_eq!(bind_err.reason, "bind_failed");
        assert_eq!(bind_attempts, 3);
        assert!(bind_err.detail.contains("10013"));

        // 5. Pure unreachable without bind error -> `health_timeout`.
        let timeout_err = wait_for_gateway_ready_or_diagnose(
            4,
            Duration::ZERO,
            || GatewayProbeOutcome::Unreachable {
                detail: "TimedOut: operation timed out".to_string(),
            },
            || None,
            || {},
        )
        .expect_err("unreachable gateway must time out");
        assert_eq!(timeout_err.reason, "health_timeout");
        assert!(timeout_err.detail.contains("TimedOut"));
    }

    #[tokio::test]
    async fn gateway_health_probe_bypasses_system_proxy_and_serves_current_binary() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let _ = serve_proxy_on_listener(listener, paths).await;
        });

        let expected_mtime = std::env::current_exe()
            .ok()
            .and_then(|p| file_mtime_secs(&p));
        let outcome = tokio::task::spawn_blocking(move || {
            let mut last = GatewayProbeOutcome::Unreachable {
                detail: "init".into(),
            };
            for _ in 0..20 {
                last = probe_gateway_health(port, expected_mtime);
                if last == GatewayProbeOutcome::CurrentVersion {
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            (last, is_proxy_healthy(port), is_proxy_healthy_current_version(port))
        })
        .await
        .unwrap();
        server.abort();

        assert_eq!(outcome.0, GatewayProbeOutcome::CurrentVersion);
        assert!(outcome.1);
        assert!(outcome.2);
    }

    #[test]
    fn reclaimable_gateway_cmdline_guard_never_matches_mcp_or_gui_processes() {
        assert!(is_reclaimable_gateway_proxy_cmdline(
            "/Applications/Tako Switch.app/Contents/MacOS/tako-switch gateway-proxy"
        ));
        assert!(is_reclaimable_gateway_proxy_cmdline(
            "/Applications/Tako Switch.app/Contents/MacOS/tako-switch agy-proxy --port 18419"
        ));
        assert!(!is_reclaimable_gateway_proxy_cmdline(
            "/Applications/Tako Switch.app/Contents/MacOS/tako-switch mcp-server"
        ));
        assert!(!is_reclaimable_gateway_proxy_cmdline(
            "/Applications/Tako Switch.app/Contents/MacOS/tako-switch"
        ));
        assert!(!is_reclaimable_gateway_proxy_cmdline(
            "/usr/local/bin/other-server gateway-proxy"
        ));
    }

    #[test]
    fn reclaimable_gateway_cmdline_never_matches_external_magpie_gateway() {
        assert!(!is_reclaimable_gateway_proxy_cmdline(
            "/usr/local/bin/magpie serve --web=127.0.0.1:18419"
        ));
        assert!(!is_reclaimable_gateway_proxy_cmdline(
            "/opt/homebrew/bin/magpie gateway --port 18419"
        ));
    }

    #[test]
    fn select_gateway_port_avoids_external_occupant_and_never_reclaims_it() {
        let mut inspected = Vec::new();
        let choice = select_gateway_port_with(
            18419,
            &HashSet::new(),
            |port| {
                inspected.push(port);
                match port {
                    18419 => GatewayPortStatus::OccupiedByOther {
                        detail: "non-tako response: HTTP/1.1 200 OK magpie".into(),
                    },
                    18420 => GatewayPortStatus::OccupiedByOther {
                        detail: "non-http listener on port".into(),
                    },
                    _ => GatewayPortStatus::Free,
                }
            },
            || panic!("ephemeral allocator must not be called when a fallback candidate is free"),
        )
        .unwrap();
        assert_eq!(choice.port, 18421);
        assert!(!choice.already_running);
        assert!(!choice.reclaim_stale);
        assert_eq!(inspected, vec![18419, 18420, 18421]);
    }

    #[test]
    fn select_gateway_port_reuses_current_tako_gateway_and_reclaims_only_preferred_stale() {
        let reused = select_gateway_port_with(
            18519,
            &HashSet::new(),
            |port| {
                if port == 18519 {
                    GatewayPortStatus::CurrentGateway
                } else {
                    GatewayPortStatus::Free
                }
            },
            || None,
        )
        .unwrap();
        assert_eq!(
            reused,
            GatewayPortChoice {
                port: 18519,
                already_running: true,
                reclaim_stale: false
            }
        );

        let stale_preferred = select_gateway_port_with(
            18419,
            &HashSet::new(),
            |port| {
                if port == 18419 {
                    GatewayPortStatus::StaleGateway
                } else {
                    GatewayPortStatus::Free
                }
            },
            || None,
        )
        .unwrap();
        assert_eq!(
            stale_preferred,
            GatewayPortChoice {
                port: 18419,
                already_running: false,
                reclaim_stale: true
            }
        );

        // A stale tako gateway on a fallback port is skipped (never killed off the preferred port).
        let stale_fallback = select_gateway_port_with(
            18419,
            &HashSet::new(),
            |port| match port {
                18419 => GatewayPortStatus::OccupiedByOther {
                    detail: "external".into(),
                },
                18420 => GatewayPortStatus::StaleGateway,
                _ => GatewayPortStatus::Free,
            },
            || None,
        )
        .unwrap();
        assert_eq!(stale_fallback.port, 18421);
        assert!(!stale_fallback.reclaim_stale);
    }

    #[test]
    fn select_gateway_port_uses_ephemeral_when_fallback_span_full_and_errors_when_none() {
        let ephemeral = select_gateway_port_with(
            18419,
            &HashSet::new(),
            |_| GatewayPortStatus::OccupiedByOther {
                detail: "external".into(),
            },
            || Some(50000),
        )
        .unwrap();
        assert_eq!(ephemeral.port, 50000);

        let err = select_gateway_port_with(
            18419,
            &HashSet::new(),
            |_| GatewayPortStatus::OccupiedByOther {
                detail: "external".into(),
            },
            || None,
        )
        .expect_err("must fail when every candidate and ephemeral allocation fail");
        assert_eq!(err.reason, "port_occupied");
        assert!(err.detail.contains("18419"));
    }

    #[test]
    fn gateway_endpoint_file_round_trip_and_initial_port_resolution() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        assert_eq!(initial_gateway_port(&paths, None), DEFAULT_GATEWAY_PORT);
        write_gateway_endpoint(&paths, 18519, None).unwrap();
        assert_eq!(read_gateway_endpoint_port(&paths), Some(18519));
        assert_eq!(initial_gateway_port(&paths, None), 18519);
        // Explicit state preference overrides a stale endpoint with a different preference.
        assert_eq!(initial_gateway_port(&paths, Some(19000)), 19000);
        // Matching preferred value reuses the persisted fallback port.
        write_gateway_endpoint(&paths, 18525, Some(19000)).unwrap();
        assert_eq!(initial_gateway_port(&paths, Some(19000)), 18525);
        // Invalid (<1024) persisted ports are ignored.
        fs::write(gateway_endpoint_path(&paths), r#"{"port":80}"#).unwrap();
        assert_eq!(read_gateway_endpoint_port(&paths), None);
        assert_eq!(initial_gateway_port(&paths, None), DEFAULT_GATEWAY_PORT);
        // Legacy v2.4.x gateway-endpoint.json without shutdown_token deserializes cleanly.
        fs::write(gateway_endpoint_path(&paths), r#"{"port":18530,"preferred":18419}"#).unwrap();
        let legacy = read_gateway_endpoint(&paths).expect("legacy endpoint must deserialize");
        assert_eq!(legacy.port, 18530);
        assert_eq!(legacy.preferred, Some(18419));
        assert!(legacy.shutdown_token.is_none());
    }

    #[tokio::test]
    async fn proxy_shutdown_endpoint_blocks_csrf_and_requires_valid_token() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let direct = Client::builder().no_proxy().build().unwrap();
        let paths_srv = paths.clone();
        let srv = tokio::spawn(async move {
            serve_proxy_on_listener_with_client(listener, paths_srv, direct).await
        });

        // Wait briefly for server to persist gateway-endpoint.json with 0600 permissions.
        let mut endpoint = None;
        for _ in 0..40 {
            if let Some(ep) = read_gateway_endpoint(&paths) {
                if ep.port == port && ep.shutdown_token.as_deref().is_some_and(|t| t.len() == 64) {
                    endpoint = Some(ep);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let ep = endpoint.expect("server must persist 64-hex shutdown_token in gateway-endpoint.json");
        let token = ep.shutdown_token.clone().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(gateway_endpoint_path(&paths)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let client = Client::builder().no_proxy().build().unwrap();
        let url = format!("http://127.0.0.1:{port}{AGY_PROXY_SHUTDOWN_PATH}");

        // 1. Missing token -> 403 and server stays alive.
        let r1 = client.post(&url).send().await.unwrap();
        assert_eq!(r1.status(), StatusCode::FORBIDDEN);
        assert!(!srv.is_finished());

        // 2. Wrong token -> 403 and server stays alive.
        let r2 = client
            .post(&url)
            .header("X-Tako-Shutdown-Token", "0".repeat(64))
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::FORBIDDEN);
        assert!(!srv.is_finished());

        // 3. Valid token BUT browser Origin / Referer / Sec-Fetch-Site header -> 403 and server stays alive!
        for (hdr, val) in [
            ("Origin", "https://evil.example"),
            ("Referer", "https://evil.example/attack"),
            ("Sec-Fetch-Site", "cross-site"),
        ] {
            let r = client
                .post(&url)
                .header("X-Tako-Shutdown-Token", &token)
                .header(hdr, val)
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::FORBIDDEN, "must reject browser header {hdr}");
            assert!(!srv.is_finished());
        }

        // 4. Valid token with NO browser headers -> 200 and server shuts down cleanly!
        let r_ok = client
            .post(&url)
            .header("X-Tako-Shutdown-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(r_ok.status(), StatusCode::OK);
        let joined = tokio::time::timeout(Duration::from_secs(2), srv)
            .await
            .expect("proxy server must terminate after authenticated shutdown")
            .unwrap();
        assert!(joined.is_ok());
    }

    #[test]
    fn dynamic_gateway_urls_track_resolved_port_and_keep_legacy_detection() {
        assert_eq!(local_gateway_url_for_port(18519), "http://127.0.0.1:18519");
        assert_eq!(
            gateway_route_url_for_port(18519, "/claude"),
            "http://127.0.0.1:18519/claude"
        );
        assert_eq!(
            gateway_route_url_for_port(18519, "/codex-managed/v1"),
            "http://127.0.0.1:18519/codex-managed/v1"
        );
        assert_eq!(
            gateway_route_url_for_port(18519, "/workbuddy/v1/chat/completions"),
            "http://127.0.0.1:18519/workbuddy/v1/chat/completions"
        );
        assert!(is_local_tako_gateway_url("http://127.0.0.1:18419/claude"));
        assert!(is_tako_gateway_route_url(
            "http://127.0.0.1:18419/codex-managed/v1",
            "/codex-managed/v1"
        ));
        assert!(!is_local_tako_gateway_url("http://127.0.0.1:18989/v1"));
        assert!(!is_tako_gateway_route_url(
            "http://127.0.0.1:18419/codex/v1",
            "/codex-managed/v1"
        ));
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn launch_agent_plist_pins_resolved_port() {
        let plist = render_gateway_launch_agent_plist(
            "/Applications/Tako Switch.app/Contents/MacOS/tako-switch",
            18519,
        );
        assert!(plist.contains("<string>gateway-proxy</string>"));
        assert!(plist.contains("<string>--port</string>"));
        assert!(plist.contains("<string>18519</string>"));
        assert!(!plist.contains("<string>18419</string>"));
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn launch_agent_plist_reports_changes_and_restores_previous_state_on_failure() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let plist_path = gateway_plist_path(&paths);
        assert!(!plist_path.exists());

        let (_, _, changed_first) = write_gateway_launch_agent_for_port(&paths, 18419).unwrap();
        assert!(changed_first);
        let previous = fs::read(&plist_path).unwrap();
        let (_, _, changed_same) = write_gateway_launch_agent_for_port(&paths, 18419).unwrap();
        assert!(!changed_same, "unchanged plist must not force a LaunchAgent reload");

        let (_, _, changed_new_port) =
            write_gateway_launch_agent_for_port(&paths, 18420).unwrap();
        assert!(changed_new_port);
        assert!(fs::read_to_string(&plist_path)
            .unwrap()
            .contains("<string>18420</string>"));

        restore_gateway_plist_after_failure(&paths, Some(&previous));
        assert_eq!(fs::read(&plist_path).unwrap(), previous);

        restore_gateway_plist_after_failure(&paths, None);
        assert!(!plist_path.exists());
    }

    #[tokio::test]
    async fn strict_health_identity_rejects_magpie_and_coexists_with_tako_gateway() {
        // Fake magpie-like local gateway on its own loopback port.
        let magpie_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let magpie_port = magpie_listener.local_addr().unwrap().port();
        let magpie_server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = magpie_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let _ = tokio::io::AsyncReadExt::read(&mut stream, &mut buf).await;
                let body = r#"{"ok":true,"service":"magpie","version":"0.1.4345"}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = tokio::io::AsyncWriteExt::write_all(&mut stream, response.as_bytes()).await;
            }
        });

        // Real Tako gateway on another loopback port.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let tako_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tako_port = tako_listener.local_addr().unwrap().port();
        let tako_server = tokio::spawn(async move {
            let _ = serve_proxy_on_listener(tako_listener, paths).await;
        });

        let expected_mtime = std::env::current_exe().ok().and_then(|p| file_mtime_secs(&p));
        let (magpie_healthy, magpie_status, tako_healthy, tako_status, choice) =
            tokio::task::spawn_blocking(move || {
                let mut tako_status = inspect_gateway_port(tako_port, expected_mtime);
                for _ in 0..40 {
                    if tako_status == GatewayPortStatus::CurrentGateway {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                    tako_status = inspect_gateway_port(tako_port, expected_mtime);
                }
                let magpie_status = inspect_gateway_port(magpie_port, expected_mtime);
                let choice = select_gateway_port_with(
                    magpie_port,
                    &HashSet::new(),
                    |port| {
                        if port == magpie_port {
                            GatewayPortStatus::OccupiedByOther {
                                detail: "magpie".into(),
                            }
                        } else {
                            GatewayPortStatus::Free
                        }
                    },
                    || None,
                )
                .unwrap();
                (
                    is_proxy_healthy(magpie_port),
                    magpie_status,
                    is_proxy_healthy(tako_port),
                    tako_status,
                    choice,
                )
            })
            .await
            .unwrap();

        magpie_server.abort();
        tako_server.abort();

        assert!(
            !magpie_healthy,
            "magpie must never be mistaken for the Tako gateway"
        );
        assert!(matches!(
            magpie_status,
            GatewayPortStatus::OccupiedByOther { .. }
        ));
        assert!(tako_healthy);
        assert_eq!(tako_status, GatewayPortStatus::CurrentGateway);
        assert_eq!(choice.port, magpie_port + 1);
    }

    #[tokio::test]
    async fn antigravity_discovery_recovers_persisted_listing_and_routes_but_not_revoked_access() {
        let catalog = json!({
            "schema_version": 2, "etag": "agy-discovery",
            "models": [{"id": "gemini-ready", "vendor": "Google", "capability": "chat",
                "antigravity_native": true, "supported_clients": ["antigravity"],
                "reasoning_levels": ["low", "high"]}],
            "client_presets": {"desktop": {"antigravity": {"recommended_models": ["gemini-ready"]}}}
        });
        let listing = Arc::new(RwLock::new(json!(503)));
        let (base, server, _) = mock_agy_upstream(
            Arc::new(RwLock::new(catalog)), Arc::clone(&listing), Arc::default(),
        ).await;
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut settings = read_switch_state(&paths);
        settings.base_url = base;
        settings.ui_mode = UiMode::Simple;
        settings.agy_api_key = Some("agy-placeholder".into());
        crate::config::save_switch_state(&paths, &settings).unwrap();
        let gateway = || Arc::new(ProxyState {
            paths: paths.clone(),
            direct_client: build_metadata_client(true).unwrap(),
            system_proxy_client_cache: RwLock::new(HashMap::new()),
            synthetic_routes: RwLock::default(),
            codex_model_messages: RwLock::new(None),
            shutdown_token: String::new(),
            shutdown_notify: Arc::new(Notify::new()),
        });
        let headers = hyper::HeaderMap::new();
        let discover = async |proxy| handle_models_list(proxy, "/v1beta/models?pageSize=1000", &headers).await;
        assert_eq!(discover(gateway()).await.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(last_agy_discovery_ms(&paths), None);
        *listing.write().await = json!({"models": [{
            "name":"models/gemini-ready", "supportedEffortLevels":["low", "high"]
        }]});
        let warmup = handle_models_list(gateway(), AGY_MODELS_PATH, &headers).await;
        assert_eq!(warmup.status(), StatusCode::OK);
        let expected = warmup.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(last_agy_discovery_ms(&paths), None);
        for bad in [json!(503), json!({"models": []}), json!({"error":"broken"})] {
            *listing.write().await = bad;
            let restarted = gateway();
            let response = discover(Arc::clone(&restarted)).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.into_body().collect().await.unwrap().to_bytes(), expected);
            let routes = restarted.synthetic_routes.read().await;
            assert_eq!(routes.get("gemini-ready-high").unwrap().effort, "high");
            assert!(routes.scope.is_some());
            assert!(last_agy_discovery_ms(&paths).is_some());
        }
        let last_success = last_agy_discovery_ms(&paths);
        *listing.write().await = json!(503);
        settings.agy_api_key = Some("different-placeholder".into());
        crate::config::save_switch_state(&paths, &settings).unwrap();
        assert_eq!(discover(gateway()).await.status(), StatusCode::SERVICE_UNAVAILABLE);
        settings.agy_api_key = Some("agy-placeholder".into());
        settings.ui_mode = UiMode::Developer;
        crate::config::save_switch_state(&paths, &settings).unwrap();
        assert_eq!(discover(gateway()).await.status(), StatusCode::SERVICE_UNAVAILABLE);
        settings.ui_mode = UiMode::Simple;
        crate::config::save_switch_state(&paths, &settings).unwrap();
        *listing.write().await = Value::Null;
        assert_eq!(discover(gateway()).await.status(), StatusCode::FORBIDDEN);
        *listing.write().await = json!(503);
        assert_eq!(discover(gateway()).await.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(last_agy_discovery_ms(&paths), last_success);
        server.abort();
    }

    #[tokio::test]
    async fn antigravity_ui_intersects_live_listing_on_cold_cached_open_and_revoked_reads() {
        let ids = ["gemini-ready", "gemini-pending", "orbit-pending"];
        let models = ids.map(|id| json!({
            "id": id, "vendor": "Google", "capability": "chat",
            "antigravity_native": true, "supported_clients": ["antigravity"],
            "reasoning_levels": ["low", "high", "xhigh"]
        }));
        let catalog = json!({
            "schema_version": 2, "etag": "ui-1", "models": models,
            "client_presets": {"desktop": {"antigravity": {
                "recommended_models": ids, "featured_models": ids,
                "extra_allowed_models": ["orbit-pending"], "pinned_models": ["orbit-pending"]
            }}}
        });
        let ready = json!({"name":"models/gemini-ready", "supportedEffortLevels":["low", "high"]});
        let listing = Arc::new(RwLock::new(json!({"models": [ready]})));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let catalog = Arc::new(RwLock::new(catalog));
        let (base, server, requests) = mock_agy_upstream(
            Arc::clone(&catalog), Arc::clone(&listing), Arc::clone(&calls),
        ).await;
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        crate::config::save_switch_auth(&paths, Some("main-placeholder"), None, Some("manual_key")).unwrap();
        let mut state = read_switch_state(&paths);
        state.base_url = base;
        state.agy_api_key = Some("agy-placeholder".into());
        crate::config::save_switch_state(&paths, &state).unwrap();

        for (phase, refresh, expected_hits) in [
            ("cold", false, 1), ("cached", false, 1), ("opened", true, 2), ("revoked", true, 3),
        ] {
            let mut expected = vec![("gemini-ready", vec!["low", "high"])];
            if phase == "opened" {
                *listing.write().await = json!({"models": [ready,
                    {"name":"models/gemini-pending", "supportedEffortLevels":["high"]},
                    {"name":"models/orbit-pending", "supportedEffortLevels":["medium", "xhigh"]}
                ]});
                expected.extend([("gemini-pending", vec!["high"]), ("orbit-pending", vec!["xhigh"])]);
            } else if phase == "revoked" {
                *listing.write().await = json!({"models": [ready]});
            }
            let picker = fetch_client_models_for_ui_with_refresh(&paths, AppId::Antigravity, refresh)
                .await.unwrap();
            let mut actual: Vec<_> = picker.models.iter().map(|model| {
                assert!(model.visible && model.recommended, "{phase}: {}", model.id);
                assert_eq!(model.antigravity_custom_slots, Some(0));
                (model.id.as_str(), model.effort_levels.iter().map(String::as_str).collect::<Vec<_>>())
            }).collect();
            actual.sort();
            expected.sort();
            assert_eq!(actual, expected, "{phase}");
            let seen = requests.lock().await;
            assert_eq!(seen.len(), 2 * expected_hits, "{phase}");
            assert_eq!(seen.iter().filter(|(uri, headers)| uri == "/api/catalog/me"
                && headers.get("authorization").is_some_and(|value| value == "Bearer agy-placeholder")
            ).count(), expected_hits, "{phase} catalog");
            assert_eq!(seen.iter().filter(|(uri, headers)| uri == "/v1beta/models?client=agy"
                && headers.get("x-goog-api-key").is_some_and(|value| value == "agy-placeholder")
            ).count(), expected_hits, "{phase} listing");
        }
        *listing.write().await = Value::Null;
        for refresh in [true, false] {
            let err = fetch_client_models_for_ui_with_refresh(&paths, AppId::Antigravity, refresh)
                .await.err().unwrap();
            assert!(err.contains("403"), "{err}");
        }

        *listing.write().await = json!({"models": []});
        catalog.write().await["models"].as_array_mut().unwrap().push(json!({
            "id": "future-image", "capability": "image", "supported_clients": ["antigravity"]
        }));
        let media = fetch_client_models_for_ui_with_refresh(&paths, AppId::Antigravity, true)
            .await.unwrap();
        assert_eq!(media.models.len(), 1);
        assert_eq!(media.models[0].id, "future-image");
        assert!(media.models[0].effort_levels.is_empty());

        *catalog.write().await = Value::Null;
        *listing.write().await = json!({"models": [ready]});
        let legacy = fetch_client_models_for_ui_with_refresh(&paths, AppId::Antigravity, true)
            .await.unwrap();
        assert_eq!(legacy.models.len(), 1);
        assert_eq!(legacy.models[0].id, "gemini-ready");
        assert_eq!(legacy.models[0].effort_levels, ["low", "high"]);
        assert!(calls.lock().await.is_empty());
        server.abort();
    }

    #[tokio::test]
    async fn antigravity_presets_cannot_grant_google_routes() {
        for pending in ["gemini-pending", "orbit-pending"] {
            let ids = ["gemini-ready", pending];
            let models: Vec<_> = ids.iter().map(|id| json!({
                "id": id, "vendor": "Google", "capability": "chat",
                "antigravity_native": true, "supported_clients": ["antigravity"],
                "reasoning_levels": ["low", "high", "xhigh"]
            })).collect();
            let mut presets = json!({"recommended_models": ids, "featured_models": ids});
            if !pending.starts_with("gemini-") {
                presets["extra_allowed_models"] = json!([pending]);
                presets["pinned_models"] = json!([pending]);
            }
            let catalog = json!({
                "schema_version": 2, "etag": "presets-1", "models": models,
                "client_presets": {"desktop": {"antigravity": presets}}
            });
            let ready = json!({"name":"models/gemini-ready", "supportedEffortLevels":["low", "high"]});
            let initial = json!({"models": [ready]});
            let pricing = parse_pricing_metadata(&catalog);
            let picker = build_antigravity_model_options(
                &initial, &pricing, &HashMap::new(), &ClientModelFilter::default_antigravity(),
            );
            let listing = Arc::new(RwLock::new(initial.clone()));
            let calls = Arc::new(Mutex::new(Vec::new()));
            let (base, server, _) = mock_agy_upstream(
                Arc::new(RwLock::new(catalog)), Arc::clone(&listing), Arc::clone(&calls),
            ).await;
            let tmp = tempfile::TempDir::new().unwrap();
            let paths = AppPaths::for_test(tmp.path());
            let mut state = read_switch_state(&paths);
            state.base_url = base;
            crate::config::save_switch_state(&paths, &state).unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/v1beta/models", listener.local_addr().unwrap());
            let proxy = tokio::spawn(serve_proxy_on_listener(listener, paths));
            let client = Client::builder().no_proxy().build().unwrap();
            let generate = async |id: &str| {
                client.post(format!("{url}/{id}:generateContent")).json(&json!({}))
                    .send().await.unwrap().status()
            };
            let menu = async || {
                let body = client.get(&url).send().await.unwrap().json::<Value>().await.unwrap();
                body["models"].as_array().unwrap().iter()
                    .map(|model| model["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
            };
            let slug = format!("{pending}-high");
            let expected = ["models/gemini-ready-low", "models/gemini-ready-high"];
            assert_eq!(generate(&slug).await, StatusCode::BAD_REQUEST, "cold {pending}");
            assert_eq!(menu().await, expected);
            assert_eq!(generate(&slug).await, StatusCode::BAD_REQUEST, "warm {pending}");
            assert_eq!(generate("gemini-ready-xhigh").await, StatusCode::BAD_REQUEST);
            assert_eq!(generate("gemini-ready-medium").await, StatusCode::BAD_REQUEST);
            assert!(calls.lock().await.is_empty());
            assert_eq!(picker.models.len(), 1);
            assert_eq!(picker.models[0].id, "gemini-ready");
            assert_eq!(picker.models[0].effort_levels, ["low", "high"]);
            assert!(picker.models[0].recommended);
            assert_eq!(generate("gemini-ready-high").await, StatusCode::OK);

            *listing.write().await = json!({"models": [ready, {
                "name": format!("models/{pending}"), "supportedEffortLevels": ["high"]
            }]});
            let opened = menu().await;
            assert_eq!(opened.len(), 3, "{opened:?}");
            assert!(opened.contains(&format!("models/{slug}")));
            assert_eq!(generate(&slug).await, StatusCode::OK);
            assert_eq!(generate(&format!("{pending}-low")).await, StatusCode::BAD_REQUEST);
            *listing.write().await = initial;
            assert_eq!(menu().await, expected);
            assert_eq!(generate(&slug).await, StatusCode::BAD_REQUEST, "revoked {pending}");
            let captured = calls.lock().await;
            assert_eq!(captured.len(), 2, "{captured:?}");
            for ((uri, body), id) in captured.iter().zip(ids) {
                assert_eq!(uri, &format!("/v1beta/models/{id}:generateContent"));
                assert_eq!(body["generationConfig"]["thinkingConfig"]["thinkingLevel"], "HIGH");
            }
            proxy.abort();
            server.abort();
        }
    }

    #[tokio::test]
    async fn antigravity_future_catalog_hot_reload_through_gateway() {
        let catalog = Arc::new(RwLock::new(json!({
            "schema_version": 2, "etag": "future-1",
            "models": [{
                "id": "gemini-future-test", "vendor": "Google", "capability": "chat",
                "display_name": "Gemini Future Test", "supported_clients": ["antigravity"],
                "reasoning_levels": ["xhigh", "low", "high", "high"]
            }]
        })));
        let listing = Arc::new(RwLock::new(json!({"models": [{
            "name":"models/gemini-future-test",
            "supportedEffortLevels":["low","medium","high","xhigh"]
        }]})));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (base, server, _) = mock_agy_upstream(Arc::clone(&catalog), listing, Arc::clone(&calls)).await;
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut state = read_switch_state(&paths);
        state.base_url = base.clone();
        crate::config::save_switch_state(&paths, &state).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1beta/models", listener.local_addr().unwrap());
        let proxy = tokio::spawn(serve_proxy_on_listener(listener, paths.clone()));
        let client = Client::builder().no_proxy().build().unwrap();
        let cold = client.post(format!("{url}/gemini-future-test-medium:generateContent"))
            .json(&json!({})).send().await.unwrap();
        assert_eq!(cold.status(), StatusCode::BAD_REQUEST);
        assert!(calls.lock().await.is_empty());
        let menu = client.get(&url).send().await.unwrap().json::<Value>().await.unwrap();
        let variants = menu["models"].as_array().unwrap();
        assert_eq!(variants.len(), 3, "{menu}");
        for (variant, effort) in variants.iter().zip(["low", "high", "xhigh"]) {
            let slug = format!("gemini-future-test-{effort}");
            assert_eq!(variant["name"], format!("models/{slug}"));
            assert_eq!(variant["displayName"], format!("Gemini Future Test ({})", effort_label(effort)));
            let result = client.post(format!("{url}/{slug}:streamGenerateContent?alt=sse"))
                .json(&json!({"generationConfig":{"thinkingConfig":{"thinkingBudget":1024}}}))
                .send().await.unwrap();
            assert_eq!(result.status(), StatusCode::OK);
            let captured = calls.lock().await;
            let (uri, body) = captured.last().unwrap();
            assert_eq!(uri, "/v1beta/models/gemini-future-test:streamGenerateContent?alt=sse");
            let thinking = &body["generationConfig"]["thinkingConfig"];
            assert_eq!(thinking["thinkingLevel"], effort.to_ascii_uppercase());
            assert!(thinking.get("thinkingBudget").is_none());
        }
        for blocked in ["medium", "max", "minimal", "off", "none"] {
            let response = client.post(format!("{url}/gemini-future-test-{blocked}:generateContent"))
                .json(&json!({})).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{blocked}");
        }
        {
            let mut latest = catalog.write().await;
            latest["models"][0]["reasoning_levels"] = json!(["low"]);
            latest["models"].as_array_mut().unwrap().push(json!({
                "id": "gemini-pending", "vendor": "Google", "capability": "chat",
                "reasoning_levels": ["low", "high"], "supported_clients": ["antigravity"]
            }));
        }
        let refresh = shared_catalog_cache().get_or_fetch_unified_catalog(Some(&paths), &base, true, None, true).await;
        assert!(matches!(refresh, UnifiedCatalogOutcome::Hit(_)));
        let stale = client.post(format!("{url}/gemini-future-test-xhigh:generateContent"))
            .json(&json!({})).send().await.unwrap();
        assert_eq!(stale.status(), StatusCode::BAD_REQUEST);
        let unlisted = client.post(format!("{url}/gemini-pending-high:generateContent"))
            .json(&json!({})).send().await.unwrap();
        assert_eq!(unlisted.status(), StatusCode::BAD_REQUEST);
        assert_eq!(calls.lock().await.len(), 3);
        let menu = client.get(&url).send().await.unwrap().json::<Value>().await.unwrap();
        assert_eq!(menu["models"].as_array().unwrap().len(), 1);
        assert_eq!(menu["models"][0]["name"], "models/gemini-future-test-low");
        proxy.abort();
        server.abort();
    }

    #[test]
    fn future_google_levels_follow_listing_and_do_not_take_custom_slots() {
        let name = "gemini-future-test";
        let catalog = json!({"schema_version":2,"models":[{
            "id":name,"vendor":"Google","supported_clients":["antigravity"],
            "reasoning_levels":["low","medium","high","xhigh"],"display_name":"Future Model"
        }]});
        let pricing = parse_pricing_metadata(&catalog);
        let mut upstream: Vec<Value> = (0..35).map(|index| json!({"name":format!("models/custom-{index}")})).collect();
        upstream.push(json!({"name":name,"supportedEffortLevels":["XHIGH","low","high"]}));
        let listing = json!({"models":upstream});
        let options = build_antigravity_model_options(&listing, &pricing, &HashMap::new(),
            &ClientModelFilter { mode: ModelFilterMode::All, enabled_ids: vec![] });
        let option = options.models.iter().find(|option| option.id == name).unwrap();
        assert_eq!(option.display_name, "Future Model");
        assert_eq!(option.effort_levels, ["low", "high", "xhigh"]);
        assert_eq!(option.antigravity_custom_slots, Some(0));
        assert!(options.models.iter().filter(|model| model.id != name)
            .all(|model| model.antigravity_custom_slots == Some(1)));
        let (menu, routes) = expand_models_catalog(listing.clone(), &pricing);
        assert_eq!(menu["models"].as_array().unwrap().len(), 32 + 3);
        assert!(resolve_synthetic_route("gemini-future-test-medium", &routes, &pricing).is_none());
        for override_value in [json!({"supported_clients":["codex"]}), json!({"reasoning_levels":[]}),
            json!({"reasoning_levels":["off"]}), json!({"client_overrides":{"antigravity":{"visible":false}}})] {
            let mut changed = catalog.clone();
            changed["models"][0].as_object_mut().unwrap().extend(override_value.as_object().unwrap().clone());
            let restricted = parse_pricing_metadata(&changed);
            for cache in [&routes, &SyntheticRoutes::default()] {
                assert!(resolve_synthetic_route("gemini-future-test-low", cache, &restricted).is_none());
            }
            let (updated, _) = expand_models_catalog(listing.clone(), &restricted);
            assert!(!updated.to_string().contains("gemini-future-test-low"));
        }
    }

    #[test]
    fn antigravity_helium_has_four_native_variants_and_routes_even_without_pricing() {
        let levels = ["low", "medium", "high", "xhigh"];
        let catalog = json!({"models": [{
            "id": "gemini-helium", "capability": "chat", "supported_clients": ["antigravity"],
            "reasoning_levels": ["minimal", "low", "medium", "high", "xhigh"]
        }]});
        let pricing = parse_pricing_metadata(&catalog);
        assert_eq!(simple_mode_roster_for_app(AppId::Antigravity, &pricing), ["gemini-helium"]);
        let upstream = json!({"models": [{"name": "models/gemini-helium"}]});
        for metadata in [&pricing, &PricingCache::default()] {
            let (expanded, routes) = expand_models_catalog(upstream.clone(), metadata);
            let variants: Vec<_> = expanded["models"].as_array().unwrap().iter()
                .filter(|model| model["name"].as_str().unwrap().contains("helium"))
                .collect();
            assert_eq!(variants.len(), 4);
            for ((variant, effort), label) in variants.iter().zip(levels).zip(["Low", "Medium", "High", "XHigh"]) {
                let id = format!("gemini-helium-{effort}");
                assert_eq!(variant["name"], format!("models/{id}"));
                assert_eq!(variant["displayName"], format!("Gemini Helium ({label})"));
                assert_eq!(variant["supportedEffortLevels"], json!(levels));
                assert!(agy_native("gemini-helium", metadata));
                let route = resolve_synthetic_route(&id, &SyntheticRoutes::default(), metadata).unwrap();
                assert_eq!(route.base_model, "gemini-helium");
                assert_eq!(route.effort, effort);
                assert_eq!(routes.get(&id), Some(&route));
            }
            assert!(resolve_synthetic_route("gemini-helium-max", &routes, metadata).is_none());
        }
    }

    #[test]
    fn antigravity_helium_intersects_list_and_catalog_for_menu_and_cached_routes() {
        let generic = json!(["minimal", "low", "medium", "high", "xhigh"]);
        for (listed, catalog, expected) in [
            (Value::Null, Value::Null, &[] as &[&str]),
            (json!(["high"]), Value::Null, &["high"]),
            (json!([" HIGH ", "high"]), generic.clone(), &["high"]),
            (Value::Null, json!(["xhigh", "low"]), &["low", "xhigh"]),
            (json!(["high", "low"]), json!(["medium", "high"]), &["high"]),
            (json!(["low"]), json!(["high"]), &[]),
            (json!(["off"]), generic.clone(), &[]),
            (json!(["minimal"]), Value::Null, &[]),
            (generic.clone(), json!(["off"]), &[]),
            (Value::Null, json!(["minimal"]), &[]),
            (Value::Null, json!(["max"]), &[]),
        ] {
            let mut upstream = json!({"models": [{"name": "models/gemini-helium"}]});
            let mut metadata = json!({"models": [{"id": "gemini-helium"}]});
            if !listed.is_null() {
                upstream["models"][0]["supportedEffortLevels"] = listed.clone();
            }
            if !catalog.is_null() {
                metadata["models"][0]["reasoning_levels"] = catalog.clone();
            }
            let pricing = parse_pricing_metadata(&metadata);
            let (expanded, routes) = expand_models_catalog(upstream, &pricing);
            let models = expanded["models"].as_array().unwrap();
            let case = format!("list={listed}, catalog={catalog}");
            assert_eq!(models.len(), expected.len().max(1), "{case}");
            for (index, model) in models.iter().enumerate() {
                let name = expected.get(index).map_or_else(
                    || "models/gemini-helium".to_string(),
                    |level| format!("models/gemini-helium-{level}"),
                );
                assert_eq!(model["name"], name, "{case}");
                if !listed.is_null() || !catalog.is_null() {
                    assert_eq!(model["supportedEffortLevels"], json!(expected), "{case}");
                }
            }
            for effort in AGY_GOOGLE_EFFORTS {
                let id = format!("gemini-helium-{effort}");
                let allowed = expected.contains(effort);
                assert_eq!(routes.get(&id).is_some(), allowed, "{case}: {id}");
                for cache in [&pricing, &PricingCache::default()] {
                    let route = resolve_synthetic_route(&id, &routes, cache);
                    assert_eq!(route.is_some(), allowed, "{case}: {id}");
                }
            }
        }
    }

    #[test]
    fn antigravity_helium_cold_routes_respect_explicit_catalog_limits() {
        for level in ["off", "minimal", "max", "high"] {
            let pricing = parse_pricing_metadata(&json!({"models": [{
                "id": "gemini-helium", "reasoning_levels": [level]
            }]}));
            for effort in AGY_GOOGLE_EFFORTS {
                let id = format!("gemini-helium-{effort}");
                let route = resolve_synthetic_route(&id, &Default::default(), &pricing);
                assert_eq!(route.is_some(), level == *effort, "{level}: {id}");
            }
        }
    }

    #[test]
    fn expand_models_catalog_prettifies_gemini4_and_enforces_32_custom_cap() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "gemini-4-argon", "reasoning_levels": ["low", "medium", "high"]},
                {"model_name": "gemini-4-carbon", "reasoning_levels": ["low", "medium", "high"]},
                {"model_name": "gemini-4-hydrogen", "reasoning_levels": ["low", "medium", "high", "xhigh"]},
                {"model_name": "gemini-4-neon", "reasoning_levels": ["low", "medium", "high", "xhigh"]},
                {"model_name": "claude-opus-5-5", "reasoning_levels": ["low", "medium", "high"]},
                {"model_name": "claude-sonnet-5-5", "reasoning_levels": ["low", "medium", "high"]},
                {"model_name": "gemini-3.1-flash-image"}
            ]
        }));

        let mut upstream_models = vec![
            json!({"name": "models/gemini-4-argon", "displayName": "gemini-4-argon"}),
            json!({"name": "models/gemini-4-carbon", "displayName": "gemini-4-carbon"}),
            json!({"name": "models/gemini-4-hydrogen", "displayName": "gemini-4-hydrogen"}),
            json!({"name": "models/gemini-4-neon", "displayName": "gemini-4-neon"}),
            json!({"name": "models/gemini-3.1-pro-preview", "displayName": "gemini-3.1-pro-preview"}),
            json!({"name": "models/claude-opus-5-5", "displayName": "claude-opus-5-5"}),
            json!({"name": "models/claude-sonnet-5-5", "displayName": "claude-sonnet-5-5"}),
            json!({"name": "models/claude-opus-4-8", "displayName": "claude-opus-4-8"}),
            json!({"name": "models/claude-haiku-4-5", "displayName": "claude-haiku-4-5"}),
            json!({"name": "models/claude-haiku-4-5-20251001", "displayName": "claude-haiku-4-5-20251001"}),
            json!({"name": "models/kimi-k3", "displayName": "kimi-k3"}),
            json!({"name": "models/k3", "displayName": "k3"}),
            json!({"name": "models/deepseek-v4.1-flash", "displayName": "deepseek-v4.1-flash"}),
            json!({"name": "models/deepseek-v4.1-flash-1017", "displayName": "deepseek-v4.1-flash-1017"}),
            json!({"name": "models/gpt-6.2-sol", "displayName": "gpt-6.2-sol"}),
            json!({"name": "models/hy4flash-free", "displayName": "hy4flash-free"}),
        ];
        for i in 0..38 {
            upstream_models.push(json!({
                "name": format!("models/z-extra-model-{i:02}"),
                "displayName": format!("z-extra-model-{i:02}")
            }));
        }

        let (expanded, routes) = expand_models_catalog(json!({ "models": upstream_models }), &pricing);
        let list = expanded["models"].as_array().unwrap();
        let names: Vec<&str> = list.iter().map(|m| m["name"].as_str().unwrap()).collect();
        let displays: Vec<&str> = list
            .iter()
            .map(|m| m["displayName"].as_str().unwrap())
            .collect();

        assert!(displays.contains(&"Gemini 4 Argon (Low)"));
        assert!(displays.contains(&"Gemini 4 Carbon (High)"));
        assert!(displays.contains(&"Gemini 4 Hydrogen (XHigh)"));
        assert!(displays.contains(&"Gemini 4 Neon (XHigh)"));
        assert!(displays.contains(&"Claude Opus 5.5 (High)"));
        assert!(displays.contains(&"Claude Sonnet 5.5 (Medium)"));
        assert!(displays.contains(&"Claude Opus 4.8"));
        assert!(displays.contains(&"GPT-6.2 Sol"));
        assert!(displays.contains(&"DeepSeek V4.1 Flash"));
        // Dated snapshot ids are independent locked-version models, not aliases.
        assert!(names.contains(&"models/deepseek-v4.1-flash-1017"));

        assert!(!names.contains(&"models/claude-haiku-4-5-20251001"));
        assert!(!names.contains(&"models/k3"));
        assert!(!names.contains(&"models/hy4flash-free"));
        assert!(names.contains(&"models/gemini-3.1-flash-image"));
        assert!(names.contains(&"models/gemini-3.1-pro-low"));

        let custom_count = names
            .iter()
            .filter(|name| !name.starts_with("models/gemini-"))
            .count();
        assert!(
            custom_count <= AGY_MAX_CUSTOM_PLACEHOLDERS,
            "expected <= 32 custom models, got {custom_count}"
        );
        assert_eq!(custom_count, AGY_MAX_CUSTOM_PLACEHOLDERS);

        assert_eq!(
            routes.get("gemini-4-neon-xhigh"),
            Some(&SyntheticRoute {
                base_model: "gemini-4-neon".to_string(),
                effort: "xhigh".to_string()
            })
        );
    }

    #[test]
    fn inject_thinking_effort_sets_level_and_removes_conflicting_budget() {
        let raw = br#"{
            "contents": [{"role":"user","parts":[{"text":"hi"}]}],
            "generationConfig": {
                "maxOutputTokens": 128,
                "thinkingConfig": {
                    "thinkingBudget": 8192,
                    "thinking_budget": 4096,
                    "thinking_level": "LOW"
                }
            }
        }"#;

        let out_bytes = inject_thinking_effort(raw, "high");
        let parsed: Value = serde_json::from_slice(&out_bytes).unwrap();
        let tc = parsed["generationConfig"]["thinkingConfig"]
            .as_object()
            .unwrap();
        assert_eq!(tc.get("thinkingLevel").and_then(Value::as_str), Some("HIGH"));
        assert_eq!(tc.get("includeThoughts").and_then(Value::as_bool), Some(true));
        assert!(!tc.contains_key("thinkingBudget"));
        assert!(!tc.contains_key("thinking_budget"));
        assert!(!tc.contains_key("thinking_level"));
    }

    #[test]
    fn resolve_synthetic_route_handles_restart_fallback() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "gemini-3.8-flash", "reasoning_levels": ["low", "medium", "high"]}
            ]
        }));
        let empty_routes = SyntheticRoutes::default();

        assert_eq!(
            resolve_synthetic_route("gemini-3.8-flash-medium", &empty_routes, &pricing),
            Some(SyntheticRoute {
                base_model: "gemini-3.8-flash".to_string(),
                effort: "medium".to_string()
            })
        );
        assert_eq!(
            resolve_synthetic_route("gemini-3.1-pro-preview-high", &empty_routes, &pricing),
            Some(SyntheticRoute {
                base_model: "gemini-3.1-pro-preview".to_string(),
                effort: "high".to_string()
            })
        );
        assert_eq!(
            resolve_synthetic_route("gemini-3.1-pro-low", &empty_routes, &pricing),
            Some(SyntheticRoute {
                base_model: "gemini-3.1-pro-preview".to_string(),
                effort: "low".to_string()
            })
        );
        assert_eq!(
            resolve_synthetic_route("gemini-3.8-flash-max", &empty_routes, &pricing),
            None
        );
        assert_eq!(
            resolve_synthetic_route("claude-opus-4-6", &empty_routes, &pricing),
            None
        );
    }

    #[test]
    fn build_codex_models_catalog_maps_openai_response_models_and_efforts() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "swe-2", "reasoning_levels": ["medium", "high", "max"]},
                {"model_name": "deepseek-v4-pro", "description": "DeepSeek V4 Pro。开源 MoE 旗舰，长程编码与智能体。 上下文 1M。"}
            ]
        }));
        let upstream = json!({
            "data": [
                {"id": "claude-opus-4-8", "supported_endpoint_types": ["anthropic", "openai"]},
                {"id": "gemini-3.8-flash", "supported_endpoint_types": ["gemini", "openai", "anthropic"]},
                {"id": "deepseek-v4-pro", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "deepseek-v4.1-flash", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "deepseek-v4.1-flash-1017", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "kimi-k3", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "k3", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "hy4flash-free", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-image-2", "supported_endpoint_types": ["openai-response"]},
                {"id": "codex-auto-review", "supported_endpoint_types": ["openai-response"]},
                {"id": "swe-2", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });

        let catalog = build_codex_models_catalog(&upstream, &pricing, None);
        let models = catalog["models"].as_array().unwrap();
        let slugs: Vec<&str> = models.iter().map(|m| m["slug"].as_str().unwrap()).collect();

        assert_eq!(
            slugs,
            vec![
                "gpt-6.2-sol",
                "swe-2",
                "claude-opus-4-8",
                "deepseek-v4.1-flash",
                "deepseek-v4.1-flash-1017",
                "gemini-3.8-flash",
                "kimi-k3",
                "codex-auto-review"
            ]
        );
        assert!(slugs.contains(&"deepseek-v4.1-flash-1017"));
        assert!(!slugs.contains(&"k3"));
        assert!(!slugs.contains(&"hy4flash-free"));
        assert!(!slugs.contains(&"gpt-image-2"));

        let sol = &models[0];
        assert_eq!(sol["display_name"].as_str(), Some("GPT-6.2 Sol"));
        assert_eq!(sol["description"].as_str(), Some("1M · 6.2 编程与智能体主力"));
        assert_eq!(sol["context_window"].as_u64(), Some(1_000_000));
        assert_eq!(sol["visibility"].as_str(), Some("list"));
        assert_eq!(sol["experimental_supported_tools"], json!([]));
        assert!(!sol["base_instructions"].as_str().unwrap().is_empty());

        let swe = &models[1];
        assert_eq!(swe["context_window"].as_u64(), Some(262_000));
        let swe_efforts: Vec<&str> = swe["supported_reasoning_levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["effort"].as_str().unwrap())
            .collect();
        assert_eq!(swe_efforts, vec!["medium", "high", "max"]);

        let ds = &models[3];
        assert_eq!(ds["display_name"].as_str(), Some("DeepSeek V4.1 Flash"));

        let review = models.last().unwrap();
        assert_eq!(review["visibility"].as_str(), Some("hide"));
    }

    #[test]
    fn build_codex_models_catalog_whitelists_input_modalities() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "claude-opus-4-8", "input_modalities": ["Text", "pdf", "IMAGE", "video", "document"]},
                {"model_name": "gemini-3.8-flash", "input_modalities": ["pdf", "video"]},
                {"model_name": "swe-2-1", "input_modalities": ["text", "image", "audio", "pdf"]}
            ]
        }));
        let upstream = json!({
            "data": [
                {"id": "claude-opus-4-8", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "gemini-3.8-flash", "supported_endpoint_types": ["openai", "openai-response", "gemini"]},
                {"id": "swe-2-1", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });

        let catalog = build_codex_models_catalog(&upstream, &pricing, None);
        let models = catalog["models"].as_array().unwrap();
        assert!(!models.is_empty());

        for row in models {
            let mods: Vec<&str> = row["input_modalities"]
                .as_array()
                .expect("input_modalities must be an array")
                .iter()
                .map(|m| m.as_str().unwrap())
                .collect();
            assert!(
                !mods.is_empty(),
                "every catalog row must carry at least one modality"
            );
            assert!(
                mods.iter().all(|m| matches!(*m, "text" | "image" | "audio")),
                "input_modalities {:?} for {} contains a value outside the Codex enum",
                mods,
                row["slug"].as_str().unwrap_or("?")
            );
        }

        let claude = models.iter().find(|m| m["slug"] == "claude-opus-4-8").unwrap();
        assert_eq!(claude["input_modalities"], json!(["text", "image"]));

        // Unknown-only input collapses onto the guaranteed text fallback.
        let gemini = models.iter().find(|m| m["slug"] == "gemini-3.8-flash").unwrap();
        assert_eq!(gemini["input_modalities"], json!(["text"]));

        // Audio is part of the client enum and must survive filtering.
        let swe = models.iter().find(|m| m["slug"] == "swe-2-1").unwrap();
        assert_eq!(swe["input_modalities"], json!(["text", "image", "audio"]));
    }

    #[test]
    fn finalize_local_catalog_rows_strips_poisoned_pdf_modalities() {
        let mut rows = vec![
            json!({"slug": "claude-opus-4-8", "input_modalities": ["text", "pdf", "image"]}),
            json!({"slug": "gemini-3.8-flash", "input_modalities": ["pdf", "video"]}),
            json!({"slug": "no-modality-row"}),
            json!({"slug": "mixed-case-row", "input_modalities": ["PDF", "Image", "TEXT", "audio", "image"]}),
            json!({"slug": "no-text-row", "input_modalities": ["image", "audio"]}),
        ];
        finalize_local_catalog_rows_impl(&mut rows, true);

        assert_eq!(rows[0]["input_modalities"], json!(["text", "image"]));
        assert_eq!(rows[1]["input_modalities"], json!(["text"]));
        assert_eq!(rows[2]["input_modalities"], json!(["text"]));
        assert_eq!(rows[3]["input_modalities"], json!(["image", "text", "audio"]));
        assert_eq!(rows[4]["input_modalities"], json!(["text", "image", "audio"]));
    }

    #[test]
    fn build_claude_models_catalog_filters_to_real_claude_models() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {
                    "model_name": "claude-opus-5",
                    "description": "Claude Opus 5。仅支持 Claude Code 客户端使用，其他客户端上游会报错。反代渠道，价格更便宜。最强 Claude 档的反代入口。 上下文 1M。"
                }
            ]
        }));
        let upstream = json!({
            "data": [
                {"id": "gpt-6.2-sol", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "deepseek-v4-pro", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "deepseek-v4.1-flash", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "deepseek-v4.1-flash-1017", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "gemini-3.8-flash", "owned_by": "google gemini", "supported_endpoint_types": ["gemini", "anthropic"]},
                {"id": "gemma-3-27b", "owned_by": "google gemini", "supported_endpoint_types": ["gemini", "anthropic"]},
                {"id": "kimi-k3", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "k3", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "gpt-image-2", "owned_by": "openai", "supported_endpoint_types": ["image-generation", "anthropic"]},
                {"id": "jev-latest", "owned_by": "systemone", "supported_endpoint_types": ["systemone", "anthropic"]},
                {"id": "hy4flash-free", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "claude-haiku-4-5-20251001", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-haiku-4-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-haiku-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-sonnet-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-opus-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-opus-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-fable-5-2", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]}
            ]
        });

        let catalog = build_claude_models_catalog(&upstream, &pricing);
        let data = catalog["data"].as_array().unwrap();
        let ids: Vec<&str> = data.iter().map(|m| m["id"].as_str().unwrap()).collect();

        assert_eq!(
            ids,
            vec![
                "claude-opus-5-5",
                "claude-opus-5",
                "claude-sonnet-5-5",
                "claude-fable-5-2",
                "claude-haiku-5-5",
                "claude-haiku-4-5",
                "gpt-6.2-sol",
                "deepseek-v4.1-flash",
                "deepseek-v4.1-flash-1017",
                "gemini-3.8-flash",
                "kimi-k3"
            ]
        );
        assert!(!ids.contains(&"claude-haiku-4-5-20251001"));
        assert!(!ids.contains(&"deepseek-v4-pro"));
        assert!(ids.contains(&"deepseek-v4.1-flash-1017"));
        assert!(ids.contains(&"gemini-3.8-flash"));
        assert!(!ids.contains(&"gemma-3-27b"));
        assert!(!ids.contains(&"k3"));
        assert!(!ids.contains(&"gpt-image-2"));
        assert!(!ids.contains(&"jev-latest"));
        assert!(!ids.contains(&"hy4flash-free"));

        // Every entry sets supports_1m = false to eliminate duplicate "[1m]" rows in Claude Desktop.
        assert!(data.iter().all(|m| m["supports_1m"].as_bool() == Some(false)));
        // Every entry advertises an effort ceiling so Claude Desktop renders the effort selector.
        assert!(data
            .iter()
            .all(|m| matches!(m["max_effort_level"].as_str(), Some("low" | "medium" | "high" | "xhigh" | "max"))));

        assert_eq!(data[0]["display_name"].as_str(), Some("Claude Opus 5.5"));
        assert_eq!(data[0]["is_family_default"].as_bool(), Some(true));
        assert_eq!(data[0]["max_input_tokens"].as_u64(), Some(1_000_000));
        assert_eq!(data[1]["description"].as_str(), Some("1M · 旗舰推理与编码"));
        assert!(data[1].get("is_family_default").is_none());
        assert_eq!(data[2]["is_family_default"].as_bool(), Some(true));
        assert_eq!(data[5]["max_input_tokens"].as_u64(), Some(200_000));
        // Non-Claude Tako models omit anthropic_family_tier / is_family_default so Claude's
        // internal tier aliases stay cleanly pinned to Claude models.
        assert_eq!(data[6]["id"].as_str(), Some("gpt-6.2-sol"));
        assert_eq!(data[6]["display_name"].as_str(), Some("GPT-6.2 Sol"));
        assert!(data[6].get("anthropic_family_tier").is_none());
        assert!(data[6].get("is_family_default").is_none());
    }

    #[test]
    fn filter_claude_models_catalog_handles_recommended_custom_all_and_fallback() {
        let pricing = PricingCache::default();
        let upstream = json!({
            "data": [
                {"id": "claude-opus-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-opus-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-sonnet-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-fable-5-2", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-haiku-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-haiku-4-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]}
            ]
        });

        let full = build_claude_models_catalog(&upstream, &pricing);

        let rec = filter_claude_models_catalog(&full, &ClientModelFilter::default_claude());
        let rec_data = rec["data"].as_array().unwrap();
        let rec_ids: Vec<&str> = rec_data.iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(
            rec_ids,
            vec![
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-fable-5-2",
                "claude-haiku-5-5"
            ]
        );
        assert!(rec_data
            .iter()
            .all(|m| m["is_family_default"].as_bool() == Some(true)));
        assert_eq!(rec["first_id"].as_str(), Some("claude-opus-5-5"));
        assert_eq!(rec["last_id"].as_str(), Some("claude-haiku-5-5"));

        let custom = filter_claude_models_catalog(
            &full,
            &ClientModelFilter {
                mode: ModelFilterMode::Custom,
                enabled_ids: vec!["claude-opus-5".to_string(), "claude-haiku-4-5".to_string()],
            },
        );
        let custom_data = custom["data"].as_array().unwrap();
        let custom_ids: Vec<&str> = custom_data.iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(custom_ids, vec!["claude-opus-5", "claude-haiku-4-5"]);
        assert_eq!(custom_data[0]["is_family_default"].as_bool(), Some(true));
        assert_eq!(custom_data[1]["is_family_default"].as_bool(), Some(true));

        let fallback = filter_claude_models_catalog(
            &full,
            &ClientModelFilter {
                mode: ModelFilterMode::Custom,
                enabled_ids: vec!["claude-nonexistent".to_string()],
            },
        );
        let fallback_ids: Vec<&str> = fallback["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            fallback_ids,
            vec![
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-fable-5-2",
                "claude-haiku-5-5"
            ]
        );

        let all = filter_claude_models_catalog(
            &full,
            &ClientModelFilter {
                mode: ModelFilterMode::All,
                enabled_ids: vec![],
            },
        );
        let all_data = all["data"].as_array().unwrap();
        assert_eq!(all_data.len(), 6);
        assert!(all_data[1].get("is_family_default").is_none());

        let empty_perf = HashMap::new();
        let ui_opts = build_claude_model_options(
            &upstream,
            &pricing,
            &empty_perf,
            &ClientModelFilter::default_claude(),
        );
        assert_eq!(ui_opts.visible_count, 4);
        assert_eq!(ui_opts.total_count, 6);
        assert_eq!(ui_opts.models[0].family, "Claude");
        assert!(ui_opts.models[0].visible);
        assert!(!ui_opts.models[1].visible);
    }

    #[test]
    fn claude_inference_models_carry_tier_and_effort() {
        let pricing = PricingCache::default();
        let upstream = json!({
            "data": [
                {"id": "claude-opus-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "gpt-6.2-sol", "owned_by": "openai", "supported_endpoint_types": ["anthropic"]},
                {"id": "deepseek-v4.1-flash", "owned_by": "openai", "supported_endpoint_types": ["anthropic"]},
                {"id": "swe-2-1", "owned_by": "openai", "supported_endpoint_types": ["anthropic"]}
            ]
        });
        let full = build_claude_models_catalog(&upstream, &pricing);
        let models = build_claude_inference_models(&full, &ClientModelFilter::default_claude());
        let arr = models.as_array().unwrap();
        assert_eq!(arr.len(), 4);

        let opus = &arr[0];
        assert_eq!(opus["name"].as_str(), Some("claude-opus-5-5"));
        assert_eq!(opus["labelOverride"].as_str(), Some("Claude Opus 5.5"));
        assert_eq!(opus["anthropicFamilyTier"].as_str(), Some("opus"));
        assert_eq!(opus["isFamilyDefault"].as_bool(), Some(true));
        assert_eq!(opus["maxEffort"].as_str(), Some("max"));
        assert!(opus.get("behavesAs").is_none());

        // Non-Claude models are wire-encoded with `claude-tako-<safe-base16>` + `labelOverride` + `behavesAs`
        let gpt = &arr[1];
        let gpt_wire = gpt["name"].as_str().unwrap();
        assert!(gpt_wire.starts_with(CLAUDE_TAKO_MODEL_WIRE_PREFIX));
        assert!(!gpt_wire.contains("gpt"));
        assert_eq!(decode_claude_wire_model_id(gpt_wire).as_deref(), Some("gpt-6.2-sol"));
        assert_eq!(gpt["labelOverride"].as_str(), Some("GPT-6.2 Sol"));
        assert_eq!(gpt["behavesAs"].as_str(), Some("claude-sonnet-5-5"));
        assert_eq!(gpt["maxEffort"].as_str(), Some("max"));
        assert!(gpt.get("anthropicFamilyTier").is_none());
        assert!(gpt.get("isFamilyDefault").is_none());

        // Local gateway request normalization decodes the wire alias (even with `[1m]`) back to upstream ID
        let req_body = format!(r#"{{"model":"{gpt_wire}[1m]","max_tokens":64}}"#);
        let normalized: Value =
            serde_json::from_slice(&normalize_claude_request_body(req_body.as_bytes())).unwrap();
        assert_eq!(normalized["model"].as_str(), Some("gpt-6.2-sol"));

        // Verify safe alphabet never produces any blocked vendor token across all model names
        for raw in [
            "gpt-6.2-sol",
            "gpt-6.2-astra",
            "deepseek-v4.1-flash",
            "swe-2",
            "glm-5.3",
            "kimi-k3.1-pro",
            "grok-4.7",
            "minimax-m3",
            "mimo-v2.6-pro",
            "abab-test",
        ] {
            let wire = encode_claude_wire_model_id(raw);
            let suffix = wire.strip_prefix(CLAUDE_TAKO_MODEL_WIRE_PREFIX).unwrap();
            assert!(suffix
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'u'..=b'z').contains(&b)));
            assert_eq!(decode_claude_wire_model_id(&wire).as_deref(), Some(raw));
        }
    }

    #[test]
    fn filter_codex_models_catalog_preserves_hidden_review_and_filters_visible() {
        let pricing = PricingCache::default();
        let upstream = json!({
            "data": [
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "swe-2-1", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "claude-opus-4-8", "supported_endpoint_types": ["anthropic", "openai"]},
                {"id": "deepseek-v4-pro", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "deepseek-v4.1-flash", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gemini-3.8-flash", "supported_endpoint_types": ["gemini", "openai"]},
                {"id": "kimi-k3", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "codex-auto-review", "supported_endpoint_types": ["openai-response"]}
            ]
        });

        let full = build_codex_models_catalog(&upstream, &pricing, None);
        let rec_filter = ClientModelFilter {
            mode: ModelFilterMode::Recommended,
            enabled_ids: vec![],
        };
        let rec = filter_codex_models_catalog(&full, &rec_filter);
        let rec_slugs: Vec<&str> = rec["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        assert_eq!(
            rec_slugs,
            vec![
                "gpt-6.2-sol",
                "swe-2-1",
                "deepseek-v4.1-flash",
                "codex-auto-review"
            ]
        );
        assert_eq!(
            rec["models"].as_array().unwrap().last().unwrap()["visibility"].as_str(),
            Some("hide")
        );

        let custom = filter_codex_models_catalog(
            &full,
            &ClientModelFilter {
                mode: ModelFilterMode::Custom,
                enabled_ids: vec!["kimi-k3".to_string()],
            },
        );
        let custom_slugs: Vec<&str> = custom["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        assert_eq!(custom_slugs, vec!["kimi-k3", "codex-auto-review"]);

        let fallback = filter_codex_models_catalog(
            &full,
            &ClientModelFilter {
                mode: ModelFilterMode::Custom,
                enabled_ids: vec!["missing-model".to_string()],
            },
        );
        let fallback_slugs: Vec<&str> = fallback["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        assert_eq!(
            fallback_slugs,
            vec!["gpt-6.2-sol", "swe-2-1", "claude-opus-4-8", "codex-auto-review"]
        );

        let empty_perf = HashMap::new();
        let ui_opts = build_codex_model_options(&upstream, &pricing, &empty_perf, &rec_filter);
        assert_eq!(ui_opts.visible_count, 3);
        assert_eq!(ui_opts.total_count, 6);
        assert!(!ui_opts.models.iter().any(|m| m.id == "codex-auto-review"));
    }

    #[test]
    fn codex_series_fold_keeps_latest_and_preserves_selected_older() {
        assert_eq!(
            latest_codex_series_ids([
                "gpt-6.2-sol",
                "gpt-6.3-astra",
                "gpt-6.2-astra",
                "GPT-6-Astra",
                "gpt-6.1-terra",
                "gpt-5.6-terra",
                "gpt-6-luna",
                "gpt-6.4-luna",
                "swe-2-1",
                "gpt-6.3-astra-20260101",
            ]),
            vec![
                "gpt-6.3-astra".to_string(),
                "gpt-6.2-sol".to_string(),
                "gpt-6.1-terra".to_string(),
                "gpt-6.4-luna".to_string(),
            ]
        );
        // A longer version wins a shared prefix, and 6.10 beats 6.9.
        assert_eq!(
            latest_codex_series_ids(["gpt-6.9-sol", "gpt-6.10-sol", "gpt-6-sol"]),
            vec!["gpt-6.10-sol".to_string()]
        );
        assert!(latest_codex_series_ids(["swe-2-1", "claude-opus-5-5"]).is_empty());
        assert_eq!(codex_series_id("models/gpt-6.3-astra-20260101").as_deref(), Some("astra"));
        assert_eq!(codex_series_id("gpt-image-1"), None);

        let pricing = PricingCache::default();
        let upstream = json!({
            "data": [
                {"id": "gpt-6.3-astra", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.2-astra", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6-astra", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.1-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.1-terra", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6-luna", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "swe-2-1", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "codex-auto-review", "supported_endpoint_types": ["openai-response"]}
            ]
        });
        let full = build_codex_models_catalog(&upstream, &pricing, None);
        let selected_older = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec!["gpt-6.1-sol".to_string(), "swe-2-1".to_string()],
        };
        let filtered = filter_codex_models_catalog(&full, &selected_older);
        let rows = filtered["models"].as_array().unwrap();
        let vis = |slug: &str| {
            rows.iter()
                .find(|row| row["slug"].as_str() == Some(slug))
                .and_then(|row| row["visibility"].as_str())
        };
        // Selected older sol stays listed. Unselected older astra is folded,
        // not deleted. The review router stays hidden.
        assert_eq!(vis("gpt-6.1-sol"), Some("list"));
        assert_eq!(vis("gpt-6.2-astra"), Some("hide"));
        assert_eq!(vis("gpt-6-astra"), Some("hide"));
        assert_eq!(vis("swe-2-1"), Some("list"));
        assert_eq!(vis("codex-auto-review"), Some("hide"));
        assert!(rows.iter().any(|row| row["slug"] == "gpt-6.2-astra"));
        assert!(!rows.iter().any(|row| row["slug"] == "gpt-6.3-astra"));

        let empty = filter_codex_models_catalog(
            &json!({ "models": [] }),
            &ClientModelFilter {
                mode: ModelFilterMode::Custom,
                enabled_ids: vec!["gpt-6.2-sol".to_string()],
            },
        );
        assert!(empty["models"].as_array().unwrap().is_empty());
    }

    #[test]
    fn expand_models_catalog_with_filter_filters_before_placeholder_cap() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "gemini-4-neon", "reasoning_levels": ["low", "medium", "high", "xhigh"]},
                {"model_name": "swe-2", "reasoning_levels": ["medium", "high", "max"]}
            ]
        }));

        let mut upstream_models = vec![
            json!({"name": "models/gemini-4-neon", "displayName": "gemini-4-neon"}),
            json!({"name": "models/deepseek-v4.1-flash", "displayName": "deepseek-v4.1-flash"}),
            json!({"name": "models/swe-2", "displayName": "swe-2"}),
        ];
        for i in 0..38 {
            upstream_models.push(json!({
                "name": format!("models/z-extra-model-{i:02}"),
                "displayName": format!("z-extra-model-{i:02}")
            }));
        }
        let upstream = json!({ "models": upstream_models });

        let custom_filter = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec!["deepseek-v4.1-flash".to_string(), "swe-2".to_string()],
        };
        let (filtered, routes) =
            expand_models_catalog_with_filter(upstream.clone(), &pricing, Some(&custom_filter));
        let names: Vec<&str> = filtered["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["name"].as_str().unwrap())
            .collect();

        assert_eq!(
            names,
            vec![
                "models/deepseek-v4.1-flash",
                "models/swe-2-medium",
                "models/swe-2-high",
                "models/swe-2-max",
            ]
        );
        assert!(routes.get("gemini-4-neon-xhigh").is_some());

        let empty_perf = HashMap::new();
        let ui_opts =
            build_antigravity_model_options(&upstream, &pricing, &empty_perf, &custom_filter);
        assert_eq!(ui_opts.visible_count, 2);
        assert_eq!(ui_opts.total_count, 41);
        assert_eq!(
            ui_opts
                .models
                .iter()
                .find(|m| m.id == "gemini-4-neon")
                .map(|m| m.effort_levels.clone()),
            Some(vec![
                "low".to_string(),
                "medium".to_string(),
                "high".to_string(),
                "xhigh".to_string()
            ])
        );
    }

    #[test]
    fn snapshot_suffix_and_concise_descriptions_behave_cleanly() {
        assert_eq!(
            strip_dated_snapshot_suffix("claude-haiku-4-5-20251001"),
            Some("claude-haiku-4-5")
        );
        assert_eq!(
            strip_dated_snapshot_suffix("deepseek-v4.1-flash-1017"),
            Some("deepseek-v4.1-flash")
        );
        assert_eq!(strip_dated_snapshot_suffix("gpt-6.2-sol"), None);
        assert_eq!(strip_dated_snapshot_suffix("model-9999"), None);
        // A dated suffix is parsed for display, but it is no longer treated as a
        // duplicate alias: locked snapshot models stay listed next to the floating base.
        assert_eq!(
            strip_dated_snapshot_suffix("deepseek-v4.1-flash-1214"),
            Some("deepseek-v4.1-flash")
        );
        let dated_ids = [
            "deepseek-v4.1-flash",
            "deepseek-v4.1-flash-1017",
            "deepseek-v4.1-flash-1214",
        ];
        let dated_set: HashSet<String> = dated_ids.iter().map(|id| (*id).to_string()).collect();
        for id in dated_ids {
            assert!(
                !is_duplicate_alias(id, &dated_set),
                "{id} is an independent locked snapshot and must stay visible"
            );
        }
        // A full-date pin whose undated base is also listed is still an alias.
        let haiku_set: HashSet<String> = ["claude-haiku-4-5", "claude-haiku-4-5-20251001"]
            .iter()
            .map(|id| (*id).to_string())
            .collect();
        assert!(is_duplicate_alias("claude-haiku-4-5-20251001", &haiku_set));
        assert!(!is_duplicate_alias("claude-haiku-4-5", &haiku_set));
        // A full-date pin with no undated base in the catalog is its own model.
        let orphan: HashSet<String> = ["claude-haiku-4-5-20251001"]
            .iter()
            .map(|id| (*id).to_string())
            .collect();
        assert!(!is_duplicate_alias("claude-haiku-4-5-20251001", &orphan));
        // The short-alias dedupe is unchanged.
        let k3_set: HashSet<String> = ["k3", "kimi-k3"].iter().map(|id| (*id).to_string()).collect();
        assert!(is_duplicate_alias("k3", &k3_set));
        assert!(!is_duplicate_alias("kimi-k3", &k3_set));

        let sanitized = concise_model_description(
            "future-model-x",
            Some("Future Model X。仅支持 Claude Code 客户端使用，其他客户端上游会报错。反代渠道，价格更便宜。专注超快代码重构与单测生成。上下文 1M。"),
        );
        assert_eq!(sanitized, "专注超快代码重构与单测生成");
        assert_eq!(concise_model_description("unknown-empty", None), "Tako 托管模型");
    }

    #[test]
    fn dated_locked_snapshots_stay_visible_beside_the_floating_base() {
        // The public catalog lists the floating model and its locked pins as
        // separate rows. Every client picker must keep all three.
        let locked = [
            "deepseek-v4.1-flash",
            "deepseek-v4.1-flash-1017",
            "deepseek-v4.1-flash-1214",
        ];
        let pricing = PricingCache::default();
        let perf = HashMap::new();
        let all_filter = ClientModelFilter {
            mode: ModelFilterMode::All,
            enabled_ids: vec![],
        };

        let v1 = json!({
            "data": locked
                .iter()
                .map(|id| json!({"id": id, "supported_endpoint_types": ["openai", "openai-response", "anthropic"]}))
                .collect::<Vec<_>>()
        });
        for id in locked {
            let claude = build_claude_models_catalog(&v1, &pricing);
            let claude_ids: Vec<&str> = claude["data"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|m| m["id"].as_str())
                .collect();
            assert!(claude_ids.contains(&id), "claude catalog hid {id}");

            let codex = build_codex_models_catalog(&v1, &pricing, None);
            let codex_slugs: Vec<&str> = codex["models"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|m| m["slug"].as_str())
                .collect();
            assert!(codex_slugs.contains(&id), "codex catalog hid {id}");

            let wb = build_workbuddy_model_options(&v1, &pricing, &perf, &all_filter);
            assert!(wb.models.iter().any(|m| m.id == id), "workbuddy picker hid {id}");
        }

        let agy = json!({
            "models": locked
                .iter()
                .map(|id| json!({"name": format!("models/{id}"), "displayName": id}))
                .collect::<Vec<_>>()
        });
        let (expanded, _) = expand_models_catalog(agy, &pricing);
        let agy_names: Vec<&str> = expanded["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| m["name"].as_str())
            .collect();
        for id in locked {
            assert!(
                agy_names.contains(&format!("models/{id}").as_str()),
                "antigravity catalog hid {id}"
            );
        }
    }

    #[test]
    fn normalize_claude_request_body_strips_1m_suffix() {
        let with_1m = br#"{"model":"claude-opus-4-8[1m]","max_tokens":64}"#;
        let out_1m: Value =
            serde_json::from_slice(&normalize_claude_request_body(with_1m)).unwrap();
        assert_eq!(out_1m["model"].as_str(), Some("claude-opus-4-8"));

        let plain = br#"{"model":"claude-sonnet-5-5","max_tokens":64}"#;
        assert_eq!(normalize_claude_request_body(plain), plain);
    }

    #[test]
    fn rewrite_genai_error_body_maps_openai_quota_error_to_google_shape() {
        // Real Tako (new-api) insufficient-quota body shape, captured format:
        // {"error":{"message":"user quota is not enough, ... (request id: X)","type":"new_api_error"}}
        let upstream = br#"{"error":{"message":"user quota is not enough, user quota: 0, need quota: 500000 (request id: abc123)","type":"new_api_error"}}"#;
        let rewritten = rewrite_genai_error_body(upstream, Some(429)).expect("must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        let err = &parsed["error"];
        assert_eq!(err["code"].as_u64(), Some(429));
        assert_eq!(err["status"].as_str(), Some("RESOURCE_EXHAUSTED"));
        assert_eq!(
            err["message"].as_str(),
            Some("user quota is not enough, user quota: 0, need quota: 500000 (request id: abc123)")
        );
    }

    #[test]
    fn rewrite_genai_error_body_maps_invalid_token_to_unauthenticated() {
        let upstream = br#"{"error":{"code":"","message":"Invalid token (request id: xyz)","type":"new_api_error"}}"#;
        let rewritten = rewrite_genai_error_body(upstream, Some(401)).expect("must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(parsed["error"]["code"].as_u64(), Some(401));
        assert_eq!(parsed["error"]["status"].as_str(), Some("UNAUTHENTICATED"));
        assert!(parsed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Invalid token"));
    }

    #[test]
    fn rewrite_genai_error_body_infers_status_for_midstream_sse_frames() {
        // Mid-stream frames arrive with HTTP 200 already committed; the error
        // type must drive the inferred code/status.
        let frame = br#"{"error":{"message":"user quota is not enough (request id: r1)","type":"insufficient_quota"}}"#;
        let rewritten = rewrite_genai_error_body(frame, None).expect("must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(parsed["error"]["code"].as_u64(), Some(429));
        assert_eq!(parsed["error"]["status"].as_str(), Some("RESOURCE_EXHAUSTED"));
    }

    #[test]
    fn rewrite_genai_error_body_passes_canonical_google_shape_verbatim() {
        let canonical = br#"{"error":{"code":429,"message":"quota exhausted","status":"RESOURCE_EXHAUSTED"}}"#;
        let rewritten = rewrite_genai_error_body(canonical, Some(429)).expect("must keep");
        assert_eq!(rewritten, canonical.to_vec());
    }

    #[test]
    fn rewrite_genai_error_body_scrubs_credential_tokens() {
        let upstream = br#"{"error":{"message":"upstream channel key sk-abc123def456 failed for cr_xyz789 (request id: r2)","type":"new_api_error"}}"#;
        let rewritten = rewrite_genai_error_body(upstream, Some(500)).expect("must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        let msg = parsed["error"]["message"].as_str().unwrap();
        assert!(!msg.contains("sk-abc123def456"), "openai key must be scrubbed: {msg}");
        assert!(!msg.contains("cr_xyz789"), "tako key must be scrubbed: {msg}");
        assert!(msg.contains("***"));
    }

    #[test]
    fn rewrite_genai_error_body_truncates_pathological_messages() {
        let long_msg = "x".repeat(10_000);
        let upstream = format!(r#"{{"error":{{"message":"{long_msg}","type":"new_api_error"}}}}"#);
        let rewritten = rewrite_genai_error_body(upstream.as_bytes(), Some(500)).expect("must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        let msg = parsed["error"]["message"].as_str().unwrap();
        assert!(msg.len() < 2100, "must truncate: len={}", msg.len());
        assert!(msg.ends_with("…(truncated)"));
    }

    #[test]
    fn rewrite_genai_error_body_rejects_non_error_json_and_oversized() {
        let not_error = br#"{"candidates":[{"content":{}}]}"#;
        assert!(rewrite_genai_error_body(not_error, Some(200)).is_none());
        let huge = vec![b' '; GENAI_ERROR_REWRITE_MAX_BYTES + 1];
        assert!(rewrite_genai_error_body(&huge, Some(500)).is_none());
    }

    #[test]
    fn wrap_genai_non_json_error_produces_canonical_shape() {
        let html = b"<html><body>502 Bad Gateway from upstream</body></html>";
        let wrapped = wrap_genai_non_json_error(html, 502);
        let parsed: Value = serde_json::from_slice(&wrapped).unwrap();
        assert_eq!(parsed["error"]["code"].as_u64(), Some(502));
        assert_eq!(parsed["error"]["status"].as_str(), Some("UNAVAILABLE"));
        assert!(parsed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("502 Bad Gateway"));

        let empty = wrap_genai_non_json_error(b"", 500);
        let parsed: Value = serde_json::from_slice(&empty).unwrap();
        assert!(parsed["error"]["message"].as_str().unwrap().contains("HTTP 500"));
    }

    #[test]
    fn rewrite_sse_segment_rewrites_error_frames_and_passes_content_frames() {
        // Error frame (OpenAI shape) rewritten to canonical Google shape.
        let err_frame = b"data: {\"error\":{\"message\":\"user quota is not enough (request id: r9)\",\"type\":\"insufficient_quota\"}}\n\n";
        let out = rewrite_sse_segment(err_frame);
        let out_str = String::from_utf8(out).unwrap();
        assert!(out_str.starts_with("data: {"), "frame shape: {out_str}");
        assert!(out_str.ends_with("\n\n"));
        let payload = out_str
            .strip_prefix("data: ")
            .unwrap()
            .trim_end_matches('\n');
        let parsed: Value = serde_json::from_str(payload).unwrap();
        assert_eq!(parsed["error"]["code"].as_u64(), Some(429));
        assert_eq!(parsed["error"]["status"].as_str(), Some("RESOURCE_EXHAUSTED"));
        assert!(parsed["error"]["message"].as_str().unwrap().contains("user quota"));

        // Normal content frames pass through byte-identical.
        let content_frame = b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"hi\"}]}}]}\n\n";
        assert_eq!(rewrite_sse_segment(content_frame), content_frame.to_vec());

        // Keepalive empty frames and comment pings pass through.
        let ping = b"data: {}\n\n";
        assert_eq!(rewrite_sse_segment(ping), ping.to_vec());
    }

    #[tokio::test]
    async fn sse_error_rewrite_stream_rewrites_across_chunk_boundaries() {
        // Simulate an upstream SSE error frame split across arbitrary TCP chunk
        // boundaries — the rewriter must buffer partial frames.
        let frame = b"data: {\"error\":{\"message\":\"user quota is not enough (request id: r10)\",\"type\":\"new_api_error\"}}\n\n";
        let mut chunks: Vec<Result<Bytes, std::io::Error>> = Vec::new();
        // normal content frame first
        chunks.push(Ok(Bytes::from_static(
            b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"a\"}]}}]}\n\n",
        )));
        for piece in frame.chunks(7) {
            chunks.push(Ok(Bytes::copy_from_slice(piece)));
        }
        let stream = futures_util::stream::iter(chunks);
        let mut rewritten = SseErrorRewriteStream {
            inner: Box::pin(stream),
            pending: Vec::new(),
        };
        let mut collected = Vec::new();
        while let Some(item) = rewritten.next().await {
            collected.extend_from_slice(&item.unwrap());
        }
        let text = String::from_utf8(collected).unwrap();
        assert!(text.contains("\"candidates\""), "content frame must survive: {text}");
        assert!(text.contains("\"status\":\"RESOURCE_EXHAUSTED\""), "error frame rewritten: {text}");
        assert!(text.contains("user quota is not enough"));
    }

    #[test]
    fn sanitize_upstream_error_message_redacts_bearer_tokens() {
        // The dead-code regression this protects against: whitespace splitting
        // can never yield a token containing a space, so the bearer check must
        // be pattern-based over the raw text.
        let scrubbed = sanitize_upstream_error_message(
            "401 unauthorized: Bearer abcdef1234567890token expired",
        );
        assert!(!scrubbed.contains("abcdef1234567890token"), "bearer token leaked: {scrubbed}");
        assert!(scrubbed.contains("Bearer ***"), "scheme word kept: {scrubbed}");
        // Case-insensitive scheme match.
        let lower = sanitize_upstream_error_message("bearer sk-live987654321abcdef x");
        assert!(!lower.contains("sk-live987654321abcdef"));
    }

    #[test]
    fn sanitize_upstream_error_message_redacts_wrapped_keys() {
        // Quote/paren/bracket-wrapped and key=-assigned tokens.
        let scrubbed = sanitize_upstream_error_message(
            r#"channel key "sk-abcdef0123456789" failed (cr_0123456789abcdef) [cr_short]"#,
        );
        assert!(!scrubbed.contains("sk-abcdef0123456789"), "quoted sk- leaked: {scrubbed}");
        assert!(!scrubbed.contains("cr_0123456789abcdef"), "paren cr_ leaked: {scrubbed}");
        assert!(!scrubbed.contains("cr_short"), "bracket cr_ leaked: {scrubbed}");
        assert!(scrubbed.contains('"'), "surrounding quotes preserved: {scrubbed}");
        let kv = sanitize_upstream_error_message("token=sk-abcdef0123456789 trailing");
        assert!(!kv.contains("sk-abcdef0123456789"), "key=-assigned sk- leaked: {kv}");
    }

    #[test]
    fn sanitize_upstream_error_message_redacts_url_credentials() {
        // Query-string `?key=` / `&key=` values are fully redacted.
        let scrubbed = sanitize_upstream_error_message(
            "upstream rejected https://api.example.com/v1/chat?key=AIzaSySecretKey123456789012345&model=x",
        );
        assert!(!scrubbed.contains("AIzaSySecretKey123456789012345"), "query key leaked: {scrubbed}");
        assert!(scrubbed.contains("key=***&model=x"), "rest of query kept: {scrubbed}");
        // user:pass@ userinfo redacted, host preserved.
        let ui = sanitize_upstream_error_message("proxy https://user:passw0rdsecret@host.example.com/path failed");
        assert!(!ui.contains("user:passw0rdsecret"), "userinfo leaked: {ui}");
        assert!(ui.contains("host.example.com"), "host must survive: {ui}");
    }

    #[test]
    fn sanitize_upstream_error_message_redacts_aiza_keys_and_keeps_prose() {
        let scrubbed = sanitize_upstream_error_message("google key AIzaSy0123456789012345678901234567890123 rejected");
        assert!(!scrubbed.contains("AIzaSy0123456789012345678901234567890123"), "AIza key leaked: {scrubbed}");
        // Ordinary prose containing hyphenated words must survive unmangled.
        let prose = sanitize_upstream_error_message("upstream risk-management task-skipped by policy");
        assert_eq!(prose, "upstream risk-management task-skipped by policy");
    }

    #[test]
    fn sanitize_upstream_error_message_handles_multibyte_utf8_and_chinese_messages() {
        // Pure Chinese error must never panic on UTF-8 char boundaries.
        assert_eq!(sanitize_upstream_error_message("您的余额不足"), "您的余额不足");

        // Chinese prefix + Bearer secret + Chinese punctuation.
        let bearer = sanitize_upstream_error_message("当前额度不足 Bearer sk-secret123456");
        assert_eq!(bearer, "当前额度不足 Bearer ***");
        assert!(!bearer.contains("sk-secret123456"));

        let bearer_punct =
            sanitize_upstream_error_message("当前额度不足 Bearer sk-secret123456，请充值");
        assert_eq!(bearer_punct, "当前额度不足 Bearer ***，请充值");

        // Chinese prefix + URL query credential.
        let query = sanitize_upstream_error_message("网络连接失败 ?key=abc");
        assert_eq!(query, "网络连接失败 ?key=***");

        let query_full = sanitize_upstream_error_message(
            "网络连接失败 https://api.example.com/v1/chat?key=abc12345&model=gemini，请重试",
        );
        assert!(!query_full.contains("abc12345"));
        assert!(query_full.contains("?key=***&model=gemini，请重试"));

        // Chinese prefix + URL userinfo + Chinese punctuation.
        let userinfo = sanitize_upstream_error_message(
            "代理异常 https://user:secretpass@proxy.example.com，请检查配置",
        );
        assert_eq!(
            userinfo,
            "代理异常 https://***@proxy.example.com，请检查配置"
        );

        // Prefixed key directly adjacent to Chinese characters.
        let adjacent = sanitize_upstream_error_message("密钥sk-abcdef0123456789无效");
        assert_eq!(adjacent, "密钥***无效");

        // Long Chinese error truncates safely on char boundaries.
        let long_cn = "余".repeat(GENAI_ERROR_MESSAGE_MAX_CHARS + 50);
        let truncated = sanitize_upstream_error_message(&long_cn);
        assert!(truncated.ends_with("…(truncated)"));
    }

    #[test]
    fn rewrite_genai_error_body_rewrites_string_code_shape() {
        // A string `code` is not canonical Google wire format — the Go genai
        // client expects a number — so it must be rewritten, not passed through.
        let upstream = br#"{"error":{"code":"429","message":"quota exhausted","status":"RESOURCE_EXHAUSTED"}}"#;
        let rewritten = rewrite_genai_error_body(upstream, Some(429)).expect("must rewrite");
        assert_ne!(rewritten, upstream.to_vec(), "string code must not pass verbatim");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(parsed["error"]["code"].as_u64(), Some(429));
    }

    #[test]
    fn rewrite_genai_error_body_scrubs_canonical_shape_messages() {
        // Even an upstream error that is already in canonical Google shape must
        // not leak credentials verbatim through the passthrough fast-path.
        let canonical = br#"{"error":{"code":401,"message":"bad key sk-abcdef0123456789 given","status":"UNAUTHENTICATED"}}"#;
        let rewritten = rewrite_genai_error_body(canonical, Some(401)).expect("must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        let msg = parsed["error"]["message"].as_str().unwrap();
        assert!(!msg.contains("sk-abcdef0123456789"), "canonical path skipped scrubbing: {msg}");
        assert_eq!(parsed["error"]["code"].as_u64(), Some(401));
        assert_eq!(parsed["error"]["status"].as_str(), Some("UNAUTHENTICATED"));
    }

    #[test]
    fn rewrite_genai_error_body_rejects_empty_error_object() {
        assert!(rewrite_genai_error_body(br#"{"error":{}}"#, Some(500)).is_none());
        assert!(rewrite_genai_error_body(br#"{"error":{"code":500}}"#, Some(500)).is_none());
    }

    #[test]
    fn find_sse_frame_boundary_recognizes_crlf_and_mixed_endings() {
        // Return index is just past the terminating newline run: "data: x" is
        // 7 bytes, then the 4 CRLF bytes end the frame at index 11.
        assert_eq!(find_sse_frame_boundary(b"data: x\r\n\r\nrest"), Some(11));
        assert_eq!(find_sse_frame_boundary(b"data: x\n\nrest"), Some(9));
        // Mixed LF-then-CRLF boundary.
        assert_eq!(find_sse_frame_boundary(b"data: x\n\r\nrest"), Some(10));
        // A run of newline bytes at the buffer tail is not provably complete —
        // more newline bytes might still arrive.
        assert_eq!(find_sse_frame_boundary(b"data: x\n\r\n"), None);
        assert_eq!(find_sse_frame_boundary(b"data: x"), None);
    }

    #[test]
    fn rewrite_sse_segment_rewrites_crlf_error_frames() {
        let err_frame = b"data: {\"error\":{\"message\":\"user quota is not enough (request id: r11)\",\"type\":\"insufficient_quota\"}}\r\n\r\n";
        let out = rewrite_sse_segment(err_frame);
        let out_str = String::from_utf8(out).unwrap();
        assert!(out_str.contains("\"status\":\"RESOURCE_EXHAUSTED\""), "crlf error rewritten: {out_str}");
        // CRLF content frames pass through byte-identical.
        let content = b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"hi\"}]}}]}\r\n\r\n";
        assert_eq!(rewrite_sse_segment(content), content.to_vec());
    }

    #[test]
    fn rewrite_sse_segment_rewrites_event_error_frames() {
        // new-api style mid-stream failures may arrive as `event: error` —
        // those frames must be rewritten, not skipped.
        let frame = b"event: error\ndata: {\"error\":{\"message\":\"user quota is not enough (request id: r12)\",\"type\":\"insufficient_quota\"}}\n\n";
        let out = rewrite_sse_segment(frame);
        let out_str = String::from_utf8(out).unwrap();
        assert!(out_str.contains("event: error"), "event line preserved: {out_str}");
        assert!(out_str.contains("\"status\":\"RESOURCE_EXHAUSTED\""), "error payload rewritten: {out_str}");
        assert!(out_str.contains("user quota is not enough"));
        // Non-error event frames pass through unchanged.
        let benign = b"event: message\ndata: {\"candidates\":[]}\n\n";
        assert_eq!(rewrite_sse_segment(benign), benign.to_vec());
    }

    #[tokio::test]
    async fn sse_error_rewrite_stream_handles_crlf_frames() {
        let frame = b"data: {\"error\":{\"message\":\"user quota is not enough (request id: r13)\",\"type\":\"new_api_error\"}}\r\n\r\n";
        let mut chunks: Vec<Result<Bytes, std::io::Error>> = Vec::new();
        for piece in frame.chunks(5) {
            chunks.push(Ok(Bytes::copy_from_slice(piece)));
        }
        let stream = futures_util::stream::iter(chunks);
        let mut rewritten = SseErrorRewriteStream {
            inner: Box::pin(stream),
            pending: Vec::new(),
        };
        let mut collected = Vec::new();
        while let Some(item) = rewritten.next().await {
            collected.extend_from_slice(&item.unwrap());
        }
        let text = String::from_utf8(collected).unwrap();
        assert!(text.contains("\"status\":\"RESOURCE_EXHAUSTED\""), "crlf stream rewritten: {text}");
        assert!(text.contains("user quota is not enough"));
    }

    #[tokio::test]
    async fn sse_error_rewrite_stream_preserves_newline_split_across_cap_flush() {
        // A huge non-error frame flushed verbatim at the size cap must not glue
        // a `\n` at the flush point to the following frame head: trailing
        // newline bytes stay buffered so the boundary still forms.
        let mut big = vec![b'x'; GENAI_ERROR_REWRITE_MAX_BYTES + 64];
        big.push(b'\n');
        let err = b"\ndata: {\"error\":{\"message\":\"user quota is not enough (request id: r14)\",\"type\":\"new_api_error\"}}\n\n";
        let chunks: Vec<Result<Bytes, std::io::Error>> = vec![
            Ok(Bytes::from(big.clone())),
            Ok(Bytes::copy_from_slice(err)),
        ];
        let stream = futures_util::stream::iter(chunks);
        let mut rewritten = SseErrorRewriteStream {
            inner: Box::pin(stream),
            pending: Vec::new(),
        };
        let mut collected = Vec::new();
        while let Some(item) = rewritten.next().await {
            collected.extend_from_slice(&item.unwrap());
        }
        // The verbatim big frame survives byte-identical at the head (the
        // rewrite only applies to the trailing error frame, which changes
        // length), and the error frame is still rewritten after the flush.
        assert!(collected.starts_with(&big), "verbatim big frame corrupted at cap flush");
        let text = String::from_utf8_lossy(&collected);
        assert!(text.contains("\"status\":\"RESOURCE_EXHAUSTED\""), "error frame after cap flush rewritten");
        assert!(text.contains("user quota is not enough"));
    }

    #[test]
    fn build_rewritten_error_response_replaces_content_type_exactly_once() {
        // Regression for the double content-type bug: the upstream's original
        // content-type (e.g. text/html on a 502) must be removed before the
        // JSON one is attached, not appended alongside it.
        let mut upstream_headers = reqwest::header::HeaderMap::new();
        upstream_headers.insert(
            reqwest::header::CONTENT_TYPE,
            reqwest::header::HeaderValue::from_static("text/html; charset=utf-8"),
        );
        upstream_headers.insert(
            reqwest::header::HeaderName::from_static("x-upstream-id"),
            reqwest::header::HeaderValue::from_static("abc"),
        );
        let resp = build_rewritten_error_response(
            &upstream_headers,
            StatusCode::BAD_GATEWAY,
            b"{}".to_vec(),
        );
        let content_types: Vec<_> = resp.headers().get_all("content-type").iter().collect();
        assert_eq!(content_types.len(), 1, "exactly one content-type: {content_types:?}");
        assert_eq!(
            content_types[0].to_str().unwrap(),
            "application/json; charset=utf-8"
        );
        assert_eq!(resp.headers().get("x-upstream-id").unwrap(), "abc");
    }

    #[test]
    fn parse_pricing_and_perf_metrics_populates_price_and_speed_on_options() {
        let pricing = parse_pricing_metadata(&json!({
            "group_ratio": { "default": 1.0, "agy": 1.0 },
            "data": [
                {
                    "model_name": "claude-opus-5-5",
                    "quota_type": 0,
                    "model_ratio": 2.0,
                    "completion_ratio": 5.0,
                    "model_price": 0.0,
                    "standard_load_price_per_million": 0.664,
                    "realized_price_per_million": 178.166,
                    "cache_hit_rate": 0.9278,
                    "enable_groups": ["default", "agy"],
                    "group_channel_ratio_min": { "default": 3.6, "agy": 0.05 },
                    "group_channel_ratio_max": { "default": 3.6, "agy": 0.05 },
                    "channels": [
                        {
                            "channel_name": "Antigravity反代池-Claude5.5-0.05x",
                            "channel_ratio": 0.05,
                            "standard_load_price_per_million": 0.0332
                        },
                        {
                            "channel_name": "CC Max-官方订阅-0.15x",
                            "channel_ratio": 3.6,
                            "standard_load_price_per_million": 2.3904
                        }
                    ]
                },
                {
                    "model_name": "gemma-4-31b-it",
                    "quota_type": 0,
                    "model_ratio": 0.0,
                    "completion_ratio": 1.0,
                    "model_price": 0.0,
                    "enable_groups": ["default"],
                    "group_channel_ratio_min": { "default": 5.25 }
                },
                {
                    "model_name": "tako-auto",
                    "quota_type": 1,
                    "model_ratio": 0.0,
                    "completion_ratio": 0.0,
                    "model_price": 0.0,
                    "enable_groups": ["default"]
                },
                {
                    "model_name": "grok-4.6",
                    "quota_type": 0,
                    "billing_mode": "tiered_expr",
                    "billing_expr": "len <= 200000 ? tier(\"standard\", p * 2 + c * 6 + cr * 0.5) : tier(\"long\", p * 4 + c * 12)",
                    "model_ratio": 0.0,
                    "completion_ratio": 3.0,
                    "model_price": 0.0,
                    "realized_price_per_million": 0.919,
                    "cache_hit_rate": 0.372,
                    "enable_groups": ["default"],
                    "group_channel_ratio_min": { "default": 0.53 }
                },
                {
                    "model_name": "deepseek-v4.1-flash",
                    "quota_type": 0,
                    "model_ratio": 0.15,
                    "completion_ratio": 4.0,
                    "model_price": 0.0,
                    "standard_load_price_per_million": 0.03852,
                    "enable_groups": ["default"],
                    "group_channel_ratio_min": { "default": 2.63 }
                }
            ]
        }));

        let perf = parse_perf_metrics_summary(&json!({
            "success": true,
            "data": {
                "models": [
                    {
                        "model_name": "claude-opus-5-5",
                        "avg_tps": 119.6,
                        "avg_latency_ms": 10416,
                        "success_rate": 100.0
                    },
                    {
                        "model_name": "deepseek-v4.1-flash",
                        "avg_tps": 297.57,
                        "avg_latency_ms": 4274,
                        "success_rate": 99.77
                    },
                    {
                        "model_name": "tako-auto",
                        "avg_tps": 0.0,
                        "avg_latency_ms": 1200,
                        "success_rate": 100.0
                    }
                ]
            }
        }));

        let upstream = json!({
            "data": [
                {"id": "claude-opus-5-5", "supported_endpoint_types": ["anthropic", "openai"]},
                {"id": "deepseek-v4.1-flash", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gemma-4-31b-it", "supported_endpoint_types": ["gemini", "openai"]},
                {"id": "grok-4.6", "supported_endpoint_types": ["openai"]},
                {"id": "tako-auto", "supported_endpoint_types": ["openai"]}
            ]
        });

        let resp = build_codex_model_options(
            &upstream,
            &pricing,
            &perf,
            &ClientModelFilter::default_codex(),
        );
        let opus = resp.models.iter().find(|m| m.id == "claude-opus-5-5").unwrap();
        assert!(!opus.is_free);
        assert!(!opus.is_dynamic_pricing);
        assert!((opus.standard_load_usd_per_m.unwrap() - 0.0332).abs() < 1e-6);
        assert!((opus.standard_load_max_usd_per_m.unwrap() - 2.3904).abs() < 1e-6);
        assert!((opus.realized_usd_per_m.unwrap() - 178.166).abs() < 1e-6);
        assert!((opus.cache_hit_rate.unwrap() - 0.9278).abs() < 1e-6);
        assert_eq!(opus.channels.len(), 2);
        assert!((opus.input_usd_per_m.unwrap() - 0.2).abs() < 1e-6);
        assert!((opus.output_usd_per_m.unwrap() - 1.0).abs() < 1e-6);
        assert_eq!(opus.avg_tps, Some(119.6));
        assert_eq!(opus.avg_latency_ms, Some(10416.0));
        assert_eq!(opus.success_rate, Some(100.0));

        // Gemini-family models never reach the Codex catalog.
        assert!(!resp.models.iter().any(|m| m.id == "gemma-4-31b-it"));
        assert!(pricing.prices.get("gemma-4-31b-it").unwrap().is_free);

        let auto = resp.models.iter().find(|m| m.id == "tako-auto").unwrap();
        assert!(!auto.is_free);
        assert_eq!(auto.avg_tps, None);
        assert_eq!(auto.avg_latency_ms, Some(1200.0));

        let grok = resp.models.iter().find(|m| m.id == "grok-4.6").unwrap();
        assert!(!grok.is_free);
        assert!(grok.is_dynamic_pricing);
        assert_eq!(grok.standard_load_usd_per_m, None);
        assert!((grok.realized_usd_per_m.unwrap() - 0.919).abs() < 1e-6);
        assert!((grok.cache_hit_rate.unwrap() - 0.372).abs() < 1e-6);

        let ds = resp
            .models
            .iter()
            .find(|m| m.id == "deepseek-v4.1-flash")
            .unwrap();
        assert!(!ds.is_free);
        assert!((ds.standard_load_usd_per_m.unwrap() - (0.03852 * 2.63)).abs() < 1e-6);
        assert_eq!(ds.standard_load_max_usd_per_m, None);
        assert_eq!(ds.avg_tps, Some(297.57));
    }

    #[test]
    fn plaza_model_options_syncs_pr296_pricing_multipliers_promos_and_capabilities() {
        let pricing_body = json!({
            "group_ratio": { "default": 1.0 },
            "data": [
                {
                    "model_name": "gemini-4-carbon",
                    "description": "Google 旗舰多模态编程推理模型，支持 2M 上下文。",
                    "quota_type": 0,
                    "model_ratio": 1.5,
                    "completion_ratio": 4.0,
                    "cache_ratio": 0.1,
                    "enable_groups": ["default"],
                    "reasoning_levels": ["low", "medium", "high"],
                    "tags": ["限时特惠", "编程"],
                    "channels": [
                        { "channel_name": "official-pool", "channel_ratio": 1.224, "standard_load_price_per_million": 0.42 },
                        { "channel_name": "backup", "channel_ratio": 2.04, "standard_load_price_per_million": 0.70 }
                    ]
                },
                {
                    "model_name": "claude-opus-5-5",
                    "description": "旗舰长程智能体",
                    "quota_type": 0,
                    "billing_mode": "tiered_expr",
                    "tiered_prices": [
                        { "inputPrice": 5.0, "cacheReadPrice": 0.5, "outputPrice": 25.0 }
                    ],
                    "enable_groups": ["default"],
                    "tags": ["1M", "智能体"],
                    "channels": [
                        { "channel_name": "tiered", "channel_ratio": 2.0 }
                    ]
                },
                {
                    "model_name": "flux-1.1-pro",
                    "description": "高质量文生图模型",
                    "quota_type": 1,
                    "model_price": 0.12,
                    "enable_groups": ["default"],
                    "supported_endpoint_types": ["image"]
                }
            ]
        });
        let perf = parse_perf_metrics_summary(&json!({
            "data": {
                "models": [
                    { "model_name": "gemini-4-carbon", "avg_tps": 168.5, "avg_latency_ms": 2100.0, "success_rate": 99.8 }
                ]
            }
        }));

        let resp = build_plaza_model_options(&pricing_body, &perf);
        assert_eq!(resp.app_id, AppId::DshTako);
        assert_eq!(resp.total_count, 3);

        let carbon = resp
            .models
            .iter()
            .find(|m| m.id == "gemini-4-carbon")
            .unwrap();
        assert_eq!(carbon.vendor_name.as_deref(), Some("Google"));
        assert_eq!(carbon.context_window, Some(2_000_000));
        assert!((carbon.input_usd_per_m.unwrap() - 3.0).abs() < 1e-6);
        assert!((carbon.cache_usd_per_m.unwrap() - 0.3).abs() < 1e-6);
        assert!((carbon.output_usd_per_m.unwrap() - 12.0).abs() < 1e-6);
        assert!((carbon.official_multiplier.unwrap() - 0.06).abs() < 1e-6);
        assert_eq!(
            resolve_promo_ends_on_at_date("gemini-4-carbon", None, "2026-11-22").as_deref(),
            Some("2026-11-30")
        );
        assert_eq!(
            resolve_promo_ends_on_at_date("gemini-4-carbon", None, "2026-12-01"),
            None
        );
        assert!(carbon.capabilities.contains(&"chat".to_string()));
        assert!(carbon.capabilities.contains(&"reason".to_string()));
        assert!(carbon.capabilities.contains(&"vision".to_string()));
        assert!(carbon.capabilities.contains(&"code".to_string()));
        assert_eq!(carbon.avg_tps, Some(168.5));

        let opus = resp
            .models
            .iter()
            .find(|m| m.id == "claude-opus-5-5")
            .unwrap();
        assert!(opus.is_dynamic_pricing);
        assert_eq!(opus.official_multiplier, None);
        assert!((opus.cache_usd_per_m.unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(opus.context_window, Some(1_000_000));

        let flux = resp
            .models
            .iter()
            .find(|m| m.id == "flux-1.1-pro")
            .unwrap();
        assert_eq!(flux.quota_type, 1);
        assert!((flux.request_usd.unwrap() - 0.12).abs() < 1e-6);
        assert_eq!(flux.official_multiplier, None);
        assert!(flux.capabilities.contains(&"image".to_string()));
        assert!(!flux.capabilities.contains(&"chat".to_string()));
        assert_eq!(flux.context_window, None);
    }

    #[tokio::test]
    async fn shared_catalog_cache_supports_gzip_caching_stale_fallback_and_cred_isolation() {
        use std::sync::atomic::AtomicUsize;

        const GZIP_PRICING: &[u8] = &[
            0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xab, 0x56, 0x4a, 0x49,
            0x2c, 0x49, 0x54, 0xb2, 0x8a, 0xae, 0x56, 0xca, 0xcd, 0x4f, 0x49, 0xcd, 0x89, 0xcf,
            0x4b, 0xcc, 0x4d, 0x55, 0xb2, 0x52, 0x4a, 0x2f, 0x28, 0xd1, 0x35, 0xd3, 0x33, 0xd2,
            0x2d, 0xce, 0xcf, 0x51, 0xd2, 0x51, 0x2a, 0x2c, 0xcd, 0x2f, 0x49, 0x8c, 0x2f, 0xa9,
            0x2c, 0x00, 0x4a, 0x19, 0xe8, 0x40, 0x55, 0x16, 0x25, 0x96, 0x64, 0xe6, 0x2b, 0x59,
            0x19, 0xea, 0x01, 0x45, 0x92, 0xf3, 0x73, 0x0b, 0x72, 0x52, 0x81, 0xfc, 0x3c, 0x98,
            0xb0, 0xb1, 0x9e, 0x41, 0x6d, 0x6c, 0x2d, 0x00, 0x6a, 0xf6, 0xf0, 0x5c, 0x5f, 0x00,
            0x00, 0x00,
        ];

        let pricing_hits = Arc::new(AtomicUsize::new(0));
        let empty_first_hits = Arc::new(AtomicUsize::new(0));
        let models_hits = Arc::new(AtomicUsize::new(0));
        let saw_gzip_header = Arc::new(AtomicBool::new(false));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let p_hits = pricing_hits.clone();
        let e_hits = empty_first_hits.clone();
        let m_hits = models_hits.clone();
        let gzip_flag = saw_gzip_header.clone();

        let server_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let p_hits = p_hits.clone();
                let e_hits = e_hits.clone();
                let m_hits = m_hits.clone();
                let gzip_flag = gzip_flag.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let p_hits = p_hits.clone();
                        let e_hits = e_hits.clone();
                        let m_hits = m_hits.clone();
                        let gzip_flag = gzip_flag.clone();
                        async move {
                            let path = req.uri().path().to_string();
                            if let Some(ae) = req.headers().get("accept-encoding") {
                                if ae.to_str().unwrap_or("").contains("gzip") {
                                    gzip_flag.store(true, Ordering::SeqCst);
                                }
                            }
                            let resp = match path.as_str() {
                                "/api/pricing" => {
                                    let n = p_hits.fetch_add(1, Ordering::SeqCst);
                                    if n == 0 {
                                        Response::builder()
                                            .status(StatusCode::OK)
                                            .header("content-type", "application/json")
                                            .header("content-encoding", "gzip")
                                            .body(full_body(Bytes::from_static(GZIP_PRICING)))
                                            .unwrap()
                                    } else {
                                        Response::builder()
                                            .status(StatusCode::SERVICE_UNAVAILABLE)
                                            .body(full_body("upstream down"))
                                            .unwrap()
                                    }
                                }
                                "/empty-first/api/pricing" => {
                                    let n = e_hits.fetch_add(1, Ordering::SeqCst);
                                    if n == 0 {
                                        Response::builder()
                                            .status(StatusCode::OK)
                                            .header("content-type", "application/json")
                                            .body(full_body(r#"{"data":[]}"#))
                                            .unwrap()
                                    } else {
                                        Response::builder()
                                            .status(StatusCode::OK)
                                            .header("content-type", "application/json")
                                            .header("content-encoding", "gzip")
                                            .body(full_body(Bytes::from_static(GZIP_PRICING)))
                                            .unwrap()
                                    }
                                }
                                "/v1/models" => {
                                    let n = m_hits.fetch_add(1, Ordering::SeqCst) + 1;
                                    let auth = req
                                        .headers()
                                        .get("authorization")
                                        .and_then(|v| v.to_str().ok())
                                        .unwrap_or("");
                                    let body = json!({
                                        "data": [{"id": "gpt-6.2-sol"}],
                                        "hit": n,
                                        "auth": auth
                                    });
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "application/json")
                                        .body(full_body(serde_json::to_vec(&body).unwrap()))
                                        .unwrap()
                                }
                                _ => Response::builder()
                                    .status(StatusCode::NOT_FOUND)
                                    .body(full_body("not found"))
                                    .unwrap(),
                            };
                            Ok::<_, Infallible>(resp)
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let base = format!("http://{addr}");
        let cache = SharedCatalogCache::new();

        // 1. First fetch decodes gzip response and populates cache.
        let snap1 = cache
            .get_or_fetch_pricing(&base, true, false, true)
            .await
            .unwrap();
        assert!(saw_gzip_header.load(Ordering::SeqCst));
        assert_eq!(pricing_hits.load(Ordering::SeqCst), 1);
        let p1 = snap1.parsed.prices.get("gpt-6.2-sol").unwrap();
        assert!((p1.input_usd_per_m.unwrap() - 2.0).abs() < 1e-6);
        assert!((p1.output_usd_per_m.unwrap() - 6.0).abs() < 1e-6);

        // 2. Second fetch hits warm cache without calling server again.
        let snap2 = cache
            .get_or_fetch_pricing(&base, true, false, true)
            .await
            .unwrap();
        assert_eq!(pricing_hits.load(Ordering::SeqCst), 1);
        assert!(snap2.parsed.prices.contains_key("gpt-6.2-sol"));

        // 3. Forced refresh that fails falls back to stale pricing when allowed.
        let snap3 = cache
            .get_or_fetch_pricing(&base, true, true, true)
            .await
            .unwrap();
        assert_eq!(pricing_hits.load(Ordering::SeqCst), 2);
        assert!(snap3.parsed.prices.contains_key("gpt-6.2-sol"));

        // 4. Forced refresh without stale fallback surfaces upstream HTTP error.
        let err = cache
            .get_or_fetch_pricing(&base, true, true, false)
            .await
            .err()
            .unwrap();
        assert!(err.contains("HTTP 503"));

        // 5. /v1/models is cached per credential and invalidated when key changes.
        let m1 = cache
            .get_or_fetch_models_list(false, &base, true, "sk-key-a", false)
            .await
            .unwrap();
        let m2 = cache
            .get_or_fetch_models_list(false, &base, true, "sk-key-a", false)
            .await
            .unwrap();
        assert_eq!(models_hits.load(Ordering::SeqCst), 1);
        assert_eq!(m1["hit"], json!(1));
        assert_eq!(m2["hit"], json!(1));

        let m3 = cache
            .get_or_fetch_models_list(false, &base, true, "sk-key-b", false)
            .await
            .unwrap();
        assert_eq!(models_hits.load(Ordering::SeqCst), 2);
        assert_eq!(m3["auth"], json!("Bearer sk-key-b"));

        // 6. Empty pricing response is never cached as fresh, so next call recovers.
        let empty_cache = SharedCatalogCache::new();
        let empty_base = format!("{base}/empty-first");
        let first = empty_cache
            .get_or_fetch_pricing(&empty_base, true, false, true)
            .await
            .unwrap();
        assert!(first.parsed.prices.is_empty());
        let recovered = empty_cache
            .get_or_fetch_pricing(&empty_base, true, false, true)
            .await
            .unwrap();
        assert_eq!(empty_first_hits.load(Ordering::SeqCst), 2);
        assert!(recovered.parsed.prices.contains_key("gpt-6.2-sol"));

        server_task.abort();
    }

    #[test]
    fn sanitize_claude_code_rel_path_blocks_traversal() {
        assert_eq!(
            sanitize_claude_code_rel_path("/claude-code-releases/2.1.331/win32-x64/claude.exe.zst"),
            Some("2.1.331/win32-x64/claude.exe.zst")
        );
        assert_eq!(
            sanitize_claude_code_rel_path("/claude-code-releases/2.1.331/darwin-arm64/claude.app.tar.zst"),
            Some("2.1.331/darwin-arm64/claude.app.tar.zst")
        );
        assert_eq!(
            sanitize_claude_code_rel_path("/claude-code-releases/../secret"),
            None
        );
        assert_eq!(
            sanitize_claude_code_rel_path("/claude-code-releases//etc/passwd"),
            None
        );
        assert_eq!(
            sanitize_claude_code_rel_path("/claude-code-releases/"),
            None
        );
        assert_eq!(
            sanitize_claude_code_rel_path("/claude-code-releases/foo?bar=1"),
            None
        );
        assert_eq!(
            sanitize_claude_code_rel_path(
                "/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.354/win32-x64/claude.exe.zst"
            ),
            Some("rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.354/win32-x64/claude.exe.zst")
        );
        assert_eq!(
            claude_code_mirror_rel_candidates(
                "rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.354/win32-x64/claude.exe.zst"
            ),
            vec![
                "2.1.354/win32-x64/claude.exe.zst".to_string(),
                "rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.354/win32-x64/claude.exe.zst"
                    .to_string(),
            ]
        );
        assert_eq!(
            claude_code_mirror_rel_candidates("beta/2.1.354/win32-x64/claude.exe.zst"),
            vec![
                "2.1.354/win32-x64/claude.exe.zst".to_string(),
                "beta/2.1.354/win32-x64/claude.exe.zst".to_string(),
            ]
        );
        assert_eq!(
            claude_code_mirror_rel_candidates("2.1.354/darwin-arm64/claude.app.tar.zst"),
            vec!["2.1.354/darwin-arm64/claude.app.tar.zst".to_string()]
        );
    }

    #[tokio::test]
    async fn claude_code_releases_proxy_prefers_mirror_and_falls_back_to_upstream() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend_addr = listener.local_addr().unwrap();
        let backend_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| async move {
                        let path = req.uri().path().to_string();
                        let range = req
                            .headers()
                            .get("range")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        let resp = match path.as_str() {
                            "/mirror/2.1.331/win32-x64/claude.exe.zst" => {
                                if range == "bytes=4-" {
                                    Response::builder()
                                        .status(StatusCode::PARTIAL_CONTENT)
                                        .header("content-range", "bytes 4-9/10")
                                        .header("content-length", "6")
                                        .body(full_body("MIRROR"))
                                        .unwrap()
                                } else {
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-length", "10")
                                        .body(full_body("0123MIRROR"))
                                        .unwrap()
                                }
                            }
                            "/mirror/2.1.354/darwin-arm64/claude.app.tar.zst" => Response::builder()
                                .status(StatusCode::OK)
                                .header("content-length", "13")
                                .body(full_body("MIRROR_RC_MAC"))
                                .unwrap(),
                            "/upstream/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.999/win32-x64/claude.exe.zst" => {
                                Response::builder()
                                    .status(StatusCode::OK)
                                    .header("content-length", "11")
                                    .body(full_body("UPSTREAM_RC"))
                                    .unwrap()
                            }
                            "/upstream/2.1.999/win32-x64/claude.exe.zst" => Response::builder()
                                .status(StatusCode::OK)
                                .header("content-length", "8")
                                .body(full_body("UPSTREAM"))
                                .unwrap(),
                            _ => Response::builder()
                                .status(StatusCode::NOT_FOUND)
                                .body(full_body("not found"))
                                .unwrap(),
                        };
                        Ok::<_, Infallible>(resp)
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let proxy_task = tokio::spawn(async move {
            let _ = serve_proxy_on_listener(proxy_listener, paths).await;
        });

        std::env::set_var(
            "TAKO_CLAUDE_CODE_MIRROR_URL",
            format!("http://{backend_addr}/mirror"),
        );
        std::env::set_var(
            "TAKO_CLAUDE_CODE_UPSTREAM_URL",
            format!("http://{backend_addr}/upstream"),
        );

        let client = Client::builder().no_proxy().build().unwrap();

        // 1. Mirror hit + Range forwarding
        let r1 = client
            .get(format!(
                "http://{proxy_addr}/claude-code-releases/2.1.331/win32-x64/claude.exe.zst"
            ))
            .header("range", "bytes=4-")
            .send()
            .await
            .unwrap();
        assert_eq!(r1.status(), reqwest::StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            r1.headers().get("content-range").and_then(|v| v.to_str().ok()),
            Some("bytes 4-9/10")
        );
        assert_eq!(r1.text().await.unwrap(), "MIRROR");

        // 2. Mirror 404 falls back cleanly to upstream
        let r2 = client
            .get(format!(
                "http://{proxy_addr}/claude-code-releases/2.1.999/win32-x64/claude.exe.zst"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), reqwest::StatusCode::OK);
        assert_eq!(r2.text().await.unwrap(), "UPSTREAM");

        // 3. RC commit-scoped path (Claude Desktop 19.39161.7) maps to canonical China CDN mirror
        let r_rc_mirror = client
            .get(format!(
                "http://{proxy_addr}/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.354/darwin-arm64/claude.app.tar.zst"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r_rc_mirror.status(), reqwest::StatusCode::OK);
        assert_eq!(r_rc_mirror.text().await.unwrap(), "MIRROR_RC_MAC");

        // 4. RC commit-scoped path missing from mirror falls back to upstream with exact RC path
        let r_rc_upstream = client
            .get(format!(
                "http://{proxy_addr}/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.999/win32-x64/claude.exe.zst"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r_rc_upstream.status(), reqwest::StatusCode::OK);
        assert_eq!(r_rc_upstream.text().await.unwrap(), "UPSTREAM_RC");

        // 5. Traversal path rejected with 400
        let r3 = client
            .get(format!(
                "http://{proxy_addr}/claude-code-releases/..%2Fsecret"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r3.status(), reqwest::StatusCode::BAD_REQUEST);

        std::env::remove_var("TAKO_CLAUDE_CODE_MIRROR_URL");
        std::env::remove_var("TAKO_CLAUDE_CODE_UPSTREAM_URL");
        proxy_task.abort();
        backend_task.abort();
    }

    #[test]
    fn workbuddy_request_body_strips_custom_model_prefix() {
        let prefixed = br#"{"model":"custom:claude-opus-5-5","messages":[{"role":"user","content":"hi"}]}"#;
        let out: Value = serde_json::from_slice(&normalize_workbuddy_request_body(prefixed)).unwrap();
        assert_eq!(out["model"], "claude-opus-5-5");
        assert_eq!(out["messages"][0]["content"], "hi");

        let local_prefixed = br#"{"model":"custom-local:gpt-6.2-sol","stream":true}"#;
        let out2: Value =
            serde_json::from_slice(&normalize_workbuddy_request_body(local_prefixed)).unwrap();
        assert_eq!(out2["model"], "gpt-6.2-sol");
        assert_eq!(out2["stream"], true);

        let canonical = br#"{"model":"deepseek-v4.1-flash"}"#;
        let out3: Value = serde_json::from_slice(&normalize_workbuddy_request_body(canonical)).unwrap();
        assert_eq!(out3["model"], "deepseek-v4.1-flash");
    }

    #[test]
    fn workbuddy_model_options_filters_non_chat_and_marks_recommended() {
        let upstream = json!({
            "data": [
                {"id": "claude-opus-5-5", "supported_endpoint_types": ["anthropic", "openai"]},
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "swe-2-1", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gemini-4-neon", "supported_endpoint_types": ["gemini", "openai"]},
                {"id": "gpt-4o-mini", "supported_endpoint_types": ["openai"]},
                {"id": "claude-haiku-4-5", "supported_endpoint_types": ["anthropic", "openai"]},
                {"id": "gemini-3.1-flash-image", "supported_endpoint_types": ["gemini", "openai"]},
                {"id": "text-embedding-3-large", "supported_endpoint_types": ["openai"]}
            ]
        });
        let mut pricing = PricingCache::default();
        pricing.reasoning_levels.insert(
            "claude-opus-5-5".to_string(),
            vec!["low".to_string(), "medium".to_string(), "high".to_string()],
        );
        pricing.reasoning_levels.insert(
            "swe-2-1".to_string(),
            vec![
                "low".to_string(),
                "medium".to_string(),
                "high".to_string(),
                "xhigh".to_string(),
                "max".to_string(),
            ],
        );
        pricing.reasoning_levels.insert(
            "gemini-4-neon".to_string(),
            vec![
                "low".to_string(),
                "medium".to_string(),
                "high".to_string(),
                "xhigh".to_string(),
            ],
        );
        let perf = HashMap::new();
        let filter = ClientModelFilter::default_workbuddy();
        let resp = build_workbuddy_model_options(&upstream, &pricing, &perf, &filter);
        assert_eq!(resp.app_id, AppId::WorkBuddy);
        let ids: Vec<&str> = resp.models.iter().map(|m| m.id.as_str()).collect();
        assert!(ids.contains(&"claude-opus-5-5"));
        assert!(ids.contains(&"gpt-6.2-sol"));
        assert!(ids.contains(&"swe-2-1"));
        assert!(ids.contains(&"gemini-4-neon"));
        assert!(ids.contains(&"gpt-4o-mini"));
        assert!(ids.contains(&"claude-haiku-4-5"));
        assert!(!ids.contains(&"gemini-3.1-flash-image"));
        assert!(!ids.contains(&"text-embedding-3-large"));
        assert_eq!(resp.visible_count, 4);

        let by_id = |target: &str| {
            resp.models
                .iter()
                .find(|m| m.id == target)
                .expect(target)
                .effort_levels
                .clone()
        };
        assert_eq!(by_id("claude-opus-5-5"), vec!["low", "medium", "high"]);
        assert_eq!(
            by_id("swe-2-1"),
            vec!["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(by_id("gemini-4-neon"), vec!["low", "medium", "high", "xhigh"]);
        assert_eq!(
            by_id("gpt-6.2-sol"),
            vec!["low", "medium", "high", "xhigh", "max"]
        );
        assert!(by_id("gpt-4o-mini").is_empty());
        assert!(by_id("claude-haiku-4-5").is_empty());
    }

    #[test]
    fn health_matches_current_binary_rejects_stale_protocol_or_exe_mtime() {
        let ver = env!("CARGO_PKG_VERSION");
        let fresh = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{{\"ok\":true,\"service\":\"tako-switch-gateway\",\"version\":\"{ver}\",\"protocol_rev\":{GATEWAY_PROTOCOL_REV},\"capabilities\":[\"claude_wire_alias\"],\"exe_mtime\":1795690000,\"routes\":[\"antigravity\",\"codex\",\"claude\",\"claude-code\",\"workbuddy\",\"claude-code-releases\"]}}"
        );
        assert!(health_matches_current_binary(&fresh, Some(1795690000)));
        assert!(!health_matches_current_binary(&fresh, Some(1795699999)));

        // Legacy gateway from same Cargo version without protocol_rev / claude_wire_alias must reload.
        let legacy_same_ver = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{{\"ok\":true,\"service\":\"tako-switch-gateway\",\"version\":\"{ver}\",\"routes\":[\"antigravity\",\"codex\",\"claude\",\"workbuddy\",\"claude-code-releases\"]}}"
        );
        assert!(!health_matches_current_binary(&legacy_same_ver, None));
    }

    #[test]
    fn model_picker_description_embeds_concise_intro_and_price_tier() {
        let pricing = parse_pricing_metadata(&json!({
            "group_ratio": { "default": 1.0 },
            "data": [
                {
                    "model_name": "claude-opus-5-5",
                    "quota_type": 0,
                    "model_ratio": 2.0,
                    "completion_ratio": 5.0,
                    "enable_groups": ["default"],
                    "group_channel_ratio_min": { "default": 0.8 }
                },
                {
                    "model_name": "claude-fable-5-2",
                    "quota_type": 0,
                    "model_ratio": 4.0,
                    "completion_ratio": 5.0,
                    "enable_groups": ["default"],
                    "group_channel_ratio_min": { "default": 3.6 }
                },
                {
                    "model_name": "swe-2-1",
                    "quota_type": 0,
                    "model_ratio": 1.5,
                    "completion_ratio": 5.0,
                    "enable_groups": ["default"],
                    "group_channel_ratio_min": { "default": 0.2 }
                },
                {
                    "model_name": "gemma-4-31b-it",
                    "quota_type": 0,
                    "model_ratio": 0.0,
                    "model_price": 0.0
                },
                {
                    "model_name": "hy4flash-free",
                    "quota_type": 0,
                    "model_ratio": 0.0,
                    "model_price": 0.0
                }
            ]
        }));
        let upstream = json!({
            "data": [
                {"id": "claude-opus-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-fable-5-2", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "swe-2-1", "owned_by": "openai", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "glm-5.3", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]}
            ]
        });

        let catalog = build_claude_models_catalog(&upstream, &pricing);
        let data = catalog["data"].as_array().unwrap();
        let desc_of = |id: &str| {
            data.iter()
                .find(|m| m["id"].as_str() == Some(id))
                .and_then(|m| m["description"].as_str())
                .unwrap_or("")
                .to_string()
        };

        // input = 2*2*0.8 = $3.2 -> ¥1.07; output = $16 -> ¥5.33 => 适中
        assert_eq!(
            desc_of("claude-opus-5-5"),
            "1M · 最新旗舰推理与编码 · 适中"
        );
        // output = ¥48 => 贵
        assert_eq!(
            desc_of("claude-fable-5-2"),
            "1M · 创作、写作与分析 · 贵"
        );
        // input = ¥0.2; output = ¥1 => 便宜
        assert_eq!(desc_of("swe-2-1"), "262K · 新一代专精编码智能体 · 便宜");
        // Model missing from pricing falls back cleanly to intro only.
        assert_eq!(desc_of("glm-5.3"), "1M · 旗舰长程编码与交付");

        // Codex catalog shares the same tier tag formatting.
        let codex_catalog = build_codex_models_catalog(&upstream, &pricing, None);
        let codex_swe = codex_catalog["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["slug"].as_str() == Some("swe-2-1"))
            .and_then(|m| m["description"].as_str());
        assert_eq!(codex_swe, Some("262K · 新一代专精编码智能体 · 便宜"));

        // Free model avoids duplicating "免费" when already in tagline, and appends "免费" otherwise.
        let free_desc = format_model_picker_description(
            "gemma-4-31b-it",
            None,
            pricing.prices.get("gemma-4-31b-it"),
        );
        assert_eq!(free_desc, "262K · 开源指令模型（免费档）");
        let hy_free_desc = format_model_picker_description(
            "hy4flash-free",
            None,
            pricing.prices.get("hy4flash-free"),
        );
        assert_eq!(hy_free_desc, "Tako 托管模型 · 免费");
    }

    #[test]
    fn strip_tako_model_prefix_rewrites_only_prefixed_models() {
        // prefixed -> stripped body routed to Tako
        let body = br#"{"model":"tako-claude-opus-5-5","input":"hi","stream":true}"#;
        let out = strip_tako_model_prefix(body).expect("prefixed must rewrite");
        let val: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(val["model"], "claude-opus-5-5");
        assert_eq!(val["input"], "hi");
        assert_eq!(val["stream"], true);

        // unprefixed official model -> None (stays on official route)
        assert!(strip_tako_model_prefix(br#"{"model":"gpt-5.4","input":"hi"}"#).is_none());
        // bare prefix with empty remainder -> None (never blank-slug upstream)
        assert!(strip_tako_model_prefix(br#"{"model":"tako-"}"#).is_none());
        // no model field -> None
        assert!(strip_tako_model_prefix(br#"{"input":"hi"}"#).is_none());
        // malformed JSON -> None (official route, never silently re-billed)
        assert!(strip_tako_model_prefix(b"not json").is_none());
        // empty body -> None
        assert!(strip_tako_model_prefix(b"").is_none());
        // array body -> None
        assert!(strip_tako_model_prefix(b"[1,2]").is_none());
    }

    #[test]
    fn map_codex_official_path_strips_v1_and_keeps_query() {
        assert_eq!(map_codex_official_path("/v1/responses"), "/responses");
        assert_eq!(
            map_codex_official_path("/v1/responses?stream=true"),
            "/responses?stream=true"
        );
        assert_eq!(map_codex_official_path("/v1"), "/");
        assert_eq!(
            map_codex_official_path("/v1beta/models"),
            "/v1beta/models",
            "only the exact /v1 prefix is stripped"
        );
    }

    #[test]
    fn codex_gpt_series_parses_dotted_versions_and_ignores_codenames() {
        assert_eq!(codex_gpt_series("gpt-5.4"), Some(vec![5, 4]));
        assert_eq!(codex_gpt_series("gpt-5.1-codex-max"), Some(vec![5, 1]));
        assert_eq!(codex_gpt_series("gpt-6.2-sol"), Some(vec![6, 2]));
        assert_eq!(codex_gpt_series("gpt-5"), Some(vec![5]));
        assert_eq!(codex_gpt_series("gpt-4o-mini"), Some(vec![4]));
        assert_eq!(codex_gpt_series("claude-opus-5-5"), None);
        assert_eq!(codex_gpt_series("swe-2-1"), None);
        // ordering used for the newest-series fallback
        assert!(vec![6, 2] > vec![5, 4]);
        assert!(vec![5, 10] > vec![5, 4]);
        assert!(vec![5, 4, 1] > vec![5, 4]);
    }

    #[test]
    fn fusion_rows_inherit_official_base_instructions_from_cache() {
        // rows synthesized for proxy models must stop carrying the frozen
        // one-line template when the local official cache offers instructions:
        // exact series wins first, then the newest official series; rows with
        // no gpt donor keep the default template.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[
                {"slug":"gpt-5.4","display_name":"GPT-5.4","base_instructions":"OFFICIAL-54-INSTRUCTIONS"},
                {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol","base_instructions":"OFFICIAL-NEWEST-INSTRUCTIONS"}
            ]}"#,
        )
        .unwrap();
        let tako_catalog = json!({"models":[
            {"slug":"gpt-5.4-mini","display_name":"x","base_instructions":DEFAULT_CODEX_BASE_INSTRUCTIONS},
            {"slug":"gpt-6.3-sol","display_name":"x","base_instructions":DEFAULT_CODEX_BASE_INSTRUCTIONS},
            {"slug":"claude-opus-5-5","display_name":"x","base_instructions":DEFAULT_CODEX_BASE_INSTRUCTIONS}
        ]});
        let merged = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        let rows = merged["models"].as_array().unwrap();
        let get = |slug: &str| {
            rows.iter()
                .find(|r| r["slug"].as_str() == Some(slug))
                .and_then(|r| r["base_instructions"].as_str().map(str::to_string))
        };
        // exact-series inheritance for the 5.4 family
        assert_eq!(get("tako-gpt-5.4-mini").as_deref(), Some("OFFICIAL-54-INSTRUCTIONS"));
        // newest-series fallback for a series with no exact donor
        assert_eq!(get("tako-gpt-6.3-sol").as_deref(), Some("OFFICIAL-NEWEST-INSTRUCTIONS"));
        // non-gpt proxy rows never inherit foreign instructions
        assert_eq!(get("tako-claude-opus-5-5").as_deref(), Some(DEFAULT_CODEX_BASE_INSTRUCTIONS));

        // no cache at all -> template stays, nothing crashes
        let tmp2 = tempfile::TempDir::new().unwrap();
        let paths2 = AppPaths::for_test(tmp2.path());
        fs::create_dir_all(&paths2.codex_dir).unwrap();
        let merged2 = build_fusion_merged_catalog(&paths2, Some(&tako_catalog));
        let rows2 = merged2["models"].as_array().unwrap();
        assert_eq!(
            rows2[0]["base_instructions"].as_str(),
            Some(DEFAULT_CODEX_BASE_INSTRUCTIONS)
        );
    }

    #[test]
    fn official_instructions_harvest_skips_artifact_rows() {
        // fused client caches contain our own tako- rows and unprefixed ghost
        // rows with localized descriptions; none of them may feed back into
        // the official instructions table.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[
                {"slug":"tako-gpt-9","display_name":"[Tako] x","base_instructions":"ARTIFACT-INSTR"},
                {"slug":"gpt-8.1","display_name":"x","base_instructions":"ARTIFACT-INSTR2","description":"1M · 编程主力"},
                {"slug":"gpt-5.4","display_name":"GPT-5.4","base_instructions":"GENUINE-INSTR"}
            ]}"#,
        )
        .unwrap();
        let table = load_official_codex_instructions(&paths);
        assert!(table.newest.is_some());
        let merged = table
            .by_series
            .values()
            .cloned()
            .collect::<Vec<String>>()
            .join("|");
        assert_eq!(merged, "GENUINE-INSTR");
    }

    #[test]
    fn managed_catalog_pins_all_rows_to_v1_and_inherits_official_instructions() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[
                {"slug":"gpt-5.4","display_name":"GPT-5.4","base_instructions":"OFFICIAL-INSTR"}
            ]}"#,
        )
        .unwrap();
        let catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"[Tako] GPT-6.2 Sol","base_instructions":DEFAULT_CODEX_BASE_INSTRUCTIONS},
            {"slug":"swe-2","display_name":"SWE-2","base_instructions":DEFAULT_CODEX_BASE_INSTRUCTIONS}
        ]});
        let merged = build_codex_managed_catalog(&paths, Some(&catalog));
        let rows = merged["models"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        // managed rows are unprefixed but still proxy-routed: v1 for all
        for row in rows {
            assert_eq!(row["multi_agent_version"], "v1");
        }
        // gpt rows inherit the official instructions (newest-series fallback),
        // even though the slug prefix was stripped in managed mode
        assert_eq!(rows[0]["base_instructions"].as_str(), Some("OFFICIAL-INSTR"));
        assert_eq!(
            rows[1]["base_instructions"].as_str(),
            Some(DEFAULT_CODEX_BASE_INSTRUCTIONS)
        );
    }

    #[test]
    fn codex_catalog_auto_compact_token_limit_is_server_controlled_and_clamped() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "swe-2"},
                {"model_name": "gpt-6.2-sol", "client_overrides": {"codex": {"auto_compact_token_limit": 800000}}},
                {"model_name": "kimi-k3", "client_overrides": {"codex": {"auto_compact_token_limit": 99000000}}}
            ]
        }));
        let upstream = json!({
            "data": [
                {"id": "swe-2", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "kimi-k3", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });
        let catalog = build_codex_models_catalog(&upstream, &pricing, None);
        let models = catalog["models"].as_array().unwrap();
        let row = |slug: &str| {
            models
                .iter()
                .find(|m| m["slug"].as_str() == Some(slug))
                .cloned()
                .unwrap()
        };
        // without a server override no limit is emitted — no hardcoded cap
        assert!(row("swe-2").get("auto_compact_token_limit").is_none());
        // server override passes through
        assert_eq!(
            row("gpt-6.2-sol")["auto_compact_token_limit"].as_u64(),
            Some(800000)
        );
        // oversized values clamp to the row's context window
        let dp = row("kimi-k3");
        let ctx = dp["context_window"].as_u64().unwrap();
        assert_eq!(dp["auto_compact_token_limit"].as_u64(), Some(ctx));
    }


    #[test]
    fn fusion_merged_catalog_official_rows_keep_v2_tako_rows_pin_v1() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[
                {"slug":"gpt-5.4","display_name":"GPT-5.4","priority":7,"multi_agent_version":"v2"},
                {"slug":"gpt-5.5","display_name":"GPT-5.5","priority":9}
            ]}"#,
        )
        .unwrap();

        let tako_catalog = json!({"models":[
            {"slug":"claude-opus-5-5","display_name":"Claude Opus 5.5","priority":1},
            {"slug":"codex-auto-review","display_name":"Review","priority":99}
        ]});

        let merged = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        let rows = merged["models"].as_array().unwrap();
        assert_eq!(rows.len(), 4);

        // official rows come first and keep their original slugs
        assert_eq!(rows[0]["slug"], "gpt-5.4");
        assert_eq!(rows[1]["slug"], "gpt-5.5");
        // tako rows are re-slugged with the prefix
        assert_eq!(rows[2]["slug"], "tako-claude-opus-5-5");
        assert_eq!(rows[3]["slug"], "tako-codex-auto-review");
        // tako rows carry a [Tako] display prefix; official rows do not
        assert_eq!(rows[0]["display_name"], "GPT-5.4");
        assert_eq!(rows[2]["display_name"], "[Tako] Claude Opus 5.5");
        assert_eq!(rows[3]["display_name"], "[Tako] Review");
        // proxy-routed rows are pinned to the classic v1 sub-agent protocol,
        // while genuine official rows keep the upstream v2 protocol: their
        // traffic passes through to the official backend unchanged, so v2
        // sub-agents can still be decrypted there.
        for row in &rows[..2] {
            assert_eq!(row["multi_agent_version"], "v2");
        }
        for row in &rows[2..] {
            assert_eq!(row["multi_agent_version"], "v1");
        }
        // priorities are re-numbered contiguously from 1
        let prios: Vec<i64> = rows.iter().map(|r| r["priority"].as_i64().unwrap()).collect();
        assert_eq!(prios, vec![1, 2, 3, 4]);

        // without tako rows the official rows still ship (picker never empty)
        let merged_official_only = build_fusion_merged_catalog(&paths, None);
        let rows2 = merged_official_only["models"].as_array().unwrap();
        assert_eq!(rows2.len(), 2);
        assert_eq!(rows2[0]["slug"], "gpt-5.4");

        // without any cache the catalog is valid but empty
        let tmp2 = tempfile::TempDir::new().unwrap();
        let paths2 = AppPaths::for_test(tmp2.path());
        let merged_empty = build_fusion_merged_catalog(&paths2, None);
        assert_eq!(merged_empty["models"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn fusion_merged_catalog_never_duplicates_when_client_caches_the_merge() {
        // models_cache.json is written by the Codex client and, in fusion mode,
        // caches OUR merged output. Feeding it back must never re-add the
        // tako- rows, no matter how many refresh rounds pass.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();

        let tako_catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol","priority":1},
            {"slug":"gpt-6.2-astra","display_name":"GPT-6.2 Astra","priority":1},
            {"slug":"swe-2-1","display_name":"SWE-2.1","priority":1},
            {"slug":"claude-opus-5-5","display_name":"Claude Opus 5.5","priority":1},
            {"slug":"claude-sonnet-5-5","display_name":"Claude Sonnet 5.5","priority":1},
            {"slug":"deepseek-v4.1-flash","display_name":"DeepSeek V4.1 Flash","priority":1}
        ]});

        // round 1: client already cached official rows only
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[{"slug":"gpt-5.4","display_name":"GPT-5.4"}]}"#,
        )
        .unwrap();
        let round1 = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        assert_eq!(round1["models"].as_array().unwrap().len(), 7);

        // simulate the client caching the merged catalog back, then re-merge
        // repeatedly: the row count and slug set must be a fixed point.
        let mut current = round1;
        for _ in 0..3 {
            fs::write(
                paths.codex_dir.join("models_cache.json"),
                serde_json::to_vec(&current).unwrap(),
            )
            .unwrap();
            current = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        }
        let rows = current["models"].as_array().unwrap();
        assert_eq!(rows.len(), 7, "re-merging must be idempotent");

        let mut slugs: Vec<&str> = rows.iter().map(|r| r["slug"].as_str().unwrap()).collect();
        slugs.sort_unstable();
        slugs.dedup();
        assert_eq!(slugs.len(), rows.len(), "no duplicate slugs");

        let tako_count = rows
            .iter()
            .filter(|r| r["slug"].as_str().unwrap().starts_with(TAKO_MODEL_PREFIX))
            .count();
        assert_eq!(tako_count, 6, "each tako model appears exactly once");

        // display prefixes never double up across rounds
        for row in rows {
            let name = row["display_name"].as_str().unwrap_or("");
            assert!(
                !name.contains("[Tako] [Tako]"),
                "display prefix must not accumulate: {name}"
            );
            if row["slug"].as_str().unwrap().starts_with(TAKO_MODEL_PREFIX) {
                assert!(
                    name.starts_with(TAKO_DISPLAY_PREFIX),
                    "tako rows always carry the display prefix: {name}"
                );
            } else {
                assert!(
                    !name.starts_with(TAKO_DISPLAY_PREFIX),
                    "official rows never carry the display prefix: {name}"
                );
            }
        }

        // priorities stay contiguous after renumbering
        let prios: Vec<i64> = rows.iter().map(|r| r["priority"].as_i64().unwrap()).collect();
        let expect: Vec<i64> = (1..=rows.len() as i64).collect();
        assert_eq!(prios, expect);
    }

    #[test]
    fn fusion_merged_catalog_dedupes_shared_slugs_and_skips_prefix_in_cache() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        // the cache itself already has a duplicated official row and a stale
        // merged artifact row
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[
                {"slug":"gpt-5.4","display_name":"GPT-5.4"},
                {"slug":"gpt-5.4","display_name":"GPT-5.4 clone"},
                {"slug":"tako-stale-model","display_name":"[Tako] Stale"}
            ]}"#,
        )
        .unwrap();
        let tako_catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol"},
            {"slug":"tako-gpt-6.2-sol","display_name":"GPT-6.2 Sol double-prefixed input"}
        ]});
        let merged = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        let rows = merged["models"].as_array().unwrap();
        // 1 official row (deduped) + 1 tako row (double-prefixed input deduped
        // onto the same final slug)
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["slug"], "gpt-5.4");
        assert_eq!(rows[0]["display_name"], "GPT-5.4");
        assert_eq!(rows[1]["slug"], "tako-gpt-6.2-sol");
        assert_eq!(rows[1]["display_name"], "[Tako] GPT-6.2 Sol");
    }

    #[test]
    fn fusion_merged_catalog_drops_tako_mode_ghost_rows_from_cache() {
        // While running in full-Tako mode the client caches the unprefixed
        // rows of /codex/models. In fusion those slugs would be routed to the
        // OFFICIAL upstream (no prefix) and fail, and their display names
        // collide with the [Tako] rows — the exact duplication users saw.
        // Rows carrying our synthesized base_instructions template are ghosts
        // and must never enter the official section.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        let cache_val = json!({
            "models": [
                {"slug": "gpt-6.2-sol", "display_name": "GPT-6.2 Sol", "base_instructions": DEFAULT_CODEX_BASE_INSTRUCTIONS},
                {"slug": "gemini-4-neon", "display_name": "Gemini 4 Neon", "base_instructions": LEGACY_DEFAULT_CODEX_BASE_INSTRUCTIONS},
                {"slug": "gpt-5.4", "display_name": "GPT-5.4", "base_instructions": "real official instructions"},
                {"slug": "gpt-5.5", "display_name": "GPT-5.5"}
            ]
        });
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            serde_json::to_vec(&cache_val).unwrap(),
        )
        .unwrap();

        let tako_catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol"}
        ]});
        let merged = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        let rows = merged["models"].as_array().unwrap();
        let slugs: Vec<&str> = rows.iter().map(|r| r["slug"].as_str().unwrap()).collect();
        assert_eq!(slugs, vec!["gpt-5.4", "gpt-5.5", "tako-gpt-6.2-sol"]);
        // official rows missing base_instructions entirely are untouched, and
        // no unprefixed ghost of a Tako-only model survives
        assert!(!slugs.contains(&"gpt-6.2-sol"));
    }

    #[test]
    fn sanitize_codex_models_cache_removes_artifacts_and_keeps_official_rows() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        let cache_path = paths.codex_dir.join("models_cache.json");
        let cache_val = json!({
            "fetched_at": 123,
            "models": [
                {"slug": "gpt-6.2-sol", "display_name": "GPT-6.2 Sol", "base_instructions": DEFAULT_CODEX_BASE_INSTRUCTIONS},
                {"slug": "gemini-4-neon", "display_name": "Gemini 4 Neon", "base_instructions": LEGACY_DEFAULT_CODEX_BASE_INSTRUCTIONS},
                {"slug": "tako-claude-opus-5-5", "display_name": "[Tako] Claude Opus 5.5"},
                {"slug": "gpt-5.4", "display_name": "GPT-5.4"},
                {"slug": "gpt-5.5", "display_name": "GPT-5.5", "base_instructions": "official real ones"}
            ]
        });
        fs::write(
            &cache_path,
            serde_json::to_vec(&cache_val).unwrap(),
        )
        .unwrap();

        sanitize_codex_models_cache(&paths);
        let val: Value =
            serde_json::from_slice(&fs::read(&cache_path).unwrap()).unwrap();
        let slugs: Vec<&str> = val["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["slug"].as_str().unwrap())
            .collect();
        assert_eq!(slugs, vec!["gpt-5.4", "gpt-5.5"]);
        // non-model keys survive the rewrite
        assert_eq!(val["fetched_at"], json!(123));

        // already-clean files are left byte-identical (no rewrite)
        let clean_bytes = fs::read(&cache_path).unwrap();
        sanitize_codex_models_cache(&paths);
        assert_eq!(fs::read(&cache_path).unwrap(), clean_bytes);

        // missing / invalid files are no-ops, never errors
        let tmp2 = tempfile::TempDir::new().unwrap();
        let paths2 = AppPaths::for_test(tmp2.path());
        sanitize_codex_models_cache(&paths2);
        fs::create_dir_all(&paths2.codex_dir).unwrap();
        fs::write(paths2.codex_dir.join("models_cache.json"), b"not json").unwrap();
        sanitize_codex_models_cache(&paths2);
        assert_eq!(
            fs::read(paths2.codex_dir.join("models_cache.json")).unwrap(),
            b"not json"
        );
    }

    #[test]
    fn codex_default_base_instructions_enforces_one_go_completion_and_legacy_compat() {
        let upstream = json!({
            "data": [
                {"id": "gemini-4-neon", "owned_by": "google", "supported_endpoint_types": ["openai", "openai-response", "gemini"]}
            ]
        });
        let pricing = PricingCache::default();
        let catalog = build_codex_models_catalog(&upstream, &pricing, None);
        let neon = catalog["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["slug"].as_str() == Some("gemini-4-neon"))
            .expect("gemini-4-neon must be in codex catalog");
        let instr = neon["base_instructions"].as_str().unwrap();
        assert_eq!(instr, DEFAULT_CODEX_BASE_INSTRUCTIONS);
        assert!(instr.contains("# Autonomy and One-Go Completion"));
        assert!(instr.contains("ask the user to reply \"continue\" / \"继续\""));
        assert!(instr.contains("If the user simply replied 'continue'"));
        assert!(instr.contains("[file.ts](/abs/path/to/file.ts)"));
        assert!(instr.contains("never use image embed syntax `![...]`"));

        // Both current and legacy 167-char synthesized base_instructions must be
        // recognized as Tako template rows so fusion upgrades never leak ghost rows
        // or harvest our own synthesized templates as official GPT instructions.
        assert!(is_tako_template_row(
            &json!({"slug": "gemini-4-neon", "base_instructions": DEFAULT_CODEX_BASE_INSTRUCTIONS})
        ));
        assert!(is_tako_template_row(
            &json!({"slug": "gemini-4-neon", "base_instructions": LEGACY_DEFAULT_CODEX_BASE_INSTRUCTIONS})
        ));
        assert!(!is_tako_template_row(
            &json!({"slug": "gpt-5.4", "base_instructions": "You are Codex, an agent based on GPT-5."})
        ));
    }

    #[test]
    fn fusion_merged_catalog_none_falls_back_to_cached_tako_rows() {
        // Transient outage path: no fresh upstream rows. Cached tako- rows are
        // preserved (deduped, prefix-normalized) instead of vanishing.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[
                {"slug":"gpt-5.4","display_name":"GPT-5.4"},
                {"slug":"tako-gpt-6.2-sol","display_name":"GPT-6.2 Sol"},
                {"slug":"tako-claude-opus-5-5","display_name":"[Tako] Claude Opus 5.5"}
            ]}"#,
        )
        .unwrap();
        let merged = build_fusion_merged_catalog(&paths, None);
        let rows = merged["models"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["slug"], "gpt-5.4");
        assert_eq!(rows[1]["slug"], "tako-gpt-6.2-sol");
        assert_eq!(rows[1]["display_name"], "[Tako] GPT-6.2 Sol");
        assert_eq!(rows[2]["display_name"], "[Tako] Claude Opus 5.5");
        assert_eq!(rows[2]["multi_agent_version"], "v1");
    }

    #[test]
    fn fusion_drops_tako_ghost_rows_even_when_client_strips_base_instructions() {
        // Real Codex clients omit `base_instructions` when writing
        // `models_cache.json` on disk, while keeping Tako's localized
        // ` · 便宜/适中/贵` description suffix. Both sanitize and merge must
        // still drop those unprefixed ghost rows and preserve genuine official
        // rows.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        let cache_path = paths.codex_dir.join("models_cache.json");
        fs::write(
            &cache_path,
            r#"{"models":[
                {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol","description":"1M · 6.2 编程与智能体主力 · 适中"},
                {"slug":"swe-2-1","display_name":"SWE-2.1","description":"262K · 新一代专精编码智能体 · 便宜"},
                {"slug":"gpt-5.4","display_name":"GPT-5.4","description":"Latest frontier agentic coding model."}
            ]}"#,
        )
        .unwrap();

        let tako_catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol"},
            {"slug":"swe-2-1","display_name":"SWE-2.1"}
        ]});

        let merged = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        let rows = merged["models"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["slug"], "gpt-5.4");
        assert_eq!(rows[1]["slug"], "tako-gpt-6.2-sol");
        assert_eq!(rows[1]["display_name"], "[Tako] GPT-6.2 Sol");
        assert_eq!(rows[2]["slug"], "tako-swe-2-1");
        assert_eq!(rows[2]["display_name"], "[Tako] SWE-2.1");

        sanitize_codex_models_cache(&paths);
        let cleaned: Value = serde_json::from_slice(&fs::read(&cache_path).unwrap()).unwrap();
        let cleaned_slugs: Vec<&str> = cleaned["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["slug"].as_str().unwrap())
            .collect();
        assert_eq!(cleaned_slugs, vec!["gpt-5.4"]);
    }

    #[test]
    fn upstream_headers_for_codex_official_pass_authorization_through_verbatim() {
        // CodexOfficial must copy the client Authorization header untouched
        // and must never receive an injected Tako bearer token.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        crate::config::save_switch_auth(&paths, Some("cr_must_not_leak"), Some("1"), Some("oauth")).unwrap();

        let mut incoming = hyper::HeaderMap::new();
        incoming.insert("authorization", HeaderValue::from_static("Bearer user-official-token"));
        incoming.insert("openai-beta", HeaderValue::from_static("responses=experimental"));
        incoming.insert("content-length", HeaderValue::from_static("123"));

        let out = build_upstream_headers(&paths, &incoming, ClientKind::CodexOfficial);
        assert_eq!(
            out.get("authorization").unwrap().to_str().unwrap(),
            "Bearer user-official-token",
            "official token forwarded verbatim"
        );
        assert!(
            !out.get("authorization").unwrap().to_str().unwrap().contains("cr_must_not_leak"),
            "tako key must never ride on official requests"
        );
        assert!(out.get("openai-beta").is_some(), "client beta flags pass through");
        assert!(out.get("content-length").is_none(), "hop headers still stripped");

        // contrast: plain Codex kind replaces Authorization with the Tako key
        let out2 = build_upstream_headers(&paths, &incoming, ClientKind::Codex);
        assert_eq!(
            out2.get("authorization").unwrap().to_str().unwrap(),
            "Bearer cr_must_not_leak"
        );
    }

    #[test]
    fn official_failure_never_falls_back_to_tako() {
        // Unprefixed / malformed bodies stay on the official route (None).
        // A later 5xx from chatgpt.com cannot be reclassified onto Tako.
        assert!(strip_tako_model_prefix(br#"{"model":"gpt-5.4"}"#).is_none());
        assert!(strip_tako_model_prefix(b"not-json").is_none());
        // Prefixed bodies are rewritten once; the official token is not involved.
        let rewritten = strip_tako_model_prefix(br#"{"model":"tako-claude-opus-5-5"}"#).unwrap();
        let val: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(val["model"], "claude-opus-5-5");

        let official = format!(
            "{CODEX_OFFICIAL_UPSTREAM_BASE}{}",
            map_codex_official_path("/v1/responses")
        );
        assert_eq!(
            official,
            "https://chatgpt.com/backend-api/codex/responses"
        );
        assert!(
            !official.contains("127.0.0.1"),
            "official upstream is not the local Tako proxy"
        );
    }

    /// Live `/api/pricing` item captured 2026-12-01. `enable_groups` has no
    /// `default` (the live `usable_group` map renamed that bucket), and `tags`
    /// is the comma-separated string `反代,Vision,1M,仅Claude Code`.
    /// Channel names in the fixture are placeholders; ratios and prices match
    /// the captured item.
    const LIVE_OPUS_5_5_PRICING_2026_12_01: &str =
        include_str!("fixtures/live_opus_5_5_pricing_2026_12_01.json");

    fn catalog_ids(catalog: &Value, list_key: &str, id_key: &str) -> Vec<String> {
        catalog
            .get(list_key)
            .and_then(Value::as_array)
            .unwrap_or(&Vec::new())
            .iter()
            .filter_map(|row| row.get(id_key).and_then(Value::as_str).map(str::to_string))
            .collect()
    }

    #[test]
    fn live_pricing_opus_5_5_without_default_group_stays_in_plaza() {
        let pricing_body: Value =
            serde_json::from_str(LIVE_OPUS_5_5_PRICING_2026_12_01).expect("live fixture parses");
        let item = &pricing_body["data"][0];
        assert_eq!(item["model_name"], "claude-opus-5-5");
        assert!(
            !item["enable_groups"]
                .as_array()
                .unwrap()
                .iter()
                .any(|g| g.as_str() == Some("default")),
            "fixture must keep the live no-default-group shape"
        );
        assert!(
            item["tags"].as_str().unwrap().contains("仅Claude Code"),
            "fixture must keep the live claude-code-only tag"
        );
        let channel_names: Vec<&str> = item["channels"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|ch| ch.get("channel_name").and_then(Value::as_str))
            .collect();
        assert!(
            channel_names.iter().all(|name| name.starts_with("relay-pool-")),
            "public fixture must not name upstream suppliers, got {channel_names:?}"
        );

        let plaza = build_plaza_model_options(&pricing_body, &HashMap::new());
        let opus = plaza
            .models
            .iter()
            .find(|m| m.id == "claude-opus-5-5")
            .expect("plaza must keep claude-opus-5-5 even without a default group");
        assert!(opus.visible);
        assert!(opus.recommended);
        assert_eq!(opus.family, "Claude");
        assert_eq!(opus.display_name, "Claude Opus 5.5");
        assert_eq!(opus.vendor_name.as_deref(), Some("Anthropic"));
        assert!(
            opus.tags.iter().any(|t| t == "仅Claude Code"),
            "claude-code-only tag must not hide the model, got {:?}",
            opus.tags
        );
        assert!(plaza.recommended_ids.iter().any(|id| id == "claude-opus-5-5"));
        assert!(
            opus.input_usd_per_m.is_some() && opus.output_usd_per_m.is_some(),
            "authorized groups must still produce a visible price, got in={:?} out={:?}",
            opus.input_usd_per_m,
            opus.output_usd_per_m
        );
    }

    /// Live `/v1/models` returns both Claude 5.5 ids with `owned_by: "google gemini"`
    /// because `supported_endpoint_types` includes `gemini`. Catalog membership is
    /// the model id, and `/api/pricing` must not inject models the key's `/v1/models`
    /// did not authorize.
    #[test]
    fn google_gemini_owner_keeps_claude_5_5_and_pricing_does_not_inject_catalog() {
        let upstream = json!({
            "data": [
                {
                    "id": "claude-opus-5-5",
                    "owned_by": "google gemini",
                    "supported_endpoint_types": ["anthropic", "openai", "gemini"]
                },
                {
                    "id": "claude-sonnet-5-5",
                    "owned_by": "google gemini",
                    "supported_endpoint_types": ["anthropic", "openai", "gemini"]
                },
                {
                    "id": "models/gemini-3.8-flash",
                    "owned_by": "google gemini",
                    "supported_endpoint_types": ["gemini", "openai", "anthropic"]
                },
                {
                    "id": "gemini-4-neon",
                    "owned_by": "google",
                    "supported_endpoint_types": ["gemini", "openai"]
                },
                {
                    "id": "gemma-3-27b",
                    "owned_by": "google",
                    "supported_endpoint_types": ["gemini", "openai", "anthropic"]
                },
                {
                    "id": "deepseek-v4-pro",
                    "owned_by": "deepseek",
                    "supported_endpoint_types": ["openai", "openai-response", "anthropic"]
                },
                {
                    "id": "gpt-6.2-sol",
                    "owned_by": "openai",
                    "supported_endpoint_types": ["openai", "openai-response", "anthropic"]
                }
            ]
        });
        let pricing_body = json!({
            "data": [
                {
                    "model_name": "claude-opus-5-5",
                    "owned_by": "google gemini",
                    "supported_endpoint_types": ["anthropic", "openai", "gemini"]
                },
                {
                    "model_name": "web_search",
                    "owned_by": "openai",
                    "supported_endpoint_types": ["search", "openai", "anthropic", "gemini"]
                },
                {
                    "model_name": "secret-unlisted-model",
                    "supported_endpoint_types": ["anthropic", "openai"]
                }
            ]
        });
        let pricing = parse_pricing_metadata(&pricing_body);
        let empty = PricingCache::default();

        assert_eq!(
            infer_vendor_name(
                "claude-opus-5-5",
                Some(&json!({"owned_by": "google gemini"}))
            )
            .as_deref(),
            Some("Anthropic")
        );
        assert_eq!(
            infer_vendor_name(
                "claude-sonnet-5-5",
                Some(&json!({"owned_by": "google gemini"}))
            )
            .as_deref(),
            Some("Anthropic")
        );
        assert_eq!(
            infer_vendor_name(
                "gemini-3.8-flash",
                Some(&json!({"owned_by": "google gemini"}))
            )
            .as_deref(),
            Some("Google")
        );

        for pricing_cache in [&pricing, &empty] {
            let claude = build_claude_models_catalog(&upstream, pricing_cache);
            let claude_ids = catalog_ids(&claude, "data", "id");
            assert!(
                claude_ids.iter().any(|id| id == "claude-opus-5-5"),
                "claude catalog dropped opus-5-5: {claude_ids:?}"
            );
            assert!(
                claude_ids.iter().any(|id| id == "claude-sonnet-5-5"),
                "claude catalog dropped sonnet-5-5: {claude_ids:?}"
            );
            assert!(
                claude_ids.iter().any(|id| id == "gemini-3.8-flash"),
                "claude catalog should unlock normalized gemini-3.8-flash: {claude_ids:?}"
            );
            assert!(
                !claude_ids.iter().any(|id| id.starts_with("models/") || id.contains("gemma")),
                "claude catalog kept unnormalized models/ prefix or gemma model: {claude_ids:?}"
            );
            assert!(!claude_ids.iter().any(|id| id == "gemini-4-neon"));
            assert!(!claude_ids.iter().any(|id| id == "deepseek-v4-pro"));
            assert!(!claude_ids.iter().any(|id| id == "web_search"));
            assert!(!claude_ids.iter().any(|id| id == "secret-unlisted-model"));

            let recommended =
                filter_claude_models_catalog(&claude, &ClientModelFilter::default_claude());
            let recommended_ids = catalog_ids(&recommended, "data", "id");
            assert!(recommended_ids.iter().any(|id| id == "claude-opus-5-5"));
            assert!(recommended_ids.iter().any(|id| id == "claude-sonnet-5-5"));

            let inference =
                build_claude_inference_models(&claude, &ClientModelFilter::default_claude());
            let inference_names: Vec<&str> = inference
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|row| row.get("name").and_then(Value::as_str))
                .collect();
            assert!(inference_names.contains(&"claude-opus-5-5"), "{inference_names:?}");
            assert!(inference_names.contains(&"claude-sonnet-5-5"), "{inference_names:?}");

            let claude_options = build_claude_model_options(
                &upstream,
                pricing_cache,
                &HashMap::new(),
                &ClientModelFilter::default_claude(),
            );
            for id in ["claude-opus-5-5", "claude-sonnet-5-5"] {
                let model = claude_options
                    .models
                    .iter()
                    .find(|m| m.id == id)
                    .unwrap_or_else(|| panic!("{id} missing from claude options"));
                assert!(model.visible, "{id} not visible under default claude filter");
                assert_eq!(model.vendor_name.as_deref(), Some("Anthropic"));
            }
            assert!(claude_options.models.iter().any(|m| m.id == "gemini-3.8-flash"));
            assert!(claude_options.models.iter().all(|m| {
                m.id != "web_search"
                    && m.id != "secret-unlisted-model"
                    && !m.id.starts_with("models/")
                    && !m.id.contains("gemma")
                    && m.id != "deepseek-v4-pro"
            }));

            let codex = build_codex_models_catalog(&upstream, pricing_cache, None);
            let codex_ids = catalog_ids(&codex, "models", "slug");
            assert!(codex_ids.iter().any(|id| id == "claude-opus-5-5"), "{codex_ids:?}");
            assert!(codex_ids.iter().any(|id| id == "claude-sonnet-5-5"), "{codex_ids:?}");
            assert!(codex_ids.iter().any(|id| id == "gemini-3.8-flash"), "{codex_ids:?}");
            assert!(codex_ids.iter().any(|id| id == "gemini-4-neon"), "{codex_ids:?}");
            assert!(!codex_ids.iter().any(|id| id.starts_with("models/") || id.contains("gemma")));
            assert!(!codex_ids.iter().any(|id| id == "deepseek-v4-pro"));
            assert!(!codex_ids.iter().any(|id| id == "web_search"));
            assert!(!codex_ids.iter().any(|id| id == "secret-unlisted-model"));

            let codex_options = build_codex_model_options(
                &upstream,
                pricing_cache,
                &HashMap::new(),
                &ClientModelFilter {
                    mode: ModelFilterMode::All,
                    enabled_ids: Vec::new(),
                },
            );
            for id in ["claude-opus-5-5", "claude-sonnet-5-5", "gemini-3.8-flash", "gemini-4-neon"] {
                assert!(
                    codex_options.models.iter().any(|m| m.id == id && m.visible),
                    "{id} missing from codex options: {:?}",
                    codex_options.models.iter().map(|m| &m.id).collect::<Vec<_>>()
                );
            }
            assert!(codex_options.models.iter().all(|m| {
                m.id != "web_search"
                    && m.id != "secret-unlisted-model"
                    && !m.id.starts_with("models/")
                    && !m.id.contains("gemma")
            }));

            let workbuddy = build_workbuddy_model_options(
                &upstream,
                pricing_cache,
                &HashMap::new(),
                &ClientModelFilter {
                    mode: ModelFilterMode::All,
                    enabled_ids: Vec::new(),
                },
            );
            let workbuddy_ids: Vec<&str> =
                workbuddy.models.iter().map(|m| m.id.as_str()).collect();
            assert!(!workbuddy_ids.contains(&"web_search"), "{workbuddy_ids:?}");
            assert!(!workbuddy_ids.contains(&"secret-unlisted-model"), "{workbuddy_ids:?}");
        }
    }

    #[test]
    fn fusion_merged_catalog_prefers_official_upstream_and_disables_websockets() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let official_catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol","prefer_websockets":true},
            {"slug":"gpt-5.4","display_name":"GPT-5.4","prefer_websockets":true}
        ]});
        let tako_catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol"},
            {"slug":"deepseek-v4.1-flash","display_name":"DeepSeek V4.1 Flash"}
        ]});

        let merged = build_fusion_merged_catalog_with_official(
            &paths,
            Some(&official_catalog),
            Some(&tako_catalog),
        );
        let rows = merged["models"].as_array().unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0]["slug"], "gpt-6.2-sol");
        assert_eq!(rows[1]["slug"], "gpt-5.4");
        assert_eq!(rows[2]["slug"], "tako-gpt-6.2-sol");
        assert_eq!(rows[2]["display_name"], "[Tako] GPT-6.2 Sol");
        assert_eq!(rows[3]["slug"], "tako-deepseek-v4.1-flash");
        assert_eq!(rows[3]["display_name"], "[Tako] DeepSeek V4.1 Flash");
        for row in rows {
            assert_eq!(row["prefer_websockets"], false);
        }
        // official rows keep upstream v2; proxy-routed tako rows pin v1
        assert_eq!(rows[0]["multi_agent_version"], "v2");
        assert_eq!(rows[1]["multi_agent_version"], "v2");
        assert_eq!(rows[2]["multi_agent_version"], "v1");
        assert_eq!(rows[3]["multi_agent_version"], "v1");
    }

    #[test]
    fn migrate_codex_fusion_active_model_rewrites_tako_only_slug() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        let config_path = paths.codex_dir.join("config.toml");
        fs::write(
            &config_path,
            "model = \"deepseek-v4.1-flash\"\nmodel_provider = \"openai\"\nopenai_base_url = \"http://127.0.0.1:18419/codex/v1\"\nmodel_catalog_json = \"/tmp/cat.json\"\n",
        )
        .unwrap();

        let merged = json!({"models":[
            {"slug":"gpt-6.2-sol"},
            {"slug":"tako-deepseek-v4.1-flash"}
        ]});
        migrate_codex_fusion_active_model(&paths, &merged);

        let updated = fs::read_to_string(&config_path).unwrap();
        assert!(updated.contains("model = \"tako-deepseek-v4.1-flash\""));
    }

    #[test]
    fn strip_tako_model_prefix_for_request_handles_zstd_and_gzip() {
        use std::io::Write;

        // Helper: build a valid RFC 8878 single-raw-block zstd frame (len <= 255).
        let wrap_zstd_raw = |payload: &[u8]| -> Vec<u8> {
            assert!(payload.len() <= 255);
            let mut frame = vec![0x28, 0xB5, 0x2F, 0xFD, 0x20, payload.len() as u8];
            let block_hdr = ((payload.len() as u32) << 3) | 1; // Last_Block=1, Raw_Block=0
            frame.extend_from_slice(&block_hdr.to_le_bytes()[..3]);
            frame.extend_from_slice(payload);
            frame
        };

        // 1. zstd-compressed Tako model -> decompressed & prefix stripped
        let zstd_tako = wrap_zstd_raw(br#"{"model":"tako-deepseek-v4.1-flash","input":"hi"}"#);
        let mut zstd_headers = hyper::HeaderMap::new();
        zstd_headers.insert(
            hyper::header::CONTENT_ENCODING,
            hyper::header::HeaderValue::from_static("zstd"),
        );
        let rewritten = strip_tako_model_prefix_for_request(&zstd_headers, &zstd_tako)
            .expect("zstd tako request must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(parsed["model"], "deepseek-v4.1-flash");

        // 2. zstd-compressed Official model -> returns None (stays on official route)
        let zstd_official = wrap_zstd_raw(br#"{"model":"gpt-6.2-sol","input":"hi"}"#);
        assert!(strip_tako_model_prefix_for_request(&zstd_headers, &zstd_official).is_none());

        // 3. gzip-compressed Tako model -> decompressed & prefix stripped
        let mut gz_encoder =
            flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz_encoder
            .write_all(br#"{"model":"tako-claude-opus-5-5","input":"hi"}"#)
            .unwrap();
        let gz_tako = gz_encoder.finish().unwrap();
        let mut gz_headers = hyper::HeaderMap::new();
        gz_headers.insert(
            hyper::header::CONTENT_ENCODING,
            hyper::header::HeaderValue::from_static("gzip"),
        );
        let rewritten_gz = strip_tako_model_prefix_for_request(&gz_headers, &gz_tako)
            .expect("gzip tako request must rewrite");
        let parsed_gz: Value = serde_json::from_slice(&rewritten_gz).unwrap();
        assert_eq!(parsed_gz["model"], "claude-opus-5-5");
    }

    #[test]
    fn fusion_preserves_existing_official_rows_when_live_fetch_fails() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        // Existing merged catalog already has official + Tako rows; models_cache.json is empty.
        let catalog_path = crate::adapters::codex::CodexAdapter::fusion_catalog_path(&paths);
        fs::write(
            &catalog_path,
            r#"{"models":[
                {"slug":"gpt-6.2-sol","display_name":"GPT-6.2-Sol"},
                {"slug":"tako-deepseek-v4.1-flash","display_name":"[Tako] DeepSeek V4.1 Flash"}
            ]}"#,
        )
        .unwrap();
        fs::write(paths.codex_dir.join("models_cache.json"), r#"{"models":[]}"#).unwrap();

        let tako_catalog = json!({"models":[
            {"slug":"deepseek-v4.1-flash","display_name":"DeepSeek V4.1 Flash"}
        ]});
        let merged =
            build_fusion_merged_catalog_with_official(&paths, None, Some(&tako_catalog));
        let rows = merged["models"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["slug"], "gpt-6.2-sol");
        assert_eq!(rows[1]["slug"], "tako-deepseek-v4.1-flash");
        assert_eq!(rows[1]["display_name"], "[Tako] DeepSeek V4.1 Flash");
    }

    #[tokio::test]
    async fn claude_code_route_swaps_placeholder_auth_and_normalizes_1m_model() {
        let captured = Arc::new(std::sync::Mutex::new(
            None::<(String, Option<String>, Option<String>, Value)>,
        ));
        let captured_srv = captured.clone();

        let backend_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend_addr = backend_listener.local_addr().unwrap();
        let backend_task = tokio::spawn(async move {
            let Ok((stream, _)) = backend_listener.accept().await else {
                return;
            };
            let io = TokioIo::new(stream);
            let svc = service_fn(move |req: Request<Incoming>| {
                let captured_srv = captured_srv.clone();
                async move {
                    let path = req.uri().path().to_string();
                    let auth = req
                        .headers()
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    let x_api_key = req
                        .headers()
                        .get("x-api-key")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    let body_bytes = req.into_body().collect().await.unwrap().to_bytes();
                    let body_json: Value = serde_json::from_slice(&body_bytes).unwrap();
                    *captured_srv.lock().unwrap() = Some((path, auth, x_api_key, body_json));
                    Ok::<_, Infallible>(
                        Response::builder()
                            .status(StatusCode::OK)
                            .header("content-type", "application/json")
                            .body(full_body(r#"{"id":"msg_ok","type":"message"}"#))
                            .unwrap(),
                    )
                }
            });
            let _ = http1::Builder::new().serve_connection(io, svc).await;
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut st = read_switch_state(&paths);
        st.base_url = format!("http://{backend_addr}");
        crate::config::save_switch_state(&paths, &st).unwrap();
        crate::config::save_switch_auth(&paths, Some("cr_real_tako_key_999"), None, Some("api_key"))
            .unwrap();

        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let proxy_task = tokio::spawn(async move {
            let _ = serve_proxy_on_listener(proxy_listener, paths).await;
        });

        let client = Client::builder().no_proxy().build().unwrap();
        let resp = client
            .post(format!("http://{proxy_addr}/claude-code/v1/messages"))
            .header("x-api-key", CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN)
            .header("anthropic-version", "2023-06-01")
            .header("content-type", "application/json")
            .body(r#"{"model":"claude-sonnet-4-5[1m]","max_tokens":16,"messages":[]}"#)
            .send()
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        let resp_json: Value = resp.json().await.unwrap();
        assert_eq!(resp_json["id"], "msg_ok");

        let (upstream_path, upstream_auth, upstream_x_key, upstream_body) =
            captured.lock().unwrap().clone().expect("upstream request captured");
        assert_eq!(upstream_path, "/v1/messages");
        assert_eq!(upstream_auth.as_deref(), Some("Bearer cr_real_tako_key_999"));
        assert!(upstream_x_key.is_none(), "placeholder x-api-key must be stripped");
        assert_eq!(upstream_body["model"], "claude-sonnet-4-5");

        proxy_task.abort();
        backend_task.abort();
    }

    #[tokio::test]
    async fn antigravity_quota_error_is_rewritten_to_google_shape_end_to_end() {
        // Mock upstream that mimics real Tako (new-api) behavior: 429 with an
        // OpenAI-shaped error body for both unary and SSE error frames.
        let backend_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend_addr = backend_listener.local_addr().unwrap();
        let backend_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = backend_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| async move {
                        let path = req.uri().path().to_string();
                        let resp = if path.contains("streamGenerateContent") {
                            // Mid-stream failure shape: HTTP 200 SSE whose terminal
                            // frame carries the OpenAI-format error object.
                            let sse = concat!(
                                "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"working\"}]}}]}\n\n",
                                "data: {\"error\":{\"message\":\"user quota is not enough, user quota: 0, need quota: 500000 (request id: mid123)\",\"type\":\"insufficient_quota\"}}\n\n"
                            );
                            Response::builder()
                                .status(StatusCode::OK)
                                .header("content-type", "text/event-stream")
                                .body(full_body(sse))
                                .unwrap()
                        } else {
                            Response::builder()
                                .status(StatusCode::TOO_MANY_REQUESTS)
                                .header("content-type", "application/json; charset=utf-8")
                                .body(full_body(r#"{"error":{"code":"","message":"user quota is not enough, user quota: 0, need quota: 500000 (request id: abc123)","type":"new_api_error"}}"#))
                                .unwrap()
                        };
                        Ok::<_, Infallible>(resp)
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut st = read_switch_state(&paths);
        st.base_url = format!("http://{backend_addr}");
        crate::config::save_switch_state(&paths, &st).unwrap();
        crate::config::save_switch_auth(&paths, Some("cr_real_tako_key_999"), None, Some("api_key"))
            .unwrap();

        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let proxy_task = tokio::spawn(async move {
            let _ = serve_proxy_on_listener(proxy_listener, paths).await;
        });

        let client = Client::builder().no_proxy().build().unwrap();

        // 1. Non-streaming 429 business error: body must surface the real Tako
        //    message in canonical Google shape so the IDE can render it.
        let resp = client
            .post(format!(
                "http://{proxy_addr}/v1beta/models/gemini-3.1-flash-lite-preview:generateContent"
            ))
            .header("content-type", "application/json")
            .body(r#"{"contents":[{"parts":[{"text":"hi"}]}]}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .contains("application/json"));
        let err_json: Value = resp.json().await.unwrap();
        assert_eq!(err_json["error"]["code"].as_u64(), Some(429));
        assert_eq!(err_json["error"]["status"].as_str(), Some("RESOURCE_EXHAUSTED"));
        assert_eq!(
            err_json["error"]["message"].as_str(),
            Some("user quota is not enough, user quota: 0, need quota: 500000 (request id: abc123)")
        );

        // 2. Mid-stream SSE error frame: rewritten into canonical Google shape
        //    while content frames pass through.
        let resp = client
            .post(format!(
                "http://{proxy_addr}/v1beta/models/gemini-3.1-flash-lite-preview:streamGenerateContent?alt=sse"
            ))
            .header("content-type", "application/json")
            .body(r#"{"contents":[{"parts":[{"text":"hi"}]}]}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let sse_text = resp.text().await.unwrap();
        assert!(sse_text.contains("\"candidates\""), "content frame survives: {sse_text}");
        assert!(
            sse_text.contains("\"status\":\"RESOURCE_EXHAUSTED\""),
            "error frame rewritten: {sse_text}"
        );
        assert!(sse_text.contains("user quota is not enough"));
        assert!(sse_text.contains("\"code\":429"), "429 inferred for quota type: {sse_text}");

        proxy_task.abort();
        backend_task.abort();
    }

    #[test]
    fn parse_and_attach_aihot_leaderboard_matches_dots_and_effort_suffixes() {
        let payload = json!({
            "data": {
                "board": "overall",
                "entries": [
                    {"rank": 1, "score": 78.3, "slug": "claude-fable-5-2", "name": "Claude Fable 5.2", "url": "https://aihot.news/leaderboard/claude-fable-5-2"},
                    {"rank": 2, "score": 77.3, "slug": "gemini-4-neon", "name": "Gemini 4 Neon"},
                    {"rank": 3, "score": 76.6, "slug": "gemini-4-carbon", "name": "Gemini 4 Carbon"},
                    {"rank": 8, "score": 72.8, "slug": "gpt-6-2-sol", "name": "GPT-6.2 Sol"}
                ]
            }
        });
        let index = parse_aihot_leaderboard(&payload);
        assert_eq!(lookup_aihot_rank("gemini-4-neon", &index).map(|r| r.rank), Some(2));
        assert_eq!(lookup_aihot_rank("gemini-4-neon-high", &index).map(|r| r.rank), Some(2));
        assert_eq!(lookup_aihot_rank("gemini-4-carbon", &index).map(|r| r.rank), Some(3));
        assert_eq!(lookup_aihot_rank("gpt-6.2-sol", &index).map(|r| r.rank), Some(8));
        assert_eq!(
            lookup_aihot_rank("claude-fable-5-2", &index).and_then(|r| r.score),
            Some(78.3)
        );
    }

    #[test]
    fn server_context_window_overrides_local_fallbacks_across_codex_claude_and_antigravity() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {
                    "model_name": "gpt-6.2-sol",
                    "context_window": 400_000,
                    "tags": "Vision,1M",
                    "description": "GPT-6.2 Sol。上下文 1M。"
                },
                {
                    "model_name": "swe-2-1",
                    "context_window": 1_000_000,
                    "tags": "262K,Vision"
                },
                {
                    "model_name": "gemini-4-neon",
                    "context_window": 400_000,
                    "reasoning_levels": ["low", "high"],
                    "tags": "Reasoning,Vision"
                },
                {
                    "model_name": "grok-imagine-image-quality",
                    "tags": "Vision,生图,8K",
                    "supported_endpoint_types": ["image-generation"]
                }
            ]
        }));

        // Media-only model with 8K resolution tag must not produce an 8000-token context window.
        assert_eq!(
            pricing
                .prices
                .get("grok-imagine-image-quality")
                .and_then(|p| p.context_window),
            None
        );

        // Codex catalog honors server 400K (including rewriting curated 1M prefix) & server 1M upgrade.
        let codex_upstream = json!({
            "data": [
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "swe-2-1", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });
        let codex_catalog = build_codex_models_catalog(&codex_upstream, &pricing, None);
        let codex_models = codex_catalog["models"].as_array().unwrap();
        let codex_sol = codex_models
            .iter()
            .find(|m| m["slug"].as_str() == Some("gpt-6.2-sol"))
            .unwrap();
        assert_eq!(codex_sol["context_window"].as_u64(), Some(400_000));
        assert!(
            codex_sol["description"]
                .as_str()
                .unwrap()
                .starts_with("400K · "),
            "expected description prefix rewritten to 400K, got: {:?}",
            codex_sol["description"]
        );
        let codex_swe = codex_models
            .iter()
            .find(|m| m["slug"].as_str() == Some("swe-2-1"))
            .unwrap();
        assert_eq!(codex_swe["context_window"].as_u64(), Some(1_000_000));

        // Claude catalog honors server 400K & 1M upgrade, stamps source in cache, and strips on wire.
        let claude_upstream = json!({
            "data": [
                {"id": "gpt-6.2-sol", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "swe-2-1", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]}
            ]
        });
        let claude_catalog = build_claude_models_catalog(&claude_upstream, &pricing);
        let claude_data = claude_catalog["data"].as_array().unwrap();
        let claude_sol = claude_data
            .iter()
            .find(|m| m["id"].as_str() == Some("gpt-6.2-sol"))
            .unwrap();
        assert_eq!(claude_sol["max_input_tokens"].as_u64(), Some(400_000));
        assert_eq!(claude_sol["context_window_source"].as_str(), Some("server"));

        let wire_encoded = encode_claude_models_response_wire_ids(claude_catalog.clone());
        assert!(wire_encoded["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m.get("context_window_source").is_none()));

        // load_claude_model_context_windows trusts server-authored cache: caps gpt-6.2-sol at 400K
        // and lifts swe-2-1 (no longer capped even though it is in KNOWN_NON_1M_TAKO_CLAUDE_MODELS).
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.switch_dir()).unwrap();
        fs::write(
            claude_catalog_cache_path(&paths),
            serde_json::to_vec(&claude_catalog).unwrap(),
        )
        .unwrap();
        let windows: HashMap<String, u64> =
            load_claude_model_context_windows(&paths, &ClientModelFilter::default_claude())
                .into_iter()
                .collect();
        assert_eq!(
            windows.get(&encode_claude_wire_model_id("gpt-6.2-sol")),
            Some(&400_000)
        );
        assert!(
            !windows.contains_key(&encode_claude_wire_model_id("swe-2-1")),
            "server 1M upgrade must prevent local KNOWN_NON_1M fallback from re-capping swe-2-1"
        );

        // Antigravity expansion preserves upstream inputTokenLimit and falls back to server pricing context_window.
        let agy_upstream = json!({
            "models": [
                {"name": "models/gemini-4-neon", "displayName": "gemini-4-neon"},
                {"name": "models/gemini-4-hydrogen", "displayName": "gemini-4-hydrogen", "inputTokenLimit": 400_000}
            ]
        });
        let (expanded, _) = expand_models_catalog_with_filter(agy_upstream, &pricing, None);
        let agy_models = expanded["models"].as_array().unwrap();
        let neon_high = agy_models
            .iter()
            .find(|m| m["name"].as_str() == Some("models/gemini-4-neon-high"))
            .unwrap();
        assert_eq!(neon_high["inputTokenLimit"].as_u64(), Some(400_000));
        let hydrogen = agy_models
            .iter()
            .find(|m| m["name"].as_str() == Some("models/gemini-4-hydrogen"))
            .unwrap();
        assert_eq!(hydrogen["inputTokenLimit"].as_u64(), Some(400_000));
    }

    #[test]
    fn ui_model_options_honor_server_context_window_and_description_prefix() {
        let pricing_body = json!({
            "data": [
                {
                    "model_name": "gpt-6.2-sol",
                    "context_window": 400_000,
                    "tags": "Vision,1M",
                    "supported_endpoint_types": ["openai", "openai-response", "anthropic"]
                },
                {
                    "model_name": "gemini-4-neon",
                    "context_window": 400_000,
                    "tags": "Reasoning,Vision",
                    "supported_endpoint_types": ["gemini", "openai"]
                },
                {
                    "model_name": "gemini-3.8-flash",
                    "context_window": 400_000,
                    "tags": "Reasoning,Vision,1M",
                    "supported_endpoint_types": ["gemini", "openai"]
                }
            ]
        });
        let pricing = parse_pricing_metadata(&pricing_body);
        let perf: HashMap<String, ModelPerfInfo> = HashMap::new();

        // 1. Server pricing 400K rewrites curated "1M · ..." prefix across all 5 UI option builders.
        let codex_up = json!({
            "data": [
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });
        let codex_ui = build_codex_model_options(&codex_up, &pricing, &perf, &ClientModelFilter::default_codex());
        let codex_sol = codex_ui.models.iter().find(|m| m.id == "gpt-6.2-sol").unwrap();
        assert_eq!(codex_sol.context_window, Some(400_000));
        assert!(codex_sol.description.starts_with("400K · "), "codex desc: {}", codex_sol.description);

        let claude_up = json!({
            "data": [
                {"id": "gpt-6.2-sol", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]}
            ]
        });
        let claude_ui = build_claude_model_options(&claude_up, &pricing, &perf, &ClientModelFilter::default_claude());
        let claude_sol = claude_ui.models.iter().find(|m| m.id == "gpt-6.2-sol").unwrap();
        assert_eq!(claude_sol.context_window, Some(400_000));
        assert!(claude_sol.description.starts_with("400K · "), "claude desc: {}", claude_sol.description);

        let wb_ui = build_workbuddy_model_options(&codex_up, &pricing, &perf, &ClientModelFilter::default_workbuddy());
        let wb_sol = wb_ui.models.iter().find(|m| m.id == "gpt-6.2-sol").unwrap();
        assert_eq!(wb_sol.context_window, Some(400_000));
        assert!(wb_sol.description.starts_with("400K · "), "workbuddy desc: {}", wb_sol.description);

        let agy_up = json!({
            "models": [
                {"name": "models/gemini-3.8-flash", "displayName": "gemini-3.8-flash"},
                {"name": "models/gemini-4-neon", "displayName": "gemini-4-neon"}
            ]
        });
        let agy_ui = build_antigravity_model_options(&agy_up, &pricing, &perf, &ClientModelFilter::default_antigravity());
        let agy_flash = agy_ui.models.iter().find(|m| m.id == "gemini-3.8-flash").unwrap();
        assert_eq!(agy_flash.context_window, Some(400_000));
        assert!(agy_flash.description.starts_with("400K · "), "agy desc: {}", agy_flash.description);
        let agy_neon = agy_ui.models.iter().find(|m| m.id == "gemini-4-neon").unwrap();
        assert_eq!(agy_neon.context_window, Some(400_000));

        let plaza_ui = build_plaza_model_options(&pricing_body, &perf);
        let plaza_sol = plaza_ui.models.iter().find(|m| m.id == "gpt-6.2-sol").unwrap();
        assert_eq!(plaza_sol.context_window, Some(400_000));
        assert!(plaza_sol.description.starts_with("400K · "), "plaza desc: {}", plaza_sol.description);

        // 2. When pricing has no server context_window (only local fallback), upstream catalog limits still win.
        let fallback_only_pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "gpt-6.2-sol", "tags": "Vision"},
                {"model_name": "gemini-4-neon", "tags": "Reasoning,Vision"}
            ]
        }));
        assert!(!fallback_only_pricing.prices["gpt-6.2-sol"].context_window_from_server);
        assert!(!fallback_only_pricing.prices["gemini-4-neon"].context_window_from_server);

        let agy_up_with_limit = json!({
            "models": [
                {"name": "models/gemini-4-neon", "displayName": "gemini-4-neon", "inputTokenLimit": 400_000}
            ]
        });
        let agy_ui2 = build_antigravity_model_options(
            &agy_up_with_limit,
            &fallback_only_pricing,
            &perf,
            &ClientModelFilter::default_antigravity(),
        );
        let agy_neon2 = agy_ui2.models.iter().find(|m| m.id == "gemini-4-neon").unwrap();
        assert_eq!(agy_neon2.context_window, Some(400_000));

        let claude_up_with_limit = json!({
            "data": [
                {
                    "id": "gpt-6.2-sol",
                    "owned_by": "openai",
                    "max_input_tokens": 400_000,
                    "supported_endpoint_types": ["openai", "anthropic"]
                }
            ]
        });
        let claude_ui2 = build_claude_model_options(
            &claude_up_with_limit,
            &fallback_only_pricing,
            &perf,
            &ClientModelFilter::default_claude(),
        );
        let claude_sol2 = claude_ui2.models.iter().find(|m| m.id == "gpt-6.2-sol").unwrap();
        assert_eq!(claude_sol2.context_window, Some(400_000));
        assert!(claude_sol2.description.starts_with("400K · "), "claude upstream desc: {}", claude_sol2.description);

        let codex_up_with_limit = json!({
            "data": [
                {
                    "id": "gpt-6.2-sol",
                    "context_window": 400_000,
                    "supported_endpoint_types": ["openai", "openai-response"]
                }
            ]
        });
        let codex_ui2 = build_codex_model_options(
            &codex_up_with_limit,
            &fallback_only_pricing,
            &perf,
            &ClientModelFilter::default_codex(),
        );
        let codex_sol2 = codex_ui2.models.iter().find(|m| m.id == "gpt-6.2-sol").unwrap();
        assert_eq!(codex_sol2.context_window, Some(400_000));
        assert!(codex_sol2.description.starts_with("400K · "), "codex upstream desc: {}", codex_sol2.description);
    }

    #[test]
    fn unified_catalog_v2_parses_open_capabilities_media_spec_exact_modalities_and_presets() {
        let unified_body = json!({
            "success": true,
            "schema_version": 2,
            "etag": "W/\"cat-v2-test\"",
            "capabilities": [
                { "id": "chat", "label_zh": "对话", "order": 10 },
                { "id": "video", "label_zh": "视频", "order": 30 },
                { "id": "3d", "label_zh": "3D 资产", "order": 80 }
            ],
            "capability_tags": [
                { "id": "video.first_last_frame", "capability": "video", "label_zh": "首尾帧" },
                { "id": "video.audio_sync", "capability": "video", "label_zh": "音画同步" }
            ],
            "client_presets": {
                "desktop": {
                    "codex": {
                        "recommended_models": ["gpt-6.3-astra", "swe-2-1"],
                        "featured_models": ["gpt-6.3-astra"],
                        "excluded_families": ["gemini"]
                    },
                    "antigravity": {
                        "extra_allowed_models": ["gemini-3.1-flash-image"]
                    }
                },
                "cli": {
                    "claude_cli": { "default_model": "claude-opus-5-5" }
                }
            },
            "models": [
                {
                    "id": "gpt-6.3-astra",
                    "capability": "chat",
                    "capability_tags": ["reasoning", "code"],
                    "input_modalities": ["text", "image"],
                    "output_modalities": ["text"],
                    "context_window": 1_000_000,
                    "effective_context_window": 450_000,
                    "max_output_tokens": 128_000,
                    "reasoning_levels": ["low", "medium", "high", "xhigh"],
                    "default_reasoning_level": "xhigh",
                    "client_overrides": {
                        "codex": { "effective_window_percent": 90 }
                    },
                    "endpoints": ["openai", "openai-response", "anthropic"],
                    "quota_type": 0,
                    "model_ratio": 1.2,
                    "completion_ratio": 4.0
                },
                {
                    "id": "swe-2-1",
                    "capability": "chat",
                    "capability_tags": ["code"],
                    "input_modalities": ["text"],
                    "output_modalities": ["text"],
                    "context_window": 262_000,
                    "effective_context_window": 262_000,
                    "endpoints": ["openai", "openai-response", "anthropic"],
                    "quota_type": 0,
                    "model_ratio": 0.5,
                    "completion_ratio": 2.0
                },
                {
                    "id": "happywan-pro",
                    "capability": "video",
                    "capability_tags": ["video.first_last_frame", "video.audio_sync"],
                    "media_spec": {
                        "video": {
                            "modes": ["text_to_video", "image_to_video", "first_last_frame"],
                            "resolutions": ["720p", "1080p"],
                            "durations": { "values": [5, 10, 15, 30, 45], "supports_auto_duration": true }
                        }
                    },
                    "endpoints": ["openai-video", "openai-response"],
                    "quota_type": 1,
                    "model_price": 0.5
                },
                {
                    "id": "mesh-forge-1",
                    "capability": "3d",
                    "capability_tags": ["3d.pbr"],
                    "endpoints": ["3d-generation"],
                    "quota_type": 1,
                    "model_price": 1.0
                }
            ]
        });

        let pricing = parse_pricing_metadata(&unified_body);
        assert_eq!(pricing.schema_version, 2);
        assert_eq!(pricing.capability_defs.len(), 3);
        assert_eq!(pricing.capability_tag_defs.len(), 2);

        let v1_synth = synthesize_v1_models_from_unified_catalog(&unified_body);
        let codex_cat = build_codex_models_catalog(&v1_synth, &pricing, None);
        let codex_models = codex_cat["models"].as_array().unwrap();
        let codex_slugs: Vec<&str> = codex_models
            .iter()
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        // Video (even with openai-response endpoint!) and future 3d capabilities are strictly isolated out of Codex!
        assert!(codex_slugs.contains(&"gpt-6.3-astra"));
        assert!(codex_slugs.contains(&"swe-2-1"));
        assert!(!codex_slugs.contains(&"happywan-pro"));
        assert!(!codex_slugs.contains(&"mesh-forge-1"));

        let astra = codex_models.iter().find(|m| m["slug"] == "gpt-6.3-astra").unwrap();
        assert_eq!(astra["context_window"], json!(450_000));
        assert_eq!(astra["effective_context_window_percent"], json!(90));
        assert_eq!(astra["default_reasoning_level"], json!("xhigh"));
        assert_eq!(astra["input_modalities"], json!(["text", "image"]));

        let swe = codex_models.iter().find(|m| m["slug"] == "swe-2-1").unwrap();
        // Pure-text model gets exact ["text"] modalities rather than hardcoded ["text", "image"]!
        assert_eq!(swe["input_modalities"], json!(["text"]));
        assert_eq!(swe["effective_context_window_percent"], json!(95));

        let perf = HashMap::new();
        let plaza = build_plaza_model_options(&unified_body, &perf);
        assert_eq!(plaza.capability_registry.len(), 3);
        let hw = plaza.models.iter().find(|m| m.id == "happywan-pro").unwrap();
        assert_eq!(hw.primary_capability.as_deref(), Some("video"));
        assert!(hw.media_spec.is_some());
    }

    #[test]
    fn simple_mode_roster_filters_noise_and_follows_recommended_or_family_fallback() {
        let chat_endpoints = json!(["openai", "openai-response", "anthropic", "gemini"]);
        let mut models = Vec::new();
        let mut push = |id: &str, capability: &str, endpoints: Value| {
            models.push(json!({
                "id": id,
                "capability": capability,
                "endpoints": endpoints,
                "context_window": 1_000_000,
                "quota_type": 0,
                "model_ratio": 1.0,
                "completion_ratio": 3.0
            }));
        };
        for id in [
            "gpt-6.3-astra",
            "gpt-6.2-astra",
            "gpt-6.2-sol",
            "gpt-6.1-sol",
            "gpt-6.1-terra",
            "gpt-6-sol",
            "gpt-6-astra",
            "gpt-6-luna",
            "gpt-5.6",
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
            "claude-fable-5-2",
            "claude-opus-4-8",
            "claude-haiku-4-5",
            "claude-haiku-4-5-20251001",
            "gemini-4-neon",
            "gemini-4-carbon",
            "gemini-4-hydrogen",
            "gemini-3.8-flash",
            "deepseek-v4.1-flash",
            "deepseek-v4.1-flash-1214",
            "deepseek-v4-flash",
            "glm-5.4",
            "minimax-m4",
            "kimi-k3.1-pro",
            "swe-2-1",
        ] {
            push(id, "chat", chat_endpoints.clone());
        }
        for (id, capability) in [
            ("gpt-4o-mini-tts", "tts"),
            ("whisper-1", "asr"),
            ("gpt-image-2.6-sunburst", "image"),
            ("lyria-3.5", "music"),
            ("grok-imagine-video-1.5", "video"),
        ] {
            push(
                id,
                capability,
                json!(["speech-tts", "image-generation", "openai-video"]),
            );
        }

        // Part A: Without server client_presets, deterministic fallback includes
        // latest flagship tiers + Gemini Flash + DeepSeek latest Flash, and filters noise.
        let body_no_presets = json!({ "schema_version": 2, "models": models });
        let pricing_no_presets = parse_pricing_metadata(&body_no_presets);

        let claude = simple_mode_roster_for_app(AppId::Claude, &pricing_no_presets);
        assert_eq!(
            claude,
            vec![
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-haiku-5-5",
                "gpt-6.3-astra",
                "gpt-6.2-sol",
                "gpt-6.1-terra",
                "gpt-6-luna",
                "gemini-4-neon",
                "gemini-4-carbon",
                "gemini-4-hydrogen",
                "gemini-3.8-flash",
                "deepseek-v4.1-flash",
            ]
        );

        let codex = simple_mode_roster_for_app(AppId::Codex, &pricing_no_presets);
        assert_eq!(
            &codex[..4],
            ["gpt-6.3-astra", "gpt-6.2-sol", "gpt-6.1-terra", "gpt-6-luna"]
        );
        assert!(codex.contains(&"claude-opus-5-5".to_string()));
        assert!(codex.contains(&"gemini-4-neon".to_string()));
        assert!(codex.contains(&"deepseek-v4.1-flash".to_string()));
        assert!(!codex.iter().any(|id| id.contains("tts")
            || id.contains("image")
            || id.contains("video")
            || id.contains("music")
            || id.contains("whisper")));
        assert!(!codex.iter().any(|id| id == "gpt-6.2-astra"));
        assert!(!codex.iter().any(|id| id == "claude-fable-5-2"));

        let workbuddy = simple_mode_roster_for_app(AppId::WorkBuddy, &pricing_no_presets);
        assert_eq!(
            &workbuddy[..4],
            [
                "gemini-4-neon",
                "gemini-4-carbon",
                "gemini-4-hydrogen",
                "gemini-3.8-flash"
            ]
        );
        assert!(workbuddy.contains(&"gpt-6.3-astra".to_string()));
        assert!(workbuddy.contains(&"deepseek-v4.1-flash".to_string()));

        let agy_fallback = simple_mode_roster_for_app(AppId::Antigravity, &pricing_no_presets);
        assert!(agy_fallback.contains(&"gemini-4-neon".to_string()));
        assert!(agy_fallback.contains(&"gemini-3.8-flash".to_string()));
        assert!(agy_fallback.contains(&"claude-opus-5-5".to_string()));
        assert!(!agy_fallback.iter().any(|id| id.starts_with("gpt-")));

        // Part B: With server client_presets.desktop.<app>.recommended_models,
        // Simple Mode follows server recommendations directly (filtering non-chat noise,
        // preserving family order, and folding older Codex GPT series).
        let body_with_presets = json!({
            "schema_version": 2,
            "models": models,
            "client_presets": {
                "desktop": {
                    "antigravity": {
                        "featured_models": ["gemini-4-neon"],
                        "recommended_models": [
                            "gemini-4-neon",
                            "gemini-4-hydrogen",
                            "gemini-4-carbon",
                            "gemini-3.8-flash",
                            "claude-opus-5-5",
                            "claude-sonnet-5-5",
                            "gpt-4o-mini-tts"
                        ]
                    },
                    "claude": {
                        "featured_models": ["claude-opus-5-5"],
                        "recommended_models": [
                            "claude-opus-5-5",
                            "claude-sonnet-5-5",
                            "claude-fable-5-2",
                            "gpt-6.3-astra",
                            "gemini-4-neon",
                            "gpt-6.2-sol",
                            "swe-2-1",
                            "deepseek-v4.1-flash",
                            "glm-5.4",
                            "minimax-m4",
                            "kimi-k3.1-pro",
                            "whisper-1"
                        ]
                    },
                    "codex": {
                        "recommended_models": [
                            "gpt-6.3-astra",
                            "gpt-6.2-sol",
                            "gpt-6.2-astra",
                            "claude-opus-5-5",
                            "gemini-4-neon",
                            "swe-2-1",
                            "deepseek-v4.1-flash",
                            "glm-5.4",
                            "minimax-m4",
                            "lyria-3.5"
                        ]
                    },
                    "workbuddy": {
                        "recommended_models": [
                            "gemini-4-neon",
                            "claude-opus-5-5",
                            "gpt-6.3-astra",
                            "glm-5.4",
                            "minimax-m4",
                            "deepseek-v4.1-flash",
                            "swe-2-1",
                            "grok-imagine-video-1.5"
                        ]
                    }
                }
            }
        });
        let pricing_with_presets = parse_pricing_metadata(&body_with_presets);

        assert_eq!(
            simple_mode_roster_for_app(AppId::Antigravity, &pricing_with_presets),
            vec![
                "gemini-4-neon",
                "gemini-4-hydrogen",
                "gemini-4-carbon",
                "gemini-3.8-flash",
                "claude-opus-5-5",
                "claude-sonnet-5-5",
            ]
        );
        assert_eq!(
            simple_mode_roster_for_app(AppId::Claude, &pricing_with_presets),
            vec![
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-fable-5-2",
                "claude-haiku-5-5",
                "gpt-6.3-astra",
                "gpt-6.2-sol",
                "gemini-4-neon",
                "swe-2-1",
                "deepseek-v4.1-flash",
                "glm-5.4",
                "minimax-m4",
                "kimi-k3.1-pro",
            ]
        );
        assert_eq!(
            simple_mode_roster_for_app(AppId::Codex, &pricing_with_presets),
            vec![
                "gpt-6.3-astra",
                "gpt-6.2-sol",
                "claude-opus-5-5",
                "gemini-4-neon",
                "swe-2-1",
                "deepseek-v4.1-flash",
                "glm-5.4",
                "minimax-m4",
            ]
        );
        assert_eq!(
            simple_mode_roster_for_app(AppId::WorkBuddy, &pricing_with_presets),
            vec![
                "gemini-4-neon",
                "gpt-6.3-astra",
                "claude-opus-5-5",
                "glm-5.4",
                "minimax-m4",
                "deepseek-v4.1-flash",
                "swe-2-1",
            ]
        );
        assert!(simple_mode_roster_for_app(AppId::DshTako, &pricing_with_presets).is_empty());
    }

    #[test]
    fn codex_sort_and_custom_filters_rank_latest_gpt_first_and_preserve_enabled_order() {
        let mut ids = vec![
            "gpt-4o-mini",
            "gpt-5.6-sol",
            "gpt-6-luna",
            "gpt-6.1-terra",
            "gpt-6.2-sol",
            "gpt-6.3-astra",
            "gpt-6.4-sol",
            "gpt-7.0-astra",
        ];
        ids.sort_by_key(|id| codex_model_sort_key(id));
        assert_eq!(
            ids,
            vec![
                "gpt-7.0-astra",
                "gpt-6.4-sol",
                "gpt-6.3-astra",
                "gpt-6.2-sol",
                "gpt-6.1-terra",
                "gpt-6-luna",
                "gpt-5.6-sol",
                "gpt-4o-mini",
            ]
        );

        let pricing = PricingCache::default();
        let upstream = json!({
            "data": [
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "gpt-6.2-astra", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "gpt-6.3-astra", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "gpt-6.1-terra", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "gpt-6-luna", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "claude-opus-5-5", "supported_endpoint_types": ["anthropic", "openai"]},
                {"id": "gemini-4-neon", "supported_endpoint_types": ["gemini", "openai", "anthropic"]}
            ]
        });

        let codex_filter = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec![
                "gpt-6.3-astra".to_string(),
                "gpt-6.2-sol".to_string(),
                "claude-opus-5-5".to_string(),
                "gemini-4-neon".to_string(),
            ],
        };
        let full_codex = build_codex_models_catalog(&upstream, &pricing, None);
        let filtered_codex = filter_codex_models_catalog(&full_codex, &codex_filter);
        let listed_codex: Vec<&str> = filtered_codex["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["visibility"].as_str() != Some("hide"))
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        assert_eq!(
            listed_codex,
            vec!["gpt-6.3-astra", "gpt-6.2-sol", "claude-opus-5-5", "gemini-4-neon"]
        );
        // #84 folding stays intact: unselected older astra is kept hidden in the catalog.
        let hidden_codex: Vec<&str> = filtered_codex["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["visibility"].as_str() == Some("hide"))
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        assert!(hidden_codex.contains(&"gpt-6.2-astra"));

        let empty_perf = HashMap::new();
        let codex_ui = build_codex_model_options(&upstream, &pricing, &empty_perf, &codex_filter);
        let codex_visible: Vec<&str> = codex_ui
            .models
            .iter()
            .filter(|m| m.visible)
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(
            codex_visible,
            vec!["gpt-6.3-astra", "gpt-6.2-sol", "claude-opus-5-5", "gemini-4-neon"]
        );

        let claude_filter = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec![
                "claude-opus-5-5".to_string(),
                "gpt-6.3-astra".to_string(),
                "gemini-4-neon".to_string(),
            ],
        };
        let full_claude = build_claude_models_catalog(&upstream, &pricing);
        let filtered_claude = filter_claude_models_catalog(&full_claude, &claude_filter);
        let claude_ids: Vec<&str> = filtered_claude["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            claude_ids,
            vec!["claude-opus-5-5", "gpt-6.3-astra", "gemini-4-neon"]
        );
    }

    #[test]
    fn per_model_client_compatibility_unlocks_gemini_all_clients_and_blocks_unsupported_clients() {
        let mut unified_body = json!({
            "schema_version": 2,
            "etag": "sha256:compat-v1",
            "models": [
                {
                    "id": "gemini-4-hydrogen",
                    "capability": "chat",
                    "endpoints": ["openai", "openai-response", "anthropic", "gemini"],
                    "supported_clients": ["claude", "codex", "antigravity", "workbuddy", "claude_code", "codex_cli", "pi"],
                    "context_window": 1000000,
                    "quota_type": 0,
                    "model_ratio": 1.0,
                    "completion_ratio": 3.0
                },
                {
                    "id": "deepseek-v4.1-flash",
                    "capability": "chat",
                    "endpoints": ["openai", "openai-response", "anthropic", "gemini"],
                    "supported_clients": ["claude", "codex", "workbuddy", "claude_code", "codex_cli", "pi"],
                    "context_window": 1000000,
                    "quota_type": 0,
                    "model_ratio": 0.15,
                    "completion_ratio": 4.0
                },
                {
                    "id": "future-agy-only-1",
                    "capability": "chat",
                    "endpoints": ["openai", "openai-response", "anthropic", "gemini"],
                    "supported_clients": ["antigravity"],
                    "context_window": 200000,
                    "quota_type": 0,
                    "model_ratio": 1.5,
                    "completion_ratio": 4.0
                }
            ]
        });

        let pricing = parse_pricing_metadata(&unified_body);
        let perf = HashMap::new();
        let v1_synth = synthesize_v1_models_from_unified_catalog(&unified_body);
        let upstream = json!({"models": [
            {"name": "models/gemini-4-hydrogen"},
            {"name": "models/deepseek-v4.1-flash"},
            {"name": "models/future-agy-only-1"}
        ]});

        // 1. Gemini ("吉米") now appears in ALL 4 desktop clients (Claude, Codex, WorkBuddy, Antigravity).
        let claude_cat = build_claude_models_catalog(&v1_synth, &pricing);
        let claude_ids: Vec<&str> = claude_cat["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert!(claude_ids.contains(&"gemini-4-hydrogen"));
        assert!(claude_ids.contains(&"deepseek-v4.1-flash"));
        assert!(!claude_ids.contains(&"future-agy-only-1"));

        let codex_cat = build_codex_models_catalog(&v1_synth, &pricing, None);
        let codex_ids: Vec<&str> = codex_cat["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        assert!(codex_ids.contains(&"gemini-4-hydrogen"));
        assert!(codex_ids.contains(&"deepseek-v4.1-flash"));
        assert!(!codex_ids.contains(&"future-agy-only-1"));

        let wb_opts = build_workbuddy_model_options(
            &v1_synth,
            &pricing,
            &perf,
            &ClientModelFilter {
                mode: ModelFilterMode::All,
                enabled_ids: Vec::new(),
            },
        );
        assert!(wb_opts.models.iter().any(|m| m.id == "gemini-4-hydrogen"));
        assert!(wb_opts.models.iter().any(|m| m.id == "deepseek-v4.1-flash"));
        assert!(!wb_opts.models.iter().any(|m| m.id == "future-agy-only-1"));

        // 2. Antigravity includes gemini-4-hydrogen and future-agy-only-1, and excludes deepseek-v4.1-flash.
        let agy_opts = build_antigravity_model_options(
            &upstream,
            &pricing,
            &perf,
            &ClientModelFilter::default_antigravity(),
        );
        assert!(agy_opts.models.iter().any(|m| m.id == "gemini-4-hydrogen"));
        assert!(agy_opts.models.iter().any(|m| m.id == "future-agy-only-1"));
        assert!(!agy_opts.models.iter().any(|m| m.id == "deepseek-v4.1-flash"));

        // 3. When server expands future-agy-only-1's supported_clients to all clients, it immediately unlocks everywhere!
        unified_body["models"][2]["supported_clients"] =
            json!(["claude", "codex", "antigravity", "workbuddy"]);
        let pricing2 = parse_pricing_metadata(&unified_body);
        let v1_synth2 = synthesize_v1_models_from_unified_catalog(&unified_body);
        let claude_cat2 = build_claude_models_catalog(&v1_synth2, &pricing2);
        assert!(claude_cat2["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == "future-agy-only-1"));
        let codex_cat2 = build_codex_models_catalog(&v1_synth2, &pricing2, None);
        assert!(codex_cat2["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["slug"] == "future-agy-only-1"));
    }

    #[tokio::test]
    async fn unified_catalog_401_403_evicts_l1_l2_and_force_refresh_skips_etag_and_ttl_renewal() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Mutex as StdMutex;

        let mode = Arc::new(StdMutex::new("ok".to_string()));
        let seen_if_none_match = Arc::new(StdMutex::new(Vec::<Option<String>>::new()));
        let hits = Arc::new(AtomicUsize::new(0));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let mode_srv = Arc::clone(&mode);
        let inm_srv = Arc::clone(&seen_if_none_match);
        let hits_srv = Arc::clone(&hits);

        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let mode_c = Arc::clone(&mode_srv);
                let inm_c = Arc::clone(&inm_srv);
                let hits_c = Arc::clone(&hits_srv);
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let mode_c = Arc::clone(&mode_c);
                        let inm_c = Arc::clone(&inm_c);
                        let hits_c = Arc::clone(&hits_c);
                        async move {
                            hits_c.fetch_add(1, Ordering::SeqCst);
                            let inm = req
                                .headers()
                                .get("if-none-match")
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_string);
                            inm_c.lock().unwrap().push(inm);
                            let cur = mode_c.lock().unwrap().clone();
                            let resp = match cur.as_str() {
                                "ok" => {
                                    let body = json!({
                                        "schema_version": 2,
                                        "etag": "etag-v1",
                                        "models": [{
                                            "id": "gpt-6.2-sol",
                                            "capability": "chat",
                                            "quota_type": 0,
                                            "model_ratio": 1.0,
                                            "completion_ratio": 3.0
                                        }]
                                    });
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "application/json")
                                        .header("etag", "etag-v1")
                                        .body(full_body(serde_json::to_vec(&body).unwrap()))
                                        .unwrap()
                                }
                                "500" => Response::builder()
                                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                                    .body(full_body("boom"))
                                    .unwrap(),
                                "401" => Response::builder()
                                    .status(StatusCode::UNAUTHORIZED)
                                    .body(full_body("invalid api key"))
                                    .unwrap(),
                                "403" => Response::builder()
                                    .status(StatusCode::FORBIDDEN)
                                    .body(full_body("forbidden"))
                                    .unwrap(),
                                _ => Response::builder()
                                    .status(StatusCode::NOT_FOUND)
                                    .body(full_body("not found"))
                                    .unwrap(),
                            };
                            Ok::<_, Infallible>(resp)
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let base = format!("http://{addr}");
        let key_a = "cr_auth_evict_a_1111";
        let key_b = "cr_auth_evict_b_2222";
        let tag_a = credential_fingerprint(key_a);
        let tag_b = credential_fingerprint(key_b);

        // Deterministic SHA-256 fingerprint matches config::catalog_credential_tag & key_profile_id.
        assert_eq!(tag_a, crate::config::key_profile_id(key_a));
        assert_eq!(tag_a, catalog_credential_tag(key_a));
        assert_eq!(tag_a.len(), 12);

        let cache = SharedCatalogCache::new();

        // 1. Prime L1 + L2 for key_a and key_b.
        assert!(matches!(
            cache
                .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_a), false)
                .await,
            UnifiedCatalogOutcome::Hit(_)
        ));
        assert!(matches!(
            cache
                .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_b), false)
                .await,
            UnifiedCatalogOutcome::Hit(_)
        ));
        assert!(read_persisted_catalog_bucket(&paths, &base, &tag_a).is_some());
        assert!(read_persisted_catalog_bucket(&paths, &base, &tag_b).is_some());

        // 2. force_refresh on 500 must NOT send If-None-Match and must NOT return stale or renew TTL.
        *mode.lock().unwrap() = "500".to_string();
        let cold_cache = SharedCatalogCache::new();
        let forced = cold_cache
            .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_a), true)
            .await;
        assert!(matches!(forced, UnifiedCatalogOutcome::Unavailable));
        assert_eq!(seen_if_none_match.lock().unwrap().last().cloned(), Some(None));
        assert!(
            cold_cache.unified.read().await.is_empty(),
            "failed force_refresh must not populate or renew L1 cache"
        );

        // 3. Non-forced cold read on 500 serves disk fallback WITHOUT inserting a 5-min fresh L1 entry.
        let before_hits = hits.load(Ordering::SeqCst);
        let fallback1 = cold_cache
            .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_a), false)
            .await;
        assert!(matches!(fallback1, UnifiedCatalogOutcome::Hit(_)));
        assert!(cold_cache.unified.read().await.is_empty());
        let fallback2 = cold_cache
            .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_a), false)
            .await;
        assert!(matches!(fallback2, UnifiedCatalogOutcome::Hit(_)));
        assert_eq!(
            hits.load(Ordering::SeqCst),
            before_hits + 2,
            "disk fallback after error must not suppress subsequent upstream retries"
        );

        // 4. 401 evicts BOTH L1 and L2 for key_a, returns Unauthorized, and leaves key_b untouched.
        *mode.lock().unwrap() = "401".to_string();
        let unauth_a = cache
            .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_a), true)
            .await;
        assert!(matches!(unauth_a, UnifiedCatalogOutcome::Unauthorized(_)));
        let slot_a = format!("{base}|{tag_a}");
        let slot_b = format!("{base}|{tag_b}");
        assert!(!cache.unified.read().await.contains_key(&slot_a));
        assert!(read_persisted_catalog_bucket(&paths, &base, &tag_a).is_none());
        assert!(cache.unified.read().await.contains_key(&slot_b));
        assert!(read_persisted_catalog_bucket(&paths, &base, &tag_b).is_some());

        // 5. 403 evicts BOTH L1 and L2 for key_b and returns Unauthorized.
        *mode.lock().unwrap() = "403".to_string();
        let unauth_b = cache
            .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_b), true)
            .await;
        assert!(matches!(unauth_b, UnifiedCatalogOutcome::Unauthorized(_)));
        assert!(!cache.unified.read().await.contains_key(&slot_b));
        assert!(read_persisted_catalog_bucket(&paths, &base, &tag_b).is_none());

        server.abort();
    }

    #[tokio::test]
    async fn heartbeat_catalog_refresh_aborts_on_account_switch_or_logout_without_writing_back() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let hits = Arc::new(AtomicUsize::new(0));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let started_srv = Arc::clone(&started);
        let release_srv = Arc::clone(&release);
        let hits_srv = Arc::clone(&hits);

        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let started_c = Arc::clone(&started_srv);
                let release_c = Arc::clone(&release_srv);
                let hits_c = Arc::clone(&hits_srv);
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |_req: Request<Incoming>| {
                        let started_c = Arc::clone(&started_c);
                        let release_c = Arc::clone(&release_c);
                        let hits_c = Arc::clone(&hits_c);
                        async move {
                            hits_c.fetch_add(1, Ordering::SeqCst);
                            started_c.notify_one();
                            release_c.notified().await;
                            let body = json!({
                                "schema_version": 2,
                                "etag": "etag-v2",
                                "models": [{
                                    "id": "gpt-6.2-sol",
                                    "capability": "chat",
                                    "quota_type": 0,
                                    "model_ratio": 1.0,
                                    "completion_ratio": 3.0
                                }]
                            });
                            let resp = Response::builder()
                                .status(StatusCode::OK)
                                .header("content-type", "application/json")
                                .header("etag", "etag-v2")
                                .body(full_body(serde_json::to_vec(&body).unwrap()))
                                .unwrap();
                            Ok::<_, Infallible>(resp)
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let base = format!("http://{addr}");
        let mut st = read_switch_state(&paths);
        st.base_url = base.clone();
        crate::config::save_switch_state(&paths, &st).unwrap();

        let key_a = "cr_hb_race_a_1111";
        let key_b = "cr_hb_race_b_2222";
        let tag_a = credential_fingerprint(key_a);
        let slot_a = format!("{base}|{tag_a}");

        crate::config::save_switch_auth(&paths, Some(key_a), None, Some("manual_key")).unwrap();

        // Pre-flight mismatch: calling with inactive key_b aborts immediately without hitting server.
        let cache = Arc::new(SharedCatalogCache::new());
        assert!(
            !notify_heartbeat_catalog_etag_with_cache(&cache, &paths, &base, key_b, "etag-v2")
                .await
        );
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        // Mid-flight race: key_a starts fetching, then user switches to key_b before response arrives.
        let cache_bg = Arc::clone(&cache);
        let paths_bg = paths.clone();
        let base_bg = base.clone();
        let bg = tokio::spawn(async move {
            notify_heartbeat_catalog_etag_with_cache(&cache_bg, &paths_bg, &base_bg, key_a, "etag-v2")
                .await
        });

        started.notified().await;
        crate::config::save_switch_auth(&paths, Some(key_b), None, Some("manual_key")).unwrap();
        release.notify_one();

        let updated = bg.await.unwrap();
        assert!(!updated, "stale heartbeat must abort when active key switched mid-flight");
        assert!(
            !cache.unified.read().await.contains_key(&slot_a),
            "aborted heartbeat must not write stale key_a into memory cache"
        );
        assert!(
            read_persisted_catalog_bucket(&paths, &base, &tag_a).is_none(),
            "aborted heartbeat must not persist stale key_a to disk"
        );

        // Happy path: when active key stays key_b throughout, heartbeat writes key_b bucket.
        let cache_bg2 = Arc::clone(&cache);
        let paths_bg2 = paths.clone();
        let base_bg2 = base.clone();
        let bg2 = tokio::spawn(async move {
            notify_heartbeat_catalog_etag_with_cache(&cache_bg2, &paths_bg2, &base_bg2, key_b, "etag-v2")
                .await
        });
        started.notified().await;
        release.notify_one();
        assert!(bg2.await.unwrap());
        let tag_b = credential_fingerprint(key_b);
        assert!(read_persisted_catalog_bucket(&paths, &base, &tag_b).is_some());

        server.abort();
    }

    #[tokio::test]
    async fn antigravity_models_list_uses_dedicated_agy_api_key_for_catalog_pricing_and_presets() {
        use std::sync::Mutex as StdMutex;

        let seen_catalog_auths = Arc::new(StdMutex::new(Vec::<Option<String>>::new()));
        let seen_srv = Arc::clone(&seen_catalog_auths);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let seen_c = Arc::clone(&seen_srv);
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let seen_c = Arc::clone(&seen_c);
                        async move {
                            let path = req.uri().path().to_string();
                            let auth = req
                                .headers()
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_string);
                            let resp = match path.as_str() {
                                "/v1beta/models" => {
                                    let body = json!({
                                        "models": [
                                            {"name": "models/gemini-main-only", "displayName": "gemini-main-only"},
                                            {"name": "models/gemini-agy-special", "displayName": "gemini-agy-special"}
                                        ]
                                    });
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "application/json")
                                        .body(full_body(serde_json::to_vec(&body).unwrap()))
                                        .unwrap()
                                }
                                "/api/catalog/me" => {
                                    seen_c.lock().unwrap().push(auth.clone());
                                    let body = if auth.as_deref() == Some("Bearer cr_dedicated_agy_key_9999") {
                                        json!({
                                            "schema_version": 2,
                                            "etag": "etag-agy",
                                            "models": [
                                                {
                                                    "id": "gemini-agy-special",
                                                    "capability": "chat",
                                                    "supported_clients": ["antigravity"],
                                                    "reasoning_levels": ["low", "high"],
                                                    "quota_type": 0,
                                                    "model_ratio": 1.0,
                                                    "completion_ratio": 2.0
                                                }
                                            ],
                                            "client_presets": {
                                                "desktop": {
                                                    "antigravity": {
                                                        "featured_models": ["gemini-agy-special"]
                                                    }
                                                }
                                            }
                                        })
                                    } else {
                                        json!({
                                            "schema_version": 2,
                                            "etag": "etag-main",
                                            "models": [
                                                {
                                                    "id": "gemini-main-only",
                                                    "capability": "chat",
                                                    "supported_clients": ["antigravity"],
                                                    "quota_type": 0,
                                                    "model_ratio": 1.0,
                                                    "completion_ratio": 2.0
                                                }
                                            ],
                                            "client_presets": {
                                                "desktop": {
                                                    "antigravity": {
                                                        "featured_models": ["gemini-main-only"]
                                                    }
                                                }
                                            }
                                        })
                                    };
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "application/json")
                                        .body(full_body(serde_json::to_vec(&body).unwrap()))
                                        .unwrap()
                                }
                                _ => Response::builder()
                                    .status(StatusCode::NOT_FOUND)
                                    .body(full_body("not found"))
                                    .unwrap(),
                            };
                            Ok::<_, Infallible>(resp)
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let base = format!("http://{addr}");
        let main_key = "cr_main_key_for_agy_test_1111";
        let agy_key = "cr_dedicated_agy_key_9999";
        crate::config::save_switch_auth(&paths, Some(main_key), None, Some("manual_key")).unwrap();
        let mut st = read_switch_state(&paths);
        st.base_url = base.clone();
        st.ui_mode = UiMode::Simple;
        st.agy_api_key = Some(agy_key.to_string());
        crate::config::save_switch_state(&paths, &st).unwrap();

        let state = Arc::new(ProxyState {
            paths: paths.clone(),
            direct_client: build_metadata_client(true).unwrap(),
            system_proxy_client_cache: RwLock::new(HashMap::new()),
            synthetic_routes: RwLock::default(),
            codex_model_messages: RwLock::new(None),
            shutdown_token: String::new(),
            shutdown_notify: Arc::new(Notify::new()),
        });

        let resp = handle_models_list(state, "/v1beta/models", &hyper::HeaderMap::new()).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body_bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&body_bytes).unwrap();
        let names: Vec<&str> = body["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| m["name"].as_str())
            .collect();

        assert!(
            names.iter().any(|n| n.contains("gemini-agy-special")),
            "expected dedicated agy preset model in response: {names:?}"
        );
        assert!(
            !names.iter().any(|n| n.contains("gemini-main-only")),
            "main account preset must not leak into dedicated agy_api_key listing: {names:?}"
        );
        let auths = seen_catalog_auths.lock().unwrap().clone();
        assert_eq!(auths, vec![Some(format!("Bearer {agy_key}"))]);

        // Verify prune_for_paths evicts both in-memory L1 and on-disk L2 buckets for removed/logged-out keys,
        // while keeping anon and active/agy keys.
        let cache = SharedCatalogCache::new();
        assert!(matches!(
            cache
                .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(main_key), false)
                .await,
            UnifiedCatalogOutcome::Hit(_)
        ));
        assert!(matches!(
            cache
                .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(agy_key), false)
                .await,
            UnifiedCatalogOutcome::Hit(_)
        ));
        let main_tag = credential_fingerprint(main_key);
        let agy_tag = credential_fingerprint(agy_key);
        let main_slot = format!("{base}|{main_tag}");
        let agy_slot = format!("{base}|{agy_tag}");
        assert!(cache.unified.read().await.contains_key(&main_slot));
        assert!(cache.unified.read().await.contains_key(&agy_slot));
        assert!(read_persisted_catalog_bucket(&paths, &base, &main_tag).is_some());

        crate::config::deactivate_current_auth(&paths, true).unwrap();
        cache.prune_for_paths(&paths, &[main_key]).await;
        assert!(!cache.unified.read().await.contains_key(&main_slot));
        assert!(read_persisted_catalog_bucket(&paths, &base, &main_tag).is_none());
        assert!(cache.unified.read().await.contains_key(&agy_slot));
        assert!(read_persisted_catalog_bucket(&paths, &base, &agy_tag).is_some());

        server.abort();
    }

    #[test]
    fn load_claude_model_context_windows_includes_server_authoritative_native_claude_models() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.switch_dir()).unwrap();

        // 1. Server-authoritative claude-catalog.json: native claude-* with 100K <= ctx < 1M
        //    are included, while >= 1M, < 100K, and non-server-authoritative native models are skipped.
        let catalog = json!({
            "data": [
                {
                    "id": "claude-opus-5-5",
                    "max_input_tokens": 400_000,
                    "context_window_source": "server"
                },
                {
                    "id": "claude-sonnet-5",
                    "max_input_tokens": 400_000,
                    "context_window_source": "server"
                },
                {
                    "id": "claude-sonnet-5-5",
                    "max_input_tokens": 1_000_000,
                    "context_window_source": "server"
                },
                {
                    "id": "claude-tiny-1",
                    "max_input_tokens": 80_000,
                    "context_window_source": "server"
                },
                {
                    "id": "claude-haiku-4-5",
                    "max_input_tokens": 200_000
                }
            ]
        });
        fs::write(
            claude_catalog_cache_path(&paths),
            serde_json::to_vec(&catalog).unwrap(),
        )
        .unwrap();

        // Persisted server catalog also carries a stale 400K for claude-sonnet-5-5 (which must NOT
        // override claude-catalog.json's authoritative 1M) plus a server-authoritative claude-fable-5-2.
        let base_url = read_switch_state(&paths).normalized_base_url();
        write_persisted_catalog_bucket(
            &paths,
            &base_url,
            "anon",
            Some("e-native".to_string()),
            json!({
                "data": [
                    {
                        "model_name": "claude-sonnet-5-5",
                        "context_window": 400_000,
                        "primary_capability": "chat"
                    },
                    {
                        "model_name": "claude-fable-5-2",
                        "context_window": 400_000,
                        "primary_capability": "chat"
                    },
                    {
                        "model_name": "claude-offline-guess",
                        "tags": "Reasoning",
                        "primary_capability": "chat"
                    }
                ]
            }),
        )
        .unwrap();

        let windows = load_claude_model_context_windows(&paths, &ClientModelFilter::default_claude());
        let map: HashMap<String, u64> = windows.iter().cloned().collect();

        assert!(windows.len() <= CLAUDE_MODEL_SETTINGS_KEY_CAP);
        assert_eq!(map.get("claude-opus-5-5"), Some(&400_000));
        assert_eq!(map.get("claude-sonnet-5"), Some(&400_000));
        assert_eq!(map.get("claude-fable-5-2"), Some(&400_000));
        assert!(
            !map.contains_key("claude-sonnet-5-5"),
            "claude-catalog.json server-authoritative 1M must override stale persisted 400K"
        );
        assert!(
            !map.contains_key("claude-tiny-1"),
            "ctx < 100K must be excluded"
        );
        assert!(
            !map.contains_key("claude-haiku-4-5"),
            "non-server-authoritative native claude-* cache entries must be skipped"
        );
        assert!(
            !map.contains_key("claude-offline-guess"),
            "native claude-* without server context window must be skipped"
        );
    }

    #[test]
    fn claude_candidates_keep_existing_keys_beyond_cap_and_prioritize_overrides() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.switch_dir()).unwrap();

        let mut persisted_data = Vec::new();
        for idx in 0..70 {
            persisted_data.push(json!({
                "model_name": format!("aaa-custom-model-{idx:02}"),
                "context_window": 300_000,
                "primary_capability": "chat"
            }));
        }
        persisted_data.push(json!({
            "model_name": "claude-opus-5-5",
            "context_window": 400_000,
            "primary_capability": "chat"
        }));
        persisted_data.push(json!({
            "model_name": "claude-sonnet-5",
            "context_window": 400_000,
            "primary_capability": "chat"
        }));

        let base_url = read_switch_state(&paths).normalized_base_url();
        write_persisted_catalog_bucket(
            &paths,
            &base_url,
            "anon",
            Some("e-cap".to_string()),
            json!({ "data": persisted_data }),
        )
        .unwrap();

        let windows = load_claude_model_context_windows(&paths, &ClientModelFilter::default_claude());
        assert!(windows.len() > CLAUDE_MODEL_SETTINGS_KEY_CAP);
        assert_eq!(windows[0], ("claude-opus-5-5".to_string(), 400_000));
        assert_eq!(windows[1], ("claude-sonnet-5".to_string(), 400_000));

        let mut state = read_switch_state(&paths);
        let selected = "aaa-custom-model-69";
        state.model_overrides.insert(selected.into(), 128_000);
        crate::config::save_switch_state(&paths, &state).unwrap();
        let windows = load_claude_model_context_windows(&paths, &ClientModelFilter::default_claude());
        assert!(windows.len() > CLAUDE_MODEL_SETTINGS_KEY_CAP);
        assert_eq!(windows[0], (encode_claude_wire_model_id(selected), 128_000));
    }

    #[test]
    fn user_max_context_window_clamps_safely_and_handles_legacy_server_fallback() {
        // Auto (None) preserves server recommended default untouched.
        assert_eq!(
            apply_user_max_context_window("claude-opus-5-5", 400_000, Some(1_000_000), None),
            400_000
        );
        assert_eq!(
            apply_user_max_context_window("claude-haiku-4-5", 200_000, Some(200_000), None),
            200_000
        );

        // New server exposing max_context_window: min(user_pref, physical_max, safety_cap).
        assert_eq!(
            apply_user_max_context_window("claude-opus-5-5", 400_000, Some(1_000_000), Some(600_000)),
            600_000
        );
        assert_eq!(
            apply_user_max_context_window("claude-opus-5-5", 400_000, Some(1_000_000), Some(1_000_000)),
            1_000_000
        );
        assert_eq!(
            apply_user_max_context_window("gpt-6.2-sol", 400_000, Some(1_050_000), Some(1_000_000)),
            1_000_000
        );
        assert_eq!(
            apply_user_max_context_window("claude-haiku-4-5", 200_000, Some(200_000), Some(600_000)),
            200_000
        );
        assert_eq!(
            apply_user_max_context_window("claude-haiku-4-5", 200_000, Some(200_000), Some(128_000)),
            128_000
        );

        // Verified Gemini 4 models (neon / hydrogen) allow up to 650K; unverified Gemini 4 stays at 400K.
        assert_eq!(
            apply_user_max_context_window("gemini-4-neon", 400_000, Some(1_048_576), Some(1_000_000)),
            650_000
        );
        assert_eq!(
            apply_user_max_context_window("gemini-4-neon", 600_000, Some(600_000), None),
            600_000
        );
        assert_eq!(
            apply_user_max_context_window("models/gemini-4-hydrogen", 400_000, Some(400_000), Some(600_000)),
            400_000
        );
        assert_eq!(
            apply_user_max_context_window("models/gemini-4-hydrogen", 600_000, Some(650_000), Some(1_000_000)),
            650_000
        );
        assert_eq!(
            apply_user_max_context_window("gemini-4-carbon", 400_000, Some(1_048_576), Some(1_000_000)),
            400_000
        );
        assert_eq!(
            apply_user_max_context_window("gemini-4-neon", 400_000, Some(400_000), Some(200_000)),
            200_000
        );

        // Legacy server omitting max_context_window falls back safely to base context_window.
        assert_eq!(
            apply_user_max_context_window("claude-opus-5-5", 400_000, None, Some(1_000_000)),
            400_000
        );
        assert_eq!(
            apply_user_max_context_window("claude-opus-5-5", 400_000, None, Some(200_000)),
            200_000
        );
    }

    #[test]
    fn codex_and_claude_catalog_builders_respect_max_context_window_and_legacy_fallback() {
        let catalog_v2 = json!({
            "schema_version": 2,
            "models": [
                {
                    "id": "claude-opus-5-5",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "max_context_window": 1_000_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                },
                {
                    "id": "claude-haiku-4-5",
                    "capability": "chat",
                    "context_window": 200_000,
                    "effective_context_window": 200_000,
                    "max_context_window": 200_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                },
                {
                    "id": "gpt-6.2-sol",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "max_context_window": 1_050_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                },
                {
                    "id": "gemini-4-neon",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "max_context_window": 400_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                },
                {
                    "id": "legacy-model-400k",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                }
            ]
        });
        let pricing = parse_pricing_metadata(&catalog_v2);
        let upstream = synthesize_v1_models_from_unified_catalog(&catalog_v2);

        assert_eq!(pricing.prices["claude-opus-5-5"].max_context_window, Some(1_000_000));
        assert_eq!(pricing.prices["gpt-6.2-sol"].max_context_window, Some(1_050_000));
        assert_eq!(pricing.prices["gemini-4-neon"].max_context_window, Some(400_000));
        assert_eq!(pricing.prices["legacy-model-400k"].max_context_window, None);

        // Codex catalog with 600K user preference
        let codex_600k = build_codex_models_catalog_with_user_pref(&upstream, &pricing, None, Some(600_000));
        let by_slug: HashMap<&str, u64> = codex_600k["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| Some((m["slug"].as_str()?, m["context_window"].as_u64()?)))
            .collect();
        assert_eq!(by_slug.get("claude-opus-5-5"), Some(&600_000));
        assert_eq!(by_slug.get("gpt-6.2-sol"), Some(&600_000));
        assert_eq!(by_slug.get("claude-haiku-4-5"), Some(&200_000));
        assert_eq!(by_slug.get("gemini-4-neon"), Some(&400_000));
        assert_eq!(by_slug.get("legacy-model-400k"), Some(&400_000));

        // Claude catalog with 1M user preference
        let claude_1m = build_claude_models_catalog_with_user_pref(&upstream, &pricing, Some(1_000_000));
        let claude_by_id: HashMap<&str, u64> = claude_1m["data"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| Some((m["id"].as_str()?, m["max_input_tokens"].as_u64()?)))
            .collect();
        assert_eq!(claude_by_id.get("claude-opus-5-5"), Some(&1_000_000));
        assert_eq!(claude_by_id.get("gpt-6.2-sol"), Some(&1_000_000));
        assert_eq!(claude_by_id.get("claude-haiku-4-5"), Some(&200_000));
        assert_eq!(claude_by_id.get("gemini-4-neon"), Some(&400_000));
        assert_eq!(claude_by_id.get("legacy-model-400k"), Some(&400_000));
    }

    #[tokio::test]
    async fn async_catalog_refreshes_reject_stale_commits_after_mode_switch_or_settings_change() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::sync::oneshot;

        async fn spawn_gated_catalog_server(
            body: Value,
        ) -> (
            String,
            oneshot::Receiver<()>,
            oneshot::Sender<()>,
            tokio::task::JoinHandle<()>,
        ) {
            let (entered_tx, entered_rx) = oneshot::channel::<()>();
            let (release_tx, release_rx) = oneshot::channel::<()>();
            let payload = serde_json::to_vec(&body).unwrap();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let handle = tokio::spawn(async move {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let mut req_buf = [0u8; 4096];
                let _ = stream.read(&mut req_buf).await;
                let _ = entered_tx.send(());
                let _ = release_rx.await;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.write_all(&payload).await;
                let _ = stream.shutdown().await;
            });
            (format!("http://{addr}"), entered_rx, release_tx, handle)
        }

        let catalog_body = json!({
            "schema_version": 2,
            "models": [
                {
                    "id": "claude-opus-5-5",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "max_context_window": 1_000_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                }
            ]
        });

        // 1. Mid-await switch to Official on Claude, WorkBuddy, and Codex must reject stale async refresh.
        for app_id in [AppId::Claude, AppId::WorkBuddy, AppId::Codex] {
            let tmp = tempfile::TempDir::new().unwrap();
            let paths = AppPaths::for_test(tmp.path());
            let (base_url, entered_rx, release_tx, server_handle) =
                spawn_gated_catalog_server(catalog_body.clone()).await;
            let key = format!("test-race-mode-{}", app_id.as_str());
            crate::config::save_switch_auth(&paths, Some(&key), None, None).unwrap();
            let mut st = read_switch_state(&paths);
            st.base_url = base_url;
            st.ui_mode = UiMode::Developer;
            st.model_filters.for_app_mut(app_id).mode = ModelFilterMode::All;
            crate::config::save_switch_state(&paths, &st).unwrap();
            crate::select_mode(&paths, app_id, AppMode::Tako).unwrap();

            let paths_task = paths.clone();
            let task = tokio::spawn(async move {
                match app_id {
                    AppId::Claude => refresh_claude_catalog_cache(&paths_task).await,
                    AppId::WorkBuddy => refresh_workbuddy_catalog_cache(&paths_task).await,
                    AppId::Codex => refresh_codex_managed_catalog(&paths_task).await.map(|_| ()),
                    _ => unreachable!(),
                }
            });

            entered_rx.await.unwrap();
            crate::select_mode(&paths, app_id, AppMode::Official).unwrap();
            let _ = release_tx.send(());

            let res = task.await.unwrap();
            assert!(res.is_err(), "stale refresh for {app_id:?} should be rejected");
            assert_eq!(
                get_adapter(app_id).read_mode(&paths),
                AppMode::Official,
                "{app_id:?} must stay in Official mode after stale refresh finishes"
            );
            server_handle.abort();
        }

        // 2. Mid-await settings update to 128K must not be overwritten by a slower 600K refresh.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let (base_url, entered_rx, release_tx, server_handle) =
            spawn_gated_catalog_server(catalog_body.clone()).await;
        crate::config::save_switch_auth(&paths, Some("test-race-settings"), None, None).unwrap();
        let mut st = read_switch_state(&paths);
        st.base_url = base_url.clone();
        st.ui_mode = UiMode::Developer;
        st.max_context_window = Some(600_000);
        st.model_filters.claude.mode = ModelFilterMode::All;
        st.model_filters.codex.mode = ModelFilterMode::All;
        st.model_filters.workbuddy.mode = ModelFilterMode::All;
        crate::config::save_switch_state(&paths, &st).unwrap();
        let cred_tag = catalog_cred_tag_for_main_key(&paths).unwrap();
        crate::config::write_persisted_catalog_bucket(&paths, &base_url, &cred_tag, None, catalog_body)
            .unwrap();
        crate::select_mode(&paths, AppId::Claude, AppMode::Tako).unwrap();

        let paths_task = paths.clone();
        let slow_refresh = tokio::spawn(async move { refresh_claude_catalog_cache(&paths_task).await });
        entered_rx.await.unwrap();

        let patch_128k: crate::SettingsPatch =
            serde_json::from_str(r#"{"maxContextWindow":128000}"#).unwrap();
        crate::apply_settings_patch_for_paths(&paths, patch_128k).unwrap();
        let _ = release_tx.send(());

        assert!(slow_refresh.await.unwrap().is_err());
        let claude_json: Value = serde_json::from_slice(
            &fs::read(paths.home.join(".claude").join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            claude_json["modelSettings"]["claude-opus-5-5"]["autoCompactWindow"].as_u64(),
            Some(128_000)
        );
        server_handle.abort();
    }

    #[test]
    fn claude_catalog_haiku_fallback_and_subagent_wire_synthesis() {
        let pricing = PricingCache::default();
        // Upstream only offers claude-haiku-4-5 (no claude-haiku-5-5): Recommended mode and
        // ensure_haiku_tier=true must still include claude-haiku-4-5 as the Haiku default.
        let upstream = json!({
            "data": [
                {"id": "claude-opus-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-sonnet-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-haiku-4-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "deepseek-v4.1-flash", "owned_by": "deepseek", "supported_endpoint_types": ["anthropic"]}
            ]
        });
        let full = build_claude_models_catalog(&upstream, &pricing);
        let rec = filter_claude_models_catalog(&full, &ClientModelFilter::default_claude());
        let rec_ids: Vec<&str> = rec["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert!(rec_ids.contains(&"claude-haiku-4-5"));

        // Even when a server preset omits Haiku (Custom enabled_ids without Haiku),
        // ensure_haiku_tier=true rescues claude-haiku-4-5, while explicit Developer Custom
        // (ensure_haiku_tier=false) respects the user's choice.
        let no_haiku_filter = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec!["claude-opus-5-5".to_string()],
        };
        let rescued = filter_claude_models_catalog_with_options(&full, &no_haiku_filter, &[], true);
        assert!(rescued["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"].as_str() == Some("claude-haiku-4-5")));
        let explicit_custom =
            filter_claude_models_catalog_with_options(&full, &no_haiku_filter, &[], false);
        assert!(!explicit_custom["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"].as_str() == Some("claude-haiku-4-5")));

        // Offline/uncached non-Claude subagent model (`minimax-m4`) is synthesized into
        // `inferenceModels` with a reversible `claude-tako-<safe-base16>` wire ID, and a
        // conflicting cross-tier native override (`ANTHROPIC_DEFAULT_HAIKU_MODEL=claude-opus-5-5`)
        // never steals the `opus` tier.
        let mut tier_models = std::collections::BTreeMap::new();
        tier_models.insert("haiku".to_string(), "claude-opus-5-5".to_string());
        let local_subagent = crate::adapters::claude::ClaudeLocalSubagentConfig {
            subagent_model: Some("minimax-m4".to_string()),
            workflow_subagent_model: None,
            subagent_model_force: None,
            tier_models,
        };
        let inf = build_claude_inference_models_with_options(
            &full,
            &no_haiku_filter,
            &local_subagent,
            true,
        );
        let arr = inf.as_array().unwrap();
        let mm_wire = encode_claude_wire_model_id("minimax-m4");
        let mm = arr
            .iter()
            .find(|m| m["name"].as_str() == Some(mm_wire.as_str()))
            .expect("uncached non-Claude subagent model must be synthesized into inferenceModels");
        assert_eq!(mm["behavesAs"].as_str(), Some("claude-sonnet-5-5"));
        let opus = arr
            .iter()
            .find(|m| m["name"].as_str() == Some("claude-opus-5-5"))
            .unwrap();
        assert_eq!(
            opus["anthropicFamilyTier"].as_str(),
            Some("opus"),
            "cross-tier override must never steal opus tier from claude-opus-5-5"
        );
    }

    #[test]
    fn expand_models_catalog_with_context_aligns_gemini4_and_user_preferences() {
        let pricing = parse_pricing_metadata(&json!({
            "schema_version": 2,
            "models": [
                {
                    "id": "gemini-4-neon",
                    "capability": "chat",
                    "vendor_name": "Google",
                    "context_window": 600_000,
                    "max_context_window": 650_000,
                    "reasoning_levels": ["low", "medium", "high", "xhigh"],
                    "supported_clients": ["antigravity"]
                },
                {
                    "id": "gemini-4-carbon",
                    "capability": "chat",
                    "vendor_name": "Google",
                    "context_window": 400_000,
                    "max_context_window": 1_000_000,
                    "reasoning_levels": ["low", "medium", "high"],
                    "supported_clients": ["antigravity"]
                }
            ]
        }));
        let upstream = json!({
            "models": [
                {
                    "name": "models/gemini-4-neon",
                    "displayName": "Gemini 4 Neon",
                    "inputTokenLimit": 32_768
                },
                {
                    "name": "models/gemini-4-carbon",
                    "displayName": "Gemini 4 Carbon"
                }
            ]
        });

        // Default (no user override): server catalog wins over stale/short or missing upstream limit.
        let (expanded, _) = expand_models_catalog_with_context(upstream.clone(), &pricing, None, |_| None);
        let models = expanded["models"].as_array().unwrap();
        for name in ["models/gemini-4-neon-high", "models/gemini-4-neon-xhigh"] {
            let entry = models
                .iter()
                .find(|m| m["name"].as_str() == Some(name))
                .unwrap();
            assert_eq!(entry["inputTokenLimit"].as_u64(), Some(600_000));
        }
        let carbon_high = models
            .iter()
            .find(|m| m["name"].as_str() == Some("models/gemini-4-carbon-high"))
            .unwrap();
        assert_eq!(carbon_high["inputTokenLimit"].as_u64(), Some(400_000));

        // Explicit user override lowers gemini-4-neon to 200K.
        let (lowered, _) = expand_models_catalog_with_context(
            upstream.clone(),
            &pricing,
            None,
            |id| (id == "gemini-4-neon").then_some(200_000),
        );
        let neon_lowered = lowered["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"].as_str() == Some("models/gemini-4-neon-high"))
            .unwrap();
        assert_eq!(neon_lowered["inputTokenLimit"].as_u64(), Some(200_000));

        // Explicit 1M preference clamps verified gemini-4-neon at 650K and unverified gemini-4-carbon at 400K.
        let (raised, _) = expand_models_catalog_with_context(
            upstream,
            &pricing,
            None,
            |_| Some(1_000_000),
        );
        let raised_models = raised["models"].as_array().unwrap();
        assert_eq!(
            raised_models
                .iter()
                .find(|m| m["name"].as_str() == Some("models/gemini-4-neon-high"))
                .unwrap()["inputTokenLimit"]
                .as_u64(),
            Some(650_000)
        );
        assert_eq!(
            raised_models
                .iter()
                .find(|m| m["name"].as_str() == Some("models/gemini-4-carbon-high"))
                .unwrap()["inputTokenLimit"]
                .as_u64(),
            Some(400_000)
        );
    }

    #[tokio::test]
    async fn handle_model_info_rewrites_synthetic_effort_and_aligns_input_token_limit() {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(dir.path());
        let seen_paths = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
        let seen_clone = Arc::clone(&seen_paths);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_handle = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let seen = Arc::clone(&seen_clone);
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let seen = Arc::clone(&seen);
                        async move {
                            let uri = req.uri().to_string();
                            let path = req.uri().path().to_string();
                            seen.lock().await.push(uri);
                            let (status, body) = match path.as_str() {
                                "/api/catalog/me" | "/api/catalog" => (
                                    StatusCode::OK,
                                    json!({
                                        "schema_version": 2,
                                        "models": [{
                                            "id": "gemini-4-neon",
                                            "capability": "chat",
                                            "vendor_name": "Google",
                                            "context_window": 600_000,
                                            "max_context_window": 650_000,
                                            "reasoning_levels": ["low", "medium", "high", "xhigh"],
                                            "supported_clients": ["antigravity"]
                                        }]
                                    })
                                    .to_string(),
                                ),
                                "/v1beta/models" => (
                                    StatusCode::OK,
                                    json!({
                                        "models": [{
                                            "name": "models/gemini-4-neon",
                                            "displayName": "Gemini 4 Neon",
                                            "inputTokenLimit": 400_000
                                        }]
                                    })
                                    .to_string(),
                                ),
                                "/v1beta/models/gemini-4-neon" => (
                                    StatusCode::OK,
                                    json!({
                                        "name": "models/gemini-4-neon",
                                        "displayName": "Gemini 4 Neon",
                                        "inputTokenLimit": 400_000,
                                        "supportedEffortLevels": ["low", "medium", "high", "xhigh"]
                                    })
                                    .to_string(),
                                ),
                                _ => (
                                    StatusCode::NOT_FOUND,
                                    json!({"error": {"code": 404, "status": "NOT_FOUND"}}).to_string(),
                                ),
                            };
                            Ok::<_, Infallible>(
                                Response::builder()
                                    .status(status)
                                    .header("content-type", "application/json")
                                    .body(full_body(body))
                                    .unwrap(),
                            )
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let base_url = format!("http://{addr}");
        let mut st = read_switch_state(&paths);
        st.base_url = base_url.clone();
        st.agy_api_key = Some("sk-test-agy".to_string());
        crate::config::save_switch_state(&paths, &st).unwrap();

        let state = Arc::new(ProxyState {
            paths: paths.clone(),
            direct_client: Client::builder().no_proxy().build().unwrap(),
            system_proxy_client_cache: RwLock::new(HashMap::new()),
            synthetic_routes: RwLock::default(),
            codex_model_messages: RwLock::new(None),
            shutdown_token: String::new(),
            shutdown_notify: Arc::new(Notify::new()),
        });
        let headers = hyper::HeaderMap::new();

        // Synthetic effort retrieve rewrites to base model on upstream and aligns inputTokenLimit to 600K.
        let resp = handle_model_info(Arc::clone(&state), "gemini-4-neon-high", None, &headers).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let payload: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["name"].as_str(), Some("models/gemini-4-neon-high"));
        assert_eq!(payload["inputTokenLimit"].as_u64(), Some(600_000));
        assert_eq!(payload["thinking"].as_bool(), Some(true));
        assert!(payload.get("supportedEffortLevels").is_none());

        // User context preference (e.g. 256K) is also respected on both list and retrieve.
        st.model_overrides.insert("gemini-4-neon".to_string(), 256_000);
        crate::config::save_switch_state(&paths, &st).unwrap();
        let resp_pref =
            handle_model_info(Arc::clone(&state), "gemini-4-neon-xhigh", None, &headers).await;
        assert_eq!(resp_pref.status(), StatusCode::OK);
        let payload_pref: Value =
            serde_json::from_slice(&resp_pref.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(payload_pref["name"].as_str(), Some("models/gemini-4-neon-xhigh"));
        assert_eq!(payload_pref["inputTokenLimit"].as_u64(), Some(256_000));

        let list_resp = handle_models_list(Arc::clone(&state), "/v1beta/models?pageSize=1000", &headers).await;
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_payload: Value =
            serde_json::from_slice(&list_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let list_high = list_payload["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"].as_str() == Some("models/gemini-4-neon-high"))
            .unwrap();
        assert_eq!(list_high["inputTokenLimit"].as_u64(), Some(256_000));

        server_handle.abort();
    }

    #[test]
    fn gpt_6_3_astra_codex_catalog_exposes_persistent_mode_and_clock_tool() {
        let upstream_models = json!({
            "data": [
                {"id": "gpt-6.3-astra", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.3-astra-2026-12-12", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-5.4", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "claude-opus-5-5", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "swe-2", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gemini-4-neon", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });
        let mut pricing = PricingCache::default();
        pricing.reasoning_levels.insert(
            "gpt-6.3-astra".to_string(),
            vec!["low", "medium", "high", "xhigh", "max"]
                .into_iter()
                .map(str::to_string)
                .collect(),
        );

        let donor_mm = json!({
            "instructions_template": "foreign gpt-6 template must not hijack rows",
            "multi_agent": {"role": {"root": "v2 root must not leak"}},
            "persistent_instructions": "cached official persistent instructions",
            "persistent_turn_budget": {
                "instructions": "cached budget instructions",
                "deadline_template": "The task deadline is {{ deadline }}.",
                "budget_seconds": 86400,
                "refresh_interval_seconds": 43200
            }
        });
        let catalog = build_codex_models_catalog(&upstream_models, &pricing, Some(&donor_mm));
        let rows = catalog["models"].as_array().unwrap();

        let astra = rows.iter().find(|r| r["slug"] == "gpt-6.3-astra").unwrap();
        let efforts: Vec<&str> = astra["supported_reasoning_levels"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["effort"].as_str())
            .collect();
        assert_eq!(
            efforts,
            vec!["low", "medium", "high", "xhigh", "max", "ultra", "persistent"]
        );
        assert_eq!(astra["supports_reasoning_effort_updates"], json!(true));
        let tools: Vec<&str> = astra["experimental_supported_tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(tools.contains(&"clock"));
        assert!(tools.contains(&"send_message_to_user_async"));
        assert!(!tools.contains(&"multi_agent_v2_in_code_mode"));
        // Proxied Astra rows must omit `instructions_template` and `multi_agent` so
        // `apply_official_base_instructions` stays authoritative and v2 prompts never leak.
        assert!(astra["model_messages"].get("instructions_template").is_none());
        assert!(astra["model_messages"].get("multi_agent").is_none());
        assert_eq!(
            astra["model_messages"]["persistent_instructions"],
            json!("cached official persistent instructions")
        );
        assert_eq!(
            astra["model_messages"]["persistent_turn_budget"]["budget_seconds"],
            json!(86400)
        );

        // Non-GPT models and non-Astra GPT models must NEVER inherit `model_messages`
        // even when a donor is passed.
        for non_astra_slug in ["claude-opus-5-5", "swe-2", "gemini-4-neon", "gpt-6.2-sol", "gpt-5.4"] {
            let row = rows
                .iter()
                .find(|r| r["slug"] == non_astra_slug)
                .unwrap_or_else(|| panic!("missing {non_astra_slug}"));
            assert!(
                row.get("model_messages").is_none(),
                "{non_astra_slug} must not receive model_messages"
            );
            assert_eq!(row["experimental_supported_tools"], json!([]));
            assert!(row.get("supports_reasoning_effort_updates").is_none());
            assert_eq!(row["base_instructions"], json!(DEFAULT_CODEX_BASE_INSTRUCTIONS));
        }

        // Fresh install without cached models_cache.json still emits verbatim official
        // Persistent messages (including ## Misc / update_up_next) for Astra only.
        let fresh = build_codex_models_catalog(&upstream_models, &pricing, None);
        let fresh_snap = fresh["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["slug"] == "gpt-6.3-astra-2026-12-12")
            .unwrap();
        let fallback_pi = fresh_snap["model_messages"]["persistent_instructions"]
            .as_str()
            .unwrap();
        assert!(fallback_pi.contains("## Misc"));
        assert!(fallback_pi.contains("update_up_next"));
        assert!(fresh_snap["model_messages"].get("instructions_template").is_none());
        assert_eq!(
            fresh_snap["model_messages"]["persistent_turn_budget"]["refresh_interval_seconds"],
            json!(43200)
        );

        // Antigravity ALLOWED_EFFORTS remains unchanged so 32-slot expansion is unaffected.
        assert!(!ALLOWED_EFFORTS.contains(&"persistent"));
        assert!(!ALLOWED_EFFORTS.contains(&"ultra"));
    }

    #[test]
    fn write_codex_catalog_protects_non_gpt_and_non_astra_prompts_and_ignores_tako_artifacts() {
        use crate::adapters::codex::CodexAdapter;
        use crate::config::SwitchState;
        use tempfile::TempDir;

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();

        let models_cache = json!({
            "models": [
                {
                    "slug": "tako-gpt-6.3-astra",
                    "base_instructions": DEFAULT_CODEX_BASE_INSTRUCTIONS,
                    "model_messages": {
                        "instructions_template": "POISONED_TAKO_TEMPLATE",
                        "persistent_instructions": "POISONED_TAKO_PERSISTENT"
                    }
                },
                {
                    "slug": "gpt-6.3-astra",
                    "base_instructions": DEFAULT_CODEX_BASE_INSTRUCTIONS,
                    "model_messages": {
                        "instructions_template": "POISONED_TEMPLATE_ROW",
                        "persistent_instructions": "POISONED_TEMPLATE_PERSISTENT"
                    }
                },
                {
                    "slug": "gpt-6.2-sol",
                    "base_instructions": "OFFICIAL_GPT_6_2_BASE",
                    "model_messages": {
                        "instructions_template": "OFFICIAL_GPT_6_2_TEMPLATE"
                    }
                },
                {
                    "slug": "gpt-6.3-astra",
                    "base_instructions": "OFFICIAL_GPT_6_3_BASE",
                    "model_messages": {
                        "instructions_template": "OFFICIAL_GPT_6_3_TEMPLATE",
                        "multi_agent": {"role": {"root": "OFFICIAL_V2_ROOT"}},
                        "persistent_instructions": "OFFICIAL_GPT_6_3_PERSISTENT",
                        "persistent_turn_budget": {
                            "instructions": "OFFICIAL_GPT_6_3_BUDGET",
                            "deadline_template": "The task deadline is {{ deadline }}.",
                            "budget_seconds": 86400,
                            "refresh_interval_seconds": 43200
                        }
                    }
                }
            ]
        });
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            serde_json::to_vec_pretty(&models_cache).unwrap(),
        )
        .unwrap();

        let upstream_models = json!({
            "data": [
                {"id": "gpt-6.3-astra", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-5.4", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "claude-opus-5-5", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "swe-2", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gemini-4-neon", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });
        let pricing = PricingCache::default();
        let mut state = SwitchState::default_for(&paths);
        state.ui_mode = crate::config::UiMode::Developer;
        state.model_filters.codex = ClientModelFilter {
            mode: ModelFilterMode::All,
            enabled_ids: Vec::new(),
        };

        // Managed mode (AppMode::Tako)
        write_codex_catalog(&paths, AppMode::Tako, &state, &upstream_models, &pricing, None).unwrap();
        let managed: Value = serde_json::from_slice(
            &fs::read(CodexAdapter::managed_catalog_path(&paths)).unwrap(),
        )
        .unwrap();
        let managed_rows = managed["models"].as_array().unwrap();

        for non_gpt in ["claude-opus-5-5", "swe-2", "gemini-4-neon"] {
            let row = managed_rows.iter().find(|r| r["slug"] == non_gpt).unwrap();
            assert!(row.get("model_messages").is_none(), "Managed {non_gpt} must not have model_messages");
            assert_eq!(row["base_instructions"], json!(DEFAULT_CODEX_BASE_INSTRUCTIONS));
        }
        let managed_sol = managed_rows.iter().find(|r| r["slug"] == "gpt-6.2-sol").unwrap();
        assert!(managed_sol.get("model_messages").is_none(), "Managed gpt-6.2-sol must not have model_messages");
        assert_eq!(managed_sol["base_instructions"], json!("OFFICIAL_GPT_6_2_BASE"));

        let managed_54 = managed_rows.iter().find(|r| r["slug"] == "gpt-5.4").unwrap();
        assert!(managed_54.get("model_messages").is_none(), "Managed gpt-5.4 must not have model_messages");

        let managed_astra = managed_rows.iter().find(|r| r["slug"] == "gpt-6.3-astra").unwrap();
        assert_eq!(managed_astra["base_instructions"], json!("OFFICIAL_GPT_6_3_BASE"));
        assert!(managed_astra["model_messages"].get("instructions_template").is_none());
        assert!(managed_astra["model_messages"].get("multi_agent").is_none());
        assert_eq!(
            managed_astra["model_messages"]["persistent_instructions"],
            json!("OFFICIAL_GPT_6_3_PERSISTENT")
        );
        assert_eq!(
            managed_astra["model_messages"]["persistent_turn_budget"]["instructions"],
            json!("OFFICIAL_GPT_6_3_BUDGET")
        );

        // Fusion mode (AppMode::Fusion)
        write_codex_catalog(&paths, AppMode::Fusion, &state, &upstream_models, &pricing, Some(&models_cache)).unwrap();
        let fusion: Value = serde_json::from_slice(
            &fs::read(CodexAdapter::fusion_catalog_path(&paths)).unwrap(),
        )
        .unwrap();
        let fusion_rows = fusion["models"].as_array().unwrap();

        for non_gpt in ["tako-claude-opus-5-5", "tako-swe-2", "tako-gemini-4-neon"] {
            let row = fusion_rows.iter().find(|r| r["slug"] == non_gpt).unwrap();
            assert!(row.get("model_messages").is_none(), "Fusion {non_gpt} must not have model_messages");
            assert_eq!(row["base_instructions"], json!(DEFAULT_CODEX_BASE_INSTRUCTIONS));
        }
        let fusion_sol = fusion_rows.iter().find(|r| r["slug"] == "tako-gpt-6.2-sol").unwrap();
        assert!(fusion_sol.get("model_messages").is_none());
        assert_eq!(fusion_sol["base_instructions"], json!("OFFICIAL_GPT_6_2_BASE"));

        let fusion_astra = fusion_rows.iter().find(|r| r["slug"] == "tako-gpt-6.3-astra").unwrap();
        assert_eq!(fusion_astra["base_instructions"], json!("OFFICIAL_GPT_6_3_BASE"));
        assert!(fusion_astra["model_messages"].get("instructions_template").is_none());
        assert!(fusion_astra["model_messages"].get("multi_agent").is_none());
        assert_eq!(
            fusion_astra["model_messages"]["persistent_instructions"],
            json!("OFFICIAL_GPT_6_3_PERSISTENT")
        );
    }

    #[test]
    fn strip_tako_model_prefix_preserves_astra_persistent_and_clock_without_injecting_effort() {
        let headers = hyper::HeaderMap::new();

        // 1. OpenAI Public Responses Persistent shape: must keep experimental.persistent + clock and NOT add effort.
        let public_persistent = br#"{"model":"tako-gpt-6.3-astra","reasoning":{"experimental":{"persistent":{"deadline":"24h"}},"summary":"detailed"},"tools":[{"type":"clock"}],"input":[{"type":"message","role":"user","content":"work"}]}"#;
        let rewritten = strip_tako_model_prefix_for_request(&headers, public_persistent)
            .expect("tako- prefix must be stripped");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(parsed["model"], json!("gpt-6.3-astra"));
        assert_eq!(
            parsed["reasoning"]["experimental"]["persistent"]["deadline"],
            json!("24h")
        );
        assert!(parsed["reasoning"].get("effort").is_none());
        assert_eq!(parsed["tools"][0]["type"], json!("clock"));

        // 2. Codex wire Persistent shape: effort="disabled" + configuration_update + namespace clock preserved verbatim.
        let codex_persistent = br#"{"model":"tako-gpt-6.3-astra","reasoning":{"effort":"disabled"},"input":[{"type":"configuration_update","reasoning":{"effort":"disabled"}}],"tools":[{"type":"namespace","name":"clock","tools":[{"type":"function","name":"sleep"}]}]}"#;
        let rewritten_codex = strip_tako_model_prefix_for_request(&headers, codex_persistent)
            .expect("tako- prefix must be stripped");
        let parsed_codex: Value = serde_json::from_slice(&rewritten_codex).unwrap();
        assert_eq!(parsed_codex["model"], json!("gpt-6.3-astra"));
        assert_eq!(parsed_codex["reasoning"]["effort"], json!("disabled"));
        assert_eq!(
            parsed_codex["input"][0]["reasoning"]["effort"],
            json!("disabled")
        );
        assert_eq!(parsed_codex["tools"][0]["name"], json!("clock"));
    }

}
