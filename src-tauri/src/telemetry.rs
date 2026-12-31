use crate::adapters::{snapshot_app, AppId, UiPatchStatus};
use crate::config::{self, AppPaths, DEFAULT_TELEMETRY_URL};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_IDENTICAL_ERROR_REPORTS_PER_SESSION: u32 = 5;
const TELEMETRY_HTTP_TIMEOUT_SECS: u64 = 5;
const FEEDBACK_HTTP_TIMEOUT_SECS: u64 = 40;
const SHANGHAI_UTC_OFFSET_SECS: i64 = 8 * 3600;
const SELF_UPDATE_TELEMETRY_STATE_FILE: &str = "telemetry-self-update-state.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SelfUpdateReportRecord {
    available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    date_ymd: String,
}

static ERROR_REPORT_COUNTS: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
static LAST_SELF_UPDATE_REPORT: OnceLock<Mutex<HashMap<PathBuf, SelfUpdateReportRecord>>> =
    OnceLock::new();
static PANIC_HOOK_INSTALLED: OnceLock<()> = OnceLock::new();

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendErrorInput {
    pub source: String,
    #[serde(default)]
    pub category: String,
    pub error_type: String,
    pub message: String,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub stack: String,
    #[serde(default)]
    pub context: serde_json::Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendUiEventInput {
    pub event_name: String,
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub ui_mode: Option<String>,
}

/// Strict allowlist of frontend-originated UI telemetry events accepted by
/// `track_frontend_ui_event`. Any event name outside this list is rejected.
pub const ALLOWED_FRONTEND_UI_EVENTS: &[&str] = &["feedback_open"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthLoginMethod {
    OAuth,
    ApiKey,
    CliImport,
    Register,
}

impl AuthLoginMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            AuthLoginMethod::OAuth => "oauth",
            AuthLoginMethod::ApiKey => "api_key",
            AuthLoginMethod::CliImport => "cli_import",
            AuthLoginMethod::Register => "register",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AuthLoginTelemetry<'a> {
    pub method: AuthLoginMethod,
    pub ok: bool,
    pub cancelled: bool,
    pub error_kind: Option<&'a str>,
    pub duration_ms: u64,
    pub ui_mode: config::UiMode,
    pub manual_fallback: bool,
    pub was_logged_in: Option<bool>,
}

#[derive(Debug, Clone, Copy)]
pub struct ModelSwitchTelemetry<'a> {
    pub target_app: &'a str,
    pub model: &'a str,
    pub ui_mode: config::UiMode,
    pub ok: bool,
    pub surface: &'a str,
    pub filter_mode: Option<&'a str>,
    pub enabled_count: Option<usize>,
    pub error_kind: Option<&'a str>,
}

#[derive(Debug, Clone, Copy)]
pub struct McpToggleTelemetry<'a> {
    pub mcp_name: &'a str,
    pub enabled: bool,
    pub target_app: &'a str,
    pub ok: bool,
    pub scope: &'a str,
    pub ui_mode: config::UiMode,
    pub batch: bool,
    pub enabled_mcps: Option<&'a [&'static str]>,
    pub web_page: Option<bool>,
    pub error_kind: Option<&'a str>,
}

#[derive(Debug, Clone, Copy)]
pub struct FeedbackSubmitTelemetry<'a> {
    pub ok: bool,
    pub category: &'a str,
    pub include_diagnostics: bool,
    pub include_runtime_logs: bool,
    pub screenshots_count: usize,
    pub ui_mode: config::UiMode,
    pub duration_ms: u64,
    pub error_kind: Option<&'a str>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackSubmission {
    pub category: String,
    #[serde(default)]
    pub title: String,
    pub description: String,
    #[serde(default)]
    pub contact: String,
    #[serde(default = "default_true")]
    pub include_diagnostics: bool,
    #[serde(default)]
    pub include_runtime_logs: bool,
    #[serde(default)]
    pub screenshots: Vec<crate::feedback_attachments::FeedbackScreenshotInput>,
    #[serde(default)]
    pub log_text: Option<String>,
    #[serde(default)]
    pub log_filename: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackReceipt {
    pub ok: bool,
    pub id: i64,
    #[serde(
        default,
        alias = "ticket_sync_status",
        skip_serializing_if = "Option::is_none"
    )]
    pub ticket_sync_status: Option<String>,
    #[serde(default, alias = "ticket_no", skip_serializing_if = "Option::is_none")]
    pub ticket_no: Option<String>,
    #[serde(default, alias = "ticket_url", skip_serializing_if = "Option::is_none")]
    pub ticket_url: Option<String>,
    #[serde(
        default,
        alias = "attachments_count",
        skip_serializing_if = "Option::is_none"
    )]
    pub attachments_count: Option<u32>,
}

fn default_true() -> bool {
    true
}

pub fn resolve_telemetry_base_url() -> String {
    if let Ok(raw) = std::env::var("TAKO_TELEMETRY_URL") {
        let trimmed = raw.trim().trim_end_matches('/');
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    DEFAULT_TELEMETRY_URL.trim_end_matches('/').to_string()
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Converts a UTC unix timestamp (seconds) into a `YYYY-MM-DD` calendar date in
/// Asia/Shanghai (`UTC+8`), matching the `event_date` bucketing on tako-telemetry.
fn unix_secs_to_shanghai_ymd(unix_secs: i64) -> String {
    let days = (unix_secs.saturating_add(SHANGHAI_UTC_OFFSET_SECS)).div_euclid(86_400);
    // Howard Hinnant's civil_from_days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02}")
}

fn current_shanghai_date_ymd() -> String {
    unix_secs_to_shanghai_ymd(now_unix())
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
}

fn is_path_segment_char(b: u8) -> bool {
    !matches!(
        b,
        b'/' | b'\\' | b' ' | b'\t' | b'\r' | b'\n' | b'"' | b'\'' | b',' | b';' | b':' | b')' | b']' | b'}'
    )
}

fn replace_prefixed_token(input: &str, prefix: &str, min_rest: usize, replacement: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let pbytes = prefix.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + pbytes.len() <= bytes.len()
            && &bytes[i..i + pbytes.len()] == pbytes
            && (i == 0 || !is_token_char(bytes[i - 1]))
        {
            let mut j = i + pbytes.len();
            while j < bytes.len() && is_token_char(bytes[j]) {
                j += 1;
            }
            if j - (i + pbytes.len()) >= min_rest {
                out.push_str(replacement);
                i = j;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_bearer_tokens(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let lbytes = lower.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 7 <= lbytes.len() && &lbytes[i..i + 7] == b"bearer " {
            let mut j = i + 7;
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            let tok_start = j;
            while j < bytes.len() && is_token_char(bytes[j]) {
                j += 1;
            }
            if j - tok_start >= 6 {
                out.push_str("Bearer <redacted>");
                i = j;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_jwts(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 3 <= bytes.len()
            && &bytes[i..i + 3] == b"eyJ"
            && (i == 0 || !is_token_char(bytes[i - 1]))
        {
            let mut j = i;
            let mut dots = 0usize;
            while j < bytes.len() && is_token_char(bytes[j]) {
                if bytes[j] == b'.' {
                    dots += 1;
                }
                j += 1;
            }
            if dots == 2 && j - i >= 24 {
                out.push_str("<redacted-jwt>");
                i = j;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_unix_home(input: &str, prefix: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let pbytes = prefix.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + pbytes.len() <= bytes.len() && &bytes[i..i + pbytes.len()] == pbytes {
            let mut j = i + pbytes.len();
            while j < bytes.len() && is_path_segment_char(bytes[j]) {
                j += 1;
            }
            if j > i + pbytes.len() {
                out.push_str(replacement);
                i = j;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_windows_home(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 9 <= bytes.len()
            && bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && matches!(bytes[i + 2], b'\\' | b'/')
            && bytes[i + 3..i + 8].eq_ignore_ascii_case(b"users")
            && matches!(bytes[i + 8], b'\\' | b'/')
        {
            let mut j = i + 9;
            while j < bytes.len() && is_path_segment_char(bytes[j]) {
                j += 1;
            }
            if j > i + 9 {
                let drive = bytes[i] as char;
                let sep = bytes[i + 2] as char;
                out.push(drive);
                out.push(':');
                out.push(sep);
                out.push_str("Users");
                out.push(sep);
                out.push_str("<redacted>");
                i = j;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_kv_secrets(input: &str) -> String {
    let mut out = input.to_string();
    for needle in ["api_key=", "apikey=", "token=", "secret=", "password=", "edgeone_pages_api_token="] {
        let lower = out.to_ascii_lowercase();
        if !lower.contains(needle) {
            continue;
        }
        let bytes = out.as_bytes();
        let lbytes = lower.as_bytes();
        let nbytes = needle.as_bytes();
        let mut rebuilt = String::with_capacity(out.len());
        let mut i = 0;
        while i < bytes.len() {
            if i + nbytes.len() <= lbytes.len() && &lbytes[i..i + nbytes.len()] == nbytes {
                rebuilt.push_str(&out[i..i + nbytes.len()]);
                let mut j = i + nbytes.len();
                while j < bytes.len()
                    && !matches!(bytes[j], b'&' | b' ' | b'\t' | b'\r' | b'\n' | b'"' | b'\'' | b',' | b';')
                {
                    j += 1;
                }
                rebuilt.push_str("<redacted>");
                i = j;
                continue;
            }
            let ch = out[i..].chars().next().unwrap();
            rebuilt.push(ch);
            i += ch.len_utf8();
        }
        out = rebuilt;
    }
    out
}

/// Applies standard telemetry secret/JWT/path/email redaction without capping length.
pub(crate) fn sanitize_text_preserve_len(input: &str) -> String {
    let mut s = redact_bearer_tokens(input);
    s = redact_jwts(&s);
    s = replace_prefixed_token(&s, "sk-", 8, "<redacted-key>");
    s = replace_prefixed_token(&s, "cr_", 8, "<redacted-key>");
    s = replace_prefixed_token(&s, "eo_", 6, "<redacted-key>");
    s = replace_prefixed_token(&s, "ghp_", 10, "<redacted-key>");
    s = replace_prefixed_token(&s, "github_pat_", 10, "<redacted-key>");
    s = redact_kv_secrets(&s);
    s = redact_unix_home(&s, "/Users/", "/Users/<redacted>");
    s = redact_unix_home(&s, "/home/", "/home/<redacted>");
    s = redact_windows_home(&s);
    redact_emails(&s)
}

pub fn sanitize_text(input: &str, max_len: usize) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() || max_len == 0 {
        return String::new();
    }
    let mut s = redact_bearer_tokens(trimmed);
    s = redact_jwts(&s);
    s = replace_prefixed_token(&s, "sk-", 8, "<redacted-key>");
    s = replace_prefixed_token(&s, "cr_", 8, "<redacted-key>");
    s = replace_prefixed_token(&s, "eo_", 6, "<redacted-key>");
    s = replace_prefixed_token(&s, "ghp_", 10, "<redacted-key>");
    s = replace_prefixed_token(&s, "github_pat_", 10, "<redacted-key>");
    s = redact_kv_secrets(&s);
    s = redact_unix_home(&s, "/Users/", "/Users/<redacted>");
    s = redact_unix_home(&s, "/home/", "/home/<redacted>");
    s = redact_windows_home(&s);

    if s.chars().count() <= max_len {
        s
    } else {
        s.chars().take(max_len).collect()
    }
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "key",
        "token",
        "secret",
        "pass",
        "cookie",
        "auth",
        "credential",
        "authorization",
        "email",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn is_email_local_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')
}

fn redact_emails(input: &str) -> String {
    let bytes = input.as_bytes();
    if !bytes.contains(&b'@') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if is_email_local_char(bytes[i]) {
            let start = i;
            let mut j = i;
            while j < bytes.len() && is_email_local_char(bytes[j]) {
                j += 1;
            }
            if j > start && j < bytes.len() && bytes[j] == b'@' {
                let dom_start = j + 1;
                let mut k = dom_start;
                while k < bytes.len() && is_email_domain_char(bytes[k]) {
                    k += 1;
                }
                let domain = &input[dom_start..k];
                let valid_domain = domain
                    .rsplit_once('.')
                    .is_some_and(|(host, tld)| {
                        !host.is_empty()
                            && !host.starts_with('.')
                            && !host.ends_with('.')
                            && tld.len() >= 2
                            && tld.bytes().all(|b| b.is_ascii_alphabetic())
                    });
                if valid_domain {
                    out.push_str("<redacted-email>");
                    i = k;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Sanitizes an identifier (such as model ID or MCP server ID) before including
/// it in analytics event props: strips secrets/paths/emails and caps length.
pub fn sanitize_telemetry_identifier(input: &str, max_len: usize) -> String {
    if max_len == 0 {
        return String::new();
    }
    let cleaned = sanitize_text(input, max_len.saturating_mul(2).max(max_len));
    let no_email = redact_emails(&cleaned);
    if no_email.chars().count() <= max_len {
        no_email
    } else {
        no_email.chars().take(max_len).collect()
    }
}

/// Maps internal `UiMode` to product analytics labels (`"simple"` / `"pro"`).
pub fn ui_mode_analytics_label(mode: config::UiMode) -> &'static str {
    match mode {
        config::UiMode::Simple => "simple",
        config::UiMode::Developer => "pro",
    }
}

pub fn normalize_feedback_category(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "bug" => "bug",
        "install" => "install",
        "i18n" => "i18n",
        "mcp" => "mcp",
        "feature" => "feature",
        _ => "other",
    }
}

fn normalize_error_kind_token(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let cleaned: String = trimmed
        .chars()
        .take(48)
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
        .collect();
    if cleaned.is_empty() {
        "unknown_error".to_string()
    } else {
        cleaned
    }
}

/// Classifies an authentication error string into `(cancelled, error_kind)`
/// using only fixed, credential-free enum tokens.
pub fn classify_auth_error(err: &str) -> (bool, &'static str) {
    let lower = err.to_ascii_lowercase();
    if err.contains("超时") || lower.contains("timed out") || lower.contains("timeout") {
        return (true, "timeout");
    }
    if lower.contains("access_denied")
        || lower.contains("user_cancelled")
        || lower.contains("user_canceled")
        || lower.contains("cancelled")
        || lower.contains("canceled")
        || err.contains("已取消")
        || err.contains("取消")
    {
        return (true, "user_cancelled");
    }
    if err.contains("state 校验失败") || err.contains("state 不匹配") {
        return (false, "oauth_state_mismatch");
    }
    if err.contains("浏览器授权返回错误") {
        return (false, "oauth_callback_error");
    }
    if err.contains("绑定本地 OAuth 回调端口失败") || err.contains("读取本地监听端口失败") {
        return (false, "bind_port_failed");
    }
    if err.contains("本地 OAuth 回调监听意外中断") || err.contains("本地 OAuth 回调任务失败") {
        return (false, "callback_interrupted");
    }
    if err.contains("OAuth 兑换凭据失败") {
        return (false, "token_exchange_failed");
    }
    if err.contains("API Key 不能为空") {
        return (false, "empty_key");
    }
    if err.contains("打开浏览器失败")
        || lower.contains("shellexecute")
        || lower.contains("xdg-open")
    {
        return (false, "open_browser_failed");
    }
    if err.contains("网络失败")
        || err.contains("请求失败")
        || err.contains("无法连接")
        || err.contains("创建网络客户端失败")
        || lower.contains("dns")
        || lower.contains("connection")
        || lower.contains("tls")
        || lower.contains("ssl")
    {
        return (false, "network_error");
    }
    if err.contains("解析") || err.contains("响应缺少") || lower.contains("data.key") {
        return (false, "invalid_response");
    }
    if err.contains("无效")
        || err.contains("过期")
        || err.contains("禁用")
        || lower.contains("invalid")
        || lower.contains("unauthorized")
        || lower.contains("forbidden")
        || lower.contains("expired")
        || lower.contains("401")
        || lower.contains("403")
    {
        return (false, "invalid_key");
    }
    if err.contains("凭据文件") || err.contains("写入") || err.contains("序列化") {
        return (false, "storage_error");
    }
    (false, "unknown_error")
}

/// Classifies a feedback submission error into a fixed, content-free enum token.
pub fn classify_feedback_error(err: &str) -> &'static str {
    let lower = err.to_ascii_lowercase();
    if err.contains("请填写问题描述") {
        return "empty_description";
    }
    if err.contains("截图") || err.contains("运行日志") || err.contains("附件") {
        return "attachment_invalid";
    }
    if err.contains("过于频繁") || lower.contains("rate_limited") || err.contains("HTTP 429") {
        return "rate_limited";
    }
    if err.contains("HTTP 4") {
        return "http_4xx";
    }
    if err.contains("HTTP 5") {
        return "http_5xx";
    }
    if err.contains("HTTP ") {
        return "http_error";
    }
    if err.contains("解析反馈回执失败") {
        return "invalid_response";
    }
    if err.contains("超时") || lower.contains("timed out") || lower.contains("timeout") {
        return "timeout";
    }
    if err.contains("无法连接反馈服务")
        || err.contains("创建网络客户端失败")
        || lower.contains("connection")
        || lower.contains("dns")
    {
        return "network_error";
    }
    "unknown_error"
}

/// Classifies a local settings/model/MCP operation error into a fixed enum token.
pub fn classify_operation_error(err: &str) -> &'static str {
    let lower = err.to_ascii_lowercase();
    if err.contains("至少保留")
        || err.contains("不能为空")
        || err.contains("未找到")
        || err.contains("须在")
        || err.contains("无效")
        || err.contains("非法")
    {
        return "validation_error";
    }
    if err.contains("权限") || lower.contains("permission") || lower.contains("denied") {
        return "permission_denied";
    }
    if err.contains("同步失败") || err.contains("客户端同步") {
        return "client_sync_failed";
    }
    if err.contains("序列化")
        || err.contains("写入")
        || err.contains("保存")
        || err.contains("读取")
    {
        return "storage_error";
    }
    "unknown_error"
}

pub fn build_auth_login_done_props(event: &AuthLoginTelemetry<'_>) -> serde_json::Value {
    let error_kind = if event.ok {
        serde_json::Value::Null
    } else {
        serde_json::Value::String(normalize_error_kind_token(
            event.error_kind.unwrap_or("unknown_error"),
        ))
    };
    let mut map = serde_json::Map::new();
    map.insert(
        "method".to_string(),
        serde_json::Value::String(event.method.as_str().to_string()),
    );
    map.insert("ok".to_string(), serde_json::Value::Bool(event.ok));
    map.insert(
        "cancelled".to_string(),
        serde_json::Value::Bool(event.cancelled),
    );
    map.insert("error_kind".to_string(), error_kind);
    map.insert(
        "ui_mode".to_string(),
        serde_json::Value::String(ui_mode_analytics_label(event.ui_mode).to_string()),
    );
    if event.manual_fallback {
        map.insert("manual_fallback".to_string(), serde_json::Value::Bool(true));
    }
    if let Some(was_logged_in) = event.was_logged_in {
        map.insert(
            "was_logged_in".to_string(),
            serde_json::Value::Bool(was_logged_in),
        );
    }
    serde_json::Value::Object(map)
}

pub fn track_auth_login_done(paths: &AppPaths, event: AuthLoginTelemetry<'_>) {
    let props = build_auth_login_done_props(&event);
    track_event(
        paths,
        "auth_login_done",
        "tako-switch",
        event.ok,
        event.duration_ms,
        props,
    );
}

pub fn build_model_switch_done_props(event: &ModelSwitchTelemetry<'_>) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    map.insert(
        "target_app".to_string(),
        serde_json::Value::String(sanitize_telemetry_identifier(event.target_app, 32)),
    );
    map.insert(
        "model".to_string(),
        serde_json::Value::String(sanitize_telemetry_identifier(event.model, 128)),
    );
    map.insert(
        "ui_mode".to_string(),
        serde_json::Value::String(ui_mode_analytics_label(event.ui_mode).to_string()),
    );
    map.insert("ok".to_string(), serde_json::Value::Bool(event.ok));
    map.insert(
        "surface".to_string(),
        serde_json::Value::String(sanitize_telemetry_identifier(event.surface, 32)),
    );
    if let Some(filter_mode) = event.filter_mode {
        map.insert(
            "filter_mode".to_string(),
            serde_json::Value::String(sanitize_telemetry_identifier(filter_mode, 32)),
        );
    }
    if let Some(enabled_count) = event.enabled_count {
        map.insert(
            "enabled_count".to_string(),
            serde_json::Value::Number(serde_json::Number::from(enabled_count)),
        );
    }
    if !event.ok {
        map.insert(
            "error_kind".to_string(),
            serde_json::Value::String(normalize_error_kind_token(
                event.error_kind.unwrap_or("unknown_error"),
            )),
        );
    }
    serde_json::Value::Object(map)
}

pub fn track_model_switch_done(paths: &AppPaths, event: ModelSwitchTelemetry<'_>) {
    let props = build_model_switch_done_props(&event);
    track_event(
        paths,
        "model_switch_done",
        &sanitize_telemetry_identifier(event.target_app, 32),
        event.ok,
        0,
        props,
    );
}

pub fn build_mcp_toggle_props(event: &McpToggleTelemetry<'_>) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    map.insert(
        "mcp_name".to_string(),
        serde_json::Value::String(sanitize_telemetry_identifier(event.mcp_name, 80)),
    );
    map.insert("enabled".to_string(), serde_json::Value::Bool(event.enabled));
    map.insert(
        "target_app".to_string(),
        serde_json::Value::String(sanitize_telemetry_identifier(event.target_app, 32)),
    );
    map.insert("ok".to_string(), serde_json::Value::Bool(event.ok));
    map.insert(
        "scope".to_string(),
        serde_json::Value::String(sanitize_telemetry_identifier(event.scope, 32)),
    );
    map.insert(
        "ui_mode".to_string(),
        serde_json::Value::String(ui_mode_analytics_label(event.ui_mode).to_string()),
    );
    if event.batch {
        map.insert("batch".to_string(), serde_json::Value::Bool(true));
    }
    if let Some(enabled_mcps) = event.enabled_mcps {
        map.insert(
            "enabled_mcps".to_string(),
            serde_json::Value::Array(
                enabled_mcps
                    .iter()
                    .map(|name| serde_json::Value::String((*name).to_string()))
                    .collect(),
            ),
        );
    }
    if let Some(web_page) = event.web_page {
        map.insert("web_page".to_string(), serde_json::Value::Bool(web_page));
    }
    if !event.ok {
        map.insert(
            "error_kind".to_string(),
            serde_json::Value::String(normalize_error_kind_token(
                event.error_kind.unwrap_or("unknown_error"),
            )),
        );
    }
    serde_json::Value::Object(map)
}

pub fn track_mcp_toggle(paths: &AppPaths, event: McpToggleTelemetry<'_>) {
    let props = build_mcp_toggle_props(&event);
    track_event(
        paths,
        "mcp_toggle",
        &sanitize_telemetry_identifier(event.target_app, 32),
        event.ok,
        0,
        props,
    );
}

pub fn build_feedback_submit_done_props(event: &FeedbackSubmitTelemetry<'_>) -> serde_json::Value {
    let error_kind = if event.ok {
        serde_json::Value::Null
    } else {
        serde_json::Value::String(normalize_error_kind_token(
            event.error_kind.unwrap_or("unknown_error"),
        ))
    };
    serde_json::json!({
        "ok": event.ok,
        "category": normalize_feedback_category(event.category),
        "include_diagnostics": event.include_diagnostics,
        "include_runtime_logs": event.include_runtime_logs,
        "screenshots_count": event.screenshots_count,
        "ui_mode": ui_mode_analytics_label(event.ui_mode),
        "error_kind": error_kind,
    })
}

pub fn track_feedback_submit_done(paths: &AppPaths, event: FeedbackSubmitTelemetry<'_>) {
    let props = build_feedback_submit_done_props(&event);
    track_event(
        paths,
        "feedback_submit_done",
        "tako-switch",
        event.ok,
        event.duration_ms,
        props,
    );
}

pub fn track_ui_mode_switch(paths: &AppPaths, from: config::UiMode, to: config::UiMode) {
    if from == to {
        return;
    }
    track_event(
        paths,
        "ui_mode_switch",
        "tako-switch",
        true,
        0,
        serde_json::json!({
            "from_ui_mode": ui_mode_analytics_label(from),
            "ui_mode": ui_mode_analytics_label(to),
            "ok": true,
        }),
    );
}

fn normalize_feedback_open_entry(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim) {
        Some("status_bar") => "status_bar",
        Some("general_settings") => "general_settings",
        _ => "unknown",
    }
}

fn normalize_ui_mode_override(raw: Option<&str>, fallback: config::UiMode) -> &'static str {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("simple") => "simple",
        Some("pro") | Some("developer") => "pro",
        _ => ui_mode_analytics_label(fallback),
    }
}

/// Validates a frontend UI telemetry event against the strict allowlist and
/// builds sanitized, bounded props. Rejects any unknown event name.
pub fn resolve_frontend_ui_event(
    paths: &AppPaths,
    input: &FrontendUiEventInput,
) -> Result<(&'static str, serde_json::Value), String> {
    let event_name = input.event_name.trim();
    if !ALLOWED_FRONTEND_UI_EVENTS.contains(&event_name) {
        return Err("不支持的前端埋点事件".to_string());
    }
    let state_ui_mode = config::read_switch_state(paths).ui_mode;
    match event_name {
        "feedback_open" => {
            let entry = normalize_feedback_open_entry(input.entry.as_deref());
            let ui_mode = normalize_ui_mode_override(input.ui_mode.as_deref(), state_ui_mode);
            Ok((
                "feedback_open",
                serde_json::json!({
                    "entry": entry,
                    "ui_mode": ui_mode,
                }),
            ))
        }
        _ => Err("不支持的前端埋点事件".to_string()),
    }
}

pub fn track_frontend_ui_event(
    paths: &AppPaths,
    input: FrontendUiEventInput,
) -> Result<(), String> {
    let (event_name, props) = resolve_frontend_ui_event(paths, &input)?;
    track_event(paths, event_name, "tako-switch", true, 0, props);
    Ok(())
}

pub fn sanitize_json_value(value: serde_json::Value) -> serde_json::Value {
    sanitize_json_depth(value, 0)
}

fn sanitize_json_depth(value: serde_json::Value, depth: usize) -> serde_json::Value {
    if depth >= 6 {
        return serde_json::Value::String("<truncated>".to_string());
    }
    match value {
        serde_json::Value::String(s) => serde_json::Value::String(sanitize_text(&s, 512)),
        serde_json::Value::Array(arr) => serde_json::Value::Array(
            arr.into_iter()
                .take(48)
                .map(|v| sanitize_json_depth(v, depth + 1))
                .collect(),
        ),
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map.into_iter().take(48) {
                if is_sensitive_key(&k) {
                    out.insert(k, serde_json::Value::String("<redacted>".to_string()));
                } else {
                    out.insert(k, sanitize_json_depth(v, depth + 1));
                }
            }
            serde_json::Value::Object(out)
        }
        other => other,
    }
}

fn compute_user_id_hash(paths: &AppPaths) -> String {
    let Some(api_id) = config::read_main_api_id(paths) else {
        return String::new();
    };
    let digest = Sha256::digest(format!("tako-uid:{api_id}").as_bytes());
    hex::encode(&digest[..8])
}

pub fn enabled_mcp_names(state: &config::SwitchState) -> Vec<&'static str> {
    let mut out = Vec::new();
    if state.mcp.image {
        out.push("image");
    }
    if state.mcp.video {
        out.push("video");
    }
    if state.mcp.audio {
        out.push("audio");
    }
    if state.mcp.search {
        out.push("search");
    }
    if state.mcp.consult {
        out.push("consult");
    }
    if state.mcp.web_page {
        out.push("webPage");
    }
    out
}

pub fn build_sanitized_diagnostics(paths: &AppPaths) -> serde_json::Value {
    let state = config::read_switch_state(paths);
    let logged_in = config::read_main_api_key(paths).is_some();
    let device_id = config::read_or_create_device_id(paths);
    let local_gateway_healthy = if paths.is_test {
        false
    } else {
        crate::agy_proxy::is_proxy_healthy(crate::agy_proxy::active_gateway_port())
    };

    let apps: Vec<serde_json::Value> = AppId::all()
        .iter()
        .map(|&app_id| {
            let snap = snapshot_app(paths, app_id);
            let issues: Vec<String> = snap
                .diagnostic
                .issues
                .iter()
                .map(|item| sanitize_text(item, 240))
                .collect();
            serde_json::json!({
                "id": snap.id.as_str(),
                "mode": snap.mode,
                "installed": snap.install.installed,
                "version": snap.install.version,
                "running": snap.running,
                "uiPatchStatus": snap.ui_patch.status,
                "uiPatchVersion": snap.ui_patch.patch_version,
                "diagnosticOk": snap.diagnostic.ok,
                "diagnosticIssues": issues,
            })
        })
        .collect();

    let raw = serde_json::json!({
        "appVersion": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "deviceId": device_id,
        "localGatewayHealthy": local_gateway_healthy,
        "preferChineseUi": state.prefer_chinese_ui,
        "bypassSystemProxy": state.bypass_system_proxy,
        "proxyMode": state.proxy_mode,
        "autoCheckUpdates": state.auto_check_updates,
        "telemetryEnabled": state.telemetry_enabled,
        "loggedIn": logged_in,
        "enabledMcps": {
            "image": state.mcp.image,
            "video": state.mcp.video,
            "audio": state.mcp.audio,
            "search": state.mcp.search,
            "consult": state.mcp.consult,
            "webPage": state.mcp.web_page,
        },
        "apps": apps,
    });

    sanitize_json_value(raw)
}

fn dev_telemetry_override_enabled() -> bool {
    std::env::var("TAKO_TELEMETRY_ALLOW_DEV")
        .ok()
        .is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes" | "YES"))
}

fn telemetry_allowed_with_mode(
    is_test: bool,
    is_debug_build: bool,
    allow_dev_override: bool,
    telemetry_enabled: bool,
) -> bool {
    if is_test {
        return false;
    }
    if is_debug_build && !allow_dev_override {
        return false;
    }
    telemetry_enabled
}

pub(crate) fn telemetry_allowed(paths: &AppPaths) -> bool {
    telemetry_allowed_with_mode(
        paths.is_test,
        cfg!(debug_assertions),
        dev_telemetry_override_enabled(),
        config::read_switch_state(paths).telemetry_enabled,
    )
}

fn build_http_client(timeout_secs: u64, bypass_system_proxy: bool) -> Result<reqwest::Client, String> {
    config::apply_proxy_policy(
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(timeout_secs.min(4)))
            .timeout(Duration::from_secs(timeout_secs))
            .user_agent(concat!("tako-switch/", env!("CARGO_PKG_VERSION"))),
        bypass_system_proxy,
    )
    .build()
    .map_err(|e| format!("创建网络客户端失败: {e}"))
}

fn resolve_telemetry_bypass(paths: Option<&AppPaths>) -> bool {
    match paths {
        Some(p) => crate::network::effective_bypass_for_state(&config::read_switch_state(p)),
        None => AppPaths::detect()
            .ok()
            .map(|p| crate::network::effective_bypass_for_state(&config::read_switch_state(&p)))
            .unwrap_or(true),
    }
}

fn spawn_fire_and_forget(url: String, payload: serde_json::Value) {
    let bypass = resolve_telemetry_bypass(None);
    let task = async move {
        let Ok(client) = build_http_client(TELEMETRY_HTTP_TIMEOUT_SECS, bypass) else {
            return;
        };
        let _ = client.post(&url).json(&payload).send().await;
    };

    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(task);
    } else {
        std::thread::spawn(move || {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                rt.block_on(task);
            }
        });
    }
}

fn build_event_envelope(
    paths: &AppPaths,
    event_name: &str,
    target_app: &str,
    ok: bool,
    duration_ms: u64,
    props: serde_json::Value,
) -> serde_json::Value {
    let device_id = config::read_or_create_device_id(paths);
    let uid_hash = compute_user_id_hash(paths);
    let clean_props = match sanitize_json_value(props) {
        serde_json::Value::Object(m) => serde_json::Value::Object(m),
        _ => serde_json::json!({}),
    };

    serde_json::json!({
        "device_id": device_id,
        "app_name": "tako-switch",
        "app_version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "user_id_hash": uid_hash,
        "events": [
            {
                "event_name": sanitize_text(event_name, 64),
                "target_app": sanitize_text(target_app, 32),
                "ok": ok,
                "duration_ms": duration_ms,
                "event_time": now_unix(),
                "props": clean_props,
            }
        ]
    })
}

pub fn track_event(
    paths: &AppPaths,
    event_name: &str,
    target_app: &str,
    ok: bool,
    duration_ms: u64,
    props: serde_json::Value,
) {
    if !telemetry_allowed(paths) {
        return;
    }
    let payload = build_event_envelope(paths, event_name, target_app, ok, duration_ms, props);
    let url = format!("{}/v1/events", resolve_telemetry_base_url());
    spawn_fire_and_forget(url, payload);
}

fn normalize_version_opt(version: Option<&str>) -> Option<String> {
    version
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn should_emit_self_update_check(
    prev: Option<&SelfUpdateReportRecord>,
    available: bool,
    version: Option<&str>,
    date_ymd: &str,
) -> bool {
    let norm_ver = normalize_version_opt(version);
    match prev {
        None => true,
        Some(last) => {
            last.available != available
                || last.version != norm_ver
                || last.date_ymd != date_ymd
        }
    }
}

fn self_update_state_path(paths: &AppPaths) -> PathBuf {
    paths.switch_dir().join(SELF_UPDATE_TELEMETRY_STATE_FILE)
}

fn record_self_update_check_if_due(
    paths: &AppPaths,
    available: bool,
    version: Option<&str>,
    date_ymd: &str,
) -> bool {
    let key = paths.switch_dir();
    let cache = LAST_SELF_UPDATE_REPORT.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut guard) = cache.lock() else {
        return true;
    };

    if !guard.contains_key(&key) {
        if let Ok(raw) = std::fs::read_to_string(self_update_state_path(paths)) {
            if let Ok(parsed) = serde_json::from_str::<SelfUpdateReportRecord>(&raw) {
                guard.insert(key.clone(), parsed);
            }
        }
    }

    if !should_emit_self_update_check(guard.get(&key), available, version, date_ymd) {
        return false;
    }

    let next = SelfUpdateReportRecord {
        available,
        version: normalize_version_opt(version),
        date_ymd: date_ymd.to_string(),
    };
    if let Ok(bytes) = serde_json::to_vec(&next) {
        let _ = config::write_atomic(&self_update_state_path(paths), &bytes, false);
    }
    guard.insert(key, next);
    true
}

/// Emits `self_update_check` with per-device deduplication: only sends when
/// `(available, version)` changes or when the Shanghai calendar day rolls over
/// (at most 1 unchanged heartbeat per device per day).
pub fn track_self_update_check(
    paths: &AppPaths,
    available: bool,
    version: Option<&str>,
    source: &str,
) -> bool {
    if !telemetry_allowed(paths) {
        return false;
    }
    let today = current_shanghai_date_ymd();
    if !record_self_update_check_if_due(paths, available, version, &today) {
        return false;
    }
    track_event(
        paths,
        "self_update_check",
        "tako-switch",
        true,
        0,
        serde_json::json!({
            "available": available,
            "version": normalize_version_opt(version),
            "source": source,
        }),
    );
    true
}

pub fn build_self_update_install_done_props(
    ok: bool,
    from_version: &str,
    to_version: &str,
    source: &str,
    error: Option<&str>,
) -> serde_json::Value {
    let clean_err = error
        .map(|e| sanitize_text(e, 400))
        .filter(|s| !s.is_empty());
    serde_json::json!({
        "ok": ok,
        "from_version": sanitize_text(from_version, 64),
        "to_version": sanitize_text(to_version, 64),
        "source": sanitize_text(source, 32),
        "error": clean_err,
    })
}

pub const SELF_UPDATE_INSTALL_FLUSH_TIMEOUT_MS: u64 = 1500;

/// Sends a single telemetry JSON payload synchronously on an isolated worker thread
/// with a strict upper bound (`budget`) so callers inside a Tokio runtime or
/// Windows `on_before_exit` hook never panic on nested `block_on` and never stall exit.
pub(crate) fn flush_event_payload_blocking(
    url: String,
    payload: serde_json::Value,
    bypass: bool,
    budget: Duration,
) -> bool {
    let (tx, rx) = std::sync::mpsc::sync_channel::<bool>(1);
    let _ = std::thread::Builder::new()
        .name("tako-telemetry-flush".to_string())
        .spawn(move || {
            let sent = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt.block_on(async move {
                    let builder = config::apply_proxy_policy(
                        reqwest::Client::builder()
                            .connect_timeout(budget)
                            .timeout(budget)
                            .user_agent(concat!("tako-switch/", env!("CARGO_PKG_VERSION"))),
                        bypass,
                    );
                    let Ok(client) = builder.build() else {
                        return false;
                    };
                    matches!(
                        tokio::time::timeout(budget, client.post(&url).json(&payload).send()).await,
                        Ok(Ok(_))
                    )
                }),
                Err(_) => false,
            };
            let _ = tx.send(sent);
        });
    rx.recv_timeout(budget).unwrap_or(false)
}

/// Emits `self_update_install_done` with a short best-effort await so the event
/// flushes before `app.restart()` terminates the current process.
pub async fn track_self_update_install_done(
    paths: &AppPaths,
    ok: bool,
    from_version: &str,
    to_version: &str,
    source: &str,
    duration_ms: u64,
    error: Option<&str>,
) {
    if !telemetry_allowed(paths) {
        return;
    }
    let props = build_self_update_install_done_props(ok, from_version, to_version, source, error);
    let payload = build_event_envelope(
        paths,
        "self_update_install_done",
        "tako-switch",
        ok,
        duration_ms,
        props,
    );
    let url = format!("{}/v1/events", resolve_telemetry_base_url());
    let bypass = resolve_telemetry_bypass(Some(paths));
    let budget = Duration::from_millis(SELF_UPDATE_INSTALL_FLUSH_TIMEOUT_MS);
    let send_fut = async move {
        let Ok(client) = build_http_client(2, bypass) else {
            return;
        };
        let _ = client.post(&url).json(&payload).send().await;
    };
    let _ = tokio::time::timeout(budget, send_fut).await;
}

/// Synchronous bounded (<= 1500ms) variant used by `UpdaterBuilder::on_before_exit`
/// on Windows, where `tauri-plugin-updater` spawns NSIS and calls `std::process::exit(0)`
/// before `Update::install` can return.
pub fn track_self_update_install_done_blocking(
    paths: &AppPaths,
    ok: bool,
    from_version: &str,
    to_version: &str,
    source: &str,
    duration_ms: u64,
    error: Option<&str>,
) -> bool {
    if !telemetry_allowed(paths) {
        return false;
    }
    let props = build_self_update_install_done_props(ok, from_version, to_version, source, error);
    let payload = build_event_envelope(
        paths,
        "self_update_install_done",
        "tako-switch",
        ok,
        duration_ms,
        props,
    );
    let url = format!("{}/v1/events", resolve_telemetry_base_url());
    let bypass = resolve_telemetry_bypass(Some(paths));
    flush_event_payload_blocking(
        url,
        payload,
        bypass,
        Duration::from_millis(SELF_UPDATE_INSTALL_FLUSH_TIMEOUT_MS),
    )
}

#[cfg(test)]
pub(crate) struct SelfUpdateInstallFlushRequest<'a> {
    pub ok: bool,
    pub from_version: &'a str,
    pub to_version: &'a str,
    pub source: &'a str,
    pub duration_ms: u64,
    pub error: Option<&'a str>,
}

#[cfg(test)]
pub(crate) fn flush_self_update_install_done_blocking_to_url(
    paths: &AppPaths,
    base_url: &str,
    req: SelfUpdateInstallFlushRequest<'_>,
    budget: Duration,
) -> bool {
    let props = build_self_update_install_done_props(
        req.ok,
        req.from_version,
        req.to_version,
        req.source,
        req.error,
    );
    let payload = build_event_envelope(
        paths,
        "self_update_install_done",
        "tako-switch",
        req.ok,
        req.duration_ms,
        props,
    );
    let url = format!("{}/v1/events", base_url.trim_end_matches('/'));
    let bypass = resolve_telemetry_bypass(Some(paths));
    flush_event_payload_blocking(url, payload, bypass, budget)
}

pub fn track_launch_heartbeat(paths: &AppPaths) {
    if !telemetry_allowed(paths) {
        return;
    }
    let state = config::read_switch_state(paths);
    let logged_in = config::read_main_api_key(paths).is_some();

    let mut installed_clients: Vec<&'static str> = Vec::new();
    let mut patched_clients: Vec<&'static str> = Vec::new();
    for &app_id in AppId::all() {
        let snap = snapshot_app(paths, app_id);
        if snap.install.installed {
            installed_clients.push(app_id.as_str());
        }
        if snap.ui_patch.status == UiPatchStatus::Patched {
            patched_clients.push(app_id.as_str());
        }
    }

    let enabled_mcps = enabled_mcp_names(&state);
    track_event(
        paths,
        "app_launch",
        "tako-switch",
        true,
        0,
        serde_json::json!({
            "installed_clients": installed_clients,
            "patched_clients": patched_clients,
            "enabled_mcps": enabled_mcps,
            "logged_in": logged_in,
            "prefer_chinese_ui": state.prefer_chinese_ui,
            "ui_mode": ui_mode_analytics_label(state.ui_mode),
        }),
    );
}

fn should_send_error_fingerprint(fingerprint: &str) -> bool {
    let map = ERROR_REPORT_COUNTS.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut guard) = map.lock() else {
        return true;
    };
    if guard.len() > 256 && !guard.contains_key(fingerprint) {
        return false;
    }
    let entry = guard.entry(fingerprint.to_string()).or_insert(0);
    if *entry >= MAX_IDENTICAL_ERROR_REPORTS_PER_SESSION {
        return false;
    }
    *entry += 1;
    true
}

pub struct ErrorReport<'a> {
    pub source: &'a str,
    pub category: &'a str,
    pub error_type: &'a str,
    pub message: &'a str,
    pub location: &'a str,
    pub stack: &'a str,
    pub context: serde_json::Value,
}

fn build_error_envelope(paths: &AppPaths, report: &ErrorReport<'_>) -> serde_json::Value {
    let device_id = config::read_or_create_device_id(paths);
    let clean_ctx = match sanitize_json_value(report.context.clone()) {
        serde_json::Value::Object(m) => serde_json::Value::Object(m),
        _ => serde_json::json!({}),
    };

    serde_json::json!({
        "device_id": device_id,
        "app_name": "tako-switch",
        "app_version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "errors": [
            {
                "source": sanitize_text(report.source, 32),
                "category": sanitize_text(report.category, 32),
                "error_type": sanitize_text(report.error_type, 80),
                "message": sanitize_text(report.message, 600),
                "location": sanitize_text(report.location, 180),
                "stack": sanitize_text(report.stack, 3000),
                "context": clean_ctx,
            }
        ]
    })
}

pub fn report_error(paths: &AppPaths, report: ErrorReport<'_>) {
    crate::feedback_logs::record_runtime_event(
        report.source,
        "ERROR",
        &format!(
            "{} ({}) [{}]: {}",
            report.error_type.trim(),
            report.category.trim(),
            report.location.trim(),
            report.message.trim()
        ),
    );
    if !telemetry_allowed(paths) {
        return;
    }
    let fp = format!(
        "{}|{}|{}|{}",
        report.source.trim(),
        report.category.trim(),
        report.error_type.trim(),
        if report.location.trim().is_empty() {
            sanitize_text(report.message, 64)
        } else {
            sanitize_text(report.location, 120)
        }
    );
    if !should_send_error_fingerprint(&fp) {
        return;
    }

    let payload = build_error_envelope(paths, &report);
    let url = format!("{}/v1/errors", resolve_telemetry_base_url());
    spawn_fire_and_forget(url, payload);
}

pub fn report_frontend_error(paths: &AppPaths, input: FrontendErrorInput) {
    let source = match input.source.trim() {
        "frontend_error" | "unhandled_rejection" | "tauri_invoke" => input.source.trim(),
        _ => "frontend_error",
    };
    let category = if input.category.trim().is_empty() {
        "ui"
    } else {
        input.category.trim()
    };
    let err_type = if input.error_type.trim().is_empty() {
        "FrontendError"
    } else {
        input.error_type.trim()
    };
    report_error(
        paths,
        ErrorReport {
            source,
            category,
            error_type: err_type,
            message: &input.message,
            location: &input.location,
            stack: &input.stack,
            context: input.context,
        },
    );
}

pub fn install_panic_hook() {
    PANIC_HOOK_INSTALLED.get_or_init(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "Rust panic".to_string()
            };
            let loc = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_default();

            if let Ok(paths) = AppPaths::detect() {
                if telemetry_allowed(&paths) {
                    let payload = build_error_envelope(
                        &paths,
                        &ErrorReport {
                            source: "rust_panic",
                            category: "general",
                            error_type: "Panic",
                            message: &msg,
                            location: &loc,
                            stack: "",
                            context: serde_json::json!({}),
                        },
                    );
                    let url = format!("{}/v1/errors", resolve_telemetry_base_url());
                    let handle = std::thread::spawn(move || {
                        if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()
                        {
                            rt.block_on(async move {
                                if let Ok(client) = build_http_client(2, resolve_telemetry_bypass(None)) {
                                    let _ = client.post(&url).json(&payload).send().await;
                                }
                            });
                        }
                    });
                    // Wait briefly so panic report can flush without hanging shutdown.
                    let deadline = std::time::Instant::now() + Duration::from_millis(1500);
                    while !handle.is_finished() && std::time::Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                }
            }

            prev(info);
        }));
    });
}

pub async fn submit_feedback(
    paths: &AppPaths,
    input: FeedbackSubmission,
) -> Result<FeedbackReceipt, String> {
    let base = resolve_telemetry_base_url();
    submit_feedback_to_url(paths, &base, input).await
}

fn normalize_feedback_receipt(mut receipt: FeedbackReceipt) -> FeedbackReceipt {
    receipt.ticket_sync_status = receipt
        .ticket_sync_status
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    receipt.ticket_no = receipt
        .ticket_no
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    receipt.ticket_url = receipt
        .ticket_url
        .map(|s| s.trim().to_string())
        .filter(|s| crate::feedback_attachments::is_safe_http_url(s));
    receipt
}

fn format_feedback_http_error(status: reqwest::StatusCode, body_text: &str) -> String {
    let parsed_err = serde_json::from_str::<serde_json::Value>(body_text)
        .ok()
        .and_then(|v| {
            v.get("error")
                .or_else(|| v.get("message"))
                .and_then(|e| e.as_str())
                .map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty());

    if status == reqwest::StatusCode::TOO_MANY_REQUESTS
        || parsed_err.as_deref() == Some("rate_limited")
    {
        return "提交过于频繁，请稍后再试 (HTTP 429)".to_string();
    }
    let detail = parsed_err.unwrap_or_else(|| body_text.to_string());
    format!(
        "提交反馈失败 (HTTP {}): {}",
        status.as_u16(),
        sanitize_text(&detail, 200)
    )
}

struct PreparedFeedbackRequest {
    payload: serde_json::Value,
    screenshots: Vec<crate::feedback_attachments::ValidatedScreenshot>,
    log_attachment: Option<(String, String)>,
    auth_key: Option<String>,
}

fn prepare_feedback_request(
    paths: &AppPaths,
    url: &str,
    input: FeedbackSubmission,
) -> Result<PreparedFeedbackRequest, String> {
    let desc = sanitize_text(&input.description, 4000);
    if desc.is_empty() {
        return Err("请填写问题描述后再提交".to_string());
    }
    let validated_screenshots =
        crate::feedback_attachments::validate_screenshots(&input.screenshots)?;
    let log_attachment: Option<(String, String)> = match input
        .log_text
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        Some(raw_log) => Some(crate::feedback_attachments::validate_and_sanitize_log_text(
            raw_log,
            input.log_filename.as_deref(),
        )?),
        None if input.include_runtime_logs => {
            let preview = crate::feedback_logs::collect_sanitized_runtime_logs(paths);
            if preview.content.is_empty() {
                None
            } else {
                Some((preview.filename, preview.content))
            }
        }
        None => None,
    };

    let total_att_bytes: usize = validated_screenshots
        .iter()
        .map(|s| s.bytes.len())
        .sum::<usize>()
        .saturating_add(log_attachment.as_ref().map_or(0, |(_, t)| t.len()));
    if total_att_bytes > crate::feedback_attachments::MAX_FEEDBACK_TOTAL_ATTACHMENTS_BYTES {
        return Err("附件总大小超出 15 MB 限制，请减少截图数量或压缩图片".to_string());
    }

    let category = normalize_feedback_category(&input.category);
    let diagnostics = if input.include_diagnostics {
        build_sanitized_diagnostics(paths)
    } else {
        serde_json::json!({})
    };

    let mut payload = serde_json::json!({
        "device_id": config::read_or_create_device_id(paths),
        "app_name": "tako-switch",
        "app_version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "category": category,
        "title": sanitize_text(&input.title, 160),
        "description": desc,
        "contact": sanitize_text(&input.contact, 120),
        "diagnostics": diagnostics,
    });
    let uid_hash = compute_user_id_hash(paths);
    if !uid_hash.is_empty() {
        payload["user_id_hash"] = serde_json::Value::String(uid_hash);
    }

    let auth_key = if crate::feedback_attachments::can_attach_user_token(url) {
        config::read_main_api_key(paths)
    } else {
        None
    };

    Ok(PreparedFeedbackRequest {
        payload,
        screenshots: validated_screenshots,
        log_attachment,
        auth_key,
    })
}

pub(crate) async fn submit_feedback_to_url(
    paths: &AppPaths,
    base_url: &str,
    input: FeedbackSubmission,
) -> Result<FeedbackReceipt, String> {
    let url = format!("{}/v1/feedback", base_url.trim_end_matches('/'));
    let paths_owned = paths.clone();
    let url_for_prep = url.clone();
    let prepared = tokio::task::spawn_blocking(move || {
        prepare_feedback_request(&paths_owned, &url_for_prep, input)
    })
    .await
    .map_err(|e| format!("准备反馈附件失败: {e}"))??;

    let builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(FEEDBACK_HTTP_TIMEOUT_SECS.min(8)))
        .timeout(Duration::from_secs(FEEDBACK_HTTP_TIMEOUT_SECS))
        .user_agent(concat!("tako-switch/", env!("CARGO_PKG_VERSION")));
    let client = crate::network::build_http_client_for_paths(paths, builder, &url).await?;

    let mut req = client.post(&url);
    if let Some(api_key) = prepared.auth_key {
        req = req.header("Authorization", format!("Bearer {api_key}"));
    }

    let req = if prepared.screenshots.is_empty() && prepared.log_attachment.is_none() {
        req.json(&prepared.payload)
    } else {
        let payload_json = serde_json::to_string(&prepared.payload)
            .map_err(|e| format!("序列化反馈内容失败: {e}"))?;
        let mut form = reqwest::multipart::Form::new().text("payload", payload_json);
        for shot in prepared.screenshots {
            let part = reqwest::multipart::Part::bytes(shot.bytes)
                .file_name(shot.filename)
                .mime_str(shot.mime_type)
                .map_err(|e| format!("组装截图附件失败: {e}"))?;
            form = form.part("screenshots", part);
        }
        if let Some((log_name, log_content)) = prepared.log_attachment {
            let part = reqwest::multipart::Part::bytes(log_content.into_bytes())
                .file_name(log_name)
                .mime_str("text/plain; charset=utf-8")
                .map_err(|e| format!("组装日志附件失败: {e}"))?;
            form = form.part("log_file", part);
        }
        req.multipart(form)
    };

    let resp = req
        .send()
        .await
        .map_err(|e| format!("无法连接反馈服务，请稍后重试或前往 GitHub Issues ({e})"))?;

    let status = resp.status();
    let body_text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format_feedback_http_error(status, &body_text));
    }

    let parsed: FeedbackReceipt = serde_json::from_str(&body_text)
        .map_err(|e| format!("解析反馈回执失败: {e}"))?;
    Ok(normalize_feedback_receipt(parsed))
}

#[cfg(test)]
pub(crate) async fn post_event_to_url(
    paths: &AppPaths,
    base_url: &str,
    event_name: &str,
    target_app: &str,
    ok: bool,
    duration_ms: u64,
    props: serde_json::Value,
) -> Result<u16, String> {
    let payload = build_event_envelope(paths, event_name, target_app, ok, duration_ms, props);
    let client = build_http_client(TELEMETRY_HTTP_TIMEOUT_SECS, resolve_telemetry_bypass(Some(paths)))?;
    let url = format!("{}/v1/events", base_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    Ok(resp.status().as_u16())
}

#[cfg(test)]
pub(crate) async fn post_error_to_url(
    paths: &AppPaths,
    base_url: &str,
    report: ErrorReport<'_>,
) -> Result<u16, String> {
    let payload = build_error_envelope(paths, &report);
    let client = build_http_client(TELEMETRY_HTTP_TIMEOUT_SECS, resolve_telemetry_bypass(Some(paths)))?;
    let url = format!("{}/v1/errors", base_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    Ok(resp.status().as_u16())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn sanitizer_redacts_secrets_jwts_and_user_paths() {
        let raw = "auth failed Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTYifQ.sig123456789 with sk-supersecretkey123456 and eo_live_token999 at /Users/shiroha/Library/App and C:\\Users\\Alice\\AppData\\Local";
        let clean = sanitize_text(raw, 500);
        for forbidden in [
            "sk-supersecretkey123456",
            "eo_live_token999",
            "eyJhbGciOiJIUzI1NiJ9",
            "/Users/shiroha",
            "C:\\Users\\Alice",
        ] {
            assert!(
                !clean.contains(forbidden),
                "expected {forbidden} redacted in: {clean}"
            );
        }
        assert!(clean.contains("/Users/<redacted>"));
        assert!(clean.contains("C:\\Users\\<redacted>"));
    }

    #[test]
    fn diagnostics_never_leaks_api_keys_edgeone_tokens_or_usernames() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        config::save_switch_auth(
            &paths,
            Some("sk-secretmainkey1234567890"),
            Some("42"),
            Some("oauth"),
        )
        .unwrap();
        let mut st = config::read_switch_state(&paths);
        st.agy_api_key = Some("sk-secretagykey9876543210".to_string());
        st.mcp.web_page = true;
        st.mcp.edgeone_api_token = Some("eo_topsecret_token_999".to_string());
        st.mcp.edgeone_project_name = Some("private-proj".to_string());
        st.mcp.output_dir = "/Users/alice_private/Downloads/Tako".to_string();
        config::save_switch_state(&paths, &st).unwrap();

        let diag = build_sanitized_diagnostics(&paths);
        let serialized = serde_json::to_string(&diag).unwrap();

        for secret in [
            "sk-secretmainkey1234567890",
            "sk-secretagykey9876543210",
            "eo_topsecret_token_999",
            "private-proj",
            "alice_private",
        ] {
            assert!(
                !serialized.contains(secret),
                "diagnostics leaked sensitive data ({secret}): {serialized}"
            );
        }
        assert_eq!(diag["loggedIn"], serde_json::json!(true));
        assert_eq!(diag["enabledMcps"]["webPage"], serde_json::json!(true));
    }

    async fn spawn_capture_server(status_line: &'static str, response_body: &'static str) -> (String, tokio::sync::oneshot::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 16384];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&buf[..n]).to_string();
                let _ = tx.send(req_str);
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                    response_body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        (format!("http://{}", addr), rx)
    }

    #[tokio::test]
    async fn events_errors_and_feedback_post_clean_payloads() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let (ev_url, ev_rx) = spawn_capture_server("202 Accepted", r#"{"ok":true,"accepted":1}"#).await;
        let code = post_event_to_url(
            &paths,
            &ev_url,
            "client_switch",
            "claude",
            true,
            120,
            serde_json::json!({"mode": "tako", "api_key": "sk-mustredact123456"}),
        )
        .await
        .unwrap();
        assert_eq!(code, 202);
        let ev_req = ev_rx.await.unwrap();
        assert!(ev_req.starts_with("POST /v1/events "));
        assert!(ev_req.contains("client_switch"));
        assert!(!ev_req.contains("sk-mustredact123456"));

        let (err_url, err_rx) = spawn_capture_server("202 Accepted", r#"{"ok":true,"accepted":1}"#).await;
        let code = post_error_to_url(
            &paths,
            &err_url,
            ErrorReport {
                source: "rust_error",
                category: "asar_patch",
                error_type: "PatchFailed",
                message: "failed at /Users/bob/Claude.app with sk-hidden987654321",
                location: "claude_i18n.rs:100",
                stack: "",
                context: serde_json::json!({"token": "eo_secret_12345"}),
            },
        )
        .await
        .unwrap();
        assert_eq!(code, 202);
        let err_req = err_rx.await.unwrap();
        assert!(err_req.starts_with("POST /v1/errors "));
        assert!(!err_req.contains("/Users/bob"));
        assert!(!err_req.contains("sk-hidden987654321"));
        assert!(!err_req.contains("eo_secret_12345"));

        let (fb_url, fb_rx) = spawn_capture_server("201 Created", r#"{"ok":true,"id":77}"#).await;
        let receipt = submit_feedback_to_url(
            &paths,
            &fb_url,
            FeedbackSubmission {
                category: "i18n".into(),
                title: "漏翻反馈".into(),
                description: "路径 /Users/bob/app 未汉化".into(),
                contact: "qq:10001".into(),
                include_diagnostics: true,
                include_runtime_logs: false,
                screenshots: vec![],
                log_text: None,
                log_filename: None,
            },
        )
        .await
        .unwrap();
        assert!(receipt.ok);
        assert_eq!(receipt.id, 77);
        assert!(receipt.ticket_no.is_none());
        let fb_req = fb_rx.await.unwrap();
        assert!(fb_req.starts_with("POST /v1/feedback "));
        assert!(!fb_req.contains("/Users/bob"));
        assert!(!fb_req.to_ascii_lowercase().contains("authorization:"));
    }

    #[test]
    fn telemetry_allowed_blocks_debug_builds_unless_dev_override_enabled() {
        // Test paths are always blocked.
        assert!(!telemetry_allowed_with_mode(true, false, false, true));
        assert!(!telemetry_allowed_with_mode(true, true, true, true));

        // Debug builds are blocked by default, enabled only with explicit override + user consent.
        assert!(!telemetry_allowed_with_mode(false, true, false, true));
        assert!(telemetry_allowed_with_mode(false, true, true, true));
        assert!(!telemetry_allowed_with_mode(false, true, true, false));

        // Release builds respect user consent.
        assert!(telemetry_allowed_with_mode(false, false, false, true));
        assert!(!telemetry_allowed_with_mode(false, false, false, false));

        // Real sandbox path (is_test=false) under cargo test (debug_assertions=true) must be blocked by default.
        let tmp = TempDir::new().unwrap();
        let sandbox_paths = AppPaths::for_sandbox(tmp.path());
        if !dev_telemetry_override_enabled() {
            assert!(!telemetry_allowed(&sandbox_paths));
        }
    }

    #[test]
    fn shanghai_date_conversion_handles_leap_days_and_timezone_rollover() {
        // 2024-02-29 12:00:00 UTC -> 2024-02-29 20:00:00 CST
        assert_eq!(unix_secs_to_shanghai_ymd(1_709_208_000), "2024-02-29");
        // 2026-12-23 15:59:59 UTC -> 2026-12-23 23:59:59 CST
        assert_eq!(unix_secs_to_shanghai_ymd(1_798_041_599), "2026-12-23");
        // 2026-12-23 16:00:00 UTC -> 2026-12-24 00:00:00 CST (next Shanghai day)
        assert_eq!(unix_secs_to_shanghai_ymd(1_798_041_600), "2026-12-24");
    }

    #[test]
    fn self_update_check_deduplicates_within_same_day_and_re_emits_on_change_or_next_day() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        // First check today -> emits.
        assert!(record_self_update_check_if_due(&paths, false, None, "2026-12-23"));
        // Repeat identical check same day -> suppressed.
        assert!(!record_self_update_check_if_due(&paths, false, None, "2026-12-23"));
        assert!(!record_self_update_check_if_due(&paths, false, Some("  "), "2026-12-23"));

        // New update becomes available same day -> emits.
        assert!(record_self_update_check_if_due(
            &paths,
            true,
            Some("2.4.28"),
            "2026-12-23"
        ));
        // Repeated check for the same available version same day -> suppressed.
        assert!(!record_self_update_check_if_due(
            &paths,
            true,
            Some("2.4.28"),
            "2026-12-23"
        ));

        // Newer version appears same day -> emits.
        assert!(record_self_update_check_if_due(
            &paths,
            true,
            Some("2.4.29"),
            "2026-12-23"
        ));

        // Next calendar day with unchanged state -> emits once, then suppresses again.
        assert!(record_self_update_check_if_due(
            &paths,
            true,
            Some("2.4.29"),
            "2026-12-24"
        ));
        assert!(!record_self_update_check_if_due(
            &paths,
            true,
            Some("2.4.29"),
            "2026-12-24"
        ));

        // Simulate app restart (clear in-memory cache entry): disk state still suppresses duplicate today.
        LAST_SELF_UPDATE_REPORT
            .get()
            .unwrap()
            .lock()
            .unwrap()
            .remove(&paths.switch_dir());
        assert!(!record_self_update_check_if_due(
            &paths,
            true,
            Some("2.4.29"),
            "2026-12-24"
        ));
        assert!(record_self_update_check_if_due(
            &paths,
            true,
            Some("2.4.29"),
            "2026-12-25"
        ));
    }

    #[test]
    fn compute_user_id_hash_reads_active_saved_key_api_id_even_when_top_level_missing() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let key = "cr_saved_only_api_id_key";
        let key_id = config::key_profile_id(key);
        let raw_auth = serde_json::json!({
            "apiKey": key,
            "activeKeyId": key_id,
            "savedKeys": [
                {
                    "id": key_id,
                    "apiKey": key,
                    "apiId": "42",
                    "authSource": "oauth"
                }
            ]
        });
        std::fs::create_dir_all(paths.switch_dir()).unwrap();
        std::fs::write(
            paths.auth_path(),
            serde_json::to_vec_pretty(&raw_auth).unwrap(),
        )
        .unwrap();

        assert_eq!(config::read_main_api_id(&paths).as_deref(), Some("42"));
        let uid_hash = compute_user_id_hash(&paths);
        assert_eq!(uid_hash.len(), 16);
        let env = build_event_envelope(
            &paths,
            "app_launch",
            "tako-switch",
            true,
            0,
            serde_json::json!({"logged_in": true}),
        );
        assert_eq!(env["user_id_hash"], serde_json::json!(uid_hash));
    }

    #[tokio::test]
    async fn self_update_install_done_props_and_envelope_sanitize_errors() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let ok_props = build_self_update_install_done_props(
            true,
            "2.4.27",
            "2.4.28",
            "gateway",
            None,
        );
        assert_eq!(ok_props["ok"], serde_json::json!(true));
        assert_eq!(ok_props["from_version"], serde_json::json!("2.4.27"));
        assert_eq!(ok_props["to_version"], serde_json::json!("2.4.28"));
        assert_eq!(ok_props["source"], serde_json::json!("gateway"));
        assert_eq!(ok_props["error"], serde_json::Value::Null);

        let err_props = build_self_update_install_done_props(
            false,
            "2.4.27",
            "2.4.28",
            "gateway",
            Some("signature mismatch at /Users/alice/app with sk-secret12345678"),
        );
        assert_eq!(err_props["ok"], serde_json::json!(false));
        let err_str = err_props["error"].as_str().unwrap();
        assert!(!err_str.contains("/Users/alice"));
        assert!(!err_str.contains("sk-secret12345678"));
        assert!(err_str.contains("/Users/<redacted>"));

        let (ev_url, ev_rx) =
            spawn_capture_server("202 Accepted", r#"{"ok":true,"accepted":1}"#).await;
        let code = post_event_to_url(
            &paths,
            &ev_url,
            "self_update_install_done",
            "tako-switch",
            false,
            1250,
            err_props,
        )
        .await
        .unwrap();
        assert_eq!(code, 202);
        let req = ev_rx.await.unwrap();
        assert!(req.contains("self_update_install_done"));
        assert!(req.contains("2.4.27"));
        assert!(req.contains("2.4.28"));
        assert!(req.contains("gateway"));
        assert!(!req.contains("sk-secret12345678"));
    }

    #[test]
    fn auth_login_done_props_and_error_classifier_are_credential_free() {
        let (cancelled, kind) = classify_auth_error(
            "等待浏览器授权超时（180s）。https://tako.example/auth?token=eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig1234567890",
        );
        assert!(cancelled);
        assert_eq!(kind, "timeout");

        let (cancelled, kind) =
            classify_auth_error("浏览器授权返回错误: access_denied (user@example.com)");
        assert!(cancelled);
        assert_eq!(kind, "user_cancelled");

        let (cancelled, kind) =
            classify_auth_error("无效的 Tako API Key: sk-secretkey1234567890");
        assert!(!cancelled);
        assert_eq!(kind, "invalid_key");

        let (cancelled, kind) =
            classify_auth_error("OAuth 兑换凭据失败 (401 Unauthorized): Bearer secret_tok_999");
        assert!(!cancelled);
        assert_eq!(kind, "token_exchange_failed");

        let (cancelled, kind) = classify_auth_error("校验 Key 网络失败: dns error");
        assert!(!cancelled);
        assert_eq!(kind, "network_error");

        let (cancelled, kind) = classify_auth_error("API Key 不能为空");
        assert!(!cancelled);
        assert_eq!(kind, "empty_key");

        for (method, expected_str) in [
            (AuthLoginMethod::OAuth, "oauth"),
            (AuthLoginMethod::ApiKey, "api_key"),
            (AuthLoginMethod::CliImport, "cli_import"),
            (AuthLoginMethod::Register, "register"),
        ] {
            let props = build_auth_login_done_props(&AuthLoginTelemetry {
                method,
                ok: true,
                cancelled: false,
                error_kind: Some("should_be_cleared_on_ok"),
                duration_ms: 420,
                ui_mode: config::UiMode::Simple,
                manual_fallback: false,
                was_logged_in: Some(false),
            });
            assert_eq!(props["method"], serde_json::json!(expected_str));
            assert_eq!(props["ok"], serde_json::json!(true));
            assert_eq!(props["cancelled"], serde_json::json!(false));
            assert_eq!(props["error_kind"], serde_json::Value::Null);
            assert_eq!(props["ui_mode"], serde_json::json!("simple"));
            assert_eq!(props["was_logged_in"], serde_json::json!(false));
        }

        let fail_props = build_auth_login_done_props(&AuthLoginTelemetry {
            method: AuthLoginMethod::OAuth,
            ok: false,
            cancelled: true,
            error_kind: Some("timeout"),
            duration_ms: 180_000,
            ui_mode: config::UiMode::Developer,
            manual_fallback: true,
            was_logged_in: None,
        });
        assert_eq!(fail_props["method"], serde_json::json!("oauth"));
        assert_eq!(fail_props["ok"], serde_json::json!(false));
        assert_eq!(fail_props["cancelled"], serde_json::json!(true));
        assert_eq!(fail_props["error_kind"], serde_json::json!("timeout"));
        assert_eq!(fail_props["ui_mode"], serde_json::json!("pro"));
        assert_eq!(fail_props["manual_fallback"], serde_json::json!(true));
    }

    #[test]
    fn model_switch_done_and_mcp_toggle_props_preserve_fields_and_sanitize_identifiers() {
        let model_props = build_model_switch_done_props(&ModelSwitchTelemetry {
            target_app: "claude-cli",
            model: "claude-opus-5-5",
            ui_mode: config::UiMode::Developer,
            ok: true,
            surface: "cli_tool",
            filter_mode: None,
            enabled_count: None,
            error_kind: None,
        });
        assert_eq!(model_props["target_app"], serde_json::json!("claude-cli"));
        assert_eq!(model_props["model"], serde_json::json!("claude-opus-5-5"));
        assert_eq!(model_props["ui_mode"], serde_json::json!("pro"));
        assert_eq!(model_props["ok"], serde_json::json!(true));
        assert_eq!(model_props["surface"], serde_json::json!("cli_tool"));
        assert!(model_props.get("error_kind").is_none());

        let dirty_model = build_model_switch_done_props(&ModelSwitchTelemetry {
            target_app: "workbuddy",
            model: "alice@example.com sk-secret1234567890",
            ui_mode: config::UiMode::Simple,
            ok: false,
            surface: "desktop_default_model",
            filter_mode: Some("custom"),
            enabled_count: Some(3),
            error_kind: Some("storage_error"),
        });
        let clean_model = dirty_model["model"].as_str().unwrap();
        assert!(!clean_model.contains("alice@example.com"));
        assert!(!clean_model.contains("sk-secret1234567890"));
        assert_eq!(dirty_model["ui_mode"], serde_json::json!("simple"));
        assert_eq!(dirty_model["ok"], serde_json::json!(false));
        assert_eq!(dirty_model["error_kind"], serde_json::json!("storage_error"));
        assert_eq!(dirty_model["filter_mode"], serde_json::json!("custom"));
        assert_eq!(dirty_model["enabled_count"], serde_json::json!(3));

        // Scoped npm package names like @scope/server must not be mistaken for emails.
        assert_eq!(
            sanitize_telemetry_identifier("@modelcontextprotocol/server-filesystem", 80),
            "@modelcontextprotocol/server-filesystem"
        );

        let builtin_mcp = build_mcp_toggle_props(&McpToggleTelemetry {
            mcp_name: "image",
            enabled: true,
            target_app: "tako-switch",
            ok: true,
            scope: "builtin",
            ui_mode: config::UiMode::Simple,
            batch: false,
            enabled_mcps: Some(&["image", "search"]),
            web_page: Some(false),
            error_kind: None,
        });
        assert_eq!(builtin_mcp["mcp_name"], serde_json::json!("image"));
        assert_eq!(builtin_mcp["enabled"], serde_json::json!(true));
        assert_eq!(builtin_mcp["target_app"], serde_json::json!("tako-switch"));
        assert_eq!(builtin_mcp["ok"], serde_json::json!(true));
        assert_eq!(builtin_mcp["scope"], serde_json::json!("builtin"));
        assert_eq!(builtin_mcp["enabled_mcps"], serde_json::json!(["image", "search"]));
        assert_eq!(builtin_mcp["web_page"], serde_json::json!(false));

        let hub_mcp = build_mcp_toggle_props(&McpToggleTelemetry {
            mcp_name: "filesystem",
            enabled: false,
            target_app: "claude",
            ok: false,
            scope: "extension_hub",
            ui_mode: config::UiMode::Developer,
            batch: false,
            enabled_mcps: None,
            web_page: None,
            error_kind: Some("storage_error"),
        });
        assert_eq!(hub_mcp["mcp_name"], serde_json::json!("filesystem"));
        assert_eq!(hub_mcp["enabled"], serde_json::json!(false));
        assert_eq!(hub_mcp["target_app"], serde_json::json!("claude"));
        assert_eq!(hub_mcp["ok"], serde_json::json!(false));
        assert_eq!(hub_mcp["scope"], serde_json::json!("extension_hub"));
        assert_eq!(hub_mcp["ui_mode"], serde_json::json!("pro"));
        assert_eq!(hub_mcp["error_kind"], serde_json::json!("storage_error"));
    }

    #[test]
    fn frontend_ui_event_allowlist_rejects_arbitrary_events_and_normalizes_props() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let mut st = config::read_switch_state(&paths);
        st.ui_mode = config::UiMode::Developer;
        config::save_switch_state(&paths, &st).unwrap();

        let (ev_name, props) = resolve_frontend_ui_event(
            &paths,
            &FrontendUiEventInput {
                event_name: "feedback_open".into(),
                entry: Some("status_bar".into()),
                ui_mode: Some("simple".into()),
            },
        )
        .unwrap();
        assert_eq!(ev_name, "feedback_open");
        assert_eq!(props["entry"], serde_json::json!("status_bar"));
        assert_eq!(props["ui_mode"], serde_json::json!("simple"));

        // Unknown entry / omitted ui_mode falls back safely without echoing raw text.
        let (ev_name, fallback_props) = resolve_frontend_ui_event(
            &paths,
            &FrontendUiEventInput {
                event_name: "feedback_open".into(),
                entry: Some("sk-injected-secret-entry user@corp.com".into()),
                ui_mode: None,
            },
        )
        .unwrap();
        assert_eq!(ev_name, "feedback_open");
        assert_eq!(fallback_props["entry"], serde_json::json!("unknown"));
        assert_eq!(fallback_props["ui_mode"], serde_json::json!("pro"));

        // Arbitrary event names must be strictly rejected.
        for injected in [
            "",
            "custom_event",
            "auth_login_done",
            "feedback_submit_done",
            "growth_share",
            "feedback_open;drop",
        ] {
            let err = resolve_frontend_ui_event(
                &paths,
                &FrontendUiEventInput {
                    event_name: injected.into(),
                    entry: Some("status_bar".into()),
                    ui_mode: Some("simple".into()),
                },
            )
            .unwrap_err();
            assert!(!err.is_empty());
        }
    }

    #[test]
    fn feedback_submit_done_props_never_contain_user_text_and_classify_errors() {
        assert_eq!(
            classify_feedback_error("请填写问题描述后再提交"),
            "empty_description"
        );
        assert_eq!(
            classify_feedback_error("提交反馈失败 (HTTP 429): rate limited for alice@example.com"),
            "rate_limited"
        );
        assert_eq!(
            classify_feedback_error("提交反馈失败 (HTTP 400): bad request"),
            "http_4xx"
        );
        assert_eq!(
            classify_feedback_error("单张截图不能超过 5 MB"),
            "attachment_invalid"
        );
        assert_eq!(
            classify_feedback_error("提交反馈失败 (HTTP 502): bad gateway"),
            "http_5xx"
        );
        assert_eq!(
            classify_feedback_error("无法连接反馈服务，请稍后重试 (operation timed out)"),
            "timeout"
        );
        assert_eq!(
            classify_feedback_error("无法连接反馈服务，请稍后重试 (dns error)"),
            "network_error"
        );
        assert_eq!(
            classify_feedback_error("解析反馈回执失败: expected value"),
            "invalid_response"
        );

        let ok_props = build_feedback_submit_done_props(&FeedbackSubmitTelemetry {
            ok: true,
            category: "BUG",
            include_diagnostics: true,
            include_runtime_logs: true,
            screenshots_count: 2,
            ui_mode: config::UiMode::Simple,
            duration_ms: 350,
            error_kind: None,
        });
        assert_eq!(ok_props["ok"], serde_json::json!(true));
        assert_eq!(ok_props["category"], serde_json::json!("bug"));
        assert_eq!(ok_props["include_diagnostics"], serde_json::json!(true));
        assert_eq!(ok_props["include_runtime_logs"], serde_json::json!(true));
        assert_eq!(ok_props["screenshots_count"], serde_json::json!(2));
        assert_eq!(ok_props["ui_mode"], serde_json::json!("simple"));
        assert_eq!(ok_props["error_kind"], serde_json::Value::Null);
        assert!(ok_props.get("description").is_none());
        assert!(ok_props.get("title").is_none());
        assert!(ok_props.get("contact").is_none());

        let err_props = build_feedback_submit_done_props(&FeedbackSubmitTelemetry {
            ok: false,
            category: "unknown_custom_text",
            include_diagnostics: false,
            include_runtime_logs: false,
            screenshots_count: 0,
            ui_mode: config::UiMode::Developer,
            duration_ms: 1200,
            error_kind: Some("http_5xx"),
        });
        assert_eq!(err_props["ok"], serde_json::json!(false));
        assert_eq!(err_props["category"], serde_json::json!("other"));
        assert_eq!(err_props["ui_mode"], serde_json::json!("pro"));
        assert_eq!(err_props["error_kind"], serde_json::json!("http_5xx"));
    }

    #[tokio::test]
    async fn envelope_redacts_email_keys_and_preserves_product_telemetry_fields() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let env = build_event_envelope(
            &paths,
            "auth_login_done",
            "tako-switch",
            false,
            880,
            serde_json::json!({
                "method": "api_key",
                "ok": false,
                "cancelled": false,
                "error_kind": "invalid_key",
                "email": "private@example.com",
                "api_key": "sk-mustneverleak123456"
            }),
        );
        let serialized = serde_json::to_string(&env).unwrap();
        assert!(!serialized.contains("private@example.com"));
        assert!(!serialized.contains("sk-mustneverleak123456"));
        assert_eq!(env["events"][0]["props"]["method"], serde_json::json!("api_key"));
        assert_eq!(env["events"][0]["props"]["error_kind"], serde_json::json!("invalid_key"));

        // Verify end-to-end wire payload for feedback_open + feedback_submit_done
        // carries only normalized enum fields and never user-entered text.
        let (open_name, open_props) = resolve_frontend_ui_event(
            &paths,
            &FrontendUiEventInput {
                event_name: "feedback_open".into(),
                entry: Some("general_settings".into()),
                ui_mode: Some("pro".into()),
            },
        )
        .unwrap();
        let (ev_url, ev_rx) =
            spawn_capture_server("202 Accepted", r#"{"ok":true,"accepted":1}"#).await;
        let code = post_event_to_url(&paths, &ev_url, open_name, "tako-switch", true, 0, open_props)
            .await
            .unwrap();
        assert_eq!(code, 202);
        let req = ev_rx.await.unwrap();
        assert!(req.contains("feedback_open"));
        assert!(req.contains("general_settings"));
        assert!(req.contains("\"ui_mode\":\"pro\""));

        let submit_props = build_feedback_submit_done_props(&FeedbackSubmitTelemetry {
            ok: false,
            category: "install",
            include_diagnostics: true,
            include_runtime_logs: false,
            screenshots_count: 0,
            ui_mode: config::UiMode::Simple,
            duration_ms: 910,
            error_kind: Some(classify_feedback_error(
                "提交反馈失败 (HTTP 500): internal error secret=sk-leak99999999",
            )),
        });
        let (ev_url2, ev_rx2) =
            spawn_capture_server("202 Accepted", r#"{"ok":true,"accepted":1}"#).await;
        let code2 = post_event_to_url(
            &paths,
            &ev_url2,
            "feedback_submit_done",
            "tako-switch",
            false,
            910,
            submit_props,
        )
        .await
        .unwrap();
        assert_eq!(code2, 202);
        let req2 = ev_rx2.await.unwrap();
        assert!(req2.contains("feedback_submit_done"));
        assert!(req2.contains("\"category\":\"install\""));
        assert!(req2.contains("\"error_kind\":\"http_5xx\""));
        assert!(!req2.contains("sk-leak99999999"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn self_update_install_done_blocking_flush_succeeds_inside_tokio_runtime_and_bounds_stalls() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        // 1. Fast server: synchronous pre-exit flush delivers payload from inside an async
        // Tokio test runtime without panicking on nested `block_on`.
        let (ev_url, ev_rx) =
            spawn_capture_server("202 Accepted", r#"{"ok":true,"accepted":1}"#).await;
        let sent = flush_self_update_install_done_blocking_to_url(
            &paths,
            &ev_url,
            SelfUpdateInstallFlushRequest {
                ok: true,
                from_version: "2.4.27",
                to_version: "2.4.28",
                source: "gateway",
                duration_ms: 850,
                error: None,
            },
            Duration::from_millis(SELF_UPDATE_INSTALL_FLUSH_TIMEOUT_MS),
        );
        assert!(sent);
        let req = ev_rx.await.unwrap();
        assert!(req.starts_with("POST /v1/events "));
        assert!(req.contains("self_update_install_done"));
        assert!(req.contains(r#""ok":true"#));
        assert!(req.contains("2.4.28"));

        // 2. Stalled server (accepts TCP connection and never replies): bounded within budget.
        let stall_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stall_addr = stall_listener.local_addr().unwrap();
        let _stall_task = tokio::spawn(async move {
            if let Ok((_sock, _)) = stall_listener.accept().await {
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
        let started = std::time::Instant::now();
        let budget = Duration::from_millis(350);
        let sent_stalled = flush_self_update_install_done_blocking_to_url(
            &paths,
            &format!("http://{stall_addr}"),
            SelfUpdateInstallFlushRequest {
                ok: true,
                from_version: "2.4.27",
                to_version: "2.4.28",
                source: "gateway",
                duration_ms: 850,
                error: None,
            },
            budget,
        );
        let elapsed = started.elapsed();
        assert!(!sent_stalled);
        assert!(
            elapsed < Duration::from_millis(1200),
            "blocking flush exceeded bounded timeout: {elapsed:?}"
        );
    }

    #[test]
    fn feedback_receipt_deserializes_v2_snake_case_and_sanitizes_unsafe_ticket_url() {
        let synced: FeedbackReceipt = serde_json::from_str(
            r#"{
                "ok": true,
                "id": 123,
                "ticket_sync_status": "synced",
                "ticket_no": "TK-20261231-ABC123",
                "ticket_url": "https://tako.shiroha.tech/support/TK-20261231-ABC123",
                "attachments_count": 2
            }"#,
        )
        .unwrap();
        let synced = normalize_feedback_receipt(synced);
        assert_eq!(synced.id, 123);
        assert_eq!(synced.ticket_sync_status.as_deref(), Some("synced"));
        assert_eq!(synced.ticket_no.as_deref(), Some("TK-20261231-ABC123"));
        assert_eq!(
            synced.ticket_url.as_deref(),
            Some("https://tako.shiroha.tech/support/TK-20261231-ABC123")
        );
        assert_eq!(synced.attachments_count, Some(2));

        let pending: FeedbackReceipt = serde_json::from_str(
            r#"{"ok": true, "id": 124, "ticket_sync_status": "pending", "attachments_count": 1}"#,
        )
        .unwrap();
        let pending = normalize_feedback_receipt(pending);
        assert_eq!(pending.ticket_sync_status.as_deref(), Some("pending"));
        assert!(pending.ticket_no.is_none());
        assert!(pending.ticket_url.is_none());

        let unsafe_url: FeedbackReceipt = serde_json::from_str(
            r#"{"ok": true, "id": 125, "ticket_sync_status": "synced", "ticket_no": "TK-1", "ticket_url": "javascript:alert(1)"}"#,
        )
        .unwrap();
        let unsafe_url = normalize_feedback_receipt(unsafe_url);
        assert!(unsafe_url.ticket_url.is_none());
    }

    async fn spawn_full_capture_server(
        status_line: &'static str,
        response_body: &'static str,
    ) -> (String, tokio::sync::oneshot::Receiver<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut data = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut expected_total: Option<usize> = None;
                loop {
                    let n = match tokio::time::timeout(Duration::from_secs(2), sock.read(&mut chunk)).await {
                        Ok(Ok(n)) if n > 0 => n,
                        _ => break,
                    };
                    data.extend_from_slice(&chunk[..n]);
                    if expected_total.is_none() {
                        if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                            let hdr = String::from_utf8_lossy(&data[..pos]).to_ascii_lowercase();
                            let cl = hdr
                                .lines()
                                .find_map(|l| l.strip_prefix("content-length:"))
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .unwrap_or(0);
                            expected_total = Some(pos + 4 + cl);
                        }
                    }
                    if let Some(total) = expected_total {
                        if data.len() >= total {
                            break;
                        }
                    }
                }
                let _ = tx.send(data);
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                    response_body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        (format!("http://{addr}"), rx)
    }

    #[tokio::test]
    async fn feedback_v2_multipart_attaches_auth_bearer_png_and_redacted_runtime_logs() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        config::save_switch_auth(
            &paths,
            Some("cr_live_user_bearer_token_424242"),
            Some("777"),
            Some("oauth"),
        )
        .unwrap();

        let switch_logs = paths.switch_dir().join("logs");
        std::fs::create_dir_all(&switch_logs).unwrap();
        std::fs::write(
            switch_logs.join("gateway.log"),
            "ERROR upstream failed with Bearer sk-logsecret987654321 at /Users/dev_local/work\n",
        )
        .unwrap();

        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&320u32.to_be_bytes());
        png.extend_from_slice(&200u32.to_be_bytes());
        png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
        let png_b64 = base64::engine::general_purpose::STANDARD.encode(&png);

        let (fb_url, fb_rx) = spawn_full_capture_server(
            "201 Created",
            r#"{"ok":true,"id":88,"ticket_sync_status":"synced","ticket_no":"TK-20270101-XYZ999","ticket_url":"https://tako.shiroha.tech/support/TK-20270101-XYZ999","attachments_count":2}"#,
        )
        .await;

        let receipt = submit_feedback_to_url(
            &paths,
            &fb_url,
            FeedbackSubmission {
                category: "bug".into(),
                title: "本地网关异常".into(),
                description: "切换模式后无法连接".into(),
                contact: "".into(),
                include_diagnostics: true,
                include_runtime_logs: true,
                screenshots: vec![crate::feedback_attachments::FeedbackScreenshotInput {
                    filename: "shot1.png".into(),
                    mime_type: "image/png".into(),
                    content_base64: format!("data:image/png;base64,{png_b64}"),
                }],
                log_text: None,
                log_filename: None,
            },
        )
        .await
        .unwrap();

        assert!(receipt.ok);
        assert_eq!(receipt.id, 88);
        assert_eq!(receipt.ticket_sync_status.as_deref(), Some("synced"));
        assert_eq!(receipt.ticket_no.as_deref(), Some("TK-20270101-XYZ999"));
        assert_eq!(
            receipt.ticket_url.as_deref(),
            Some("https://tako.shiroha.tech/support/TK-20270101-XYZ999")
        );
        assert_eq!(receipt.attachments_count, Some(2));

        let raw_req = fb_rx.await.unwrap();
        let req_text = String::from_utf8_lossy(&raw_req);
        assert!(req_text.starts_with("POST /v1/feedback "));
        let req_lower = req_text.to_ascii_lowercase();
        assert!(req_lower.contains("content-type: multipart/form-data;"));
        assert!(req_text.contains("Bearer cr_live_user_bearer_token_424242"));
        assert!(req_text.contains("name=\"payload\""));
        assert!(req_text.contains("\"app_name\":\"tako-switch\""));
        assert!(req_text.contains("\"user_id_hash\""));
        assert!(req_text.contains("name=\"screenshots\""));
        assert!(req_text.contains("filename=\"shot1.png\""));
        assert!(req_text.contains("name=\"log_file\""));
        assert!(req_text.contains("filename=\"tako-switch-runtime.log\""));
        assert!(!req_text.contains("sk-logsecret987654321"));
        assert!(!req_text.contains("/Users/dev_local"));
    }
}
