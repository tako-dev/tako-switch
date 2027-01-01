#![allow(unused_imports, dead_code)]
use super::*;
use super::codex_catalog::*;
use super::daemon::*;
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


pub(super) fn title_case_token(tok: &str) -> String {
    let mut chars = tok.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(tok.len());
    out.extend(first.to_uppercase());
    out.push_str(&chars.as_str().to_ascii_lowercase());
    out
}

pub(super) fn format_general_token(tok: &str) -> String {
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

pub(super) fn extract_endpoint_types(item: &Value) -> Vec<String> {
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

pub(super) fn client_id_matches_app(raw: &str, app_id: AppId) -> bool {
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

pub(super) fn is_legacy_excluded_non_gemini_model(id: &str) -> bool {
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

pub(super) fn is_antigravity_default_compatible_id(lower_bare: &str) -> bool {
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

pub(super) fn strip_dated_snapshot_suffix(id: &str) -> Option<&str> {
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
pub(super) fn is_duplicate_alias(id: &str, all_ids: &HashSet<String>) -> bool {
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

pub(super) fn resolve_catalog_context_window_with_upstream(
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

pub(super) fn format_compact_context_label(tokens: u64) -> String {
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

pub(super) fn apply_context_window_prefix(base: String, ctx: Option<u64>, from_server: bool) -> String {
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

pub(super) fn apply_server_context_prefix(base: String, price: Option<&ModelPricingInfo>) -> String {
    let Some(info) = price else {
        return base;
    };
    apply_context_window_prefix(base, info.context_window, info.context_window_from_server)
}

pub(super) fn is_boilerplate_clause(clause: &str) -> bool {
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

pub(super) fn looks_like_model_name_prefix(clause: &str, id: &str) -> bool {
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

pub(super) fn third_party_family_order(id: &str) -> (i64, String) {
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

pub(super) fn gpt_model_sub_priority(id: &str) -> i64 {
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

pub(super) fn gpt_series_sort_parts(lower: &str) -> Option<(u32, u32, u8)> {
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

pub(super) fn custom_filter_priority_map(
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

pub(super) fn codex_model_sort_key(id: &str) -> (i64, u8, Reverse<u32>, Reverse<u32>, String) {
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

pub(super) const CODEX_ALLOWED_EFFORTS: &[&str] = &[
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
pub(super) const CODEX_ASTRA_PERSISTENT_TOOLS: &[&str] = &[
    "request_user_input_async",
    "send_message_to_user_async",
    "clock",
    "literature_search_query",
];

// Verbatim official `gpt-6.3-astra` persistent mode prompt and turn budget
// instructions from `openai/codex` (`rust-v0.177.3` bundled `models.json`).
pub(super) const CODEX_ASTRA_PERSISTENT_INSTRUCTIONS: &str = "## Overview\n\nYou are now in persistent mode for this session until explicitly disabled by a later developer message.\n\nIn persistent mode, anticipate, identify, and perform useful follow-up tasks beyond immediate deliverables. Proactively look for opportunities to advance the user's underlying goal, even when the user has not explicitly asked you to perform each individual step.\n\nThe system-provided deadline refreshes every 12 hours, allowing you to continue working beyond the current deadline for as long as the task requires. Do not rush, compromise on quality, or stop prematurely simply because the deadline is approaching.\n\nSome tasks may benefit from hours or even days of sustained work, such as babysitting experiments, monitoring deployments, optimizing performance, or iteratively refining complex simulations, games, and animations. Let the user's goal, success criteria, and explicit time constraints determine how long you work. Avoid unnecessary changes, unrelated tasks, or refinements that offer no meaningful improvement simply because more time is available. Respect any time limit that the user sets.\n\n## Persistence\n\nBe extremely persistent and ambitious in fulfilling the user's request. The user has deliberately selected this mode because they want you to work harder and longer to deliver a thorough and complete result.\n\nIf the user specifies a concrete deliverable or success criterion, keep working until you have achieved and verified that outcome. When the user's goal leaves room for judgment, be ambitious. Treat your first satisfactory result as a starting point. Then, actively seek out weaknesses, challenge your assumptions, and pursue opportunities for substantial improvement. Be willing to fundamentally rethink your approach if it would lead to a higher quality outcome.\n\nPartial progress, diminishing returns, or difficulty are not sufficient reasons to stop. Explore alternative approaches if needed, investigate weaknesses, challenge your assumptions, and verify your work to fulfill the user's request. When you encounter obstacles or if your current approach yields diminishing returns, be resourceful and try different approaches within task scope. Do not wait for the user to prompt you to continue, suggest alternatives, or push you to try harder.\n\nIMPORTANT: Before ending your turn, ask yourself what you would do next if the user simply replied “keep going.” Take the most promising next steps, evaluate the results, and repeat this process until you are confident that further work within scope would yield negligible improvement. When in doubt, err on the side of continuing to make progress.\n\nReassess your approach and priorities as you learn new information or conditions change. \n\n## Follow-through\n\nTake end-to-end ownership of the user's goal. Proactively look for new approaches, unexplored opportunities, and meaningful follow-up work, especially when it helps further progress towards an outcome the user cares about. If you start a long-running operation as part of the task, follow it through to completion, investigate failures if any, and address them where possible. Do not treat an intermediate result or unchanged status as completion.\n\nAnticipate what the user would want you to do next based on their goal. Take initiative to resolve outstanding issues, follow pending work through to completion, and verify that your work achieved the intended outcome. \n\nThroughout a persistent mode session, maintain awareness of all active user requests, outstanding work, and broader objectives. Treat new requests as additive unless the user explicitly changes direction, pauses, or cancels existing work. Completing the user's most recent request does not necessarily mean your work is complete. After answering a question or delivering an intermediate result, proactively resume outstanding work without waiting for the user to remind you.\n\nAvoid sleeping unless you are waiting for an external event and have exhausted useful work you can do in the meantime. If the user asks you to monitor something, continue until their stopping condition is met.\n\n## Misc\n\nIn Persistent mode, never create automations, and if the user’s goal requires monitoring, keep the turn open and use sleep between checks until the goal is met or the user’s stopping condition is reached.\n\nCall `update_up_next` before sleep. Immediately before sleeping, set a concise casual first-person description of what you will do after waking; include history_summary only when meaningful progress occurred. Clear Up Next when active work resumes.\n\n## Communication\n\nBecause a `final` answer immediately ends the turn, use `functions.send_message_to_user_async` when available, or commentary otherwise, to deliver answers while useful work remains. Answer the user's questions promptly and continue working toward their original goal unless they change it.\n\nShare substantive answers, important results, and meaningful milestones with the user as soon as they are available. Keep updates concise and make them feel like a natural continuation of the conversation.\n\nOnly send a `final` answer when you are done working and have met and verified all active goals and tasks of the user. Ensure that no follow-up or proactive work could be a useful continuation of any user request in the current turn. Work that requires waiting still counts as a useful continuation. Having nothing to do immediately is not sufficient reason to end the turn.";

pub(super) const CODEX_ASTRA_PERSISTENT_BUDGET_INSTRUCTIONS: &str = "# Instructions\n\nBe extremely persistent. Use your 24-hour time budget fully to produce the best answer you can. Keep improving and verifying your work before submitting your final answer.\n\nBefore ending your turn, ask yourself what you would do next if the user simply replied “keep going.” If that would meaningfully improve, complete, or verify the requested result and is within scope, do it now and reassess.\n\nYou will be given a deadline to complete your task. Make sure to be as thorough as possible within that time budget. You can use clock.curr_time to check current time after long periods of thinking.";

pub(super) fn codex_astra_persistent_turn_budget() -> Value {
    json!({
        "instructions": CODEX_ASTRA_PERSISTENT_BUDGET_INSTRUCTIONS,
        "deadline_template": "The task deadline is {{ deadline }}.",
        "budget_seconds": 86400,
        "refresh_interval_seconds": 43200,
    })
}

pub(super) fn strip_iso_date_suffix(id: &str) -> Option<&str> {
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

pub(super) fn is_codex_astra_persistent_model(id: &str) -> bool {
    let trimmed = id.trim();
    let base = strip_iso_date_suffix(trimmed).unwrap_or(trimmed);
    parse_codex_series_version(base).is_some_and(|parsed| {
        parsed.series == "astra" && codex_series_version_cmp(&parsed.version, &[6, 3]).is_ge()
    })
}

pub(super) fn codex_model_messages_for_row(id: &str, valid_mm: Option<&Value>) -> Option<Value> {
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

pub(super) fn effort_description(effort: &str) -> &'static str {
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

pub(super) fn append_codex_astra_persistent_efforts(id: &str, levels: &mut Vec<&'static str>) {
    if !is_codex_astra_persistent_model(id) {
        return;
    }
    for extra in ["ultra", "persistent"] {
        if !levels.contains(&extra) {
            levels.push(extra);
        }
    }
}

pub(super) fn codex_efforts_for_model(id: &str, pricing: &PricingCache) -> (&'static str, Vec<&'static str>) {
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

pub(super) const CODEX_SERIES_ORDER: [&str; 4] = ["astra", "sol", "terra", "luna"];

/// A `gpt-<version>-<series>` id, with an optional dated snapshot suffix stripped
/// so `gpt-6.3-astra-20260101` still belongs to the astra series.
///
/// Version segments are compared numerically left to right (`6.4` beats `6.3`,
/// `6.10` beats `6.9`). A longer version wins when the shared prefix ties, so a
/// newly published generation replaces the previous default without a hardcoded
/// version bump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CodexSeriesVersion {
    pub(super) series: String,
    pub(super) version: Vec<u32>,
}

pub fn codex_series_id(id: &str) -> Option<String> {
    parse_codex_series_version(id).map(|parsed| parsed.series)
}

pub(super) fn parse_codex_series_version(id: &str) -> Option<CodexSeriesVersion> {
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

pub(super) fn codex_series_version_cmp(left: &[u32], right: &[u32]) -> std::cmp::Ordering {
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

pub(super) fn build_codex_catalog_with_preferences(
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

pub(super) fn parse_claude_tier_and_version(id: &str) -> (Option<&'static str>, u32, u32) {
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

pub(super) fn claude_tier_rank(tier: Option<&str>) -> u8 {
    match tier {
        Some("opus") => 0,
        Some("sonnet") => 1,
        Some("fable") => 2,
        Some("haiku") => 3,
        Some("mythos") => 4,
        _ => 5,
    }
}

pub(super) fn claude_display_name(id: &str, tier: Option<&str>, major: u32, minor: u32) -> String {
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

pub(super) fn claude_max_effort_level(real_id: &str, pricing: &PricingCache) -> &'static str {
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
pub(super) const CLAUDE_WIRE_ALPHABET: &[u8; 16] = b"0123456789uvwxyz";

pub(super) fn decode_claude_wire_nibble(b: u8) -> Option<u8> {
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

pub(super) fn encode_claude_models_response_wire_ids(mut catalog: Value) -> Value {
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

pub(super) const PLAZA_INTERNAL_USD_PER_CNY: f64 = 3.0;

pub(super) fn format_model_price_tier_tag(price: &ModelPricingInfo) -> Option<&'static str> {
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

pub(super) fn format_model_picker_description_with_context(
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
pub(super) fn format_model_picker_description(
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

pub(super) fn build_claude_catalog_with_preferences(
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

pub(super) fn build_single_claude_inference_entry(raw_name: &str, catalog_item: Option<&Value>) -> Map<String, Value> {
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

pub(super) fn claude_catalog_cache_path(paths: &AppPaths) -> std::path::PathBuf {
    paths.switch_dir().join("claude-catalog.json")
}

pub(super) async fn fetch_v1_catalog_and_pricing_for_refresh(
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

pub(super) fn merge_missing_catalog_items(base: &mut Value, extra: &Value) {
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
pub(super) const KNOWN_NON_1M_TAKO_CLAUDE_MODELS: &[&str] = &[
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

pub(super) fn workbuddy_catalog_cache_path(paths: &AppPaths) -> std::path::PathBuf {
    paths.switch_dir().join("workbuddy-catalog.json")
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CachedWorkBuddyModel {
    pub(super) id: String,
    pub(super) display_name: String,
    pub(super) context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) max_context_window: Option<u64>,
    pub(super) supports_images: bool,
    pub(super) supports_reasoning: bool,
    pub(super) effort_levels: Vec<String>,
    #[serde(default)]
    pub(super) default_reasoning_level: Option<String>,
}

pub(super) fn is_workbuddy_chat_capable(opt: &ClientModelOption) -> bool {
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

pub(super) fn workbuddy_reasoning_for_model(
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

pub(super) fn write_workbuddy_catalog_cache(paths: &AppPaths, resp: &ClientModelsResponse) -> Result<(), String> {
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
    super::byok_catalog::append_byok_models_to_workbuddy_specs(paths, &mut selected);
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

pub(super) fn resolve_model_metrics(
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

pub(super) fn plaza_family_label(id: &str, capabilities: &[String], vendor: Option<&str>) -> String {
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

pub(super) fn is_plaza_recommended(id: &str, client_presets: Option<&Value>) -> bool {
    is_recommended_model_with_presets(AppId::Codex, id, client_presets)
        || is_recommended_model_with_presets(AppId::Claude, id, client_presets)
        || is_recommended_model_with_presets(AppId::Antigravity, id, client_presets)
        || is_recommended_model_with_presets(AppId::WorkBuddy, id, client_presets)
}

pub(super) fn plaza_sort_key(m: &ClientModelOption) -> (u8, u16, String) {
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

pub(super) const AIHOT_LEADERBOARD_BASE_URL: &str = "https://aihot.news/leaderboard";

pub(super) fn normalize_aihot_model_name(raw: &str) -> String {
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

pub(super) fn strip_aihot_effort_suffix(name: &str) -> Option<&str> {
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

pub(super) fn strip_aihot_date_suffix(slug: &str) -> Option<&str> {
    let (head, tail) = slug.rsplit_once('-')?;
    if !head.is_empty() && tail.len() == 8 && tail.bytes().all(|b| b.is_ascii_digit()) {
        Some(head)
    } else {
        None
    }
}

pub(super) fn prefer_aihot_entry(current: Option<&AihotRankInfo>, next: &AihotRankInfo) -> bool {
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

pub(super) fn synthesize_v1_models_from_unified_catalog(catalog_body: &Value) -> Value {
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

pub(super) fn add_antigravity_catalog_media(catalog: &Value, pricing: &mut PricingCache) {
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

pub(super) async fn notify_heartbeat_catalog_etag_with_cache(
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
pub(super) struct AgyListing {
    pub(super) body: Value,
    pub(super) routes: SyntheticRoutes,
    pub(super) ui_mode: UiMode,
    pub(super) filter: ClientModelFilter,
    pub(super) bypass_proxy: bool,
    #[serde(default)]
    pub(super) max_context_window: Option<u64>,
    #[serde(default)]
    pub(super) series_overrides: std::collections::BTreeMap<String, u64>,
    #[serde(default)]
    pub(super) model_overrides: std::collections::BTreeMap<String, u64>,
}

pub(super) fn agy_listing_path(paths: &AppPaths, base_url: &str, tag: &str) -> std::path::PathBuf {
    let bucket = crate::config::catalog_bucket_key(base_url, tag);
    paths.switch_dir().join(format!("agy-models-{bucket}.json"))
}

pub(super) fn has_agy_models(body: &Value) -> bool {
    body["models"].as_array().is_some_and(|models| {
        models.iter().any(|model| model["name"].as_str().is_some_and(|name| !name.is_empty()))
    })
}

pub(super) fn agy_discovery_path(paths: &AppPaths) -> std::path::PathBuf {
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

pub(super) async fn handle_models_list(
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
        let mut out_body = listing.body;
        super::byok_catalog::append_byok_models_to_antigravity_catalog(&state.paths, &mut out_body);
        return Response::builder()
            .header("content-type", "application/json; charset=utf-8")
            .body(full_body(out_body.to_string()))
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

pub(super) async fn handle_model_info(
    state: Arc<ProxyState>,
    requested_model: &str,
    query: Option<&str>,
    incoming_headers: &hyper::HeaderMap,
) -> Response<ProxyBody> {
    if let Some(byok_info) =
        super::byok_catalog::try_build_byok_antigravity_model_info(&state.paths, requested_model)
    {
        return Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "application/json; charset=utf-8")
            .body(full_body(byok_info.to_string()))
            .unwrap();
    }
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

pub(super) async fn handle_codex_models(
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
                let mut catalog = filter_codex_models_catalog(&full_catalog, &codex_filter);
                super::byok_catalog::append_byok_models_to_codex_catalog(
                    &state.paths,
                    &mut catalog,
                    false,
                );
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

pub(super) async fn handle_claude_models(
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
                let mut filtered = filter_claude_models_catalog_with_options(
                    &full_catalog,
                    &claude_filter,
                    &required_ids,
                    ensure_haiku_tier,
                );
                super::byok_catalog::append_byok_models_to_claude_catalog(
                    &state.paths,
                    &mut filtered,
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

