//! Strict pre-upload redaction engine for Tako Switch runtime logs.
//! Strips NUL bytes, control chars, PEM private keys, API keys, Bearer/Basic/JWT tokens,
//! Cookies, passwords/secrets, sensitive env vars, URL credentials, emails, and user paths.

use crate::feedback_attachments::MAX_FEEDBACK_LOG_RAW_BYTES;

const SAFE_GENERIC_USERNAMES: &[&str] = &[
    "root", "admin", "administrator", "user", "guest", "tako", "auto", "direct", "system",
    "http", "https", "proxy", "local", "macos", "linux", "windows",
];

const SENSITIVE_HEADER_PREFIXES: &[&str] = &[
    "authorization:", "proxy-authorization:", "x-tako-user-token:",
    "x-api-key:", "x-auth-token:", "cookie:", "set-cookie:",
];

const SAFE_KV_KEYS: &[&str] = &[
    "logged_in", "loggedin", "auth_source", "authsource", "proxy_mode", "proxymode",
    "has_backup", "hasbackup", "active_key_id", "activekeyid", "key_name", "keyname",
    "token_quota", "tokenquota", "key_count", "keycount", "authstatus",
];

const SENSITIVE_KV_SUBSTRINGS: &[&str] = &[
    "api_key", "apikey", "api-key", "auth_token", "access_token", "refresh_token",
    "session_token", "session_id", "sessionid", "connect.sid", "csrf_token",
    "client_secret", "secret_key", "private_key", "signing_key", "master_key",
    "hmac_secret", "password", "passwd", "secret", "token", "cookie", "credential",
    "authorization", "database_url", "proxy_pass", "http_proxy", "https_proxy", "all_proxy",
];

const SAFE_KV_LITERALS: &[&str] = &[
    "", "true", "false", "null", "none", "nil", "undefined", "auto", "direct", "system",
    "oauth", "<redacted>", "<redacted-key>", "<redacted-jwt>",
];

fn detect_local_os_username() -> Option<String> {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() >= 3)
}

fn strip_nul_and_control_chars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\0' => continue,
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\n' | '\t' => out.push(ch),
            c if (c as u32) >= 0x20 && c != '\x7f' => out.push(c),
            _ => continue,
        }
    }
    out
}

fn redact_pem_private_keys(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_block = false;
    for line in input.split_inclusive('\n') {
        let upper = line.to_ascii_uppercase();
        if !in_block {
            if upper.contains("-----BEGIN ") && upper.contains("PRIVATE KEY") {
                in_block = !(upper.contains("-----END ") && upper.contains("PRIVATE KEY"));
                out.push_str("<redacted-private-key>\n");
                continue;
            }
            out.push_str(line);
        } else if upper.contains("-----END ") && upper.contains("PRIVATE KEY") {
            in_block = false;
        } else if line.starts_with("=== [") {
            in_block = false;
            out.push_str(line);
        }
    }
    out
}

fn redact_url_credentials(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find("://") {
        result.push_str(&rest[..idx + 3]);
        rest = &rest[idx + 3..];
        let end = rest
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | '}' | ',' | ';')
            })
            .unwrap_or(rest.len());
        let segment = &rest[..end];
        let auth_end = segment.find(['/', '?', '#']).unwrap_or(segment.len());
        if let Some((_, host_part)) = segment[..auth_end].rsplit_once('@') {
            result.push_str("<redacted>@");
            result.push_str(host_part);
            result.push_str(&segment[auth_end..]);
        } else {
            result.push_str(segment);
        }
        rest = &rest[end..];
    }
    result.push_str(rest);
    result
}

fn redact_sensitive_headers(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for line in input.split_inclusive('\n') {
        let has_nl = line.ends_with('\n');
        let body = if has_nl { &line[..line.len() - 1] } else { line };
        let lower = body.to_ascii_lowercase();
        let mut earliest: Option<(usize, usize)> = None;
        for prefix in SENSITIVE_HEADER_PREFIXES {
            let mut search_from = 0;
            while search_from < lower.len() {
                let Some(rel) = lower[search_from..].find(prefix) else {
                    break;
                };
                let pos = search_from + rel;
                let boundary = pos == 0
                    || !(body.as_bytes()[pos - 1].is_ascii_alphanumeric()
                        || matches!(body.as_bytes()[pos - 1], b'-' | b'_'));
                if boundary {
                    let end = pos + prefix.len();
                    if earliest.is_none_or(|(best_pos, _)| pos < best_pos) {
                        earliest = Some((pos, end));
                    }
                    break;
                }
                search_from = pos + 1;
            }
        }
        if let Some((_, header_end)) = earliest {
            out.push_str(&body[..header_end]);
            out.push_str(" <redacted>");
            if has_nl {
                out.push('\n');
            }
        } else {
            out.push_str(line);
        }
    }
    out
}

fn is_tok_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+' | b'/' | b'=')
}

fn redact_auth_schemes(input: &str) -> String {
    let mut out = input.to_string();
    for (scheme, label) in [("bearer ", "Bearer <redacted>"), ("basic ", "Basic <redacted>")] {
        let lower = out.to_ascii_lowercase();
        if !lower.contains(scheme) {
            continue;
        }
        let (bytes, lbytes, sbytes) = (out.as_bytes(), lower.as_bytes(), scheme.as_bytes());
        let mut rebuilt = String::with_capacity(out.len());
        let mut i = 0;
        while i < bytes.len() {
            if i + sbytes.len() <= lbytes.len()
                && &lbytes[i..i + sbytes.len()] == sbytes
                && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            {
                let mut j = i + sbytes.len();
                while j < bytes.len() && bytes[j] == b' ' {
                    j += 1;
                }
                let start = j;
                while j < bytes.len() && is_tok_byte(bytes[j]) {
                    j += 1;
                }
                if j - start >= 6 {
                    rebuilt.push_str(label);
                    i = j;
                    continue;
                }
            }
            let ch = out[i..].chars().next().unwrap();
            rebuilt.push(ch);
            i += ch.len_utf8();
        }
        out = rebuilt;
    }
    out
}

fn redact_prefixed_keys(input: &str) -> String {
    const PREFIXES: &[(&str, usize)] = &[
        ("sk-ant-", 8), ("sk-proj-", 8), ("sk-", 8), ("cr_", 8), ("eo_", 6),
        ("ghp_", 10), ("gho_", 10), ("ghu_", 10), ("ghs_", 10), ("github_pat_", 10),
        ("xoxb-", 10), ("xoxp-", 10), ("xapp-", 10), ("AIza", 16), ("AKIA", 12),
        ("ASIA", 12), ("ya29.", 12), ("tako_sk_", 8), ("tako_tok_", 8), ("tako_live_", 8),
    ];
    let mut out = input.to_string();
    for &(prefix, min_rest) in PREFIXES {
        if !out.contains(prefix) {
            continue;
        }
        let (bytes, pbytes) = (out.as_bytes(), prefix.as_bytes());
        let mut rebuilt = String::with_capacity(out.len());
        let mut i = 0;
        while i < bytes.len() {
            if i + pbytes.len() <= bytes.len()
                && &bytes[i..i + pbytes.len()] == pbytes
                && (i == 0
                    || !(bytes[i - 1].is_ascii_alphanumeric()
                        || matches!(bytes[i - 1], b'_' | b'-')))
            {
                let mut j = i + pbytes.len();
                while j < bytes.len()
                    && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'_' | b'-' | b'.'))
                {
                    j += 1;
                }
                if j - (i + pbytes.len()) >= min_rest {
                    rebuilt.push_str("<redacted-key>");
                    i = j;
                    continue;
                }
            }
            let ch = out[i..].chars().next().unwrap();
            rebuilt.push(ch);
            i += ch.len_utf8();
        }
        out = rebuilt;
    }
    out
}

fn is_sensitive_kv_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() || SAFE_KV_KEYS.contains(&lower.as_str()) {
        return false;
    }
    if matches!(lower.as_str(), "pwd" | "sid" | "session" | "dsn")
        || ["_key", "_token", "_secret", "_password", "_passwd", "_pwd", "_cookie", "_dsn"]
            .iter()
            .any(|s| lower.ends_with(s))
    {
        return true;
    }
    SENSITIVE_KV_SUBSTRINGS.iter().any(|n| lower.contains(n))
}

fn redact_kv_and_env_secrets(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        let prev_ok = i == 0
            || !(bytes[i - 1].is_ascii_alphanumeric() || matches!(bytes[i - 1], b'_' | b'-' | b'.'));
        if (bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') && prev_ok {
            let mut key_end = i;
            while key_end < bytes.len()
                && (bytes[key_end].is_ascii_alphanumeric()
                    || matches!(bytes[key_end], b'_' | b'-' | b'.'))
            {
                key_end += 1;
            }
            if is_sensitive_kv_name(&input[i..key_end]) {
                let mut sep = key_end;
                let closed_quote = if sep < bytes.len() && matches!(bytes[sep], b'"' | b'\'') {
                    sep += 1;
                    true
                } else {
                    false
                };
                while sep < bytes.len() && matches!(bytes[sep], b' ' | b'\t') {
                    sep += 1;
                }
                if sep < bytes.len() && matches!(bytes[sep], b'=' | b':') {
                    let sep_char = bytes[sep];
                    let mut val_start = sep + 1;
                    while val_start < bytes.len() && matches!(bytes[val_start], b' ' | b'\t') {
                        val_start += 1;
                    }
                    if !(sep_char == b':' && bytes.get(val_start..val_start + 2) == Some(b"//")) {
                        if val_start < bytes.len() && matches!(bytes[val_start], b'"' | b'\'') {
                            let quote = bytes[val_start];
                            let inner_start = val_start + 1;
                            let mut val_end = inner_start;
                            while val_end < bytes.len()
                                && bytes[val_end] != quote
                                && bytes[val_end] != b'\n'
                            {
                                val_end += if bytes[val_end] == b'\\' && val_end + 1 < bytes.len() {
                                    2
                                } else {
                                    1
                                };
                            }
                            let low = input[inner_start..val_end].trim().to_ascii_lowercase();
                            if !SAFE_KV_LITERALS.contains(&low.as_str()) {
                                out.push_str(&input[i..inner_start]);
                                out.push_str("<redacted>");
                                i = if val_end < bytes.len() && bytes[val_end] == quote {
                                    out.push(quote as char);
                                    val_end + 1
                                } else {
                                    val_end
                                };
                                continue;
                            }
                        } else if !closed_quote || sep_char == b':' {
                            let mut val_end = val_start;
                            while val_end < bytes.len()
                                && !matches!(
                                    bytes[val_end],
                                    b'&' | b' ' | b'\t' | b'\r' | b'\n' | b',' | b';' | b')' | b']' | b'}' | b'"' | b'\''
                                )
                            {
                                val_end += 1;
                            }
                            let low = input[val_start..val_end].trim().to_ascii_lowercase();
                            if val_end > val_start && !SAFE_KV_LITERALS.contains(&low.as_str()) {
                                out.push_str(&input[i..val_start]);
                                out.push_str("<redacted>");
                                i = val_end;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_local_username(input: &str, username: &str) -> String {
    let trimmed = username.trim();
    if trimmed.len() < 3 || SAFE_GENERIC_USERNAMES.iter().any(|s| s.eq_ignore_ascii_case(trimmed)) {
        return input.to_string();
    }
    let (bytes, ubytes) = (input.as_bytes(), trimmed.as_bytes());
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + ubytes.len() <= bytes.len() && bytes[i..i + ubytes.len()].eq_ignore_ascii_case(ubytes) {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let after = i + ubytes.len();
            let after_ok = after == bytes.len() || !bytes[after].is_ascii_alphanumeric();
            if before_ok && after_ok {
                out.push_str("<redacted>");
                i = after;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_windows_escaped_home(input: &str) -> String {
    // Handles JSON-escaped Windows paths such as `C:\\Users\\Alice\\AppData`.
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 11 <= bytes.len()
            && bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && &bytes[i + 2..i + 4] == b"\\\\"
            && bytes[i + 4..i + 9].eq_ignore_ascii_case(b"users")
            && &bytes[i + 9..i + 11] == b"\\\\"
        {
            let mut j = i + 11;
            while j < bytes.len()
                && !matches!(
                    bytes[j],
                    b'/' | b'\\' | b' ' | b'\t' | b'\r' | b'\n' | b'"' | b'\'' | b',' | b';' | b')' | b']' | b'}'
                )
            {
                j += 1;
            }
            if j > i + 11 {
                out.push(bytes[i] as char);
                out.push_str(":\\\\Users\\\\<redacted>");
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

fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> (String, bool) {
    let limit = max_bytes.min(MAX_FEEDBACK_LOG_RAW_BYTES);
    if input.len() <= limit {
        return (input.to_string(), false);
    }
    const SUFFIX: &str = "\n...[truncated]\n";
    if limit <= SUFFIX.len() {
        let mut end = limit;
        while end > 0 && !input.is_char_boundary(end) {
            end -= 1;
        }
        return (input[..end].to_string(), true);
    }
    let mut budget = limit - SUFFIX.len();
    while budget > 0 && !input.is_char_boundary(budget) {
        budget -= 1;
    }
    let mut out = String::with_capacity(budget + SUFFIX.len());
    out.push_str(&input[..budget]);
    out.push_str(SUFFIX);
    (out, true)
}

/// Strictly redacts secrets, tokens, cookies, passwords, PEM private keys,
/// sensitive env vars, URL credentials, emails, home paths, and local username.
pub fn sanitize_runtime_log(raw: &str, max_bytes: usize) -> (String, bool) {
    let user = detect_local_os_username();
    sanitize_runtime_log_with_username(raw, max_bytes, user.as_deref())
}

pub(crate) fn sanitize_runtime_log_with_username(
    raw: &str,
    max_bytes: usize,
    local_username: Option<&str>,
) -> (String, bool) {
    if max_bytes == 0 {
        return (String::new(), false);
    }
    let clean_ctrl = strip_nul_and_control_chars(raw);
    if clean_ctrl.trim().is_empty() {
        return (String::new(), false);
    }
    let mut s = redact_pem_private_keys(&clean_ctrl);
    s = redact_url_credentials(&s);
    s = redact_sensitive_headers(&s);
    s = redact_auth_schemes(&s);
    s = redact_prefixed_keys(&s);
    s = redact_kv_and_env_secrets(&s);
    // Redact local OS username before home-path redaction so spaced Windows usernames
    // like `C:\Users\John Doe\` are fully scrubbed without leaving a trailing token.
    if let Some(user) = local_username {
        s = redact_local_username(&s, user);
    }
    s = redact_windows_escaped_home(&s);
    s = crate::telemetry::sanitize_text_preserve_len(&s);
    truncate_utf8_bytes(s.trim(), max_bytes)
}
