#![allow(unused_imports, dead_code)]
use super::*;
use super::catalog_options::*;
use super::codex_catalog::*;
use super::daemon::*;
use super::pricing::*;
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


pub(super) struct ProxyState {
    pub(super) paths: AppPaths,
    pub(super) direct_client: Client,
    /// Keyed by normalized upstream base URL so per-host bypass rules (e.g. `NO_PROXY=*.shiroha.tech`)
    /// never leak from Tako (`tako.shiroha.tech`) onto other upstreams like `CodexOfficial` (`chatgpt.com`).
    pub(super) system_proxy_client_cache: RwLock<HashMap<String, (String, Client)>>,
    pub(super) synthetic_routes: RwLock<SyntheticRoutes>,
    pub(super) codex_model_messages: RwLock<Option<Value>>,
    pub(super) shutdown_token: String,
    pub(super) shutdown_notify: Arc<Notify>,
}

impl ProxyState {
    pub(super) async fn upstream_client_for_route(&self, route: EffectiveRoute, upstream_base: &str) -> Client {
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

pub(super) struct SharedClientTcp {
    pub(super) inner: Arc<std::sync::Mutex<TokioTcpStream>>,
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

pub(super) struct BodyDoneSignal {
    pub(super) done: AtomicBool,
    pub(super) notify: Notify,
}

impl BodyDoneSignal {
    pub(super) fn new(already_done: bool) -> Arc<Self> {
        Arc::new(Self {
            done: AtomicBool::new(already_done),
            notify: Notify::new(),
        })
    }

    pub(super) fn mark_done(&self) {
        self.done.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub(super) async fn wait(&self) {
        loop {
            let notified = self.notify.notified();
            if self.done.load(Ordering::SeqCst) {
                return;
            }
            notified.await;
        }
    }
}

pub(super) async fn wait_for_client_disconnect(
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

pub(super) fn wrap_incoming_body_stream(incoming: Incoming, body_done: Arc<BodyDoneSignal>) -> reqwest::Body {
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

pub(super) fn should_strip_req_header(name: &str) -> bool {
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

pub(super) fn should_strip_resp_header(name: &str) -> bool {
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

pub(super) fn full_body(bytes: impl Into<Bytes>) -> ProxyBody {
    Full::new(bytes.into())
        .map_err(|never| match never {})
        .boxed()
}

pub(super) fn json_error_response(status: StatusCode, message: &str) -> Response<ProxyBody> {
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
pub(super) const GENAI_ERROR_REWRITE_MAX_BYTES: usize = 128 * 1024;

/// Reads a response body with a hard byte cap. `resp.bytes()` buffers without
/// any limit, so an error path using it can be forced into multi-hundred-megabyte
/// allocations by a hostile upstream; this stops once the cap is exceeded.
/// Returns the collected bytes (at most `cap`) plus whether truncation happened.
pub(super) async fn read_body_capped(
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
pub(super) const GENAI_ERROR_MESSAGE_MAX_CHARS: usize = 2000;

/// Canonical Google RPC status string for an HTTP status code. Matches the
/// wire contract Antigravity's Go genai client parses into `error.status`.
pub(super) fn google_status_for_http(http_status: u16) -> &'static str {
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
pub(super) fn infer_http_status_from_error_type_and_message(err_type: &str, message: &str) -> u16 {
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

pub(super) fn is_credential_boundary_byte(b: u8) -> bool {
    // A credential prefix only counts at a token boundary, so words like
    // "risk-management" never redact. Hyphens and underscores are excluded so
    // `ask-sk-…` / `xcr_…` do not count, but JSON quotes, parens and `=` do.
    !(b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(super) fn credential_token_end(rest: &[u8]) -> usize {
    credential_token_end_with(rest, false)
}

/// Length of a credential-looking token at the start of `rest`. With
/// `in_query` set, `&` and `;` also terminate the token so URL query strings
/// keep their parameter separators.
pub(super) fn credential_token_end_with(rest: &[u8], in_query: bool) -> usize {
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
pub(super) fn sanitize_upstream_error_message(message: &str) -> String {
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

pub(super) fn status_code_as_u16(value: Option<&Value>) -> Option<u16> {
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
pub(super) fn rewrite_genai_error_body(body: &[u8], http_status: Option<u16>) -> Option<Vec<u8>> {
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
pub(super) fn wrap_genai_non_json_error(body: &[u8], http_status: u16) -> Vec<u8> {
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
pub(super) fn rewrite_genai_sse_data(data: &[u8]) -> Vec<u8> {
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
pub(super) struct SseErrorRewriteStream<S> {
    pub(super) inner: S,
    pub(super) pending: Vec<u8>,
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

pub(super) fn bytes_concat(a: Bytes, b: Vec<u8>) -> Bytes {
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
pub(super) fn find_sse_frame_boundary(buf: &[u8]) -> Option<usize> {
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
pub(super) fn rewrite_sse_segment(frame: &[u8]) -> Vec<u8> {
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

pub(super) async fn get_pricing_cache(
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

pub(super) async fn get_pricing_cache_with_cache(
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

pub(super) async fn get_codex_model_messages(state: &ProxyState) -> Option<Value> {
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

pub(super) fn build_upstream_headers(
    paths: &AppPaths,
    incoming: &hyper::HeaderMap,
    kind: ClientKind,
) -> reqwest::header::HeaderMap {
    let mut out = reqwest::header::HeaderMap::new();
    let app_for_plan = match kind {
        ClientKind::Antigravity => Some(AppId::Antigravity),
        ClientKind::Codex => Some(AppId::Codex),
        ClientKind::Claude => Some(AppId::Claude),
        ClientKind::WorkBuddy => Some(AppId::WorkBuddy),
        ClientKind::CodexOfficial => None,
    };
    let dedicated_payg_key = app_for_plan.and_then(|app_id| {
        if !crate::plans::plans_registry_path(paths).exists() {
            return None;
        }
        let reg = crate::plans::load_plan_registry(paths);
        let plan = reg.resolve_plan_for_app(app_id)?;
        if plan.kind == crate::plan_types::PlanKind::TakoPayg
            && !plan.secret_handle.trim().is_empty()
        {
            crate::plans::resolve_plan_secret(paths, plan)
        } else {
            None
        }
    });
    let agy_key = if kind == ClientKind::Antigravity {
        dedicated_payg_key.clone().or_else(|| effective_agy_api_key(paths))
    } else {
        None
    };
    let main_key = if matches!(
        kind,
        ClientKind::Codex | ClientKind::Claude | ClientKind::WorkBuddy
    ) {
        dedicated_payg_key.or_else(|| read_main_api_key(paths))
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

pub(super) fn copy_response_headers(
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
pub(super) fn build_rewritten_error_response(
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

fn extract_json_model_hint(body: &[u8]) -> Option<String> {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("model").and_then(Value::as_str).map(str::to_string))
        .filter(|m| !m.trim().is_empty())
}

fn is_loopback_base_url(base_url: &str) -> bool {
    let lower = base_url.trim().to_ascii_lowercase();
    lower.starts_with("http://127.0.0.1")
        || lower.starts_with("http://localhost")
        || lower.starts_with("http://[::1]")
}

fn record_usage_best_effort(paths: &AppPaths, ev: &crate::plan_types::UsageEventRecord) {
    crate::usage_ledger::enqueue_usage_event(paths, ev.clone());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThirdPartyModelsShape {
    OpenAiData,
    ClaudeWireCatalog,
    CodexCatalog,
    GeminiModels,
}

fn extract_models_from_upstream_json(val: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push_model = |raw_id: &str, raw_name: Option<&str>| {
        let id = raw_id.trim().strip_prefix("models/").unwrap_or(raw_id.trim());
        if id.is_empty() || !seen.insert(id.to_ascii_lowercase()) {
            return;
        }
        let display = raw_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(id)
            .to_string();
        out.push((id.to_string(), display));
    };

    if let Some(arr) = val.get("data").and_then(Value::as_array) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                let name = item
                    .get("display_name")
                    .or_else(|| item.get("name"))
                    .and_then(Value::as_str);
                push_model(id, name);
            }
        }
    }
    if let Some(arr) = val.get("models").and_then(Value::as_array) {
        for item in arr {
            if let Some(id) = item
                .get("slug")
                .or_else(|| item.get("name"))
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
            {
                let name = item
                    .get("displayName")
                    .or_else(|| item.get("display_name"))
                    .and_then(Value::as_str);
                push_model(id, name);
            }
        }
    }
    out
}

fn fallback_models_from_plan(plan: &crate::plan_types::ComputePlan) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for m in plan.advertised_models() {
        let id = m.trim();
        if !id.is_empty() && seen.insert(id.to_ascii_lowercase()) {
            out.push((id.to_string(), id.to_string()));
        }
    }
    for (pattern, mapped) in &plan.model_mappings {
        let candidate = if pattern.contains('*') { mapped } else { pattern };
        let id = candidate.trim();
        if !id.is_empty() && seen.insert(id.to_ascii_lowercase()) {
            out.push((id.to_string(), id.to_string()));
        }
    }
    out
}

async fn handle_third_party_models_list(
    state: Arc<ProxyState>,
    plan: crate::plan_types::ComputePlan,
    shape: ThirdPartyModelsShape,
) -> Response<ProxyBody> {
    let raw_secret = crate::plans::resolve_plan_secret(&state.paths, &plan);
    let endpoint = if plan.protocol == crate::plan_types::ProtocolDialect::GeminiNative {
        "/v1beta/models"
    } else {
        "/v1/models"
    };
    let upstream_url = crate::gateway::join_upstream_url(&plan.base_url, endpoint);
    let headers = crate::gateway::build_plan_auth_headers(
        plan.protocol,
        raw_secret.as_deref(),
        &plan.extra_headers,
    );
    let switch_state = read_switch_state(&state.paths);
    let route = if is_loopback_base_url(&plan.base_url) {
        EffectiveRoute::Direct
    } else {
        network::resolve_effective_route(&state.paths, &plan.base_url, switch_state.proxy_mode)
            .await
    };
    let client = state.upstream_client_for_route(route, &plan.base_url).await;

    let mut models = match client
        .get(&upstream_url)
        .headers(headers)
        .timeout(MODELS_FETCH_TIMEOUT)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => match resp.bytes().await {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
                .ok()
                .map(|v| extract_models_from_upstream_json(&v))
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        },
        Ok(resp) => {
            let status = StatusCode::from_u16(resp.status().as_u16())
                .unwrap_or(StatusCode::BAD_GATEWAY);
            let fallback = fallback_models_from_plan(&plan);
            if fallback.is_empty() {
                let body = resp.bytes().await.unwrap_or_default();
                return Response::builder()
                    .status(status)
                    .header("content-type", "application/json; charset=utf-8")
                    .body(full_body(body))
                    .unwrap_or_else(|_| {
                        json_error_response(status, "获取第三方套餐模型列表失败")
                    });
            }
            fallback
        }
        Err(_) => fallback_models_from_plan(&plan),
    };
    if models.is_empty() {
        models = fallback_models_from_plan(&plan);
    }

    let payload = match shape {
        ThirdPartyModelsShape::ClaudeWireCatalog => {
            super::byok_catalog::build_claude_wire_catalog_for_dedicated_plan(&plan, models)
        }
        ThirdPartyModelsShape::OpenAiData => {
            let data: Vec<Value> = models
                .into_iter()
                .map(|(id, name)| {
                    json!({
                        "id": id,
                        "object": "model",
                        "display_name": name,
                        "owned_by": plan.name,
                    })
                })
                .collect();
            json!({ "object": "list", "data": data })
        }
        ThirdPartyModelsShape::CodexCatalog => {
            let rows: Vec<Value> = models
                .into_iter()
                .map(|(id, name)| {
                    json!({
                        "slug": id,
                        "display_name": name,
                        "supported_in_api": true,
                        "visibility": "list",
                    })
                })
                .collect();
            json!({ "models": rows })
        }
        ThirdPartyModelsShape::GeminiModels => {
            let rows: Vec<Value> = models
                .into_iter()
                .map(|(id, name)| {
                    json!({
                        "name": format!("models/{id}"),
                        "displayName": name,
                        "supportedGenerationMethods": ["generateContent", "streamGenerateContent"],
                    })
                })
                .collect();
            json!({ "models": rows })
        }
    };
    let bytes = serde_json::to_vec(&payload).unwrap_or_default();
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "application/json; charset=utf-8")
        .body(full_body(bytes))
        .unwrap_or_else(|_| json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败"))
}

/// Streaming SSE adapter for heterogeneous third-party plans: taps raw upstream bytes in
/// `ZeroContentUsageAccumulator` while translating SSE frames into the downstream dialect,
/// holding `InFlightStreamGuard` until completion or drop.
struct DialectConvertingSseStream<S, F>
where
    F: FnOnce(crate::plan_types::UsageEventRecord),
{
    inner: Pin<Box<S>>,
    adapter: crate::gateway::DialectSseAdapter,
    acc: Option<crate::gateway::ZeroContentUsageAccumulator>,
    meta: Option<crate::gateway::UsageTapContext>,
    status_code: u16,
    on_finish: Option<F>,
    _guard: crate::gateway::InFlightStreamGuard,
    finished: bool,
}

impl<S, F> Unpin for DialectConvertingSseStream<S, F> where
    F: FnOnce(crate::plan_types::UsageEventRecord)
{
}

impl<S, F> DialectConvertingSseStream<S, F>
where
    F: FnOnce(crate::plan_types::UsageEventRecord),
{
    fn emit_once(&mut self) {
        if let (Some(cb), Some(acc), Some(meta)) =
            (self.on_finish.take(), self.acc.take(), self.meta.take())
        {
            cb(acc.finalize(meta, self.status_code));
        }
    }
}

impl<S, E, F> futures_util::Stream for DialectConvertingSseStream<S, F>
where
    S: futures_util::Stream<Item = Result<Bytes, E>>,
    F: FnOnce(crate::plan_types::UsageEventRecord),
{
    type Item = Result<Bytes, E>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if this.finished {
            return Poll::Ready(None);
        }
        loop {
            match this.inner.as_mut().poll_next(cx) {
                Poll::Ready(Some(Ok(bytes))) => {
                    if let Some(acc) = this.acc.as_mut() {
                        acc.observe_chunk(&bytes);
                    }
                    let converted = this.adapter.feed_chunk(&bytes);
                    if !converted.is_empty() {
                        return Poll::Ready(Some(Ok(Bytes::from(converted))));
                    }
                }
                Poll::Ready(Some(Err(err))) => {
                    this.finished = true;
                    this.emit_once();
                    return Poll::Ready(Some(Err(err)));
                }
                Poll::Ready(None) => {
                    this.finished = true;
                    let tail = this.adapter.finish();
                    this.emit_once();
                    if !tail.is_empty() {
                        return Poll::Ready(Some(Ok(Bytes::from(tail))));
                    }
                    return Poll::Ready(None);
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

impl<S, F> Drop for DialectConvertingSseStream<S, F>
where
    F: FnOnce(crate::plan_types::UsageEventRecord),
{
    fn drop(&mut self) {
        self.emit_once();
    }
}

/// Full 4-Stage Thin Gateway Pipeline for `PlanKind::ThirdPartyTokenPlan` routes:
/// Stage 1 Route -> Stage 2 Dialect -> Stage 3 Model Mapping -> Stage 4 Zero-Content Ledger Tap.
#[allow(clippy::too_many_arguments)]
async fn handle_third_party_plan_request(
    state: Arc<ProxyState>,
    downstream_tcp: Option<Arc<std::sync::Mutex<TokioTcpStream>>>,
    method: Method,
    path_and_query: &str,
    incoming_headers: &hyper::HeaderMap,
    raw_bytes: Bytes,
    plan_reg: &crate::plan_types::PlanRegistry,
    target: crate::gateway::ResolvedGatewayTarget,
    stream_guard: crate::gateway::InFlightStreamGuard,
) -> Response<ProxyBody> {
    let is_inference = method == Method::POST
        && crate::gateway::is_inference_endpoint(&target.inbound.stripped_path_and_query);
    let normalized_bytes = if method == Method::POST
        && target.inbound.inbound_dialect == crate::plan_types::ProtocolDialect::AnthropicMessages
        && !raw_bytes.is_empty()
    {
        Bytes::from(normalize_claude_request_body(&raw_bytes))
    } else {
        raw_bytes
    };

    let has_anthropic_header = incoming_headers.contains_key("anthropic-version");
    let raw_secret = crate::plans::resolve_plan_secret(&state.paths, &target.plan);
    let _ = (plan_reg, path_and_query, has_anthropic_header);
    let prepared = if is_inference {
        match crate::gateway::prepare_upstream_request_for_target(
            target,
            (!normalized_bytes.is_empty()).then_some(normalized_bytes.as_ref()),
            raw_secret.as_deref(),
        ) {
            Ok(p) => p,
            Err(err) => {
                return json_error_response(StatusCode::BAD_REQUEST, &err);
            }
        }
    } else {
        let (eff_proto, eff_base) =
            target.plan.effective_protocol_and_base_url(target.inbound.inbound_dialect);
        let upstream_url = crate::gateway::join_upstream_url(
            eff_base,
            &target.inbound.stripped_path_and_query,
        );
        let headers = crate::gateway::build_plan_auth_headers(
            eff_proto,
            raw_secret.as_deref(),
            &target.plan.extra_headers,
        );
        crate::gateway::PreparedUpstreamRequest {
            target,
            upstream_url,
            headers,
            body: None,
            effective_model: None,
            is_stream: false,
        }
    };

    let plan = prepared.target.plan.clone();
    let inbound_dialect = prepared.target.inbound.inbound_dialect;
    let (effective_protocol, effective_base_url) =
        plan.effective_protocol_and_base_url(inbound_dialect);
    let needs_conversion = is_inference && prepared.target.needs_dialect_conversion;
    let body_was_rewritten = prepared.body.is_some();
    let outbound_bytes = prepared.body.map(Bytes::from).unwrap_or(normalized_bytes);
    let outbound_is_plain_json = outbound_bytes
        .iter()
        .find(|&&b| !b.is_ascii_whitespace())
        .is_some_and(|&b| b == b'{');

    let mut upstream_headers = prepared.headers;
    for (name, val) in incoming_headers {
        let lower = name.as_str().to_ascii_lowercase();
        if should_strip_req_header(&lower)
            || matches!(
                lower.as_str(),
                "authorization" | "x-api-key" | "x-goog-api-key" | "anthropic-version"
            )
            || ((body_was_rewritten || outbound_is_plain_json) && lower == "content-encoding")
        {
            continue;
        }
        if let (Ok(rn), Ok(rv)) = (
            reqwest::header::HeaderName::from_bytes(name.as_str().as_bytes()),
            reqwest::header::HeaderValue::from_bytes(val.as_bytes()),
        ) {
            upstream_headers.entry(rn).or_insert(rv);
        }
    }
    if body_was_rewritten {
        upstream_headers.insert(
            reqwest::header::CONTENT_TYPE,
            reqwest::header::HeaderValue::from_static("application/json"),
        );
    }

    let switch_state = read_switch_state(&state.paths);
    let forward_route = if is_loopback_base_url(effective_base_url) {
        EffectiveRoute::Direct
    } else {
        network::resolve_effective_route(&state.paths, effective_base_url, switch_state.proxy_mode)
            .await
    };
    let client = state
        .upstream_client_for_route(forward_route, effective_base_url)
        .await;
    let upstream_url = prepared.upstream_url.clone();
    let body_done = BodyDoneSignal::new(true);

    let forward_fut = client
        .request(method, &upstream_url)
        .headers(upstream_headers)
        .body(outbound_bytes)
        .send();

    let resp = tokio::select! {
        res = forward_fut => match res {
            Ok(r) => r,
            Err(err) => {
                return json_error_response(
                    StatusCode::BAD_GATEWAY,
                    &format!("转发第三方套餐上游失败: {err}"),
                );
            }
        },
        () = wait_for_client_disconnect(downstream_tcp, body_done) => {
            return json_error_response(
                StatusCode::REQUEST_TIMEOUT,
                "下游客户端连接已关闭，已取消上游转发",
            );
        }
    };

    let status = StatusCode::from_u16(resp.status().as_u16())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let is_sse = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().starts_with("text/event-stream"));
    let fallback_model = prepared.effective_model.unwrap_or_default();
    let tap_ctx = crate::gateway::UsageTapContext {
        client_id: prepared.target.inbound.client_label,
        plan_id: plan.id.clone(),
        plan_name: plan.name.clone(),
        fallback_model: fallback_model.clone(),
    };
    let paths_for_ledger = state.paths.clone();

    if is_sse {
        let mut builder = copy_response_headers(resp.headers(), Response::builder().status(status));
        if needs_conversion {
            if let Some(hdrs) = builder.headers_mut() {
                hdrs.remove("content-length");
                hdrs.remove("content-encoding");
            }
            let adapter = crate::gateway::DialectSseAdapter::new(
                effective_protocol,
                inbound_dialect,
                fallback_model,
            );
            let converted_stream = DialectConvertingSseStream {
                inner: Box::pin(resp.bytes_stream()),
                adapter,
                acc: Some(crate::gateway::ZeroContentUsageAccumulator::new()),
                meta: Some(tap_ctx),
                status_code: status.as_u16(),
                on_finish: Some(move |ev| record_usage_best_effort(&paths_for_ledger, &ev)),
                _guard: stream_guard,
                finished: false,
            }
            .map(|chunk| chunk.map(Frame::data).map_err(std::io::Error::other));
            let body: ProxyBody = http_body_util::BodyExt::boxed(StreamBody::new(converted_stream));
            return builder.body(body).unwrap_or_else(|_| {
                json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败")
            });
        }

        let tapped = crate::gateway::SseUsageTapStream::new(
            resp.bytes_stream(),
            tap_ctx,
            status.as_u16(),
            move |ev| record_usage_best_effort(&paths_for_ledger, &ev),
        )
        .with_guard(stream_guard)
        .map(|chunk| chunk.map(Frame::data).map_err(std::io::Error::other));
        let body: ProxyBody = http_body_util::BodyExt::boxed(StreamBody::new(tapped));
        return builder.body(body).unwrap_or_else(|_| {
            json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败")
        });
    }

    let resp_headers = resp.headers().clone();
    let bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(err) => {
            return json_error_response(
                StatusCode::BAD_GATEWAY,
                &format!("读取上游响应体失败: {err}"),
            );
        }
    };
    let mut acc = crate::gateway::ZeroContentUsageAccumulator::new();
    acc.observe_complete_json(&bytes);
    record_usage_best_effort(&paths_for_ledger, &acc.finalize(tap_ctx, status.as_u16()));

    let final_bytes = if needs_conversion && status.is_success() {
        crate::gateway::convert_non_stream_response(effective_protocol, inbound_dialect, &bytes)
            .map(Bytes::from)
            .unwrap_or(bytes)
    } else {
        bytes
    };
    let mut builder = copy_response_headers(&resp_headers, Response::builder().status(status));
    if needs_conversion && status.is_success() {
        if let Some(hdrs) = builder.headers_mut() {
            hdrs.remove("content-length");
            hdrs.remove("content-encoding");
            hdrs.remove("content-type");
        }
        builder = builder.header("content-type", "application/json");
    }
    drop(stream_guard);
    builder.body(full_body(final_bytes)).unwrap_or_else(|_| {
        json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败")
    })
}

pub(super) async fn handle_request(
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
            "in_flight_streams": crate::gateway::router::in_flight_stream_count(),
            "idle_ms": crate::gateway::router::gateway_idle_duration().as_millis() as u64,
            "routes": ["antigravity", "codex", "claude", "claude-code", "workbuddy", "claude-code-releases", "cli", "plan"]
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

    let plan_reg = crate::plans::load_plan_registry(&state.paths);
    let has_anthropic_header = req.headers().contains_key("anthropic-version");

    if *req.method() == hyper::Method::GET && (path == "/v1beta/models" || path == "/v1beta/models/")
    {
        if let Some(plan) = plan_reg.resolve_plan_for_app(AppId::Antigravity) {
            if plan.enabled && plan.kind == crate::plan_types::PlanKind::ThirdPartyTokenPlan {
                return Ok(handle_third_party_models_list(
                    state,
                    plan.clone(),
                    ThirdPartyModelsShape::GeminiModels,
                )
                .await);
            }
        }
        return Ok(handle_models_list(state, &path_and_query, req.headers()).await);
    }

    if *req.method() == hyper::Method::GET {
        if let Some(model_id) = parse_gemini_model_info_path(&path) {
            return Ok(handle_model_info(state, &model_id, query.as_deref(), req.headers()).await);
        }
    }

    if *req.method() == hyper::Method::GET && (path == "/codex/models" || path == "/codex/models/")
    {
        if let Some(plan) = plan_reg.resolve_plan_for_app(AppId::Codex) {
            if plan.enabled && plan.kind == crate::plan_types::PlanKind::ThirdPartyTokenPlan {
                return Ok(handle_third_party_models_list(
                    state,
                    plan.clone(),
                    ThirdPartyModelsShape::CodexCatalog,
                )
                .await);
            }
        }
        return Ok(handle_codex_models(state, req.headers()).await);
    }

    let is_codex_v1_models = *req.method() == hyper::Method::GET
        && (path == "/codex-managed/v1/models"
            || path == "/codex-managed/v1/models/"
            || path == "/codex/v1/models"
            || path == "/codex/v1/models/");
    if is_codex_v1_models {
        if let Ok(target) =
            crate::gateway::resolve_gateway_target(&plan_reg, &path_and_query, has_anthropic_header)
        {
            if target.plan.kind == crate::plan_types::PlanKind::ThirdPartyTokenPlan {
                return Ok(handle_third_party_models_list(
                    state,
                    target.plan,
                    ThirdPartyModelsShape::OpenAiData,
                )
                .await);
            }
        }
    }

    let is_claude_models = *req.method() == hyper::Method::GET
        && ((path == "/claude/v1/models"
            || path == "/claude/v1/models/"
            || path == "/claude-code/v1/models"
            || path == "/claude-code/v1/models/")
            || ((path == "/v1/models" || path == "/v1/models/")
                && req.headers().contains_key("anthropic-version")));
    if is_claude_models {
        if let Ok(target) =
            crate::gateway::resolve_gateway_target(&plan_reg, &path_and_query, has_anthropic_header)
        {
            if target.plan.kind == crate::plan_types::PlanKind::ThirdPartyTokenPlan {
                let shape = if path == "/claude/v1/models" || path == "/claude/v1/models/" {
                    ThirdPartyModelsShape::ClaudeWireCatalog
                } else {
                    ThirdPartyModelsShape::OpenAiData
                };
                return Ok(handle_third_party_models_list(
                    state,
                    target.plan,
                    shape,
                )
                .await);
            }
        }
        return Ok(handle_claude_models(state, req.headers()).await);
    }

    if *req.method() == hyper::Method::GET
        && (path.ends_with("/v1/models") || path.ends_with("/v1/models/"))
        && (path.starts_with("/cli/")
            || path.starts_with("/plan/")
            || path.starts_with("/workbuddy/"))
    {
        if let Ok(target) =
            crate::gateway::resolve_gateway_target(&plan_reg, &path_and_query, has_anthropic_header)
        {
            if target.plan.kind == crate::plan_types::PlanKind::ThirdPartyTokenPlan {
                return Ok(handle_third_party_models_list(
                    state,
                    target.plan,
                    ThirdPartyModelsShape::OpenAiData,
                )
                .await);
            }
        }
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
    let mut incoming_body_opt = Some(req.into_body());
    let stream_guard = crate::gateway::InFlightStreamGuard::acquire();

    let resolved_plan =
        crate::gateway::resolve_gateway_target(&plan_reg, &path_and_query, has_anthropic_header);
    if path.starts_with("/plan/") {
        match resolved_plan {
            Ok(target) => {
                let raw_bytes = match incoming_body_opt.take().unwrap().collect().await {
                    Ok(c) => c.to_bytes(),
                    Err(err) => {
                        return Ok(json_error_response(
                            StatusCode::BAD_REQUEST,
                            &format!("读取请求体失败: {err}"),
                        ));
                    }
                };
                return Ok(handle_third_party_plan_request(
                    state,
                    downstream_tcp,
                    method,
                    &path_and_query,
                    &incoming_headers,
                    raw_bytes,
                    &plan_reg,
                    target,
                    stream_guard,
                )
                .await);
            }
            Err(err) => {
                return Ok(json_error_response(StatusCode::NOT_FOUND, &err));
            }
        }
    }

    let mut precollected_codex_fusion_bytes: Option<Bytes> = None;
    if let Ok(target) = resolved_plan {
        if target.plan.kind == crate::plan_types::PlanKind::ThirdPartyTokenPlan {
            let is_codex_fusion_route = (path == "/codex" || path.starts_with("/codex/"))
                && crate::adapters::codex::CodexAdapter::is_fusion_active(&state.paths);
            if is_codex_fusion_route {
                let raw_bytes = match incoming_body_opt.take().unwrap().collect().await {
                    Ok(c) => c.to_bytes(),
                    Err(err) => {
                        return Ok(json_error_response(
                            StatusCode::BAD_REQUEST,
                            &format!("读取请求体失败: {err}"),
                        ));
                    }
                };
                if let Some(rewritten) =
                    strip_tako_model_prefix_for_request(&incoming_headers, &raw_bytes)
                {
                    return Ok(handle_third_party_plan_request(
                        state,
                        downstream_tcp,
                        method,
                        &path_and_query,
                        &incoming_headers,
                        Bytes::from(rewritten),
                        &plan_reg,
                        target,
                        stream_guard,
                    )
                    .await);
                }
                // Unprefixed official ChatGPT model in Fusion mode MUST keep routing to CodexOfficial!
                precollected_codex_fusion_bytes = Some(raw_bytes);
            } else {
                let raw_bytes = match incoming_body_opt.take().unwrap().collect().await {
                    Ok(c) => c.to_bytes(),
                    Err(err) => {
                        return Ok(json_error_response(
                            StatusCode::BAD_REQUEST,
                            &format!("读取请求体失败: {err}"),
                        ));
                    }
                };
                return Ok(handle_third_party_plan_request(
                    state,
                    downstream_tcp,
                    method,
                    &path_and_query,
                    &incoming_headers,
                    raw_bytes,
                    &plan_reg,
                    target,
                    stream_guard,
                )
                .await);
            }
        }
    }

    let switch_state = read_switch_state(&state.paths);
    let base_url = switch_state.normalized_base_url();
    let effective_route =
        network::resolve_effective_route(&state.paths, &base_url, switch_state.proxy_mode).await;
    let bypass_proxy = effective_route.bypass_system_proxy();

    let collect_body = |body: Option<Incoming>| async move {
        match body {
            Some(b) => b
                .collect()
                .await
                .map(|c| c.to_bytes())
                .map_err(|err| {
                    json_error_response(StatusCode::BAD_REQUEST, &format!("读取请求体失败: {err}"))
                }),
            None => Ok(Bytes::new()),
        }
    };

    let passthrough_body = |body: Option<Incoming>| async move {
        let Some(body) = body else {
            return Ok((reqwest::Body::from(Bytes::new()), BodyDoneSignal::new(true)));
        };
        if stream_untouched {
            let signal = BodyDoneSignal::new(false);
            Ok((wrap_incoming_body_stream(body, signal.clone()), signal))
        } else {
            let bytes = collect_body(Some(body)).await?;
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
            let bytes = match collect_body(incoming_body_opt.take()).await {
                Ok(b) => b,
                Err(resp) => return Ok(resp),
            };
            if let Some(decoded) = decode_request_body_for_inspection(&incoming_headers, &bytes) {
                let candidate = strip_tako_model_prefix(decoded.as_ref());
                let inspect_slice = candidate.as_deref().unwrap_or(decoded.as_ref());
                if let Some((byok_target, byok_bytes)) =
                    super::byok_catalog::try_rewrite_byok_request_body(
                        &plan_reg,
                        &path_and_query,
                        has_anthropic_header,
                        inspect_slice,
                    )
                {
                    return Ok(handle_third_party_plan_request(
                        state,
                        downstream_tcp,
                        method,
                        &path_and_query,
                        &incoming_headers,
                        byok_bytes,
                        &plan_reg,
                        byok_target,
                        stream_guard,
                    )
                    .await);
                }
            }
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
                let bytes = match precollected_codex_fusion_bytes.take() {
                    Some(b) => b,
                    None => match collect_body(incoming_body_opt.take()).await {
                        Ok(b) => b,
                        Err(resp) => return Ok(resp),
                    },
                };
                match strip_tako_model_prefix_for_request(&incoming_headers, &bytes) {
                    Some(rewritten) => {
                        if let Some((byok_target, byok_bytes)) =
                            super::byok_catalog::try_rewrite_byok_request_body(
                                &plan_reg,
                                &path_and_query,
                                has_anthropic_header,
                                &rewritten,
                            )
                        {
                            return Ok(handle_third_party_plan_request(
                                state,
                                downstream_tcp,
                                method,
                                &path_and_query,
                                &incoming_headers,
                                byok_bytes,
                                &plan_reg,
                                byok_target,
                                stream_guard,
                            )
                            .await);
                        }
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
            } else if method == Method::POST
                && !crate::plans::active_appended_byok_plans(&plan_reg).is_empty()
            {
                let bytes = match collect_body(incoming_body_opt.take()).await {
                    Ok(b) => b,
                    Err(resp) => return Ok(resp),
                };
                if let Some(decoded) = decode_request_body_for_inspection(&incoming_headers, &bytes)
                {
                    if let Some((byok_target, byok_bytes)) =
                        super::byok_catalog::try_rewrite_byok_request_body(
                            &plan_reg,
                            &path_and_query,
                            has_anthropic_header,
                            decoded.as_ref(),
                        )
                    {
                        return Ok(handle_third_party_plan_request(
                            state,
                            downstream_tcp,
                            method,
                            &path_and_query,
                            &incoming_headers,
                            byok_bytes,
                            &plan_reg,
                            byok_target,
                            stream_guard,
                        )
                        .await);
                    }
                }
                (
                    ClientKind::Codex,
                    stripped,
                    reqwest::Body::from(bytes),
                    BodyDoneSignal::new(true),
                )
            } else {
                let (body, sig) = match passthrough_body(incoming_body_opt.take()).await {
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
                let bytes = match collect_body(incoming_body_opt.take()).await {
                    Ok(b) => b,
                    Err(resp) => return Ok(resp),
                };
                let normalized = Bytes::from(normalize_workbuddy_request_body(&bytes));
                if let Some((byok_target, byok_bytes)) =
                    super::byok_catalog::try_rewrite_byok_request_body(
                        &plan_reg,
                        &path_and_query,
                        has_anthropic_header,
                        &normalized,
                    )
                {
                    return Ok(handle_third_party_plan_request(
                        state,
                        downstream_tcp,
                        method,
                        &path_and_query,
                        &incoming_headers,
                        byok_bytes,
                        &plan_reg,
                        byok_target,
                        stream_guard,
                    )
                    .await);
                }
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
                let (body, sig) = match passthrough_body(incoming_body_opt.take()).await {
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
                let bytes = match collect_body(incoming_body_opt.take()).await {
                    Ok(b) => b,
                    Err(resp) => return Ok(resp),
                };
                let normalized = Bytes::from(normalize_claude_request_body(&bytes));
                if let Some((byok_target, byok_bytes)) =
                    super::byok_catalog::try_rewrite_byok_request_body(
                        &plan_reg,
                        &path_and_query,
                        has_anthropic_header,
                        &normalized,
                    )
                {
                    return Ok(handle_third_party_plan_request(
                        state,
                        downstream_tcp,
                        method,
                        &path_and_query,
                        &incoming_headers,
                        byok_bytes,
                        &plan_reg,
                        byok_target,
                        stream_guard,
                    )
                    .await);
                }
                (
                    ClientKind::Claude,
                    target_pq,
                    reqwest::Body::from(normalized),
                    BodyDoneSignal::new(true),
                )
            } else {
                let (body, sig) = match passthrough_body(incoming_body_opt.take()).await {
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
                let bytes = match collect_body(incoming_body_opt.take()).await {
                    Ok(b) => b,
                    Err(resp) => return Ok(resp),
                };
                let normalized = Bytes::from(normalize_claude_request_body(&bytes));
                if let Some((byok_target, byok_bytes)) =
                    super::byok_catalog::try_rewrite_byok_request_body(
                        &plan_reg,
                        &path_and_query,
                        has_anthropic_header,
                        &normalized,
                    )
                {
                    return Ok(handle_third_party_plan_request(
                        state,
                        downstream_tcp,
                        method,
                        &path_and_query,
                        &incoming_headers,
                        byok_bytes,
                        &plan_reg,
                        byok_target,
                        stream_guard,
                    )
                    .await);
                }
                (
                    ClientKind::Claude,
                    target_pq,
                    reqwest::Body::from(normalized),
                    BodyDoneSignal::new(true),
                )
            } else {
                let (body, sig) = match passthrough_body(incoming_body_opt.take()).await {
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
                let bytes = match collect_body(incoming_body_opt.take()).await {
                    Ok(b) => b,
                    Err(resp) => return Ok(resp),
                };
                let normalized = Bytes::from(normalize_claude_request_body(&bytes));
                if let Some((byok_target, byok_bytes)) =
                    super::byok_catalog::try_rewrite_byok_request_body(
                        &plan_reg,
                        &path_and_query,
                        has_anthropic_header,
                        &normalized,
                    )
                {
                    return Ok(handle_third_party_plan_request(
                        state,
                        downstream_tcp,
                        method,
                        &path_and_query,
                        &incoming_headers,
                        byok_bytes,
                        &plan_reg,
                        byok_target,
                        stream_guard,
                    )
                    .await);
                }
                (
                    ClientKind::Claude,
                    path_and_query,
                    reqwest::Body::from(normalized),
                    BodyDoneSignal::new(true),
                )
            } else {
                let (body, sig) = match passthrough_body(incoming_body_opt.take()).await {
                    Ok(pair) => pair,
                    Err(resp) => return Ok(resp),
                };
                (ClientKind::Claude, path_and_query, body, sig)
            }
        } else {
            if let Some((url_model, action)) = parse_gemini_action_path(&path) {
                if let Some((plan_id, real_model)) =
                    crate::plan_types::decode_byok_wire_model_id(&url_model)
                {
                    let rewritten_pq = match query.as_deref() {
                        Some(q) if !q.is_empty() => {
                            format!("/v1beta/models/{real_model}:{action}?{q}")
                        }
                        _ => format!("/v1beta/models/{real_model}:{action}"),
                    };
                    if let Ok(byok_target) = crate::gateway::resolve_explicit_plan_gateway_target(
                        &plan_reg,
                        &plan_id,
                        &rewritten_pq,
                        has_anthropic_header,
                    ) {
                        let bytes = match collect_body(incoming_body_opt.take()).await {
                            Ok(b) => b,
                            Err(resp) => return Ok(resp),
                        };
                        return Ok(handle_third_party_plan_request(
                            state,
                            downstream_tcp,
                            method,
                            &rewritten_pq,
                            &incoming_headers,
                            bytes,
                            &plan_reg,
                            byok_target,
                            stream_guard,
                        )
                        .await);
                    }
                }
            }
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
                let bytes = match collect_body(incoming_body_opt.take()).await {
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
                let (body, sig) = match passthrough_body(incoming_body_opt.take()).await {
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
    let req_model_hint = outbound_body.as_bytes().and_then(extract_json_model_hint);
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

    let tako_plan_meta = {
        let (cid, pid, pname) = match client_kind {
            ClientKind::CodexOfficial => ("codex", crate::plans::PLAN_ID_OFFICIAL, "官方直连"),
            ClientKind::Codex => ("codex", crate::plans::PLAN_ID_TAKO_DEFAULT, "Tako 按量算力"),
            ClientKind::Claude => ("claude", crate::plans::PLAN_ID_TAKO_DEFAULT, "Tako 按量算力"),
            ClientKind::WorkBuddy => ("workbuddy", crate::plans::PLAN_ID_TAKO_DEFAULT, "Tako 按量算力"),
            ClientKind::Antigravity => ("antigravity", crate::plans::PLAN_ID_TAKO_DEFAULT, "Tako 按量算力"),
        };
        let fallback_model = parse_gemini_action_path(
            target_path_and_query.split('?').next().unwrap_or(""),
        )
        .map(|(m, _)| m)
        .or(req_model_hint)
        .unwrap_or_default();
        crate::gateway::UsageTapContext {
            client_id: cid.to_string(),
            plan_id: pid.to_string(),
            plan_name: pname.to_string(),
            fallback_model,
        }
    };
    let paths_for_ledger = state.paths.clone();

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
            let tapped = crate::gateway::SseUsageTapStream::new(
                rewritten,
                tako_plan_meta,
                status.as_u16(),
                move |ev| record_usage_best_effort(&paths_for_ledger, &ev),
            )
            .with_guard(stream_guard)
            .map(|chunk| chunk.map(Frame::data).map_err(std::io::Error::other));
            let body: ProxyBody = http_body_util::BodyExt::boxed(StreamBody::new(tapped));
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
                    let acc = crate::gateway::ZeroContentUsageAccumulator::new();
                    record_usage_best_effort(
                        &paths_for_ledger,
                        &acc.finalize(tako_plan_meta, status.as_u16()),
                    );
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

    let is_small_json_resp = !is_sse
        && resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.to_ascii_lowercase().contains("application/json"))
        && resp.content_length().map(|n| n <= 4 * 1024 * 1024).unwrap_or(true);
    if is_small_json_resp {
        if let Ok(bytes) = resp.bytes().await {
            let mut acc = crate::gateway::ZeroContentUsageAccumulator::new();
            acc.observe_complete_json(&bytes);
            record_usage_best_effort(
                &paths_for_ledger,
                &acc.finalize(tako_plan_meta, status.as_u16()),
            );
            drop(stream_guard);
            return Ok(builder.body(full_body(bytes)).unwrap_or_else(|_| {
                json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败")
            }));
        }
        return Ok(json_error_response(
            StatusCode::BAD_GATEWAY,
            "读取上游 JSON 响应失败",
        ));
    }

    let tapped = crate::gateway::SseUsageTapStream::new(
        resp.bytes_stream(),
        tako_plan_meta,
        status.as_u16(),
        move |ev| record_usage_best_effort(&paths_for_ledger, &ev),
    )
    .with_guard(stream_guard)
    .map(|chunk| chunk.map(Frame::data).map_err(std::io::Error::other));
    let body: ProxyBody = http_body_util::BodyExt::boxed(StreamBody::new(tapped));
    Ok(builder.body(body).unwrap_or_else(|_| {
        json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败")
    }))
}

pub(super) fn sanitize_claude_code_rel_path(path: &str) -> Option<&str> {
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

pub(super) fn is_semver_like_segment(seg: &str) -> bool {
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
pub(super) fn claude_code_mirror_rel_candidates(rel: &str) -> Vec<String> {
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

pub(super) async fn handle_claude_code_releases_proxy(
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

