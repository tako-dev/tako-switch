use crate::agy_proxy::{active_gateway_port, AGY_PROXY_PORT, CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN};
use crate::config::{effective_agy_api_key, read_switch_state, AppPaths};
use crate::stop_guard::{
    env_is_disabled, judge_timeout_ms, TranscriptSummary, DEFAULT_JUDGE_MODEL,
};
use reqwest::Url;
use serde_json::{json, Value};
use std::time::Duration;

const DEFAULT_TAKO_HOST: &str = "tako.shiroha.tech";

fn to_chat_completions_url(raw_base: &str) -> String {
    let base = raw_base.trim().trim_end_matches('/');
    if base.ends_with("/v1/chat/completions") {
        base.to_string()
    } else if base.ends_with("/v1") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    }
}

fn strip_api_suffix(raw_base: &str) -> String {
    let trimmed = raw_base.trim().trim_end_matches('/');
    trimmed
        .strip_suffix("/api")
        .unwrap_or(trimmed)
        .trim_end_matches('/')
        .to_string()
}

fn is_usable_key(raw: &str) -> bool {
    let k = raw.trim();
    !k.is_empty() && k != CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN
}

fn is_local_tako_proxy(url: &Url) -> bool {
    url.scheme() == "http"
        && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
        && (url.port() == Some(active_gateway_port()) || url.port() == Some(AGY_PROXY_PORT))
}

fn is_tako_origin(url: &Url, tako_base: &str) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    if is_local_tako_proxy(url) {
        return true;
    }
    if url
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case(DEFAULT_TAKO_HOST))
    {
        return true;
    }
    if let Ok(tb) = Url::parse(tako_base.trim()) {
        if matches!(tb.scheme(), "http" | "https")
            && url.scheme() == tb.scheme()
            && url.host_str().map(str::to_ascii_lowercase)
                == tb.host_str().map(str::to_ascii_lowercase)
            && url.port_or_known_default() == tb.port_or_known_default()
        {
            return true;
        }
    }
    false
}

/// Strictly resolves `(endpoint, api_key)` as origin-paired tuples so third-party
/// custom providers or official non-Tako sessions NEVER leak credentials or private
/// conversation excerpts to Tako.
pub fn resolve_judge_endpoint_with<F>(
    is_claude_hook: bool,
    env_get: F,
    tako_base: &str,
    tako_key: Option<&str>,
) -> Option<(String, String)>
where
    F: Fn(&str) -> Option<String>,
{
    let get = |name: &str| {
        env_get(name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let cfg_key = tako_key
        .map(str::trim)
        .filter(|k| is_usable_key(k))
        .map(ToString::to_string);
    let cfg_base = tako_base.trim();

    // 1. Explicit paired override: both URL and KEY must be provided together.
    let explicit_url = get("TAKO_AGY_STOP_JUDGE_URL");
    let explicit_key = get("TAKO_AGY_STOP_JUDGE_KEY");
    if explicit_url.is_some() || explicit_key.is_some() {
        return match (explicit_url, explicit_key) {
            (Some(u), Some(k)) if is_usable_key(&k) => Some((to_chat_completions_url(&u), k)),
            _ => None,
        };
    }

    // 2. Origin-verified Tako session pairing (fail-open None for custom/non-Tako providers).
    let session_base = if is_claude_hook {
        get("ANTHROPIC_BASE_URL")?
    } else {
        get("AGY_LLM_GATEWAY_URL")?
    };
    let parsed = Url::parse(&session_base).ok()?;
    if !is_tako_origin(&parsed, cfg_base) {
        return None;
    }

    if is_local_tako_proxy(&parsed) {
        if cfg_base.is_empty() {
            return None;
        }
        let key = if is_claude_hook {
            cfg_key
        } else {
            cfg_key.or_else(|| get("AGY_LLM_GATEWAY_API_KEY").filter(|k| is_usable_key(k)))
        }?;
        return Some((to_chat_completions_url(cfg_base), key));
    }

    if is_claude_hook {
        let upstream = strip_api_suffix(&session_base);
        let key = get("ANTHROPIC_AUTH_TOKEN")
            .filter(|k| is_usable_key(k))
            .or_else(|| get("ANTHROPIC_API_KEY").filter(|k| is_usable_key(k)))
            .or(cfg_key)?;
        Some((to_chat_completions_url(&upstream), key))
    } else {
        let key = get("AGY_LLM_GATEWAY_API_KEY")
            .filter(|k| is_usable_key(k))
            .or(cfg_key)?;
        Some((to_chat_completions_url(&session_base), key))
    }
}

fn resolve_judge_endpoint(is_claude_hook: bool) -> Option<(String, String)> {
    let paths = AppPaths::detect().ok();
    let tako_base = paths
        .as_ref()
        .map(|p| read_switch_state(p).normalized_base_url())
        .unwrap_or_default();
    let tako_key = paths.as_ref().and_then(effective_agy_api_key);
    resolve_judge_endpoint_with(
        is_claude_hook,
        |k| std::env::var(k).ok(),
        &tako_base,
        tako_key.as_deref(),
    )
}

pub async fn call_fast_judge(
    is_claude_hook: bool,
    user_goal: &str,
    summary: &TranscriptSummary,
) -> Option<(bool, String)> {
    if env_is_disabled("TAKO_AGY_STOP_JUDGE") {
        return None;
    }
    let (endpoint, api_key) = resolve_judge_endpoint(is_claude_hook)?;
    let model = std::env::var("TAKO_AGY_STOP_JUDGE_MODEL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_JUDGE_MODEL.to_string());
    let recent: String = summary
        .recent_tools
        .iter()
        .rev()
        .take(12)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join(", ");
    let user_clip: String = user_goal.chars().take(1000).collect();
    let reply_clip: String = summary.last_reply.chars().take(1400).collect();
    let prompt = format!(
        "You are a strict Stop-Hook completion judge for a coding CLI agent.\n\
         Return ONLY compact JSON: {{\"should_continue\": boolean, \"reason\": \"brief\"}}\n\
         Rules:\n\
         - false if the task is completed & verified, OR user only asked for explanation/read-only analysis, \
         OR assistant is genuinely blocked (missing credentials/destructive confirmation/requirement contradiction).\n\
         - true ONLY if clear authorized code edits, bug fixes, or test runs remain unfinished.\n\n\
         User input:\n{user_clip}\n\n\
         Tools run this turn: {recent} (count={}, last_exit_code={:?})\n\n\
         Assistant final message:\n{reply_clip}",
        summary.turn_tool_calls, summary.last_exit_code
    );

    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(judge_timeout_ms()))
        .build()
        .ok()?;
    let resp = client
        .post(&endpoint)
        .bearer_auth(&api_key)
        .json(&json!({
            "model": model,
            "messages": [{"role": "user", "content": prompt}],
            "max_tokens": 96,
            "temperature": 0,
            "stream": false
        }))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let content = body.pointer("/choices/0/message/content").and_then(Value::as_str)?;
    let (start, end) = (content.find('{')?, content.rfind('}')?);
    if end < start {
        return None;
    }
    let parsed: Value = serde_json::from_str(&content[start..=end]).ok()?;
    let should_continue = parsed.get("should_continue").and_then(Value::as_bool)?;
    let reason = parsed
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("unfinished_work")
        .to_string();
    Some((should_continue, reason))
}
