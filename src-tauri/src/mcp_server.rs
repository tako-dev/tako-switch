use crate::config::{
    read_main_api_key, read_switch_state, resolve_output_dir, write_atomic, AppPaths,
    McpToolsConfig,
};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use reqwest::multipart;
use reqwest::redirect::Policy;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const MAX_VOICE_SAMPLE_BYTES: usize = 10 * 1024 * 1024;
const MAX_REFERENCE_AUDIO_BYTES: usize = 40 * 1024 * 1024;
const MAX_LIVE_DEMO_PREVIEW_BYTES: u64 = 15 * 1024 * 1024;
/// Default image model: gpt-image-2.6-sunburst.
const DEFAULT_IMAGE_MODEL: &str = "gpt-image-2.6-sunburst";
/// Upper bound for `models[]` to avoid accidentally burning a lot of quota.
const MAX_PARALLEL_IMAGE_MODELS: usize = 4;

pub fn build_proxy_aware_client(timeout_secs: u64, bypass_system_proxy: bool) -> Result<Client, String> {
    crate::config::apply_proxy_policy(
        Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(timeout_secs)),
        bypass_system_proxy,
    )
    .build()
    .map_err(|e| format!("初始化 Tako API HTTP 客户端失败: {e}"))
}

fn build_api_client(timeout_secs: u64, bypass_system_proxy: bool) -> Result<Client, String> {
    build_proxy_aware_client(timeout_secs, bypass_system_proxy)
}

fn build_cdn_client(timeout_secs: u64, bypass_system_proxy: bool) -> Result<Client, String> {
    crate::config::apply_proxy_policy(
        Client::builder().timeout(Duration::from_secs(timeout_secs)),
        bypass_system_proxy,
    )
    .build()
    .map_err(|e| format!("初始化媒体下载客户端失败: {e}"))
}

fn timestamp_slug() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        .to_string()
}

fn expand_user_path(paths: &AppPaths, raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        paths.home.join(rest)
    } else {
        PathBuf::from(trimmed)
    }
}

fn detect_image_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => "image/jpeg",
    }
}

fn detect_audio_mime(path: &Path) -> &'static str {
    match path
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
    }
}

fn detect_image_format_from_bytes(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(("png", "image/png"));
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(("jpg", "image/jpeg"));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("webp", "image/webp"));
    }
    None
}

fn is_valid_mp4(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[4..8] == b"ftyp"
}

fn is_valid_wav(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE"
}

fn is_valid_m4a(bytes: &[u8]) -> bool {
    if bytes.len() < 12 {
        return false;
    }
    let head = &bytes[..bytes.len().min(32)];
    head.windows(4).any(|w| w == b"ftyp")
}

fn resolve_target_file(
    paths: &AppPaths,
    cfg: &McpToolsConfig,
    explicit_path: Option<&str>,
    prefix: &str,
    ext: &str,
) -> PathBuf {
    if let Some(p) = explicit_path.map(str::trim).filter(|s| !s.is_empty()) {
        return expand_user_path(paths, p);
    }
    let dir = resolve_output_dir(paths, &cfg.output_dir);
    dir.join(format!("{prefix}-{}.{ext}", timestamp_slug()))
}

/// Filesystem-safe model identifier used to keep parallel outputs distinct.
fn image_model_slug(model: &str) -> String {
    let mut slug = String::with_capacity(model.len());
    let mut pending_dash = false;
    for ch in model.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            pending_dash = false;
            slug.push(ch.to_ascii_lowercase());
        } else {
            pending_dash = true;
        }
    }
    if slug.is_empty() {
        "model".to_string()
    } else {
        slug
    }
}

/// Resolve the models requested by the caller.
///
/// - `models: ["a", "b"]` → parallel generation across each entry (deduped, max 4).
/// - otherwise `model` (explicit user choice, never overridden) or the default.
fn resolve_image_models(args: &Value) -> Result<Vec<String>, String> {
    let mut models: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    if let Some(raw_models) = args.get("models") {
        if !raw_models.is_null() {
            let arr = raw_models
                .as_array()
                .ok_or_else(|| "models 必须是模型 ID 字符串数组".to_string())?;
            for item in arr {
                // Whitespace-only entries are treated like an absent `model`, but a
                // non-string entry is a caller bug worth surfacing.
                let raw = item
                    .as_str()
                    .ok_or_else(|| "models 数组中的每一项都必须是非空模型 ID 字符串".to_string())?
                    .trim();
                if raw.is_empty() {
                    continue;
                }
                if seen.insert(raw.to_string()) {
                    models.push(raw.to_string());
                }
            }
            if models.len() > MAX_PARALLEL_IMAGE_MODELS {
                return Err(format!(
                    "models 最多支持 {MAX_PARALLEL_IMAGE_MODELS} 个模型（避免一次消耗过多额度）"
                ));
            }
        }
    }
    if models.is_empty() {
        let single = args
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        models.push(single.unwrap_or(DEFAULT_IMAGE_MODEL).to_string());
    }
    Ok(models)
}

/// Multi-model outputs always carry a model suffix so files never overwrite each other.
fn resolve_parallel_target_file(
    paths: &AppPaths,
    cfg: &McpToolsConfig,
    explicit_path: Option<&str>,
    prefix: &str,
    ext: &str,
    model: &str,
) -> PathBuf {
    let slug = image_model_slug(model);
    if let Some(p) = explicit_path.map(str::trim).filter(|s| !s.is_empty()) {
        let base = expand_user_path(paths, p);
        let stem = base
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(prefix);
        let parent = base.parent().map(Path::to_path_buf).unwrap_or_else(|| paths.home.clone());
        return parent.join(format!("{stem}-{slug}.{ext}"));
    }
    let dir = resolve_output_dir(paths, &cfg.output_dir);
    dir.join(format!("{prefix}-{}-{slug}.{ext}", timestamp_slug()))
}

fn build_local_web_page_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "tako_deploy_website",
            "description": "Deploy or update a local website directory, single HTML file, or .zip archive to Tencent Cloud EdgeOne Pages via Tako Switch's managed EdgeOne CLI. Supports custom project_name (reuse the same project_name to update an existing live site in place), environment (production/preview), and acceleration area (global/overseas). Returns the live HTTPS URL. If EdgeOne is not logged in yet, instructs the user to click Login in Tako Switch -> Website Deploy.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": true
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Absolute or ~/ local path to the website directory (containing index.html or a buildable project), a single .html file (auto-wrapped as index.html), or a .zip archive."
                    },
                    "project_name": {
                        "type": "string",
                        "description": "Optional EdgeOne project slug (lowercase letters, digits, hyphens). Pass the same project_name to update an existing live site in place; omit to reuse linked/default project name or auto-generate one."
                    },
                    "environment": {
                        "type": "string",
                        "enum": ["production", "preview"],
                        "description": "Target deployment environment (default: production)."
                    },
                    "area": {
                        "type": "string",
                        "enum": ["global", "overseas"],
                        "description": "Edge acceleration area: global (includes China mainland + global, default) or overseas."
                    }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "tako_website_status",
            "description": "Check Tencent Cloud EdgeOne login status, active account/workspace, list available workspaces, or switch active workspace for tako_deploy_website.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": true
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["status", "list_workspaces", "switch_workspace"],
                        "description": "Action to perform (default: status)."
                    },
                    "workspace": {
                        "type": "string",
                        "description": "Target Workspace ID or name (required when action is switch_workspace)."
                    }
                },
                "required": []
            }
        }),
    ]
}

pub fn build_tools_catalog(cfg: &McpToolsConfig) -> Vec<Value> {
    let mut tools = Vec::new();
    if cfg.image {
        tools.push(json!({
            "name": "tako_generate_image",
            "description": "Generate or edit an image via Tako and save it directly to local disk (per tako-skill). Defaults to gpt-image-2.6-sunburst; also supports gpt-image-2.6-flare, gpt-image-2, nano-banana-2.1 (Google Flow: up to 5 references, upscale 1k/2k/4k, thinking low/medium/high), gemini-3.1-flash-image, gemini-3-pro-image, grok-imagine-image-quality, wan2.7-image, wan2.7-image-pro. Pass `models` (2-4 IDs) to render the same prompt with several models in parallel for side-by-side comparison; each output file is suffixed with its model name and one model failing never hides the others. Preserve the user's explicit model choice and NEVER auto-retry paid calls on failure or timeout.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": true
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "prompt": { "type": "string", "description": "Detailed prompt describing the image to generate or edit." },
                    "model": {
                        "type": "string",
                        "description": "Image model ID (default: gpt-image-2.6-sunburst). Common options: gpt-image-2.6-sunburst, gpt-image-2.6-flare, gpt-image-2, nano-banana-2.1 (Google Flow), gemini-3.1-flash-image, gemini-3-pro-image, grok-imagine-image-quality, wan2.7-image, wan2.7-image-pro."
                    },
                    "models": {
                        "type": "array",
                        "items": { "type": "string" },
                        "maxItems": 4,
                        "description": "Optional 2-4 image model IDs to render the same prompt in parallel for side-by-side comparison (e.g. [\"gpt-image-2.6-sunburst\", \"nano-banana-2.1\"]). Each model is billed separately; results are returned per model with model-suffixed file names, and one model failing never hides the others. Ignored when empty."
                    },
                    "size": {
                        "type": "string",
                        "enum": ["1024x1024", "1536x1024", "1024x1536", "1792x1024", "1024x1792", "auto"],
                        "description": "Output size for OpenAI/Grok/WAN image models (or mapped to Gemini aspectRatio when aspect_ratio is omitted)."
                    },
                    "aspect_ratio": {
                        "type": "string",
                        "enum": ["1:1", "16:9", "9:16", "4:3", "3:4", "3:2", "2:3"],
                        "description": "Target aspect ratio (passed directly to nano-banana-2.1 [16:9, 4:3, 1:1, 3:4, 9:16] and Gemini, or mapped to OpenAI size when size is omitted)."
                    },
                    "upscale": {
                        "type": "string",
                        "enum": ["1k", "2k", "4k"],
                        "description": "Optional resolution tier for Google Flow nano-banana-2.1: 1k (default), 2k, or 4k."
                    },
                    "thinking": {
                        "type": "string",
                        "enum": ["low", "medium", "high"],
                        "description": "Optional thinking level for Google Flow nano-banana-2.1: low, medium, or high."
                    },
                    "input_image_path": { "type": "string", "description": "Optional single local reference image path for image editing." },
                    "input_image_paths": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional multiple local reference image paths for multi-reference editing (Grok supports up to 3; Google Flow nano-banana-2.1 supports up to 5)."
                    },
                    "output_path": { "type": "string", "description": "Optional local output file path (defaults to ~/Downloads/Tako/tako-image-<ts>.<ext>)." }
                },
                "required": ["prompt"]
            }
        }));
    }
    if cfg.video {
        tools.push(json!({
            "name": "tako_generate_video",
            "description": "Generate a video via Tako POST /v1/videos/generations (async 3-step: JSON submit -> poll -> download verified MP4 to local disk, per tako-skill). Supports grok-imagine-video-1.5 (default: 1-15s default 5s, 480p/720p/1080p default 480p; legacy grok-imagine-video maps to it) and Google Flow omni-1.2-flash (audio-video sync, 3-15s default 8s, 360p/720p/1080p/4k default 720p, 16:9/9:16, start/end frames, up to 5 references). Per-second billing: NEVER auto-resubmit on timeout or failure; pass resume_task_id to recover an existing job.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": true
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "prompt": { "type": "string", "description": "Video prompt (required unless resume_task_id is provided, or both input_reference_path and last_frame_path are provided)." },
                    "model": { "type": "string", "enum": ["grok-imagine-video-1.5", "grok-imagine-video", "omni-1.2-flash", "doubao-seedance-2.0", "doubao-seedance-2.5", "happywan"], "description": "Default: grok-imagine-video-1.5 (legacy grok-imagine-video maps to it); also supports omni-1.2-flash (Google Flow audio-video sync), doubao-seedance-2.0/2.5, happywan, and any catalog video model." },
                    "duration": { "type": "integer", "minimum": -1, "maximum": 45, "description": "Duration in seconds (grok-imagine-video-1.5: 1-15 default 5; omni-1.2-flash: 3-15 default 8; seedance-2.5: 4-30; happywan: -1 auto or 2-45)." },
                    "resolution": { "type": "string", "enum": ["360p", "480p", "720p", "1080p", "2k", "4k"], "description": "Default: 480p for grok-imagine-video-1.5 (480p/720p/1080p); 720p for omni-1.2-flash / seedance / happywan." },
                    "aspect_ratio": { "type": "string", "enum": ["16:9", "3:2", "4:3", "1:1", "3:4", "2:3", "9:16", "21:9"], "description": "Optional target video aspect ratio (omni-1.2-flash supports 16:9 or 9:16; seedance/happywan also support 21:9)." },
                    "input_reference_path": { "type": "string", "description": "Optional first-frame local image path, public URL, or data URI for image-to-video." },
                    "last_frame_path": { "type": "string", "description": "Optional end-frame local image path, public URL, or data URI for first/last-frame interpolation (omni-1.2-flash requires input_reference_path)." },
                    "reference_image_paths": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional consistency reference image paths, URLs, or data URIs (omni-1.2-flash ingredients mode supports up to 5)."
                    },
                    "resume_task_id": { "type": "string", "description": "Existing video task ID to resume polling and download without creating a new paid job." },
                    "wait_timeout_secs": { "type": "integer", "minimum": 5, "maximum": 600, "description": "Max seconds to poll before returning task_id (5-600; default 120 for Grok, 180 for omni-1.2-flash)." },
                    "output_path": { "type": "string", "description": "Optional local MP4 path (defaults to ~/Downloads/Tako/tako-video-<ts>.mp4)." }
                }
            }
        }));
    }
    if cfg.audio {
        tools.push(json!({
            "name": "tako_generate_audio",
            "description": "Synthesize speech via Tako POST /v1/audio/speech and save the audio file to local disk. Supports mimo-v2.5-tts (default), speech_tts, mimo-v2.5-tts-voicedesign (style-guided design without voice), and mimo-v2.5-tts-voiceclone (with voice_sample_path). For full song generation or music editing with lyria-3.5, prefer tako_generate_music (passing model='lyria-3.5' here also routes to music generation).",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": true
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "input": { "type": "string", "description": "Text content to synthesize into speech (optional only when model is mimo-v2.5-tts-voicedesign with instructions)." },
                    "model": {
                        "type": "string",
                        "description": "TTS model: mimo-v2.5-tts (default), speech_tts, mimo-v2.5-tts-voicedesign, or mimo-v2.5-tts-voiceclone."
                    },
                    "voice": { "type": "string", "description": "Preset voice name (mimo_default, 冰糖, 茉莉, 苏打, 白桦, Mia, Chloe, Milo, Dean; default 冰糖). Do NOT send for voicedesign." },
                    "instructions": { "type": "string", "description": "Optional speaking style or voice design description." },
                    "voice_sample_path": { "type": "string", "description": "Local audio sample file path (<=10MB) for mimo-v2.5-tts-voiceclone." },
                    "response_format": { "type": "string", "enum": ["wav", "mp3", "pcm"], "description": "Output format: wav (default), mp3, or pcm. (opus is unsupported by Tako Speech API.)" },
                    "output_path": { "type": "string", "description": "Optional local audio file path." }
                }
            }
        }));
        tools.push(json!({
            "name": "tako_generate_music",
            "description": "Generate a full song/instrumental or edit existing audio via Google Flow Lyria 3.5 (POST /v1/flow/music/generations -> poll /v1/flow/tasks/{id} -> download verified M4A/WAV/cover/stem files). Supports 5 modes: generate (text/lyrics to full song), cover (remix/cover reference audio), extend (continue audio), replace (inpaint regions), and split_stems (separate vocals/drums/bass/other). Paid API: NEVER auto-resubmit on timeout or failure; pass resume_task_id to recover an existing job.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": true
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "prompt": { "type": "string", "description": "Style, mood, instrumentation, vocal style, or editing instruction (required for generate unless lyrics is provided)." },
                    "model": { "type": "string", "enum": ["lyria-3.5"], "description": "Music model ID (default: lyria-3.5)." },
                    "mode": { "type": "string", "enum": ["generate", "cover", "extend", "replace", "split_stems"], "description": "Operation mode: generate (default without reference), cover (default when reference_audio_path or source_clip_id is given), extend, replace, or split_stems." },
                    "lyrics": { "type": "string", "description": "Optional custom lyrics text (cannot combine with instrumental=true; omit in vocal mode for auto-lyrics)." },
                    "title": { "type": "string", "description": "Optional song title." },
                    "instrumental": { "type": "boolean", "description": "Generate instrumental music without vocals (default: false)." },
                    "bpm": { "type": "integer", "minimum": 40, "maximum": 240, "description": "Optional tempo in BPM (integer 40-240)." },
                    "length": { "type": "integer", "minimum": 10, "maximum": 300, "description": "Optional target song length in seconds (integer 10-300)." },
                    "seed": { "type": "integer", "description": "Optional integer random seed." },
                    "format": { "type": "string", "enum": ["m4a", "wav", "both"], "description": "Audio output format: m4a (default), wav (lossless), or both (downloads both M4A and WAV)." },
                    "include_cover": { "type": "boolean", "description": "Generate cover artwork JPEG (default: true except for split_stems)." },
                    "reference_audio_path": { "type": "string", "description": "Optional local audio file path (<=40MB, mp3/wav/m4a/flac/ogg), data URI, or public http(s) URL for cover/extend/replace/split_stems." },
                    "source_clip_id": { "type": "string", "description": "Optional Flow Music clip_id returned by a prior tako_generate_music result for instant follow-up cover/extend/replace/split_stems." },
                    "strength": { "type": "number", "minimum": 0.01, "maximum": 1.0, "description": "Optional edit/cover strength (0.01-1.0; higher deviates more from the reference track)." },
                    "extend_seconds": { "type": "integer", "minimum": 5, "maximum": 180, "description": "Optional seconds to extend in extend mode (integer 5-180)." },
                    "extend_from_seconds": { "type": "number", "minimum": 0.0, "description": "Optional timestamp in seconds to start extending from (>= 0)." },
                    "regions": {
                        "type": "array",
                        "description": "Time ranges in seconds to replace in replace mode (required for replace mode).",
                        "items": {
                            "type": "object",
                            "required": ["start_s", "end_s"],
                            "properties": {
                                "start_s": { "type": "number", "minimum": 0.0, "description": "Start time in seconds (>= 0)." },
                                "end_s": { "type": "number", "minimum": 0.0, "description": "End time in seconds (> start_s)." }
                            }
                        }
                    },
                    "auto_remove_vocals": { "type": "boolean", "description": "Optional flag for cover mode to strip source vocals before remixing." },
                    "resume_task_id": { "type": "string", "description": "Existing music task ID to resume polling and download without creating a new paid job." },
                    "wait_timeout_secs": { "type": "integer", "minimum": 5, "maximum": 600, "description": "Max seconds to poll before returning task_id for resumption (5-600, default: 240)." },
                    "output_path": { "type": "string", "description": "Optional local output path for main audio (defaults to ~/Downloads/Tako/tako-music-<ts>.<ext>)." },
                    "save_wav_path": { "type": "string", "description": "Optional explicit path for lossless WAV when format is 'both'." },
                    "save_cover_path": { "type": "string", "description": "Optional explicit path for cover artwork JPEG." },
                    "output_dir": { "type": "string", "description": "Optional directory for saving downloaded artifacts (especially useful for split_stems 4-track outputs)." }
                }
            }
        }));
    }
    if cfg.search {
        tools.push(json!({
            "name": "tako_web_search",
            "description": "Search the live web via Tako POST /v1/search and return answer summary + ranked results. Always cite actual results[].url from the response and never fabricate URLs when results is empty.",
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": true
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search query string." },
                    "count": { "type": "integer", "minimum": 1, "maximum": 20, "description": "Number of results (1-20, default 5)." },
                    "provider": {
                        "type": "string",
                        "enum": ["deepseek", "groq", "grok", "grok_x"],
                        "description": "Optional search provider family (deepseek, groq, grok, grok_x); omit for automatic routing."
                    }
                },
                "required": ["query"]
            }
        }));
    }
    if cfg.consult {
        tools.push(json!({
            "name": "tako_consult",
            "description": format!(
                "Consult another frontier model via Tako POST /v1/chat/completions for a second opinion, architecture critique, visual review, or verification (e.g. gpt-6.2-sol, gpt-6.2-astra, deepseek-v4.1-flash, swe-2-1, claude-opus-5-5, deepseek-v4-pro, gemini-4-neon). {CONSULT_IMAGES_DESCRIPTION_NOTE}"
            ),
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": true
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "question": { "type": "string", "description": "Question or decision prompt to consult on." },
                    "context": { "type": "string", "description": "Optional relevant code/logs/constraints context." },
                    "model": { "type": "string", "description": "Model ID (default from Tako Switch settings, e.g. gpt-6.2-sol / gpt-6.2-astra / deepseek-v4.1-flash / swe-2-1 / claude-opus-5-5 / deepseek-v4-pro / gemini-4-neon). When images are present, a text-only model is replaced by a vision model." },
                    "system_prompt": { "type": "string", "description": "Optional advisor system instruction." },
                    "images": consult_images_property_schema()
                },
                "required": ["question"]
            }
        }));
    }
    if cfg.web_page {
        tools.extend(build_local_web_page_tools());
    }
    tools.push(json!({
        "name": "tako_account_status",
        "description": "Query the current Tako account balance (USD remaining and used), plan/subscription quota (if any), and gateway status in real time.",
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": true
        },
        "inputSchema": {
            "type": "object",
            "properties": {},
            "required": []
        }
    }));
    tools
}

const CONSULT_IMAGES_DESCRIPTION_NOTE: &str = "To review a screenshot or UI, pass images: an array of local file paths (this server reads png/jpeg/webp/gif and encodes them — never paste base64 yourself), https:// URLs, or data:image/...;base64,... URLs. Omit images for the original text-only call. If the chosen model cannot see images, a vision-capable model is used instead and named in the reply.";

fn consult_images_property_schema() -> Value {
    json!({
        "type": "array",
        "maxItems": 8,
        "description": "Optional images for visual review (max 8, each <= 10MB). Each item is a local file path (png/jpeg/jpg/webp/gif; read and base64-encoded here), an https:// image URL, a data:image/<mime>;base64,... URL, or an object {path|url|data_url, detail?}. detail is auto, low, or high.",
        "items": {
            "oneOf": [
                { "type": "string" },
                {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Local image file path." },
                        "url": { "type": "string", "description": "https:// image URL, or a local path when path is omitted." },
                        "data_url": { "type": "string", "description": "data:image/<mime>;base64,... URL." },
                        "detail": { "type": "string", "enum": ["auto", "low", "high"], "description": "Optional vision detail hint." }
                    }
                }
            ]
        }
    })
}

fn tool_declares_property(tool: &Value, prop: &str) -> bool {
    tool.get("inputSchema")
        .and_then(|s| s.get("properties"))
        .and_then(Value::as_object)
        .is_some_and(|props| props.contains_key(prop))
}

fn cloud_catalog_consult_supports_images(catalog: &crate::mcp_bridge::CloudMcpCatalog) -> bool {
    catalog
        .find_tool("tako_consult")
        .is_some_and(|tool| tool_declares_property(tool, "images"))
}

/// When the online cloud catalog's `tako_consult` does not declare
/// `inputSchema.properties.images` yet, merge the local `images` schema and
/// visual review note into the returned `tools/list` entry so clients can
/// discover and invoke visual review. If the cloud catalog already declares
/// `images`, preserve the cloud definition verbatim.
fn augment_cloud_consult_tool_schema(tools: &mut [Value]) {
    for tool in tools.iter_mut() {
        if tool.get("name").and_then(Value::as_str) != Some("tako_consult") {
            continue;
        }
        if tool_declares_property(tool, "images") {
            continue;
        }
        let Some(obj) = tool.as_object_mut() else {
            continue;
        };
        let schema_entry = obj
            .entry("inputSchema".to_string())
            .or_insert_with(|| json!({ "type": "object", "properties": {} }));
        if !schema_entry.is_object() {
            *schema_entry = json!({ "type": "object", "properties": {} });
        }
        if let Some(schema_obj) = schema_entry.as_object_mut() {
            let props_entry = schema_obj
                .entry("properties".to_string())
                .or_insert_with(|| json!({}));
            if !props_entry.is_object() {
                *props_entry = json!({});
            }
            if let Some(props_obj) = props_entry.as_object_mut() {
                props_obj.insert("images".to_string(), consult_images_property_schema());
            }
        }
        let existing_desc = obj
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if !existing_desc.contains("pass images:") {
            let merged_desc = if existing_desc.is_empty() {
                CONSULT_IMAGES_DESCRIPTION_NOTE.to_string()
            } else {
                format!("{existing_desc} {CONSULT_IMAGES_DESCRIPTION_NOTE}")
            };
            obj.insert("description".to_string(), Value::String(merged_desc));
        }
    }
}

fn consult_args_have_non_empty_images(name: &str, args: &Value) -> bool {
    if name != "tako_consult" {
        return false;
    }
    match args.get("images") {
        None | Some(Value::Null) => false,
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(_) => true,
    }
}

/// Fall back to local `tako_consult` execution only when non-empty `images`
/// are passed AND the remote MCP catalog does not yet declare
/// `inputSchema.properties.images`. Once the cloud catalog declares `images`,
/// calls flow through `execute_cloud_tool`, which encodes local paths first.
fn consult_images_need_local_execution(
    name: &str,
    args: &Value,
    catalog: &crate::mcp_bridge::CloudMcpCatalog,
) -> bool {
    consult_args_have_non_empty_images(name, args)
        && !cloud_catalog_consult_supports_images(catalog)
}

fn normalize_tool_arguments(raw: Option<&Value>) -> Value {
    let mut cur = raw.cloned().unwrap_or_else(|| json!({}));
    for _ in 0..4 {
        match cur {
            Value::String(ref s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    cur = json!({});
                    break;
                }
                if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                    cur = parsed;
                } else {
                    break;
                }
            }
            Value::Object(ref map) if map.len() == 1 => {
                if let Some(inner) = map.get("Arguments").or_else(|| map.get("arguments")) {
                    if inner.is_string() || inner.is_object() {
                        cur = inner.clone();
                        continue;
                    }
                }
                break;
            }
            _ => break,
        }
    }
    if cur.is_object() {
        cur
    } else {
        json!({})
    }
}

pub async fn handle_jsonrpc_message(paths: &AppPaths, msg: Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

    if method.starts_with("notifications/") || id.is_none() {
        return None;
    }
    let id = id.unwrap();

    let result = match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            let state = read_switch_state(paths);
            let default_instructions = "Prefer Tako MCP tools whenever the user asks for image generation/editing (tako_generate_image, default gpt-image-2.6-sunburst; when the user wants creative/visual-design options or an image comparison and has not pinned a single model, call it with the `models` array to render 2-3 complementary models in parallel — e.g. [\"gpt-image-2.6-sunburst\", \"nano-banana-2.1\"] or gpt-image-2.6-flare / gemini-3.1-flash-image — and tell the user how many images will be generated before doing so), video generation (tako_generate_video, grok-imagine-video-1.5 or Google Flow omni-1.2-flash), speech synthesis (tako_generate_audio, default mimo-v2.5-tts), music generation or audio editing (tako_generate_music, Google Flow lyria-3.5: generate, cover, extend, replace, split_stems), live web search (tako_web_search), a second-model opinion (tako_consult), deploying/publishing a website or HTML page online (tako_deploy_website / tako_website_status), or Tako balance/quota checks (tako_account_status). Follow tako-skill guardrails: preserve the user's explicit model choice; NEVER auto-retry paid image, video, or music calls on timeout/error (check tako_account_status first, and pass resume_task_id for video/music recovery); cite actual results[].url on web search without fabricating URLs; never delegate image tasks to built-in `image-generator` subagents when Tako MCP is mounted.";
            let instructions = match crate::mcp_bridge::fetch_cloud_catalog(paths, 2).await {
                Some(cat) if !cat.instructions.trim().is_empty() => {
                    if state.mcp.web_page && !cat.instructions.contains("tako_deploy_website") {
                        format!(
                            "{} Also use tako_deploy_website / tako_website_status when the user asks to deploy or publish a local website or HTML page online.",
                            cat.instructions.trim()
                        )
                    } else {
                        cat.instructions
                    }
                }
                _ => default_instructions.to_string(),
            };
            Ok(json!({
                "protocolVersion": requested,
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "tako-switch-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": instructions
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => {
            let state = read_switch_state(paths);
            let tools = match crate::mcp_bridge::fetch_cloud_catalog(paths, 4).await {
                Some(cat) => {
                    let mut list =
                        crate::mcp_bridge::filter_cloud_tools_for_config(&cat, &state.mcp);
                    augment_cloud_consult_tool_schema(&mut list);
                    if state.mcp.web_page {
                        let existing: HashSet<String> = list
                            .iter()
                            .filter_map(|t| t.get("name").and_then(Value::as_str).map(ToString::to_string))
                            .collect();
                        for local_tool in build_local_web_page_tools() {
                            if let Some(n) = local_tool.get("name").and_then(Value::as_str) {
                                if !existing.contains(n) {
                                    list.push(local_tool);
                                }
                            }
                        }
                    }
                    list
                }
                None => build_tools_catalog_for_paths(paths, &state.mcp),
            };
            Ok(json!({
                "tools": tools
            }))
        }
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = normalize_tool_arguments(params.get("arguments"));
            if !crate::mcp_bridge::is_local_only_tool(name) {
                if let Some(cat) = crate::mcp_bridge::fetch_cloud_catalog(paths, 4).await {
                    if cat.has_tool(name) {
                        let state = read_switch_state(paths);
                        if !crate::mcp_bridge::is_cloud_tool_enabled_by_name(
                            &cat,
                            name,
                            &state.mcp,
                        ) {
                            return Some(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "content": [{ "type": "text", "text": format!("Error: 工具 `{name}` 当前已在 Tako Switch 中关闭") }],
                                    "isError": true
                                }
                            }));
                        }
                        if !consult_images_need_local_execution(name, &args, &cat) {
                            if let crate::mcp_bridge::CloudBridgeOutcome::Handled {
                                content,
                                is_error,
                            } = crate::mcp_bridge::execute_cloud_tool(paths, name, &args, &cat)
                                .await
                            {
                                return Some(json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": {
                                        "content": content,
                                        "isError": is_error
                                    }
                                }));
                            }
                        }
                    }
                }
            }
            match call_tool(paths, name, args).await {
                Ok(text) => Ok(json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                })),
                Err(err) => Ok(json!({
                    "content": [{ "type": "text", "text": format!("Error: {err}") }],
                    "isError": true
                })),
            }
        }
        other => Err((-32601, format!("Method not found: {other}"))),
    };

    match result {
        Ok(res) => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": res
        })),
        Err((code, message)) => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message }
        })),
    }
}

const DEFAULT_MCP_WATCHDOG_MS: u64 = 3_000;
const MIN_MCP_WATCHDOG_MS: u64 = 20;

fn parse_explicit_parent_pid_from_args<I, S>(args: I) -> Option<u32>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let collected: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    for pair in collected.windows(2) {
        if pair[0] == "--parent-pid" {
            if let Ok(pid) = pair[1].trim().parse::<u32>() {
                if pid > 0 {
                    return Some(pid);
                }
            }
        }
    }
    for arg in &collected {
        if let Some(val) = arg.strip_prefix("--parent-pid=") {
            if let Ok(pid) = val.trim().parse::<u32>() {
                if pid > 0 {
                    return Some(pid);
                }
            }
        }
    }
    None
}

fn resolve_mcp_watchdog_interval() -> Duration {
    let ms = std::env::var("TAKO_MCP_WATCHDOG_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|v| v.max(MIN_MCP_WATCHDOG_MS))
        .unwrap_or(DEFAULT_MCP_WATCHDOG_MS);
    Duration::from_millis(ms)
}

#[cfg(unix)]
struct ParentWatchdog {
    explicit_pid: Option<u32>,
    boot_ppid: u32,
}

#[cfg(unix)]
fn is_unix_pid_alive(pid: u32) -> bool {
    if pid <= 1 || pid > i32::MAX as u32 {
        return false;
    }
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    let rc = unsafe { kill(pid as i32, 0) };
    if rc == 0 {
        return true;
    }
    // EPERM (1 on macOS & Linux) means the process is alive under another uid/sandbox.
    std::io::Error::last_os_error().raw_os_error() == Some(1)
}

#[cfg(unix)]
impl ParentWatchdog {
    fn from_explicit(explicit_pid: Option<u32>) -> Self {
        Self {
            explicit_pid,
            boot_ppid: std::os::unix::process::parent_id(),
        }
    }

    fn capture() -> Self {
        Self::from_explicit(parse_explicit_parent_pid_from_args(std::env::args()))
    }

    fn is_parent_alive(&self) -> bool {
        if let Some(pid) = self.explicit_pid {
            return is_unix_pid_alive(pid);
        }
        !(self.boot_ppid > 1 && std::os::unix::process::parent_id() != self.boot_ppid)
    }
}

#[cfg(windows)]
struct ParentWatchdog {
    parent_handle: Option<*mut std::ffi::c_void>,
    parent_missing_at_boot: bool,
}

#[cfg(windows)]
unsafe impl Send for ParentWatchdog {}

#[cfg(windows)]
impl ParentWatchdog {
    fn capture() -> Self {
        const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const ERROR_INVALID_PARAMETER: u32 = 87;
        const MAX_PATH: usize = 260;
        type Handle = *mut std::ffi::c_void;
        const INVALID_HANDLE_VALUE: Handle = -1_isize as Handle;

        #[repr(C)]
        struct ProcessEntry32W {
            size: u32,
            usage: u32,
            process_id: u32,
            default_heap_id: usize,
            module_id: u32,
            threads: u32,
            parent_process_id: u32,
            priority_base: i32,
            flags: u32,
            exe_file: [u16; MAX_PATH],
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcessId() -> u32;
            fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> Handle;
            fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
            fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
            fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> Handle;
            fn CloseHandle(handle: Handle) -> i32;
            fn GetLastError() -> u32;
        }

        let explicit = parse_explicit_parent_pid_from_args(std::env::args());
        let ppid = explicit.or_else(|| unsafe {
            let self_pid = GetCurrentProcessId();
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE || snap.is_null() {
                return None;
            }
            let mut entry: ProcessEntry32W = std::mem::zeroed();
            entry.size = std::mem::size_of::<ProcessEntry32W>() as u32;
            let mut found_ppid = None;
            let mut ok = Process32FirstW(snap, &mut entry);
            while ok != 0 {
                if entry.process_id == self_pid {
                    found_ppid = Some(entry.parent_process_id);
                    break;
                }
                ok = Process32NextW(snap, &mut entry);
            }
            let _ = CloseHandle(snap);
            found_ppid.filter(|&p| p > 0)
        });

        let Some(parent_pid) = ppid else {
            return Self {
                parent_handle: None,
                parent_missing_at_boot: false,
            };
        };

        let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, parent_pid) };
        if handle.is_null() {
            let err = unsafe { GetLastError() };
            return Self {
                parent_handle: None,
                parent_missing_at_boot: err == ERROR_INVALID_PARAMETER,
            };
        }

        Self {
            parent_handle: Some(handle),
            parent_missing_at_boot: false,
        }
    }

    fn is_parent_alive(&self) -> bool {
        const WAIT_TIMEOUT: u32 = 0x0000_0102;
        #[link(name = "kernel32")]
        extern "system" {
            fn WaitForSingleObject(handle: *mut std::ffi::c_void, milliseconds: u32) -> u32;
        }
        if self.parent_missing_at_boot {
            return false;
        }
        let Some(handle) = self.parent_handle else {
            return true;
        };
        unsafe { WaitForSingleObject(handle, 0) == WAIT_TIMEOUT }
    }
}

#[cfg(windows)]
impl Drop for ParentWatchdog {
    fn drop(&mut self) {
        #[link(name = "kernel32")]
        extern "system" {
            fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        }
        if let Some(handle) = self.parent_handle.take() {
            unsafe {
                let _ = CloseHandle(handle);
            }
        }
    }
}

pub async fn run_stdio_server() -> Result<(), String> {
    let parent_watchdog = ParentWatchdog::capture();
    let paths = AppPaths::detect()?;
    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut lines = BufReader::new(stdin).lines();
    let mut ticker = tokio::time::interval(resolve_mcp_watchdog_interval());
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker.tick().await;

    loop {
        let line = tokio::select! {
            res = lines.next_line() => {
                match res {
                    Ok(Some(line)) => line,
                    Ok(None) | Err(_) => break,
                }
            }
            _ = ticker.tick() => {
                if !parent_watchdog.is_parent_alive() {
                    let _ = stdout.flush().await;
                    std::process::exit(0);
                }
                continue;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
            let err_resp = json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": "Parse error" }
            });
            let out_line = format!("{err_resp}\n");
            let _ = stdout.write_all(out_line.as_bytes()).await;
            let _ = stdout.flush().await;
            continue;
        };

        if let Some(resp) = handle_jsonrpc_message(&paths, msg).await {
            let out_line = format!("{resp}\n");
            stdout
                .write_all(out_line.as_bytes())
                .await
                .map_err(|e| format!("写入 stdout 失败: {e}"))?;
            stdout
                .flush()
                .await
                .map_err(|e| format!("flush stdout 失败: {e}"))?;
        }
    }
    Ok(())
}

async fn call_tool(paths: &AppPaths, name: &str, args: Value) -> Result<String, String> {
    if name == "tako_account_status" {
        return exec_account_status(paths).await;
    }
    let state = read_switch_state(paths);
    let enabled = match name {
        "tako_generate_image" => state.mcp.image,
        "tako_generate_video" => state.mcp.video,
        "tako_generate_audio" | "tako_generate_music" => state.mcp.audio,
        "tako_web_search" => state.mcp.search,
        "tako_consult" => state.mcp.consult,
        "tako_deploy_website" | "tako_website_status" => state.mcp.web_page,
        _ => return Err(format!("未知工具: {name}")),
    };
    if !enabled {
        return Err(format!("工具 `{name}` 当前已在 Tako Switch 中关闭"));
    }

    if name == "tako_deploy_website" {
        return exec_deploy_website(paths, args).await;
    }
    if name == "tako_website_status" {
        return exec_website_status(paths, args).await;
    }

    let api_key = read_main_api_key(paths)
        .ok_or_else(|| "未检测到 Tako API Key，请先在 Tako Switch 登录或粘贴 cr_ Key".to_string())?;
    let base_url = state.normalized_base_url();

    match name {
        "tako_generate_image" => {
            exec_generate_image(paths, &state.mcp, &base_url, &api_key, args).await
        }
        "tako_generate_video" => {
            exec_generate_video(paths, &state.mcp, &base_url, &api_key, args).await
        }
        "tako_generate_audio" => {
            exec_generate_audio(paths, &state.mcp, &base_url, &api_key, args).await
        }
        "tako_generate_music" => {
            exec_generate_music(paths, &state.mcp, &base_url, &api_key, args).await
        }
        "tako_web_search" => {
            let bypass = crate::network::resolve_bypass_for_state(paths, &state).await;
            exec_web_search(&base_url, &api_key, bypass, args).await
        }
        "tako_consult" => {
            let bypass = crate::network::resolve_bypass_for_state(paths, &state).await;
            exec_consult(paths, &state.mcp, &base_url, &api_key, bypass, args).await
        }
        _ => unreachable!(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImageRequestMode {
    GeminiNative,
    JsonGeneration,
    MultipartEdit,
    JsonEdits,
}

fn collect_reference_images(paths: &AppPaths, args: &Value) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(single) = args
        .get("input_image_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let resolved = expand_user_path(paths, single);
        if seen.insert(resolved.clone()) {
            out.push(resolved);
        }
    }
    if let Some(arr) = args.get("input_image_paths").and_then(Value::as_array) {
        for item in arr {
            if let Some(raw) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                let resolved = expand_user_path(paths, raw);
                if seen.insert(resolved.clone()) {
                    out.push(resolved);
                }
            }
        }
    }
    out
}

fn aspect_ratio_for_gemini(aspect_ratio: Option<&str>, size: Option<&str>) -> Option<&'static str> {
    if let Some(ar) = aspect_ratio.map(str::trim).filter(|s| !s.is_empty()) {
        return match ar {
            "1:1" => Some("1:1"),
            "16:9" => Some("16:9"),
            "9:16" => Some("9:16"),
            "4:3" => Some("4:3"),
            "3:4" => Some("3:4"),
            "3:2" => Some("3:2"),
            "2:3" => Some("2:3"),
            _ => None,
        };
    }
    match size.map(str::trim) {
        Some("1024x1024") => Some("1:1"),
        Some("1536x1024") => Some("3:2"),
        Some("1024x1536") => Some("2:3"),
        Some("1792x1024") => Some("16:9"),
        Some("1024x1792") => Some("9:16"),
        _ => None,
    }
}

fn size_for_openai_image(size: Option<&str>, aspect_ratio: Option<&str>) -> Option<String> {
    if let Some(sz) = size.map(str::trim).filter(|s| !s.is_empty() && *s != "auto") {
        return Some(sz.to_string());
    }
    match aspect_ratio.map(str::trim) {
        Some("16:9") => Some("1792x1024".to_string()),
        Some("9:16") => Some("1024x1792".to_string()),
        Some("3:2" | "4:3") => Some("1536x1024".to_string()),
        Some("2:3" | "3:4") => Some("1024x1536".to_string()),
        Some("1:1") => Some("1024x1024".to_string()),
        _ => None,
    }
}

fn is_flow_image_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    lower == "nano-banana-2.1" || lower.starts_with("nano-banana")
}

fn image_request_mode(model: &str, ref_count: usize) -> Result<ImageRequestMode, String> {
    let lower = model.trim().to_ascii_lowercase();
    if lower.starts_with("gemini-") {
        return Ok(ImageRequestMode::GeminiNative);
    }
    if is_flow_image_model(&lower) {
        if ref_count > 5 {
            return Err("Google Flow nano-banana-2.1 最多支持 5 张参考图".to_string());
        }
        return Ok(if ref_count == 0 {
            ImageRequestMode::JsonGeneration
        } else {
            ImageRequestMode::JsonEdits
        });
    }
    if ref_count == 0 {
        return Ok(ImageRequestMode::JsonGeneration);
    }
    if lower.starts_with("grok-") {
        if ref_count > 3 {
            return Err("Grok 图像编辑目前最多支持 3 张参考图".to_string());
        }
        return Ok(ImageRequestMode::JsonEdits);
    }
    if ref_count > 1 {
        return Ok(ImageRequestMode::JsonEdits);
    }
    Ok(ImageRequestMode::MultipartEdit)
}

fn encode_image_data_uri(path: &Path) -> Result<(String, &'static str, Vec<u8>), String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("读取参考图 {} 失败: {e}", path.display()))?;
    let mime = detect_image_format_from_bytes(&bytes)
        .map(|(_, m)| m)
        .unwrap_or_else(|| detect_image_mime(path));
    let data_uri = format!("data:{mime};base64,{}", STANDARD.encode(&bytes));
    Ok((data_uri, mime, bytes))
}

struct ImageGenerationOutcome {
    bytes: Vec<u8>,
    ext: &'static str,
    mime: &'static str,
    references_used: usize,
    note: Option<String>,
}

fn parse_image_upscale(args: &Value) -> Result<Option<String>, String> {
    match args
        .get("upscale")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let lower = raw.to_ascii_lowercase();
            match lower.as_str() {
                "1k" | "2k" | "4k" => Ok(Some(lower)),
                _ => Err(format!("不支持的 upscale `{raw}`，仅支持 1k、2k、4k")),
            }
        }
        None => Ok(None),
    }
}

fn parse_image_thinking(args: &Value) -> Result<Option<String>, String> {
    match args
        .get("thinking")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let lower = raw.to_ascii_lowercase();
            match lower.as_str() {
                "low" | "medium" | "high" => Ok(Some(lower)),
                _ => Err(format!("不支持的 thinking `{raw}`，仅支持 low、medium、high")),
            }
        }
        None => Ok(None),
    }
}

async fn exec_generate_image(
    paths: &AppPaths,
    cfg: &McpToolsConfig,
    base_url: &str,
    api_key: &str,
    args: Value,
) -> Result<String, String> {
    let models = resolve_image_models(&args)?;
    // Option-level arguments are validated once so every model reports the same error.
    parse_image_upscale(&args)?;
    parse_image_thinking(&args)?;
    let output_path_arg = args.get("output_path").and_then(Value::as_str);
    let refs = collect_reference_images(paths, &args);
    let switch_state = read_switch_state(paths);
    let bypass_proxy = crate::network::resolve_bypass_for_state(paths, &switch_state).await;

    if models.len() == 1 {
        let model = models[0].clone();
        let outcome =
            generate_image_once(base_url, api_key, &args, &model, &refs, bypass_proxy).await?;
        let target = resolve_target_file(paths, cfg, output_path_arg, "tako-image", outcome.ext);
        write_atomic(&target, &outcome.bytes, false)?;
        let mut summary = json!({
            "saved_path": target.to_string_lossy(),
            "model": model,
            "mime_type": outcome.mime,
            "bytes": outcome.bytes.len(),
            "references_used": outcome.references_used,
        });
        if let Some(t) = outcome.note {
            summary["note"] = Value::String(t);
        }
        return serde_json::to_string_pretty(&summary).map_err(|e| e.to_string());
    }

    // Each model is an independent paid request. Per-model failures are collected and
    // never retried, and never cancel or hide the other models' successful images.
    let outcomes = futures_util::future::join_all(models.iter().map(|model| {
        let request = generate_image_once(base_url, api_key, &args, model, &refs, bypass_proxy);
        async move { (model.to_string(), request.await) }
    }))
    .await;

    let mut results = Vec::with_capacity(outcomes.len());
    let mut succeeded = 0usize;
    for (model, result) in outcomes {
        match result {
            Ok(outcome) => {
                let target = resolve_parallel_target_file(
                    paths,
                    cfg,
                    output_path_arg,
                    "tako-image",
                    outcome.ext,
                    &model,
                );
                match write_atomic(&target, &outcome.bytes, false) {
                    Ok(()) => {
                        succeeded += 1;
                        let mut item = json!({
                            "model": model,
                            "ok": true,
                            "saved_path": target.to_string_lossy(),
                            "mime_type": outcome.mime,
                            "bytes": outcome.bytes.len(),
                            "references_used": outcome.references_used,
                        });
                        if let Some(t) = outcome.note {
                            item["note"] = Value::String(t);
                        }
                        results.push(item);
                    }
                    Err(err) => results.push(json!({
                        "model": model,
                        "ok": false,
                        "error": err,
                    })),
                }
            }
            Err(err) => results.push(json!({
                "model": model,
                "ok": false,
                "error": err,
            })),
        }
    }

    let failed = results.len() - succeeded;
    let summary = json!({
        "models": models,
        "succeeded": succeeded,
        "failed": failed,
        "results": results,
    });
    let text = serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?;
    if succeeded == 0 {
        return Err(format!("全部模型生图失败（请勿自动重试）: {text}"));
    }
    Ok(text)
}

async fn generate_image_once(
    base_url: &str,
    api_key: &str,
    args: &Value,
    model: &str,
    refs: &[PathBuf],
    bypass_proxy: bool,
) -> Result<ImageGenerationOutcome, String> {
    let prompt = args
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "缺少必需参数 prompt".to_string())?;
    let aspect_ratio = args
        .get("aspect_ratio")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let size = args
        .get("size")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let upscale = parse_image_upscale(args)?;
    let thinking = parse_image_thinking(args)?;
    let flow_model = is_flow_image_model(model);
    if flow_model {
        if let Some(ar) = aspect_ratio {
            if !matches!(ar, "16:9" | "4:3" | "1:1" | "3:4" | "9:16") {
                return Err(format!(
                    "模型 {model} 不支持 aspect_ratio `{ar}`，仅支持 16:9、4:3、1:1、3:4、9:16"
                ));
            }
        }
    }
    let mode = image_request_mode(model, refs.len())?;
    let api_client = build_api_client(240, bypass_proxy)?;

    match mode {
        ImageRequestMode::GeminiNative => {
            let mut parts = Vec::with_capacity(refs.len() + 1);
            for ref_path in refs {
                let (_uri, mime, bytes) = encode_image_data_uri(ref_path)?;
                parts.push(json!({
                    "inlineData": {
                        "mimeType": mime,
                        "data": STANDARD.encode(&bytes),
                    }
                }));
            }
            parts.push(json!({ "text": prompt }));

            let mut gen_cfg = json!({
                "responseModalities": ["IMAGE", "TEXT"]
            });
            if let Some(ar) = aspect_ratio_for_gemini(aspect_ratio, size) {
                gen_cfg["imageConfig"] = json!({ "aspectRatio": ar });
            }

            let resp = api_client
                .post(format!("{base_url}/v1beta/models/{model}:generateContent"))
                .header("Authorization", format!("Bearer {api_key}"))
                .json(&json!({
                    "contents": [{ "role": "user", "parts": parts }],
                    "generationConfig": gen_cfg,
                }))
                .send()
                .await
                .map_err(|e| format!("生图请求失败（请勿自动重试）: {e}"))?;

            let status = resp.status();
            let body: Value = resp
                .json()
                .await
                .map_err(|e| format!("解析生图响应失败: {e}"))?;
            if !status.is_success() {
                return Err(format!("生图接口返回 {status}（请勿自动重试）: {body}"));
            }

            let (img_bytes, raw_mime, notes) = extract_gemini_image(&body)?;
            let (ext, mime) = detect_image_format_from_bytes(&img_bytes).unwrap_or_else(|| {
                if raw_mime.contains("jpeg") || raw_mime.contains("jpg") {
                    ("jpg", "image/jpeg")
                } else if raw_mime.contains("webp") {
                    ("webp", "image/webp")
                } else {
                    ("png", "image/png")
                }
            });
            Ok(ImageGenerationOutcome {
                bytes: img_bytes,
                ext,
                mime,
                references_used: refs.len(),
                note: notes,
            })
        }
        ImageRequestMode::JsonGeneration | ImageRequestMode::MultipartEdit | ImageRequestMode::JsonEdits => {
            let resolved_size = if flow_model {
                size.filter(|s| *s != "auto" && aspect_ratio.is_none())
                    .map(str::to_string)
            } else {
                size_for_openai_image(size, aspect_ratio)
            };
            let resp = match mode {
                ImageRequestMode::MultipartEdit => {
                    let ref_path = &refs[0];
                    let bytes = std::fs::read(ref_path)
                        .map_err(|e| format!("读取参考图 {} 失败: {e}", ref_path.display()))?;
                    let mime = detect_image_format_from_bytes(&bytes)
                        .map(|(_, m)| m)
                        .unwrap_or_else(|| detect_image_mime(ref_path));
                    let filename = ref_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("input.png")
                        .to_string();
                    let part = multipart::Part::bytes(bytes)
                        .file_name(filename)
                        .mime_str(mime)
                        .map_err(|e| e.to_string())?;
                    let mut form = multipart::Form::new()
                        .text("model", model.to_string())
                        .text("prompt", prompt.to_string())
                        .text("n", "1".to_string())
                        .text("response_format", "b64_json".to_string())
                        .part("image", part);
                    if let Some(ref sz) = resolved_size {
                        form = form.text("size", sz.clone());
                    }
                    if let Some(ref up) = upscale {
                        form = form.text("upscale", up.clone());
                    }
                    if let Some(ref th) = thinking {
                        form = form.text("thinking", th.clone());
                    }
                    api_client
                        .post(format!("{base_url}/v1/images/edits"))
                        .header("Authorization", format!("Bearer {api_key}"))
                        .multipart(form)
                        .send()
                        .await
                        .map_err(|e| format!("图像编辑请求失败（请勿自动重试）: {e}"))?
                }
                ImageRequestMode::JsonEdits => {
                    let mut images_arr = Vec::with_capacity(refs.len());
                    for ref_path in refs {
                        let (data_uri, _, _) = encode_image_data_uri(ref_path)?;
                        images_arr.push(json!({ "image_url": data_uri }));
                    }
                    let mut payload = json!({
                        "model": model,
                        "prompt": prompt,
                        "n": 1,
                        "response_format": "b64_json",
                        "images": images_arr,
                    });
                    if let Some(ref sz) = resolved_size {
                        payload["size"] = Value::String(sz.clone());
                    }
                    if flow_model {
                        if let Some(ar) = aspect_ratio {
                            payload["aspect_ratio"] = Value::String(ar.to_string());
                        }
                    }
                    if let Some(ref up) = upscale {
                        payload["upscale"] = Value::String(up.clone());
                    }
                    if let Some(ref th) = thinking {
                        payload["thinking"] = Value::String(th.clone());
                    }
                    api_client
                        .post(format!("{base_url}/v1/images/edits"))
                        .header("Authorization", format!("Bearer {api_key}"))
                        .json(&payload)
                        .send()
                        .await
                        .map_err(|e| format!("图像编辑请求失败（请勿自动重试）: {e}"))?
                }
                ImageRequestMode::JsonGeneration => {
                    let mut payload = json!({
                        "model": model,
                        "prompt": prompt,
                        "n": 1,
                        "response_format": "b64_json"
                    });
                    if let Some(ref sz) = resolved_size {
                        payload["size"] = Value::String(sz.clone());
                    }
                    if flow_model {
                        if let Some(ar) = aspect_ratio {
                            payload["aspect_ratio"] = Value::String(ar.to_string());
                        }
                    }
                    if let Some(ref up) = upscale {
                        payload["upscale"] = Value::String(up.clone());
                    }
                    if let Some(ref th) = thinking {
                        payload["thinking"] = Value::String(th.clone());
                    }
                    api_client
                        .post(format!("{base_url}/v1/images/generations"))
                        .header("Authorization", format!("Bearer {api_key}"))
                        .json(&payload)
                        .send()
                        .await
                        .map_err(|e| format!("生图请求失败（请勿自动重试）: {e}"))?
                }
                ImageRequestMode::GeminiNative => unreachable!(),
            };

            let status = resp.status();
            let body: Value = resp
                .json()
                .await
                .map_err(|e| format!("解析生图响应失败: {e}"))?;
            if !status.is_success() {
                return Err(format!("生图接口返回 {status}（请勿自动重试）: {body}"));
            }

            let img_bytes = if let Some(b64) = body.pointer("/data/0/b64_json").and_then(Value::as_str)
            {
                STANDARD
                    .decode(b64)
                    .map_err(|e| format!("解码图片 base64 失败: {e}"))?
            } else if let Some(url) = body.pointer("/data/0/url").and_then(Value::as_str) {
                let cdn_client = build_cdn_client(120, bypass_proxy)?;
                let dl = cdn_client
                    .get(url)
                    .send()
                    .await
                    .map_err(|e| format!("下载图片 URL 失败（请勿自动重试）: {e}"))?;
                if !dl.status().is_success() {
                    return Err(format!("图片 CDN 返回 HTTP {}", dl.status()));
                }
                dl.bytes()
                    .await
                    .map_err(|e| format!("读取图片字节失败: {e}"))?
                    .to_vec()
            } else {
                return Err(format!("响应未包含图片数据: {body}"));
            };

            let (ext, mime) = detect_image_format_from_bytes(&img_bytes)
                .ok_or_else(|| "下载内容未通过 PNG/JPEG/WebP 文件头校验，请勿自动重试".to_string())?;
            Ok(ImageGenerationOutcome {
                bytes: img_bytes,
                ext,
                mime,
                references_used: refs.len(),
                note: None,
            })
        }
    }
}

fn extract_gemini_image(body: &Value) -> Result<(Vec<u8>, String, Option<String>), String> {
    let parts = body
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("Gemini 响应缺少 candidates[0].content.parts: {body}"))?;

    let mut image_bytes = None;
    let mut mime = "image/png".to_string();
    let mut texts = Vec::new();

    for p in parts {
        let inline = p.get("inlineData").or_else(|| p.get("inline_data"));
        if let Some(obj) = inline {
            if let Some(data) = obj.get("data").and_then(Value::as_str) {
                mime = obj
                    .get("mimeType")
                    .or_else(|| obj.get("mime_type"))
                    .and_then(Value::as_str)
                    .unwrap_or("image/png")
                    .to_string();
                image_bytes = Some(
                    STANDARD
                        .decode(data)
                        .map_err(|e| format!("解码 Gemini 图片失败: {e}"))?,
                );
            }
        }
        if let Some(t) = p.get("text").and_then(Value::as_str) {
            if !t.trim().is_empty() {
                texts.push(t.trim().to_string());
            }
        }
    }

    let bytes = image_bytes.ok_or_else(|| {
        if texts.is_empty() {
            format!("响应未包含图片: {body}")
        } else {
            format!("模型未返回图片，文本输出: {}", texts.join("\n"))
        }
    })?;

    let note = (!texts.is_empty()).then(|| texts.join("\n"));
    Ok((bytes, mime, note))
}

pub fn build_tools_catalog_for_paths(paths: &AppPaths, cfg: &McpToolsConfig) -> Vec<Value> {
    let mut tools = build_tools_catalog(cfg);
    let base_url = read_switch_state(paths).normalized_base_url();
    let cred_tag = crate::config::catalog_cred_tag_for_main_key(paths);
    let Some(cat_body) = crate::config::read_any_persisted_catalog_body(
        paths,
        &base_url,
        cred_tag.as_deref(),
    ) else {
        return tools;
    };
    let Some(models) = cat_body.get("models").and_then(Value::as_array) else {
        return tools;
    };
    let mut live_video_ids: Vec<String> = Vec::new();
    for item in models {
        let Some(id) = item.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if item.get("capability").and_then(Value::as_str) == Some("video") {
            live_video_ids.push(id.to_string());
        }
    }
    if !live_video_ids.is_empty() {
        for tool in &mut tools {
            if tool.get("name").and_then(Value::as_str) == Some("tako_generate_video") {
                if let Some(enum_arr) = tool
                    .pointer_mut("/inputSchema/properties/model/enum")
                    .and_then(Value::as_array_mut)
                {
                    for vid in &live_video_ids {
                        if !enum_arr.iter().any(|v| v.as_str() == Some(vid.as_str())) {
                            enum_arr.push(Value::String(vid.clone()));
                        }
                    }
                }
            }
        }
    }
    tools
}

fn lookup_cached_model_entry(paths: &AppPaths, model_id: &str) -> Option<Value> {
    let base_url = read_switch_state(paths).normalized_base_url();
    let cred_tag = crate::config::catalog_cred_tag_for_main_key(paths);
    let body = crate::config::read_any_persisted_catalog_body(
        paths,
        &base_url,
        cred_tag.as_deref(),
    )?;
    let arr = body.get("models")?.as_array()?;
    let target = model_id.trim();
    arr.iter()
        .find(|m| {
            m.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id.eq_ignore_ascii_case(target))
        })
        .cloned()
}

fn lookup_cached_mcp_preset_default(paths: &AppPaths, slot: &str) -> Option<String> {
    let base_url = read_switch_state(paths).normalized_base_url();
    let cred_tag = crate::config::catalog_cred_tag_for_main_key(paths);
    let body = crate::config::read_any_persisted_catalog_body(
        paths,
        &base_url,
        cred_tag.as_deref(),
    )?;
    let presets = body.get("client_presets")?;
    crate::config::extract_preset_default_model(presets, "mcp", slot)
}

fn normalize_video_model(raw: Option<&str>) -> Result<String, String> {
    let trimmed = raw.map(str::trim).unwrap_or("");
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.is_empty()
        || lower == "grok-imagine-video-1.5"
        || lower == "grok-imagine-video"
    {
        Ok("grok-imagine-video-1.5".to_string())
    } else if lower == "omni-1.2-flash" {
        Ok("omni-1.2-flash".to_string())
    } else if lower.starts_with("doubao-seedance-")
        || lower.starts_with("happywan")
        || lower.starts_with("kling-")
        || lower.starts_with("vidu-")
        || lower.starts_with("wan2.")
    {
        Ok(trimmed.to_string())
    } else {
        Err(format!(
            "不支持的视频模型 `{trimmed}`，请从统一目录可用视频模型中选择"
        ))
    }
}

fn normalize_video_model_for_paths(paths: &AppPaths, raw: Option<&str>) -> Result<String, String> {
    let trimmed = raw.map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return Ok(lookup_cached_mcp_preset_default(paths, "video")
            .unwrap_or_else(|| "grok-imagine-video-1.5".to_string()));
    }
    if let Some(entry) = lookup_cached_model_entry(paths, trimmed) {
        if entry.get("capability").and_then(Value::as_str) == Some("video") {
            if let Some(canonical_id) = entry.get("id").and_then(Value::as_str) {
                return Ok(canonical_id.to_string());
            }
        }
    }
    normalize_video_model(Some(trimmed))
}

fn resolve_video_image_value(paths: &AppPaths, val: &str) -> Result<String, String> {
    let trimmed = val.trim();
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("data:")
    {
        return Ok(trimmed.to_string());
    }
    let path = expand_user_path(paths, trimmed);
    let (data_uri, _, _) = encode_image_data_uri(&path)?;
    Ok(data_uri)
}

fn resolve_video_image_input(paths: &AppPaths, args: &Value) -> Result<Option<String>, String> {
    let raw = args
        .get("input_reference_path")
        .or_else(|| args.get("image"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(val) = raw else {
        return Ok(None);
    };
    resolve_video_image_value(paths, val).map(Some)
}

fn resolve_video_last_frame_input(paths: &AppPaths, args: &Value) -> Result<Option<String>, String> {
    let raw = args
        .get("last_frame_path")
        .or_else(|| args.get("last_frame"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(val) = raw else {
        return Ok(None);
    };
    resolve_video_image_value(paths, val).map(Some)
}

fn resolve_video_reference_images(paths: &AppPaths, args: &Value) -> Result<Vec<String>, String> {
    let Some(raw) = args
        .get("reference_image_paths")
        .or_else(|| args.get("reference_images"))
    else {
        return Ok(Vec::new());
    };
    if raw.is_null() {
        return Ok(Vec::new());
    }
    let arr = raw
        .as_array()
        .ok_or_else(|| "reference_image_paths 必须为路径/URL 字符串数组".to_string())?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            out.push(resolve_video_image_value(paths, s)?);
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn build_video_submit_payload(
    prompt: Option<&str>,
    model: &str,
    duration: i64,
    resolution: &str,
    aspect_ratio: Option<&str>,
    image: Option<&str>,
    last_frame: Option<&str>,
    ref_images: &[String],
) -> Value {
    let mut payload = json!({
        "model": model,
        "duration": duration,
        "resolution": resolution,
    });
    if let Some(p) = prompt.map(str::trim).filter(|s| !s.is_empty()) {
        payload["prompt"] = Value::String(p.to_string());
    }
    if let Some(ar) = aspect_ratio.map(str::trim).filter(|s| !s.is_empty()) {
        payload["aspect_ratio"] = Value::String(ar.to_string());
    }
    if let Some(img) = image.filter(|s| !s.trim().is_empty()) {
        payload["image"] = Value::String(img.to_string());
    }
    if let Some(lf) = last_frame.filter(|s| !s.trim().is_empty()) {
        payload["last_frame"] = Value::String(lf.to_string());
    }
    if !ref_images.is_empty() {
        payload["reference_images"] = Value::Array(
            ref_images
                .iter()
                .map(|url| json!({ "url": url }))
                .collect(),
        );
        payload["reference_image_urls"] = Value::Array(
            ref_images
                .iter()
                .map(|url| Value::String(url.clone()))
                .collect(),
        );
    }
    payload
}

fn extract_video_task_id(body: &Value) -> Option<String> {
    for ptr in [
        "/id",
        "/task_id",
        "/task/id",
        "/task/task_id",
        "/data/id",
        "/data/task_id",
    ] {
        if let Some(s) = body
            .pointer(ptr)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum VideoPollOutcome {
    Completed,
    Failed(String),
    Pending,
}

fn classify_video_poll_state(body: &Value) -> (String, u64, VideoPollOutcome) {
    let status = [
        "/status",
        "/state",
        "/task_status",
        "/task/status",
        "/task/state",
        "/task/task_status",
        "/data/status",
        "/data/state",
        "/data/task_status",
    ]
    .into_iter()
    .find_map(|ptr| {
        body.pointer(ptr)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
    .unwrap_or("unknown")
    .to_string();

    let progress = ["/progress", "/task/progress", "/data/progress"]
        .into_iter()
        .find_map(|ptr| body.pointer(ptr).and_then(Value::as_u64))
        .unwrap_or(0);

    let lower = status.to_ascii_lowercase();
    let outcome = match lower.as_str() {
        "success" | "succeeded" | "done" | "completed" | "finished" | "ok" => {
            VideoPollOutcome::Completed
        }
        "failure" | "failed" | "error" | "cancelled" | "canceled" | "rejected" | "expired" => {
            let reason = [
                "/fail_reason",
                "/error/message",
                "/error",
                "/message",
                "/task/fail_reason",
                "/data/fail_reason",
                "/task/error",
                "/data/error",
            ]
            .into_iter()
            .find_map(|ptr| {
                body.pointer(ptr)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("上游生成失败")
            .to_string();
            VideoPollOutcome::Failed(reason)
        }
        _ => VideoPollOutcome::Pending,
    };
    (status, progress, outcome)
}

async fn exec_generate_video(
    paths: &AppPaths,
    cfg: &McpToolsConfig,
    base_url: &str,
    api_key: &str,
    args: Value,
) -> Result<String, String> {
    let model = normalize_video_model_for_paths(paths, args.get("model").and_then(Value::as_str))?;
    let video_spec = lookup_cached_model_entry(paths, &model)
        .and_then(|e| e.pointer("/media_spec/video").cloned())
        .filter(Value::is_object);
    let lower_model = model.to_ascii_lowercase();
    let is_flow_video = lower_model == "omni-1.2-flash" || lower_model.starts_with("omni-1.2");
    let is_seedance = lower_model.contains("seedance");
    let is_happywan = lower_model.starts_with("happywan");
    let is_grok_video = lower_model.starts_with("grok-imagine-video");
    let spec_wait_secs = video_spec
        .as_ref()
        .and_then(|s| s.pointer("/limits/default_poll_timeout_secs"))
        .and_then(Value::as_u64)
        .filter(|&n| n >= 5);
    let default_wait_secs = spec_wait_secs.unwrap_or(if is_flow_video || is_seedance || is_happywan {
        180
    } else {
        120
    });
    let wait_secs = args
        .get("wait_timeout_secs")
        .and_then(Value::as_u64)
        .unwrap_or(default_wait_secs)
        .clamp(5, 600);
    let output_path_arg = args.get("output_path").and_then(Value::as_str);

    let switch_state = read_switch_state(paths);
    let bypass_proxy = crate::network::resolve_bypass_for_state(paths, &switch_state).await;
    let api_client = build_api_client(90, bypass_proxy)?;

    let task_id = if let Some(existing) = args
        .get("resume_task_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        existing.to_string()
    } else {
        let prompt = args
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let raw_dur = args.get("duration").and_then(Value::as_i64);
        let duration: i64 = if let Some(ref spec) = video_spec {
            let def_d = spec
                .get("default_duration")
                .and_then(Value::as_i64)
                .filter(|&d| d > 0)
                .unwrap_or(if is_flow_video { 8 } else { 5 });
            let d = raw_dur.unwrap_or(def_d);
            if let Some(durs) = spec.get("durations").and_then(Value::as_object) {
                let supports_auto = durs
                    .get("supports_auto_duration")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !(d == -1 && supports_auto) {
                    if let Some(vals) = durs.get("values").and_then(Value::as_array) {
                        let allowed: Vec<i64> = vals.iter().filter_map(Value::as_i64).collect();
                        if !allowed.is_empty() && !allowed.contains(&d) {
                            return Err(format!("{model} 的 duration 仅支持 {allowed:?} 秒"));
                        }
                    } else if let (Some(min_d), Some(max_d)) = (
                        durs.get("min").and_then(Value::as_i64),
                        durs.get("max").and_then(Value::as_i64),
                    ) {
                        if !(min_d..=max_d).contains(&d) {
                            return Err(format!(
                                "{model} 的 duration 必须为 {min_d}-{max_d} 之间的整数秒"
                            ));
                        }
                    }
                }
            }
            d
        } else {
            match raw_dur {
                Some(d) if is_flow_video => {
                    if !(3..=15).contains(&d) {
                        return Err("omni-1.2-flash 的 duration 必须为 3-15 之间的整数秒".to_string());
                    }
                    d
                }
                Some(d) if is_seedance => {
                    let max_sd = if lower_model.contains("2.5") { 30 } else { 15 };
                    if !(4..=max_sd).contains(&d) {
                        return Err(format!("{model} 的 duration 必须为 4-{max_sd} 之间的整数秒"));
                    }
                    d
                }
                Some(d) if is_happywan => {
                    if d != -1 && !(2..=45).contains(&d) {
                        return Err(format!("{model} 的 duration 必须为 -1 或 2-45 之间的整数秒"));
                    }
                    d
                }
                Some(d) if is_grok_video => d.clamp(1, 15),
                Some(d) => d.clamp(-1, 45),
                None => {
                    if is_flow_video {
                        8
                    } else {
                        5
                    }
                }
            }
        };
        let raw_resolution = args
            .get("resolution")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());
        let default_res = video_spec
            .as_ref()
            .and_then(|s| s.get("default_resolution"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(if is_flow_video || is_seedance || is_happywan {
                "720p"
            } else {
                "480p"
            });
        let resolution = raw_resolution.as_deref().unwrap_or(default_res);
        if let Some(allowed_res) = video_spec
            .as_ref()
            .and_then(|s| s.get("resolutions"))
            .and_then(Value::as_array)
        {
            let allowed: Vec<&str> = allowed_res.iter().filter_map(Value::as_str).collect();
            if !allowed.is_empty() && !allowed.iter().any(|r| r.eq_ignore_ascii_case(resolution)) {
                return Err(format!("{model} 不支持分辨率 `{resolution}`，仅支持 {allowed:?}"));
            }
        } else if is_flow_video && !matches!(resolution, "360p" | "720p" | "1080p" | "4k") {
            return Err(format!(
                "omni-1.2-flash 不支持分辨率 `{resolution}`，仅支持 360p、720p、1080p、4k"
            ));
        } else if is_grok_video && !matches!(resolution, "480p" | "720p" | "1080p") {
            return Err(format!(
                "grok-imagine-video-1.5 不支持分辨率 `{resolution}`，仅支持 480p、720p、1080p"
            ));
        }
        let aspect_ratio = args
            .get("aspect_ratio")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let (Some(ar), Some(allowed_ar)) = (
            aspect_ratio,
            video_spec
                .as_ref()
                .and_then(|s| s.get("aspect_ratios"))
                .and_then(Value::as_array),
        ) {
            let allowed: Vec<&str> = allowed_ar.iter().filter_map(Value::as_str).collect();
            if !allowed.is_empty() && !allowed.contains(&ar) {
                return Err(format!("{model} 不支持画幅 `{ar}`，仅支持 {allowed:?}"));
            }
        } else if is_flow_video {
            if let Some(ar) = aspect_ratio {
                if !matches!(ar, "16:9" | "9:16") {
                    return Err(format!(
                        "omni-1.2-flash 不支持画幅 `{ar}`，仅支持 16:9 或 9:16"
                    ));
                }
            }
        }
        let image_ref = resolve_video_image_input(paths, &args)?;
        let last_frame_ref = resolve_video_last_frame_input(paths, &args)?;
        let requires_first_for_last = video_spec
            .as_ref()
            .and_then(|s| s.get("requires_first_frame_for_last"))
            .and_then(Value::as_bool)
            .unwrap_or(is_flow_video);
        if requires_first_for_last && last_frame_ref.is_some() && image_ref.is_none() {
            return Err(format!(
                "{model} 传入 last_frame_path 时必须同时提供 input_reference_path 首帧"
            ));
        }
        let ref_images = resolve_video_reference_images(paths, &args)?;
        let max_refs = video_spec
            .as_ref()
            .and_then(|s| s.get("max_reference_images"))
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .unwrap_or(if is_flow_video { 5 } else { 0 });
        if max_refs > 0 && ref_images.len() > max_refs {
            return Err(format!(
                "{model} 最多支持 {max_refs} 张 reference_image_paths 参考图"
            ));
        }
        if prompt.is_none() && !(image_ref.is_some() && last_frame_ref.is_some()) {
            return Err("缺少 prompt 或 resume_task_id（仅同时提供首尾帧时可省略 prompt）".to_string());
        }
        let payload = build_video_submit_payload(
            prompt,
            &model,
            duration,
            resolution,
            aspect_ratio,
            image_ref.as_deref(),
            last_frame_ref.as_deref(),
            &ref_images,
        );

        let submit_resp = api_client
            .post(format!("{base_url}/v1/videos/generations"))
            .header("Authorization", format!("Bearer {api_key}"))
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("提交视频任务失败（请勿自动重试）: {e}"))?;

        let status = submit_resp.status();
        let body: Value = submit_resp
            .json()
            .await
            .map_err(|e| format!("解析视频提交响应失败: {e}"))?;
        if !status.is_success() {
            return Err(format!("视频任务提交失败 ({status}，请勿自动重试): {body}"));
        }
        extract_video_task_id(&body).ok_or_else(|| format!("响应缺少任务 id: {body}"))?
    };

    let deadline = tokio::time::Instant::now() + Duration::from_secs(wait_secs);
    let mut last_status = "queued".to_string();
    let mut last_progress = 0u64;

    loop {
        if tokio::time::Instant::now() >= deadline {
            return serde_json::to_string_pretty(&json!({
                "status": last_status,
                "progress": last_progress,
                "task_id": task_id,
                "message": "轮询等待超时，视频仍在生成中。请勿重复付费提交新任务，稍后传入 resume_task_id 继续下载。"
            }))
            .map_err(|e| e.to_string());
        }

        let poll_resp = api_client
            .get(format!("{base_url}/v1/videos/{task_id}"))
            .header("Authorization", format!("Bearer {api_key}"))
            .send()
            .await
            .map_err(|e| {
                format!("轮询视频任务 {task_id} 失败（请传入 resume_task_id 恢复，切勿重新提交）: {e}")
            })?;
        let pstatus = poll_resp.status();
        let pbody: Value = poll_resp
            .json()
            .await
            .map_err(|e| format!("解析视频状态失败 (task_id={task_id}): {e}"))?;
        if !pstatus.is_success() {
            return Err(format!(
                "查询视频任务 {task_id} 返回 {pstatus}（请勿自动重复提交）: {pbody}"
            ));
        }

        let (st, prog, outcome) = classify_video_poll_state(&pbody);
        last_status = st;
        last_progress = prog;

        match outcome {
            VideoPollOutcome::Completed => break,
            VideoPollOutcome::Failed(reason) => {
                return Err(format!(
                    "视频任务 {task_id} 失败（请勿自动重复提交）: {reason}"
                ));
            }
            VideoPollOutcome::Pending => {
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        }
    }

    let dl_resp = api_client
        .get(format!("{base_url}/v1/videos/{task_id}/content"))
        .header("Authorization", format!("Bearer {api_key}"))
        .send()
        .await
        .map_err(|e| {
            format!("下载视频 {task_id} 失败（请传 resume_task_id 恢复下载，切勿重新生成）: {e}")
        })?;
    if !dl_resp.status().is_success() {
        let code = dl_resp.status();
        let err_txt = dl_resp.text().await.unwrap_or_default();
        return Err(format!(
            "下载视频 {task_id} 返回 {code}（请传 resume_task_id 恢复）: {err_txt}"
        ));
    }

    let content_type = dl_resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let raw_bytes = dl_resp
        .bytes()
        .await
        .map_err(|e| format!("读取视频内容失败 (task_id={task_id}): {e}"))?
        .to_vec();

    let mp4_bytes = if content_type.contains("json") || raw_bytes.first() == Some(&b'{') {
        let v: Value = serde_json::from_slice(&raw_bytes)
            .map_err(|e| format!("解析视频下载 JSON 失败 (task_id={task_id}): {e}"))?;
        if let Some(b64) = ["/b64_json", "/video_base64", "/data/b64_json", "/data/0/b64_json"]
            .into_iter()
            .find_map(|p| v.pointer(p).and_then(Value::as_str))
        {
            STANDARD
                .decode(b64)
                .map_err(|e| format!("解码视频 base64 失败 (task_id={task_id}): {e}"))?
        } else if let Some(url) = ["/url", "/video_url", "/data/url", "/data/0/url"]
            .into_iter()
            .find_map(|p| v.pointer(p).and_then(Value::as_str))
        {
            let cdn_client = build_cdn_client(180, bypass_proxy)?;
            let cdn_resp = cdn_client
                .get(url)
                .send()
                .await
                .map_err(|e| format!("从视频 CDN 下载失败 (task_id={task_id}): {e}"))?;
            if !cdn_resp.status().is_success() {
                return Err(format!(
                    "视频 CDN 返回 {}（可传 resume_task_id 重试下载）",
                    cdn_resp.status()
                ));
            }
            cdn_resp
                .bytes()
                .await
                .map_err(|e| format!("读取视频 CDN 流失败 (task_id={task_id}): {e}"))?
                .to_vec()
        } else {
            return Err(format!(
                "视频下载返回 JSON 但缺少 MP4 url/b64_json (task_id={task_id}): {v}"
            ));
        }
    } else {
        raw_bytes
    };

    if !is_valid_mp4(&mp4_bytes) {
        return Err(format!(
            "下载的视频未通过 MP4 (ftyp) 文件头校验（task_id={task_id}，bytes={}，请传 resume_task_id 排查，切勿盲目重试提交）",
            mp4_bytes.len()
        ));
    }

    let target = resolve_target_file(paths, cfg, output_path_arg, "tako-video", "mp4");
    write_atomic(&target, &mp4_bytes, false)?;

    serde_json::to_string_pretty(&json!({
        "status": "completed",
        "task_id": task_id,
        "model": model,
        "saved_path": target.to_string_lossy(),
        "bytes": mp4_bytes.len()
    }))
    .map_err(|e| e.to_string())
}

fn normalize_audio_format(raw: Option<&str>) -> Result<&'static str, String> {
    let trimmed = raw.map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return Ok("wav");
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "wav" | "wave" => Ok("wav"),
        "mp3" => Ok("mp3"),
        "pcm" | "pcm16" => Ok("pcm"),
        other => Err(format!(
            "不支持的音频格式 `{other}`，Tako Speech API 仅支持 wav、mp3、pcm"
        )),
    }
}

fn build_audio_request_payload(
    paths: &AppPaths,
    args: &Value,
) -> Result<(Value, &'static str, String, Option<String>), String> {
    let model = args
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("mimo-v2.5-tts")
        .to_string();
    let format = normalize_audio_format(args.get("response_format").and_then(Value::as_str))?;
    let instructions = args
        .get("instructions")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let input = args
        .get("input")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let is_voicedesign = model == "mimo-v2.5-tts-voicedesign";
    let is_voiceclone = model == "mimo-v2.5-tts-voiceclone";

    if input.is_none() && !(is_voicedesign && instructions.is_some()) {
        return Err("缺少必需参数 input（仅 mimo-v2.5-tts-voicedesign 提供 instructions 时可省略）".to_string());
    }

    let mut payload = json!({
        "model": model,
        "response_format": format,
    });
    if let Some(ref text) = input {
        payload["input"] = Value::String(text.clone());
    }
    if let Some(ref inst) = instructions {
        payload["instructions"] = Value::String(inst.clone());
    }

    let voice_sample_path = args
        .get("voice_sample_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let explicit_voice = args
        .get("voice")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let voice_used = if is_voicedesign {
        None
    } else if is_voiceclone {
        let data_uri = if let Some(sample_raw) = voice_sample_path {
            let sample_path = expand_user_path(paths, sample_raw);
            let bytes = std::fs::read(&sample_path)
                .map_err(|e| format!("读取声音克隆样本 {} 失败: {e}", sample_path.display()))?;
            if bytes.len() > MAX_VOICE_SAMPLE_BYTES {
                return Err(format!(
                    "声音克隆样本超过 10MB 上限（当前 {} 字节）",
                    bytes.len()
                ));
            }
            let mime = detect_audio_mime(&sample_path);
            format!("data:{mime};base64,{}", STANDARD.encode(&bytes))
        } else if let Some(v) = explicit_voice.filter(|v| v.starts_with("data:")) {
            v.to_string()
        } else {
            return Err("mimo-v2.5-tts-voiceclone 必须传入 voice_sample_path（或 data: URI 格式的 voice）".to_string());
        };
        payload["voice"] = Value::String(data_uri);
        Some("<voice_sample>".to_string())
    } else {
        if let Some(v) = explicit_voice {
            if v.starts_with("data:") {
                return Err("预设语音模型不支持 data: URI 作为 voice；请改用 mimo-v2.5-tts-voiceclone".to_string());
            }
        }
        let spec_default_voice = lookup_cached_model_entry(paths, &model)
            .and_then(|e| e.pointer("/media_spec/tts/default_voice").cloned())
            .and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string));
        let chosen = explicit_voice
            .map(str::to_string)
            .or(spec_default_voice)
            .unwrap_or_else(|| "冰糖".to_string());
        payload["voice"] = Value::String(chosen.clone());
        Some(chosen)
    };

    Ok((payload, format, model, voice_used))
}

async fn exec_generate_audio(
    paths: &AppPaths,
    cfg: &McpToolsConfig,
    base_url: &str,
    api_key: &str,
    args: Value,
) -> Result<String, String> {
    if args
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|m| m.eq_ignore_ascii_case("lyria-3.5"))
    {
        let mut delegated = args;
        if let Some(obj) = delegated.as_object_mut() {
            obj.insert("model".to_string(), Value::String("lyria-3.5".to_string()));
            if obj.get("prompt").and_then(Value::as_str).map(str::trim).unwrap_or("").is_empty() {
                if let Some(inp) = obj.get("input").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    obj.insert("prompt".to_string(), Value::String(inp.to_string()));
                }
            }
            if obj.get("format").is_none() {
                if let Some(rf) = obj.get("response_format").and_then(Value::as_str).map(|s| s.trim().to_ascii_lowercase()) {
                    if matches!(rf.as_str(), "m4a" | "wav" | "both") {
                        obj.insert("format".to_string(), Value::String(rf));
                    }
                }
            }
        }
        return exec_generate_music(paths, cfg, base_url, api_key, delegated).await;
    }
    let output_path_arg = args.get("output_path").and_then(Value::as_str);
    let (payload, ext, model, voice_used) = build_audio_request_payload(paths, &args)?;

    let switch_state = read_switch_state(paths);
    let bypass_proxy = crate::network::resolve_bypass_for_state(paths, &switch_state).await;
    let client = build_api_client(120, bypass_proxy)?;
    let resp = client
        .post(format!("{base_url}/v1/audio/speech"))
        .header("Authorization", format!("Bearer {api_key}"))
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("语音合成请求失败: {e}"))?;

    let status = resp.status();
    if !status.is_success() {
        let err_txt = resp.text().await.unwrap_or_default();
        return Err(format!("语音合成返回 {status}: {err_txt}"));
    }
    let preview = resp
        .headers()
        .get("x-speech-final-text-preview")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let audio_bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("读取音频字节失败: {e}"))?;

    let target = resolve_target_file(paths, cfg, output_path_arg, "tako-audio", ext);
    write_atomic(&target, &audio_bytes, false)?;

    let mut summary = json!({
        "saved_path": target.to_string_lossy(),
        "model": model,
        "format": ext,
        "bytes": audio_bytes.len()
    });
    if let Some(v) = voice_used {
        summary["voice"] = Value::String(v);
    }
    if let Some(p) = preview {
        summary["final_text_preview"] = Value::String(p);
    }
    serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())
}

fn normalize_music_model(raw: Option<&str>) -> Result<&'static str, String> {
    let trimmed = raw.map(str::trim).unwrap_or("");
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("lyria-3.5") {
        Ok("lyria-3.5")
    } else {
        Err(format!("不支持的音乐模型 `{trimmed}`，目前仅支持 lyria-3.5"))
    }
}

fn normalize_music_mode(raw: Option<&str>, has_ref: bool) -> Result<&'static str, String> {
    let lower = raw.map(str::trim).unwrap_or("").to_ascii_lowercase();
    match lower.as_str() {
        "" => Ok(if has_ref { "cover" } else { "generate" }),
        "generate" | "create" | "vocal" | "instrumental" => {
            Ok(if has_ref { "cover" } else { "generate" })
        }
        "cover" | "remix" => Ok("cover"),
        "extend" => Ok("extend"),
        "replace" | "inpaint" => Ok("replace"),
        "split_stems" | "stems" | "stem_split" => Ok("split_stems"),
        other => Err(format!(
            "不支持的音乐模式 `{other}`，支持：generate、cover、extend、replace、split_stems"
        )),
    }
}

fn normalize_music_format(raw: Option<&str>) -> Result<&'static str, String> {
    let lower = raw.map(str::trim).unwrap_or("").to_ascii_lowercase();
    match lower.as_str() {
        "" | "m4a" => Ok("m4a"),
        "wav" | "wave" => Ok("wav"),
        "both" => Ok("both"),
        other => Err(format!(
            "不支持的音乐输出格式 `{other}`，仅支持 m4a、wav、both"
        )),
    }
}

fn resolve_reference_audio_value(paths: &AppPaths, raw: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("data:")
    {
        return Ok(Value::String(trimmed.to_string()));
    }
    let path = expand_user_path(paths, trimmed);
    let bytes = std::fs::read(&path)
        .map_err(|e| format!("读取参考音频 {} 失败: {e}", path.display()))?;
    if bytes.is_empty() {
        return Err(format!("参考音频文件为空: {}", path.display()));
    }
    if bytes.len() > MAX_REFERENCE_AUDIO_BYTES {
        return Err(format!(
            "参考音频超过 40MB 上限（当前 {} 字节）",
            bytes.len()
        ));
    }
    let mime = detect_audio_mime(&path);
    Ok(json!({
        "b64": STANDARD.encode(&bytes),
        "mime_type": mime,
    }))
}

fn parse_music_regions(args: &Value) -> Result<Vec<Value>, String> {
    let Some(raw) = args.get("regions") else {
        return Ok(Vec::new());
    };
    if raw.is_null() {
        return Ok(Vec::new());
    }
    let arr = raw
        .as_array()
        .ok_or_else(|| "regions 必须为 [{ start_s, end_s }] 对象数组".to_string())?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| format!("regions[{idx}] 必须为包含 start_s 与 end_s 的对象"))?;
        let start = obj
            .get("start_s")
            .or_else(|| obj.get("start"))
            .and_then(Value::as_f64)
            .ok_or_else(|| format!("regions[{idx}].start_s 必须为数字"))?;
        let end = obj
            .get("end_s")
            .or_else(|| obj.get("end"))
            .and_then(Value::as_f64)
            .ok_or_else(|| format!("regions[{idx}].end_s 必须为数字"))?;
        if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start {
            return Err(format!("regions[{idx}] 必须满足 0 <= start_s < end_s"));
        }
        out.push(json!({ "start_s": start, "end_s": end }));
    }
    Ok(out)
}

#[derive(Debug, Clone)]
struct MusicArtifactSpec {
    artifact_key: String,
    mime_type: String,
    stem_type: Option<String>,
}

fn extract_music_artifacts_from_poll(
    body: &Value,
    mode: &str,
    format: &str,
    include_cover: bool,
) -> Vec<MusicArtifactSpec> {
    if let Some(arr) = body.get("files").and_then(Value::as_array) {
        let mut parsed = Vec::new();
        for item in arr {
            if let Some(key) = item
                .get("artifact_key")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let mime = item
                    .get("mime_type")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .unwrap_or_default();
                let stem_type = item
                    .get("stem_type")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                parsed.push(MusicArtifactSpec {
                    artifact_key: key.to_string(),
                    mime_type: mime,
                    stem_type,
                });
            }
        }
        if !parsed.is_empty() {
            return parsed;
        }
    }
    let mut fallback = vec![MusicArtifactSpec {
        artifact_key: "audio".to_string(),
        mime_type: if format == "wav" {
            "audio/wav".to_string()
        } else {
            "audio/mp4".to_string()
        },
        stem_type: None,
    }];
    if format == "both" {
        fallback.push(MusicArtifactSpec {
            artifact_key: "audio_wav".to_string(),
            mime_type: "audio/wav".to_string(),
            stem_type: None,
        });
    }
    if include_cover && mode != "split_stems" {
        fallback.push(MusicArtifactSpec {
            artifact_key: "cover".to_string(),
            mime_type: "image/jpeg".to_string(),
            stem_type: None,
        });
    }
    fallback
}

fn sibling_file_path(base_file: &Path, suffix: &str, ext: &str) -> PathBuf {
    let parent = base_file.parent().unwrap_or_else(|| Path::new("."));
    let stem = base_file
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("tako-music");
    parent.join(format!("{stem}{suffix}.{ext}"))
}

async fn exec_generate_music(
    paths: &AppPaths,
    cfg: &McpToolsConfig,
    base_url: &str,
    api_key: &str,
    args: Value,
) -> Result<String, String> {
    let model = normalize_music_model(args.get("model").and_then(Value::as_str))?;
    let format = normalize_music_format(args.get("format").and_then(Value::as_str))?;
    let wait_secs = args
        .get("wait_timeout_secs")
        .and_then(Value::as_u64)
        .unwrap_or(240)
        .clamp(5, 600);
    let output_path_arg = args.get("output_path").and_then(Value::as_str);
    let save_wav_arg = args.get("save_wav_path").and_then(Value::as_str);
    let save_cover_arg = args.get("save_cover_path").and_then(Value::as_str);
    let output_dir_arg = args
        .get("output_dir")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let switch_state = read_switch_state(paths);
    let bypass_proxy = crate::network::resolve_bypass_for_state(paths, &switch_state).await;
    let api_client = build_api_client(120, bypass_proxy)?;

    let mut include_cover = args
        .get("include_cover")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let mut mode = args
        .get("mode")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();

    let task_id = if let Some(existing) = args
        .get("resume_task_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        existing.to_string()
    } else {
        let raw_ref = args
            .get("reference_audio_path")
            .or_else(|| args.get("reference_audio"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let source_clip_id = args
            .get("source_clip_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let has_ref = raw_ref.is_some() || source_clip_id.is_some();

        let norm_mode = normalize_music_mode(args.get("mode").and_then(Value::as_str), has_ref)?;
        mode = norm_mode.to_string();
        if args.get("include_cover").and_then(Value::as_bool).is_none() {
            include_cover = norm_mode != "split_stems";
        }

        let prompt = args
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let lyrics = args
            .get("lyrics")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let title = args
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let instrumental = args
            .get("instrumental")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        if instrumental && lyrics.is_some() {
            return Err("instrumental=true 不能与 lyrics 同时传入".to_string());
        }
        if norm_mode == "generate" && prompt.is_none() && lyrics.is_none() {
            return Err("音乐生成需要传入 prompt 或 lyrics（或传 resume_task_id 恢复已有任务）".to_string());
        }
        if norm_mode != "generate" && !has_ref {
            return Err(format!("{norm_mode} 模式必须传入 reference_audio_path 或 source_clip_id"));
        }

        let mut payload = json!({
            "model": model,
            "mode": norm_mode,
            "instrumental": instrumental,
            "format": format,
            "include_cover": include_cover,
        });
        if let Some(p) = prompt {
            payload["prompt"] = Value::String(p.to_string());
        }
        if let Some(l) = lyrics {
            payload["lyrics"] = Value::String(l.to_string());
        }
        if let Some(t) = title {
            payload["title"] = Value::String(t.to_string());
        }
        if let Some(ref_raw) = raw_ref {
            payload["reference_audio"] = resolve_reference_audio_value(paths, ref_raw)?;
        }
        if let Some(cid) = source_clip_id {
            payload["source_clip_id"] = Value::String(cid.to_string());
        }
        if let Some(v) = args.get("bpm").filter(|v| !v.is_null()) {
            let bpm = v
                .as_i64()
                .ok_or_else(|| "bpm 必须为 40-240 之间的整数".to_string())?;
            if !(40..=240).contains(&bpm) {
                return Err("bpm 必须为 40-240 之间的整数".to_string());
            }
            payload["bpm"] = json!(bpm);
        }
        if let Some(v) = args.get("length").filter(|v| !v.is_null()) {
            let len = v
                .as_i64()
                .ok_or_else(|| "length 必须为 10-300 之间的整数秒".to_string())?;
            if !(10..=300).contains(&len) {
                return Err("length 必须为 10-300 之间的整数秒".to_string());
            }
            payload["length"] = json!(len);
        }
        if let Some(v) = args.get("seed").filter(|v| !v.is_null()) {
            let seed = v
                .as_i64()
                .ok_or_else(|| "seed 必须为整数".to_string())?;
            payload["seed"] = json!(seed);
        }
        if let Some(v) = args.get("strength").filter(|v| !v.is_null()) {
            let s = v
                .as_f64()
                .ok_or_else(|| "strength 必须为 0.01-1.0 之间的数字".to_string())?;
            if !s.is_finite() || !(0.01..=1.0).contains(&s) {
                return Err("strength 必须为 0.01-1.0 之间的数字".to_string());
            }
            payload["strength"] = json!(s);
        }
        if let Some(v) = args.get("extend_seconds").filter(|v| !v.is_null()) {
            let ext = v
                .as_i64()
                .ok_or_else(|| "extend_seconds 必须为 5-180 之间的整数".to_string())?;
            if !(5..=180).contains(&ext) {
                return Err("extend_seconds 必须为 5-180 之间的整数".to_string());
            }
            payload["extend_seconds"] = json!(ext);
        }
        if let Some(v) = args.get("extend_from_seconds").filter(|v| !v.is_null()) {
            let ext_from = v
                .as_f64()
                .ok_or_else(|| "extend_from_seconds 必须为 >= 0 的数字".to_string())?;
            if !ext_from.is_finite() || ext_from < 0.0 {
                return Err("extend_from_seconds 必须为 >= 0 的数字".to_string());
            }
            payload["extend_from_seconds"] = json!(ext_from);
        }
        let regions = parse_music_regions(&args)?;
        if norm_mode == "replace" && regions.is_empty() {
            return Err("replace 模式必须提供至少一个 { start_s, end_s } 区间到 regions".to_string());
        }
        if !regions.is_empty() {
            payload["regions"] = Value::Array(regions);
        }
        if let Some(auto_rm) = args.get("auto_remove_vocals").and_then(Value::as_bool) {
            payload["auto_remove_vocals"] = Value::Bool(auto_rm);
        }

        let submit_resp = api_client
            .post(format!("{base_url}/v1/flow/music/generations"))
            .header("Authorization", format!("Bearer {api_key}"))
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("提交音乐任务失败（请勿自动重试）: {e}"))?;
        let status = submit_resp.status();
        let body: Value = submit_resp
            .json()
            .await
            .map_err(|e| format!("解析音乐提交响应失败: {e}"))?;
        if !status.is_success() {
            return Err(format!("音乐任务提交失败 ({status}，请勿自动重试): {body}"));
        }
        extract_video_task_id(&body).ok_or_else(|| format!("音乐响应缺少 task_id: {body}"))?
    };

    let deadline = tokio::time::Instant::now() + Duration::from_secs(wait_secs);
    let mut last_status = "queued".to_string();
    let mut last_progress = 0u64;
    let final_poll_body: Value;

    loop {
        if tokio::time::Instant::now() >= deadline {
            return serde_json::to_string_pretty(&json!({
                "status": last_status,
                "progress": last_progress,
                "task_id": task_id,
                "model": model,
                "mode": mode,
                "message": "轮询等待超时，音乐仍在生成中。请勿重复付费提交新任务，稍后传入 resume_task_id 继续下载。"
            }))
            .map_err(|e| e.to_string());
        }

        let poll_resp = api_client
            .get(format!("{base_url}/v1/flow/tasks/{task_id}"))
            .header("Authorization", format!("Bearer {api_key}"))
            .send()
            .await
            .map_err(|e| {
                format!("轮询音乐任务 {task_id} 失败（请传入 resume_task_id 恢复，切勿重新提交）: {e}")
            })?;
        let pstatus = poll_resp.status();
        let pbody: Value = poll_resp
            .json()
            .await
            .map_err(|e| format!("解析音乐任务状态失败 (task_id={task_id}): {e}"))?;
        if !pstatus.is_success() {
            return Err(format!(
                "查询音乐任务 {task_id} 返回 {pstatus}（请勿自动重复提交）: {pbody}"
            ));
        }

        let (st, prog, outcome) = classify_video_poll_state(&pbody);
        last_status = st;
        last_progress = prog;

        match outcome {
            VideoPollOutcome::Completed => {
                final_poll_body = pbody;
                break;
            }
            VideoPollOutcome::Failed(reason) => {
                return Err(format!(
                    "音乐任务 {task_id} 失败（请勿自动重复提交）: {reason}"
                ));
            }
            VideoPollOutcome::Pending => {
                tokio::time::sleep(Duration::from_secs(4)).await;
            }
        }
    }

    let effective_mode = final_poll_body
        .get("mode")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if mode.is_empty() {
                "generate".to_string()
            } else {
                mode
            }
        });
    let artifacts = extract_music_artifacts_from_poll(&final_poll_body, &effective_mode, format, include_cover);
    let is_stem_output =
        effective_mode == "split_stems" || artifacts.iter().any(|a| a.stem_type.is_some());
    let base_dir = match output_dir_arg {
        Some(d) => expand_user_path(paths, d),
        None => resolve_output_dir(paths, &cfg.output_dir),
    };
    let slug = timestamp_slug();

    let mut primary_audio_path: Option<PathBuf> = None;
    let mut saved_wav_path: Option<PathBuf> = None;
    let mut saved_cover_path: Option<PathBuf> = None;
    let mut saved_files = Vec::new();

    for spec in &artifacts {
        let dl_resp = api_client
            .get(format!(
                "{base_url}/v1/tasks/{task_id}/artifacts/{}/content",
                spec.artifact_key
            ))
            .header("Authorization", format!("Bearer {api_key}"))
            .send()
            .await
            .map_err(|e| {
                format!(
                    "下载音乐产物 {} 失败（task_id={task_id}，请传 resume_task_id 恢复下载，切勿重新生成）: {e}",
                    spec.artifact_key
                )
            })?;
        if !dl_resp.status().is_success() {
            let code = dl_resp.status();
            let err_txt = dl_resp.text().await.unwrap_or_default();
            return Err(format!(
                "下载音乐产物 {} 返回 {code}（task_id={task_id}，请传 resume_task_id 恢复）: {err_txt}",
                spec.artifact_key
            ));
        }
        let bytes = dl_resp
            .bytes()
            .await
            .map_err(|e| format!("读取音乐产物 {} 字节失败 (task_id={task_id}): {e}", spec.artifact_key))?
            .to_vec();
        if bytes.is_empty() {
            return Err(format!(
                "音乐产物 {} 为空（task_id={task_id}）",
                spec.artifact_key
            ));
        }
        if bytes.iter().take(32).find(|&&b| !b.is_ascii_whitespace()) == Some(&b'{') {
            let preview = String::from_utf8_lossy(&bytes[..bytes.len().min(300)]);
            return Err(format!(
                "下载音乐产物 {} 返回 JSON 错误而非二进制（task_id={task_id}）: {preview}",
                spec.artifact_key
            ));
        }

        let is_cover =
            spec.artifact_key.starts_with("cover") || spec.mime_type.starts_with("image/");
        if is_cover {
            let (ext, mime) = detect_image_format_from_bytes(&bytes).ok_or_else(|| {
                format!(
                    "下载的封面图 {} 未通过图片文件头校验（task_id={task_id}）",
                    spec.artifact_key
                )
            })?;
            let target = if let Some(explicit) = save_cover_arg
                .map(str::trim)
                .filter(|s| !s.is_empty() && spec.artifact_key == "cover")
            {
                expand_user_path(paths, explicit)
            } else if let Some(ref primary) = primary_audio_path {
                sibling_file_path(primary, "-cover", ext)
            } else {
                base_dir.join(format!("tako-music-{slug}-{}.{ext}", spec.artifact_key))
            };
            write_atomic(&target, &bytes, false)?;
            if saved_cover_path.is_none() {
                saved_cover_path = Some(target.clone());
            }
            saved_files.push(json!({
                "artifact_key": spec.artifact_key,
                "mime_type": mime,
                "saved_path": target.to_string_lossy(),
                "bytes": bytes.len(),
            }));
            continue;
        }

        let is_wav = is_valid_wav(&bytes);
        let is_m4a = !is_wav && is_valid_m4a(&bytes);
        if !is_wav && !is_m4a {
            return Err(format!(
                "下载的音乐产物 {} 未通过 M4A/WAV 文件头校验（task_id={task_id}，bytes={}，请传 resume_task_id 排查）",
                spec.artifact_key,
                bytes.len()
            ));
        }
        let ext = if is_wav { "wav" } else { "m4a" };
        let mime = if is_wav { "audio/wav" } else { "audio/mp4" };

        let target = if is_stem_output {
            let stem_tag = spec
                .stem_type
                .as_deref()
                .unwrap_or(spec.artifact_key.as_str());
            let stem_dir = if output_dir_arg.is_some() {
                base_dir.clone()
            } else if let Some(out_p) = output_path_arg.map(str::trim).filter(|s| !s.is_empty()) {
                let expanded = expand_user_path(paths, out_p);
                expanded
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| base_dir.clone())
            } else {
                base_dir.clone()
            };
            stem_dir.join(format!("tako-music-{slug}-{stem_tag}.{ext}"))
        } else if spec.artifact_key == "audio_wav" {
            if let Some(explicit) = save_wav_arg.map(str::trim).filter(|s| !s.is_empty()) {
                expand_user_path(paths, explicit)
            } else if let Some(ref primary) = primary_audio_path {
                sibling_file_path(primary, "", "wav")
            } else {
                base_dir.join(format!("tako-music-{slug}.wav"))
            }
        } else if spec.artifact_key == "audio" {
            if let Some(out_p) = output_path_arg.map(str::trim).filter(|s| !s.is_empty()) {
                expand_user_path(paths, out_p)
            } else {
                base_dir.join(format!("tako-music-{slug}.{ext}"))
            }
        } else {
            base_dir.join(format!("tako-music-{slug}-{}.{ext}", spec.artifact_key))
        };

        write_atomic(&target, &bytes, false)?;
        if primary_audio_path.is_none() {
            primary_audio_path = Some(target.clone());
        }
        if spec.artifact_key == "audio_wav" || (is_wav && saved_wav_path.is_none()) {
            saved_wav_path = Some(target.clone());
        }
        let mut entry = json!({
            "artifact_key": spec.artifact_key,
            "mime_type": mime,
            "saved_path": target.to_string_lossy(),
            "bytes": bytes.len(),
        });
        if let Some(ref st) = spec.stem_type {
            entry["stem_type"] = Value::String(st.clone());
        }
        saved_files.push(entry);
    }

    let mut summary = json!({
        "status": "completed",
        "task_id": task_id,
        "model": model,
        "mode": effective_mode,
        "saved_files": saved_files,
    });
    for field in ["clip_id", "source_clip_id", "title", "lyrics"] {
        if let Some(v) = final_poll_body
            .get(field)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            summary[field] = Value::String(v.to_string());
        }
    }
    if let Some(dur) = final_poll_body
        .get("duration_sec")
        .and_then(Value::as_f64)
        .filter(|d| *d > 0.0)
    {
        summary["duration_sec"] = json!(dur);
    }
    if let Some(inst) = final_poll_body.get("instrumental").and_then(Value::as_bool) {
        summary["instrumental"] = Value::Bool(inst);
    }
    if let Some(p) = primary_audio_path {
        summary["saved_path"] = Value::String(p.to_string_lossy().to_string());
    }
    if let Some(p) = saved_wav_path {
        summary["saved_wav_path"] = Value::String(p.to_string_lossy().to_string());
    }
    if let Some(p) = saved_cover_path {
        summary["saved_cover_path"] = Value::String(p.to_string_lossy().to_string());
    }
    serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())
}

async fn exec_web_search(
    base_url: &str,
    api_key: &str,
    bypass_system_proxy: bool,
    args: Value,
) -> Result<String, String> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "缺少必需参数 query".to_string())?;
    let count = args.get("count").and_then(Value::as_u64).unwrap_or(5).clamp(1, 20);
    let mut payload = json!({
        "query": query,
        "count": count
    });
    if let Some(provider) = args
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        payload["provider"] = Value::String(provider.to_string());
    }

    let client = build_api_client(60, bypass_system_proxy)?;
    let resp = client
        .post(format!("{base_url}/v1/search"))
        .header("Authorization", format!("Bearer {api_key}"))
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("联网搜索请求失败: {e}"))?;

    let status = resp.status();
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("解析搜索结果失败: {e}"))?;
    if !status.is_success() {
        return Err(format!("搜索接口返回 {status}: {body}"));
    }

    serde_json::to_string_pretty(&body).map_err(|e| e.to_string())
}

const MAX_CONSULT_IMAGES: usize = 8;
const MAX_CONSULT_IMAGE_BYTES: u64 = 10 * 1024 * 1024;
/// Used when `images` is present and the requested model cannot take vision input.
const CONSULT_VISION_FALLBACK_MODEL: &str = "gemini-4-neon";

/// Frontier chat models that reject image parts. Everything else on the consult
/// list (gpt / claude / gemini / grok) accepts OpenAI-style `image_url` content.
fn consult_model_rejects_vision(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    lower.starts_with("deepseek-")
        || lower.starts_with("mimo-")
        || lower.starts_with("swe-")
        || lower.starts_with("glm-")
        || lower.starts_with("hy3")
        || lower.starts_with("hy4")
        || lower.starts_with("kimi-")
        || lower.starts_with("minimax-")
        || lower.starts_with("amazon-")
}

fn sniff_consult_image_mime(bytes: &[u8]) -> Option<&'static str> {
    detect_image_format_from_bytes(bytes).map(|(_, mime)| mime).or_else(|| {
        if bytes.len() >= 6 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
            Some("image/gif")
        } else {
            None
        }
    })
}

fn consult_image_extension_ok(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif")
    )
}

/// Resolve one `images[]` entry into an OpenAI `image_url.url` value.
/// Local paths are read and encoded here so the caller never pastes base64.
fn resolve_consult_image(paths: &AppPaths, raw: &str) -> Result<String, String> {
    resolve_consult_image_in(paths, None, raw)
}

fn resolve_consult_image_in(
    paths: &AppPaths,
    cwd: Option<&Path>,
    raw: &str,
) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("images 项为空：请传本地图片路径、https:// 图片 URL，或 data:image/...;base64,...".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return Ok(trimmed.to_string());
    }
    if lower.starts_with("http://") {
        return Err("images 只接受 https:// 图片 URL，不接受明文 http://".to_string());
    }
    if trimmed.len() >= 5 && trimmed.as_bytes()[..5].eq_ignore_ascii_case(b"data:") {
        let Some((meta, payload)) = trimmed.split_once(',') else {
            return Err("images 里的 data URL 缺少逗号分隔：需要 data:image/<mime>;base64,<数据>".to_string());
        };
        let meta_body = &meta[5..];
        let meta_lower = meta_body.to_ascii_lowercase();
        let mut meta_parts = meta_lower.split(';');
        let mime = meta_parts.next().unwrap_or("").trim();
        let has_base64 = meta_parts.any(|p| p.trim() == "base64");
        if !mime.starts_with("image/") || !has_base64 {
            return Err(
                "images 里的 data URL 必须是 data:image/<png|jpeg|webp|gif>;base64,...".to_string(),
            );
        }
        if !matches!(
            mime,
            "image/png" | "image/jpeg" | "image/jpg" | "image/webp" | "image/gif"
        ) {
            return Err(format!(
                "images 不支持 data URL 类型 {mime}，仅允许 png/jpeg/webp/gif"
            ));
        }
        let decoded = STANDARD
            .decode(payload.trim())
            .map_err(|_| "images 里的 data URL base64 无法解码".to_string())?;
        if decoded.is_empty() {
            return Err("images 里的 data URL 解码后为空".to_string());
        }
        if decoded.len() as u64 > MAX_CONSULT_IMAGE_BYTES {
            return Err(format!(
                "images 里的 data URL 解码后 {} 字节，超过单张 10MB 上限",
                decoded.len()
            ));
        }
        let sniffed = sniff_consult_image_mime(&decoded).ok_or_else(|| {
            "images 里的 data URL 解码后不是 png/jpeg/webp/gif 图片".to_string()
        })?;
        return Ok(format!("data:{sniffed};base64,{}", STANDARD.encode(&decoded)));
    }

    let mut path = expand_user_path(paths, trimmed);
    if let Some(dir) = cwd {
        if path.is_relative() {
            path = dir.join(path);
        }
    }
    if !path.is_file() {
        return Err(format!(
            "images 本地文件不存在或不是普通文件: {}",
            path.display()
        ));
    }
    if !consult_image_extension_ok(&path) {
        return Err(format!(
            "images 只允许 png/jpeg/jpg/webp/gif，当前文件扩展名不符: {}",
            path.display()
        ));
    }
    let meta = std::fs::metadata(&path).map_err(|e| format!("读取 images 文件失败: {e}"))?;
    if meta.len() == 0 {
        return Err(format!("images 文件为空: {}", path.display()));
    }
    if meta.len() > MAX_CONSULT_IMAGE_BYTES {
        return Err(format!(
            "images 文件 {} 字节，超过单张 10MB 上限: {}",
            meta.len(),
            path.display()
        ));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("读取 images 文件失败: {e}"))?;
    let mime = sniff_consult_image_mime(&bytes).ok_or_else(|| {
        format!(
            "images 文件内容不是 png/jpeg/webp/gif（魔数不匹配）: {}",
            path.display()
        )
    })?;
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(&bytes)))
}

fn parse_consult_image_entry(paths: &AppPaths, item: &Value) -> Result<(String, Option<String>), String> {
    match item {
        Value::String(s) => Ok((resolve_consult_image(paths, s)?, None)),
        Value::Object(map) => {
            let detail = map
                .get("detail")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_lowercase());
            if let Some(ref d) = detail {
                if !matches!(d.as_str(), "auto" | "low" | "high") {
                    return Err(format!(
                        "images.detail 只支持 auto/low/high，收到 `{d}`"
                    ));
                }
            }
            let source = ["path", "data_url", "url"]
                .into_iter()
                .find_map(|key| {
                    map.get(key)
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .ok_or_else(|| {
                    "images 对象必须包含非空的 path、url 或 data_url".to_string()
                })?;
            Ok((resolve_consult_image(paths, &source)?, detail))
        }
        _ => Err("images 数组的每一项必须是字符串，或 {path|url|data_url, detail?}".to_string()),
    }
}

fn collect_consult_images(
    paths: &AppPaths,
    args: &Value,
) -> Result<Vec<(String, Option<String>)>, String> {
    let Some(raw) = args.get("images") else {
        return Ok(Vec::new());
    };
    if raw.is_null() {
        return Ok(Vec::new());
    }
    let arr = raw
        .as_array()
        .ok_or_else(|| "images 必须是字符串数组，或 {path|url|data_url} 对象数组".to_string())?;
    if arr.len() > MAX_CONSULT_IMAGES {
        return Err(format!(
            "images 最多 {MAX_CONSULT_IMAGES} 张，收到 {}",
            arr.len()
        ));
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(parse_consult_image_entry(paths, item)?);
    }
    Ok(out)
}

/// Rewrite `images` so a remote MCP that cannot see this disk still receives
/// the pictures: local paths become `data:image/...;base64,...`, URLs pass through.
pub fn prepare_consult_images_for_cloud(paths: &AppPaths, images: &Value) -> Result<Value, String> {
    if images.is_null() {
        return Ok(Value::Null);
    }
    let resolved = collect_consult_images(paths, &json!({"images": images}))?;
    let mut out = Vec::with_capacity(resolved.len());
    for (url, detail) in resolved {
        match detail {
            Some(d) => out.push(json!({"url": url, "detail": d})),
            None => out.push(Value::String(url)),
        }
    }
    Ok(Value::Array(out))
}

fn build_consult_user_content(text: &str, images: &[(String, Option<String>)]) -> Value {
    if images.is_empty() {
        return Value::String(text.to_string());
    }
    let mut parts = vec![json!({"type": "text", "text": text})];
    for (url, detail) in images {
        let mut image_url = json!({"url": url});
        if let Some(d) = detail {
            image_url["detail"] = Value::String(d.clone());
        }
        parts.push(json!({"type": "image_url", "image_url": image_url}));
    }
    Value::Array(parts)
}

async fn exec_consult(
    paths: &AppPaths,
    cfg: &McpToolsConfig,
    base_url: &str,
    api_key: &str,
    bypass_system_proxy: bool,
    args: Value,
) -> Result<String, String> {
    let question = args
        .get("question")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "缺少必需参数 question".to_string())?;
    let requested_model = args
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&cfg.consult_model)
        .to_string();
    let sys_prompt = args
        .get("system_prompt")
        .and_then(Value::as_str)
        .unwrap_or("You are a rigorous technical & strategic second-opinion advisor. Give concise, candid analysis pointing out blind spots, edge cases, and better alternatives. When images are attached, describe only what is actually visible and quote on-screen text verbatim.");

    let images = collect_consult_images(paths, &args)?;
    let (model, vision_note) = if images.is_empty() || !consult_model_rejects_vision(&requested_model) {
        (requested_model, None)
    } else {
        (
            CONSULT_VISION_FALLBACK_MODEL.to_string(),
            Some(format!(
                "注意：`{requested_model}` 不支持读图，已改用视觉模型 `{CONSULT_VISION_FALLBACK_MODEL}`。若要指定其他视觉模型，请显式传入 model。"
            )),
        )
    };

    let user_text = match args.get("context").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
        Some(ctx) => format!("{question}\n\n<context>\n{ctx}\n</context>"),
        None => question.to_string(),
    };
    let user_content = build_consult_user_content(&user_text, &images);

    let client = build_api_client(180, bypass_system_proxy)?;
    let resp = client
        .post(format!("{base_url}/v1/chat/completions"))
        .header("Authorization", format!("Bearer {api_key}"))
        .json(&json!({
            "model": model,
            "messages": [
                { "role": "system", "content": sys_prompt },
                { "role": "user", "content": user_content }
            ]
        }))
        .send()
        .await
        .map_err(|e| format!("多模型参谋请求失败: {e}"))?;

    let status = resp.status();
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("解析参谋响应失败: {e}"))?;
    if !status.is_success() {
        return Err(format!("参谋接口返回 {status}: {body}"));
    }

    let reply = body
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("参谋响应缺少 choices[0].message.content: {body}"))?;
    match vision_note {
        Some(note) => Ok(format!("[{model}]\n{reply}\n\n{note}")),
        None => Ok(format!("[{model}]\n{reply}")),
    }
}

async fn exec_account_status(paths: &AppPaths) -> Result<String, String> {
    let status = crate::auth::fetch_account_status(paths).await;
    let payload = json!({
        "logged_in": status.logged_in,
        "user": status.user_name,
        "plan": status.plan_name,
        "wallet_remain_usd": status.wallet_remain_usd,
        "wallet_used_usd": status.wallet_used_usd,
        "wallet_remain_display": status.wallet_remain_usd.map(crate::auth::format_usd),
        "wallet_used_display": status.wallet_used_usd.map(crate::auth::format_usd),
        "quota": status.quota,
        "base_url": status.base_url,
        "error": status.error,
    });
    serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveDemoRequest {
    pub tool: String, // "image" | "video" | "audio" | "search" | "consult"
    pub prompt: String,
    pub model: Option<String>,
    pub voice: Option<String>,
    pub instructions: Option<String>,
    pub aspect_ratio: Option<String>,
    pub provider: Option<String>,
    pub resume_task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LiveDemoCitation {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub domain: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveDemoResult {
    pub tool: String,
    pub status: String, // "completed" | "pending"
    pub model: String,
    pub elapsed_ms: u64,
    pub saved_path: Option<String>,
    pub preview_data_url: Option<String>,
    pub text_output: Option<String>,
    pub task_id: Option<String>,
    pub citations: Vec<LiveDemoCitation>,
}

fn read_base64_preview(saved_path: Option<&str>, mime: &str) -> Option<String> {
    let path_str = saved_path?;
    let path = Path::new(path_str);
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_LIVE_DEMO_PREVIEW_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    Some(format!("data:{mime};base64,{}", STANDARD.encode(&bytes)))
}

fn extract_domain_from_url(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let after_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| trimmed.strip_prefix("//").unwrap_or(trimmed));
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    let host = if let Some(rest) = host_port.strip_prefix('[') {
        rest.split(']').next().unwrap_or(rest)
    } else {
        host_port.split(':').next().unwrap_or(host_port)
    };
    host.trim().to_ascii_lowercase()
}

fn parse_live_demo_search_result(
    body: &Value,
    provider: Option<String>,
    elapsed_ms: u64,
) -> LiveDemoResult {
    let text_output = ["/answer", "/summary", "/content", "/data/answer"]
        .into_iter()
        .find_map(|ptr| {
            body.pointer(ptr)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        });

    let items = ["/results", "/data/results", "/data", "/organic"]
        .into_iter()
        .find_map(|ptr| body.pointer(ptr).and_then(Value::as_array));

    let mut citations = Vec::new();
    if let Some(arr) = items {
        for item in arr {
            let url = item
                .get("url")
                .or_else(|| item.get("link"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if url.is_empty() {
                continue;
            }
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let snippet = ["snippet", "content", "description"]
                .into_iter()
                .find_map(|k| {
                    item.get(k)
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or("")
                .to_string();
            let domain = extract_domain_from_url(url);
            citations.push(LiveDemoCitation {
                title,
                url: url.to_string(),
                snippet,
                domain,
            });
        }
    }

    let model = provider
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "deepseek".to_string());

    LiveDemoResult {
        tool: "search".to_string(),
        status: "completed".to_string(),
        model,
        elapsed_ms,
        saved_path: None,
        preview_data_url: None,
        text_output,
        task_id: None,
        citations,
    }
}

fn strip_consult_model_prefix(raw: String, fallback_model: String) -> (String, String) {
    if let Some(rest) = raw.strip_prefix('[') {
        if let Some((m, body)) = rest.split_once("]\n") {
            let trimmed_model = m.trim();
            if !trimmed_model.is_empty() {
                return (trimmed_model.to_string(), body.to_string());
            }
        }
    }
    (fallback_model, raw)
}

pub async fn execute_live_demo_for_paths(
    paths: &AppPaths,
    input: LiveDemoRequest,
) -> Result<LiveDemoResult, String> {
    let api_key = read_main_api_key(paths).ok_or_else(|| {
        "未登录 Tako 账号，请先在右上角登录或填入 API Key 后再现场试跑".to_string()
    })?;
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    let started = Instant::now();

    match input.tool.trim() {
        "image" => {
            let mut args = json!({ "prompt": input.prompt });
            if let Some(m) = input
                .model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                args["model"] = Value::String(m.to_string());
            }
            if let Some(ar) = input
                .aspect_ratio
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                args["aspect_ratio"] = Value::String(ar.to_string());
            }

            let raw = exec_generate_image(paths, &state.mcp, &base_url, &api_key, args).await?;
            let v: Value =
                serde_json::from_str(&raw).map_err(|e| format!("解析生图结果失败: {e}"))?;
            let saved_path = v
                .get("saved_path")
                .and_then(Value::as_str)
                .map(str::to_string);
            let model = v
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| {
                    input
                        .model
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| DEFAULT_IMAGE_MODEL.to_string())
                });
            let note = v.get("note").and_then(Value::as_str).map(str::to_string);

            let preview_data_url = match saved_path.as_deref() {
                Some(p) => {
                    let path = Path::new(p);
                    match std::fs::metadata(path) {
                        Ok(meta) if meta.is_file() && meta.len() <= MAX_LIVE_DEMO_PREVIEW_BYTES => {
                            encode_image_data_uri(path).ok().map(|(uri, _, _)| uri)
                        }
                        _ => None,
                    }
                }
                None => None,
            };

            Ok(LiveDemoResult {
                tool: "image".to_string(),
                status: "completed".to_string(),
                model,
                elapsed_ms: started.elapsed().as_millis() as u64,
                saved_path,
                preview_data_url,
                text_output: note,
                task_id: None,
                citations: Vec::new(),
            })
        }
        "video" => {
            let is_flow_video = input
                .model
                .as_deref()
                .map(str::trim)
                .is_some_and(|m| m.eq_ignore_ascii_case("omni-1.2-flash"));
            let mut args = json!({
                "prompt": input.prompt,
                "duration": if is_flow_video { 8 } else { 5 },
                "resolution": if is_flow_video { "720p" } else { "480p" },
                "aspect_ratio": input
                    .aspect_ratio
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(if is_flow_video { "16:9" } else { "1:1" }),
                "wait_timeout_secs": if is_flow_video { 180 } else { 90 },
            });
            if let Some(m) = input
                .model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                args["model"] = Value::String(m.to_string());
            }
            if let Some(tid) = input
                .resume_task_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                args["resume_task_id"] = Value::String(tid.to_string());
            }

            let raw = exec_generate_video(paths, &state.mcp, &base_url, &api_key, args).await?;
            let v: Value =
                serde_json::from_str(&raw).map_err(|e| format!("解析视频结果失败: {e}"))?;
            let raw_status = v.get("status").and_then(Value::as_str).unwrap_or("");
            let task_id = v.get("task_id").and_then(Value::as_str).map(str::to_string);
            let model = v
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| {
                    input
                        .model
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "grok-imagine-video-1.5".to_string())
                });

            if raw_status == "completed" {
                let saved_path = v
                    .get("saved_path")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let preview_data_url = read_base64_preview(saved_path.as_deref(), "video/mp4");
                Ok(LiveDemoResult {
                    tool: "video".to_string(),
                    status: "completed".to_string(),
                    model,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    saved_path,
                    preview_data_url,
                    text_output: None,
                    task_id,
                    citations: Vec::new(),
                })
            } else {
                let message = v.get("message").and_then(Value::as_str).map(str::to_string);
                Ok(LiveDemoResult {
                    tool: "video".to_string(),
                    status: "pending".to_string(),
                    model,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    saved_path: None,
                    preview_data_url: None,
                    text_output: message,
                    task_id,
                    citations: Vec::new(),
                })
            }
        }
        "audio" => {
            let mut args = json!({
                "input": input.prompt,
                "voice": input
                    .voice
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("冰糖"),
                "model": input
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("mimo-v2.5-tts"),
                "response_format": "mp3",
            });
            if let Some(inst) = input
                .instructions
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                args["instructions"] = Value::String(inst.to_string());
            }

            let raw = exec_generate_audio(paths, &state.mcp, &base_url, &api_key, args).await?;
            let v: Value =
                serde_json::from_str(&raw).map_err(|e| format!("解析音频结果失败: {e}"))?;
            let saved_path = v
                .get("saved_path")
                .and_then(Value::as_str)
                .map(str::to_string);
            let model = v
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| {
                    input
                        .model
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "mimo-v2.5-tts".to_string())
                });
            let preview_data_url = read_base64_preview(saved_path.as_deref(), "audio/mpeg");
            let text_output = v
                .get("final_text_preview")
                .and_then(Value::as_str)
                .map(str::to_string);

            Ok(LiveDemoResult {
                tool: "audio".to_string(),
                status: "completed".to_string(),
                model,
                elapsed_ms: started.elapsed().as_millis() as u64,
                saved_path,
                preview_data_url,
                text_output,
                task_id: None,
                citations: Vec::new(),
            })
        }
        "search" => {
            let provider = input.provider.clone().filter(|s| !s.trim().is_empty());
            let bypass = crate::network::resolve_bypass_for_state(paths, &state).await;
            let raw = exec_web_search(
                &base_url,
                &api_key,
                bypass,
                json!({
                    "query": input.prompt,
                    "count": 4,
                    "provider": provider,
                }),
            )
            .await?;
            let body: Value =
                serde_json::from_str(&raw).map_err(|e| format!("解析搜索结果失败: {e}"))?;
            Ok(parse_live_demo_search_result(
                &body,
                provider,
                started.elapsed().as_millis() as u64,
            ))
        }
        "consult" => {
            let fallback_model = input
                .model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&state.mcp.consult_model)
                .to_string();
            let bypass = crate::network::resolve_bypass_for_state(paths, &state).await;
            let raw = exec_consult(
                paths,
                &state.mcp,
                &base_url,
                &api_key,
                bypass,
                json!({
                    "question": input.prompt,
                    "model": input.model,
                }),
            )
            .await?;
            let (model, text) = strip_consult_model_prefix(raw, fallback_model);

            Ok(LiveDemoResult {
                tool: "consult".to_string(),
                status: "completed".to_string(),
                model,
                elapsed_ms: started.elapsed().as_millis() as u64,
                saved_path: None,
                preview_data_url: None,
                text_output: Some(text),
                task_id: None,
                citations: Vec::new(),
            })
        }
        _ => Err(format!("不支持的现场试跑工具: {}", input.tool)),
    }
}

async fn exec_deploy_website(paths: &AppPaths, args: Value) -> Result<String, String> {
    let path = args
        .get("path")
        .or_else(|| args.get("folder_path"))
        .or_else(|| args.get("directory"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "缺少必需参数 path（请传入本地网站目录路径、单个 .html 文件路径或 .zip 压缩包路径）"
                .to_string()
        })?
        .to_string();

    let project_name = args
        .get("project_name")
        .or_else(|| args.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let environment = args
        .get("environment")
        .or_else(|| args.get("env"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let area = args
        .get("area")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let res = crate::edgeone::deploy_website(
        paths,
        crate::edgeone::EdgeOneDeployRequest {
            path,
            project_name,
            environment,
            area,
            source: Some("mcp".to_string()),
        },
    )
    .await?;

    let mut lines = vec![
        "网站已成功部署至腾讯云 EdgeOne！".to_string(),
        format!("- 公网访问地址: {}", res.url),
        format!("- 项目名称: {}", res.project_name),
        format!("- 部署环境: {}（加速区域: {}）", res.environment, res.area),
    ];
    if let Some(pid) = res.project_id {
        lines.push(format!("- 项目 ID: {pid}"));
    }
    if let Some(did) = res.deployment_id {
        lines.push(format!("- 部署 ID: {did}"));
    }
    if let Some(console) = res.console_url {
        lines.push(format!("- 腾讯云控制台: {console}"));
    }
    lines.push(format!(
        "提示：后续修改该网站并原地更新同一地址时，请传入 project_name=\"{}\"。",
        res.project_name
    ));
    Ok(lines.join("\n"))
}

async fn exec_website_status(paths: &AppPaths, args: Value) -> Result<String, String> {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| "status".to_string());

    let status = match action.as_str() {
        "switch_workspace" => {
            let target = args
                .get("workspace")
                .or_else(|| args.get("workspace_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "切换工作空间需要传入 workspace（Workspace ID 或名称）".to_string())?;
            crate::edgeone::switch_workspace(paths, target).await?
        }
        "status" | "list_workspaces" => {
            if crate::edgeone::resolve_edgeone_runtime(paths).is_none()
                && (crate::edgeone::has_local_edgeone_credentials(paths)
                    || read_switch_state(paths)
                        .mcp
                        .normalized_edgeone_api_token()
                        .is_some())
            {
                let _ = crate::edgeone::ensure_edgeone_cli(paths, false, &|_| {}).await;
            }
            crate::edgeone::get_status(paths, true).await
        }
        other => {
            return Err(format!(
                "不支持的 action `{other}`，可选值：status、list_workspaces、switch_workspace"
            ));
        }
    };

    if !status.authenticated {
        let mut msg = vec![
            "腾讯云 EdgeOne 当前未登录。".to_string(),
            format!(
                "- 运行环境: Node {} / EdgeOne CLI {}",
                status.node_version.as_deref().unwrap_or("待自动安装"),
                status.cli_version.as_deref().unwrap_or("待自动安装")
            ),
            "- 操作指引: 请打开 Tako Switch → 左侧「MCP 能力」→「网站上线 · Tako Web Page」卡片，点击「一键登录腾讯云 EdgeOne」完成浏览器授权。".to_string(),
        ];
        if let Some(err) = status.error {
            msg.push(format!("- 详情: {err}"));
        }
        return Ok(msg.join("\n"));
    }

    let mut lines = vec![
        "腾讯云 EdgeOne 已就绪。".to_string(),
        format!(
            "- 认证方式: {}",
            if status.auth_mode == "api_token" {
                "API Token"
            } else {
                "腾讯云账号浏览器授权"
            }
        ),
    ];
    if let Some(acc) = status.account_name.as_deref().or(status.account_id.as_deref()) {
        lines.push(format!("- 腾讯云账号: {acc}"));
    }
    if let Some(ws_name) = status.workspace_name.as_deref() {
        let ws_id = status.workspace_id.as_deref().unwrap_or("-");
        let plan = status.plan.as_deref().unwrap_or("-");
        let ws_st = status.workspace_status.as_deref().unwrap_or("-");
        lines.push(format!(
            "- 当前工作空间: {ws_name} ({ws_id}) · 套餐: {plan} · 状态: {ws_st}"
        ));
    }
    if let Some(ver) = status.cli_version.as_deref() {
        lines.push(format!(
            "- 托管组件: EdgeOne CLI v{ver} (Node {})",
            status.node_version.as_deref().unwrap_or("-")
        ));
    }
    if !status.workspaces.is_empty() {
        lines.push("- 可用工作空间列表:".to_string());
        for ws in &status.workspaces {
            let cur = if ws.current { " [当前]" } else { "" };
            let avail = if ws.available { "可用" } else { "不可用" };
            lines.push(format!(
                "  * {} ({}) — {} / {}{}",
                ws.name, ws.id, ws.plan, avail, cur
            ));
        }
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::save_switch_state;
    use tempfile::TempDir;

    fn tiny_png() -> Vec<u8> {
        vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x54, 0x41, 0x4B, 0x4F,
        ]
    }

    fn tiny_jpeg() -> Vec<u8> {
        vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F']
    }

    fn tiny_webp() -> Vec<u8> {
        vec![b'R', b'I', b'F', b'F', 0x04, 0x00, 0x00, 0x00, b'W', b'E', b'B', b'P']
    }

    #[test]
    fn consult_images_encode_local_files_urls_and_reject_bad_input() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let png_path = tmp.path().join("shot.png");
        let jpg_path = tmp.path().join("shot.jpeg");
        let fake_path = tmp.path().join("notes.png");
        let txt_path = tmp.path().join("notes.txt");
        std::fs::write(&png_path, tiny_png()).unwrap();
        std::fs::write(&jpg_path, tiny_jpeg()).unwrap();
        std::fs::write(&fake_path, b"this is not a picture").unwrap();
        std::fs::write(&txt_path, b"plain text").unwrap();

        let png_url = resolve_consult_image(&paths, png_path.to_str().unwrap()).unwrap();
        assert!(png_url.starts_with("data:image/png;base64,"));
        let jpg_url = resolve_consult_image(&paths, jpg_path.to_str().unwrap()).unwrap();
        assert!(jpg_url.starts_with("data:image/jpeg;base64,"));

        // B3: Relative paths starting with `data` / `Data` must resolve as local files,
        // never be misclassified as malformed data URLs.
        let rel_lower_dir = TempDir::new().unwrap();
        let rel_lower_file = rel_lower_dir.path().join("data").join("shot.png");
        std::fs::create_dir_all(rel_lower_file.parent().unwrap()).unwrap();
        std::fs::write(&rel_lower_file, tiny_png()).unwrap();
        let rel_lower_url =
            resolve_consult_image_in(&paths, Some(rel_lower_dir.path()), "data/shot.png").unwrap();
        assert!(rel_lower_url.starts_with("data:image/png;base64,"));

        let rel_mixed_dir = TempDir::new().unwrap();
        let rel_mixed_file = rel_mixed_dir.path().join("Data").join("ui.webp");
        std::fs::create_dir_all(rel_mixed_file.parent().unwrap()).unwrap();
        std::fs::write(&rel_mixed_file, tiny_webp()).unwrap();
        let rel_mixed_url =
            resolve_consult_image_in(&paths, Some(rel_mixed_dir.path()), "Data/ui.webp").unwrap();
        assert!(rel_mixed_url.starts_with("data:image/webp;base64,"));

        assert!(resolve_consult_image(&paths, "data/nonexistent_shot.png")
            .unwrap_err()
            .contains("不存在"));
        assert!(resolve_consult_image(&paths, "Data/nonexistent_ui.webp")
            .unwrap_err()
            .contains("不存在"));

        let https = "https://cdn.example.com/ui.png";
        assert_eq!(resolve_consult_image(&paths, https).unwrap(), https);
        assert!(resolve_consult_image(&paths, "http://cdn.example.com/ui.png")
            .unwrap_err()
            .contains("https://"));

        // B3: Single ASCII case-insensitive `data:` prefix stripping (`data:`, `Data:`, `DATA:`)
        // while rejecting repeated prefixes like `data:data:` or `DATA:data:`.
        let png_b64 = STANDARD.encode(tiny_png());
        let webp_b64 = STANDARD.encode(tiny_webp());
        let data_url = format!("data:image/png;base64,{png_b64}");
        assert_eq!(resolve_consult_image(&paths, &data_url).unwrap(), data_url);
        assert_eq!(
            resolve_consult_image(&paths, &format!("Data:image/png;base64,{png_b64}")).unwrap(),
            data_url
        );
        assert_eq!(
            resolve_consult_image(&paths, &format!("DATA:IMAGE/PNG;BASE64,{png_b64}")).unwrap(),
            data_url
        );
        assert_eq!(
            resolve_consult_image(&paths, &format!("dAtA:Image/Webp;Base64,{webp_b64}")).unwrap(),
            format!("data:image/webp;base64,{webp_b64}")
        );
        assert!(
            resolve_consult_image(&paths, &format!("data:data:image/png;base64,{png_b64}"))
                .unwrap_err()
                .contains("data:image")
        );
        assert!(
            resolve_consult_image(&paths, &format!("DATA:data:image/png;base64,{png_b64}"))
                .unwrap_err()
                .contains("data:image")
        );
        assert!(
            resolve_consult_image(&paths, &format!("Data:Data:image/png;base64,{png_b64}"))
                .unwrap_err()
                .contains("data:image")
        );
        assert!(resolve_consult_image(&paths, "data:text/plain;base64,YQ==")
            .unwrap_err()
            .contains("data:image"));
        assert!(resolve_consult_image(&paths, "data:image/png;base64,@@@@")
            .unwrap_err()
            .contains("base64"));

        assert!(resolve_consult_image(&paths, fake_path.to_str().unwrap())
            .unwrap_err()
            .contains("魔数"));
        assert!(resolve_consult_image(&paths, txt_path.to_str().unwrap())
            .unwrap_err()
            .contains("扩展名"));
        assert!(resolve_consult_image(&paths, tmp.path().join("missing.png").to_str().unwrap())
            .unwrap_err()
            .contains("不存在"));

        let huge = tmp.path().join("huge.png");
        let mut big = tiny_png();
        big.resize(10 * 1024 * 1024 + 8, 0);
        std::fs::write(&huge, &big).unwrap();
        assert!(resolve_consult_image(&paths, huge.to_str().unwrap())
            .unwrap_err()
            .contains("10MB"));

        let too_many = json!({"images": ["a", "b", "c", "d", "e", "f", "g", "h", "i"]});
        assert!(collect_consult_images(&paths, &too_many)
            .unwrap_err()
            .contains("最多"));
        assert!(collect_consult_images(&paths, &json!({"images": "shot.png"}))
            .unwrap_err()
            .contains("数组"));

        let mixed = json!({
            "images": [
                png_path.to_str().unwrap(),
                {"path": jpg_path.to_str().unwrap(), "detail": "high"},
                https
            ]
        });
        let resolved = collect_consult_images(&paths, &mixed).unwrap();
        assert_eq!(resolved.len(), 3);
        assert_eq!(resolved[1].1.as_deref(), Some("high"));
        assert_eq!(resolved[2].0, https);

        let content = build_consult_user_content("看这张图", &resolved);
        let parts = content.as_array().unwrap();
        assert_eq!(parts[0]["type"], "text");
        assert_eq!(parts[1]["type"], "image_url");
        assert!(parts[1]["image_url"]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));
        assert_eq!(parts[2]["image_url"]["detail"], "high");
        assert_eq!(parts[3]["image_url"]["url"], https);
        assert!(build_consult_user_content("纯文本", &[]).is_string());

        let cloud = prepare_consult_images_for_cloud(&paths, mixed.get("images").unwrap()).unwrap();
        assert!(cloud[0].as_str().unwrap().starts_with("data:image/png;base64,"));
        assert_eq!(cloud[1]["detail"], "high");
        assert_eq!(cloud[2], https);

        assert!(consult_model_rejects_vision("deepseek-v4-pro"));
        assert!(consult_model_rejects_vision("swe-2-1"));
        assert!(!consult_model_rejects_vision("gpt-6.2-sol"));
        assert!(!consult_model_rejects_vision("gemini-4-neon"));

        let cat_without_images = crate::mcp_bridge::CloudMcpCatalog {
            schema_version: 1,
            protocol_version: "2024-11-05".to_string(),
            etag: "v1".to_string(),
            instructions: String::new(),
            tools: vec![json!({
                "name": "tako_consult",
                "description": "Cloud consult without images.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "question": { "type": "string" }
                    },
                    "required": ["question"]
                }
            })],
        };
        let cat_with_images = crate::mcp_bridge::CloudMcpCatalog {
            schema_version: 1,
            protocol_version: "2024-11-05".to_string(),
            etag: "v2".to_string(),
            instructions: String::new(),
            tools: vec![json!({
                "name": "tako_consult",
                "description": "Cloud consult with native images.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "question": { "type": "string" },
                        "images": { "type": "array", "maxItems": 4 }
                    },
                    "required": ["question"]
                }
            })],
        };

        assert!(consult_images_need_local_execution(
            "tako_consult",
            &json!({"images": ["/tmp/shot.png"]}),
            &cat_without_images
        ));
        assert!(!consult_images_need_local_execution(
            "tako_consult",
            &json!({"images": ["/tmp/shot.png"]}),
            &cat_with_images
        ));
        assert!(!consult_images_need_local_execution(
            "tako_consult",
            &json!({"question": "text only"}),
            &cat_without_images
        ));
        assert!(!consult_images_need_local_execution(
            "tako_consult",
            &json!({"images": []}),
            &cat_without_images
        ));
        assert!(!consult_images_need_local_execution(
            "tako_web_search",
            &json!({"images": ["/tmp/shot.png"]}),
            &cat_without_images
        ));

        // B1 unit check: inject local `images` schema & visual note only when cloud lacks it.
        let mut missing_tools = cat_without_images.tools.clone();
        augment_cloud_consult_tool_schema(&mut missing_tools);
        assert_eq!(
            missing_tools[0]["inputSchema"]["properties"]["images"]["maxItems"],
            json!(8)
        );
        assert!(missing_tools[0]["description"]
            .as_str()
            .unwrap()
            .contains("pass images:"));

        let mut existing_tools = cat_with_images.tools.clone();
        augment_cloud_consult_tool_schema(&mut existing_tools);
        assert_eq!(
            existing_tools[0]["inputSchema"]["properties"]["images"]["maxItems"],
            json!(4)
        );
        assert_eq!(
            existing_tools[0]["description"],
            json!("Cloud consult with native images.")
        );
    }

    #[tokio::test]
    async fn consult_posts_text_and_multimodal_payloads() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut seen = Vec::new();
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut raw = Vec::new();
                let mut chunk = [0u8; 8192];
                loop {
                    let n = sock.read(&mut chunk).await.unwrap();
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&raw[..pos]);
                        let len = head
                            .lines()
                            .find_map(|line| {
                                line.split_once(':').and_then(|(k, v)| {
                                    k.trim()
                                        .eq_ignore_ascii_case("content-length")
                                        .then(|| v.trim().parse::<usize>().ok())
                                        .flatten()
                                })
                            })
                            .unwrap_or(0);
                        if raw.len() >= pos + 4 + len {
                            seen.push(raw[pos + 4..pos + 4 + len].to_vec());
                            break;
                        }
                    }
                }
                let body = br#"{"choices":[{"message":{"content":"seen the pixels"}}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
                sock.write_all(body).await.unwrap();
            }
            seen
        });

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let png_path = tmp.path().join("board.png");
        std::fs::write(&png_path, tiny_png()).unwrap();
        let cfg = McpToolsConfig::default();
        let base = format!("http://{addr}");

        let text_reply = exec_consult(
            &paths,
            &cfg,
            &base,
            "cr_test",
            true,
            json!({"question": "只看文字", "context": "日志片段"}),
        )
        .await
        .unwrap();
        assert!(text_reply.starts_with("[gpt-6.2-sol]\n"));
        assert!(text_reply.contains("seen the pixels"));

        let vision_reply = exec_consult(
            &paths,
            &cfg,
            &base,
            "cr_test",
            true,
            json!({
                "question": "图里写了什么？",
                "model": "deepseek-v4-pro",
                "images": [png_path.to_str().unwrap(), "https://cdn.example.com/a.png"]
            }),
        )
        .await
        .unwrap();
        assert!(vision_reply.starts_with("[gemini-4-neon]\n"));
        assert!(vision_reply.contains("deepseek-v4-pro"));
        assert!(vision_reply.contains("不支持读图"));

        let bodies = server.await.unwrap();
        let first: Value = serde_json::from_slice(&bodies[0]).unwrap();
        assert_eq!(first["model"], "gpt-6.2-sol");
        assert!(first["messages"][1]["content"]
            .as_str()
            .unwrap()
            .contains("<context>"));
        let second: Value = serde_json::from_slice(&bodies[1]).unwrap();
        assert_eq!(second["model"], "gemini-4-neon");
        let parts = second["messages"][1]["content"].as_array().unwrap();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0]["type"], "text");
        assert!(parts[1]["image_url"]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));
        assert_eq!(parts[2]["image_url"]["url"], "https://cdn.example.com/a.png");
    }

    #[tokio::test]
    async fn mcp_tools_list_reflects_toggles_and_tako_skill_schemas() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let init_resp = handle_jsonrpc_message(
            &paths,
            json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}),
        )
        .await
        .unwrap();
        let instr = init_resp["result"]["instructions"].as_str().unwrap_or("");
        assert!(instr.contains("tako_generate_image"));
        assert!(instr.contains("gpt-image-2.6-sunburst"));
        assert!(instr.contains("`models`"));
        assert!(instr.contains("resume_task_id"));
        assert!(instr.contains("tako_account_status"));

        let resp_all = handle_jsonrpc_message(
            &paths,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        )
        .await
        .unwrap();
        let tools = resp_all["result"]["tools"].as_array().unwrap();
        let names_all: Vec<&str> = tools
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names_all.len(), 7);

        let img_tool = tools.iter().find(|t| t["name"] == "tako_generate_image").unwrap();
        assert!(img_tool["description"].as_str().unwrap().contains("gpt-image-2.6-sunburst"));
        assert!(img_tool["description"].as_str().unwrap().contains("nano-banana-2.1"));
        assert!(img_tool["inputSchema"]["properties"].get("input_image_paths").is_some());
        assert!(img_tool["inputSchema"]["properties"].get("models").is_some());
        assert_eq!(
            img_tool["inputSchema"]["properties"]["models"]["maxItems"],
            json!(4)
        );
        assert!(img_tool["inputSchema"]["properties"].get("size").is_some());
        assert!(img_tool["inputSchema"]["properties"].get("upscale").is_some());
        assert!(img_tool["inputSchema"]["properties"].get("thinking").is_some());

        let vid_tool = tools.iter().find(|t| t["name"] == "tako_generate_video").unwrap();
        assert!(vid_tool["inputSchema"]["properties"]["resolution"]["description"]
            .as_str()
            .unwrap()
            .contains("480p"));
        assert!(vid_tool["inputSchema"]["properties"]["model"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str() == Some("omni-1.2-flash")));
        assert!(vid_tool["inputSchema"]["properties"].get("last_frame_path").is_some());
        assert!(vid_tool["inputSchema"]["properties"].get("reference_image_paths").is_some());

        let audio_tool = tools.iter().find(|t| t["name"] == "tako_generate_audio").unwrap();
        let audio_formats: Vec<&str> = audio_tool["inputSchema"]["properties"]["response_format"]
            ["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(audio_formats, vec!["wav", "mp3", "pcm"]);
        assert!(audio_tool["inputSchema"]["properties"].get("speed").is_none());
        assert!(audio_tool["inputSchema"]["properties"].get("instructions").is_some());
        assert!(audio_tool["inputSchema"]["properties"].get("voice_sample_path").is_some());

        let music_tool = tools.iter().find(|t| t["name"] == "tako_generate_music").unwrap();
        let music_modes: Vec<&str> = music_tool["inputSchema"]["properties"]["mode"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(
            music_modes,
            vec!["generate", "cover", "extend", "replace", "split_stems"]
        );
        assert!(music_tool["inputSchema"]["properties"].get("reference_audio_path").is_some());
        assert!(music_tool["inputSchema"]["properties"].get("source_clip_id").is_some());
        assert!(music_tool["inputSchema"]["properties"].get("regions").is_some());
        assert!(music_tool["inputSchema"]["properties"].get("resume_task_id").is_some());

        let search_tool = tools.iter().find(|t| t["name"] == "tako_web_search").unwrap();
        let providers: Vec<&str> = search_tool["inputSchema"]["properties"]["provider"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(providers, vec!["deepseek", "groq", "grok", "grok_x"]);

        let mut st = read_switch_state(&paths);
        st.mcp.video = false;
        st.mcp.consult = false;
        save_switch_state(&paths, &st).unwrap();

        let resp_filtered = handle_jsonrpc_message(
            &paths,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        )
        .await
        .unwrap();
        let names_filtered: Vec<&str> = resp_filtered["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names_filtered,
            vec![
                "tako_generate_image",
                "tako_generate_audio",
                "tako_generate_music",
                "tako_web_search",
                "tako_account_status"
            ]
        );

        // Enabling web_page exposes tako_deploy_website & tako_website_status directly inside tako MCP
        st.mcp.web_page = true;
        save_switch_state(&paths, &st).unwrap();
        let resp_web = handle_jsonrpc_message(
            &paths,
            json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}),
        )
        .await
        .unwrap();
        let names_web: Vec<&str> = resp_web["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(names_web.contains(&"tako_deploy_website"));
        assert!(names_web.contains(&"tako_website_status"));

        // Disabling web_page rejects calls cleanly
        st.mcp.web_page = false;
        save_switch_state(&paths, &st).unwrap();
        let resp_disabled = handle_jsonrpc_message(
            &paths,
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"tako_deploy_website","arguments":{"path":"/tmp"}}}),
        )
        .await
        .unwrap();
        assert_eq!(resp_disabled["result"]["isError"], true);
        assert!(resp_disabled["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("已在 Tako Switch 中关闭"));
    }

    #[test]
    fn mcp_tools_call_normalizes_stringified_arguments() {
        let single = Value::String(r#"{"prompt":"cat","aspect_ratio":"3:4"}"#.to_string());
        assert_eq!(
            normalize_tool_arguments(Some(&single)),
            json!({"prompt": "cat", "aspect_ratio": "3:4"})
        );

        let double_encoded = Value::String(
            serde_json::to_string(&r#"{"prompt":"dog","model":"gpt-image-2"}"#).unwrap(),
        );
        assert_eq!(
            normalize_tool_arguments(Some(&double_encoded)),
            json!({"prompt": "dog", "model": "gpt-image-2"})
        );

        let wrapped = json!({"Arguments": r#"{"query":"hello","count":3}"#});
        assert_eq!(
            normalize_tool_arguments(Some(&wrapped)),
            json!({"query": "hello", "count": 3})
        );

        let plain = json!({"query": "plain"});
        assert_eq!(normalize_tool_arguments(Some(&plain)), plain);

        let invalid = Value::String("not-json".to_string());
        assert_eq!(normalize_tool_arguments(Some(&invalid)), json!({}));
    }

    #[test]
    fn video_payload_task_id_and_status_parsing_match_tako_skill() {
        assert_eq!(normalize_video_model(None).unwrap(), "grok-imagine-video-1.5");
        assert_eq!(
            normalize_video_model(Some("grok-imagine-video")).unwrap(),
            "grok-imagine-video-1.5"
        );
        assert_eq!(
            normalize_video_model(Some("omni-1.2-flash")).unwrap(),
            "omni-1.2-flash"
        );
        assert!(normalize_video_model(Some("sora-2")).is_err());

        let payload = build_video_submit_payload(
            Some("a red apple spinning"),
            "grok-imagine-video-1.5",
            5,
            "480p",
            Some("16:9"),
            Some("data:image/png;base64,AAAA"),
            Some("data:image/png;base64,BBBB"),
            &["https://example.com/ref1.png".to_string()],
        );
        assert_eq!(payload["model"], json!("grok-imagine-video-1.5"));
        assert_eq!(payload["resolution"], json!("480p"));
        assert_eq!(payload["duration"], json!(5));
        assert_eq!(payload["image"], json!("data:image/png;base64,AAAA"));
        assert_eq!(payload["last_frame"], json!("data:image/png;base64,BBBB"));
        assert_eq!(
            payload["reference_images"],
            json!([{"url": "https://example.com/ref1.png"}])
        );
        assert_eq!(
            payload["reference_image_urls"],
            json!(["https://example.com/ref1.png"])
        );

        assert_eq!(extract_video_task_id(&json!({"id": "vid_1"})), Some("vid_1".to_string()));
        assert_eq!(
            extract_video_task_id(&json!({"data": {"task_id": "vid_2"}})),
            Some("vid_2".to_string())
        );

        assert_eq!(
            classify_video_poll_state(&json!({"status": "SUCCESS", "progress": 100})).2,
            VideoPollOutcome::Completed
        );
        assert_eq!(
            classify_video_poll_state(&json!({"state": "done"})).2,
            VideoPollOutcome::Completed
        );
        assert_eq!(
            classify_video_poll_state(&json!({"data": {"task_status": "FAILURE", "fail_reason": "nsfw"}})).2,
            VideoPollOutcome::Failed("nsfw".to_string())
        );
        assert_eq!(
            classify_video_poll_state(&json!({"status": "IN_PROGRESS"})).2,
            VideoPollOutcome::Pending
        );

        assert!(is_valid_mp4(b"\x00\x00\x00\x20ftypisom\x00\x00"));
        assert!(!is_valid_mp4(b"{\"error\":\"nope\"}"));
    }

    #[test]
    fn image_routing_magic_bytes_and_size_mapping_match_tako_skill() {
        assert_eq!(
            image_request_mode("gpt-image-2", 0).unwrap(),
            ImageRequestMode::JsonGeneration
        );
        assert_eq!(
            image_request_mode("gpt-image-2", 1).unwrap(),
            ImageRequestMode::MultipartEdit
        );
        assert_eq!(
            image_request_mode("gpt-image-2", 2).unwrap(),
            ImageRequestMode::JsonEdits
        );
        assert_eq!(
            image_request_mode("grok-imagine-image-quality", 1).unwrap(),
            ImageRequestMode::JsonEdits
        );
        assert!(image_request_mode("grok-imagine-image-quality", 4).is_err());
        assert_eq!(
            image_request_mode("nano-banana-2.1", 0).unwrap(),
            ImageRequestMode::JsonGeneration
        );
        assert_eq!(
            image_request_mode("nano-banana-2.1", 5).unwrap(),
            ImageRequestMode::JsonEdits
        );
        assert!(image_request_mode("nano-banana-2.1", 6).is_err());
        assert_eq!(
            image_request_mode("gemini-3.1-flash-image", 2).unwrap(),
            ImageRequestMode::GeminiNative
        );

        assert_eq!(
            size_for_openai_image(None, Some("16:9")),
            Some("1792x1024".to_string())
        );
        assert_eq!(
            aspect_ratio_for_gemini(None, Some("1536x1024")),
            Some("3:2")
        );
        assert_eq!(
            detect_image_format_from_bytes(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]),
            Some(("png", "image/png"))
        );
        assert_eq!(
            detect_image_format_from_bytes(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(("jpg", "image/jpeg"))
        );
        assert_eq!(
            detect_image_format_from_bytes(b"RIFF\x10\x00\x00\x00WEBP"),
            Some(("webp", "image/webp"))
        );
        assert_eq!(detect_image_format_from_bytes(b"<html>err</html>"), None);
    }

    #[test]
    fn image_default_model_is_sunburst_and_explicit_choice_is_preserved() {
        assert_eq!(DEFAULT_IMAGE_MODEL, "gpt-image-2.6-sunburst");
        assert_eq!(
            resolve_image_models(&json!({"prompt": "x"})).unwrap(),
            vec!["gpt-image-2.6-sunburst".to_string()]
        );
        // An explicit user choice is never overridden by the new default.
        assert_eq!(
            resolve_image_models(&json!({"model": "gpt-image-2"})).unwrap(),
            vec!["gpt-image-2".to_string()]
        );
        assert_eq!(
            resolve_image_models(&json!({"model": "wan2.7-image-pro"})).unwrap(),
            vec!["wan2.7-image-pro".to_string()]
        );
    }

    #[test]
    fn image_models_array_resolves_parallel_requests() {
        // models[] takes precedence over model, keeps order and dedupes repeated IDs.
        assert_eq!(
            resolve_image_models(&json!({
                "model": "ignored",
                "models": ["gpt-image-2.6-sunburst", "nano-banana-2.1", "gpt-image-2.6-sunburst"]
            }))
            .unwrap(),
            vec![
                "gpt-image-2.6-sunburst".to_string(),
                "nano-banana-2.1".to_string()
            ]
        );
        // Empty models[] is ignored and falls back to model/default.
        assert_eq!(
            resolve_image_models(&json!({"models": []})).unwrap(),
            vec![DEFAULT_IMAGE_MODEL.to_string()]
        );
        assert_eq!(
            resolve_image_models(&json!({"models": ["  "], "model": "gpt-image-2.6-flare"}))
                .unwrap(),
            vec!["gpt-image-2.6-flare".to_string()]
        );
        // At most 4 models to avoid accidentally burning quota.
        assert!(resolve_image_models(&json!({
            "models": ["a", "b", "c", "d", "e"]
        }))
        .is_err());
        assert_eq!(
            resolve_image_models(&json!({"models": ["a", "b", "c", "d"]}))
                .unwrap()
                .len(),
            4
        );
        // Non-string entries and non-array values are rejected rather than silently dropped.
        assert!(resolve_image_models(&json!({"models": [1]})).is_err());
        assert!(resolve_image_models(&json!({"models": "gpt-image-2"})).is_err());
        // Explicit null is treated like an absent value.
        assert_eq!(
            resolve_image_models(&json!({"models": null, "model": "gpt-image-2"}))
                .unwrap(),
            vec!["gpt-image-2".to_string()]
        );
    }

    #[test]
    fn parallel_image_file_names_carry_model_suffix_and_never_collide() {
        assert_eq!(
            image_model_slug("gpt-image-2.6-sunburst"),
            "gpt-image-2.6-sunburst"
        );
        assert_eq!(image_model_slug("google/nano banana"), "google-nano-banana");
        assert_eq!(image_model_slug("  "), "model");

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let cfg = read_switch_state(&paths).mcp;
        let explicit = tmp.path().join("compare.png");
        let explicit = explicit.to_string_lossy().to_string();
        let a = resolve_parallel_target_file(
            &paths,
            &cfg,
            Some(&explicit),
            "tako-image",
            "png",
            "gpt-image-2.6-sunburst",
        );
        let b = resolve_parallel_target_file(
            &paths,
            &cfg,
            Some(&explicit),
            "tako-image",
            "png",
            "nano-banana-2.1",
        );
        assert_ne!(a, b);
        assert_eq!(
            a.file_name().and_then(|s| s.to_str()),
            Some("compare-gpt-image-2.6-sunburst.png")
        );
        assert_eq!(
            b.file_name().and_then(|s| s.to_str()),
            Some("compare-nano-banana-2.1.png")
        );
        // Without an explicit path each model still gets its own file name.
        let c = resolve_parallel_target_file(
            &paths,
            &cfg,
            None,
            "tako-image",
            "png",
            "gpt-image-2.6-sunburst",
        );
        assert!(c
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap()
            .ends_with("-gpt-image-2.6-sunburst.png"));
    }

    #[test]
    fn audio_payload_builder_enforces_speech_api_contract() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        // Rejects opus
        assert!(build_audio_request_payload(
            &paths,
            &json!({"input": "hello", "response_format": "opus"})
        )
        .is_err());

        // Standard TTS defaults to mimo-v2.5-tts + 冰糖 + wav
        let (p, ext, model, voice) =
            build_audio_request_payload(&paths, &json!({"input": "你好"})).unwrap();
        assert_eq!(ext, "wav");
        assert_eq!(model, "mimo-v2.5-tts");
        assert_eq!(voice.as_deref(), Some("冰糖"));
        assert_eq!(p["voice"], json!("冰糖"));

        // Voicedesign omits voice and allows instructions-only
        let (pd, _, _, vd_voice) = build_audio_request_payload(
            &paths,
            &json!({"model": "mimo-v2.5-tts-voicedesign", "instructions": "沉稳男声", "voice": "ignored"}),
        )
        .unwrap();
        assert!(vd_voice.is_none());
        assert!(pd.get("voice").is_none());
        assert_eq!(pd["instructions"], json!("沉稳男声"));

        // Voiceclone encodes local audio file into voice data URI
        let sample = tmp.path().join("sample.wav");
        std::fs::write(&sample, b"RIFFdemoWAVE").unwrap();
        let (pc, _, _, _) = build_audio_request_payload(
            &paths,
            &json!({
                "model": "mimo-v2.5-tts-voiceclone",
                "input": "测试克隆",
                "voice_sample_path": sample.to_string_lossy()
            }),
        )
        .unwrap();
        assert!(pc["voice"].as_str().unwrap().starts_with("data:audio/wav;base64,"));
    }

    #[tokio::test]
    async fn live_demo_requires_login_and_rejects_unknown_tool() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let err_unauth = execute_live_demo_for_paths(
            &paths,
            LiveDemoRequest {
                tool: "search".to_string(),
                prompt: "tauri v2".to_string(),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
        assert_eq!(
            err_unauth,
            "未登录 Tako 账号，请先在右上角登录或填入 API Key 后再现场试跑"
        );

        crate::config::save_switch_auth(&paths, Some("cr_test_key"), None, None).unwrap();
        let err_unknown = execute_live_demo_for_paths(
            &paths,
            LiveDemoRequest {
                tool: "magic".to_string(),
                prompt: "test".to_string(),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err_unknown, "不支持的现场试跑工具: magic");
    }

    #[test]
    fn live_demo_search_extracts_citations_summary_and_domains() {
        assert_eq!(
            extract_domain_from_url("https://v2.tauri.app/start/create-project/?q=1#top"),
            "v2.tauri.app"
        );
        assert_eq!(
            extract_domain_from_url("http://user:pass@Docs.Example.org:8443/path"),
            "docs.example.org"
        );
        assert_eq!(extract_domain_from_url("https://[::1]:8080/api"), "::1");

        let body = json!({
            "data": {
                "answer": "Tauri 2.0 supports desktop and mobile.",
                "results": [
                    {
                        "title": "Tauri 2.0 Docs",
                        "url": "https://v2.tauri.app/start/",
                        "description": "Official Tauri v2 documentation"
                    },
                    {
                        "title": "Empty URL should be filtered",
                        "url": "   ",
                        "snippet": "ignored"
                    },
                    {
                        "title": "GitHub Repo",
                        "link": "https://github.com/tauri-apps/tauri",
                        "content": "Build smaller, faster desktop apps"
                    }
                ]
            }
        });
        let res = parse_live_demo_search_result(&body, None, 42);
        assert_eq!(res.tool, "search");
        assert_eq!(res.status, "completed");
        assert_eq!(res.model, "deepseek");
        assert_eq!(res.elapsed_ms, 42);
        assert_eq!(
            res.text_output.as_deref(),
            Some("Tauri 2.0 supports desktop and mobile.")
        );
        assert_eq!(
            res.citations,
            vec![
                LiveDemoCitation {
                    title: "Tauri 2.0 Docs".to_string(),
                    url: "https://v2.tauri.app/start/".to_string(),
                    snippet: "Official Tauri v2 documentation".to_string(),
                    domain: "v2.tauri.app".to_string(),
                },
                LiveDemoCitation {
                    title: "GitHub Repo".to_string(),
                    url: "https://github.com/tauri-apps/tauri".to_string(),
                    snippet: "Build smaller, faster desktop apps".to_string(),
                    domain: "github.com".to_string(),
                }
            ]
        );

        let organic_body = json!({
            "organic": [
                {
                    "title": "Rust Book",
                    "url": "https://doc.rust-lang.org/book/",
                    "snippet": "The Rust Programming Language"
                }
            ]
        });
        let res2 = parse_live_demo_search_result(&organic_body, Some("grok".to_string()), 15);
        assert_eq!(res2.model, "grok");
        assert!(res2.text_output.is_none());
        assert_eq!(res2.citations.len(), 1);
        assert_eq!(res2.citations[0].domain, "doc.rust-lang.org");
    }

    #[tokio::test]
    async fn live_demo_bypasses_mcp_tool_toggles_and_strips_consult_prefix() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.contains("POST /v1/search ") {
                    r#"{"summary":"Search summary","results":[{"title":"Example","url":"https://example.com/a","snippet":"hello"}]}"#
                } else {
                    r#"{"choices":[{"message":{"content":"Second opinion body"}}]}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        crate::config::save_switch_auth(&paths, Some("cr_test_key"), None, None).unwrap();
        let mut st = read_switch_state(&paths);
        st.base_url = format!("http://{addr}");
        st.mcp.search = false;
        st.mcp.consult = false;
        save_switch_state(&paths, &st).unwrap();

        let search_res = execute_live_demo_for_paths(
            &paths,
            LiveDemoRequest {
                tool: "search".to_string(),
                prompt: "hello".to_string(),
                provider: Some("grok_x".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(search_res.status, "completed");
        assert_eq!(search_res.model, "grok_x");
        assert_eq!(search_res.text_output.as_deref(), Some("Search summary"));
        assert_eq!(search_res.citations.len(), 1);
        assert_eq!(search_res.citations[0].domain, "example.com");

        let consult_res = execute_live_demo_for_paths(
            &paths,
            LiveDemoRequest {
                tool: "consult".to_string(),
                prompt: "review this".to_string(),
                model: Some("claude-opus-5-5".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(consult_res.status, "completed");
        assert_eq!(consult_res.model, "claude-opus-5-5");
        assert_eq!(consult_res.text_output.as_deref(), Some("Second opinion body"));

        server.await.unwrap();
    }

    #[tokio::test]
    async fn flow_models_and_lyria_music_end_to_end_via_mcp_server() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let png_bytes: Vec<u8> = vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
        ];
        let png_b64 = STANDARD.encode(&png_bytes);
        let mp4_bytes = b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00flowvid".to_vec();
        let m4a_bytes = b"\x00\x00\x00\x20ftypM4A \x00\x00\x00\x00flowmus".to_vec();
        let wav_bytes = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00".to_vec();
        let jpg_bytes = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F'];

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let png_b64_srv = png_b64.clone();
        let mp4_srv = mp4_bytes.clone();
        let m4a_srv = m4a_bytes.clone();
        let wav_srv = wav_bytes.clone();
        let jpg_srv = jpg_bytes.clone();

        let server = tokio::spawn(async move {
            // Expect 16 HTTP requests across:
            // 1. nano-banana-2.1 image (1)
            // 2. omni-1.2-flash video submit+poll+download (3)
            // 3. lyria-3.5 generate submit+poll+3 artifacts (5)
            // 4. split_stems submit+poll+2 stems (4)
            // 5. tako_generate_audio -> music delegation submit+poll+1 artifact (3)
            for _ in 0..16 {
                let (mut sock, _) = listener.accept().await.unwrap();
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
                            let head_str = String::from_utf8_lossy(&raw[..pos + 4]);
                            for line in head_str.lines() {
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
                let req = String::from_utf8_lossy(&raw).to_string();
                let first_line = req.lines().next().unwrap_or("");
                let (ctype, body_bytes): (&str, Vec<u8>) = if first_line.starts_with("POST /v1/images/generations ") {
                    assert!(req.contains("\"model\":\"nano-banana-2.1\""));
                    assert!(req.contains("\"aspect_ratio\":\"16:9\""));
                    assert!(req.contains("\"upscale\":\"4k\""));
                    assert!(req.contains("\"thinking\":\"high\""));
                    (
                        "application/json",
                        format!(r#"{{"data":[{{"b64_json":"{png_b64_srv}"}}]}}"#).into_bytes(),
                    )
                } else if first_line.starts_with("POST /v1/videos/generations ") {
                    assert!(req.contains("\"model\":\"omni-1.2-flash\""));
                    assert!(req.contains("\"duration\":8"));
                    assert!(req.contains("\"resolution\":\"720p\""));
                    ("application/json", br#"{"id":"omni_1"}"#.to_vec())
                } else if first_line.starts_with("GET /v1/videos/omni_1 ") {
                    (
                        "application/json",
                        br#"{"status":"completed","progress":100}"#.to_vec(),
                    )
                } else if first_line.starts_with("GET /v1/videos/omni_1/content ") {
                    ("video/mp4", mp4_srv.clone())
                } else if first_line.starts_with("POST /v1/flow/music/generations ") {
                    if req.contains("\"mode\":\"split_stems\"") {
                        ("application/json", br#"{"task_id":"m_stems","status":"queued"}"#.to_vec())
                    } else if req.contains("Delegated chill beat") {
                        ("application/json", br#"{"task_id":"m_del","status":"queued"}"#.to_vec())
                    } else {
                        assert!(req.contains("\"model\":\"lyria-3.5\""));
                        assert!(req.contains("\"format\":\"both\""));
                        ("application/json", br#"{"task_id":"m_gen","status":"queued"}"#.to_vec())
                    }
                } else if first_line.starts_with("GET /v1/flow/tasks/m_gen ") {
                    (
                        "application/json",
                        br#"{"task_id":"m_gen","status":"completed","mode":"generate","clip_id":"clip_gen_1","title":"Seoul Night","duration_sec":118,"files":[{"artifact_key":"audio","mime_type":"audio/mp4"},{"artifact_key":"audio_wav","mime_type":"audio/wav"},{"artifact_key":"cover","mime_type":"image/jpeg"}]}"#.to_vec(),
                    )
                } else if first_line.starts_with("GET /v1/flow/tasks/m_stems ") {
                    (
                        "application/json",
                        br#"{"task_id":"m_stems","status":"completed","mode":"split_stems","source_clip_id":"clip_gen_1","files":[{"artifact_key":"audio","mime_type":"audio/mp4","stem_type":"vocals"},{"artifact_key":"audio_1","mime_type":"audio/mp4","stem_type":"drums"}]}"#.to_vec(),
                    )
                } else if first_line.starts_with("GET /v1/flow/tasks/m_del ") {
                    (
                        "application/json",
                        br#"{"task_id":"m_del","status":"completed","mode":"generate","clip_id":"clip_del_1","files":[{"artifact_key":"audio","mime_type":"audio/mp4"}]}"#.to_vec(),
                    )
                } else if first_line.contains("/artifacts/audio_wav/content ") {
                    ("audio/wav", wav_srv.clone())
                } else if first_line.contains("/artifacts/cover/content ") {
                    ("image/jpeg", jpg_srv.clone())
                } else if first_line.contains("/artifacts/audio") {
                    ("audio/mp4", m4a_srv.clone())
                } else {
                    panic!("unexpected request: {first_line}");
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body_bytes.len()
                );
                sock.write_all(head.as_bytes()).await.unwrap();
                sock.write_all(&body_bytes).await.unwrap();
            }
        });

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        crate::config::save_switch_auth(&paths, Some("cr_flow_key"), None, None).unwrap();
        let mut st = read_switch_state(&paths);
        st.base_url = format!("http://{addr}");
        save_switch_state(&paths, &st).unwrap();

        let out_dir = tmp.path().join("out");
        std::fs::create_dir_all(&out_dir).unwrap();

        // 1. nano-banana-2.1 image
        let img_out = out_dir.join("nb.png");
        let img_raw = call_tool(
            &paths,
            "tako_generate_image",
            json!({
                "prompt": "minimalist studio desk",
                "model": "nano-banana-2.1",
                "aspect_ratio": "16:9",
                "upscale": "4k",
                "thinking": "high",
                "output_path": img_out.to_string_lossy()
            }),
        )
        .await
        .unwrap();
        assert!(img_raw.contains("nano-banana-2.1"));
        assert_eq!(std::fs::read(&img_out).unwrap(), png_bytes);

        // 2. omni-1.2-flash video with default 8s / 720p
        let vid_out = out_dir.join("omni.mp4");
        let vid_raw = call_tool(
            &paths,
            "tako_generate_video",
            json!({
                "prompt": "ocean drone shot",
                "model": "omni-1.2-flash",
                "aspect_ratio": "16:9",
                "output_path": vid_out.to_string_lossy()
            }),
        )
        .await
        .unwrap();
        assert!(vid_raw.contains("omni-1.2-flash"));
        assert_eq!(std::fs::read(&vid_out).unwrap(), mp4_bytes);

        // 3. tako_generate_music generate (m4a + wav + cover)
        let song_out = out_dir.join("seoul.m4a");
        let song_raw = call_tool(
            &paths,
            "tako_generate_music",
            json!({
                "prompt": "K-pop Mandarin dance song",
                "title": "Seoul Night",
                "format": "both",
                "output_path": song_out.to_string_lossy()
            }),
        )
        .await
        .unwrap();
        let song_json: Value = serde_json::from_str(&song_raw).unwrap();
        assert_eq!(song_json["clip_id"], json!("clip_gen_1"));
        assert_eq!(std::fs::read(&song_out).unwrap(), m4a_bytes);
        assert_eq!(std::fs::read(out_dir.join("seoul.wav")).unwrap(), wav_bytes);
        assert_eq!(std::fs::read(out_dir.join("seoul-cover.jpg")).unwrap(), jpg_bytes);

        // 4. tako_generate_music split_stems
        let stems_dir = out_dir.join("stems");
        let stems_raw = call_tool(
            &paths,
            "tako_generate_music",
            json!({
                "mode": "split_stems",
                "source_clip_id": "clip_gen_1",
                "output_dir": stems_dir.to_string_lossy()
            }),
        )
        .await
        .unwrap();
        let stems_json: Value = serde_json::from_str(&stems_raw).unwrap();
        assert_eq!(stems_json["saved_files"].as_array().unwrap().len(), 2);

        // 5. tako_generate_audio with model="lyria-3.5" delegates to music tool
        let del_out = out_dir.join("delegated.m4a");
        let del_raw = call_tool(
            &paths,
            "tako_generate_audio",
            json!({
                "model": "lyria-3.5",
                "input": "Delegated chill beat",
                "instrumental": true,
                "output_path": del_out.to_string_lossy()
            }),
        )
        .await
        .unwrap();
        assert!(del_raw.contains("clip_del_1"));
        assert_eq!(std::fs::read(&del_out).unwrap(), m4a_bytes);

        // Validation guards
        assert!(call_tool(
            &paths,
            "tako_generate_music",
            json!({"mode": "replace", "source_clip_id": "clip_1"})
        )
        .await
        .is_err());
        assert!(call_tool(
            &paths,
            "tako_generate_video",
            json!({"model": "omni-1.2-flash", "prompt": "x", "duration": 2})
        )
        .await
        .is_err());

        server.await.unwrap();
    }

    #[tokio::test]
    async fn parallel_image_models_collect_per_model_results_without_retry() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let png_a: Vec<u8> = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0xAA];
        let png_b: Vec<u8> = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0xBB];

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();
        let png_a_srv = png_a.clone();
        let png_b_srv = png_b.clone();

        let server = tokio::spawn(async move {
            // 3 parallel models + 1 default-model request, and nothing else (no retries).
            for _ in 0..4 {
                let (mut sock, _) = listener.accept().await.unwrap();
                hits_srv.fetch_add(1, Ordering::SeqCst);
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
                            let head_str = String::from_utf8_lossy(&raw[..pos + 4]);
                            for line in head_str.lines() {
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
                let req = String::from_utf8_lossy(&raw).to_string();
                let first_line = req.lines().next().unwrap_or("");
                let (status, ctype, body_bytes) = if first_line
                    .starts_with("POST /v1beta/models/gemini-3.1-flash-image:generateContent ")
                {
                    (
                        "500 Internal Server Error",
                        "application/json",
                        br#"{"error":{"message":"upstream exploded"}}"#.to_vec(),
                    )
                } else if first_line.starts_with("POST /v1/images/generations ") {
                    if req.contains("default model probe") {
                        assert!(req.contains("\"model\":\"gpt-image-2.6-sunburst\""));
                        (
                            "200 OK",
                            "application/json",
                            format!(
                                r#"{{"data":[{{"b64_json":"{}"}}]}}"#,
                                STANDARD.encode(&png_b_srv)
                            )
                            .into_bytes(),
                        )
                    } else if req.contains("\"model\":\"nano-banana-2.1\"") {
                        (
                            "200 OK",
                            "application/json",
                            format!(
                                r#"{{"data":[{{"b64_json":"{}"}}]}}"#,
                                STANDARD.encode(&png_b_srv)
                            )
                            .into_bytes(),
                        )
                    } else {
                        assert!(req.contains("\"model\":\"gpt-image-2.6-sunburst\""));
                        (
                            "200 OK",
                            "application/json",
                            format!(
                                r#"{{"data":[{{"b64_json":"{}"}}]}}"#,
                                STANDARD.encode(&png_a_srv)
                            )
                            .into_bytes(),
                        )
                    }
                } else {
                    panic!("unexpected request: {first_line}");
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body_bytes.len()
                );
                sock.write_all(head.as_bytes()).await.unwrap();
                sock.write_all(&body_bytes).await.unwrap();
            }
            // Any further paid request would mean an automatic retry slipped in.
            assert!(
                tokio::time::timeout(Duration::from_millis(250), listener.accept())
                    .await
                    .is_err(),
                "unexpected extra image request (auto-retry?)"
            );
        });

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        crate::config::save_switch_auth(&paths, Some("cr_parallel_key"), None, None).unwrap();
        let mut st = read_switch_state(&paths);
        st.base_url = format!("http://{addr}");
        save_switch_state(&paths, &st).unwrap();

        let out_dir = tmp.path().join("out");
        std::fs::create_dir_all(&out_dir).unwrap();
        let explicit = out_dir.join("compare.png");

        let raw = call_tool(
            &paths,
            "tako_generate_image",
            json!({
                "prompt": "compare prompt",
                "models": ["gpt-image-2.6-sunburst", "nano-banana-2.1", "gemini-3.1-flash-image"],
                "output_path": explicit.to_string_lossy()
            }),
        )
        .await
        .unwrap();

        let parsed: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed["succeeded"], json!(2));
        assert_eq!(parsed["failed"], json!(1));
        let results = parsed["results"].as_array().unwrap();
        assert_eq!(results.len(), 3);
        let by_model: std::collections::HashMap<&str, &Value> = results
            .iter()
            .map(|r| (r["model"].as_str().unwrap(), r))
            .collect();
        assert_eq!(by_model["gpt-image-2.6-sunburst"]["ok"], json!(true));
        assert_eq!(by_model["nano-banana-2.1"]["ok"], json!(true));
        assert_eq!(by_model["gemini-3.1-flash-image"]["ok"], json!(false));
        assert!(by_model["gemini-3.1-flash-image"]["error"]
            .as_str()
            .unwrap()
            .contains("500"));

        // One model failing must not hide the others' images; names carry the model id.
        assert_eq!(
            std::fs::read(out_dir.join("compare-gpt-image-2.6-sunburst.png")).unwrap(),
            png_a
        );
        assert_eq!(
            std::fs::read(out_dir.join("compare-nano-banana-2.1.png")).unwrap(),
            png_b
        );
        assert!(!explicit.exists());

        // No model argument → the new default, with the original single-image shape.
        let single_raw = call_tool(
            &paths,
            "tako_generate_image",
            json!({
                "prompt": "default model probe",
                "output_path": out_dir.join("single.png").to_string_lossy()
            }),
        )
        .await
        .unwrap();
        let single: Value = serde_json::from_str(&single_raw).unwrap();
        assert_eq!(single["model"], json!("gpt-image-2.6-sunburst"));
        assert!(single["saved_path"]
            .as_str()
            .unwrap()
            .ends_with("single.png"));
        assert_eq!(std::fs::read(out_dir.join("single.png")).unwrap(), png_b);

        server.await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn mcp_catalog_media_spec_and_presets_isolate_accounts() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let base_url = "https://mcp-catalog.tako.example";
        let mut st = read_switch_state(&paths);
        st.base_url = base_url.to_string();
        save_switch_state(&paths, &st).unwrap();

        let key_a = "cr_mcp_acct_a_1111";
        let key_b = "cr_mcp_acct_b_2222";
        let tag_a = crate::config::catalog_credential_tag(key_a);

        crate::config::write_persisted_catalog_bucket(
            &paths,
            base_url,
            "anon",
            None,
            json!({
                "models": [
                    {"id": "anon-video-1", "capability": "video"},
                    {
                        "id": "mimo-v2.5-tts",
                        "capability": "tts",
                        "media_spec": {"tts": {"default_voice": "匿名音色"}}
                    }
                ],
                "client_presets": {
                    "mcp": {"video": {"default_model": "anon-video-1"}}
                }
            }),
        )
        .unwrap();
        crate::config::write_persisted_catalog_bucket(
            &paths,
            base_url,
            &tag_a,
            None,
            json!({
                "models": [
                    {"id": "acct-a-video-9", "capability": "video"},
                    {
                        "id": "mimo-v2.5-tts",
                        "capability": "tts",
                        "media_spec": {"tts": {"default_voice": "账号A专属音色"}}
                    }
                ],
                "client_presets": {
                    "mcp": {"video": {"default_model": "acct-a-video-9"}}
                }
            }),
        )
        .unwrap();

        // Logged in as account A: reads account A's bucket even though anon exists.
        crate::config::save_switch_auth(&paths, Some(key_a), None, Some("manual_key")).unwrap();
        let tools_a = build_tools_catalog_for_paths(&paths, &st.mcp);
        let video_enum_a = tools_a
            .iter()
            .find(|t| t["name"] == "tako_generate_video")
            .unwrap()
            .pointer("/inputSchema/properties/model/enum")
            .unwrap()
            .as_array()
            .unwrap();
        assert!(video_enum_a.iter().any(|v| v == "acct-a-video-9"));
        assert!(!video_enum_a.iter().any(|v| v == "anon-video-1"));
        assert_eq!(
            normalize_video_model_for_paths(&paths, None).unwrap(),
            "acct-a-video-9"
        );
        let (_, _, _, voice_a) =
            build_audio_request_payload(&paths, &json!({"input": "hello"})).unwrap();
        assert_eq!(voice_a.as_deref(), Some("账号A专属音色"));

        // Remove anon and switch to account B (no bucket): must never inherit account A's video/voice.
        crate::config::remove_persisted_catalog_bucket(&paths, base_url, "anon").unwrap();
        crate::config::save_switch_auth(&paths, Some(key_b), None, Some("manual_key")).unwrap();
        let tools_b = build_tools_catalog_for_paths(&paths, &st.mcp);
        let video_enum_b = tools_b
            .iter()
            .find(|t| t["name"] == "tako_generate_video")
            .unwrap()
            .pointer("/inputSchema/properties/model/enum")
            .unwrap()
            .as_array()
            .unwrap();
        assert!(!video_enum_b.iter().any(|v| v == "acct-a-video-9"));
        assert_eq!(
            normalize_video_model_for_paths(&paths, None).unwrap(),
            "grok-imagine-video-1.5"
        );
        let (_, _, _, voice_b) =
            build_audio_request_payload(&paths, &json!({"input": "hello"})).unwrap();
        assert_eq!(voice_b.as_deref(), Some("冰糖"));
    }

    #[test]
    fn parse_explicit_parent_pid_supports_two_arg_and_equals_forms() {
        assert_eq!(
            parse_explicit_parent_pid_from_args(["tako-switch", "mcp-server", "--parent-pid", "4242"]),
            Some(4242)
        );
        assert_eq!(
            parse_explicit_parent_pid_from_args(["tako-switch", "mcp-server", "--parent-pid=9876"]),
            Some(9876)
        );
        assert_eq!(
            parse_explicit_parent_pid_from_args(["tako-switch", "mcp-server"]),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn explicit_parent_pid_probes_liveness_without_false_self_kill() {
        // Explicit PID != direct parent_id() (e.g. grandparent or wrapper) must stay alive while PID exists.
        let self_pid = std::process::id();
        assert_ne!(self_pid, std::os::unix::process::parent_id());
        let wd_self = ParentWatchdog::from_explicit(Some(self_pid));
        assert!(wd_self.is_parent_alive(), "alive explicit PID must not trigger self-kill");

        // Spawn a short-lived child and verify watchdog tracks live -> exited transition.
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 2"])
            .spawn()
            .expect("spawn probe child");
        let child_pid = child.id();
        let wd_child = ParentWatchdog::from_explicit(Some(child_pid));
        assert!(wd_child.is_parent_alive(), "running explicit PID must be reported alive");
        let _ = child.kill();
        let _ = child.wait();
        assert!(!wd_child.is_parent_alive(), "reaped explicit PID must be reported dead");
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "child helper for orphan_mcp_server_exits_quickly_when_parent_is_sigkilled"]
    fn mcp_watchdog_orphan_grandchild_helper() {
        if std::env::var("TAKO_MCP_ORPHAN_TEST_ROLE").ok().as_deref() != Some("grandchild") {
            return;
        }
        if let Ok(ready_file) = std::env::var("TAKO_MCP_ORPHAN_READY_FILE") {
            let _ = std::fs::write(ready_file, format!("{}", std::process::id()));
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build current_thread runtime");
        let _ = rt.block_on(run_stdio_server());
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "child helper for orphan_mcp_server_exits_quickly_when_parent_is_sigkilled"]
    fn mcp_watchdog_intermediate_parent_helper() {
        if std::env::var("TAKO_MCP_ORPHAN_TEST_ROLE").ok().as_deref() != Some("parent") {
            return;
        }
        let exe = std::env::current_exe().expect("current_exe");
        // Inherit stdin/stdout so the pipe write-end held by the outer test keeps
        // grandchild's stdin open (preventing EOF) even after this parent is SIGKILLed.
        let _grandchild = std::process::Command::new(exe)
            .args([
                "--ignored",
                "--exact",
                "mcp_server::tests::mcp_watchdog_orphan_grandchild_helper",
                "--nocapture",
            ])
            .env("TAKO_MCP_ORPHAN_TEST_ROLE", "grandchild")
            .stdin(std::process::Stdio::inherit())
            .stdout(std::process::Stdio::inherit())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn grandchild mcp-server helper");

        std::thread::sleep(Duration::from_secs(60));
    }

    #[cfg(unix)]
    #[test]
    fn orphan_mcp_server_exits_quickly_when_parent_is_sigkilled() {
        use std::io::Read;
        use std::process::{Command, Stdio};

        let tmp = tempfile::TempDir::new().expect("tempdir");
        let ready_file = tmp.path().join("grandchild.pid");
        let tako_home = tmp.path().join(".tako");
        let exe = std::env::current_exe().expect("current_exe");

        let mut intermediate = Command::new(exe)
            .args([
                "--ignored",
                "--exact",
                "mcp_server::tests::mcp_watchdog_intermediate_parent_helper",
                "--nocapture",
            ])
            .env("HOME", tmp.path())
            .env("TAKO_HOME", &tako_home)
            .env("TAKO_MCP_WATCHDOG_MS", "100")
            .env("TAKO_MCP_ORPHAN_TEST_ROLE", "parent")
            .env("TAKO_MCP_ORPHAN_READY_FILE", &ready_file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn intermediate parent");

        // Keep the pipe write-end open in THIS test process so killing `intermediate`
        // NEVER sends EOF to grandchild's inherited stdin!
        let _held_stdin_pipe = intermediate.stdin.take().expect("take stdin");
        let mut inherited_stdout = intermediate.stdout.take().expect("take stdout");

        let boot_deadline = Instant::now() + Duration::from_secs(5);
        while !ready_file.exists() {
            assert!(
                Instant::now() < boot_deadline,
                "timed out waiting for grandchild mcp-server helper to boot"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        // Let grandchild record its initial_ppid inside run_stdio_server().
        std::thread::sleep(Duration::from_millis(60));

        // SIGKILL intermediate parent and reap it so grandchild becomes orphaned (ppid == 1)
        // while `_held_stdin_pipe` stays open!
        let kill_started = Instant::now();
        intermediate.kill().expect("SIGKILL intermediate parent");
        let _ = intermediate.wait();

        // `inherited_stdout` only hits EOF once `grandchild` closes stdout on process exit.
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = inherited_stdout.read_to_end(&mut sink);
            let _ = done_tx.send(());
        });

        done_rx
            .recv_timeout(Duration::from_millis(950))
            .expect("orphaned mcp-server must self-terminate in < 1s when parent is SIGKILLed");
        let elapsed = kill_started.elapsed();
        assert!(
            elapsed < Duration::from_secs(1),
            "expected orphan watchdog exit in < 1s, took {elapsed:?}"
        );
    }
}
