use crate::config::{write_atomic, AppPaths};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[path = "module_bun.rs"]
pub mod module_bun;
#[path = "module_npm.rs"]
mod module_npm;

pub use module_bun::{ensure_bun_runtime_on_demand, resolve_bun_runtime_sync};
pub use module_npm::{
    ensure_tako_cli_on_demand, install_or_upgrade_tako_cli_pack_sync,
    install_tako_cli_from_registries, install_tako_cli_from_registries_with_runtime,
    NPMJS_TAKO_CLI_LATEST_URL, NPMMIRROR_TAKO_CLI_LATEST_URL,
};
#[cfg(test)]
use module_npm::{
    render_tako_cli_unix_sh, render_tako_cli_windows_cmd, verify_npm_tarball_digests,
};

pub const TAKO_OFFICIAL_MINISIGN_PUBKEY: &str =
    "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEE4RThFNDRDREZCRTI2NTUKUldSVkpyN2ZUT1RvcU9uWTU2NVhJQnR6cWxMckF5R1ZsV2ZkSnhFNjVNT0tSUDY0TVBPUENRZFgK";
const SEAT_RUNTIME_MJS: &str = "agy-seat-runtime.mjs";

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ActiveModuleRecord {
    #[serde(default)]
    pub current_version: String,
    #[serde(default)]
    pub previous_version: Option<String>,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub updated_at: String,
}

fn now_epoch_str() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".into())
}

pub fn module_pack_dir(paths: &AppPaths, pack_id: &str) -> PathBuf {
    paths.tako_dir.join("modules").join(pack_id)
}
pub fn module_versions_dir(paths: &AppPaths, pack_id: &str) -> PathBuf {
    module_pack_dir(paths, pack_id).join("versions")
}
pub fn module_active_json_path(paths: &AppPaths, pack_id: &str) -> PathBuf {
    module_pack_dir(paths, pack_id).join("active.json")
}
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn verify_sha256_hex(bytes: &[u8], expected_hex: &str) -> Result<String, String> {
    let actual = sha256_hex(bytes);
    let expected = expected_hex.trim().to_ascii_lowercase();
    if expected.is_empty() || actual != expected {
        return Err(format!("模块 SHA-256 校验失败: 期望 {expected}, 实际 {actual}"));
    }
    Ok(actual)
}

pub fn validate_safe_single_segment<'a>(label: &str, value: &'a str) -> Result<&'a str, String> {
    let v = value.trim();
    if v.is_empty()
        || v == "."
        || v == ".."
        || v.contains("..")
        || v.contains(['/', '\\', '\0'])
        || v.starts_with('.')
    {
        return Err(format!("非法{label}: {value}"));
    }
    let mut comps = Path::new(v).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(v),
        _ => Err(format!("非法{label}: {value}")),
    }
}

fn decode_minisign_pubkey(pubkey_b64: &str) -> Result<PublicKey, String> {
    let t = pubkey_b64.trim();
    if t.contains('\n') {
        return PublicKey::decode(t).map_err(|e| format!("解析 Minisign 公钥失败: {e}"));
    }
    if let Ok(bytes) = STANDARD.decode(t) {
        if let Ok(s) = std::str::from_utf8(&bytes) {
            if s.contains('\n') || s.starts_with("untrusted comment:") {
                return PublicKey::decode(s).map_err(|e| format!("解析 Base64 公钥失败: {e}"));
            }
        }
    }
    PublicKey::from_base64(t).map_err(|e| format!("解析 Minisign 公钥行失败: {e}"))
}

fn decode_minisign_sig(sig_text: &str) -> Result<Signature, String> {
    let t = sig_text.trim();
    if t.contains('\n') {
        return Signature::decode(t).map_err(|e| format!("解析 Minisign 签名失败: {e}"));
    }
    let bytes = STANDARD.decode(t).map_err(|e| format!("解码 Base64 签名失败: {e}"))?;
    let s = std::str::from_utf8(&bytes).map_err(|e| format!("签名非 UTF-8: {e}"))?;
    Signature::decode(s).map_err(|e| format!("解析 Minisign 签名结构失败: {e}"))
}

fn comment_has_pack_binding(comment: &str, pack_id: &str, version: &str) -> bool {
    let expected = format!("pack:{pack_id}@{version}");
    comment.split_whitespace().any(|tok| tok == expected)
}

/// Verifies an Ed25519 Minisign signature against `pubkey_b64` (outer-base64 or `.pub` text).
pub fn verify_minisign_ed25519(
    pubkey_b64: &str,
    payload_bytes: &[u8],
    minisign_sig_text: &str,
) -> Result<(), String> {
    let pk = decode_minisign_pubkey(pubkey_b64)?;
    let sig = decode_minisign_sig(minisign_sig_text)?;
    pk.verify(payload_bytes, &sig, true)
        .map_err(|e| format!("Minisign Ed25519 签名校验未通过: {e}"))
}

/// Verifies a Minisign Ed25519 signature AND strictly binds `trusted_comment` to `pack:{pack_id}@{version}`.
pub fn verify_minisign_module_pack(
    pubkey_b64: &str,
    payload_bytes: &[u8],
    minisign_sig_text: &str,
    pack_id: &str,
    version: &str,
) -> Result<(), String> {
    let pack = validate_safe_single_segment("模块包名", pack_id)?;
    let ver = validate_safe_single_segment("模块版本号", version)?;
    let pk = decode_minisign_pubkey(pubkey_b64)?;
    let sig = decode_minisign_sig(minisign_sig_text)?;
    pk.verify(payload_bytes, &sig, true)
        .map_err(|e| format!("Minisign Ed25519 签名校验未通过: {e}"))?;
    if !comment_has_pack_binding(sig.trusted_comment(), pack, ver) {
        return Err(format!("Minisign 签名 trusted_comment 未绑定 pack:{pack}@{ver}"));
    }
    Ok(())
}

pub fn read_active_module(paths: &AppPaths, pack_id: &str) -> Option<ActiveModuleRecord> {
    let raw = fs::read_to_string(module_active_json_path(paths, pack_id)).ok()?;
    let rec: ActiveModuleRecord = serde_json::from_str(&raw).ok()?;
    (!rec.current_version.trim().is_empty()).then_some(rec)
}

pub fn activate_module_version(
    paths: &AppPaths,
    pack_id: &str,
    version: &str,
    sha256: &str,
) -> Result<ActiveModuleRecord, String> {
    let pack = validate_safe_single_segment("模块包名", pack_id)?;
    let ver = validate_safe_single_segment("模块版本号", version)?;
    let previous_version = read_active_module(paths, pack).and_then(|p| {
        if p.current_version != ver && !p.current_version.is_empty() {
            Some(p.current_version)
        } else {
            p.previous_version
        }
    });
    let rec = ActiveModuleRecord {
        current_version: ver.to_string(),
        previous_version: previous_version.clone(),
        sha256: sha256.trim().to_ascii_lowercase(),
        updated_at: now_epoch_str(),
    };
    let bytes = serde_json::to_vec_pretty(&rec).map_err(|e| format!("序列化失败: {e}"))?;
    write_atomic(&module_active_json_path(paths, pack), &bytes, false)?;
    if let Ok(entries) = fs::read_dir(module_versions_dir(paths, pack)) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with('.')
                && name != ver
                && previous_version.as_deref() != Some(name.as_str())
            {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
    Ok(rec)
}

pub fn install_signed_module_file(
    paths: &AppPaths,
    pack_id: &str,
    version: &str,
    file_name: &str,
    payload: &[u8],
    expected_sha256: &str,
    minisign_sig: &str,
    pubkey_b64: &str,
) -> Result<PathBuf, String> {
    let pack = validate_safe_single_segment("模块包名", pack_id)?;
    let ver = validate_safe_single_segment("模块版本号", version)?;
    let file = validate_safe_single_segment("模块文件名", file_name)?;
    let digest = verify_sha256_hex(payload, expected_sha256)?;
    let pk = decode_minisign_pubkey(pubkey_b64)?;
    let sig = decode_minisign_sig(minisign_sig)?;
    pk.verify(payload, &sig, true)
        .map_err(|e| format!("Minisign Ed25519 签名校验未通过: {e}"))?;
    if !comment_has_pack_binding(sig.trusted_comment(), pack, ver) {
        return Err(format!("Minisign 签名 trusted_comment 未绑定 pack:{pack}@{ver}"));
    }
    let dst = module_versions_dir(paths, pack).join(ver).join(file);
    write_atomic(&dst, payload, false)?;
    activate_module_version(paths, pack, ver, &digest)?;
    Ok(dst)
}

pub fn resolve_seat_runtime_mjs_path(paths: &AppPaths) -> Option<PathBuf> {
    if let Ok(raw_env) = std::env::var("TAKO_SEAT_RUNTIME_PATH") {
        let p = PathBuf::from(raw_env.trim());
        if (!paths.is_test || p.starts_with(&paths.home)) && p.is_file() {
            return Some(p);
        }
    }
    if let Some(active) = read_active_module(paths, "cloud-seats") {
        let cand = module_versions_dir(paths, "cloud-seats")
            .join(&active.current_version)
            .join(SEAT_RUNTIME_MJS);
        if let Ok(bytes) = fs::read(&cand) {
            if active.sha256.is_empty() || verify_sha256_hex(&bytes, &active.sha256).is_ok() {
                return Some(cand);
            }
        }
    }
    if paths.is_test {
        return None;
    }
    let mut cands = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            if let Some(parent) = exe_dir.parent() {
                cands.push(parent.join("Resources/modules/cloud-seats").join(SEAT_RUNTIME_MJS));
                cands.push(parent.join("Resources/resources/modules/cloud-seats").join(SEAT_RUNTIME_MJS));
            }
            cands.push(exe_dir.join("resources/modules/cloud-seats").join(SEAT_RUNTIME_MJS));
            cands.push(exe_dir.join("modules/cloud-seats").join(SEAT_RUNTIME_MJS));
        }
    }
    cands.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/modules/cloud-seats")
            .join(SEAT_RUNTIME_MJS),
    );
    cands.push(PathBuf::from("src-tauri/resources/modules/cloud-seats/agy-seat-runtime.mjs"));
    cands.into_iter().find(|p| p.is_file())
}

fn node_exe_in_dir(dir: &Path) -> PathBuf {
    if cfg!(windows) {
        dir.join("node.exe")
    } else {
        dir.join("bin").join("node")
    }
}

fn seat_node_exe_supported(exe: &Path, allow_unversioned_test_stub: bool) -> bool {
    if !exe.is_file() {
        return false;
    }
    let out = crate::win_quiet::quiet(std::process::Command::new(exe))
        .arg("-v")
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let stdout = String::from_utf8_lossy(&o.stdout);
            if let Some((ver, _)) = crate::adapters::parse_node_version(&stdout) {
                crate::edgeone::node_version_supports_sqlite(&ver)
            } else {
                allow_unversioned_test_stub
            }
        }
        _ => allow_unversioned_test_stub,
    }
}

pub fn resolve_js_runtime_sync(paths: &AppPaths) -> Option<PathBuf> {
    let rt_node = paths.tako_dir.join("runtimes").join("node");
    let direct_cand = node_exe_in_dir(&rt_node);
    if seat_node_exe_supported(&direct_cand, paths.is_test) {
        return Some(direct_cand);
    }
    if let Ok(entries) = fs::read_dir(&rt_node) {
        for entry in entries.flatten() {
            let cand = node_exe_in_dir(&entry.path());
            if seat_node_exe_supported(&cand, paths.is_test) {
                return Some(cand);
            }
        }
    }
    if let Some(m) = crate::edgeone::resolve_managed_node(paths)
        .filter(|m| crate::edgeone::node_version_supports_sqlite(&m.version))
    {
        return Some(m.node_exe);
    }
    let bun_name = if cfg!(windows) { "bun.exe" } else { "bun" };
    for b in [
        paths.tako_dir.join("bin").join(bun_name),
        paths.home.join(".bun").join("bin").join(bun_name),
    ] {
        if b.is_file() {
            return Some(b);
        }
    }
    if paths.is_test {
        return None;
    }
    let sys = crate::adapters::detect_node_runtime();
    if sys.available
        && sys
            .version
            .as_deref()
            .is_some_and(crate::edgeone::node_version_supports_sqlite)
    {
        if let Some(p) = sys.node_path.map(PathBuf::from).filter(|p| p.is_file()) {
            return Some(p);
        }
    }
    std::env::var_os("PATH").and_then(|pe| {
        std::env::split_paths(&pe)
            .map(|d| d.join(bun_name))
            .find(|p| p.is_file())
    })
}

pub async fn ensure_js_runtime_on_demand(paths: &AppPaths) -> Result<PathBuf, String> {
    if let Some(js) = resolve_js_runtime_sync(paths) {
        return Ok(js);
    }
    if paths.is_test {
        return Err("测试模式下未检测到托管 JS 运行时".to_string());
    }
    Ok(crate::edgeone::ensure_managed_node_runtime(paths, &|_| {})
        .await?
        .node_exe)
}

pub fn is_seat_runtime_ready(paths: &AppPaths) -> bool {
    resolve_seat_runtime_mjs_path(paths).is_some()
        || crate::cli_tools::find_tako_cli_binary(paths).is_some()
        || resolve_js_runtime_sync(paths).is_some()
        || (!paths.is_test
            && matches!(
                (std::env::consts::OS, std::env::consts::ARCH),
                ("macos" | "windows" | "linux", "aarch64" | "x86_64")
            ))
}

pub async fn resolve_cloud_seat_runner(paths: &AppPaths) -> Result<(PathBuf, Vec<String>), String> {
    if let Some(mjs) = resolve_seat_runtime_mjs_path(paths) {
        match ensure_js_runtime_on_demand(paths).await {
            Ok(js_bin) => return Ok((js_bin, vec![mjs.to_string_lossy().to_string()])),
            Err(err) => {
                if let Some(tako_bin) = crate::cli_tools::find_tako_cli_binary(paths) {
                    return Ok((tako_bin, Vec::new()));
                }
                return Err(err);
            }
        }
    }
    if let Some(tako_bin) = crate::cli_tools::find_tako_cli_binary(paths) {
        return Ok((tako_bin, Vec::new()));
    }
    if !paths.is_test {
        return Ok((ensure_tako_cli_on_demand(paths).await?, Vec::new()));
    }
    Err("未检测到云端坐席运行时组件".to_string())
}

#[cfg(test)]
#[path = "module_host_tests.rs"]
mod tests;

#[cfg(test)]
mod p2_2_pack_binding_tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use tempfile::TempDir;

    fn sign_for_test(payload: &[u8], trusted_comment: &str) -> (String, String) {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let key_id: [u8; 8] = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
        let mut pub_bin = Vec::with_capacity(42);
        pub_bin.extend_from_slice(b"Ed");
        pub_bin.extend_from_slice(&key_id);
        pub_bin.extend_from_slice(kp.public_key().as_ref());
        let pub_b64 = STANDARD.encode(format!("untrusted comment: test\n{}\n", STANDARD.encode(&pub_bin)).as_bytes());
        let psig = kp.sign(payload);
        let mut sig_bin = Vec::with_capacity(74);
        sig_bin.extend_from_slice(b"Ed");
        sig_bin.extend_from_slice(&key_id);
        sig_bin.extend_from_slice(psig.as_ref());
        let mut gmsg = Vec::new();
        gmsg.extend_from_slice(psig.as_ref());
        gmsg.extend_from_slice(trusted_comment.as_bytes());
        let gsig = kp.sign(&gmsg);
        let sig_text = format!(
            "untrusted comment: test\n{}\ntrusted comment: {trusted_comment}\n{}\n",
            STANDARD.encode(&sig_bin),
            STANDARD.encode(gsig.as_ref())
        );
        (pub_b64, sig_text)
    }

    #[test]
    fn install_signed_module_file_rejects_kernel_signature_replay_without_pack_binding() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let payload = b"export const seat = 42;\n";
        let digest = sha256_hex(payload);

        let (pub_k, sig_kernel) = sign_for_test(payload, "timestamp:1767000000\tkernel:tako-switch@2.5.0");
        assert!(
            install_signed_module_file(&paths, "cloud-seats", "1.0.0", "agy-seat-runtime.mjs", payload, &digest, &sig_kernel, &pub_k).is_err(),
            "kernel:tako-switch@2.5.0 signature must not bypass pack binding"
        );
        assert!(read_active_module(&paths, "cloud-seats").is_none());

        let (pub_p, sig_pack) = sign_for_test(payload, "timestamp:1767000000\tpack:cloud-seats@1.0.0");
        install_signed_module_file(&paths, "cloud-seats", "1.0.0", "agy-seat-runtime.mjs", payload, &digest, &sig_pack, &pub_p).unwrap();
        assert_eq!(read_active_module(&paths, "cloud-seats").unwrap().current_version, "1.0.0");
    }
}
