//! Tako in-app announcements (`GET /api/status` → `data.announcements`).
//!
//! The same feed powers the Tako web console and CLI popup contract (PR #458),
//! so a single publish reaches every surface. Read state is persisted locally
//! in `SwitchState::read_announcement_ids`, suppressing repeat popups/banners
//! while still allowing `popup_version` bumps to re-trigger important notices.

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const ANNOUNCEMENTS_CACHE_TTL: Duration = Duration::from_secs(300);
const ANNOUNCEMENTS_CACHE_MAX_HOSTS: usize = 16;
const ANNOUNCEMENTS_FETCH_TIMEOUT: Duration = Duration::from_secs(12);
const ANNOUNCEMENTS_MAX_ITEMS: usize = 100;
const ACTION_TYPE_QUICK_USE_MODEL: &str = "quick_use_model";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TakoAnnouncementAction {
    #[serde(rename = "type")]
    pub action_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_harnesses: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TakoAnnouncement {
    pub id: String,
    pub content: String,
    pub extra: String,
    #[serde(rename = "type")]
    pub announcement_type: String,
    pub publish_date: String,
    pub popup: bool,
    pub popup_version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub popup_expires_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub republished_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<TakoAnnouncementAction>,
}

impl TakoAnnouncement {
    /// Stable local fingerprint used when the server omits `id`.
    pub fn content_fingerprint(content: &str, publish_date: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(content.as_bytes());
        hasher.update(b"|");
        hasher.update(publish_date.as_bytes());
        let digest = hasher.finalize();
        format!("fp_{}", hex::encode(&digest[..8]))
    }
}

fn read_string_field(item: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| item.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

fn read_optional_string_field(item: &Value, keys: &[&str]) -> Option<String> {
    let val = read_string_field(item, keys);
    (!val.is_empty()).then_some(val)
}

fn read_id_field(item: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| match item.get(*key)? {
            Value::String(s) => {
                let trimmed = s.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            }
            Value::Number(num) => num
                .as_i64()
                .map(|n| n.to_string())
                .or_else(|| num.as_u64().map(|n| n.to_string())),
            _ => None,
        })
        .unwrap_or_default()
}

fn is_http_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn parse_announcement_action(item: &Value) -> Option<TakoAnnouncementAction> {
    let obj = item.get("action")?.as_object()?;
    let action_val = Value::Object(obj.clone());
    let action_type = read_string_field(&action_val, &["type"]);
    if action_type != ACTION_TYPE_QUICK_USE_MODEL {
        return None;
    }
    let model_id = read_string_field(&action_val, &["model_id", "modelId"]);
    if model_id.is_empty() || model_id.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') {
        return None;
    }
    let label = read_optional_string_field(&action_val, &["label"]);
    let raw_harnesses = action_val
        .get("target_harnesses")
        .or_else(|| action_val.get("targetHarnesses"))
        .and_then(Value::as_array);
    let mut target_harnesses = Vec::new();
    if let Some(arr) = raw_harnesses {
        for entry in arr.iter().take(10) {
            if let Some(name) = entry.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                if name.len() <= 50
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                    && !target_harnesses
                        .iter()
                        .any(|existing: &String| existing.eq_ignore_ascii_case(name))
                {
                    target_harnesses.push(name.to_string());
                }
            }
        }
    }
    let url = read_optional_string_field(&action_val, &["url"])
        .filter(|u| u.len() <= 500 && is_http_url(u));

    Some(TakoAnnouncementAction {
        action_type,
        label,
        model_id: Some(model_id),
        target_harnesses,
        url,
    })
}

fn parse_announcement(item: &Value) -> Option<TakoAnnouncement> {
    let content = read_string_field(item, &["content", "body"]);
    if content.is_empty() {
        return None;
    }
    let publish_date = read_string_field(item, &["publish_date", "publishDate"]);
    let id = read_id_field(item, &["id", "announcement_id", "announcementId"]);
    let id = if id.is_empty() {
        TakoAnnouncement::content_fingerprint(&content, &publish_date)
    } else {
        id
    };
    let extra = read_string_field(item, &["extra", "extra_content", "extraContent"]);
    let announcement_type = read_string_field(item, &["type", "level"]);
    let announcement_type = if announcement_type.is_empty() {
        "default".to_string()
    } else {
        announcement_type.to_ascii_lowercase()
    };
    let popup = item.get("popup").and_then(Value::as_bool).unwrap_or(false);
    let popup_version = item
        .get("popup_version")
        .or_else(|| item.get("popupVersion"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let popup_expires_at =
        read_optional_string_field(item, &["popup_expires_at", "popupExpiresAt"]);
    let republished_at = read_optional_string_field(item, &["republished_at", "republishedAt"]);
    let action = parse_announcement_action(item);
    Some(TakoAnnouncement {
        id,
        content,
        extra,
        announcement_type,
        publish_date,
        popup,
        popup_version,
        popup_expires_at,
        republished_at,
        action,
    })
}

/// Extracts announcements from a `/api/status` payload. Accepts both the
/// `{ data: { announcements: [...] } }` envelope and a bare array, and honors
/// `data.announcements_enabled == false`.
pub fn parse_announcements(body: &Value) -> Vec<TakoAnnouncement> {
    let enabled = body
        .pointer("/data/announcements_enabled")
        .or_else(|| body.get("announcements_enabled"))
        .and_then(Value::as_bool);
    if enabled == Some(false) {
        return Vec::new();
    }
    let raw = body
        .pointer("/data/announcements")
        .or_else(|| body.get("announcements"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut items: Vec<TakoAnnouncement> = raw.iter().filter_map(parse_announcement).collect();
    // Newest first; stable tie-break on id so repeated fetches keep the same order.
    items.sort_by(|a, b| {
        b.publish_date
            .cmp(&a.publish_date)
            .then_with(|| a.id.cmp(&b.id))
    });
    items.dedup_by(|a, b| a.id.eq_ignore_ascii_case(&b.id));
    items.truncate(ANNOUNCEMENTS_MAX_ITEMS);
    items
}

fn cache_key(base_url: &str) -> String {
    base_url.trim().trim_end_matches('/').to_ascii_lowercase()
}

type AnnouncementCache = Mutex<HashMap<String, (Instant, Vec<TakoAnnouncement>)>>;

fn cache() -> &'static AnnouncementCache {
    static CACHE: OnceLock<AnnouncementCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn cached_announcements(base_url: &str, force_refresh: bool) -> Option<Vec<TakoAnnouncement>> {
    if force_refresh {
        return None;
    }
    let key = cache_key(base_url);
    let guard = cache().lock().ok()?;
    guard.get(&key).and_then(|(fetched_at, items)| {
        (fetched_at.elapsed() < ANNOUNCEMENTS_CACHE_TTL).then(|| items.clone())
    })
}

fn store_announcements(base_url: &str, items: &[TakoAnnouncement]) {
    let key = cache_key(base_url);
    if let Ok(mut guard) = cache().lock() {
        if guard.len() >= ANNOUNCEMENTS_CACHE_MAX_HOSTS && !guard.contains_key(&key) {
            guard.clear();
        }
        guard.insert(key, (Instant::now(), items.to_vec()));
    }
}

fn metadata_client(bypass_system_proxy: bool) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .timeout(ANNOUNCEMENTS_FETCH_TIMEOUT)
        .user_agent(concat!("tako-switch/", env!("CARGO_PKG_VERSION")));
    if bypass_system_proxy {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|e| format!("创建公告客户端失败: {e}"))
}

/// Fetches the public announcement feed. Network failures are returned as `Err`
/// so the caller can degrade silently without blocking the dashboard.
pub async fn fetch_announcements(
    base_url: &str,
    bypass_system_proxy: bool,
    force_refresh: bool,
) -> Result<Vec<TakoAnnouncement>, String> {
    if let Some(items) = cached_announcements(base_url, force_refresh) {
        return Ok(items);
    }
    let url = format!("{}/api/status", base_url.trim().trim_end_matches('/'));
    let client = metadata_client(bypass_system_proxy)?;
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("获取站内公告失败: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("获取站内公告失败 (HTTP {})", status.as_u16()));
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("解析站内公告失败: {e}"))?;
    let items = parse_announcements(&body);
    store_announcements(base_url, &items);
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_status_envelope_with_pr458_metadata_and_sorts_newest_first() {
        let body = json!({
            "data": {
                "announcements_enabled": true,
                "announcements": [
                    {
                        "id": "old",
                        "content": "# old",
                        "publishDate": "2026-12-01T00:00:00.000Z",
                        "type": "warning",
                        "popup": false,
                        "popup_version": 1
                    },
                    {
                        "id": "new",
                        "content": "# new",
                        "extra": "extra",
                        "publishDate": "2026-12-12T00:00:00.000Z",
                        "type": "success",
                        "popup": true,
                        "popup_version": 2,
                        "popup_expires_at": "2026-12-20T00:00:00Z",
                        "republished_at": "2026-12-15T00:00:00Z",
                        "action": {
                            "type": "quick_use_model",
                            "label": "一键接入 GPT-6.3",
                            "model_id": "gpt-6.3-astra",
                            "target_harnesses": ["codex", "claude", "codex"],
                            "url": "https://tako.shiroha.tech/models"
                        }
                    }
                ]
            }
        });
        let items = parse_announcements(&body);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, "new");
        assert!(items[0].popup);
        assert_eq!(items[0].popup_version, 2);
        assert_eq!(items[0].announcement_type, "success");
        assert_eq!(
            items[0].popup_expires_at.as_deref(),
            Some("2026-12-20T00:00:00Z")
        );
        assert_eq!(
            items[0].republished_at.as_deref(),
            Some("2026-12-15T00:00:00Z")
        );
        let action = items[0].action.as_ref().expect("action should parse");
        assert_eq!(action.action_type, "quick_use_model");
        assert_eq!(action.label.as_deref(), Some("一键接入 GPT-6.3"));
        assert_eq!(action.model_id.as_deref(), Some("gpt-6.3-astra"));
        assert_eq!(action.target_harnesses, vec!["codex", "claude"]);
        assert_eq!(
            action.url.as_deref(),
            Some("https://tako.shiroha.tech/models")
        );
        assert_eq!(items[1].id, "old");
    }

    #[test]
    fn numeric_id_converts_to_string_and_malformed_action_is_ignored() {
        let body = json!({
            "data": {
                "announcements": [
                    {
                        "id": 42,
                        "content": "numeric id item",
                        "publishDate": "2026-12-15T00:00:00Z",
                        "action": {
                            "type": "quick_use_model",
                            "model_id": "gpt-6.3-astra",
                            "url": "javascript:alert(1)"
                        }
                    },
                    {
                        "id": "bad-action",
                        "content": "unsupported action",
                        "publishDate": "2026-12-14T00:00:00Z",
                        "action": {
                            "type": "unknown_action",
                            "model_id": "gpt-6.3-astra"
                        }
                    }
                ]
            }
        });
        let items = parse_announcements(&body);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, "42");
        assert!(items[0].action.as_ref().unwrap().url.is_none());
        assert_eq!(items[1].id, "bad-action");
        assert!(items[1].action.is_none());
    }

    #[test]
    fn disabled_flag_returns_empty_list() {
        let body = json!({
            "data": {
                "announcements_enabled": false,
                "announcements": [
                    { "id": "ignored", "content": "should not appear" }
                ]
            }
        });
        assert!(parse_announcements(&body).is_empty());
    }

    #[test]
    fn missing_id_falls_back_to_content_fingerprint_and_dedupes() {
        let body = json!({
            "announcements": [
                { "content": "same body", "publish_date": "2026-12-10T00:00:00Z" },
                { "content": "same body", "publish_date": "2026-12-10T00:00:00Z" }
            ]
        });
        let items = parse_announcements(&body);
        assert_eq!(items.len(), 1);
        assert!(items[0].id.starts_with("fp_"));
        assert_eq!(items[0].announcement_type, "default");
    }

    #[test]
    fn skips_empty_content_and_isolates_cache_by_base_url() {
        let body = json!({
            "data": {
                "announcements": [
                    { "id": "empty", "content": "   " },
                    { "id": "ok", "content": "hello" }
                ]
            }
        });
        let items = parse_announcements(&body);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "ok");

        let url_a = "https://cache-test-a.example.test/";
        let url_b = "https://cache-test-b.example.test";
        store_announcements(url_a, &items);
        assert_eq!(
            cached_announcements("https://cache-test-a.example.test", false),
            Some(items.clone())
        );
        assert_eq!(cached_announcements(url_b, false), None);
        assert_eq!(cached_announcements(url_a, true), None);
    }
}
