#![allow(unused_imports, dead_code)]
use super::*;
use super::catalog_options::*;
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


pub(super) fn strip_route_prefix(path_and_query: &str, prefix: &str) -> String {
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
pub(super) fn decode_request_body_for_inspection<'a>(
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

pub(super) fn strip_tako_display_prefix(name: &str) -> &str {
    name.strip_prefix(TAKO_DISPLAY_PREFIX).unwrap_or(name)
}

pub(super) fn ensure_tako_display_prefix(obj: &mut Map<String, Value>) {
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
pub(super) fn is_tako_price_tier_description(desc: &str) -> bool {
    const TIER_SUFFIXES: [&str; 4] = [" · 免费", " · 便宜", " · 适中", " · 贵"];
    let trimmed = desc.trim();
    TIER_SUFFIXES.iter().any(|suffix| trimmed.ends_with(suffix))
}

pub(super) fn contains_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(c, '\u{4e00}'..='\u{9fff}' | '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ffef}')
    })
}

pub(super) fn is_synthesized_codex_base_instructions(s: &str) -> bool {
    let trimmed = s.trim();
    trimmed == DEFAULT_CODEX_BASE_INSTRUCTIONS
        || trimmed == LEGACY_V2_CODEX_BASE_INSTRUCTIONS
        || trimmed == LEGACY_DEFAULT_CODEX_BASE_INSTRUCTIONS
}

pub(super) fn is_tako_template_row(row: &Value) -> bool {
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
pub(super) fn codex_gpt_series(slug: &str) -> Option<Vec<u64>> {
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
pub(super) struct OfficialInstructionsTable {
    /// series key (e.g. `[5,1]`) → official instructions
    pub(super) by_series: std::collections::HashMap<Vec<u64>, String>,
    /// instructions of the newest official gpt-* row (any series)
    pub(super) newest: Option<(Vec<u64>, String)>,
}

/// Harvest official `base_instructions` for native `gpt-*` rows from the
/// client-owned `models_cache.json` (captured while logged in officially).
/// Rows bearing our synthesized template or already merged `tako-` artifacts
/// are skipped so a fusion-mode cache round-trip never re-imports our own
/// instructions as "official". Missing/invalid files yield an empty table —
/// callers fall back to the static default.
pub(super) fn load_official_codex_instructions(paths: &AppPaths) -> OfficialInstructionsTable {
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

pub(super) fn harvest_official_instructions_row(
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
pub(super) fn official_or_default_instructions(table: &OfficialInstructionsTable, slug: &str) -> String {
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
pub(super) fn apply_official_base_instructions(rows: &mut [Value], table: &OfficialInstructionsTable) {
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

pub(super) fn collect_official_rows_from_value(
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
    let mut wrapped = json!({ "models": rows });
    super::byok_catalog::append_byok_models_to_codex_catalog(paths, &mut wrapped, true);
    let mut rows = wrapped
        .get_mut("models")
        .and_then(Value::as_array_mut)
        .map(std::mem::take)
        .unwrap_or_default();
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

pub(super) fn read_codex_chatgpt_auth(paths: &AppPaths) -> Option<(String, Option<String>)> {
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

pub(super) async fn fetch_codex_official_models(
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

pub(super) fn migrate_codex_fusion_active_model(paths: &AppPaths, merged_catalog: &Value) {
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
pub(super) fn finalize_local_catalog_rows(rows: &mut [Value]) {
    finalize_local_catalog_rows_impl(rows, false);
}

/// Normalize a modality list against the Codex client schema. `InputModality`
/// is a strict enum (`text` / `image` / `audio`), so any extra value the
/// upstream pricing feed carries (`pdf`, `video`, vendor extensions) must be
/// dropped here — a single unknown variant makes the client reject the whole
/// catalog. Entries are lowercased, deduplicated in first-seen order, and
/// always at least `["text"]`.
pub(super) fn codex_input_modalities_whitelist(mods: &[String]) -> Vec<String> {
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
pub(super) fn normalize_codex_row_input_modalities(obj: &mut Map<String, Value>) {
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

pub(super) fn finalize_local_catalog_rows_impl(rows: &mut [Value], all_proxied: bool) {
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

pub(super) fn extract_codex_astra_persistent_messages_from_catalog(val: &Value) -> Option<Value> {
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

pub(super) fn read_cached_codex_model_messages(paths: &AppPaths, official: Option<&Value>) -> Option<Value> {
    if let Some(mm) = official.and_then(extract_codex_astra_persistent_messages_from_catalog) {
        return Some(mm);
    }
    let cache_path = paths.codex_dir.join("models_cache.json");
    fs::read(&cache_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|val| extract_codex_astra_persistent_messages_from_catalog(&val))
}

pub(super) fn write_codex_catalog(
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

pub(super) async fn refresh_codex_catalog(paths: &AppPaths, mode: AppMode) -> Result<usize, String> {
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

