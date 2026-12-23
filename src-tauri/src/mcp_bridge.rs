use crate::config::{
    read_main_api_key, read_switch_state, resolve_output_dir, write_atomic, AppPaths,
    McpToolsConfig,
};
use crate::mcp_server::build_proxy_aware_client;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const TAKO_MCP_BRIDGE_HEADER: &str = "X-Tako-MCP-Bridge";
const CATALOG_MEMORY_TTL: Duration = Duration::from_secs(300);
const NEGATIVE_PROBE_TTL: Duration = Duration::from_secs(60);
const MAX_INLINE_IMAGE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudLocalInputSpec {
    pub field: String,
    pub kind: String, // "path" | "path_array"
    #[serde(default)]
    pub max_items: Option<usize>,
    #[serde(default)]
    pub max_bytes: usize,
    #[serde(default)]
    pub accept_urls: Option<bool>,
    #[serde(default)]
    pub accept_data_uri: Option<bool>,
    #[serde(default)]
    pub mime_prefix: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudToolTakoMeta {
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub paid_non_idempotent: Option<bool>,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub local_inputs: Vec<CloudLocalInputSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudMcpCatalog {
    pub schema_version: u64,
    #[serde(default)]
    pub protocol_version: String,
    #[serde(default)]
    pub etag: String,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub tools: Vec<Value>,
}

impl CloudMcpCatalog {
    pub fn find_tool(&self, name: &str) -> Option<&Value> {
        self.tools
            .iter()
            .find(|t| t.get("name").and_then(Value::as_str) == Some(name))
    }

    pub fn has_tool(&self, name: &str) -> bool {
        self.find_tool(name).is_some()
    }
}

#[derive(Debug, Clone, Deserialize)]
struct CloudAsyncMeta {
    status: String,
    #[serde(default)]
    poll_tool: Option<String>,
    #[serde(default)]
    task_id: Option<String>,
    #[serde(default)]
    poll_args: Option<Value>,
    #[serde(default)]
    interval_ms: Option<u64>,
    #[serde(default)]
    default_timeout_secs: Option<u64>,
    #[serde(default)]
    resume_hint: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct CloudArtifactMeta {
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    target_field: Option<String>,
    #[serde(default)]
    target_dir_field: Option<String>,
    #[serde(default)]
    sibling_of: Option<String>,
    #[serde(default)]
    sibling_ext: Option<String>,
    #[serde(default)]
    sibling_suffix: Option<String>,
    #[serde(default)]
    default_prefix: Option<String>,
    #[serde(default)]
    default_ext: Option<String>,
    #[serde(default)]
    filename: Option<String>,
    download_url: String,
    #[serde(default)]
    external: Option<bool>,
    #[serde(default)]
    mime_type: Option<String>,
    #[serde(default)]
    magic_check: Option<String>,
    #[serde(default)]
    inline_image: Option<bool>,
    #[serde(default)]
    result_key: Option<String>,
    #[serde(default)]
    metadata: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskCatalogCacheEntry {
    base_url: String,
    key_fingerprint: String,
    fetched_at_secs: u64,
    catalog: CloudMcpCatalog,
}

#[derive(Debug, Clone)]
struct MemoryCatalogState {
    fetched_at: Instant,
    unsupported_until: Option<Instant>,
    catalog: Option<CloudMcpCatalog>,
}

pub enum CloudBridgeOutcome {
    Unsupported,
    Handled { content: Vec<Value>, is_error: bool },
}

fn memory_cache() -> &'static Mutex<HashMap<String, MemoryCatalogState>> {
    static CACHE: OnceLock<Mutex<HashMap<String, MemoryCatalogState>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn clear_memory_cache() {
    if let Ok(mut map) = memory_cache().lock() {
        map.clear();
    }
}

pub fn clear_memory_cache_for_paths(paths: &AppPaths) {
    let prefix = format!("{}::", paths.tako_dir.display());
    if let Ok(mut map) = memory_cache().lock() {
        map.retain(|k, _| !k.starts_with(&prefix));
    }
}

pub fn is_cloud_bridge_disabled() -> bool {
    std::env::var("TAKO_MCP_CLOUD_BRIDGE")
        .ok()
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "off" | "no"
            )
        })
        .unwrap_or(false)
}

pub fn is_local_only_tool(name: &str) -> bool {
    matches!(name, "tako_deploy_website" | "tako_website_status")
}

fn key_fingerprint(api_key: &str) -> String {
    if api_key.is_empty() {
        return "anon".to_string();
    }
    let prefix: String = api_key.chars().take(8).collect();
    let suffix: String = api_key
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}:{suffix}:{}", api_key.len())
}

fn cache_key(paths: &AppPaths, base_url: &str, api_key: &str) -> String {
    format!(
        "{}::{}::{}",
        paths.tako_dir.display(),
        base_url,
        key_fingerprint(api_key)
    )
}

fn disk_cache_path(paths: &AppPaths) -> PathBuf {
    paths.tako_dir.join("mcp-catalog-cache.json")
}

fn is_valid_catalog(cat: &CloudMcpCatalog) -> bool {
    cat.schema_version >= 1 && !cat.tools.is_empty()
}

fn is_json_content_type(resp: &reqwest::Response) -> bool {
    resp.headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|ct| {
            let low = ct.to_ascii_lowercase();
            low.contains("application/json") || low.contains("+json")
        })
        .unwrap_or(false)
}

fn is_cloud_endpoint_missing(resp: &reqwest::Response) -> bool {
    let status = resp.status().as_u16();
    if matches!(status, 404 | 405 | 501) {
        return true;
    }
    if (200..300).contains(&status) && !is_json_content_type(resp) {
        return true;
    }
    false
}

fn read_disk_cache(paths: &AppPaths, base_url: &str, api_key: &str) -> Option<CloudMcpCatalog> {
    let raw = std::fs::read_to_string(disk_cache_path(paths)).ok()?;
    let entry: DiskCatalogCacheEntry = serde_json::from_str(&raw).ok()?;
    if entry.base_url == base_url
        && entry.key_fingerprint == key_fingerprint(api_key)
        && is_valid_catalog(&entry.catalog)
    {
        Some(entry.catalog)
    } else {
        None
    }
}

fn write_disk_cache(paths: &AppPaths, base_url: &str, api_key: &str, catalog: &CloudMcpCatalog) {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let entry = DiskCatalogCacheEntry {
        base_url: base_url.to_string(),
        key_fingerprint: key_fingerprint(api_key),
        fetched_at_secs: now_secs,
        catalog: catalog.clone(),
    };
    if let Ok(bytes) = serde_json::to_vec_pretty(&entry) {
        let _ = write_atomic(&disk_cache_path(paths), &bytes, false);
    }
}

pub fn read_cached_cloud_tool_names(paths: &AppPaths) -> Vec<String> {
    let Ok(raw) = std::fs::read_to_string(disk_cache_path(paths)) else {
        return Vec::new();
    };
    let Ok(entry) = serde_json::from_str::<DiskCatalogCacheEntry>(&raw) else {
        return Vec::new();
    };
    entry
        .catalog
        .tools
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str).map(ToString::to_string))
        .collect()
}

pub async fn fetch_cloud_catalog(paths: &AppPaths, timeout_secs: u64) -> Option<CloudMcpCatalog> {
    if is_cloud_bridge_disabled() {
        return None;
    }
    let api_key = read_main_api_key(paths)?;
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    if base_url.is_empty() {
        return None;
    }

    let key = cache_key(paths, &base_url, &api_key);
    let now = Instant::now();
    let mem_snapshot = memory_cache()
        .lock()
        .ok()
        .and_then(|m| m.get(&key).cloned());

    if let Some(ref mem) = mem_snapshot {
        if let Some(until) = mem.unsupported_until {
            if now < until {
                return None;
            }
        }
        if let Some(ref cat) = mem.catalog {
            if now.duration_since(mem.fetched_at) < CATALOG_MEMORY_TTL {
                return Some(cat.clone());
            }
        }
    }

    let cached_catalog = mem_snapshot
        .and_then(|m| m.catalog)
        .or_else(|| read_disk_cache(paths, &base_url, &api_key));

    let bypass = crate::network::resolve_bypass_for_state(paths, &state).await;
    let client = build_proxy_aware_client(timeout_secs.max(1), bypass).ok()?;
    let mut req = client
        .get(format!("{base_url}/v1/mcp/capabilities"))
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Accept", "application/json");
    if let Some(ref cat) = cached_catalog {
        if !cat.etag.trim().is_empty() {
            req = req.header("If-None-Match", format!("\"{}\"", cat.etag.trim()));
        }
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(_) => {
            if let Some(cat) = cached_catalog {
                if let Ok(mut map) = memory_cache().lock() {
                    map.insert(
                        key,
                        MemoryCatalogState {
                            fetched_at: now,
                            unsupported_until: None,
                            catalog: Some(cat.clone()),
                        },
                    );
                }
                return Some(cat);
            }
            return None;
        }
    };

    if resp.status().as_u16() == 304 {
        if let Some(cat) = cached_catalog {
            if let Ok(mut map) = memory_cache().lock() {
                map.insert(
                    key,
                    MemoryCatalogState {
                        fetched_at: now,
                        unsupported_until: None,
                        catalog: Some(cat.clone()),
                    },
                );
            }
            return Some(cat);
        }
    }

    if is_cloud_endpoint_missing(&resp) {
        if let Ok(mut map) = memory_cache().lock() {
            map.insert(
                key,
                MemoryCatalogState {
                    fetched_at: now,
                    unsupported_until: Some(now + NEGATIVE_PROBE_TTL),
                    catalog: None,
                },
            );
        }
        return None;
    }

    if !resp.status().is_success() {
        return cached_catalog;
    }

    let parsed = match resp.json::<CloudMcpCatalog>().await {
        Ok(c) if is_valid_catalog(&c) => c,
        _ => {
            if let Ok(mut map) = memory_cache().lock() {
                map.insert(
                    key,
                    MemoryCatalogState {
                        fetched_at: now,
                        unsupported_until: Some(now + NEGATIVE_PROBE_TTL),
                        catalog: None,
                    },
                );
            }
            return None;
        }
    };

    if let Ok(mut map) = memory_cache().lock() {
        map.insert(
            key,
            MemoryCatalogState {
                fetched_at: now,
                unsupported_until: None,
                catalog: Some(parsed.clone()),
            },
        );
    }
    write_disk_cache(paths, &base_url, &api_key, &parsed);
    Some(parsed)
}

fn extract_tool_tako_meta(tool: &Value) -> Option<CloudToolTakoMeta> {
    let raw = tool.get("_meta")?.get("tako")?;
    serde_json::from_value::<CloudToolTakoMeta>(raw.clone()).ok()
}

pub fn is_cloud_tool_enabled(tool: &Value, cfg: &McpToolsConfig) -> bool {
    let name = tool.get("name").and_then(Value::as_str).unwrap_or("");
    let category = extract_tool_tako_meta(tool)
        .and_then(|m| m.category)
        .unwrap_or_default()
        .to_ascii_lowercase();

    match category.as_str() {
        "image" => return cfg.image,
        "video" => return cfg.video,
        "audio" | "music" => return cfg.audio,
        "search" => return cfg.search,
        "consult" => return cfg.consult,
        "account" => return true,
        "web_page" => return cfg.web_page,
        _ => {}
    }

    match name {
        "tako_generate_image" => cfg.image,
        "tako_generate_video" => cfg.video,
        "tako_generate_audio" | "tako_generate_music" => cfg.audio,
        "tako_web_search" => cfg.search,
        "tako_consult" => cfg.consult,
        "tako_deploy_website" | "tako_website_status" => cfg.web_page,
        // Account & any future new cloud tools are enabled by default
        _ => true,
    }
}

pub fn is_cloud_tool_enabled_by_name(
    catalog: &CloudMcpCatalog,
    name: &str,
    cfg: &McpToolsConfig,
) -> bool {
    if let Some(tool) = catalog.find_tool(name) {
        is_cloud_tool_enabled(tool, cfg)
    } else {
        true
    }
}

pub fn filter_cloud_tools_for_config(
    catalog: &CloudMcpCatalog,
    cfg: &McpToolsConfig,
) -> Vec<Value> {
    catalog
        .tools
        .iter()
        .filter(|t| is_cloud_tool_enabled(t, cfg))
        .map(|t| {
            let mut cloned = t.clone();
            if let Some(obj) = cloned.as_object_mut() {
                obj.remove("_meta");
            }
            cloned
        })
        .collect()
}

fn expand_user_path(paths: &AppPaths, raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return paths.home.clone();
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        paths.home.join(rest)
    } else {
        PathBuf::from(trimmed)
    }
}

fn detect_image_format_from_bytes(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some((".png", "image/png"));
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some((".jpg", "image/jpeg"));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some((".webp", "image/webp"));
    }
    if bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        return Some((".gif", "image/gif"));
    }
    None
}

fn detect_upload_mime(path: &Path, bytes: &[u8], mime_prefix: Option<&str>) -> &'static str {
    if let Some(prefix) = mime_prefix {
        if prefix.starts_with("image/") {
            if let Some((_, mime)) = detect_image_format_from_bytes(bytes) {
                return mime;
            }
            return match path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .as_deref()
            {
                Some("png") => "image/png",
                Some("webp") => "image/webp",
                Some("gif") => "image/gif",
                _ => "image/jpeg",
            };
        }
        if prefix.starts_with("audio/") {
            return match path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .as_deref()
            {
                Some("mp3") => "audio/mpeg",
                Some("m4a" | "mp4") => "audio/mp4",
                Some("ogg" | "opus") => "audio/ogg",
                Some("flac") => "audio/flac",
                Some("aac") => "audio/aac",
                _ => "audio/wav",
            };
        }
    }
    if let Some((_, mime)) = detect_image_format_from_bytes(bytes) {
        return mime;
    }
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("mp3") => "audio/mpeg",
        Some("m4a" | "mp4") => "audio/mp4",
        Some("wav") => "audio/wav",
        Some("ogg" | "opus") => "audio/ogg",
        Some("flac") => "audio/flac",
        Some("aac") => "audio/aac",
        _ => "application/octet-stream",
    }
}

fn sanitize_header_filename(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    if out.is_empty() {
        "upload.bin".to_string()
    } else {
        out
    }
}

enum UploadOutcome {
    Ref(String),
    Unsupported,
    Err(String),
}

async fn upload_local_input(
    client: &Client,
    paths: &AppPaths,
    base_url: &str,
    api_key: &str,
    raw_path: &str,
    spec: &CloudLocalInputSpec,
) -> UploadOutcome {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || trimmed.starts_with("tako_upload://") {
        return UploadOutcome::Ref(trimmed.to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("data:") {
        if spec.accept_data_uri == Some(false) {
            return UploadOutcome::Err(format!("参数 `{}` 不支持 data URI", spec.field));
        }
        return UploadOutcome::Ref(trimmed.to_string());
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        if !spec.accept_urls.unwrap_or(false) {
            return UploadOutcome::Err(format!(
                "参数 `{}` 需要本地文件路径（不支持直接传入 URL）",
                spec.field
            ));
        }
        return UploadOutcome::Ref(trimmed.to_string());
    }

    let file_path = expand_user_path(paths, trimmed);
    let bytes = match tokio::fs::read(&file_path).await {
        Ok(b) => b,
        Err(e) => {
            return UploadOutcome::Err(format!(
                "读取本地文件 `{}` ({}) 失败: {e}",
                file_path.display(),
                spec.field
            ));
        }
    };
    if bytes.is_empty() {
        return UploadOutcome::Err(format!(
            "输入文件为空 ({}): {}",
            spec.field,
            file_path.display()
        ));
    }
    if spec.max_bytes > 0 && bytes.len() > spec.max_bytes {
        return UploadOutcome::Err(format!(
            "输入文件超出大小限制 ({} > {} 字节): {}",
            bytes.len(),
            spec.max_bytes,
            file_path.display()
        ));
    }

    let mime = detect_upload_mime(&file_path, &bytes, spec.mime_prefix.as_deref());
    let leaf = file_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("upload.bin");

    let resp = match client
        .post(format!("{base_url}/v1/mcp/uploads"))
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", mime)
        .header("X-Filename", sanitize_header_filename(leaf))
        .body(bytes)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return UploadOutcome::Err(format!(
                "上传本地文件 `{}` 失败: {e}",
                file_path.display()
            ));
        }
    };

    if is_cloud_endpoint_missing(&resp) {
        return UploadOutcome::Unsupported;
    }
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return UploadOutcome::Err(format!(
            "上传 `{}` 失败 (HTTP {status}): {}",
            spec.field,
            truncate_text(&text, 400)
        ));
    }
    let body: Value = match resp.json().await {
        Ok(v) => v,
        Err(e) => return UploadOutcome::Err(format!("解析上传响应失败: {e}")),
    };
    let ref_val = body
        .get("ref")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            body.get("upload_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|id| format!("tako_upload://{id}"))
        });
    match ref_val {
        Some(r) => UploadOutcome::Ref(r),
        None => UploadOutcome::Err(format!("上传接口未返回引用 ({})", spec.field)),
    }
}

enum RpcCallOutcome {
    Unsupported,
    RpcErr(String),
    Ok {
        content: Vec<Value>,
        is_error: bool,
        meta: Option<Value>,
    },
}

async fn call_cloud_rpc(
    client: &Client,
    base_url: &str,
    api_key: &str,
    tool_name: &str,
    args: &Value,
) -> RpcCallOutcome {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": tool_name,
            "arguments": args
        }
    });

    let resp = match client
        .post(format!("{base_url}/v1/mcp"))
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .header(TAKO_MCP_BRIDGE_HEADER, "1")
        .json(&payload)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return RpcCallOutcome::RpcErr(format!(
                "云端 MCP 请求失败（付费任务切勿自动重试）: {e}"
            ));
        }
    };

    if is_cloud_endpoint_missing(&resp) {
        return RpcCallOutcome::Unsupported;
    }
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return RpcCallOutcome::RpcErr(format!(
            "云端 MCP 返回 HTTP {status}: {}",
            truncate_text(&text, 500)
        ));
    }

    let body: Value = match resp.json().await {
        Ok(v) => v,
        Err(e) => {
            return RpcCallOutcome::RpcErr(format!("解析云端 MCP JSON-RPC 响应失败: {e}"));
        }
    };

    if body.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return RpcCallOutcome::Unsupported;
    }
    if let Some(err) = body.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Cloud MCP JSON-RPC error");
        return RpcCallOutcome::RpcErr(msg.to_string());
    }
    let Some(result) = body.get("result") else {
        return RpcCallOutcome::RpcErr("云端 MCP 响应缺少 result 字段".to_string());
    };
    let Some(content) = result.get("content").and_then(Value::as_array) else {
        return RpcCallOutcome::RpcErr("云端 MCP 响应缺少 result.content".to_string());
    };
    let is_error = result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let meta = result.get("_meta").cloned();

    RpcCallOutcome::Ok {
        content: content.clone(),
        is_error,
        meta,
    }
}

fn build_cdn_client(timeout_secs: u64) -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .map_err(|e| format!("初始化媒体下载客户端失败: {e}"))
}

async fn download_artifact_bytes(
    api_client: &Client,
    base_url: &str,
    api_key: &str,
    art: &CloudArtifactMeta,
) -> Result<Vec<u8>, String> {
    let raw_url = art.download_url.trim();
    if raw_url.is_empty() {
        return Err("产物缺少 download_url".to_string());
    }
    let lower = raw_url.to_ascii_lowercase();
    if art.external.unwrap_or(false)
        || lower.starts_with("http://")
        || lower.starts_with("https://")
    {
        // Strict security boundary: NEVER send Tako Bearer token to external CDN URLs.
        let cdn = build_cdn_client(180)?;
        let resp = cdn
            .get(raw_url)
            .send()
            .await
            .map_err(|e| format!("下载外部产物失败: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("外部产物 CDN 返回 HTTP {}", resp.status()));
        }
        return resp
            .bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| format!("读取外部产物字节失败: {e}"));
    }

    if !raw_url.starts_with('/') {
        return Err(format!("拒绝不安全的产物 download_url: {raw_url}"));
    }

    let resp = api_client
        .get(format!("{base_url}{raw_url}"))
        .header("Authorization", format!("Bearer {api_key}"))
        .send()
        .await
        .map_err(|e| format!("下载产物 {raw_url} 失败: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!(
            "产物下载 {raw_url} 返回 HTTP {status}: {}",
            truncate_text(&text, 300)
        ));
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let bytes = resp
        .bytes()
        .await
        .map(|b| b.to_vec())
        .map_err(|e| format!("读取产物响应体失败: {e}"))?;

    if art.magic_check.as_deref() == Some("mp4")
        && (content_type.contains("json") || bytes.first() == Some(&b'{'))
    {
        let meta: Value = serde_json::from_slice(&bytes)
            .map_err(|e| format!("解析视频下载 JSON 失败: {e}"))?;
        let b64 = meta
            .get("b64_json")
            .or_else(|| meta.get("video_base64"))
            .or_else(|| meta.pointer("/data/b64_json"))
            .or_else(|| meta.pointer("/data/0/b64_json"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(encoded) = b64 {
            return STANDARD
                .decode(encoded)
                .map_err(|e| format!("解码视频 base64 失败: {e}"));
        }
        let cdn_url = meta
            .get("url")
            .or_else(|| meta.get("video_url"))
            .or_else(|| meta.pointer("/data/url"))
            .or_else(|| meta.pointer("/data/0/url"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(url) = cdn_url {
            let cdn = build_cdn_client(180)?;
            let cdn_resp = cdn
                .get(url)
                .send()
                .await
                .map_err(|e| format!("下载视频 CDN 失败: {e}"))?;
            if !cdn_resp.status().is_success() {
                return Err(format!("视频 CDN 返回 HTTP {}", cdn_resp.status()));
            }
            return cdn_resp
                .bytes()
                .await
                .map(|b| b.to_vec())
                .map_err(|e| format!("读取视频 CDN 字节失败: {e}"));
        }
        return Err("视频内容 JSON 缺少 url 或 b64_json".to_string());
    }

    Ok(bytes)
}

fn validate_magic_bytes(bytes: &[u8], check: Option<&str>) -> Result<(), String> {
    if bytes.is_empty() {
        return Err("下载到的产物文件为空".to_string());
    }
    match check {
        Some("image") if detect_image_format_from_bytes(bytes).is_none() => {
            return Err(format!("图片产物文件头校验失败（{} 字节）", bytes.len()));
        }
        Some("mp4") if !(bytes.len() >= 12 && &bytes[4..8] == b"ftyp") => {
            return Err(format!("MP4 产物文件头校验失败（{} 字节）", bytes.len()));
        }
        Some("wav")
            if !(bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE") =>
        {
            return Err(format!("WAV 产物文件头校验失败（{} 字节）", bytes.len()));
        }
        Some("audio") => {
            let prefix = String::from_utf8_lossy(&bytes[..bytes.len().min(32)]);
            let trimmed = prefix.trim_start();
            if trimmed.starts_with('{')
                || trimmed.starts_with("<!DOCTYPE")
                || trimmed.starts_with("<html")
            {
                return Err(format!(
                    "音频产物疑似返回了文本错误响应: {}",
                    truncate_text(&String::from_utf8_lossy(bytes), 200)
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

fn sanitize_safe_leaf_filename(raw: &str, fallback: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let leaf = normalized.rsplit('/').next().unwrap_or("").trim();
    let cleaned: String = leaf
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        fallback.to_string()
    } else {
        cleaned
    }
}

fn is_safe_single_leaf(name: &str) -> bool {
    let p = Path::new(name);
    let mut comps = p.components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

fn replace_ext_and_suffix(primary: &Path, suffix: &str, ext_with_dot: &str) -> PathBuf {
    let parent = primary.parent().unwrap_or_else(|| Path::new("."));
    let stem = primary
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("tako-output");
    parent.join(format!("{stem}{suffix}{ext_with_dot}"))
}

fn timestamp_slug() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        .to_string()
}

fn truncate_text(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        format!("{}...", trimmed.chars().take(max_chars).collect::<String>())
    }
}

fn handled_error(msg: impl Into<String>) -> CloudBridgeOutcome {
    let text = msg.into();
    let formatted = if text.starts_with("Error:") {
        text
    } else {
        format!("Error: {text}")
    };
    CloudBridgeOutcome::Handled {
        content: vec![json!({ "type": "text", "text": formatted })],
        is_error: true,
    }
}

pub async fn execute_cloud_tool(
    paths: &AppPaths,
    tool_name: &str,
    original_args: &Value,
    catalog: &CloudMcpCatalog,
) -> CloudBridgeOutcome {
    let Some(api_key) = read_main_api_key(paths) else {
        return handled_error("未检测到 Tako API Key，请先在 Tako Switch 登录或粘贴 cr_ Key");
    };
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    if base_url.is_empty() {
        return handled_error("未配置 Tako 网关地址");
    }

    let bypass = crate::network::resolve_bypass_for_state(paths, &state).await;
    let api_client = match build_proxy_aware_client(180, bypass) {
        Ok(c) => c,
        Err(e) => return handled_error(e),
    };

    // Prepare arguments: inject user's configured default consult_model when omitted,
    // and upload declared local_inputs to POST /v1/mcp/uploads.
    let mut prepared_obj = original_args.as_object().cloned().unwrap_or_default();
    let tool_tako_meta = catalog
        .find_tool(tool_name)
        .and_then(extract_tool_tako_meta);
    let mut consult_images_prepared = false;
    if tool_name == "tako_consult" {
        let has_model = prepared_obj
            .get("model")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if !has_model && !state.mcp.consult_model.trim().is_empty() {
            prepared_obj.insert(
                "model".to_string(),
                Value::String(state.mcp.consult_model.trim().to_string()),
            );
        }
        // The remote MCP accepts https:// and data: URLs but cannot read the
        // caller's disk. Encode local paths here unless the cloud catalog
        // explicitly disallows data URIs on `images` (preferring /v1/mcp/uploads).
        let cloud_disallows_image_data_uri = tool_tako_meta.as_ref().is_some_and(|meta| {
            meta.local_inputs
                .iter()
                .any(|spec| spec.field == "images" && spec.accept_data_uri == Some(false))
        });
        if !cloud_disallows_image_data_uri {
            if let Some(images) = prepared_obj.get("images").cloned() {
                if !images.is_null() {
                    match crate::mcp_server::prepare_consult_images_for_cloud(paths, &images) {
                        Ok(encoded) => {
                            prepared_obj.insert("images".to_string(), encoded);
                            consult_images_prepared = true;
                        }
                        Err(e) => return handled_error(e),
                    }
                }
            }
        }
    }

    if let Some(meta) = tool_tako_meta.as_ref() {
        for spec in &meta.local_inputs {
            let Some(val) = prepared_obj.get(&spec.field).cloned() else {
                continue;
            };
            if val.is_null() || val.as_str().is_some_and(|s| s.trim().is_empty()) {
                continue;
            }
            if consult_images_prepared && tool_name == "tako_consult" && spec.field == "images" {
                if let (Some(max_items), Some(arr)) = (spec.max_items, val.as_array()) {
                    if arr.len() > max_items {
                        return handled_error(format!(
                            "参数 `{}` 最多支持 {max_items} 个文件",
                            spec.field
                        ));
                    }
                }
                continue;
            }
            if spec.kind == "path" {
                let Some(s) = val.as_str() else {
                    return handled_error(format!("参数 `{}` 必须是字符串路径", spec.field));
                };
                match upload_local_input(&api_client, paths, &base_url, &api_key, s, spec).await {
                    UploadOutcome::Ref(r) => {
                        prepared_obj.insert(spec.field.clone(), Value::String(r));
                    }
                    UploadOutcome::Unsupported => return CloudBridgeOutcome::Unsupported,
                    UploadOutcome::Err(e) => return handled_error(e),
                }
            } else if spec.kind == "path_array" {
                let Some(arr) = val.as_array() else {
                    return handled_error(format!("参数 `{}` 必须是路径字符串数组", spec.field));
                };
                if let Some(max_items) = spec.max_items {
                    if arr.len() > max_items {
                        return handled_error(format!(
                            "参数 `{}` 最多支持 {max_items} 个文件",
                            spec.field
                        ));
                    }
                }
                let mut replaced = Vec::with_capacity(arr.len());
                for item in arr {
                    match item {
                        Value::String(raw) => {
                            let trimmed = raw.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            match upload_local_input(
                                &api_client,
                                paths,
                                &base_url,
                                &api_key,
                                trimmed,
                                spec,
                            )
                            .await
                            {
                                UploadOutcome::Ref(r) => replaced.push(Value::String(r)),
                                UploadOutcome::Unsupported => {
                                    return CloudBridgeOutcome::Unsupported;
                                }
                                UploadOutcome::Err(e) => return handled_error(e),
                            }
                        }
                        Value::Object(map) => {
                            // Preserve structured objects such as `{url, detail}` / `{path, detail}`
                            // instead of silently dropping non-string items.
                            let mut obj = map.clone();
                            let source_key = ["path", "data_url", "url"].into_iter().find(|k| {
                                obj.get(*k)
                                    .and_then(Value::as_str)
                                    .is_some_and(|s| !s.trim().is_empty())
                            });
                            if let Some(key) = source_key {
                                let raw = obj
                                    .get(key)
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                match upload_local_input(
                                    &api_client,
                                    paths,
                                    &base_url,
                                    &api_key,
                                    &raw,
                                    spec,
                                )
                                .await
                                {
                                    UploadOutcome::Ref(r) => {
                                        if tool_name == "tako_consult" && key == "path" {
                                            obj.remove("path");
                                            obj.insert("url".to_string(), Value::String(r));
                                        } else {
                                            obj.insert(key.to_string(), Value::String(r));
                                        }
                                        replaced.push(Value::Object(obj));
                                    }
                                    UploadOutcome::Unsupported => {
                                        return CloudBridgeOutcome::Unsupported;
                                    }
                                    UploadOutcome::Err(e) => return handled_error(e),
                                }
                            } else {
                                replaced.push(Value::Object(obj));
                            }
                        }
                        other => replaced.push(other.clone()),
                    }
                }
                prepared_obj.insert(spec.field.clone(), Value::Array(replaced));
            }
        }
    }

    // Step 2: Execute cloud JSON-RPC tools/call
    let prepared_args = Value::Object(prepared_obj);
    let (mut cur_content, mut cur_is_error, mut cur_meta) =
        match call_cloud_rpc(&api_client, &base_url, &api_key, tool_name, &prepared_args).await {
            RpcCallOutcome::Unsupported => return CloudBridgeOutcome::Unsupported,
            RpcCallOutcome::RpcErr(e) => return handled_error(e),
            RpcCallOutcome::Ok {
                content,
                is_error,
                meta,
            } => (content, is_error, meta),
        };

    // Step 3: Generic async polling loop (_meta.tako_async)
    let mut async_meta: Option<CloudAsyncMeta> = cur_meta
        .as_ref()
        .and_then(|m| m.get("tako_async"))
        .and_then(|v| serde_json::from_value(v.clone()).ok());

    if !cur_is_error {
        if let Some(ref am) = async_meta {
            if am.status == "pending" && am.poll_tool.as_deref().is_some_and(|s| !s.is_empty()) {
                let timeout_secs = original_args
                    .get("wait_timeout_secs")
                    .and_then(Value::as_u64)
                    .map(|v| v.clamp(5, 600))
                    .unwrap_or_else(|| am.default_timeout_secs.unwrap_or(180));
                let deadline = Instant::now() + Duration::from_secs(timeout_secs);

                while !cur_is_error {
                    let Some(ref cur_am) = async_meta else {
                        break;
                    };
                    if cur_am.status != "pending" {
                        break;
                    }
                    let Some(poll_tool) = cur_am
                        .poll_tool
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                    else {
                        break;
                    };
                    if Instant::now() >= deadline {
                        let summary = json!({
                            "status": "processing",
                            "task_id": cur_am.task_id,
                            "message": cur_am.resume_hint.as_deref().unwrap_or(
                                "Task is still processing. Pass resume_task_id later instead of submitting a new paid job."
                            )
                        });
                        return CloudBridgeOutcome::Handled {
                            content: vec![json!({
                                "type": "text",
                                "text": serde_json::to_string_pretty(&summary).unwrap_or_else(|_| summary.to_string())
                            })],
                            is_error: false,
                        };
                    }

                    let interval_ms = cur_am.interval_ms.unwrap_or(3000).max(1);
                    tokio::time::sleep(Duration::from_millis(interval_ms)).await;

                    let poll_args = cur_am.poll_args.clone().unwrap_or_else(|| json!({}));
                    match call_cloud_rpc(&api_client, &base_url, &api_key, poll_tool, &poll_args)
                        .await
                    {
                        RpcCallOutcome::Ok {
                            content,
                            is_error,
                            meta,
                        } => {
                            cur_content = content;
                            cur_is_error = is_error;
                            cur_meta = meta;
                            async_meta = cur_meta
                                .as_ref()
                                .and_then(|m| m.get("tako_async"))
                                .and_then(|v| serde_json::from_value(v.clone()).ok());
                        }
                        RpcCallOutcome::RpcErr(e) => {
                            return handled_error(format!(
                                "{e} (task_id={}; 请传入 resume_task_id 恢复，切勿重新提交付费任务)",
                                cur_am.task_id.as_deref().unwrap_or("unknown")
                            ));
                        }
                        RpcCallOutcome::Unsupported => {
                            return handled_error(format!(
                                "轮询云端任务接口不可用 (task_id={}; 请传入 resume_task_id 恢复)",
                                cur_am.task_id.as_deref().unwrap_or("unknown")
                            ));
                        }
                    }
                }
            }
        }
    }

    if cur_is_error {
        return CloudBridgeOutcome::Handled {
            content: cur_content,
            is_error: true,
        };
    }

    // Step 4: Download & atomically persist _meta.tako_artifacts to local disk
    let artifacts: Vec<CloudArtifactMeta> = cur_meta
        .as_ref()
        .and_then(|m| m.get("tako_artifacts"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();

    if artifacts.is_empty() {
        return CloudBridgeOutcome::Handled {
            content: cur_content,
            is_error: false,
        };
    }

    let forbid_overwrite = original_args
        .get("overwrite")
        .and_then(Value::as_bool)
        == Some(false);
    let default_out_dir = resolve_output_dir(paths, &state.mcp.output_dir);
    let mut saved_by_field: HashMap<String, PathBuf> = HashMap::new();
    let mut saved_additions = Map::new();
    let mut saved_stems: Vec<Value> = Vec::new();
    let mut extra_content: Vec<Value> = Vec::new();
    let mut default_stems_dir: Option<PathBuf> = None;

    for (idx, art) in artifacts.iter().enumerate() {
        let bytes = match download_artifact_bytes(&api_client, &base_url, &api_key, art).await {
            Ok(b) => b,
            Err(e) => {
                return handled_error(format!(
                    "下载产物 ({}) 失败: {e}",
                    art.role.as_deref().unwrap_or("file")
                ));
            }
        };
        if let Err(e) = validate_magic_bytes(&bytes, art.magic_check.as_deref()) {
            return handled_error(e);
        }

        let dest_path = if let Some(dir_field) = art.target_dir_field.as_deref() {
            let target_dir = if let Some(raw_dir) = original_args
                .get(dir_field)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                expand_user_path(paths, raw_dir)
            } else if let Some(raw_out) = original_args
                .get("output_path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let p = expand_user_path(paths, raw_out);
                p.parent().map(Path::to_path_buf).unwrap_or_else(|| default_out_dir.clone())
            } else {
                default_stems_dir
                    .get_or_insert_with(|| {
                        let prefix = art.default_prefix.as_deref().unwrap_or("tako-artifacts");
                        default_out_dir.join(format!("{prefix}-{}", timestamp_slug()))
                    })
                    .clone()
            };

            let fallback = format!("file_{}.bin", idx + 1);
            let safe_leaf = sanitize_safe_leaf_filename(
                art.filename.as_deref().unwrap_or(&fallback),
                &fallback,
            );
            if !is_safe_single_leaf(&safe_leaf) {
                return handled_error(format!("拒绝写入不安全的文件名: {safe_leaf}"));
            }
            target_dir.join(safe_leaf)
        } else {
            let explicit_target = art
                .target_field
                .as_deref()
                .and_then(|f| original_args.get(f))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());

            if let Some(p) = explicit_target {
                expand_user_path(paths, p)
            } else if let Some(primary) = art
                .sibling_of
                .as_deref()
                .and_then(|k| saved_by_field.get(k))
            {
                if let Some(suffix) = art.sibling_suffix.as_deref().filter(|s| !s.is_empty()) {
                    if let Some(dot_idx) = suffix.rfind('.') {
                        replace_ext_and_suffix(primary, &suffix[..dot_idx], &suffix[dot_idx..])
                    } else {
                        replace_ext_and_suffix(primary, suffix, ".bin")
                    }
                } else {
                    let ext = art
                        .sibling_ext
                        .as_deref()
                        .or(art.default_ext.as_deref())
                        .unwrap_or(".bin");
                    let ext_with_dot = if ext.starts_with('.') {
                        ext.to_string()
                    } else {
                        format!(".{ext}")
                    };
                    replace_ext_and_suffix(primary, "", &ext_with_dot)
                }
            } else {
                let mut ext = art.default_ext.as_deref().unwrap_or(".bin").to_string();
                if art.magic_check.as_deref() == Some("image") {
                    if let Some((det_ext, _)) = detect_image_format_from_bytes(&bytes) {
                        ext = det_ext.to_string();
                    }
                }
                if !ext.starts_with('.') {
                    ext = format!(".{ext}");
                }
                let prefix = art.default_prefix.as_deref().unwrap_or("tako-output");
                default_out_dir.join(format!("{prefix}-{}{ext}", timestamp_slug()))
            }
        };

        if forbid_overwrite && dest_path.exists() {
            return handled_error(format!(
                "目标文件已存在且设置了 overwrite=false: {}",
                dest_path.display()
            ));
        }
        if let Err(e) = write_atomic(&dest_path, &bytes, false) {
            return handled_error(format!("写入产物文件 {} 失败: {e}", dest_path.display()));
        }

        let dest_str = dest_path.to_string_lossy().to_string();
        if let Some(tf) = art.target_field.as_deref() {
            saved_by_field.insert(tf.to_string(), dest_path.clone());
        }
        if art.role.as_deref() == Some("stem") {
            let mut item = art.metadata.clone().unwrap_or_default();
            item.insert("saved_path".to_string(), Value::String(dest_str));
            item.insert("bytes".to_string(), json!(bytes.len()));
            saved_stems.push(Value::Object(item));
        } else if let Some(rk) = art.result_key.as_deref() {
            saved_additions.insert(rk.to_string(), Value::String(dest_str));
            if art.role.as_deref() == Some("primary") {
                saved_additions.insert("bytes".to_string(), json!(bytes.len()));
            }
        }

        if art.inline_image.unwrap_or(false) && bytes.len() <= MAX_INLINE_IMAGE_BYTES {
            let mime = detect_image_format_from_bytes(&bytes)
                .map(|(_, m)| m)
                .or(art.mime_type.as_deref())
                .unwrap_or("image/png");
            extra_content.push(json!({
                "type": "image",
                "data": STANDARD.encode(&bytes),
                "mimeType": mime
            }));
        }
    }

    if !saved_stems.is_empty() {
        saved_additions.insert("saved_files".to_string(), Value::Array(saved_stems));
    }

    // Merge local saved paths into the first text item's JSON summary.
    let mut final_content: Vec<Value> = Vec::with_capacity(cur_content.len() + extra_content.len());
    let mut merged = false;
    for item in cur_content {
        if !merged && item.get("type").and_then(Value::as_str) == Some("text") {
            merged = true;
            let text = item.get("text").and_then(Value::as_str).unwrap_or("");
            if let Ok(mut parsed) = serde_json::from_str::<Map<String, Value>>(text) {
                for (k, v) in &saved_additions {
                    parsed.insert(k.clone(), v.clone());
                }
                let pretty = serde_json::to_string_pretty(&Value::Object(parsed))
                    .unwrap_or_else(|_| text.to_string());
                final_content.push(json!({ "type": "text", "text": pretty }));
                continue;
            }
            let extra_json = serde_json::to_string_pretty(&Value::Object(saved_additions.clone()))
                .unwrap_or_default();
            final_content.push(json!({
                "type": "text",
                "text": format!("{text}\n{extra_json}")
            }));
        } else {
            final_content.push(item);
        }
    }
    if !merged {
        let pretty = serde_json::to_string_pretty(&Value::Object(saved_additions))
            .unwrap_or_default();
        final_content.push(json!({ "type": "text", "text": pretty }));
    }
    final_content.extend(extra_content);

    CloudBridgeOutcome::Handled {
        content: final_content,
        is_error: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{save_switch_auth, save_switch_state};
    use crate::mcp_server::handle_jsonrpc_message;
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    };
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn read_http_request(sock: &mut tokio::net::TcpStream) -> (String, HashMap<String, String>, Vec<u8>) {
        let mut raw = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut header_end: Option<usize> = None;
        let mut content_len: usize = 0;

        loop {
            let n = sock.read(&mut chunk).await.unwrap();
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&chunk[..n]);
            if header_end.is_none() {
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = Some(pos + 4);
                    let head = String::from_utf8_lossy(&raw[..pos + 4]);
                    for line in head.lines().skip(1) {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.trim().eq_ignore_ascii_case("content-length") {
                                content_len = v.trim().parse::<usize>().unwrap_or(0);
                            }
                        }
                    }
                }
            }
            if let Some(hend) = header_end {
                if raw.len() >= hend + content_len {
                    break;
                }
            }
        }

        let hend = header_end.unwrap_or(raw.len());
        let head = String::from_utf8_lossy(&raw[..hend]).to_string();
        let mut lines = head.lines();
        let first_line = lines.next().unwrap_or("").to_string();
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        let body = raw[hend..].to_vec();
        (first_line, headers, body)
    }

    async fn write_http_response(
        sock: &mut tokio::net::TcpStream,
        status: &str,
        extra_headers: &[(&str, &str)],
        body: &[u8],
    ) {
        let mut head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
        for (k, v) in extra_headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        sock.write_all(head.as_bytes()).await.unwrap();
        sock.write_all(body).await.unwrap();
    }

    fn make_cloud_catalog(etag: &str) -> Value {
        json!({
            "schema_version": 1,
            "protocol_version": "2025-11-25",
            "etag": etag,
            "instructions": "Cloud authoritative instructions v2026-12",
            "tools": [
                {
                    "name": "tako_generate_image",
                    "description": "Cloud image tool",
                    "inputSchema": { "type": "object", "properties": { "prompt": { "type": "string" } }, "required": ["prompt"] },
                    "_meta": { "tako": { "category": "image", "paid_non_idempotent": true } }
                },
                {
                    "name": "tako_generate_3d",
                    "description": "Brand new cloud-only 3D generator",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "prompt": { "type": "string" },
                            "reference_image_path": { "type": "string" },
                            "output_path": { "type": "string" }
                        },
                        "required": ["prompt"]
                    },
                    "_meta": {
                        "tako": {
                            "category": "3d",
                            "paid_non_idempotent": true,
                            "local_inputs": [
                                {
                                    "field": "reference_image_path",
                                    "kind": "path",
                                    "max_bytes": 1048576,
                                    "accept_urls": true,
                                    "mime_prefix": "image/"
                                }
                            ]
                        }
                    }
                },
                {
                    "name": "tako_generate_music",
                    "description": "Cloud music tool",
                    "inputSchema": { "type": "object", "properties": { "prompt": { "type": "string" } } },
                    "_meta": { "tako": { "category": "music", "paid_non_idempotent": true } }
                }
            ]
        })
    }

    #[tokio::test]
    async fn cloud_bridge_catalog_etag_toggles_and_local_web_page_preserved() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let saw_if_none_match = Arc::new(AtomicBool::new(false));
        let saw_flag = saw_if_none_match.clone();
        let cap_calls = Arc::new(AtomicUsize::new(0));
        let cap_calls_srv = cap_calls.clone();

        let server = tokio::spawn(async move {
            let catalog_body = serde_json::to_vec(&make_cloud_catalog("etag-rs-1")).unwrap();
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let (first_line, headers, _) = read_http_request(&mut sock).await;
                assert!(first_line.starts_with("GET /v1/mcp/capabilities "));
                assert_eq!(headers.get("authorization").map(String::as_str), Some("Bearer cr_rs_test_1234"));
                cap_calls_srv.fetch_add(1, Ordering::SeqCst);
                if headers.get("if-none-match").map(String::as_str) == Some("\"etag-rs-1\"") {
                    saw_flag.store(true, Ordering::SeqCst);
                    write_http_response(&mut sock, "304 Not Modified", &[("ETag", "\"etag-rs-1\"")], b"").await;
                } else {
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        &[("Content-Type", "application/json"), ("ETag", "\"etag-rs-1\"")],
                        &catalog_body,
                    )
                    .await;
                }
            }
        });

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_rs_test_1234"), None, None).unwrap();
        let mut st = read_switch_state(&paths);
        st.base_url = format!("http://{addr}");
        st.mcp.image = false;
        st.mcp.web_page = true;
        save_switch_state(&paths, &st).unwrap();

        // 1. initialize gets cloud instructions + local web_page hint
        let init_resp = handle_jsonrpc_message(
            &paths,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}),
        )
        .await
        .unwrap();
        let instr = init_resp["result"]["instructions"].as_str().unwrap();
        assert!(instr.contains("Cloud authoritative instructions v2026-12"));
        assert!(instr.contains("tako_deploy_website"));

        // 2. tools/list hits memory cache, strips _meta, respects image=false toggle, keeps local web_page tools
        let list_resp = handle_jsonrpc_message(
            &paths,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        )
        .await
        .unwrap();
        let tools = list_resp["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(!names.contains(&"tako_generate_image"), "image=false must hide cloud image tool");
        assert!(names.contains(&"tako_generate_3d"), "new cloud-only tool must appear automatically");
        assert!(names.contains(&"tako_generate_music"));
        assert!(names.contains(&"tako_deploy_website"));
        assert!(names.contains(&"tako_website_status"));
        for t in tools {
            assert!(t.get("_meta").is_none(), "_meta must be stripped from public tools/list");
        }
        assert_eq!(cap_calls.load(Ordering::SeqCst), 1);

        // 3. Direct call to disabled tool is rejected locally before hitting /v1/mcp
        let disabled_resp = handle_jsonrpc_message(
            &paths,
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"tako_generate_image","arguments":{"prompt":"cat"}}}),
        )
        .await
        .unwrap();
        assert_eq!(disabled_resp["result"]["isError"], json!(true));
        assert!(disabled_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("已在 Tako Switch 中关闭"));

        // 4. Cached cloud tool names are persisted on disk
        let cached_names = read_cached_cloud_tool_names(&paths);
        assert!(cached_names.contains(&"tako_generate_3d".to_string()));

        // 5. After clearing memory cache, disk ETag triggers If-None-Match -> 304 Not Modified
        clear_memory_cache_for_paths(&paths);
        let list_resp_2 = handle_jsonrpc_message(
            &paths,
            json!({"jsonrpc":"2.0","id":4,"method":"tools/list"}),
        )
        .await
        .unwrap();
        let names2: Vec<&str> = list_resp_2["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(names2.contains(&"tako_generate_3d"));
        assert!(saw_if_none_match.load(Ordering::SeqCst));
        assert_eq!(cap_calls.load(Ordering::SeqCst), 2);

        server.await.unwrap();
    }

    #[tokio::test]
    async fn cloud_bridge_new_tool_upload_poll_external_cdn_and_sibling_stems_e2e() {
        let png_bytes: Vec<u8> = vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
        ];
        let m4a_bytes = b"\x00\x00\x00\x20ftypM4A \x00\x00\x00\x00rs_song".to_vec();
        let wav_bytes = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00".to_vec();
        let jpg_bytes = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F'];

        // Separate external CDN server to verify Authorization header is NEVER leaked
        let cdn_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cdn_addr = cdn_listener.local_addr().unwrap();
        let cdn_leaked_auth = Arc::new(AtomicBool::new(false));
        let cdn_leaked_srv = cdn_leaked_auth.clone();
        let png_cdn = png_bytes.clone();
        let cdn_server = tokio::spawn(async move {
            let (mut sock, _) = cdn_listener.accept().await.unwrap();
            let (first_line, headers, _) = read_http_request(&mut sock).await;
            assert!(first_line.starts_with("GET /assets/render.png "));
            if headers.contains_key("authorization") {
                cdn_leaked_srv.store(true, Ordering::SeqCst);
            }
            write_http_response(&mut sock, "200 OK", &[("Content-Type", "image/png")], &png_cdn).await;
        });

        let api_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_addr = api_listener.local_addr().unwrap();
        let cdn_url = format!("http://{cdn_addr}/assets/render.png");
        let saw_upload_ref = Arc::new(AtomicBool::new(false));
        let saw_upload_ref_srv = saw_upload_ref.clone();
        let m4a_srv = m4a_bytes.clone();
        let wav_srv = wav_bytes.clone();
        let jpg_srv = jpg_bytes.clone();

        let api_server = tokio::spawn(async move {
            let catalog_body = serde_json::to_vec(&make_cloud_catalog("etag-e2e")).unwrap();
            // Expected API requests:
            // 1. GET /v1/mcp/capabilities
            // 2. POST /v1/mcp/uploads
            // 3. POST /v1/mcp (tako_generate_3d submit -> pending)
            // 4. POST /v1/mcp (tako_generate_3d poll -> completed + external PNG)
            // 5. POST /v1/mcp (tako_generate_music -> primary m4a + sibling wav + sibling cover)
            // 6-8. GET /v1/mcp/artifacts/song_m4a, song_wav, song_cover
            // 9. POST /v1/mcp (tako_generate_music split_stems with traversal filename)
            // 10. GET /v1/mcp/artifacts/stem_vocals
            for _ in 0..10 {
                let (mut sock, _) = api_listener.accept().await.unwrap();
                let (first_line, headers, body) = read_http_request(&mut sock).await;

                if first_line.starts_with("GET /v1/mcp/capabilities ") {
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        &[("Content-Type", "application/json"), ("ETag", "\"etag-e2e\"")],
                        &catalog_body,
                    )
                    .await;
                } else if first_line.starts_with("POST /v1/mcp/uploads ") {
                    assert_eq!(headers.get("authorization").map(String::as_str), Some("Bearer cr_e2e_key"));
                    assert!(!body.is_empty());
                    let resp = br#"{"upload_id":"upl_rs_1","ref":"tako_upload://upl_rs_1"}"#;
                    write_http_response(&mut sock, "200 OK", &[("Content-Type", "application/json")], resp).await;
                } else if first_line.starts_with("POST /v1/mcp ") {
                    assert_eq!(headers.get("x-tako-mcp-bridge").map(String::as_str), Some("1"));
                    let rpc: Value = serde_json::from_slice(&body).unwrap();
                    let name = rpc["params"]["name"].as_str().unwrap();
                    let args = &rpc["params"]["arguments"];
                    let resp_json = if name == "tako_generate_3d" && args.get("resume_task_id").is_none() {
                        if args["reference_image_path"].as_str() == Some("tako_upload://upl_rs_1") {
                            saw_upload_ref_srv.store(true, Ordering::SeqCst);
                        }
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": {
                                "content": [{"type":"text","text":"{\"status\":\"processing\"}"}],
                                "_meta": {
                                    "tako_async": {
                                        "status": "pending",
                                        "poll_tool": "tako_generate_3d",
                                        "task_id": "t3d_rs",
                                        "poll_args": {"resume_task_id": "t3d_rs"},
                                        "interval_ms": 5,
                                        "default_timeout_secs": 10
                                    }
                                }
                            }
                        })
                    } else if name == "tako_generate_3d" {
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": {
                                "content": [{"type":"text","text":"{\"status\":\"completed\",\"task_id\":\"t3d_rs\"}"}],
                                "_meta": {
                                    "tako_async": {"status": "completed", "task_id": "t3d_rs"},
                                    "tako_artifacts": [{
                                        "role": "primary",
                                        "target_field": "output_path",
                                        "download_url": cdn_url,
                                        "external": true,
                                        "mime_type": "image/png",
                                        "magic_check": "image",
                                        "inline_image": true,
                                        "result_key": "saved_path"
                                    }]
                                }
                            }
                        })
                    } else if name == "tako_generate_music" && args["mode"].as_str() == Some("split_stems") {
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": {
                                "content": [{"type":"text","text":"{\"mode\":\"split_stems\"}"}],
                                "_meta": {
                                    "tako_artifacts": [{
                                        "role": "stem",
                                        "target_dir_field": "output_dir",
                                        "filename": "../../evil/vocals.wav",
                                        "download_url": "/v1/mcp/artifacts/stem_vocals",
                                        "mime_type": "audio/wav",
                                        "magic_check": "wav",
                                        "metadata": {"stem": "vocals"}
                                    }]
                                }
                            }
                        })
                    } else {
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": {
                                "content": [{"type":"text","text":"{\"model\":\"lyria-3.5\"}"}],
                                "_meta": {
                                    "tako_artifacts": [
                                        {
                                            "role": "primary",
                                            "target_field": "output_path",
                                            "download_url": "/v1/mcp/artifacts/song_m4a",
                                            "mime_type": "audio/mp4",
                                            "magic_check": "audio",
                                            "result_key": "saved_path"
                                        },
                                        {
                                            "role": "wav",
                                            "target_field": "save_wav_path",
                                            "sibling_of": "output_path",
                                            "sibling_ext": ".wav",
                                            "download_url": "/v1/mcp/artifacts/song_wav",
                                            "mime_type": "audio/wav",
                                            "magic_check": "wav",
                                            "result_key": "saved_wav_path"
                                        },
                                        {
                                            "role": "cover",
                                            "target_field": "save_cover_path",
                                            "sibling_of": "output_path",
                                            "sibling_suffix": "-cover.jpg",
                                            "download_url": "/v1/mcp/artifacts/song_cover",
                                            "mime_type": "image/jpeg",
                                            "magic_check": "image",
                                            "result_key": "saved_cover_path"
                                        }
                                    ]
                                }
                            }
                        })
                    };
                    let bytes = serde_json::to_vec(&resp_json).unwrap();
                    write_http_response(&mut sock, "200 OK", &[("Content-Type", "application/json")], &bytes).await;
                } else if first_line.starts_with("GET /v1/mcp/artifacts/song_m4a ") {
                    write_http_response(&mut sock, "200 OK", &[("Content-Type", "audio/mp4")], &m4a_srv).await;
                } else if first_line.starts_with("GET /v1/mcp/artifacts/song_wav ")
                    || first_line.starts_with("GET /v1/mcp/artifacts/stem_vocals ")
                {
                    write_http_response(&mut sock, "200 OK", &[("Content-Type", "audio/wav")], &wav_srv).await;
                } else if first_line.starts_with("GET /v1/mcp/artifacts/song_cover ") {
                    write_http_response(&mut sock, "200 OK", &[("Content-Type", "image/jpeg")], &jpg_srv).await;
                } else {
                    panic!("unexpected request: {first_line}");
                }
            }
        });

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_e2e_key"), None, None).unwrap();
        let mut st = read_switch_state(&paths);
        st.base_url = format!("http://{api_addr}");
        save_switch_state(&paths, &st).unwrap();

        let ref_img = tmp.path().join("ref.png");
        std::fs::write(&ref_img, &png_bytes).unwrap();
        let out_3d = tmp.path().join("out/model.png");

        // 1. Brand-new cloud-only tool with upload + poll + external CDN download
        let r3d = handle_jsonrpc_message(
            &paths,
            json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "tako_generate_3d",
                    "arguments": {
                        "prompt": "cute octopus",
                        "reference_image_path": ref_img.to_string_lossy(),
                        "output_path": out_3d.to_string_lossy()
                    }
                }
            }),
        )
        .await
        .unwrap();
        assert_eq!(r3d["result"]["isError"], json!(false));
        assert!(saw_upload_ref.load(Ordering::SeqCst));
        assert!(!cdn_leaked_auth.load(Ordering::SeqCst), "Bearer token must NEVER leak to CDN");
        assert_eq!(std::fs::read(&out_3d).unwrap(), png_bytes);
        let content_3d = r3d["result"]["content"].as_array().unwrap();
        assert_eq!(content_3d.len(), 2);
        assert_eq!(content_3d[1]["type"], json!("image"));
        assert_eq!(content_3d[1]["mimeType"], json!("image/png"));

        // 2. Music sibling files (m4a + wav + cover)
        let song_out = tmp.path().join("kpop.m4a");
        let rsong = handle_jsonrpc_message(
            &paths,
            json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": {
                    "name": "tako_generate_music",
                    "arguments": {
                        "prompt": "kpop",
                        "format": "both",
                        "output_path": song_out.to_string_lossy()
                    }
                }
            }),
        )
        .await
        .unwrap();
        assert_eq!(rsong["result"]["isError"], json!(false));
        assert_eq!(std::fs::read(&song_out).unwrap(), m4a_bytes);
        assert_eq!(std::fs::read(tmp.path().join("kpop.wav")).unwrap(), wav_bytes);
        assert_eq!(std::fs::read(tmp.path().join("kpop-cover.jpg")).unwrap(), jpg_bytes);

        // 3. Stems path traversal sanitization inside output_dir
        let stems_dir = tmp.path().join("stems");
        let rstems = handle_jsonrpc_message(
            &paths,
            json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {
                    "name": "tako_generate_music",
                    "arguments": {
                        "mode": "split_stems",
                        "output_dir": stems_dir.to_string_lossy()
                    }
                }
            }),
        )
        .await
        .unwrap();
        assert_eq!(rstems["result"]["isError"], json!(false));
        assert_eq!(std::fs::read(stems_dir.join("vocals.wav")).unwrap(), wav_bytes);

        cdn_server.await.unwrap();
        api_server.await.unwrap();
    }

    #[tokio::test]
    async fn cloud_bridge_never_double_submits_on_rpc_500_and_falls_back_on_legacy_404() {
        // Case A: Cloud gateway returns 500 on /v1/mcp -> MUST NOT fall back to /v1/images/generations
        let listener_a = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_a = listener_a.local_addr().unwrap();
        let local_fallback_hit = Arc::new(AtomicBool::new(false));
        let local_fallback_hit_srv = local_fallback_hit.clone();
        let server_a = tokio::spawn(async move {
            let catalog_body = serde_json::to_vec(&make_cloud_catalog("etag-500")).unwrap();
            for _ in 0..2 {
                let (mut sock, _) = listener_a.accept().await.unwrap();
                let (first_line, _, _) = read_http_request(&mut sock).await;
                if first_line.starts_with("GET /v1/mcp/capabilities ") {
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        &[("Content-Type", "application/json")],
                        &catalog_body,
                    )
                    .await;
                } else if first_line.starts_with("POST /v1/mcp ") {
                    write_http_response(
                        &mut sock,
                        "500 Internal Server Error",
                        &[("Content-Type", "application/json")],
                        br#"{"error":"upstream timeout after billing"}"#,
                    )
                    .await;
                } else {
                    local_fallback_hit_srv.store(true, Ordering::SeqCst);
                    write_http_response(&mut sock, "500 Internal Server Error", &[], b"").await;
                }
            }
        });

        let tmp_a = TempDir::new().unwrap();
        let paths_a = AppPaths::for_test(tmp_a.path());
        save_switch_auth(&paths_a, Some("cr_500_key"), None, None).unwrap();
        let mut st_a = read_switch_state(&paths_a);
        st_a.base_url = format!("http://{addr_a}");
        save_switch_state(&paths_a, &st_a).unwrap();

        let err_resp = handle_jsonrpc_message(
            &paths_a,
            json!({
                "jsonrpc": "2.0",
                "id": 20,
                "method": "tools/call",
                "params": { "name": "tako_generate_image", "arguments": { "prompt": "paid image" } }
            }),
        )
        .await
        .unwrap();
        assert_eq!(err_resp["result"]["isError"], json!(true));
        assert!(err_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("HTTP 500"));
        assert!(
            !local_fallback_hit.load(Ordering::SeqCst),
            "MUST NEVER fall back to local paid endpoint after cloud /v1/mcp HTTP 500"
        );
        server_a.await.unwrap();

        // Case B: Legacy gateway returns 404 HTML for /v1/mcp/capabilities -> falls back cleanly to built-in catalog
        let listener_b = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_b = listener_b.local_addr().unwrap();
        let server_b = tokio::spawn(async move {
            let (mut sock, _) = listener_b.accept().await.unwrap();
            let (first_line, _, _) = read_http_request(&mut sock).await;
            assert!(first_line.starts_with("GET /v1/mcp/capabilities "));
            write_http_response(
                &mut sock,
                "200 OK",
                &[("Content-Type", "text/html")],
                b"<!DOCTYPE html><html><body>SPA</body></html>",
            )
            .await;
        });

        let tmp_b = TempDir::new().unwrap();
        let paths_b = AppPaths::for_test(tmp_b.path());
        save_switch_auth(&paths_b, Some("cr_legacy_key"), None, None).unwrap();
        let mut st_b = read_switch_state(&paths_b);
        st_b.base_url = format!("http://{addr_b}");
        save_switch_state(&paths_b, &st_b).unwrap();

        let fallback_list = handle_jsonrpc_message(
            &paths_b,
            json!({"jsonrpc":"2.0","id":21,"method":"tools/list"}),
        )
        .await
        .unwrap();
        let fallback_names: Vec<&str> = fallback_list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(fallback_names.contains(&"tako_generate_image"));
        assert!(fallback_names.contains(&"tako_generate_music"));
        assert!(fallback_names.contains(&"tako_account_status"));
        server_b.await.unwrap();
    }

    #[tokio::test]
    async fn consult_cloud_tools_list_merges_missing_images_and_preserves_declared_schema() {
        // Case A: Cloud catalog `tako_consult` lacks `inputSchema.properties.images` -> merge local schema & note
        let listener_a = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_a = listener_a.local_addr().unwrap();
        let server_a = tokio::spawn(async move {
            let catalog = json!({
                "schema_version": 1,
                "protocol_version": "2024-11-05",
                "etag": "consult-no-images",
                "instructions": "cloud instructions",
                "tools": [{
                    "name": "tako_consult",
                    "description": "Cloud consult text-only description.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "question": { "type": "string" },
                            "model": { "type": "string" }
                        },
                        "required": ["question"]
                    },
                    "_meta": { "tako": { "category": "consult" } }
                }]
            });
            let body = serde_json::to_vec(&catalog).unwrap();
            let (mut sock, _) = listener_a.accept().await.unwrap();
            let (first_line, _, _) = read_http_request(&mut sock).await;
            assert!(first_line.starts_with("GET /v1/mcp/capabilities "));
            write_http_response(
                &mut sock,
                "200 OK",
                &[("Content-Type", "application/json")],
                &body,
            )
            .await;
        });

        let tmp_a = TempDir::new().unwrap();
        let paths_a = AppPaths::for_test(tmp_a.path());
        save_switch_auth(&paths_a, Some("cr_consult_b1a"), None, None).unwrap();
        let mut st_a = read_switch_state(&paths_a);
        st_a.base_url = format!("http://{addr_a}");
        save_switch_state(&paths_a, &st_a).unwrap();

        let resp_a = handle_jsonrpc_message(
            &paths_a,
            json!({"jsonrpc": "2.0", "id": 101, "method": "tools/list"}),
        )
        .await
        .unwrap();
        let consult_a = resp_a["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "tako_consult")
            .unwrap();
        assert!(consult_a["inputSchema"]["properties"].get("question").is_some());
        assert_eq!(
            consult_a["inputSchema"]["properties"]["images"]["type"],
            json!("array")
        );
        assert_eq!(
            consult_a["inputSchema"]["properties"]["images"]["maxItems"],
            json!(8)
        );
        assert!(consult_a["description"]
            .as_str()
            .unwrap()
            .contains("Cloud consult text-only description."));
        assert!(consult_a["description"]
            .as_str()
            .unwrap()
            .contains("pass images:"));
        server_a.await.unwrap();

        // Case B: Cloud catalog `tako_consult` already declares `inputSchema.properties.images` -> preserve verbatim
        let listener_b = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_b = listener_b.local_addr().unwrap();
        let server_b = tokio::spawn(async move {
            let catalog = json!({
                "schema_version": 1,
                "protocol_version": "2024-11-05",
                "etag": "consult-with-images",
                "instructions": "cloud instructions",
                "tools": [{
                    "name": "tako_consult",
                    "description": "Cloud native vision consult.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "question": { "type": "string" },
                            "images": {
                                "type": "array",
                                "maxItems": 6,
                                "description": "Cloud custom images schema."
                            }
                        },
                        "required": ["question"]
                    },
                    "_meta": { "tako": { "category": "consult" } }
                }]
            });
            let body = serde_json::to_vec(&catalog).unwrap();
            let (mut sock, _) = listener_b.accept().await.unwrap();
            let (first_line, _, _) = read_http_request(&mut sock).await;
            assert!(first_line.starts_with("GET /v1/mcp/capabilities "));
            write_http_response(
                &mut sock,
                "200 OK",
                &[("Content-Type", "application/json")],
                &body,
            )
            .await;
        });

        let tmp_b = TempDir::new().unwrap();
        let paths_b = AppPaths::for_test(tmp_b.path());
        save_switch_auth(&paths_b, Some("cr_consult_b1b"), None, None).unwrap();
        let mut st_b = read_switch_state(&paths_b);
        st_b.base_url = format!("http://{addr_b}");
        save_switch_state(&paths_b, &st_b).unwrap();

        let resp_b = handle_jsonrpc_message(
            &paths_b,
            json!({"jsonrpc": "2.0", "id": 102, "method": "tools/list"}),
        )
        .await
        .unwrap();
        let consult_b = resp_b["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "tako_consult")
            .unwrap();
        assert_eq!(consult_b["description"], json!("Cloud native vision consult."));
        assert_eq!(
            consult_b["inputSchema"]["properties"]["images"]["maxItems"],
            json!(6)
        );
        assert_eq!(
            consult_b["inputSchema"]["properties"]["images"]["description"],
            json!("Cloud custom images schema.")
        );
        server_b.await.unwrap();
    }

    #[tokio::test]
    async fn consult_images_route_local_when_cloud_lacks_images_and_bridge_when_supported() {
        let png_bytes: Vec<u8> = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x01, 0x02];
        let jpg_bytes: Vec<u8> = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F'];

        // Case 1: Cloud catalog `tako_consult` lacks `images` -> image call falls back locally to
        // /v1/chat/completions, while text-only call still goes to cloud /v1/mcp.
        let listener_1 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_1 = listener_1.local_addr().unwrap();
        let saw_local_chat = Arc::new(AtomicBool::new(false));
        let saw_cloud_text = Arc::new(AtomicBool::new(false));
        let saw_local_chat_srv = saw_local_chat.clone();
        let saw_cloud_text_srv = saw_cloud_text.clone();
        let server_1 = tokio::spawn(async move {
            let catalog = serde_json::to_vec(&json!({
                "schema_version": 1,
                "protocol_version": "2024-11-05",
                "etag": "consult-legacy",
                "tools": [{
                    "name": "tako_consult",
                    "description": "Legacy text consult.",
                    "inputSchema": {
                        "type": "object",
                        "properties": { "question": { "type": "string" } },
                        "required": ["question"]
                    },
                    "_meta": { "tako": { "category": "consult" } }
                }]
            }))
            .unwrap();
            for _ in 0..3 {
                let (mut sock, _) = listener_1.accept().await.unwrap();
                let (first_line, _, req_body) = read_http_request(&mut sock).await;
                if first_line.starts_with("GET /v1/mcp/capabilities ") {
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        &[("Content-Type", "application/json")],
                        &catalog,
                    )
                    .await;
                } else if first_line.starts_with("POST /v1/chat/completions ") {
                    let parsed: Value = serde_json::from_slice(&req_body).unwrap();
                    let parts = parsed["messages"][1]["content"].as_array().unwrap();
                    assert_eq!(parts[1]["type"], json!("image_url"));
                    assert!(parts[1]["image_url"]["url"]
                        .as_str()
                        .unwrap()
                        .starts_with("data:image/png;base64,"));
                    saw_local_chat_srv.store(true, Ordering::SeqCst);
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        &[("Content-Type", "application/json")],
                        br#"{"choices":[{"message":{"content":"local vision ok"}}]}"#,
                    )
                    .await;
                } else if first_line.starts_with("POST /v1/mcp ") {
                    let rpc: Value = serde_json::from_slice(&req_body).unwrap();
                    assert_eq!(rpc["params"]["name"], json!("tako_consult"));
                    assert!(rpc["params"]["arguments"].get("images").is_none());
                    saw_cloud_text_srv.store(true, Ordering::SeqCst);
                    let resp = serde_json::to_vec(&json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": { "content": [{"type": "text", "text": "cloud text ok"}] }
                    }))
                    .unwrap();
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        &[("Content-Type", "application/json")],
                        &resp,
                    )
                    .await;
                } else {
                    panic!("unexpected request in case 1: {first_line}");
                }
            }
        });

        let tmp_1 = TempDir::new().unwrap();
        let paths_1 = AppPaths::for_test(tmp_1.path());
        save_switch_auth(&paths_1, Some("cr_consult_b2_1"), None, None).unwrap();
        let mut st_1 = read_switch_state(&paths_1);
        st_1.base_url = format!("http://{addr_1}");
        save_switch_state(&paths_1, &st_1).unwrap();
        let png_1 = tmp_1.path().join("shot.png");
        std::fs::write(&png_1, &png_bytes).unwrap();

        let img_resp = handle_jsonrpc_message(
            &paths_1,
            json!({
                "jsonrpc": "2.0",
                "id": 201,
                "method": "tools/call",
                "params": {
                    "name": "tako_consult",
                    "arguments": {
                        "question": "review this",
                        "images": [png_1.to_string_lossy()]
                    }
                }
            }),
        )
        .await
        .unwrap();
        assert_eq!(img_resp["result"]["isError"], json!(false));
        assert!(img_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("local vision ok"));

        let text_resp = handle_jsonrpc_message(
            &paths_1,
            json!({
                "jsonrpc": "2.0",
                "id": 202,
                "method": "tools/call",
                "params": {
                    "name": "tako_consult",
                    "arguments": { "question": "text only" }
                }
            }),
        )
        .await
        .unwrap();
        assert_eq!(text_resp["result"]["isError"], json!(false));
        assert_eq!(
            text_resp["result"]["content"][0]["text"],
            json!("cloud text ok")
        );
        assert!(saw_local_chat.load(Ordering::SeqCst));
        assert!(saw_cloud_text.load(Ordering::SeqCst));
        server_1.await.unwrap();

        // Case 2: Cloud catalog declares `images` AND `local_inputs(field=images, kind=path_array)`
        // -> must bridge to /v1/mcp with encoded local paths and preserve `{url, detail}` objects.
        let listener_2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_2 = listener_2.local_addr().unwrap();
        let captured_images_2: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
        let captured_images_2_srv = captured_images_2.clone();
        let server_2 = tokio::spawn(async move {
            let catalog = serde_json::to_vec(&json!({
                "schema_version": 1,
                "protocol_version": "2024-11-05",
                "etag": "consult-cloud-images",
                "tools": [{
                    "name": "tako_consult",
                    "description": "Cloud vision consult.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "question": { "type": "string" },
                            "images": { "type": "array", "maxItems": 8 }
                        },
                        "required": ["question"]
                    },
                    "_meta": {
                        "tako": {
                            "category": "consult",
                            "local_inputs": [{
                                "field": "images",
                                "kind": "path_array",
                                "max_items": 8,
                                "max_bytes": 10485760,
                                "mime_prefix": "image/"
                            }]
                        }
                    }
                }]
            }))
            .unwrap();
            for _ in 0..2 {
                let (mut sock, _) = listener_2.accept().await.unwrap();
                let (first_line, _, req_body) = read_http_request(&mut sock).await;
                if first_line.starts_with("GET /v1/mcp/capabilities ") {
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        &[("Content-Type", "application/json")],
                        &catalog,
                    )
                    .await;
                } else if first_line.starts_with("POST /v1/mcp ") {
                    let rpc: Value = serde_json::from_slice(&req_body).unwrap();
                    *captured_images_2_srv.lock().unwrap() =
                        rpc["params"]["arguments"].get("images").cloned();
                    let resp = serde_json::to_vec(&json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": { "content": [{"type": "text", "text": "cloud vision bridged"}] }
                    }))
                    .unwrap();
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        &[("Content-Type", "application/json")],
                        &resp,
                    )
                    .await;
                } else {
                    panic!("unexpected request in case 2: {first_line}");
                }
            }
        });

        let tmp_2 = TempDir::new().unwrap();
        let paths_2 = AppPaths::for_test(tmp_2.path());
        save_switch_auth(&paths_2, Some("cr_consult_b2_2"), None, None).unwrap();
        let mut st_2 = read_switch_state(&paths_2);
        st_2.base_url = format!("http://{addr_2}");
        save_switch_state(&paths_2, &st_2).unwrap();
        let png_2 = tmp_2.path().join("shot.png");
        let jpg_2 = tmp_2.path().join("detail.jpeg");
        std::fs::write(&png_2, &png_bytes).unwrap();
        std::fs::write(&jpg_2, &jpg_bytes).unwrap();

        let bridge_resp = handle_jsonrpc_message(
            &paths_2,
            json!({
                "jsonrpc": "2.0",
                "id": 203,
                "method": "tools/call",
                "params": {
                    "name": "tako_consult",
                    "arguments": {
                        "question": "check layout",
                        "images": [
                            png_2.to_string_lossy(),
                            {"path": jpg_2.to_string_lossy(), "detail": "high"},
                            "https://cdn.example.com/ui.png"
                        ]
                    }
                }
            }),
        )
        .await
        .unwrap();
        assert_eq!(bridge_resp["result"]["isError"], json!(false));
        assert_eq!(
            bridge_resp["result"]["content"][0]["text"],
            json!("cloud vision bridged")
        );
        server_2.await.unwrap();

        let sent_2 = captured_images_2.lock().unwrap().clone().unwrap();
        let arr_2 = sent_2.as_array().unwrap();
        assert_eq!(arr_2.len(), 3, "object item {{url, detail}} must not be dropped");
        assert!(arr_2[0].as_str().unwrap().starts_with("data:image/png;base64,"));
        assert!(arr_2[1]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/jpeg;base64,"));
        assert_eq!(arr_2[1]["detail"], json!("high"));
        assert_eq!(arr_2[2], json!("https://cdn.example.com/ui.png"));

        // Case 3: Cloud catalog declares `local_inputs(field=images, kind=path_array, accept_data_uri=false, accept_urls=true)`
        // -> path_array uploads both string paths and `{path, detail}` objects via /v1/mcp/uploads without dropping objects.
        let listener_3 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_3 = listener_3.local_addr().unwrap();
        let captured_images_3: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
        let captured_images_3_srv = captured_images_3.clone();
        let upload_seq = Arc::new(AtomicUsize::new(0));
        let upload_seq_srv = upload_seq.clone();
        let server_3 = tokio::spawn(async move {
            let catalog = serde_json::to_vec(&json!({
                "schema_version": 1,
                "protocol_version": "2024-11-05",
                "etag": "consult-upload-images",
                "tools": [{
                    "name": "tako_consult",
                    "description": "Cloud upload vision consult.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "question": { "type": "string" },
                            "images": { "type": "array", "maxItems": 8 }
                        },
                        "required": ["question"]
                    },
                    "_meta": {
                        "tako": {
                            "category": "consult",
                            "local_inputs": [{
                                "field": "images",
                                "kind": "path_array",
                                "max_items": 8,
                                "max_bytes": 10485760,
                                "accept_urls": true,
                                "accept_data_uri": false,
                                "mime_prefix": "image/"
                            }]
                        }
                    }
                }]
            }))
            .unwrap();
            for _ in 0..4 {
                let (mut sock, _) = listener_3.accept().await.unwrap();
                let (first_line, _, req_body) = read_http_request(&mut sock).await;
                if first_line.starts_with("GET /v1/mcp/capabilities ") {
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        &[("Content-Type", "application/json")],
                        &catalog,
                    )
                    .await;
                } else if first_line.starts_with("POST /v1/mcp/uploads ") {
                    let n = upload_seq_srv.fetch_add(1, Ordering::SeqCst) + 1;
                    let resp = serde_json::to_vec(&json!({
                        "ref": format!("tako_upload://img_{n}")
                    }))
                    .unwrap();
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        &[("Content-Type", "application/json")],
                        &resp,
                    )
                    .await;
                } else if first_line.starts_with("POST /v1/mcp ") {
                    let rpc: Value = serde_json::from_slice(&req_body).unwrap();
                    *captured_images_3_srv.lock().unwrap() =
                        rpc["params"]["arguments"].get("images").cloned();
                    let resp = serde_json::to_vec(&json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": { "content": [{"type": "text", "text": "cloud upload vision ok"}] }
                    }))
                    .unwrap();
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        &[("Content-Type", "application/json")],
                        &resp,
                    )
                    .await;
                } else {
                    panic!("unexpected request in case 3: {first_line}");
                }
            }
        });

        let tmp_3 = TempDir::new().unwrap();
        let paths_3 = AppPaths::for_test(tmp_3.path());
        save_switch_auth(&paths_3, Some("cr_consult_b2_3"), None, None).unwrap();
        let mut st_3 = read_switch_state(&paths_3);
        st_3.base_url = format!("http://{addr_3}");
        save_switch_state(&paths_3, &st_3).unwrap();
        let png_3 = tmp_3.path().join("shot.png");
        let jpg_3 = tmp_3.path().join("detail.jpeg");
        std::fs::write(&png_3, &png_bytes).unwrap();
        std::fs::write(&jpg_3, &jpg_bytes).unwrap();

        let upload_resp = handle_jsonrpc_message(
            &paths_3,
            json!({
                "jsonrpc": "2.0",
                "id": 204,
                "method": "tools/call",
                "params": {
                    "name": "tako_consult",
                    "arguments": {
                        "question": "check uploaded layout",
                        "images": [
                            png_3.to_string_lossy(),
                            {"path": jpg_3.to_string_lossy(), "detail": "high"},
                            "https://cdn.example.com/ui.png"
                        ]
                    }
                }
            }),
        )
        .await
        .unwrap();
        assert_eq!(upload_resp["result"]["isError"], json!(false));
        assert_eq!(
            upload_resp["result"]["content"][0]["text"],
            json!("cloud upload vision ok")
        );
        server_3.await.unwrap();

        let sent_3 = captured_images_3.lock().unwrap().clone().unwrap();
        let arr_3 = sent_3.as_array().unwrap();
        assert_eq!(arr_3.len(), 3);
        assert_eq!(arr_3[0], json!("tako_upload://img_1"));
        assert_eq!(
            arr_3[1],
            json!({"url": "tako_upload://img_2", "detail": "high"})
        );
        assert_eq!(arr_3[2], json!("https://cdn.example.com/ui.png"));
    }
}
