use super::*;
use crate::feedback_attachments::{
    can_attach_user_token, is_safe_http_url, validate_and_sanitize_log_text, validate_screenshots,
    FeedbackScreenshotInput, MAX_FEEDBACK_LOG_RAW_BYTES, MAX_FEEDBACK_SCREENSHOT_BYTES,
};
use base64::Engine;
use std::fs;
use tempfile::TempDir;

fn make_minimal_png(width: u32, height: u32) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    buf.extend_from_slice(&13u32.to_be_bytes());
    buf.extend_from_slice(b"IHDR");
    buf.extend_from_slice(&width.to_be_bytes());
    buf.extend_from_slice(&height.to_be_bytes());
    buf.extend_from_slice(&[8, 2, 0, 0, 0]); // bit depth, color type, etc.
    buf.extend_from_slice(&[0, 0, 0, 0]); // dummy CRC
    buf
}

fn make_minimal_jpeg(width: u16, height: u16) -> Vec<u8> {
    let mut buf = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
    // SOF0 marker
    buf.push(0xFF);
    buf.push(0xC0);
    buf.extend_from_slice(&11u16.to_be_bytes());
    buf.push(8); // precision
    buf.extend_from_slice(&height.to_be_bytes());
    buf.extend_from_slice(&width.to_be_bytes());
    buf.extend_from_slice(&[1, 1, 0x11, 0]); // 1 component
    buf.extend_from_slice(&[0xFF, 0xD9]);
    buf
}

fn make_minimal_webp_vp8x(width: u32, height: u32) -> Vec<u8> {
    let mut buf = vec![0u8; 30];
    buf[0..4].copy_from_slice(b"RIFF");
    buf[4..8].copy_from_slice(&22u32.to_le_bytes());
    buf[8..12].copy_from_slice(b"WEBP");
    buf[12..16].copy_from_slice(b"VP8X");
    buf[16..20].copy_from_slice(&10u32.to_le_bytes());
    let w = width - 1;
    let h = height - 1;
    buf[24] = (w & 0xFF) as u8;
    buf[25] = ((w >> 8) & 0xFF) as u8;
    buf[26] = ((w >> 16) & 0xFF) as u8;
    buf[27] = (h & 0xFF) as u8;
    buf[28] = ((h >> 8) & 0xFF) as u8;
    buf[29] = ((h >> 16) & 0xFF) as u8;
    buf
}

#[test]
fn runtime_log_sanitizer_strips_all_secret_classes_paths_and_nul() {
    let sample = concat!(
        "INFO starting gateway\0 with nul\r\n",
        "Authorization: Bearer sk-live-secret-1234567890abcdef\n",
        "X-Tako-User-Token: cr_user_secret_token_999888777\n",
        "Cookie: session=abc123secretcookie; theme=dark\n",
        "Set-Cookie: sid=xyz987654321; HttpOnly\n",
        "Proxy https://alice:SuperP4ssw0rd@127.0.0.1:7890/path\n",
        "export OPENAI_API_KEY=sk-proj-verysecret1234567890\n",
        "ANTHROPIC_AUTH_TOKEN=cr_ant_secret_000111222333\n",
        "AWS_SECRET_ACCESS_KEY=wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY\n",
        "{\"password\": \"mySecretPass!\", \"session_id\": \"sess_999999\", \"loggedIn\": true, \"proxyMode\": \"auto\"}\n",
        "JWT eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiI0MiJ9.signature1234567890\n",
        "-----BEGIN RSA PRIVATE KEY-----\n",
        "MIIEowIBAAKCAQEAsecretkeymaterial1234567890\n",
        "SECONDLINEOFPRIVATEKEY9876543210\n",
        "-----END RSA PRIVATE KEY-----\n",
        "-----BEGIN PGP PRIVATE KEY BLOCK-----\n",
        "lQOYBGSecretPgpKeyMaterial999999999\n",
        "-----END PGP PRIVATE KEY BLOCK-----\n",
        "prev_authorization: true, Authorization: Token raw_secret_multiword_999\n",
        "foo_cookie: off; Cookie: PHPSESSID=abc; cf_clearance=secret888cookie\n",
        "tako_sk_secret_token_1234567890 and tako_switch_version=2.4.40\n",
        "JSON path \"C:\\\\Users\\\\JsonWinUser\\\\AppData\\\\Local\"\n",
        "Path /Users/shiroha_dev/Library/Logs/main.log and C:\\Users\\BobWin\\AppData\\Local and C:/Users/CarolWin/tmp\n",
        "User email bob.private@example.com and os user shiroha_dev logged error\n"
    );

    let (clean, truncated) =
        sanitize_runtime_log_with_username(sample, MAX_FEEDBACK_LOG_RAW_BYTES, Some("shiroha_dev"));
    assert!(!truncated);
    assert!(!clean.as_bytes().contains(&0));
    assert!(!clean.contains('\r'));

    for forbidden in [
        "sk-live-secret-1234567890abcdef",
        "cr_user_secret_token_999888777",
        "abc123secretcookie",
        "xyz987654321",
        "SuperP4ssw0rd",
        "sk-proj-verysecret1234567890",
        "cr_ant_secret_000111222333",
        "wJalrXUtnFEMI",
        "mySecretPass!",
        "sess_999999",
        "eyJhbGciOiJIUzI1NiJ9",
        "MIIEowIBAAKCAQEAsecretkeymaterial1234567890",
        "SECONDLINEOFPRIVATEKEY9876543210",
        "lQOYBGSecretPgpKeyMaterial999999999",
        "raw_secret_multiword_999",
        "secret888cookie",
        "tako_sk_secret_token_1234567890",
        "JsonWinUser",
        "shiroha_dev",
        "BobWin",
        "CarolWin",
        "bob.private@example.com",
    ] {
        assert!(
            !clean.contains(forbidden),
            "expected `{forbidden}` to be redacted from:\n{clean}"
        );
    }

    // Benign diagnostic fields remain intact for troubleshooting.
    assert!(clean.contains("\"loggedIn\": true"), "clean={clean}");
    assert!(clean.contains("\"proxyMode\": \"auto\""), "clean={clean}");
    assert!(clean.contains("tako_switch_version=2.4.40"), "clean={clean}");
    assert!(clean.contains("C:\\\\Users\\\\<redacted>"), "clean={clean}");
    assert!(clean.contains("<redacted-private-key>"), "clean={clean}");
    assert!(clean.contains("/Users/<redacted>"), "clean={clean}");
    assert!(clean.contains("C:\\Users\\<redacted>"), "clean={clean}");
    assert!(clean.contains("C:/Users/<redacted>"), "clean={clean}");
}

#[test]
fn runtime_log_truncates_utf8_cleanly_within_budget() {
    let chinese = "错误日志条目：模型请求超时，准备重连。\n".repeat(600);
    let (out, truncated) = sanitize_runtime_log_with_username(&chinese, 4096, None);
    assert!(truncated);
    assert!(out.len() <= 4096);
    assert!(out.ends_with("\n...[truncated]\n"));
    assert!(std::str::from_utf8(out.as_bytes()).is_ok());
}

#[test]
fn collect_sanitized_runtime_logs_reads_switch_and_client_logs_hermetically() {
    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::for_test(tmp.path());

    let switch_logs = paths.switch_dir().join("logs");
    fs::create_dir_all(&switch_logs).unwrap();
    fs::write(
        switch_logs.join("gateway.log"),
        "ERR upstream 502 with Bearer sk-secretgw1234567890 at /Users/alice_test/app\n",
    )
    .unwrap();

    let claude_logs = paths.home.join("Library").join("Logs").join("Claude-3p");
    fs::create_dir_all(&claude_logs).unwrap();
    fs::write(
        claude_logs.join("main.log"),
        "ERROR failed to load mcp cookie=secret_cookie_val_999\n",
    )
    .unwrap();

    clear_in_memory_runtime_events();
    record_runtime_event(
        "tauri_invoke",
        "ERROR",
        "invoke failed with cr_inmemory_token_12345678",
    );

    let preview = collect_sanitized_runtime_logs(&paths);
    assert_eq!(preview.filename, "tako-switch-runtime.log");
    assert!(preview.byte_size > 0);
    assert!(preview.byte_size <= MAX_FEEDBACK_LOG_RAW_BYTES);
    assert!(!preview.content.as_bytes().contains(&0));
    assert!(
        preview.content.contains("tako_switch_version="),
        "runtime summary header must not be clobbered by redaction:\n{}",
        preview.content
    );
    assert!(preview.sources.contains(&"runtime-summary".to_string()));
    assert!(preview.sources.contains(&"in-app-events".to_string()));
    assert!(preview.sources.iter().any(|s| s.contains("gateway.log")));
    assert!(preview.sources.iter().any(|s| s.contains("claude:main.log")));
    assert!(!preview.content.contains("sk-secretgw1234567890"));
    assert!(!preview.content.contains("alice_test"));
    assert!(!preview.content.contains("secret_cookie_val_999"));
    assert!(!preview.content.contains("cr_inmemory_token_12345678"));
    clear_in_memory_runtime_events();
}

#[test]
fn validate_screenshots_accepts_png_jpeg_webp_and_rejects_invalid_constraints() {
    let png_b64 = base64::engine::general_purpose::STANDARD.encode(make_minimal_png(1280, 720));
    let jpg_b64 = base64::engine::general_purpose::STANDARD.encode(make_minimal_jpeg(800, 600));
    let webp_b64 =
        base64::engine::general_purpose::STANDARD.encode(make_minimal_webp_vp8x(1024, 512));

    let valid = validate_screenshots(&[
        FeedbackScreenshotInput {
            filename: "../dir/bug.png".into(),
            mime_type: "image/png".into(),
            content_base64: format!("data:image/png;base64,{png_b64}"),
        },
        FeedbackScreenshotInput {
            filename: "photo.jpg".into(),
            mime_type: "image/jpeg".into(),
            content_base64: jpg_b64.clone(),
        },
        FeedbackScreenshotInput {
            filename: "capture".into(),
            mime_type: "image/webp".into(),
            content_base64: webp_b64,
        },
    ])
    .unwrap();
    assert_eq!(valid.len(), 3);
    assert_eq!(valid[0].filename, "bug.png");
    assert_eq!(valid[0].mime_type, "image/png");
    assert_eq!((valid[0].width, valid[0].height), (1280, 720));
    assert_eq!(valid[1].mime_type, "image/jpeg");
    assert_eq!((valid[1].width, valid[1].height), (800, 600));
    assert_eq!(valid[2].filename, "capture.webp");
    assert_eq!(valid[2].mime_type, "image/webp");
    assert_eq!((valid[2].width, valid[2].height), (1024, 512));

    // Reject > 4 screenshots
    let five: Vec<_> = (0..5)
        .map(|i| FeedbackScreenshotInput {
            filename: format!("shot-{i}.png"),
            mime_type: "image/png".into(),
            content_base64: png_b64.clone(),
        })
        .collect();
    assert!(validate_screenshots(&five).is_err());

    // Reject > 4096x4096
    let huge_dim = base64::engine::general_purpose::STANDARD.encode(make_minimal_png(4097, 100));
    assert!(validate_screenshots(&[FeedbackScreenshotInput {
        filename: "huge.png".into(),
        mime_type: "image/png".into(),
        content_base64: huge_dim,
    }])
    .is_err());

    // Reject fake/non-image bytes disguised as PNG
    let fake_b64 = base64::engine::general_purpose::STANDARD.encode(b"<html>not a png</html>");
    assert!(validate_screenshots(&[FeedbackScreenshotInput {
        filename: "fake.png".into(),
        mime_type: "image/png".into(),
        content_base64: fake_b64,
    }])
    .is_err());

    // Reject oversized (> 5 MiB) payload
    let mut big_png = make_minimal_png(100, 100);
    big_png.resize(MAX_FEEDBACK_SCREENSHOT_BYTES + 1, 0);
    let big_b64 = base64::engine::general_purpose::STANDARD.encode(&big_png);
    assert!(validate_screenshots(&[FeedbackScreenshotInput {
        filename: "oversize.png".into(),
        mime_type: "image/png".into(),
        content_base64: big_b64,
    }])
    .is_err());
}

#[test]
fn validate_log_text_rejects_nul_and_oversize() {
    assert!(validate_and_sanitize_log_text("hello\0world", None).is_err());
    let too_big = "a".repeat(MAX_FEEDBACK_LOG_RAW_BYTES + 1);
    assert!(validate_and_sanitize_log_text(&too_big, None).is_err());
    let (name, text) =
        validate_and_sanitize_log_text("ERR token=secret123456", Some("custom")).unwrap();
    assert_eq!(name, "custom.log");
    assert!(!text.contains("secret123456"));
}

#[test]
fn url_safety_and_token_transport_guards_work() {
    assert!(is_safe_http_url("https://tako.shiroha.tech/support/TK-123"));
    assert!(is_safe_http_url("http://127.0.0.1:8080/support/TK-123"));
    assert!(!is_safe_http_url("https://"));
    assert!(!is_safe_http_url("http://"));
    assert!(!is_safe_http_url("javascript:alert(1)"));
    assert!(!is_safe_http_url("file:///etc/passwd"));
    assert!(!is_safe_http_url("https://tako.shiroha.tech/a\nb"));

    // Spaced Windows username redaction check
    let (spaced, _) = sanitize_runtime_log_with_username(
        "Failed reading C:\\Users\\John Doe\\AppData\\Local\\app.log",
        4096,
        Some("John Doe"),
    );
    assert!(!spaced.contains("John"), "spaced={spaced}");
    assert!(!spaced.contains("Doe"), "spaced={spaced}");

    assert!(can_attach_user_token("https://telemetry.lven.asia/v1/feedback"));
    assert!(can_attach_user_token("http://127.0.0.1:18080/v1/feedback"));
    assert!(can_attach_user_token("http://localhost:18080/v1/feedback"));
    assert!(!can_attach_user_token("http://telemetry.lven.asia/v1/feedback"));
    assert!(!can_attach_user_token("http://evil.example.com/v1/feedback"));
}
