//! Screenshot attachment validation (PNG/JPEG/WebP magic + dimensions + size),
//! log attachment input validation, and safe external URL checks for feedback.

use base64::Engine;
use serde::Deserialize;
use std::path::Path;

pub const MAX_FEEDBACK_SCREENSHOTS: usize = 4;
pub const MAX_FEEDBACK_SCREENSHOT_BYTES: usize = 5 * 1024 * 1024; // 5 MiB
pub const MAX_FEEDBACK_SCREENSHOT_DIMENSION: u32 = 4096;
pub const MAX_FEEDBACK_LOG_RAW_BYTES: usize = 512 * 1024; // 512 KiB hard contract cap
pub const MAX_FEEDBACK_TOTAL_ATTACHMENTS_BYTES: usize = 15 * 1024 * 1024; // Safely under 16 MiB multipart cap
pub const DEFAULT_RUNTIME_LOG_FILENAME: &str = "tako-switch-runtime.log";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackScreenshotInput {
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub mime_type: String,
    pub content_base64: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedScreenshot {
    pub filename: String,
    pub mime_type: &'static str,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

pub fn is_safe_http_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed != raw {
        return false;
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Ok(parsed) = reqwest::Url::parse(trimmed) else {
        return false;
    };
    matches!(parsed.scheme(), "https" | "http") && parsed.host_str().is_some_and(|h| !h.is_empty())
}

pub fn can_attach_user_token(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if parsed.scheme().eq_ignore_ascii_case("https") {
        return true;
    }
    if parsed.scheme().eq_ignore_ascii_case("http") {
        if let Some(host) = parsed.host_str() {
            return matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]");
        }
    }
    false
}

pub(crate) fn sanitize_attachment_filename(raw: &str, fallback: &str) -> String {
    let base = Path::new(raw.trim())
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim();
    let cleaned: String = base
        .chars()
        .filter(|&c| {
            let code = c as u32;
            code >= 32
                && code != 127
                && !matches!(c, '/' | '\\' | '"' | '<' | '>' | ':' | '|' | '?' | '*')
        })
        .take(96)
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        fallback.to_string()
    } else {
        cleaned.to_string()
    }
}

fn parse_png_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if data.len() < 24 || &data[..8] != PNG_SIG || &data[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
    let h = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
    Some((w, h))
}

fn parse_jpeg_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut i = 2;
    while i + 1 < data.len() {
        while i < data.len() && data[i] != 0xFF {
            i += 1;
        }
        while i < data.len() && data[i] == 0xFF {
            i += 1;
        }
        if i >= data.len() {
            break;
        }
        let marker = data[i];
        i += 1;
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if (0xD0..=0xD8).contains(&marker) || marker == 0x01 {
            continue;
        }
        if i + 2 > data.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([data[i], data[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > data.len() {
            return None;
        }
        let is_sof =
            (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_sof {
            if seg_len < 7 {
                return None;
            }
            let h = u16::from_be_bytes([data[i + 3], data[i + 4]]) as u32;
            let w = u16::from_be_bytes([data[i + 5], data[i + 6]]) as u32;
            return Some((w, h));
        }
        i += seg_len;
    }
    None
}

fn parse_webp_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 30 || &data[0..4] != b"RIFF" || &data[8..12] != b"WEBP" {
        return None;
    }
    match &data[12..16] {
        b"VP8 " => {
            if data[23] != 0x9D || data[24] != 0x01 || data[25] != 0x2A {
                return None;
            }
            let w = (u16::from_le_bytes([data[26], data[27]]) & 0x3FFF) as u32;
            let h = (u16::from_le_bytes([data[28], data[29]]) & 0x3FFF) as u32;
            Some((w, h))
        }
        b"VP8L" => {
            if data[20] != 0x2F {
                return None;
            }
            let bits = u32::from_le_bytes([data[21], data[22], data[23], data[24]]);
            let w = (bits & 0x3FFF) + 1;
            let h = ((bits >> 14) & 0x3FFF) + 1;
            Some((w, h))
        }
        b"VP8X" => {
            let w = (data[24] as u32 | ((data[25] as u32) << 8) | ((data[26] as u32) << 16)) + 1;
            let h = (data[27] as u32 | ((data[28] as u32) << 8) | ((data[29] as u32) << 16)) + 1;
            Some((w, h))
        }
        _ => None,
    }
}

fn detect_and_validate_image(data: &[u8]) -> Result<(&'static str, &'static str, u32, u32), String> {
    if data.is_empty() {
        return Err("截图文件内容为空".to_string());
    }
    if data.len() > MAX_FEEDBACK_SCREENSHOT_BYTES {
        return Err("单张截图不能超过 5 MB".to_string());
    }
    let detected = if let Some((w, h)) = parse_png_dimensions(data) {
        Some(("image/png", "png", w, h))
    } else if let Some((w, h)) = parse_jpeg_dimensions(data) {
        Some(("image/jpeg", "jpg", w, h))
    } else if let Some((w, h)) = parse_webp_dimensions(data) {
        Some(("image/webp", "webp", w, h))
    } else {
        None
    };

    let Some((mime, ext, w, h)) = detected else {
        return Err("仅支持合法的 PNG、JPEG 或 WebP 格式截图".to_string());
    };
    if w == 0
        || h == 0
        || w > MAX_FEEDBACK_SCREENSHOT_DIMENSION
        || h > MAX_FEEDBACK_SCREENSHOT_DIMENSION
    {
        return Err(format!(
            "截图分辨率 ({w}×{h}) 超出限制（须在 4096×4096 以内）"
        ));
    }
    Ok((mime, ext, w, h))
}

fn decode_base64_payload(raw: &str) -> Result<Vec<u8>, String> {
    let mut trimmed = raw.trim();
    if trimmed.to_ascii_lowercase().starts_with("data:") {
        if let Some(idx) = trimmed.find(',') {
            trimmed = &trimmed[idx + 1..];
        }
    }
    if trimmed.is_empty() {
        return Err("截图内容不能为空".to_string());
    }
    let max_b64_len = (MAX_FEEDBACK_SCREENSHOT_BYTES / 3 + 2) * 4 + 64;
    if trimmed.len() > max_b64_len {
        return Err("单张截图不能超过 5 MB".to_string());
    }
    base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .map_err(|_| "截图编码无效，请重新选择图片".to_string())
}

/// Validates up to 4 screenshot attachments against format, size, resolution,
/// and combined multipart payload constraints.
pub fn validate_screenshots(
    inputs: &[FeedbackScreenshotInput],
) -> Result<Vec<ValidatedScreenshot>, String> {
    if inputs.len() > MAX_FEEDBACK_SCREENSHOTS {
        return Err(format!("最多只能附带 {MAX_FEEDBACK_SCREENSHOTS} 张截图"));
    }
    let mut out = Vec::with_capacity(inputs.len());
    let mut total_bytes: usize = 0;

    for (idx, item) in inputs.iter().enumerate() {
        let bytes = decode_base64_payload(&item.content_base64)?;
        let (mime_type, ext, width, height) = detect_and_validate_image(&bytes)?;
        total_bytes = total_bytes.saturating_add(bytes.len());
        if total_bytes > MAX_FEEDBACK_TOTAL_ATTACHMENTS_BYTES {
            return Err("附件总大小超出 15 MB 限制，请减少截图数量或压缩图片".to_string());
        }
        let fallback = format!("screenshot-{}.{ext}", idx + 1);
        let mut filename = sanitize_attachment_filename(&item.filename, &fallback);
        let low = filename.to_ascii_lowercase();
        let has_valid_ext = matches!(ext, "png" if low.ends_with(".png"))
            || matches!(ext, "jpg" if low.ends_with(".jpg") || low.ends_with(".jpeg"))
            || matches!(ext, "webp" if low.ends_with(".webp"));
        if !has_valid_ext {
            filename = format!("{filename}.{ext}");
        }
        out.push(ValidatedScreenshot {
            filename,
            mime_type,
            width,
            height,
            bytes,
        });
    }
    Ok(out)
}

/// Validates raw log text against the 512 KiB / no-NUL contract and runs strict redaction.
pub fn validate_and_sanitize_log_text(
    raw: &str,
    filename: Option<&str>,
) -> Result<(String, String), String> {
    if raw.len() > MAX_FEEDBACK_LOG_RAW_BYTES {
        return Err("运行日志超出 512 KB 上限".to_string());
    }
    if raw.as_bytes().contains(&0) {
        return Err("运行日志包含非法空字节，已拒绝上传".to_string());
    }
    let (clean, _) =
        crate::feedback_logs::sanitize_runtime_log(raw, MAX_FEEDBACK_LOG_RAW_BYTES);
    if clean.is_empty() {
        return Err("运行日志内容为空".to_string());
    }
    let mut name = sanitize_attachment_filename(
        filename.unwrap_or(DEFAULT_RUNTIME_LOG_FILENAME),
        DEFAULT_RUNTIME_LOG_FILENAME,
    );
    let low = name.to_ascii_lowercase();
    if !low.ends_with(".log") && !low.ends_with(".txt") {
        name.push_str(".log");
    }
    Ok((name, clean))
}
