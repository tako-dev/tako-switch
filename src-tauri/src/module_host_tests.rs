use super::*;
use flate2::write::GzEncoder;
use flate2::Compression;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::json;
use sha1::Sha1;
use sha2::Sha512;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn build_minisign_keypair_and_sign(
    payload: &[u8],
    trusted_comment_suffix: &str,
) -> (String, String) {
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("generate ed25519 pkcs8");
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("parse pkcs8");
    let key_id: [u8; 8] = [0x55, 0x26, 0xBE, 0xDF, 0x4C, 0xE4, 0xE8, 0xA8];

    // Minisign public key blob: "Ed" (2B) + key_id (8B) + pubkey (32B) = 42B
    let mut pub_bin = Vec::with_capacity(42);
    pub_bin.extend_from_slice(b"Ed");
    pub_bin.extend_from_slice(&key_id);
    pub_bin.extend_from_slice(kp.public_key().as_ref());
    let pub_text = format!(
        "untrusted comment: minisign test public key\n{}\n",
        STANDARD.encode(&pub_bin)
    );
    let pub_outer_b64 = STANDARD.encode(pub_text.as_bytes());

    // Legacy "Ed" signature over raw payload + global signature over (payload_sig || trusted_comment)
    let payload_sig = kp.sign(payload);
    let mut sig_bin = Vec::with_capacity(74);
    sig_bin.extend_from_slice(b"Ed");
    sig_bin.extend_from_slice(&key_id);
    sig_bin.extend_from_slice(payload_sig.as_ref());

    let mut global_msg = Vec::new();
    global_msg.extend_from_slice(payload_sig.as_ref());
    global_msg.extend_from_slice(trusted_comment_suffix.as_bytes());
    let global_sig = kp.sign(&global_msg);

    let sig_text = format!(
        "untrusted comment: signature from minisign test secret key\n{}\ntrusted comment: {trusted_comment_suffix}\n{}\n",
        STANDARD.encode(&sig_bin),
        STANDARD.encode(global_sig.as_ref())
    );
    (pub_outer_b64, sig_text)
}

#[test]
fn minisign_ed25519_verifies_valid_signature_and_rejects_tampered_or_wrong_key() {
    // 1. Official Tako Switch minisign public key from tauri.conf.json decodes cleanly.
    let official_pk = decode_minisign_pubkey(TAKO_OFFICIAL_MINISIGN_PUBKEY)
        .expect("official Tako minisign pubkey must decode");
    let _ = official_pk;

    // 2. Real Ed25519 Minisign signature passes both raw 4-line .sig and outer-base64 Tauri .sig.
    let payload = b"export async function runSeat() { return 'ok'; }\n";
    let (pub_b64, sig_text) =
        build_minisign_keypair_and_sign(payload, "timestamp:1767000000\tpack:cloud-seats@1.0.0");
    verify_minisign_ed25519(&pub_b64, payload, &sig_text)
        .expect("valid signature must verify");
    let sig_outer_b64 = STANDARD.encode(sig_text.as_bytes());
    verify_minisign_ed25519(&pub_b64, payload, &sig_outer_b64)
        .expect("outer-base64 Tauri signature must verify");

    // 3. Single tampered payload byte MUST fail verification.
    let mut tampered = payload.to_vec();
    tampered[10] ^= 0x01;
    assert!(
        verify_minisign_ed25519(&pub_b64, &tampered, &sig_text).is_err(),
        "tampered payload byte must be rejected"
    );

    // 4. Tampered trusted comment MUST fail global signature check.
    let forged_comment = sig_text.replace("1.0.0", "9.9.9");
    assert!(
        verify_minisign_ed25519(&pub_b64, payload, &forged_comment).is_err(),
        "tampered trusted comment must be rejected"
    );

    // 5. Signature from non-official key MUST be rejected by TAKO_OFFICIAL_MINISIGN_PUBKEY.
    assert!(
        verify_minisign_ed25519(TAKO_OFFICIAL_MINISIGN_PUBKEY, payload, &sig_text).is_err(),
        "foreign key signature must be rejected by official Tako pubkey"
    );
}

#[test]
fn dual_slot_pack_storage_rotates_versions_and_prunes_stale_slots() {
    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::for_test(tmp.path());

    let p1 = b"console.log('v1');";
    let (pub_b64, sig1) = build_minisign_keypair_and_sign(p1, "pack:cloud-seats@1.0.0");
    install_signed_module_file(
        &paths,
        "cloud-seats",
        "1.0.0",
        "agy-seat-runtime.mjs",
        p1,
        &sha256_hex(p1),
        &sig1,
        &pub_b64,
    )
    .unwrap();

    let p2 = b"console.log('v2');";
    let (pub_b64_2, sig2) = build_minisign_keypair_and_sign(p2, "pack:cloud-seats@1.1.0");
    install_signed_module_file(
        &paths,
        "cloud-seats",
        "1.1.0",
        "agy-seat-runtime.mjs",
        p2,
        &sha256_hex(p2),
        &sig2,
        &pub_b64_2,
    )
    .unwrap();

    let active2 = read_active_module(&paths, "cloud-seats").unwrap();
    assert_eq!(active2.current_version, "1.1.0");
    assert_eq!(active2.previous_version.as_deref(), Some("1.0.0"));

    // Installing v3 keeps 1.2.0 (current) + 1.1.0 (previous) and prunes 1.0.0!
    let p3 = b"console.log('v3');";
    let (pub_b64_3, sig3) = build_minisign_keypair_and_sign(p3, "pack:cloud-seats@1.2.0");
    install_signed_module_file(
        &paths,
        "cloud-seats",
        "1.2.0",
        "agy-seat-runtime.mjs",
        p3,
        &sha256_hex(p3),
        &sig3,
        &pub_b64_3,
    )
    .unwrap();

    let active3 = read_active_module(&paths, "cloud-seats").unwrap();
    assert_eq!(active3.current_version, "1.2.0");
    assert_eq!(active3.previous_version.as_deref(), Some("1.1.0"));
    assert!(!module_versions_dir(&paths, "cloud-seats").join("1.0.0").exists());
    assert!(module_versions_dir(&paths, "cloud-seats").join("1.1.0").exists());
    assert!(module_versions_dir(&paths, "cloud-seats").join("1.2.0").exists());
}

#[tokio::test]
async fn resolve_cloud_seat_runner_prefers_verified_mjs_and_rejects_corrupted_mjs() {
    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::for_test(tmp.path());

    // Prepare mock managed node in ~/.tako/runtimes/node
    let fake_node = node_exe_in_dir(&paths.tako_dir.join("runtimes").join("node"));
    fs::create_dir_all(fake_node.parent().unwrap()).unwrap();
    fs::write(&fake_node, b"#!/bin/sh\nexit 0\n").unwrap();

    let mjs_bytes = b"export const seat = 1;\n";
    let mjs_path = module_versions_dir(&paths, "cloud-seats")
        .join("2.0.0")
        .join("agy-seat-runtime.mjs");
    write_atomic(&mjs_path, mjs_bytes, false).unwrap();
    activate_module_version(&paths, "cloud-seats", "2.0.0", &sha256_hex(mjs_bytes)).unwrap();

    let (prog, prefix) = resolve_cloud_seat_runner(&paths).await.unwrap();
    assert_eq!(prog, fake_node);
    assert_eq!(prefix, vec![mjs_path.to_string_lossy().to_string()]);

    // Corrupting agy-seat-runtime.mjs causes SHA-256 mismatch -> falls back to bin/tako if present!
    fs::write(&mjs_path, b"corrupted;").unwrap();
    let fake_tako = paths
        .tako_dir
        .join("bin")
        .join(if cfg!(windows) { "tako.cmd" } else { "tako" });
    write_atomic(&fake_tako, b"#!/bin/sh\nexit 0\n", false).unwrap();
    let (prog_fb, prefix_fb) = resolve_cloud_seat_runner(&paths).await.unwrap();
    assert_eq!(prog_fb, fake_tako);
    assert!(prefix_fb.is_empty());
}

fn build_mock_tako_cli_tgz() -> Vec<u8> {
    let mut tar_buf = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut tar_buf);
        let pkg_json = br#"{"name":"tako-cli","version":"0.3.105"}"#;
        let mut h1 = tar::Header::new_gnu();
        h1.set_size(pkg_json.len() as u64);
        h1.set_mode(0o644);
        h1.set_cksum();
        builder
            .append_data(&mut h1, "package/package.json", &pkg_json[..])
            .unwrap();

        let entry_js = b"#!/usr/bin/env node\nconsole.log('tako-cli 0.3.105');\n";
        let mut h2 = tar::Header::new_gnu();
        h2.set_size(entry_js.len() as u64);
        h2.set_mode(0o755);
        h2.set_cksum();
        builder
            .append_data(&mut h2, "package/dist/index.js", &entry_js[..])
            .unwrap();
        builder.finish().unwrap();
    }
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    std::io::Write::write_all(&mut gz, &tar_buf).unwrap();
    gz.finish().unwrap()
}

#[tokio::test]
async fn ensure_tako_cli_from_registries_verifies_integrity_unpacks_and_never_touches_shell_rc() {
    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::for_test(tmp.path());
    let zshrc = paths.home.join(".zshrc");
    fs::write(&zshrc, "# original user zshrc\n").unwrap();

    let tgz = build_mock_tako_cli_tgz();
    let shasum = hex::encode(Sha1::digest(&tgz));
    let integrity = format!("sha512-{}", STANDARD.encode(Sha512::digest(&tgz)));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let tgz_for_srv = tgz.clone();
    let shasum_for_srv = shasum.clone();
    let int_for_srv = integrity.clone();
    let srv = tokio::spawn(async move {
        for _ in 0..4 {
            let Ok((mut stream, _)) = listener.accept().await else { break };
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let first = req.lines().next().unwrap_or("");
            if first.contains("/bad-meta") {
                let body = json!({
                    "version": "0.3.105",
                    "dist": {
                        "tarball": format!("http://127.0.0.1:{port}/tako-cli.tgz"),
                        "shasum": "0000000000000000000000000000000000000000",
                        "integrity": int_for_srv,
                    }
                })
                .to_string();
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(hdr.as_bytes()).await;
                let _ = stream.write_all(body.as_bytes()).await;
            } else if first.contains("/latest") {
                let body = json!({
                    "version": "0.3.105",
                    "dist": {
                        "tarball": format!("http://127.0.0.1:{port}/tako-cli.tgz"),
                        "shasum": shasum_for_srv,
                        "integrity": int_for_srv,
                    }
                })
                .to_string();
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(hdr.as_bytes()).await;
                let _ = stream.write_all(body.as_bytes()).await;
            } else {
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    tgz_for_srv.len()
                );
                let _ = stream.write_all(hdr.as_bytes()).await;
                let _ = stream.write_all(&tgz_for_srv).await;
            }
        }
    });

    // Bad shasum MUST be rejected before unpacking!
    let bad_url = format!("http://127.0.0.1:{port}/bad-meta");
    assert!(install_tako_cli_from_registries(&paths, &[&bad_url]).await.is_err());
    assert!(crate::cli_tools::find_tako_cli_binary(&paths).is_none());

    // Valid shasum + sha512 integrity unpacks and writes ~/.tako/bin/tako wrapper.
    let ok_url = format!("http://127.0.0.1:{port}/latest");
    let custom_rt = paths.tako_dir.join("bin").join("bun-custom");
    let bin = install_tako_cli_from_registries_with_runtime(&paths, &[&ok_url], Some(&custom_rt))
        .await
        .unwrap();
    assert!(bin.is_file());
    assert_eq!(
        read_active_module(&paths, "tako-cli").unwrap().current_version,
        "0.3.105"
    );
    assert_eq!(fs::read_to_string(&zshrc).unwrap(), "# original user zshrc\n");
    srv.abort();
}

#[test]
fn wrapper_generation_handles_spaces_parens_dollar_and_flat_errorlevel() {
    let win = render_tako_cli_windows_cmd(
        r"C:\Users\John Doe\$tako\modules\tako-cli\dist\index.js",
        r"C:\Program Files (x86)\Tako\bun.exe",
    );
    assert!(win.contains("set \"ENTRY=C:\\Users\\John Doe\\$tako\\modules\\tako-cli\\dist\\index.js\""));
    assert!(win.contains("set \"JS_RT=C:\\Program Files (x86)\\Tako\\bun.exe\""));
    assert!(win.contains("goto :run_rt"));
    assert!(win.contains("\r\nexit /b %ERRORLEVEL%\r\n"));
    assert!(!win.contains("if exist \"%~dp0bun.exe\" ("), "must not wrap exit /b %ERRORLEVEL% in parenthesized if block");

    let sh = render_tako_cli_unix_sh(
        "/Users/John Doe/$USER/it's/dist/index.js",
        "/opt/Tako (x86)/$HOME/bin/bun",
    );
    assert!(sh.contains("ENTRY='/Users/John Doe/$USER/it'\\''s/dist/index.js'"));
    assert!(sh.contains("JS_RT='/opt/Tako (x86)/$HOME/bin/bun'"));
}

#[test]
fn signed_module_rejects_traversal_and_enforces_pack_binding_and_integrity_algo() {
    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::for_test(tmp.path());
    let payload = b"export const v = 1;\n";
    let digest = sha256_hex(payload);
    let (pub_b64, sig_ok) =
        build_minisign_keypair_and_sign(payload, "timestamp:1767000000\tpack:cloud-seats@1.0.0");

    // Path traversal in pack_id / version / file_name MUST fail before any write.
    for (p, v, f) in [
        ("../escape", "1.0.0", "a.mjs"),
        ("cloud-seats", "../1.0.0", "a.mjs"),
        ("cloud-seats", "1.0.0", "../evil.mjs"),
        ("cloud-seats", "1.0.0", "sub/a.mjs"),
        ("cloud-seats", "1.0.0", ".hidden"),
    ] {
        assert!(
            install_signed_module_file(&paths, p, v, f, payload, &digest, &sig_ok, &pub_b64).is_err(),
            "must reject unsafe segment ({p}, {v}, {f})"
        );
    }
    assert!(!paths.tako_dir.join("modules").exists());

    // Strict pack binding helper verifies exact pack@version and rejects mismatch or prefix confusion.
    verify_minisign_module_pack(&pub_b64, payload, &sig_ok, "cloud-seats", "1.0.0").unwrap();
    assert!(verify_minisign_module_pack(&pub_b64, payload, &sig_ok, "cloud-seats", "1.0").is_err());
    assert!(verify_minisign_module_pack(&pub_b64, payload, &sig_ok, "other-pack", "1.0.0").is_err());
    let (pub_plain, sig_plain) = build_minisign_keypair_and_sign(payload, "timestamp:1767000000");
    assert!(verify_minisign_module_pack(&pub_plain, payload, &sig_plain, "cloud-seats", "1.0.0").is_err());

    // Cross-version replay rejected by install_signed_module_file when pack: comment present.
    assert!(install_signed_module_file(
        &paths,
        "cloud-seats",
        "2.0.0",
        "agy-seat-runtime.mjs",
        payload,
        &digest,
        &sig_ok,
        &pub_b64,
    )
    .is_err());

    // Unsupported integrity algorithm must fail instead of being silently ignored.
    let sha1_ok = hex::encode(Sha1::digest(payload));
    assert!(verify_npm_tarball_digests(payload, Some(&sha1_ok), Some("md5-deadbeef")).is_err());
    assert!(verify_npm_tarball_digests(payload, Some(&sha1_ok), Some("sha256-deadbeef")).is_err());
}

#[tokio::test]
async fn bun_on_demand_verifies_shasums256_and_extracts_zip_atomically() {
    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::for_test(tmp.path());

    // Build mock bun zip in memory.
    let fake_bun_bytes = b"#!/bin/sh\necho bun-1.2.5\n";
    let mut zip_buf = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut zip_buf);
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file(format!("bun-test/{}", module_bun::bun_binary_name()), opts)
            .unwrap();
        std::io::Write::write_all(&mut zw, fake_bun_bytes).unwrap();
        zw.finish().unwrap();
    }
    let zip_bytes = zip_buf.into_inner();
    let good_sha = sha256_hex(&zip_bytes);
    let archive_name = "bun-darwin-aarch64.zip";

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let zip_for_srv = zip_bytes.clone();
    let sha_for_srv = good_sha.clone();
    let srv = tokio::spawn(async move {
        for _ in 0..4 {
            let Ok((mut stream, _)) = listener.accept().await else { break };
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let first = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string();
            let (ct, body): (&str, Vec<u8>) = if first.contains("/bad/SHASUMS256.txt") {
                ("text/plain", format!("{}  {archive_name}\n", "0".repeat(64)).into_bytes())
            } else if first.contains("/good/SHASUMS256.txt") {
                ("text/plain", format!("{sha_for_srv}  {archive_name}\n").into_bytes())
            } else {
                ("application/zip", zip_for_srv.clone())
            };
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(hdr.as_bytes()).await;
            let _ = stream.write_all(&body).await;
        }
    });

    let bad_base = format!("http://127.0.0.1:{port}/bad");
    let good_base = format!("http://127.0.0.1:{port}/good");
    // Bad SHA fails and automatically falls back to good mirror!
    let installed = module_bun::install_bun_from_bases(&paths, &[&bad_base, &good_base], archive_name)
        .await
        .unwrap();
    assert_eq!(installed, module_bun::managed_bun_path(&paths));
    assert_eq!(fs::read(&installed).unwrap(), fake_bun_bytes);
    srv.abort();
}

#[test]
fn seat_js_runtime_requires_unflagged_node_sqlite_and_rejects_older_node() {
    assert!(!crate::edgeone::node_version_supports_sqlite("v18.20.4"));
    assert!(!crate::edgeone::node_version_supports_sqlite("v20.18.1"));
    assert!(!crate::edgeone::node_version_supports_sqlite("v22.5.0"));
    assert!(!crate::edgeone::node_version_supports_sqlite("v22.12.0"));
    assert!(!crate::edgeone::node_version_supports_sqlite("v23.3.0"));
    assert!(crate::edgeone::node_version_supports_sqlite("v22.13.0"));
    assert!(crate::edgeone::node_version_supports_sqlite("v22.14.0"));
    assert!(crate::edgeone::node_version_supports_sqlite("v23.4.0"));
    assert!(crate::edgeone::node_version_supports_sqlite("24.1.0"));
    assert!(crate::edgeone::node_version_supports_sqlite("v26.13.0"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let node20 = node_exe_in_dir(&paths.tako_dir.join("runtimes").join("node"));
        fs::create_dir_all(node20.parent().unwrap()).unwrap();
        fs::write(&node20, b"#!/bin/sh\necho v20.18.1\n").unwrap();
        fs::set_permissions(&node20, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            resolve_js_runtime_sync(&paths),
            None,
            "Node 20 lacks node:sqlite and must not be chosen for agy-seat-runtime.mjs"
        );

        fs::write(&node20, b"#!/bin/sh\necho v22.14.0\n").unwrap();
        fs::set_permissions(&node20, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(resolve_js_runtime_sync(&paths), Some(node20));
    }
}
