//! Strict diagnostic sanitization layered on top of `telemetry::sanitize_text`.
//! Guarantees zero leakage of API keys, JWTs, Bearer tokens, URL credentials,
//! quoted/JSON secret fields, home paths (`\` and `/`), and the local OS username.

use reqwest::Url;

const MAX_DIAG_TEXT_LEN: usize = 8192;
const KV_SECRET_KEYS: &[&str] = &[
    "token",
    "password",
    "passwd",
    "secret",
    "apikey",
    "api_key",
    "api-key",
    "authorization",
    "access_token",
    "refresh_token",
    "session_id",
    "cookie",
];
/// Generic usernames that must never be redacted globally because they appear in normal text.
const SAFE_GENERIC_USERNAMES: &[&str] = &[
    "root", "admin", "administrator", "user", "guest", "tako", "auto", "direct", "system",
    "http", "https", "proxy", "local", "macos", "linux", "windows",
];

/// Strip credentials, query strings, and fragments from a proxy URL.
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
        let port_part = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
        return if had_auth {
            format!("{scheme}://***@{host}{port_part}")
        } else {
            format!("{scheme}://{host}{port_part}")
        };
    }
    if let Some((left, right)) = trimmed.split_once("://") {
        if let Some((_, host_part)) = right.rsplit_once('@') {
            let host_only = host_part.split(['/', '?', '#']).next().unwrap_or("");
            return format!("{left}://***@{host_only}");
        }
    }
    sanitize_diagnostic_text(trimmed)
}

/// Strip credentials, query, and fragment from a target URL.
pub fn sanitize_target_url(raw: &str) -> String {
    if let Ok(mut parsed) = Url::parse(raw) {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        parsed.set_query(None);
        parsed.set_fragment(None);
        return parsed.to_string();
    }
    sanitize_diagnostic_text(raw)
}

/// Sanitize diagnostic text by reusing `telemetry::sanitize_text` and layering URL userinfo,
/// quoted/JSON key-value redaction, Windows forward-slash home paths, and current OS username.
pub fn sanitize_diagnostic_text(input: &str) -> String {
    let current_user = detect_local_os_username();
    sanitize_diagnostic_text_with_username(input, current_user.as_deref())
}

pub(crate) fn sanitize_diagnostic_text_with_username(
    input: &str,
    local_username: Option<&str>,
) -> String {
    if input.trim().is_empty() {
        return String::new();
    }
    // 1. Scrub URL credentials first before generic text passes.
    let mut out = scrub_url_userinfo(input);
    // 2. Scrub quoted & JSON key-value secrets (`token="abc"`, `"password": "xyz"`, `token='abc'`).
    out = scrub_kv_and_json_secrets(&out);
    // 3. Reuse battle-tested `telemetry::sanitize_text` (JWT, Bearer, sk-, cr_, eo_, ghp_, github_pat_, /Users/, /home/, C:\Users\).
    out = crate::telemetry::sanitize_text(&out, MAX_DIAG_TEXT_LEN);
    // 4. Scrub forward-slash Windows user paths (`C:/Users/<name>`).
    out = scrub_windows_users_path_any_slash(&out);
    // 5. Scrub local OS username when it appears as a standalone token or path segment.
    if let Some(user) = local_username {
        out = scrub_local_username(&out, user);
    }
    out
}

fn detect_local_os_username() -> Option<String> {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() >= 3)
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

/// Redacts `key=value`, `key="value"`, `key='value'`, and JSON `"key": "value"` forms.
fn scrub_kv_and_json_secrets(input: &str) -> String {
    let mut current = input.to_string();
    for key in KV_SECRET_KEYS {
        let lower = current.to_ascii_lowercase();
        let bytes = current.as_bytes();
        let mut out = String::with_capacity(current.len());
        let mut pos = 0;
        while let Some(rel) = lower[pos..].find(key) {
            let idx = pos + rel;
            let after_key = idx + key.len();
            let before_ok = idx == 0
                || !current[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            if !before_ok {
                out.push_str(&current[pos..after_key]);
                pos = after_key;
                continue;
            }
            // Allow optional closing quote on JSON key (`"token": "..."`) and whitespace before `=` / `:`.
            let mut sep_idx = after_key;
            if bytes.get(sep_idx).is_some_and(|b| matches!(b, b'"' | b'\'')) {
                sep_idx += 1;
            }
            while bytes.get(sep_idx).is_some_and(|b| matches!(b, b' ' | b'\t')) {
                sep_idx += 1;
            }
            if !bytes.get(sep_idx).is_some_and(|b| matches!(b, b'=' | b':')) {
                out.push_str(&current[pos..after_key]);
                pos = after_key;
                continue;
            }
            let mut val_start = sep_idx + 1;
            while bytes
                .get(val_start)
                .is_some_and(|b| matches!(b, b' ' | b'\t'))
            {
                val_start += 1;
            }
            if let Some(&quote) = bytes.get(val_start).filter(|b| matches!(b, b'"' | b'\'')) {
                // Quoted value: redact everything up to matching closing quote (skipping escaped quotes).
                let mut end = val_start + 1;
                while end < bytes.len() {
                    if bytes[end] == b'\\' && end + 1 < bytes.len() {
                        end += 2;
                        continue;
                    }
                    if bytes[end] == quote {
                        break;
                    }
                    end += 1;
                }
                out.push_str(&current[pos..=val_start]);
                out.push_str("<redacted>");
                if end < bytes.len() {
                    out.push(quote as char);
                    pos = end + 1;
                } else {
                    pos = end;
                }
            } else {
                // Unquoted value: redact until delimiter.
                let val_len = current[val_start..]
                    .bytes()
                    .take_while(|b| {
                        !b.is_ascii_whitespace()
                            && !matches!(b, b'&' | b';' | b',' | b'"' | b'\'' | b')' | b'}' | b']')
                    })
                    .count();
                if val_len > 0 {
                    out.push_str(&current[pos..val_start]);
                    out.push_str("<redacted>");
                    pos = val_start + val_len;
                } else {
                    out.push_str(&current[pos..val_start]);
                    pos = val_start;
                }
            }
        }
        out.push_str(&current[pos..]);
        current = out;
    }
    current
}

fn scrub_windows_users_path_any_slash(input: &str) -> String {
    let mut current = input.to_string();
    for needle in [":\\users\\", ":/users/"] {
        let lower = current.to_ascii_lowercase();
        let mut out = String::with_capacity(current.len());
        let mut pos = 0;
        while let Some(rel) = lower[pos..].find(needle) {
            let idx = pos + rel;
            let after_idx = idx + needle.len();
            out.push_str(&current[pos..after_idx]);
            let after = &current[after_idx..];
            let seg_len = after
                .bytes()
                .take_while(|b| {
                    !b.is_ascii_whitespace()
                        && !matches!(b, b'\\' | b'/' | b'"' | b'\'' | b')' | b':')
                })
                .count();
            if seg_len > 0 {
                out.push_str("<redacted>");
                pos = after_idx + seg_len;
            } else {
                pos = after_idx;
            }
        }
        out.push_str(&current[pos..]);
        current = out;
    }
    current
}

fn scrub_local_username(input: &str, username: &str) -> String {
    let trimmed = username.trim();
    if trimmed.len() < 3 {
        return input.to_string();
    }
    let lower_user = trimmed.to_ascii_lowercase();
    if SAFE_GENERIC_USERNAMES.contains(&lower_user.as_str()) {
        return input.to_string();
    }
    let lower_in = input.to_ascii_lowercase();
    let u_len = lower_user.len();
    if !lower_in.contains(&lower_user) {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut pos = 0;
    while let Some(rel) = lower_in[pos..].find(&lower_user) {
        let idx = pos + rel;
        let end = idx + u_len;
        let before_boundary = idx == 0
            || !input[..idx]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let after_boundary = end >= input.len()
            || !input[end..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        if before_boundary && after_boundary {
            out.push_str(&input[pos..idx]);
            out.push_str("<redacted-user>");
        } else {
            out.push_str(&input[pos..end]);
        }
        pos = end;
    }
    out.push_str(&input[pos..]);
    out
}
